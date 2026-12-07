//! Deterministic integration tests against the actual local NTFS backend.
//! Hooks schedule real OS operations and test-only handle substitution. No hook
//! replaces a Windows syscall result; the production binary has no hook surface.
use crate::{
    compile_application, development_limits, local_io::LocalServices, windows as os, RunnerError,
};
use lyi_vm::application::{
    run_application, AppCapabilities, AppControl, AppFailure, AppRunOptions, OutputError,
    PublicationState,
};
use std::{
    cell::RefCell,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Point {
    ParentBound,
    TemporaryCreated,
    TemporarySynced,
    BeforeAuthorize,
    AfterAuthorize,
    OsReturned,
    BeforeCleanup,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OsResult {
    Published,
    Failed(Option<i32>),
}
pub(crate) struct Context<'a> {
    pub control: &'a AppControl,
    pub parent: &'a File,
    pub output: &'a Path,
    pub temporary: Option<(&'a File, &'a Path)>,
    pub os_result: Option<OsResult>,
}
type Hook = Box<dyn FnMut(Point, &Context<'_>)>;
thread_local! { static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) }; }
thread_local! { static WRITE_HANDLE_SCHEDULE: RefCell<Option<bool>> = const { RefCell::new(None) }; }
thread_local! { static EXECUTION_USAGE: RefCell<Option<lyi_vm::application::AppUsage>> = const { RefCell::new(None) }; }
thread_local! { static WRITE_FAILURE_CODE: RefCell<Option<i32>> = const { RefCell::new(None) }; }
pub(crate) fn record_write_failure(code: Option<i32>) {
    WRITE_FAILURE_CODE.with(|slot| *slot.borrow_mut() = code);
}
pub(crate) fn record_execution_usage(usage: lyi_vm::application::AppUsage) {
    EXECUTION_USAGE.with(|slot| *slot.borrow_mut() = Some(usage));
}

/// One extra test handle is opened to the same already-created temporary file.
/// The original writable handle stays live and metered; only the test's extra
/// read-only handle is unmetered. WriteFile therefore returns the real OS error.
pub(crate) fn replace_write_handle(file: &mut File, path: &Path) -> Option<(File, bool)> {
    use std::os::windows::fs::OpenOptionsExt;
    WRITE_HANDLE_SCHEDULE
        .with(|slot| slot.borrow_mut().take())
        .map(|restore| {
            let readonly = OpenOptions::new()
                .read(true)
                .access_mode(0x8000_0000)
                .share_mode(7)
                .open(path)
                .unwrap();
            assert_eq!(
                os::snapshot(file).unwrap().identity,
                os::snapshot(&readonly).unwrap().identity
            );
            (std::mem::replace(file, readonly), restore)
        })
}
pub(crate) fn observe(point: Point, context: Context<'_>) {
    HOOK.with(|slot| {
        if let Some(hook) = slot.borrow_mut().as_mut() {
            hook(point, &context);
        }
    });
}
struct HookGuard;
impl HookGuard {
    fn install(hook: Hook) -> Self {
        HOOK.with(|slot| {
            assert!(slot.borrow().is_none(), "nested race hook");
            *slot.borrow_mut() = Some(hook);
        });
        Self
    }
}
impl Drop for HookGuard {
    fn drop(&mut self) {
        HOOK.with(|slot| {
            slot.borrow_mut().take();
        });
    }
}

#[derive(Debug, Clone)]
struct Event {
    point: Point,
    state: PublicationState,
    late_cancel: bool,
    output: PathBuf,
    parent: os::Identity,
    temporary: Option<(PathBuf, os::Identity)>,
    os_result: Option<OsResult>,
}
impl Event {
    fn capture(point: Point, context: &Context<'_>) -> Self {
        Self {
            point,
            state: context.control.state(),
            late_cancel: context.control.late_cancel(),
            output: context.output.into(),
            parent: os::snapshot(context.parent).unwrap().identity,
            temporary: context
                .temporary
                .map(|(file, path)| (path.into(), os::snapshot(file).unwrap().identity)),
            os_result: context.os_result,
        }
    }
    fn temporary(&self) -> &(PathBuf, os::Identity) {
        self.temporary.as_ref().expect("temporary already created")
    }
}

/// The publishing service stays on this thread because its handle meter uses Rc.
/// A scoped actor thread receives exact boundary events, completes its real OS
/// operation, and acknowledges before publication resumes. Timeouts only bound
/// a failed test; they do not choose the winning interleaving.
fn schedule<A, F, R, T>(
    points: &[Point],
    control: &AppControl,
    mut actor: A,
    publish: F,
) -> (R, Vec<T>, Vec<Event>)
where
    A: FnMut(Event, &AppControl) -> T + Send,
    T: Send,
    F: FnOnce() -> R,
{
    thread::scope(|scope| {
        let (send_event, receive_event) = mpsc::sync_channel::<Event>(0);
        let (send_done, receive_done) = mpsc::sync_channel(0);
        let expected = points.len();
        let actor_thread = scope.spawn(move || {
            let mut answers = Vec::new();
            for _ in 0..expected {
                let event = receive_event
                    .recv_timeout(Duration::from_secs(10))
                    .expect("publisher did not reach event");
                answers.push(actor(event, control));
                send_done.send(()).expect("publisher abandoned actor");
            }
            answers
        });
        let points = points.to_vec();
        let trace = Rc::new(RefCell::new(Vec::new()));
        let captured = trace.clone();
        let count = Rc::new(RefCell::new(0usize));
        let scheduled = count.clone();
        let guard = HookGuard::install(Box::new(move |point, context| {
            let event = Event::capture(point, context);
            captured.borrow_mut().push(event.clone());
            let index = *scheduled.borrow();
            if points.get(index) == Some(&point) {
                send_event.send(event).expect("actor abandoned publisher");
                receive_done
                    .recv_timeout(Duration::from_secs(10))
                    .expect("actor did not finish exact event");
                *scheduled.borrow_mut() += 1;
            }
        }));
        let result = publish();
        drop(guard);
        let answers = actor_thread.join().expect("actor panicked");
        assert_eq!(
            *count.borrow(),
            expected,
            "not all requested events were observed"
        );
        let events = trace.borrow().clone();
        (result, answers, events)
    })
}

struct Fixture {
    path: PathBuf,
    canonical: PathBuf,
    verification: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let verification =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        fs::create_dir_all(&verification).unwrap();
        let verification = fs::canonicalize(verification).unwrap();
        let canonical = verification.join(format!(
            "publication-races-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&canonical).unwrap();
        let canonical = fs::canonicalize(canonical).unwrap();
        assert_eq!(canonical.parent(), Some(verification.as_path()));
        // User capability syntax rejects extended namespace prefixes. This is a
        // test-owned, canonical local drive path obtained from the filesystem.
        let text = canonical
            .to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .expect("canonical DOS drive path");
        assert_eq!(text.as_bytes().get(1), Some(&b':'));
        let path = PathBuf::from(text);
        fs::create_dir(path.join("anchor")).unwrap();
        fs::create_dir(path.join("anchor/parent")).unwrap();
        fs::write(path.join("unrelated"), b"unrelated-original").unwrap();
        Self {
            path,
            canonical,
            verification,
        }
    }
    fn capabilities(&self) -> AppCapabilities {
        AppCapabilities::new(
            self.path.to_str().unwrap().into(),
            vec!["unrelated".into()],
            Some("anchor/parent/report".into()),
        )
    }
    fn output(&self) -> PathBuf {
        self.path.join("anchor/parent/report")
    }
    fn assert_unrelated(&self) {
        assert_eq!(
            fs::read(self.path.join("unrelated")).unwrap(),
            b"unrelated-original"
        );
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        // Verify the resolved recursive target before cleanup. Only this unique,
        // test-created directory below the project's verification root is owned.
        let resolved = fs::canonicalize(&self.path).unwrap();
        assert_eq!(resolved, self.canonical);
        assert_eq!(resolved.parent(), Some(self.verification.as_path()));
        assert!(resolved
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("publication-races-"));
        if let Err(error) = fs::remove_dir_all(&resolved) {
            eprintln!("race fixture retained at {}: {error}", resolved.display());
            if !thread::panicking() {
                panic!("race fixture cleanup failed");
            }
        }
    }
}

const SOURCE: &str = r#"
fun app_main(args: List<String>) -> AppResult {
    let path = list_get(args, 0)
    let checked = sys_preflight_new_utf8(path, List<String>())
    let chunks = list_append(list_append(List<String>(), "甲😀"), "\n")
    return AppResult(exit_code: 0, stdout: "published\n", stderr: "", output: OutputPlan::NewUtf8(path, chunks, List<String>()))
}
"#;
use lyi_vm::application::{AppLimits, AppResult};
fn stage(
    fixture: &Fixture,
    limits: &AppLimits,
    control: &AppControl,
    capabilities: &AppCapabilities,
    services: &mut LocalServices<'_>,
) -> AppResult {
    let program = compile_application(SOURCE, limits, control).unwrap();
    let result = run_application(
        &program,
        &["anchor/parent/report".into()],
        services,
        AppRunOptions {
            limits,
            control,
            capabilities,
        },
    )
    .unwrap();
    assert!(
        !fixture.output().exists(),
        "preflight must not create output"
    );
    assert_eq!(result.usage.io.preflight_calls, 1);
    result
}
fn identity(path: &Path) -> os::Identity {
    use std::os::windows::fs::OpenOptionsExt;
    // Test observation explicitly allows delete sharing: the publisher's live
    // temporary has DELETE access, and observation must not block that handle.
    let file = OpenOptions::new()
        .read(true)
        .access_mode(0x80)
        .share_mode(7)
        .custom_flags(0x0220_0000)
        .open(path)
        .unwrap();
    os::snapshot(&file).unwrap().identity
}
fn assert_no_temporary(trace: &[Event]) {
    let event = trace
        .iter()
        .find(|event| event.point == Point::TemporarySynced)
        .unwrap();
    assert!(
        !event.temporary().0.exists(),
        "owned temporary link must be gone"
    );
}
fn assert_os_results(trace: &[Event], expected: &[OsResult]) {
    let results: Vec<_> = trace.iter().filter_map(|event| event.os_result).collect();
    assert_eq!(results, expected);
    assert!(
        trace
            .iter()
            .all(|event| event.state != PublicationState::PublicationUnknown),
        "known Windows outcomes must not be presented as unknown"
    );
}

#[test]
fn publication_race_held_parent_and_ancestor_prevent_directory_replacement() {
    let fixture = Fixture::new();
    let limits = development_limits();
    let control = AppControl::new(None);
    let caps = fixture.capabilities();
    let mut services = LocalServices::new(&caps, &limits, &control).unwrap();
    let app = stage(&fixture, &limits, &control, &caps, &mut services);
    let root = fixture.path.clone();
    let (result, errors, trace) = schedule(
        &[Point::ParentBound],
        &control,
        move |event, _| {
            assert_eq!(identity(&root.join("anchor/parent")), event.parent);
            let first =
                fs::rename(root.join("anchor/parent"), root.join("displaced-parent")).unwrap_err();
            let second =
                fs::rename(root.join("anchor"), root.join("displaced-anchor")).unwrap_err();
            (first.raw_os_error(), second.raw_os_error())
        },
        || services.publish(&app.output),
    );
    result.unwrap();
    assert!(matches!(errors[0].0, Some(5 | 32)));
    assert!(matches!(errors[0].1, Some(5 | 32)));
    assert_eq!(control.state(), PublicationState::Published);
    assert_eq!(fs::read(fixture.output()).unwrap(), "甲😀\n".as_bytes());
    assert_eq!(
        identity(fixture.output().parent().unwrap()),
        trace[0].parent
    );
    fixture.assert_unrelated();
    assert_no_temporary(&trace);
    assert_os_results(&trace, &[OsResult::Published]);
    assert_eq!(services.usage().cleanup_failures, 0);
    assert_eq!(services.usage().open_handles, 0);
    drop(services);
    // The same renames succeed after binding is released: failure above was
    // caused by the held handles, not an unrelated ACL or unsupported operation.
    fs::rename(
        fixture.path.join("anchor/parent"),
        fixture.path.join("displaced-parent"),
    )
    .unwrap();
    fs::rename(
        fixture.path.join("anchor"),
        fixture.path.join("displaced-anchor"),
    )
    .unwrap();
    assert_eq!(
        fs::read(fixture.path.join("displaced-parent/report")).unwrap(),
        "甲😀\n".as_bytes()
    );
}

#[test]
fn publication_race_owned_temporary_cannot_be_replaced_or_written() {
    let fixture = Fixture::new();
    let limits = development_limits();
    let control = AppControl::new(None);
    let caps = fixture.capabilities();
    let mut services = LocalServices::new(&caps, &limits, &control).unwrap();
    let app = stage(&fixture, &limits, &control, &caps, &mut services);
    let (result, errors, trace) = schedule(
        &[Point::TemporarySynced],
        &control,
        |event, _| {
            let (path, id) = event.temporary();
            assert_eq!(identity(path), *id);
            let renamed = path.with_extension("attacker");
            let rename = fs::rename(path, &renamed).unwrap_err();
            let delete = fs::remove_file(path).unwrap_err();
            let write = OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(path)
                .unwrap_err();
            assert!(!renamed.exists());
            assert_eq!(fs::read(path).unwrap(), "甲😀\n".as_bytes());
            [
                rename.raw_os_error(),
                delete.raw_os_error(),
                write.raw_os_error(),
            ]
        },
        || services.publish(&app.output),
    );
    result.unwrap();
    assert!(errors[0].iter().all(|code| matches!(code, Some(5 | 32))));
    let temporary = trace
        .iter()
        .find(|event| event.point == Point::TemporarySynced)
        .unwrap()
        .temporary();
    assert_eq!(identity(&fixture.output()), temporary.1);
    assert_eq!(control.state(), PublicationState::Published);
    assert_os_results(&trace, &[OsResult::Published]);
    assert_no_temporary(&trace);
    fixture.assert_unrelated();
    assert_eq!(services.usage().cleanup_failures, 0);
}

fn target_wins(point: Point) {
    let fixture = Fixture::new();
    let limits = development_limits();
    let control = AppControl::new(None);
    let caps = fixture.capabilities();
    let mut services = LocalServices::new(&caps, &limits, &control).unwrap();
    let app = stage(&fixture, &limits, &control, &caps, &mut services);
    let (result, created, trace) = schedule(
        &[point],
        &control,
        |event, _| {
            assert_eq!(
                event.state,
                if point == Point::BeforeAuthorize {
                    PublicationState::Pending
                } else {
                    PublicationState::Publishing
                }
            );
            let mut target = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&event.output)
                .unwrap();
            target.write_all(b"racer-owned-target").unwrap();
            target.sync_all().unwrap();
            let id = os::snapshot(&target).unwrap().identity;
            drop(target);
            id
        },
        || services.publish(&app.output),
    );
    assert!(matches!(
        result,
        Err(RunnerError::Output(OutputError::AlreadyExists(_)))
    ));
    assert_eq!(control.state(), PublicationState::Failed);
    assert!(!control.late_cancel());
    assert_eq!(identity(&fixture.output()), created[0]);
    assert_eq!(fs::read(fixture.output()).unwrap(), b"racer-owned-target");
    let results: Vec<_> = trace.iter().filter_map(|event| event.os_result).collect();
    assert!(matches!(
        results.as_slice(),
        [OsResult::Failed(Some(80 | 183))]
    ));
    assert_os_results(&trace, &results);
    assert_no_temporary(&trace);
    fixture.assert_unrelated();
    assert_eq!(
        trace
            .iter()
            .filter(|event| event.point == Point::BeforeCleanup)
            .count(),
        1
    );
    assert_eq!(services.usage().cleanup_failures, 0);
}
#[test]
fn publication_race_target_created_after_final_check_is_preserved() {
    target_wins(Point::BeforeAuthorize);
}
#[test]
fn publication_race_target_created_after_gate_is_preserved() {
    target_wins(Point::AfterAuthorize);
}

#[test]
fn publication_race_cancel_immediately_before_gate_prevents_os_publication() {
    let fixture = Fixture::new();
    let limits = development_limits();
    let control = AppControl::new(None);
    let caps = fixture.capabilities();
    let mut services = LocalServices::new(&caps, &limits, &control).unwrap();
    let app = stage(&fixture, &limits, &control, &caps, &mut services);
    let (result, _, trace) = schedule(
        &[Point::BeforeAuthorize],
        &control,
        |event, control| {
            assert_eq!(event.state, PublicationState::Pending);
            assert!(control.cancel());
        },
        || services.publish(&app.output),
    );
    assert!(matches!(
        result,
        Err(RunnerError::Application(AppFailure::Cancelled))
    ));
    assert_eq!(control.state(), PublicationState::Pending);
    assert!(!control.late_cancel());
    assert!(!fixture.output().exists());
    assert_os_results(&trace, &[]);
    assert_no_temporary(&trace);
    assert_eq!(
        trace
            .iter()
            .filter(|event| event.point == Point::BeforeCleanup)
            .count(),
        1
    );
    assert_eq!(services.usage().cleanup_failures, 0);
    fixture.assert_unrelated();
}

#[test]
fn publication_race_cancel_immediately_after_gate_is_late_and_preserves_published_fact() {
    let fixture = Fixture::new();
    let limits = development_limits();
    let control = AppControl::new(None);
    let caps = fixture.capabilities();
    let mut services = LocalServices::new(&caps, &limits, &control).unwrap();
    let app = stage(&fixture, &limits, &control, &caps, &mut services);
    let (result, _, trace) = schedule(
        &[Point::AfterAuthorize],
        &control,
        |event, control| {
            assert_eq!(event.state, PublicationState::Publishing);
            assert!(!event.late_cancel);
            assert!(!control.cancel());
            assert!(control.late_cancel());
            assert_eq!(control.checkpoint(), Ok(()));
        },
        || services.publish(&app.output),
    );
    result.unwrap();
    assert_eq!(control.state(), PublicationState::Published);
    assert!(control.late_cancel());
    assert_eq!(fs::read(fixture.output()).unwrap(), "甲😀\n".as_bytes());
    let temp = trace
        .iter()
        .find(|event| event.point == Point::TemporarySynced)
        .unwrap()
        .temporary();
    assert_eq!(identity(&fixture.output()), temp.1);
    assert_os_results(&trace, &[OsResult::Published]);
    assert!(!trace
        .iter()
        .any(|event| event.point == Point::BeforeCleanup));
    assert_no_temporary(&trace);
    fixture.assert_unrelated();
    assert_eq!(control.mark_failed(), Err(AppFailure::Lifecycle));
    assert_eq!(control.state(), PublicationState::Published);
}

#[test]
fn publication_race_readonly_own_temporary_reports_real_cleanup_failure() {
    let fixture = Fixture::new();
    let limits = development_limits();
    let control = AppControl::new(None);
    let caps = fixture.capabilities();
    let mut services = LocalServices::new(&caps, &limits, &control).unwrap();
    let app = stage(&fixture, &limits, &control, &caps, &mut services);
    let (result, _, trace) = schedule(
        &[Point::BeforeAuthorize, Point::BeforeCleanup],
        &control,
        |event, control| {
            if event.point == Point::BeforeAuthorize {
                assert!(control.cancel());
            } else {
                let path = &event.temporary().0;
                let mut permissions = fs::metadata(path).unwrap().permissions();
                permissions.set_readonly(true);
                fs::set_permissions(path, permissions).unwrap();
            }
        },
        || services.publish(&app.output),
    );
    let (path, expected_identity) = trace
        .iter()
        .find(|event| event.point == Point::TemporarySynced)
        .unwrap()
        .temporary();
    match result {
        Err(RunnerError::Cleanup {
            original,
            temporary,
            code,
            publication,
            usage,
        }) => {
            assert!(matches!(
                *original,
                RunnerError::Application(AppFailure::Cancelled)
            ));
            assert_eq!(Path::new(&temporary), path);
            assert_eq!(code, Some(5));
            assert_eq!(publication, PublicationState::Pending);
            assert_eq!(usage.cleanup_failures, 1);
        }
        other => panic!("expected actual NTFS readonly cleanup failure, got {other:?}"),
    }
    assert_eq!(control.state(), PublicationState::Pending);
    assert!(!fixture.output().exists());
    assert_os_results(&trace, &[]);
    assert_eq!(identity(path), *expected_identity);
    assert!(fs::metadata(path).unwrap().permissions().readonly());
    fixture.assert_unrelated();
    // Restore/delete only the exact test-owned residual identity. No arbitrary
    // filename or target-report cleanup is authorized by this failure path.
    assert_eq!(identity(path), *expected_identity);
    let mut permissions = fs::metadata(path).unwrap().permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions).unwrap();
    fs::remove_file(path).unwrap();
    assert!(!path.exists());
}

/// Full Qi/Windows child flows. The special schedule exists only in this test
/// binary; the shipped CLI cannot activate it by flag or environment variable.
mod continuation_pt18_faults {
    use super::*;
    use crate::{execute_phased, ExecutionPolicy, LaunchConfig, RunnerPhase};
    use std::{
        os::windows::{fs::OpenOptionsExt, process::CommandExt},
        process::{Command, Stdio},
        time::{SystemTime, UNIX_EPOCH},
    };
    const APPLICATION: &str = include_str!("../../../apps/config-checker/src/main.qi");
    const RULES: &str = "rules 1\nunknown error\napp_name | String | required | 1 | 40\nenabled | Bool | required | - | -\nretries | Int | required | 0 | 10\n";
    const GOOD: &str = "app_name = acceptance\nenabled = true\nretries = 3\n";
    const CHILD: &str =
        "publication_races::continuation_pt18_faults::continuation_pt18_fault_child";
    fn quote(text: &str) -> String {
        let mut out = String::from("\"");
        for c in text.chars() {
            match c {
                '\\' => out.push_str("\\\\"),
                '"' => out.push_str("\\\""),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
    #[derive(Debug, PartialEq, Eq)]
    struct Original {
        name: &'static str,
        id: os::Identity,
        bytes: Vec<u8>,
    }
    impl Original {
        fn capture(path: &Path, name: &'static str) -> Self {
            Self {
                name,
                id: identity(&path.join(name)),
                bytes: fs::read(path.join(name)).unwrap(),
            }
        }
        fn json(&self) -> String {
            format!(
                "{{\"name\":{},\"volume\":{},\"file_index\":{},\"complete_bytes\":{:?}}}",
                quote(self.name),
                self.id.volume,
                self.id.index,
                self.bytes
            )
        }
    }
    #[test]
    #[ignore = "parent launches a fresh owned test-only child and checks OS exit"]
    fn continuation_pt18_fault_child() {
        let path =
            fs::canonicalize(std::env::var_os("QI_PT18_TEST_ROOT").expect("parent-owned fixture"))
                .unwrap();
        let verification = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification"),
        )
        .unwrap();
        assert_eq!(path.parent(), Some(verification.as_path()));
        assert!(path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("continuation-pt18-30-fault-test-child-"));
        assert_eq!(
            fs::read_to_string(path.join("owner.txt")).unwrap(),
            std::env::var("QI_PT18_TEST_TOKEN").unwrap()
        );
        let mode = std::env::var("QI_PT18_TEST_MODE").unwrap();
        assert!(matches!(
            mode.as_str(),
            "write-clean" | "write-residual" | "cancel-before-gate" | "deadline-before-gate"
        ));
        let base = path
            .to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .unwrap()
            .to_owned();
        let deadline = if mode == "deadline-before-gate" {
            5_000
        } else {
            30_000
        };
        let (limits, control) = ExecutionPolicy {
            max_instructions: 100_000_000,
            deadline_ms: deadline,
        }
        .start();
        // The one control starts before compilation and continues through VM,
        // report write/sync, publication gate, and error reporting.
        let program = compile_application(APPLICATION, &limits, &control).unwrap();
        if mode.starts_with("write-") {
            WRITE_HANDLE_SCHEDULE.with(|slot| {
                assert!(slot.borrow().is_none());
                *slot.borrow_mut() = Some(mode == "write-clean");
            });
        }
        let events = Rc::new(RefCell::new(Vec::new()));
        let captured = events.clone();
        let schedule_mode = mode.clone();
        let guard = HookGuard::install(Box::new(move |point, context| {
            captured.borrow_mut().push(Event::capture(point, context));
            if point == Point::BeforeAuthorize {
                if schedule_mode == "cancel-before-gate" {
                    assert!(context.control.cancel());
                } else if schedule_mode == "deadline-before-gate" {
                    while context.control.checkpoint().is_ok() {
                        thread::sleep(Duration::from_millis(1));
                    }
                }
            }
        }));
        let mut phase = RunnerPhase::Load;
        let error = execute_phased(
            &program,
            LaunchConfig {
                base,
                read_files: vec!["rules.qrules".into(), "good.qcfg".into()],
                new_utf8: Some("reports/report.jsonl".into()),
                argv: vec![
                    "--rules".into(),
                    "rules.qrules".into(),
                    "--report-new".into(),
                    "reports/report.jsonl".into(),
                    "good.qcfg".into(),
                ],
            },
            &limits,
            &control,
            &mut phase,
        )
        .err()
        .expect("scheduled real failure");
        drop(guard);
        assert_eq!(phase, RunnerPhase::Publish);
        let usage = EXECUTION_USAGE
            .with(|slot| slot.borrow_mut().take())
            .expect("measured actual Qi VM result");
        assert!(usage.execution.instructions > 0);
        assert_eq!(usage.io.read_attempts, 2);
        assert_eq!(usage.io.preflight_calls, 1);
        fs::write(path.join("vm-usage.json"), format!("{{\"instructions\":{},\"read_attempts\":{},\"read_bytes\":{},\"preflight_calls\":{},\"usage_debug\":{}}}\n",usage.execution.instructions,usage.io.read_attempts,usage.io.read_bytes,usage.io.preflight_calls,quote(&format!("{usage:?}")))).unwrap();
        let trace = events.borrow();
        let created = trace
            .iter()
            .find(|event| event.point == Point::TemporaryCreated)
            .expect("real temporary created");
        let (temporary, id) = created.temporary();
        assert_eq!(control.state(), PublicationState::Pending);
        assert!(!path.join("reports/report.jsonl").exists());
        let write_os_error = WRITE_FAILURE_CODE.with(|slot| slot.borrow_mut().take());
        assert_eq!(
            write_os_error,
            if mode.starts_with("write-") {
                Some(5)
            } else {
                None
            }
        );
        match (&*mode, &error) {
            ("write-clean", RunnerError::Output(OutputError::Denied(_))) => {
                assert!(!temporary.exists())
            }
            (
                "write-residual",
                RunnerError::Cleanup {
                    original,
                    code: Some(5),
                    publication: PublicationState::Pending,
                    usage,
                    ..
                },
            ) => {
                assert!(matches!(
                    original.as_ref(),
                    RunnerError::Output(OutputError::Denied(_))
                ));
                assert_eq!(usage.cleanup_failures, 1);
                assert_eq!(identity(temporary), *id);
                assert!(fs::read(temporary).unwrap().is_empty());
            }
            ("cancel-before-gate", RunnerError::Application(AppFailure::Cancelled)) => {
                assert!(!temporary.exists())
            }
            ("deadline-before-gate", RunnerError::Application(AppFailure::DeadlineExceeded)) => {
                assert!(!temporary.exists())
            }
            _ => panic!("unexpected {mode}: {error:?}"),
        }
        assert!(!trace
            .iter()
            .any(|event| matches!(event.point, Point::AfterAuthorize | Point::OsReturned)));
        let flow = trace
            .iter()
            .map(|event| quote(&format!("{:?}", event.point)))
            .collect::<Vec<_>>()
            .join(",");
        fs::write(path.join("child-evidence.json"),format!("{{\"case\":{},\"method\":\"cfg_test_child_actual_qi_test_hook_schedule\",\"phase\":\"{phase:?}\",\"publication\":\"{:?}\",\"write_os_code\":{},\"cleanup_os_code\":{},\"error\":{},\"temporary_path\":{},\"temporary_volume\":{},\"temporary_file_index\":{},\"temporary_exists\":{},\"test_extra_handle_peak\":{},\"extra_handle_in_business_meter\":false,\"flow\":[{}],\"span\":null,\"span_reason\":\"publication-phase failure; no VM location asserted\",\"sync_fault_tested\":false,\"power_loss_tested\":false}}\n",quote(&mode),control.state(),write_os_error.map(|code| code.to_string()).unwrap_or("null".into()),if mode=="write-residual" {"5"}else{"null"},quote(&format!("{error:?}")),quote(&temporary.to_string_lossy()),id.volume,id.index,temporary.exists(),if mode.starts_with("write-"){1}else{0},flow)).unwrap();
        eprintln!(
            "test child: {error}; phase={phase:?}; publication={:?}",
            control.state()
        );
        std::process::exit(error.exit_code_at(phase, control.state()));
    }
    fn run_child(mode: &str) {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let token = format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let path = root.join(format!(
            "continuation-pt18-30-fault-test-child-{mode}-{token}"
        ));
        fs::create_dir(&path).unwrap();
        assert_eq!(path.canonicalize().unwrap().parent(), Some(root.as_path()));
        fs::create_dir(path.join("reports")).unwrap();
        fs::write(path.join("owner.txt"), &token).unwrap();
        fs::write(path.join("rules.qrules"), RULES).unwrap();
        fs::write(path.join("good.qcfg"), GOOD).unwrap();
        let before: Vec<_> = ["rules.qrules", "good.qcfg"]
            .into_iter()
            .map(|name| Original::capture(&path, name))
            .collect();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .creation_flags(0x0800_0000)
            .args([
                "--exact",
                CHILD,
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .stdin(Stdio::null())
            .env("QI_PT18_TEST_ROOT", &path)
            .env("QI_PT18_TEST_TOKEN", &token)
            .env("QI_PT18_TEST_MODE", mode);
        let output = command.output().unwrap();
        fs::write(path.join("child.stdout"), &output.stdout).unwrap();
        fs::write(path.join("child.stderr"), &output.stderr).unwrap();
        let after: Vec<_> = before
            .iter()
            .map(|old| Original::capture(&path, old.name))
            .collect();
        let temporary: Vec<_> = fs::read_dir(path.join("reports"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|entry| {
                entry
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".qi-report-")
            })
            .collect();
        let extras_closed = temporary.iter().all(|entry| {
            OpenOptions::new()
                .write(true)
                .share_mode(0)
                .open(entry)
                .is_ok()
        });
        fs::write(path.join("parent-evidence.json"),format!("{{\"case\":{},\"method\":\"cfg_test_child_actual_os_exit\",\"exit_code\":{},\"raw_child_argv\":{},\"originals_unchanged\":{},\"originals_before\":[{}],\"originals_after\":[{}],\"report_exists\":{},\"temporary_count\":{},\"extra_test_handles_after_child_exit\":0,\"exclusive_residual_open_after_child_exit\":{},\"production_cli_natural_revocation_claimed\":false}}\n",quote(mode),output.status.code().unwrap_or(-1),quote(&format!("{command:?}")),before==after,before.iter().map(Original::json).collect::<Vec<_>>().join(","),after.iter().map(Original::json).collect::<Vec<_>>().join(","),path.join("reports/report.jsonl").exists(),temporary.len(),extras_closed)).unwrap();
        println!("PT21/PT23 child evidence: {}", path.display());
        assert_eq!(
            output.status.code(),
            Some(2),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(before, after);
        assert!(!path.join("reports/report.jsonl").exists());
        assert_eq!(
            temporary.len(),
            if mode == "write-residual" { 1 } else { 0 }
        );
        assert!(extras_closed);
    }
    #[test]
    fn continuation_pt18_real_writefile_access_denied_cleans_owned_temporary_and_exits_two() {
        run_child("write-clean");
    }
    #[test]
    fn continuation_pt18_real_writefile_and_cleanup_access_denied_retains_owned_residual_exits_two()
    {
        run_child("write-residual");
    }
    #[test]
    fn continuation_pt18_cancel_at_gate_full_qi_child_exits_two() {
        run_child("cancel-before-gate");
    }
    #[test]
    fn continuation_pt18_deadline_at_gate_full_qi_child_exits_two() {
        run_child("deadline-before-gate");
    }
}

/// Real process termination acceptance stays in this cfg(test) module. The
/// ordinary executable cannot enable these hooks through flags or environment.
mod continuation_364_crashes {
    use super::*;
    use lyi_vm::application::OutputPlan;
    use std::{
        io::{BufRead, BufReader, Read},
        os::windows::process::CommandExt,
        process::{Child, Command, Stdio},
        time::{SystemTime, UNIX_EPOCH},
    };

    const APPLICATION: &str = include_str!("../../../apps/config-checker/src/main.qi");
    const RULES: &str = "rules 1\nunknown error\napp_name | String | required | 1 | 40\nenabled | Bool | required | - | -\nretries | Int | required | 0 | 10\n";
    const GOOD: &str = "app_name = acceptance\nenabled = true\nretries = 3\n";
    const READY: &str = "CONTINUATION_364_CRASH_READY";

    fn json_string(value: &str) -> String {
        // Paths below are locally generated DOS paths; use full JSON escaping
        // nevertheless so the evidence remains machine readable.
        let mut out = String::from("\"");
        for character in value.chars() {
            match character {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if c < ' ' => out.push_str(&format!("\\u{:04x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('"');
        out
    }
    fn digest(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        })
    }

    struct Original {
        name: &'static str,
        id: os::Identity,
        bytes: Vec<u8>,
    }
    impl Original {
        fn capture(path: &Path, name: &'static str) -> Self {
            Self {
                name,
                id: identity(&path.join(name)),
                bytes: fs::read(path.join(name)).unwrap(),
            }
        }
        fn json(&self) -> String {
            format!("{{\"path\":{},\"volume\":{},\"file_index\":{},\"bytes\":{},\"fnv1a64\":\"{:016x}\"}}",
                json_string(self.name), self.id.volume, self.id.index, self.bytes.len(), digest(&self.bytes))
        }
    }
    struct CrashEvidence {
        path: PathBuf,
        token: String,
        originals: Vec<Original>,
    }
    impl CrashEvidence {
        fn new(point: Point) -> Self {
            let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
            fs::create_dir_all(&root).unwrap();
            let root = fs::canonicalize(root).unwrap();
            let token = format!(
                "{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            );
            let path = root.join(format!("continuation-364-crash-{point:?}-{token}"));
            fs::create_dir(&path).unwrap();
            assert_eq!(
                fs::canonicalize(&path).unwrap().parent(),
                Some(root.as_path())
            );
            fs::create_dir(path.join("reports")).unwrap();
            fs::write(path.join("owner.txt"), &token).unwrap();
            fs::write(path.join("rules.qrules"), RULES).unwrap();
            fs::write(path.join("good.qcfg"), GOOD).unwrap();
            let originals = ["rules.qrules", "good.qcfg"]
                .into_iter()
                .map(|name| Original::capture(&path, name))
                .collect();
            Self {
                path,
                token,
                originals,
            }
        }
    }
    struct KillOnDrop(Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            if self.0.try_wait().ok().flatten().is_none() {
                let _ = self.0.kill();
                let _ = self.0.wait();
            }
        }
    }

    #[test]
    #[ignore = "only launched by the parent test with a fresh owned fixture"]
    fn continuation_364_crash_child_process() {
        let path =
            fs::canonicalize(std::env::var_os("QI_364_CRASH_ROOT").expect("owned fixture path"))
                .unwrap();
        let verification = fs::canonicalize(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification"),
        )
        .unwrap();
        assert_eq!(path.parent(), Some(verification.as_path()));
        assert!(path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("continuation-364-crash-"));
        assert_eq!(
            fs::read_to_string(path.join("owner.txt")).unwrap(),
            std::env::var("QI_364_CRASH_TOKEN").expect("owned fixture token")
        );
        let point = match std::env::var("QI_364_CRASH_POINT").unwrap().as_str() {
            "TemporarySynced" => Point::TemporarySynced,
            "AfterAuthorize" => Point::AfterAuthorize,
            "OsReturned" => Point::OsReturned,
            other => panic!("unsupported test-only point: {other}"),
        };
        let base = path
            .to_str()
            .unwrap()
            .strip_prefix(r"\\?\")
            .unwrap()
            .to_owned();
        let limits = development_limits();
        let control = AppControl::new(None);
        let capabilities = AppCapabilities::new(
            base,
            vec!["rules.qrules".into(), "good.qcfg".into()],
            Some("reports/report.jsonl".into()),
        );
        let program = compile_application(APPLICATION, &limits, &control).unwrap();
        let mut services = LocalServices::new(&capabilities, &limits, &control).unwrap();
        let result = run_application(
            &program,
            &[
                "--rules".into(),
                "rules.qrules".into(),
                "--report-new".into(),
                "reports/report.jsonl".into(),
                "good.qcfg".into(),
            ],
            &mut services,
            AppRunOptions {
                limits: &limits,
                control: &control,
                capabilities: &capabilities,
            },
        )
        .unwrap();
        assert_eq!(result.exit_code, 0);
        assert_eq!(result.usage.io.preflight_calls, 1);
        assert!(!path.join("reports/report.jsonl").exists());
        let expected = match &result.output {
            OutputPlan::NewUtf8 { chunks, .. } => chunks.concat(),
            OutputPlan::None => panic!("actual Qi product produced no report"),
        };
        fs::write(path.join("expected-report.jsonl"), expected.as_bytes()).unwrap();
        let checkpoint_root = path.clone();
        let _guard = HookGuard::install(Box::new(move |observed, context| {
            if observed != point {
                return;
            }
            if point == Point::OsReturned {
                assert_eq!(context.os_result, Some(OsResult::Published));
            }
            let event = Event::capture(observed, context);
            let (temporary, temporary_identity) = event.temporary();
            let name = temporary.file_name().unwrap().to_str().unwrap();
            fs::write(
                checkpoint_root.join("ready.tsv"),
                format!(
                    "{observed:?}\t{:?}\t{name}\t{}\t{}\t{}\t{}\t{:?}\n",
                    event.state,
                    temporary_identity.volume,
                    temporary_identity.index,
                    event.parent.volume,
                    event.parent.index,
                    event.os_result
                ),
            )
            .unwrap();
            let mut checkpoint = File::create(checkpoint_root.join("checkpoint.json")).unwrap();
            write!(checkpoint,
                "{{\"point\":\"{observed:?}\",\"publication_observed\":\"{:?}\",\"os_result\":{},\"parent_volume\":{},\"parent_file_index\":{},\"temporary_name\":{},\"temporary_volume\":{},\"temporary_file_index\":{}}}\n",
                event.state, json_string(&format!("{:?}", event.os_result)), event.parent.volume,
                event.parent.index, json_string(name), temporary_identity.volume, temporary_identity.index).unwrap();
            checkpoint.sync_all().unwrap();
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "{READY}").unwrap();
            stdout.flush().unwrap();
            drop(stdout);
            // Kept open by the parent until actual TerminateProcess through
            // Child::kill. No sleep determines the publication interleaving.
            let mut forbidden_resume = [0u8; 1];
            std::io::stdin()
                .read_exact(&mut forbidden_resume)
                .expect("parent must terminate at checkpoint");
            panic!("parent resumed a crash-only child");
        }));
        services.publish(&result.output).unwrap();
        panic!("child passed the requested crash boundary");
    }

    fn terminate_at(point: Point) {
        let evidence = CrashEvidence::new(point);
        let stderr = File::create(evidence.path.join("child-stderr.txt")).unwrap();
        let mut child = KillOnDrop(Command::new(std::env::current_exe().unwrap())
            .creation_flags(0x0800_0000)
            .args(["--exact", "publication_races::continuation_364_crashes::continuation_364_crash_child_process",
                "--ignored", "--nocapture", "--test-threads=1"])
            .env("QI_364_CRASH_ROOT", &evidence.path)
            .env("QI_364_CRASH_TOKEN", &evidence.token)
            .env("QI_364_CRASH_POINT", format!("{point:?}"))
            .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::from(stderr))
            .spawn().unwrap());
        let stdout = child.0.stdout.take().unwrap();
        let (send_ready, receive_ready) = mpsc::sync_channel(1);
        let reader = thread::spawn(move || {
            let mut transcript = String::new();
            let mut sent = false;
            for line in BufReader::new(stdout).lines() {
                let line = line.unwrap();
                transcript.push_str(&line);
                transcript.push('\n');
                if !sent && line.contains(READY) {
                    send_ready.send(Ok(())).unwrap();
                    sent = true;
                }
            }
            if !sent {
                let _ = send_ready.send(Err(transcript.clone()));
            }
            transcript
        });
        receive_ready
            .recv_timeout(Duration::from_secs(45))
            .expect("test child did not reach the exact publication checkpoint")
            .expect("test child exited before checkpoint; inspect retained child-stderr.txt");
        let ready = fs::read_to_string(evidence.path.join("ready.tsv")).unwrap();
        let fields: Vec<_> = ready.trim_end().split('\t').collect();
        assert_eq!(fields.len(), 8);
        assert_eq!(fields[0], format!("{point:?}"));
        assert_eq!(
            fields[1],
            if point == Point::TemporarySynced {
                "Pending"
            } else {
                "Publishing"
            }
        );
        let name = fields[2];
        assert!(name.starts_with(".qi-report-") && name.ends_with(".tmp"));
        assert!(!name.contains(['/', '\\']));
        let temporary = evidence.path.join("reports").join(name);
        let output = evidence.path.join("reports/report.jsonl");
        let temporary_identity = os::Identity {
            volume: fields[3].parse().unwrap(),
            index: fields[4].parse().unwrap(),
        };
        let parent_identity = os::Identity {
            volume: fields[5].parse().unwrap(),
            index: fields[6].parse().unwrap(),
        };
        assert_eq!(identity(&evidence.path.join("reports")), parent_identity);
        let expected = fs::read(evidence.path.join("expected-report.jsonl")).unwrap();
        let published = point == Point::OsReturned;
        assert_eq!(output.exists(), published);
        assert_eq!(temporary.exists(), !published);
        let physical = if published { &output } else { &temporary };
        assert_eq!(identity(physical), temporary_identity);
        assert_eq!(fs::read(physical).unwrap(), expected);
        // The test deliberately kills the real process instead of unwinding it:
        // cleanup code and Drop cannot manufacture a successful crash recovery.
        child.0.kill().unwrap();
        let status = child.0.wait().unwrap();
        let transcript = reader.join().unwrap();
        fs::write(evidence.path.join("child-stdout.txt"), transcript).unwrap();
        let originals_after: Vec<_> = evidence
            .originals
            .iter()
            .map(|original| Original::capture(&evidence.path, original.name))
            .collect();
        let originals_unchanged = evidence
            .originals
            .iter()
            .zip(&originals_after)
            .all(|(before, after)| before.id == after.id && before.bytes == after.bytes);
        let output_exists = output.exists();
        let temporary_exists = temporary.exists();
        let physical_after = if output_exists {
            Some(&output)
        } else if temporary_exists {
            Some(&temporary)
        } else {
            None
        };
        let physical_id = physical_after.map(|path| identity(path));
        let complete = physical_after
            .map(|path| fs::read(path).unwrap() == expected)
            .unwrap_or(false);
        let before_json = evidence
            .originals
            .iter()
            .map(Original::json)
            .collect::<Vec<_>>()
            .join(",");
        let after_json = originals_after
            .iter()
            .map(Original::json)
            .collect::<Vec<_>>()
            .join(",");
        fs::write(evidence.path.join("evidence.json"), format!(
            "{{\"schema\":\"qi-continuation-364-failure-1\",\"case\":\"process_termination_{point:?}\",\"method\":\"cfg_test_child_actual_qi_and_windows_io_parent_kill\",\"point\":\"{point:?}\",\"publication_observed_before_kill\":{},\"exit_code\":{},\"report_exists\":{},\"temporary_exists\":{},\"temporary_name\":{},\"physical_report_complete\":{},\"physical_identity_preserved\":{},\"originals_unchanged\":{},\"originals_before\":[{}],\"originals_after\":[{}],\"automatic_crash_cleanup_claimed\":false,\"power_loss_durability_tested\":false}}\n",
            json_string(fields[1]), status.code().map(|code| code.to_string()).unwrap_or("null".into()),
            output_exists, temporary_exists, json_string(name), complete,
            physical_id == Some(temporary_identity), originals_unchanged, before_json, after_json)).unwrap();
        println!("continuation-364 evidence: {}", evidence.path.display());
        assert!(!status.success(), "child must have been terminated");
        assert!(
            originals_unchanged,
            "original rules/input identity and complete contents must survive"
        );
        assert_eq!(identity(&evidence.path.join("reports")), parent_identity);
        assert_eq!(output_exists, published);
        assert_eq!(
            temporary_exists, !published,
            "record actual residual; no DELETE_ON_CLOSE is enabled"
        );
        assert_eq!(physical_id, Some(temporary_identity));
        assert!(complete);
        // Retain the uniquely owned evidence directory and any crash residual.
        // No recursive deletion or recovery against a name-only path occurs.
    }

    #[test]
    fn continuation_364_crash_after_temporary_sync_keeps_complete_owned_residual() {
        terminate_at(Point::TemporarySynced);
    }
    #[test]
    fn continuation_364_crash_after_authorization_has_no_final_report() {
        terminate_at(Point::AfterAuthorize);
    }
    #[test]
    fn continuation_364_crash_after_os_rename_preserves_complete_final_report() {
        terminate_at(Point::OsReturned);
    }
}
