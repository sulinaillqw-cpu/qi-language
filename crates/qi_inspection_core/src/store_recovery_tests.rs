//! Real SQLite and owned subprocess fault tests, compiled only by `cargo test`.
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde_json::{json, Value};

use super::*;
use crate::{
    dto::{Draft, Record, Status},
    session::{Operation, Outcome, PollResult, Request, Session, SessionConfig},
};

static NEXT_CASE: AtomicU64 = AtomicU64::new(1);
const CHILD_TEST: &str = "store::recovery_tests::storage_fault_child";

struct Case {
    directory: PathBuf,
    nonce: String,
}

impl Case {
    fn new(name: &str) -> Self {
        let project = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let verification = project.join("target/verification");
        fs::create_dir_all(&verification).unwrap();
        let verification = verification.canonicalize().unwrap();
        let base = std::env::var_os("QI_STORAGE_RECOVERY_EVIDENCE")
            .map(PathBuf::from)
            .unwrap_or_else(|| verification.join("storage-recovery-391"));
        assert!(base.is_absolute());
        assert!(base
            .parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .starts_with(&verification));
        fs::create_dir_all(&base).unwrap();
        let base = base.canonicalize().unwrap();
        assert!(base.starts_with(&verification));
        let nonce = format!(
            "{}-{}-{}",
            std::process::id(),
            unix_nanos(),
            NEXT_CASE.fetch_add(1, Ordering::Relaxed)
        );
        let directory = base.join(format!("{name}-{nonce}"));
        fs::create_dir(&directory).unwrap();
        println!("storage recovery fixture {}", directory.display());
        Self { directory, nonce }
    }

    fn database(&self) -> PathBuf {
        self.directory.join("inspection.sqlite3")
    }

    fn save(&self, name: &str, value: Value) {
        let mut file = File::create(self.directory.join(name)).unwrap();
        file.write_all(&serde_json::to_vec_pretty(&value).unwrap())
            .unwrap();
        file.sync_all().unwrap();
    }

    fn complete(&self, details: Value) {
        self.save(
            "result.json",
            json!({
                "requirements_version": 391,
                "status": "passed",
                "directory": self.directory,
                "nonce": self.nonce,
                "details": details,
            }),
        );
    }
}

fn unix_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos()
}

fn empty() -> Snapshot {
    Snapshot {
        next_id: 1,
        records: Vec::new(),
    }
}

fn candidate() -> Snapshot {
    Snapshot {
        next_id: 2,
        records: vec![Record {
            id: 1,
            title: "强杀恢复验收😀".into(),
            category: "设备".into(),
            status: Status::Open,
            notes: "保留\r\n组合 e\u{301}".into(),
        }],
    }
}

fn initialize(case: &Case) {
    drop(Store::open(case.database(), &empty(), &OperationLimits::default()).unwrap());
}

fn independent(path: &Path) -> CommittedSnapshot {
    let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    connection.execute_batch("PRAGMA query_only=ON").unwrap();
    let check: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    assert_eq!(check, "ok");
    let (revision, payload) = read_raw(&connection, path).unwrap();
    CommittedSnapshot {
        revision,
        snapshot: decode_snapshot(&payload, &OperationLimits::default()).unwrap(),
    }
}

struct OwnedChild {
    child: Child,
    spawn_nanos: u128,
}

impl OwnedChild {
    fn start(case: &Case, mode: &str, point: &str) -> Self {
        let spawn_nanos = unix_nanos();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CHILD_TEST, "--ignored", "--nocapture"])
            .env("QI_STORAGE_FAULT_DIRECTORY", &case.directory)
            .env("QI_STORAGE_FAULT_NONCE", &case.nonce)
            .env("QI_STORAGE_FAULT_MODE", mode)
            .env("QI_STORAGE_FAULT_POINT", point)
            .stdout(Stdio::from(
                File::create(case.directory.join("child.stdout.log")).unwrap(),
            ))
            .stderr(Stdio::from(
                File::create(case.directory.join("child.stderr.log")).unwrap(),
            ))
            .spawn()
            .unwrap();
        Self { child, spawn_nanos }
    }

    fn wait_ready(&mut self, case: &Case, expected_stage: &str) -> Value {
        let deadline = Instant::now() + Duration::from_secs(30);
        let ready_path = case.directory.join("ready.json");
        loop {
            assert!(
                self.child.try_wait().unwrap().is_none(),
                "child exited before readiness"
            );
            if let Ok(bytes) = fs::read(&ready_path) {
                if let Ok(ready) = serde_json::from_slice::<Value>(&bytes) {
                    if ready["stage"] != expected_stage {
                        assert!(Instant::now() < deadline, "child readiness timed out");
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    assert_eq!(ready["pid"].as_u64(), Some(self.child.id() as u64));
                    assert_eq!(ready["nonce"], case.nonce);
                    assert_eq!(ready["stage"], expected_stage);
                    assert_eq!(
                        PathBuf::from(ready["directory"].as_str().unwrap())
                            .canonicalize()
                            .unwrap(),
                        case.directory.canonicalize().unwrap()
                    );
                    assert_eq!(
                        PathBuf::from(ready["executable"].as_str().unwrap())
                            .canonicalize()
                            .unwrap(),
                        std::env::current_exe().unwrap().canonicalize().unwrap()
                    );
                    let child_started: u128 = ready["child_started_unix_nanos"]
                        .as_str()
                        .unwrap()
                        .parse()
                        .unwrap();
                    assert!(child_started >= self.spawn_nanos && child_started <= unix_nanos());
                    let os_identity = verify_os_identity(self.child.id(), self.spawn_nanos);
                    case.save("owned-child-identity.json", json!({
                        "pid": self.child.id(),
                        "spawn_unix_nanos": self.spawn_nanos.to_string(),
                        "verified_ready": ready,
                        "os_identity": os_identity,
                        "kill_uses": "the original std::process::Child OS handle captured at spawn",
                    }));
                    return ready;
                }
            }
            assert!(
                Instant::now() < deadline,
                "child readiness timed out at {}",
                case.directory.display()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn kill(mut self, case: &Case) {
        assert!(self.child.try_wait().unwrap().is_none());
        self.child.kill().unwrap();
        let status = self.child.wait().unwrap();
        assert!(!status.success());
        case.save(
            "child-killed.json",
            json!({
                "pid": self.child.id(),
                "status": status.to_string(),
                "success": status.success(),
                "method": "std::process::Child::kill with retained OS handle",
            }),
        );
    }
}

impl Drop for OwnedChild {
    fn drop(&mut self) {
        if self.child.try_wait().ok().flatten().is_none() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

#[cfg(windows)]
fn verify_os_identity(pid: u32, spawn_nanos: u128) -> Value {
    let script = format!(
        "[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false);$p=Get-Process -Id {pid} -ErrorAction Stop;[pscustomobject]@{{pid=$p.Id;creation_ticks=$p.StartTime.ToUniversalTime().Ticks;image=$p.Path}}|ConvertTo-Json -Compress"
    );
    let output = Command::new("powershell.exe")
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &script,
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "process identity query failed");
    let identity: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(identity["pid"].as_u64(), Some(pid as u64));
    assert_eq!(
        PathBuf::from(identity["image"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        std::env::current_exe().unwrap().canonicalize().unwrap()
    );
    let creation_ticks = identity["creation_ticks"].as_u64().unwrap() as u128;
    let creation_nanos = (creation_ticks - 621_355_968_000_000_000) * 100;
    assert!(creation_nanos >= spawn_nanos && creation_nanos <= unix_nanos());
    identity
}

#[cfg(not(windows))]
fn verify_os_identity(pid: u32, _spawn_nanos: u128) -> Value {
    json!({"pid": pid, "identity": "retained Child OS handle and unique ready handshake"})
}

fn write_child_ready(directory: &Path, nonce: &str, stage: &str, started: u128) {
    let bytes = serde_json::to_vec_pretty(&json!({
        "pid": std::process::id(),
        "nonce": nonce,
        "stage": stage,
        "directory": directory,
        "executable": std::env::current_exe().unwrap(),
        "child_started_unix_nanos": started.to_string(),
    }))
    .unwrap();
    let mut file = File::create(directory.join("ready.json")).unwrap();
    file.write_all(&bytes).unwrap();
    file.sync_all().unwrap();
}

fn child_ready(directory: &Path, nonce: &str, stage: &str, started: u128) -> ! {
    write_child_ready(directory, nonce, stage, started);
    loop {
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[test]
#[ignore = "owned fault child invoked by storage recovery parent tests"]
fn storage_fault_child() {
    let started = unix_nanos();
    let directory = PathBuf::from(
        std::env::var_os("QI_STORAGE_FAULT_DIRECTORY").expect("parent-owned directory"),
    )
    .canonicalize()
    .unwrap();
    let verification = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/verification")
        .canonicalize()
        .unwrap();
    assert!(directory.starts_with(verification));
    let nonce = std::env::var("QI_STORAGE_FAULT_NONCE").unwrap();
    assert!(directory
        .file_name()
        .unwrap()
        .to_string_lossy()
        .ends_with(&nonce));
    let path = directory.join("inspection.sqlite3");
    let mode = std::env::var("QI_STORAGE_FAULT_MODE").unwrap();
    let point = std::env::var("QI_STORAGE_FAULT_POINT").unwrap();
    let limits = OperationLimits::default();
    if mode == "wal" {
        let connection = Connection::open(&path).unwrap();
        let journal: String = connection
            .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
            .unwrap();
        assert_eq!(journal, "wal");
        connection
            .execute_batch("PRAGMA synchronous=FULL; PRAGMA wal_autocheckpoint=0; BEGIN IMMEDIATE")
            .unwrap();
        let payload = encode_snapshot(&candidate(), &limits).unwrap();
        connection
            .execute(
                "UPDATE inspection_snapshot SET revision=1,payload=?1 WHERE slot=1",
                [payload],
            )
            .unwrap();
        connection.execute_batch("COMMIT").unwrap();
        assert_eq!(read_raw(&connection, &path).unwrap().0, 1);
        child_ready(&directory, &nonce, "wal-committed", started);
    }
    let mut store = Store::open(&path, &empty(), &limits).unwrap();
    if mode == "commit-busy" {
        let ready_directory = directory.clone();
        let ready_nonce = nonce.clone();
        store
            .connection
            .busy_handler(Some(move |_| {
                child_ready(
                    &ready_directory,
                    &ready_nonce,
                    "sqlite-commit-busy-handler",
                    started,
                )
            }))
            .unwrap();
        write_child_ready(&directory, &nonce, "store-opened", started);
        let deadline = Instant::now() + Duration::from_secs(30);
        while !directory.join("start-commit").exists() {
            assert!(
                Instant::now() < deadline,
                "parent did not release commit child"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    store.commit_observed(
        0,
        &candidate(),
        &limits,
        || true,
        |actual| {
            if mode == "boundary" && format!("{actual:?}") == point {
                child_ready(&directory, &nonce, &point, started);
            }
        },
    );
    panic!("fault child did not reach the requested SQLite boundary");
}

#[test]
fn external_kill_at_transaction_boundaries_recovers_exact_snapshots() {
    for point in [
        CommitPoint::Begun,
        CommitPoint::Updated,
        CommitPoint::Committing,
        CommitPoint::Committed,
    ] {
        let name = format!("kill-{point:?}");
        let case = Case::new(&name);
        initialize(&case);
        let mut child = OwnedChild::start(&case, "boundary", &format!("{point:?}"));
        child.wait_ready(&case, &format!("{point:?}"));
        child.kill(&case);
        let expected = if point == CommitPoint::Committed {
            CommittedSnapshot {
                revision: 1,
                snapshot: candidate(),
            }
        } else {
            CommittedSnapshot {
                revision: 0,
                snapshot: empty(),
            }
        };
        let session = Session::open(SessionConfig::new(&case.directory)).unwrap();
        assert_eq!(session.snapshot(), expected);
        assert_eq!(independent(&case.database()), expected);
        case.complete(json!({"scenario": name, "revision": expected.revision, "snapshot": expected.snapshot, "quick_check": "ok"}));
    }
}

#[test]
fn external_kill_inside_sqlite_commit_busy_callback_recovers_old_snapshot() {
    let case = Case::new("kill-inside-commit");
    initialize(&case);
    let mut child = OwnedChild::start(&case, "commit-busy", "");
    child.wait_ready(&case, "store-opened");
    let reader = Connection::open(case.database()).unwrap();
    reader
        .execute_batch("BEGIN; SELECT payload FROM inspection_snapshot")
        .unwrap();
    fs::write(case.directory.join("start-commit"), []).unwrap();
    child.wait_ready(&case, "sqlite-commit-busy-handler");
    child.kill(&case);
    reader.execute_batch("ROLLBACK").unwrap();
    drop(reader);
    let session = Session::open(SessionConfig::new(&case.directory)).unwrap();
    assert_eq!(
        session.snapshot(),
        CommittedSnapshot {
            revision: 0,
            snapshot: empty()
        }
    );
    assert_eq!(independent(&case.database()), session.snapshot());
    case.complete(json!({"scenario": "kill-inside-commit", "revision": 0, "snapshot": empty(), "quick_check": "ok", "native_sqlite_busy_callback_reached": true}));
}

#[test]
fn real_commit_busy_and_unavailable_reconciliation_returns_unknown_then_recovers_old() {
    let case = Case::new("unknown-rolled-back");
    let limits = OperationLimits::default();
    let mut store = Store::open(case.database(), &empty(), &limits).unwrap();
    let reader = Connection::open(case.database()).unwrap();
    reader
        .execute_batch("BEGIN; SELECT payload FROM inspection_snapshot")
        .unwrap();
    // Only this cfg(test) module can substitute the reconciliation destination.
    // SQLite still executes COMMIT against the real database held by `store`.
    store.path = case.directory.join("unavailable-parent/inspection.sqlite3");
    let result = store.commit(0, &candidate(), &limits, || true);
    assert!(
        matches!(&result, CommitResult::Unknown(error) if error.code == "CommitUnknown"),
        "{result:?}"
    );
    assert!(store.connection.is_autocommit());
    reader.execute_batch("ROLLBACK").unwrap();
    drop(reader);
    store.path = case.database();
    let recovered = store.recover(&limits).unwrap();
    assert_eq!(
        recovered,
        CommittedSnapshot {
            revision: 0,
            snapshot: empty()
        }
    );
    assert_eq!(independent(&case.database()), recovered);
    assert!(matches!(
        store.commit(0, &candidate(), &limits, || true),
        CommitResult::Committed { revision: 1 }
    ));
    assert_eq!(
        independent(&case.database()),
        CommittedSnapshot {
            revision: 1,
            snapshot: candidate()
        }
    );
    case.complete(json!({"scenario": "unknown-rolled-back", "unknown_code": "CommitUnknown", "probe_fault": "test-only path substitution causing actual readonly open failure", "recovered_revision": 0, "final_revision": 1, "snapshot": candidate(), "quick_check": "ok"}));
}

fn committed_with_late_sqlite_error(
    store: &Store,
    limits: &OperationLimits,
) -> (Vec<u8>, rusqlite::Error) {
    let payload = encode_snapshot(&candidate(), limits).unwrap();
    store.connection.execute_batch("BEGIN IMMEDIATE").unwrap();
    store
        .connection
        .execute(
            "UPDATE inspection_snapshot SET revision=1,payload=?1 WHERE slot=1",
            [&payload],
        )
        .unwrap();
    store.connection.execute_batch("COMMIT").unwrap();
    // The second physical COMMIT supplies a real SQLite error after the first
    // transaction was committed. It models a failed acknowledgement path.
    let error = store.connection.execute_batch("COMMIT").unwrap_err();
    (payload, error)
}

#[test]
fn late_sqlite_error_with_unavailable_probe_recovers_committed_revision_once() {
    let case = Case::new("unknown-already-committed");
    let limits = OperationLimits::default();
    let mut store = Store::open(case.database(), &empty(), &limits).unwrap();
    let original = read_raw(&store.connection, &case.database()).unwrap();
    let (payload, error) = committed_with_late_sqlite_error(&store, &limits);
    store.path = case.directory.join("unavailable-parent/inspection.sqlite3");
    let result = store.reconcile(original, 1, payload, error);
    assert!(
        matches!(&result, CommitResult::Unknown(failure) if failure.code == "CommitUnknown"),
        "{result:?}"
    );
    store.path = case.database();
    assert_eq!(
        store.recover(&limits).unwrap(),
        CommittedSnapshot {
            revision: 1,
            snapshot: candidate()
        }
    );
    assert!(matches!(
        store.commit(0, &candidate(), &limits, || true),
        CommitResult::Conflict { actual_revision: 1 }
    ));
    assert_eq!(
        independent(&case.database()),
        CommittedSnapshot {
            revision: 1,
            snapshot: candidate()
        }
    );
    case.complete(json!({"scenario": "unknown-already-committed", "unknown_code": "CommitUnknown", "probe_fault": "test-only path substitution after actual commit and actual duplicate-COMMIT error", "final_revision": 1, "snapshot": candidate(), "stale_retry": "conflict", "quick_check": "ok"}));
}

#[test]
fn late_sqlite_error_is_reconciled_to_actual_committed_snapshot() {
    let case = Case::new("late-error-confirmed-commit");
    let limits = OperationLimits::default();
    let store = Store::open(case.database(), &empty(), &limits).unwrap();
    let original = read_raw(&store.connection, &case.database()).unwrap();
    let (payload, error) = committed_with_late_sqlite_error(&store, &limits);
    assert!(matches!(
        store.reconcile(original, 1, payload, error),
        CommitResult::Committed { revision: 1 }
    ));
    assert_eq!(
        independent(&case.database()),
        CommittedSnapshot {
            revision: 1,
            snapshot: candidate()
        }
    );
    case.complete(json!({"scenario": "late-error-confirmed-commit", "final_revision": 1, "snapshot": candidate(), "quick_check": "ok"}));
}

fn response(session: &Session, id: i64, operation: Operation) -> crate::session::Response {
    session
        .submit(Request {
            request_id: id,
            operation,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        match session.poll(id) {
            PollResult::Completed(response) => return response,
            PollResult::Pending => {}
            PollResult::UnknownRequest => panic!("request {id} disappeared"),
        }
        assert!(Instant::now() < deadline, "session request timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn lose_receipt_and_recover(point: CommitPoint, expected_revision: i64) {
    let case = Case::new(&format!("session-loss-{point:?}"));
    let once = AtomicBool::new(false);
    let mut config = SessionConfig::new(&case.directory);
    config.commit_observer = Some(Arc::new(move |actual| {
        if actual == point && !once.swap(true, Ordering::SeqCst) {
            panic!("test-only loss of transaction acknowledgement at {point:?}");
        }
    }));
    let session = Session::open(config).unwrap();
    let preview_bytes = encode_snapshot(&candidate(), &OperationLimits::default()).unwrap();
    let preview = response(&session, 1, Operation::PreviewImport(preview_bytes));
    let preview_id = match preview.outcome {
        Outcome::ImportPreview(preview) => preview.preview_id,
        other => panic!("expected import preview, got {other:?}"),
    };
    let lost = response(&session, 2, Operation::ImportReplace { preview_id });
    assert!(matches!(lost.outcome, Outcome::StorageUnknown(_)));
    assert_eq!(
        session.snapshot(),
        CommittedSnapshot {
            revision: 0,
            snapshot: empty()
        }
    );
    for operation in [
        Operation::Export,
        Operation::Add(Draft {
            title: "等待恢复".into(),
            category: "设备".into(),
            status: Status::Open,
            notes: String::new(),
        }),
    ] {
        assert_eq!(
            session
                .submit(Request {
                    request_id: 3,
                    operation
                })
                .unwrap_err()
                .code,
            "RecoveryRequired"
        );
    }
    let restored = response(&session, 3, Operation::Reload);
    assert_eq!(restored.revision, expected_revision);
    let expected = if expected_revision == 0 {
        empty()
    } else {
        candidate()
    };
    assert!(matches!(restored.outcome, Outcome::Reloaded(actual) if actual == expected));
    assert_eq!(
        independent(&case.database()),
        CommittedSnapshot {
            revision: expected_revision,
            snapshot: expected
        }
    );
    assert!(
        matches!(response(&session, 4, Operation::ImportReplace { preview_id }).outcome, Outcome::InvalidInput(error) if error.code == "PreviewExpired")
    );
    let added = response(
        &session,
        5,
        Operation::Add(Draft {
            title: "恢复后一次写入".into(),
            category: "设备".into(),
            status: Status::Open,
            notes: "复核😀".into(),
        }),
    );
    assert_eq!(added.revision, expected_revision + 1);
    assert!(matches!(added.outcome, Outcome::Committed(_)));
    let final_state = independent(&case.database());
    assert_eq!(final_state, session.snapshot());
    assert_eq!(
        final_state.snapshot.records.len() as i64,
        expected_revision + 1
    );
    case.complete(json!({"scenario": format!("session-loss-{point:?}"), "fault": "existing observer panics at actual transaction boundary", "recovery_required": true, "recovered_revision": expected_revision, "final_revision": final_state.revision, "snapshot": final_state.snapshot, "expired_preview_rejected": true, "quick_check": "ok"}));
}

#[test]
fn session_lost_ack_before_physical_commit_requires_reload_and_recovers_old() {
    lose_receipt_and_recover(CommitPoint::Committing, 0);
}

#[test]
fn session_lost_ack_after_physical_commit_requires_reload_and_recovers_new() {
    lose_receipt_and_recover(CommitPoint::Committed, 1);
}

fn wal_case(corruption: &str) {
    let case = Case::new(&format!("wal-{corruption}"));
    initialize(&case);
    let main_before_wal = fs::read(case.database()).unwrap();
    fs::write(
        case.directory.join("main-before-wal.sqlite3"),
        &main_before_wal,
    )
    .unwrap();
    let mut child = OwnedChild::start(&case, "wal", "");
    child.wait_ready(&case, "wal-committed");
    assert_eq!(
        independent(&case.database()),
        CommittedSnapshot {
            revision: 1,
            snapshot: candidate()
        }
    );
    child.kill(&case);
    let wal = PathBuf::from(format!("{}-wal", case.database().display()));
    let shm = PathBuf::from(format!("{}-shm", case.database().display()));
    let mut wal_bytes = fs::read(&wal).unwrap();
    assert!(wal_bytes.len() > 56);
    fs::write(case.directory.join("wal-before-corruption.bin"), &wal_bytes).unwrap();
    let mutation_offset = match corruption {
        "valid" => None,
        "header" => Some(0),
        "committed-frame" => {
            let page_size = u32::from_be_bytes(wal_bytes[8..12].try_into().unwrap()) as usize;
            assert!(page_size.is_power_of_two() && (512..=65536).contains(&page_size));
            let frame_bytes = page_size + 24;
            assert_eq!((wal_bytes.len() - 32) % frame_bytes, 0);
            let commit = (32..wal_bytes.len())
                .step_by(frame_bytes)
                .find(|offset| {
                    u32::from_be_bytes(wal_bytes[offset + 4..offset + 8].try_into().unwrap()) != 0
                })
                .expect("actual WAL must contain a commit-marked frame");
            Some(commit + 24 + page_size / 2)
        }
        _ => unreachable!(),
    };
    if let Some(offset) = mutation_offset {
        wal_bytes[offset] ^= 0x40;
        let mut file = File::create(&wal).unwrap();
        file.write_all(&wal_bytes).unwrap();
        file.sync_all().unwrap();
    }
    let main_bytes = fs::read(case.database()).unwrap();
    let shm_bytes = fs::read(&shm).unwrap();
    fs::write(case.directory.join("main-before-open.sqlite3"), &main_bytes).unwrap();
    fs::write(case.directory.join("wal-before-open.bin"), &wal_bytes).unwrap();
    fs::write(case.directory.join("shm-before-open.bin"), &shm_bytes).unwrap();
    let failure = Session::open(SessionConfig::new(&case.directory))
        .err()
        .expect("WAL requires explicit recovery");
    assert_eq!(failure.code, "UnexpectedWal");
    assert_eq!(failure.path.as_deref(), Some(case.database().as_path()));
    assert_eq!(fs::read(case.database()).unwrap(), main_bytes);
    assert_eq!(fs::read(&wal).unwrap(), wal_bytes);
    assert_eq!(fs::read(&shm).unwrap(), shm_bytes);
    case.complete(json!({"scenario": format!("wal-{corruption}"), "error_code": failure.code, "committed_revision_before_kill": 1, "mutation_offset": mutation_offset, "main_bytes_preserved": true, "wal_bytes_preserved": true, "shm_bytes_preserved": true, "policy": "nonempty WAL requires explicit recovery before opening SQLite"}));
}

#[test]
fn valid_orphaned_wal_requires_explicit_recovery_and_preserves_all_files() {
    wal_case("valid");
}

#[test]
fn corrupted_wal_header_is_rejected_before_sqlite_opens_and_preserves_all_files() {
    wal_case("header");
}

#[test]
fn corrupted_committed_wal_frame_is_rejected_and_preserves_all_files() {
    wal_case("committed-frame");
}

#[test]
fn empty_wal_is_accepted_and_nonfile_wal_path_is_rejected_before_open() {
    let empty_case = Case::new("empty-wal");
    let empty_wal = PathBuf::from(format!("{}-wal", empty_case.database().display()));
    fs::write(empty_wal, []).unwrap();
    let store = Store::open(empty_case.database(), &empty(), &OperationLimits::default()).unwrap();
    assert_eq!(
        store.load(&OperationLimits::default()).unwrap(),
        CommittedSnapshot {
            revision: 0,
            snapshot: empty()
        }
    );
    empty_case.complete(
        json!({"scenario": "empty-wal", "revision": 0, "snapshot": empty(), "quick_check": "ok"}),
    );

    let directory_case = Case::new("nonfile-wal");
    initialize(&directory_case);
    let before = fs::read(directory_case.database()).unwrap();
    fs::create_dir(format!("{}-wal", directory_case.database().display())).unwrap();
    let error = Store::open(
        directory_case.database(),
        &empty(),
        &OperationLimits::default(),
    )
    .err()
    .unwrap();
    assert_eq!(error.code, "InspectWalFailed");
    assert_eq!(fs::read(directory_case.database()).unwrap(), before);
    directory_case.complete(
        json!({"scenario": "nonfile-wal", "error_code": error.code, "main_bytes_preserved": true}),
    );
}
