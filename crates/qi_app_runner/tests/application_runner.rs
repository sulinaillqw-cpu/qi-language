use qi_app_runner::{
    local_io::{validate_absolute_base, validate_capability_path},
    parse_launch,
};
use std::ffi::OsString;

fn parse(args: &[&str]) -> Result<qi_app_runner::LaunchConfig, qi_app_runner::RunnerError> {
    parse_launch(args.iter().map(OsString::from))
}
#[test]
fn exact_boundary_preserves_business_tokens() {
    let config = parse(&[
        "--app-base",
        "F:\\应用😀",
        "--allow-read-file",
        "rules",
        "--allow-read-file",
        "rules",
        "--allow-new-utf8",
        "report",
        "--",
        "",
        "--",
        "--rules",
        "甲",
    ])
    .unwrap();
    assert_eq!(config.argv, ["", "--", "--rules", "甲"]);
    assert_eq!(config.read_files, ["rules", "rules"]);
}
#[test]
fn malformed_runner_flags_are_rejected() {
    for args in [
        vec!["--app-base", "F:\\tmp"],
        vec!["--"],
        vec!["--app-base=F:\\tmp", "--"],
        vec!["--app-base", "F:\\tmp", "--app-base", "F:\\tmp", "--"],
        vec!["--app-base", "--", "--"],
        vec!["--app-base", "F:\\tmp", "naked", "--"],
        vec![
            "--app-base",
            "F:\\tmp",
            "--allow-new-utf8",
            "x",
            "--allow-new-utf8",
            "y",
            "--",
        ],
    ] {
        assert!(parse(&args).is_err(), "{args:?}");
    }
}
#[test]
fn raw_limits_apply_before_deduplication() {
    let mut args = vec![OsString::from("--app-base"), OsString::from("F:\\tmp")];
    for _ in 0..128 {
        args.extend([OsString::from("--allow-read-file"), OsString::from("same")]);
    }
    args.push(OsString::from("--"));
    assert!(parse_launch(args).is_err());
    assert!(parse_launch([OsString::from("x".repeat(65_537))]).is_err());
}
#[test]
fn restrictive_windows_lexical_paths() {
    assert!(validate_absolute_base("F:\\应用😀").is_ok());
    for path in ["..\\rules", "输入😀.txt", "e\u{301}.txt", "sub/../input"] {
        assert!(
            validate_capability_path("F:\\应用😀", path).is_ok(),
            "{path}"
        );
    }
    for path in [
        "F:relative",
        "\\root",
        "\\\\host\\share\\x",
        "F:\\..\\escape",
        "name:ads",
        "NUL.txt",
        "a.",
        "a ",
        "LONGNA~1",
        "é.txt",
        "K.txt",
        "CONIN$",
        "LPT¹.log",
    ] {
        assert!(
            validate_capability_path("F:\\应用😀", path).is_err(),
            "{path}"
        );
    }
}

#[cfg(windows)]
mod windows_tests {
    use super::*;
    use lyi_vm::application::{AppControl, AppFailure, OutputError, PublicationState};
    use qi_app_runner::{
        compile_application, development_limits, execute, LaunchConfig, RunnerError,
    };
    use std::{
        fs,
        path::{Component, PathBuf, Prefix},
        sync::atomic::{AtomicU64, Ordering},
    };
    struct Scratch {
        path: PathBuf,
        parent: PathBuf,
        name: String,
    }
    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let name = format!(
                "qi-app-runner-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let path = std::env::temp_dir().join(&name);
            fs::create_dir(&path).unwrap();
            // Expand temporary-directory 8.3 aliases before capability validation.
            let path = path.canonicalize().unwrap();
            let path = match path.components().next() {
                Some(Component::Prefix(prefix))
                    if matches!(prefix.kind(), Prefix::VerbatimDisk(_)) =>
                {
                    PathBuf::from(path.to_str().unwrap().strip_prefix(r"\\?\").unwrap())
                }
                _ => path,
            };
            let parent = path.parent().unwrap().to_path_buf();
            Self { path, parent, name }
        }
        fn config(&self, reads: &[&str], output: Option<&str>, argv: &[&str]) -> LaunchConfig {
            LaunchConfig {
                base: self.path.to_str().unwrap().into(),
                read_files: reads.iter().map(|s| (*s).into()).collect(),
                new_utf8: output.map(str::to_owned),
                argv: argv.iter().map(|s| (*s).into()).collect(),
            }
        }
    }
    impl Drop for Scratch {
        fn drop(&mut self) {
            assert_eq!(self.path.parent(), Some(self.parent.as_path()));
            assert_eq!(self.path.file_name().unwrap(), self.name.as_str());
            let _ = fs::remove_dir_all(&self.path);
        }
    }
    const READ: &str = r#"
fun category(error: IoError) -> String {
    match error {
        IoError::NotFound(_) => { return "NotFound" }
        IoError::Denied(_) => { return "Denied" }
        IoError::InvalidPath(_) => { return "InvalidPath" }
        IoError::UnsupportedPath(_) => { return "UnsupportedPath" }
        IoError::NotRegularFile(_) => { return "NotRegularFile" }
        IoError::Changed(_) => { return "Changed" }
        IoError::InvalidUtf8(_, _) => { return "InvalidUtf8" }
        IoError::TooLarge(_) => { return "TooLarge" }
        IoError::IoFailure(_, _) => { return "IoFailure" }
    }
}
fun app_main(args: List<String>) -> AppResult {
    let result = sys_read_utf8(list_get(args, 0))
    match result {
        ReadText::Ok(text) => { return AppResult(exit_code: 0, stdout: text, stderr: "", output: OutputPlan::None) }
        ReadText::Err(error) => { return AppResult(exit_code: 0, stdout: category(error), stderr: "", output: OutputPlan::None) }
    }
}
"#;
    const WRITE: &str = r#"
fun app_main(args: List<String>) -> AppResult {
    let path = list_get(args, 0)
    let checked = sys_preflight_new_utf8(path, List<String>())
    let chunks = list_append(list_append(List<String>(), "甲😀"), "\n")
    return AppResult(exit_code: 0, stdout: "done", stderr: "", output: OutputPlan::NewUtf8(path, chunks, List<String>()))
}
"#;
    #[test]
    fn rejects_unpaired_utf16_args() {
        use std::os::windows::ffi::OsStringExt;
        assert!(parse_launch([OsString::from_wide(&[0xd800])]).is_err());
    }
    #[test]
    fn allowed_missing_is_not_found_and_ungranted_has_no_metadata_probe() {
        let scratch = Scratch::new();
        let limits = development_limits();
        let control = AppControl::new(None);
        let program = compile_application(READ, &limits, &control).unwrap();
        let allowed = execute(
            &program,
            scratch.config(&["missing\\input"], None, &["missing\\input"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(allowed.result.stdout, "NotFound");
        let denied = execute(
            &program,
            scratch.config(&[], None, &["ungranted\\input"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(denied.result.stdout, "Denied");
        assert_eq!(denied.result.usage.io.metadata_ops, 0);
        assert_eq!(denied.result.usage.io.read_bytes, 0);
    }
    #[test]
    fn reads_strict_utf8_and_enforces_file_size() {
        let scratch = Scratch::new();
        fs::write(scratch.path.join("输入😀"), "a\r\n甲😀").unwrap();
        fs::write(scratch.path.join("bad"), [0xff, 0xfe]).unwrap();
        fs::create_dir(scratch.path.join("directory")).unwrap();
        let mut limits = development_limits();
        let control = AppControl::new(None);
        let program = compile_application(READ, &limits, &control).unwrap();
        let result = execute(
            &program,
            scratch.config(&["输入😀"], None, &["输入😀"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(result.result.stdout, "a\r\n甲😀");
        let result = execute(
            &program,
            scratch.config(&["bad"], None, &["bad"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(result.result.stdout, "InvalidUtf8");
        let result = execute(
            &program,
            scratch.config(&["directory"], None, &["directory"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(result.result.stdout, "NotRegularFile");
        limits.max_file_bytes = 1;
        let result = execute(
            &program,
            scratch.config(&["bad"], None, &["bad"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(result.result.stdout, "TooLarge");
    }
    #[test]
    fn real_preflight_is_required_before_first_read() {
        let scratch = Scratch::new();
        let limits = development_limits();
        let control = AppControl::new(None);
        let forged = READ.replace(
            "let result =",
            "let forged = OutputPreflight::Clear\n    let result =",
        );
        let program = compile_application(&forged, &limits, &control).unwrap();
        let error = execute(
            &program,
            scratch.config(&["input"], Some("report"), &["input"]),
            &limits,
            &control,
        )
        .err()
        .unwrap();
        assert!(matches!(
            error,
            RunnerError::Application(ref failure) if matches!(failure.root_cause(), AppFailure::OutputPreflightRequired)
        ));
        assert!(!scratch.path.join("report").exists());
    }
    #[test]
    fn publishes_exact_chunks_once_without_overwriting() {
        let scratch = Scratch::new();
        let limits = development_limits();
        let control = AppControl::new(None);
        let program = compile_application(WRITE, &limits, &control).unwrap();
        let outcome = execute(
            &program,
            scratch.config(&[], Some("报告😀"), &["报告😀"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(outcome.publication, PublicationState::Published);
        assert_eq!(
            fs::read(scratch.path.join("报告😀")).unwrap(),
            "甲😀\n".as_bytes()
        );
        assert_eq!(outcome.result.stdout, "done");
        let next = AppControl::new(None);
        assert!(matches!(
            execute(
                &program,
                scratch.config(&[], Some("报告😀"), &["报告😀"]),
                &limits,
                &next
            ),
            Err(RunnerError::Output(OutputError::AlreadyExists(_)))
        ));
        assert_eq!(
            fs::read(scratch.path.join("报告😀")).unwrap(),
            "甲😀\n".as_bytes()
        );
    }
    #[test]
    fn full_read_allowlist_and_hardlinks_are_protected() {
        let scratch = Scratch::new();
        let limits = development_limits();
        let control = AppControl::new(None);
        let program = compile_application(WRITE, &limits, &control).unwrap();
        let missing = execute(
            &program,
            scratch.config(&["same"], Some("same"), &["same"]),
            &limits,
            &control,
        );
        assert!(matches!(
            missing,
            Err(RunnerError::Output(OutputError::ProtectedPath(_)))
        ));
        fs::write(scratch.path.join("input"), "original").unwrap();
        fs::hard_link(scratch.path.join("input"), scratch.path.join("alias")).unwrap();
        let hardlink = execute(
            &program,
            scratch.config(&["input"], Some("alias"), &["alias"]),
            &limits,
            &control,
        );
        assert!(matches!(
            hardlink,
            Err(RunnerError::Output(OutputError::ProtectedPath(_)))
        ));
        assert_eq!(fs::read(scratch.path.join("input")).unwrap(), b"original");
    }
    #[test]
    fn cancellation_prevents_startup_and_publication() {
        let scratch = Scratch::new();
        let limits = development_limits();
        let control = AppControl::new(None);
        let program = compile_application(WRITE, &limits, &control).unwrap();
        control.cancel();
        assert!(matches!(
            execute(
                &program,
                scratch.config(&[], Some("report"), &["report"]),
                &limits,
                &control
            ),
            Err(RunnerError::Application(AppFailure::Cancelled))
        ));
        assert!(!scratch.path.join("report").exists());
    }
    #[test]
    fn successful_preflight_creates_nothing_and_allows_reading() {
        let scratch = Scratch::new();
        fs::write(scratch.path.join("input"), "unchanged").unwrap();
        let limits = development_limits();
        let control = AppControl::new(None);
        let source = READ.replace(
            "let result =",
            "let checked = sys_preflight_new_utf8(\"report\", List<String>())\n    let result =",
        );
        let program = compile_application(&source, &limits, &control).unwrap();
        let result = execute(
            &program,
            scratch.config(&["input"], Some("report"), &["input"]),
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(result.result.stdout, "unchanged");
        assert_eq!(result.result.usage.io.preflight_calls, 1);
        assert_eq!(control.state(), PublicationState::Pending);
        assert_eq!(result.local_io.open_handles, 0);
        assert_eq!(fs::read_dir(&scratch.path).unwrap().count(), 1);
        assert_eq!(fs::read(scratch.path.join("input")).unwrap(), b"unchanged");
    }
    #[test]
    fn backend_rejects_identical_but_distinct_capability_instance() {
        use lyi_vm::application::{run_application, AppCapabilities, AppRunOptions};
        let scratch = Scratch::new();
        let limits = development_limits();
        let control = AppControl::new(None);
        let program = compile_application(READ, &limits, &control).unwrap();
        let caps = AppCapabilities::new(
            scratch.path.to_str().unwrap().into(),
            vec!["input".into()],
            None,
        );
        let other = AppCapabilities::new(
            scratch.path.to_str().unwrap().into(),
            vec!["input".into()],
            None,
        );
        let mut services =
            qi_app_runner::local_io::LocalServices::new(&caps, &limits, &control).unwrap();
        let error = run_application(
            &program,
            &["input".into()],
            &mut services,
            AppRunOptions {
                limits: &limits,
                control: &control,
                capabilities: &other,
            },
        )
        .unwrap_err();
        assert_eq!(error.root_cause(), &AppFailure::InvalidCapabilities);
        assert!(error.usage().is_some());
        assert_eq!(services.usage().read_attempts, 0);
    }
    #[test]
    fn bounded_compilation_and_expired_control_fail_before_execution() {
        let mut limits = development_limits();
        let control = AppControl::new(None);
        limits.max_source_bytes = 1;
        assert!(matches!(
            compile_application(READ, &limits, &control),
            Err(RunnerError::Application(AppFailure::Limit("source_bytes")))
        ));
        limits.max_source_bytes = 1_000_000;
        limits.max_compile_work = 1;
        assert!(matches!(
            compile_application(READ, &limits, &control),
            Err(RunnerError::Application(AppFailure::Limit("compile_work")))
        ));
        let expired = AppControl::new(Some(std::time::Instant::now()));
        assert!(matches!(
            compile_application(READ, &limits, &expired),
            Err(RunnerError::Application(AppFailure::DeadlineExceeded))
        ));
    }
}
