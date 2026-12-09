//! Current Qi Session acceptance on owned copies of historical v1 databases.
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use qi_inspection_core::{
    dto::{Draft, Record, RuleConfig, Snapshot, Status},
    session::{
        CloseAck, Operation, Outcome, PollResult, Request, Response, Session, SessionConfig,
    },
    store::CommittedSnapshot,
};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Deserialize)]
struct Expected {
    storage_version: i64,
    format_version: i64,
    revision: i64,
    snapshot: Snapshot,
}

fn fixture_directory() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/inspection-records/upgrade-v1/fixtures")
}

fn evidence_directory(name: &str) -> PathBuf {
    let verification = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
    fs::create_dir_all(&verification).unwrap();
    let verification = verification.canonicalize().unwrap();
    let base = std::env::var_os("QI_INSPECTION_UPGRADE_EVIDENCE")
        .map(PathBuf::from)
        .unwrap_or_else(|| verification.join("continuation-401-v1-upgrade-tests"));
    fs::create_dir_all(&base).unwrap();
    let base = base.canonicalize().unwrap();
    assert!(base.starts_with(&verification));
    static NEXT_UPGRADE_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = NEXT_UPGRADE_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let directory = base.join(format!("{name}-{}-{seq}-{nonce}", std::process::id()));
    fs::create_dir(&directory).unwrap();
    println!("v1 upgrade evidence {}", directory.display());
    directory
}

fn save(directory: &Path, name: &str, value: &Value) {
    fs::write(
        directory.join(name),
        serde_json::to_vec_pretty(value).unwrap(),
    )
    .unwrap();
}

fn exchange(snapshot: &Snapshot) -> Value {
    json!({"format_version": 1, "next_id": snapshot.next_id, "records": snapshot.records})
}

fn inspect_database(database: &Path, expected: &CommittedSnapshot) -> Value {
    let connection =
        Connection::open_with_flags(database, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let check: String = connection
        .query_row("PRAGMA quick_check", [], |row| row.get(0))
        .unwrap();
    let journal: String = connection
        .query_row("PRAGMA journal_mode", [], |row| row.get(0))
        .unwrap();
    let count: i64 = connection
        .query_row("SELECT count(*) FROM inspection_snapshot", [], |row| {
            row.get(0)
        })
        .unwrap();
    let (version, revision, payload): (i64, i64, Vec<u8>) = connection
        .query_row(
            "SELECT storage_version,revision,payload FROM inspection_snapshot WHERE slot=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    let document: Value = serde_json::from_slice(&payload).unwrap();
    assert_eq!(check, "ok");
    assert_eq!(journal, "delete");
    assert_eq!(count, 1);
    assert_eq!(version, 1);
    assert_eq!(revision, expected.revision);
    assert_eq!(document, exchange(&expected.snapshot));
    json!({
        "database": database,
        "quick_check": check,
        "journal_mode": journal,
        "storage_version": version,
        "revision": revision,
        "payload": document,
    })
}

fn submit(session: &Session, request_id: i64, operation: Operation) -> Response {
    session
        .submit(Request {
            request_id,
            operation,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match session.poll(request_id) {
            PollResult::Completed(response) => return response,
            PollResult::UnknownRequest => panic!("unknown request {request_id}"),
            PollResult::Pending => {}
        }
        assert!(Instant::now() < deadline, "request {request_id} timed out");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn committed(response: Response, expected: &CommittedSnapshot) {
    assert_eq!(response.revision, expected.revision);
    assert!(!response.late_cancelled);
    match response.outcome {
        Outcome::Committed(snapshot) => assert_eq!(snapshot, expected.snapshot),
        other => panic!("expected committed snapshot, got {other:?}"),
    }
}

fn export(session: &Session, request_id: i64, expected: &CommittedSnapshot) -> Vec<u8> {
    let response = submit(session, request_id, Operation::Export);
    assert_eq!(response.revision, expected.revision);
    let Outcome::Export(bytes) = response.outcome else {
        panic!("expected export, got {:?}", response.outcome);
    };
    assert_eq!(
        serde_json::from_slice::<Value>(&bytes).unwrap(),
        exchange(&expected.snapshot)
    );
    assert_eq!(session.snapshot(), *expected);
    bytes
}

fn close(session: Session) {
    assert_eq!(session.close(), CloseAck::Closed);
    drop(session);
}

fn added_state(original: &CommittedSnapshot, title: &str) -> (Draft, CommittedSnapshot) {
    let draft = Draft {
        title: title.into(),
        category: "升级设备 e\u{301}".into(),
        status: Status::Resolved,
        notes: "新增第一行\r\n新增第二行 😀 e\u{301}".into(),
    };
    let mut snapshot = original.snapshot.clone();
    snapshot.records.push(Record {
        id: snapshot.next_id,
        title: draft.title.clone(),
        category: draft.category.clone(),
        status: Status::Open,
        notes: draft.notes.clone(),
    });
    snapshot.next_id += 1;
    (
        draft,
        CommittedSnapshot {
            revision: original.revision + 1,
            snapshot,
        },
    )
}

fn run_historical_fixture(name: &str) {
    let fixtures = fixture_directory();
    let source = fixtures.join(format!("{name}.sqlite3"));
    let source_bytes = fs::read(&source).unwrap();
    let expected: Expected =
        serde_json::from_slice(&fs::read(fixtures.join(format!("{name}.expected.json"))).unwrap())
            .unwrap();
    assert_eq!(expected.storage_version, 1);
    assert_eq!(expected.format_version, 1);
    let original = CommittedSnapshot {
        revision: expected.revision,
        snapshot: expected.snapshot,
    };
    let directory = evidence_directory(name);
    let live = directory.join("live");
    let backup = directory.join("backup");
    fs::create_dir(&live).unwrap();
    fs::create_dir(&backup).unwrap();
    let database = live.join("inspection.sqlite3");
    let backup_database = backup.join("inspection.sqlite3");
    fs::copy(&source, &database).unwrap();
    fs::copy(&source, &backup_database).unwrap();
    assert_eq!(fs::read(&database).unwrap(), source_bytes);
    assert_eq!(fs::read(&backup_database).unwrap(), source_bytes);
    let mut steps = vec![json!({
        "name": "copied-historical-v1-and-retained-byte-exact-backup",
        "status": "passed",
        "disk": inspect_database(&database, &original),
    })];

    let mut config = SessionConfig::new(&live);
    config.rules = RuleConfig {
        require_resolution_notes: true,
    };
    let session = Session::open(config).unwrap();
    assert_eq!(session.snapshot(), original);
    assert_eq!(fs::read(&database).unwrap(), source_bytes);
    steps.push(json!({
        "name": "current-session-opens-v1-with-resolution-rule-and-preserves-original-state",
        "status": "passed",
        "disk": inspect_database(&database, &original),
    }));

    let (draft, added) = added_state(&original, "升级后新增😀");
    committed(submit(&session, 1, Operation::Add(draft)), &added);
    assert_eq!(session.snapshot(), added);
    steps.push(json!({
        "name": "add-increments-id-and-revision-once-and-preserves-legacy-record",
        "status": "passed",
        "disk": inspect_database(&database, &added),
    }));

    let old = &original.snapshot.records[0];
    let edit = Draft {
        title: format!("{} · 401复核", old.title),
        category: old.category.clone(),
        status: Status::Open,
        notes: format!("{}\r\n升级后复核 😀 e\u{301}", old.notes),
    };
    let mut edited = added.clone();
    edited.revision += 1;
    edited.snapshot.records[0] = Record {
        id: old.id,
        title: edit.title.clone(),
        category: edit.category.clone(),
        status: edit.status,
        notes: edit.notes.clone(),
    };
    committed(
        submit(
            &session,
            2,
            Operation::Edit {
                id: old.id,
                draft: edit,
            },
        ),
        &edited,
    );
    assert_eq!(session.snapshot(), edited);
    steps.push(json!({
        "name": "edit-legacy-record-increments-revision-once-and-preserves-added-record",
        "status": "passed",
        "disk": inspect_database(&database, &edited),
    }));

    let exported = export(&session, 3, &edited);
    fs::write(directory.join("exported-v1.json"), &exported).unwrap();
    steps.push(json!({
        "name": "export-retains-exact-fields-unicode-and-line-endings",
        "status": "passed",
        "revision": edited.revision,
        "snapshot": exchange(&edited.snapshot),
    }));
    close(session);
    let reopened = Session::open(SessionConfig::new(&live)).unwrap();
    assert_eq!(reopened.snapshot(), edited);
    assert_eq!(export(&reopened, 1, &edited), exported);
    close(reopened);
    steps.push(json!({
        "name": "close-and-reopen-retains-full-state-revision-and-export",
        "status": "passed",
        "disk": inspect_database(&database, &edited),
    }));

    let rollback = directory.join("rollback");
    fs::create_dir(&rollback).unwrap();
    let rollback_database = rollback.join("inspection.sqlite3");
    fs::copy(&backup_database, &rollback_database).unwrap();
    assert_eq!(fs::read(&rollback_database).unwrap(), source_bytes);
    let rollback_session = Session::open(SessionConfig::new(&rollback)).unwrap();
    assert_eq!(rollback_session.snapshot(), original);
    let rollback_before = inspect_database(&rollback_database, &original);
    let (rollback_draft, rollback_after) = added_state(&original, "备份回滚后新增😀");
    committed(
        submit(&rollback_session, 1, Operation::Add(rollback_draft)),
        &rollback_after,
    );
    assert_eq!(rollback_session.snapshot(), rollback_after);
    close(rollback_session);
    let rollback_reopened = Session::open(SessionConfig::new(&rollback)).unwrap();
    assert_eq!(rollback_reopened.snapshot(), rollback_after);
    close(rollback_reopened);
    steps.push(json!({
        "name": "byte-exact-backup-rollback-restores-original-revision-and-next-id-then-accepts-write",
        "status": "passed",
        "before": rollback_before,
        "after": inspect_database(&rollback_database, &rollback_after),
    }));

    let restore = directory.join("export-restore");
    let restore_session = Session::open(SessionConfig::new(&restore)).unwrap();
    let empty = restore_session.snapshot();
    assert_eq!(empty.revision, 0);
    assert_eq!(
        empty.snapshot,
        Snapshot {
            next_id: 1,
            records: Vec::new()
        }
    );
    let preview = submit(&restore_session, 1, Operation::PreviewImport(exported));
    assert_eq!(preview.revision, 0);
    let Outcome::ImportPreview(preview) = preview.outcome else {
        panic!("expected import preview, got {:?}", preview.outcome);
    };
    assert_eq!(preview.based_on_revision, 0);
    assert_eq!(preview.next_id, edited.snapshot.next_id);
    assert_eq!(preview.record_count, edited.snapshot.records.len());
    assert_eq!(restore_session.snapshot(), empty);
    steps.push(json!({
        "name": "export-import-preview-preserves-empty-destination-until-confirmed",
        "status": "passed",
        "preview": preview,
        "disk": inspect_database(&restore.join("inspection.sqlite3"), &empty),
    }));
    let restored = CommittedSnapshot {
        revision: 1,
        snapshot: edited.snapshot.clone(),
    };
    committed(
        submit(
            &restore_session,
            2,
            Operation::ImportReplace {
                preview_id: preview.preview_id,
            },
        ),
        &restored,
    );
    assert_eq!(restore_session.snapshot(), restored);
    close(restore_session);
    let restore_reopened = Session::open(SessionConfig::new(&restore)).unwrap();
    assert_eq!(restore_reopened.snapshot(), restored);
    close(restore_reopened);
    steps.push(json!({
        "name": "confirmed-export-restore-increments-destination-revision-once-and-survives-reopen",
        "status": "passed",
        "disk": inspect_database(&restore.join("inspection.sqlite3"), &restored),
    }));

    assert_eq!(fs::read(&source).unwrap(), source_bytes);
    assert_eq!(fs::read(&backup_database).unwrap(), source_bytes);
    steps.push(json!({
        "name": "historical-fixture-and-backup-bytes-preserved-throughout",
        "status": "passed",
        "bytes": source_bytes.len(),
    }));
    save(
        &directory,
        "result.json",
        &json!({
            "requirements_version": 401,
            "status": "passed",
            "fixture": name,
            "execution_entry": "qi_inspection_core::session::Session with embedded Qi business source",
        "test_executable": std::env::current_exe().unwrap(),
            "storage_version": 1,
            "exchange_format_version": 1,
            "source_fixture": source,
            "original_revision": original.revision,
            "final_revision": edited.revision,
            "backup_restored_revision": original.revision,
            "backup_post_write_revision": rollback_after.revision,
            "export_restore_revision": restored.revision,
            "steps": steps,
        }),
    );
}

#[test]
fn historical_379_v1_copy_supports_upgrade_writes_export_reopen_and_rollback() {
    run_historical_fixture("historical-379");
}

#[test]
fn historical_394_v1_copy_supports_upgrade_writes_export_reopen_and_rollback() {
    run_historical_fixture("historical-394");
}
