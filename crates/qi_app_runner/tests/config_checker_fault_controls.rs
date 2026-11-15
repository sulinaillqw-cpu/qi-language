#![cfg(windows)]
//! PT21/PT23: actual verified Qi, official CLI controls and local Windows I/O.
use lyi_build::*;
use lyi_bytecode::{
    schema::{ListSchemaLimits, RawDeclKind, SchemaLimits},
    PreparationLimits,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::application::{AppControl, AppFailure, PublicationState};
use qi_app_runner::{
    compile_application, development_limits, execute, execute_phased, parse_command,
    parse_controlled_command, parse_launch, ExecutionPolicy, FailureSources, LaunchConfig,
    RunnerError, RunnerPhase,
};
use std::{
    ffi::{c_void, OsString},
    fs::{self, File},
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const RULES: &str = "rules 1\nunknown error\napp_name | String | required | 1 | 40\nenabled | Bool | required | - | -\nretries | Int | required | 0 | 10\n";
const GOOD: &str = "app_name = acceptance\nenabled = true\nretries = 3\n";
const LOOP: &str = "fun app_main(args: List<String>) -> AppResult {\n while list_length(args) == 0 { }\n return AppResult(exit_code: 0, stdout: \"\", stderr: \"\", output: OutputPlan::None)\n}\n";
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
#[repr(C)]
#[derive(Default)]
struct Information {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    high: u32,
    low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut Information) -> i32;
}
#[derive(Debug, PartialEq, Eq)]
struct Original {
    name: String,
    volume: u32,
    index: u64,
    bytes: Vec<u8>,
}
impl Original {
    fn capture(base: &Path, name: &str) -> Self {
        let file = File::open(base.join(name)).unwrap();
        let mut info = Information::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
            0
        );
        Self {
            name: name.into(),
            volume: info.volume,
            index: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
            bytes: fs::read(base.join(name)).unwrap(),
        }
    }
    fn json(&self) -> String {
        format!(
            "{{\"name\":{},\"volume\":{},\"file_index\":{},\"complete_bytes\":{:?}}}",
            quote(&self.name),
            self.volume,
            self.index,
            self.bytes
        )
    }
}
struct Evidence {
    path: PathBuf,
    originals: Vec<Original>,
}
impl Evidence {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join(format!(
            "continuation-pt18-30-fault-{label}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        assert_eq!(path.canonicalize().unwrap().parent(), Some(root.as_path()));
        fs::create_dir(path.join("reports")).unwrap();
        fs::write(path.join("rules.qrules"), RULES).unwrap();
        fs::write(path.join("good.qcfg"), GOOD).unwrap();
        fs::write(
            path.join("declared-source.qi"),
            "DECLARED PATH MUST NEVER BE READ AS SOURCE TEXT\n",
        )
        .unwrap();
        let originals = ["rules.qrules", "good.qcfg", "declared-source.qi"]
            .iter()
            .map(|n| Original::capture(&path, n))
            .collect();
        Self { path, originals }
    }
    fn base(&self) -> &str {
        self.path.to_str().unwrap().strip_prefix(r"\\?\").unwrap()
    }
    fn config(&self) -> LaunchConfig {
        LaunchConfig {
            base: self.base().into(),
            read_files: vec![],
            new_utf8: Some("reports/report.jsonl".into()),
            argv: vec![],
        }
    }
    fn command(
        &self,
        controls: &[&str],
        artifact: Option<&Path>,
        grant: Option<&str>,
        report: &str,
    ) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qi-config-check"));
        command.creation_flags(0x0800_0000);
        command.stdin(Stdio::null());
        command.arg("--app-base").arg(self.base()).args(controls);
        if let Some(path) = artifact {
            command.arg("--artifact").arg(
                path.to_str()
                    .unwrap()
                    .strip_prefix(r"\\?\")
                    .unwrap_or(path.to_str().unwrap()),
            );
        }
        if artifact.is_none() {
            command.args([
                "--allow-read-file",
                "rules.qrules",
                "--allow-read-file",
                "good.qcfg",
            ]);
        }
        if let Some(path) = grant {
            command.args(["--allow-new-utf8", path]);
        }
        command.arg("--");
        if artifact.is_none() {
            command.args([
                "--rules",
                "rules.qrules",
                "--report-new",
                report,
                "good.qcfg",
            ]);
        }
        command
    }
    fn record(&self, label: &str, command: &Command, output: &Output, facts: &str) {
        fs::write(self.path.join(format!("{label}.stdout")), &output.stdout).unwrap();
        fs::write(self.path.join(format!("{label}.stderr")), &output.stderr).unwrap();
        let after: Vec<_> = self
            .originals
            .iter()
            .map(|o| Original::capture(&self.path, &o.name))
            .collect();
        let before_json = self
            .originals
            .iter()
            .map(Original::json)
            .collect::<Vec<_>>()
            .join(",");
        let after_json = after
            .iter()
            .map(Original::json)
            .collect::<Vec<_>>()
            .join(",");
        let args = command
            .get_args()
            .map(|arg| quote(&arg.to_string_lossy()))
            .collect::<Vec<_>>()
            .join(",");
        fs::write(self.path.join(format!("{label}.json")),format!("{{\"case\":{},\"method\":\"production_cli_actual_qi\",\"raw_argv\":[{}],\"exit_code\":{},\"report_exists\":{},\"originals_unchanged\":{},\"originals_before\":[{}],\"originals_after\":[{}],{facts}}}\n",quote(label),args,output.status.code().map(|n|n.to_string()).unwrap_or("null".into()),self.path.join("reports/report.jsonl").exists(),self.originals==after,before_json,after_json)).unwrap();
        assert_eq!(self.originals, after);
        println!("PT21/PT23 evidence: {}", self.path.display());
    }
    fn artifact(&self, source: &str) -> PathBuf {
        let program =
            compile_application(source, &development_limits(), &AppControl::new(None)).unwrap();
        let unknown = Span::empty(SourceId::new(u32::MAX), 0);
        let types = (0..program.program().schema().unwrap().declaration_count())
            .map(|index| {
                let (_, decl) = program
                    .program()
                    .schema()
                    .unwrap()
                    .declaration_at(index)
                    .unwrap();
                let members = match &decl.kind {
                    RawDeclKind::Struct(fields) => fields
                        .iter()
                        .map(|_| ArtifactMemberSpans {
                            span: unknown,
                            payloads: vec![],
                        })
                        .collect(),
                    RawDeclKind::Enum(variants) => variants
                        .iter()
                        .map(|v| ArtifactMemberSpans {
                            span: unknown,
                            payloads: vec![unknown; v.payloads.len()],
                        })
                        .collect(),
                    RawDeclKind::Function { .. } => Vec::new(),
                };
                ArtifactTypeSpans {
                    declaration: unknown,
                    members,
                }
            })
            .collect();
        let metadata = ArtifactMetadata {
            sources: vec![ArtifactSource {
                id: SourceId::new(0),
                path: format!("{}\\declared-source.qi", self.base()),
                utf8_bytes: source.len() as u32,
            }],
            types,
        };
        let policy = Policy::new();
        let bytes = encode_artifact(&program, &metadata, &policy.options()).unwrap();
        let path = self.path.join("actual-v11.qia");
        fs::write(&path, bytes).unwrap();
        path
    }
}
struct Always;
impl CodecControl for Always {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}
struct Policy {
    codec: CodecLimits,
    schema: SchemaLimits,
    lists: ListSchemaLimits,
    preparation: PreparationLimits,
}
impl Policy {
    fn new() -> Self {
        Self {
            codec: CodecLimits {
                max_file_bytes: 16 * 1_048_576,
                max_sources: 100,
                max_source_path_bytes: 4096,
                max_declared_source_bytes: 4 * 1_048_576,
                max_one_text_bytes: 1_048_576,
                max_text_bytes: 16 * 1_048_576,
                max_named_types: 4096,
                max_list_types: 4096,
                max_members: 65_536,
                max_functions: 4096,
                max_parameters: 262_144,
                max_locals: 262_144,
                max_instructions: 1_000_000,
                max_workspace_bytes: 512 * 1_048_576,
                max_work: 100_000_000,
                max_legacy_cells: 1_000_000,
                checkpoint_bytes: 256,
            },
            schema: SchemaLimits {
                max_declarations: 4096,
                max_fields_per_struct: 4096,
                max_variants_per_enum: 4096,
                max_payloads_per_variant: 4096,
                max_total_members: 65_536,
                max_name_bytes: 4096,
                max_total_name_bytes: 1_048_576,
                max_depth: 128,
                max_validation_work: 100_000_000,
            },
            lists: ListSchemaLimits {
                max_raw_list_descriptors: 65_536,
                max_list_descriptors: 65_536,
                max_combined_type_nodes: 131_072,
                max_combined_type_edges: 262_144,
                max_combined_type_depth: 128,
                max_list_resolution_work: 100_000_000,
            },
            preparation: PreparationLimits {
                max_functions: 4096,
                max_instructions: 1_000_000,
                max_type_slots: 262_144,
                max_stack_depth: 16_384,
                max_pending_nodes: 262_144,
                max_input_text_bytes: 16 * 1_048_576,
                max_saved_state_slots: 16_777_216,
                max_workspace_bytes: 512 * 1_048_576,
                max_work: 100_000_000,
            },
        }
    }
    fn options(&self) -> CodecOptions<'_> {
        CodecOptions {
            limits: &self.codec,
            schema: &self.schema,
            lists: &self.lists,
            preparation: &self.preparation,
            control: &Always,
        }
    }
}
fn parse(args: &[&str]) -> Result<qi_app_runner::ControlledLaunchCommand, RunnerError> {
    parse_controlled_command(args.iter().map(OsString::from))
}
fn measured(error: &RunnerError, expected: &str) -> (Span, u64) {
    let RunnerError::Application(failure) = error else {
        panic!("{error:?}")
    };
    assert!(format!("{failure:?}").contains(expected), "{failure:?}");
    let span = match failure {
        AppFailure::Execution { span, .. } | AppFailure::Interrupted { span, .. } => {
            span.expect("real VM span")
        }
        _ => panic!("not measured: {failure:?}"),
    };
    let instructions = failure.usage().unwrap().execution.instructions;
    assert!(instructions > 0);
    (span, instructions)
}

#[test]
fn official_controls_are_downward_only_and_legacy_parsers_keep_their_contract() {
    let parsed = parse(&["--app-base", r"F:\fixture", "--"]).unwrap();
    assert_eq!(parsed.policy, ExecutionPolicy::default());
    for (flag, ceiling) in [
        ("--max-instructions", "100000000"),
        ("--deadline-ms", "30000"),
    ] {
        for value in ["0", "1", ceiling] {
            let args = ["--app-base", r"F:\fixture", flag, value, "--"];
            assert!(parse(&args).is_ok());
            assert!(parse_launch(args.iter().map(OsString::from)).is_err());
            assert!(parse_command(args.iter().map(OsString::from)).is_err());
        }
        for value in [
            "-1",
            "+1",
            "0x10",
            "1.0",
            " 1",
            "1 ",
            "１",
            "18446744073709551616",
            "999999999999999999999999999999999999",
        ] {
            assert!(parse(&["--app-base", r"F:\fixture", flag, value, "--"]).is_err());
        }
        assert!(parse(&["--app-base", r"F:\fixture", flag, "1", flag, "1", "--"]).is_err());
    }
    assert!(parse(&[
        "--app-base",
        r"F:\fixture",
        "--max-instructions",
        "100000001",
        "--"
    ])
    .is_err());
    assert!(parse(&["--app-base", r"F:\fixture", "--deadline-ms", "30001", "--"]).is_err());
    assert!(parse(&["--app-base", r"F:\fixture", "--deadline-ms", "--"]).is_err());
    let after = parse(&["--app-base", r"F:\fixture", "--", "--deadline-ms", "0"]).unwrap();
    assert_eq!(after.policy, ExecutionPolicy::default());
    assert_eq!(after.command.config.argv, ["--deadline-ms", "0"]);
    let oversized = vec![
        OsString::from("--max-instructions"),
        OsString::from("0".repeat(65_537)),
    ];
    assert!(matches!(
        parse_controlled_command(oversized),
        Err(RunnerError::Arguments("raw argument bytes exceeded"))
    ));
    let too_many = (0..257).map(|_| OsString::from("--deadline-ms"));
    assert!(matches!(
        parse_controlled_command(too_many),
        Err(RunnerError::Arguments("too many raw arguments"))
    ));
}

#[test]
fn runtime_assert_and_index_errors_have_measured_spans_and_cli_exit_two() {
    for (label, statement, expected) in [
        ("assert", "assert(false)", "AssertionFailed"),
        (
            "index",
            "let value = list_get(List<Int>(), 0)",
            "ListIndexOutOfBounds",
        ),
    ] {
        let e = Evidence::new(label);
        let source=format!("fun app_main(args: List<String>) -> AppResult {{\n {statement}\n return AppResult(exit_code: 0, stdout: \"\", stderr: \"\", output: OutputPlan::None)\n}}\n");
        let limits = development_limits();
        let program = compile_application(&source, &limits, &AppControl::new(None)).unwrap();
        let control = AppControl::new(None);
        let mut phase = RunnerPhase::Load;
        let error = execute_phased(&program, e.config(), &limits, &control, &mut phase)
            .err()
            .unwrap();
        let (span, instructions) = measured(&error, expected);
        assert_eq!(phase, RunnerPhase::Run);
        assert_eq!(error.exit_code_at(phase, control.state()), 2);
        let trusted = error.diagnostic(phase, control.state(), FailureSources::Embedded(&source));
        assert!(
            trusted.contains("embedded-source apps/config-checker/src/main.qi:2:"),
            "{trusted}"
        );
        let absent = error.diagnostic(phase, control.state(), FailureSources::Unavailable);
        assert!(absent.contains("line/column unavailable"));
        fs::write(
            e.path.join("memory.txt"),
            format!("{error:?}\n{trusted}\n{absent}\n"),
        )
        .unwrap();
        let artifact = e.artifact(&source);
        let mut command = e.command(&[], Some(&artifact), None, "");
        let output = command.output().unwrap();
        e.record(label,&command,&output,&format!("\"publication_observed_in_memory\":\"{:?}\",\"instructions_in_memory\":{instructions},\"span_source_id\":{},\"span_start\":{},\"span_end\":{},\"trusted_embedded_diagnostic\":{}",control.state(),span.source_id().raw(),span.start(),span.end(),quote(&trusted)));
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains(expected));
        assert!(stderr.contains("artifact-declared source"));
        assert!(stderr.contains("line/column unavailable"));
        assert!(!stderr.contains("embedded-source"));
        assert!(!stderr.contains("DECLARED PATH MUST NEVER"));
    }
}

#[test]
fn infinite_qi_loop_stops_at_official_instruction_budget_in_memory_and_cli() {
    let e = Evidence::new("instruction-budget");
    let program = compile_application(LOOP, &development_limits(), &AppControl::new(None)).unwrap();
    let (limits, control) = ExecutionPolicy {
        max_instructions: 32,
        deadline_ms: 30_000,
    }
    .start();
    let error = execute(&program, e.config(), &limits, &control)
        .err()
        .unwrap();
    let (span, instructions) = measured(&error, "LimitExceeded { kind: Instructions }");
    assert!(instructions <= 32);
    assert_eq!(error.exit_code(), 2);
    let artifact = e.artifact(LOOP);
    let mut command = e.command(&["--max-instructions", "32"], Some(&artifact), None, "");
    let output = command.output().unwrap();
    e.record("budget",&command,&output,&format!("\"publication_observed_in_memory\":\"{:?}\",\"instructions\":{instructions},\"span\":{}",control.state(),quote(&format!("{span:?}"))));
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("LimitExceeded { kind: Instructions }"));
    assert!(stderr.contains("span: Some("));
    assert!(stderr.contains("publication=Pending"));
}

#[test]
fn deadline_zero_is_before_start_and_short_deadline_interrupts_real_vm() {
    let e = Evidence::new("deadlines");
    let program = compile_application(LOOP, &development_limits(), &AppControl::new(None)).unwrap();
    let (limits, expired) = ExecutionPolicy {
        max_instructions: 100_000_000,
        deadline_ms: 0,
    }
    .start();
    let error = execute(&program, e.config(), &limits, &expired)
        .err()
        .unwrap();
    assert!(matches!(
        error,
        RunnerError::Application(AppFailure::DeadlineExceeded)
    ));
    assert_eq!(error.exit_code(), 2);
    let mut command = e.command(
        &["--deadline-ms", "0"],
        None,
        Some("reports/report.jsonl"),
        "reports/report.jsonl",
    );
    let output = command.output().unwrap();
    e.record(
        "before-start",
        &command,
        &output,
        "\"vm_entered\":false,\"publication\":\"Pending\"",
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("phase=Compile; publication=Pending"));
    let control = AppControl::new(Some(Instant::now() + Duration::from_millis(500)));
    let error = execute(&program, e.config(), &development_limits(), &control)
        .err()
        .unwrap();
    let (span, instructions) = measured(&error, "DeadlineExceeded");
    assert_eq!(error.exit_code(), 2);
    fs::write(e.path.join("vm-memory.txt"), format!("{error:?}\n")).unwrap();
    let artifact = e.artifact(LOOP);
    let mut command = e.command(&["--deadline-ms", "500"], Some(&artifact), None, "");
    let output = command.output().unwrap();
    e.record("inside-vm",&command,&output,&format!("\"vm_entered_in_memory\":true,\"instructions\":{instructions},\"span\":{},\"publication\":\"{:?}\"",quote(&format!("{span:?}")),control.state()));
    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Execution { message: \"DeadlineExceeded\""),
        "{stderr}"
    );
    assert!(stderr.contains("span: Some("));
    let count = stderr
        .split_once("execution: CheckedExecutionUsage { instructions: ")
        .unwrap()
        .1
        .split(',')
        .next()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert!(
        count > 0,
        "deadline must occur inside VM, not while loading"
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn invalid_official_control_values_fail_before_any_business_io() {
    let e = Evidence::new("invalid-controls");
    for (index, controls) in [
        vec!["--max-instructions", "100000001"],
        vec!["--deadline-ms", "30001"],
        vec!["--max-instructions", "-1"],
        vec!["--deadline-ms", "0x10"],
        vec!["--deadline-ms", "18446744073709551616"],
        vec!["--deadline-ms", "1", "--deadline-ms", "1"],
    ]
    .iter()
    .enumerate()
    {
        let mut command = e.command(
            controls,
            None,
            Some("reports/report.jsonl"),
            "reports/report.jsonl",
        );
        let output = command.output().unwrap();
        e.record(
            &format!("invalid-{index}"),
            &command,
            &output,
            "\"business_io_entered\":false,\"publication\":\"Pending\"",
        );
        assert_eq!(output.status.code(), Some(70));
        assert!(String::from_utf8_lossy(&output.stderr).contains("Arguments("));
        assert!(output.stdout.is_empty());
        assert!(!e.path.join("reports/report.jsonl").exists());
    }
}

#[test]
fn actual_qi_preflight_rejects_missing_parent_non_directory_denied_and_existing_output() {
    let limits = development_limits();
    let program = compile_application(
        include_str!("../../../apps/config-checker/src/main.qi"),
        &limits,
        &AppControl::new(None),
    )
    .unwrap();
    for (label, report, grant, expected) in [
        (
            "missing-parent",
            "missing/report.jsonl",
            Some("missing/report.jsonl"),
            "ParentNotFound",
        ),
        (
            "non-directory",
            "good.qcfg/report.jsonl",
            Some("good.qcfg/report.jsonl"),
            "NotDirectory",
        ),
        ("ungranted", "reports/report.jsonl", None, "Denied"),
        (
            "existing",
            "reports/report.jsonl",
            Some("reports/report.jsonl"),
            "AlreadyExists",
        ),
        ("protected", "good.qcfg", Some("good.qcfg"), "ProtectedPath"),
        (
            "path-policy",
            "reports/CON",
            Some("reports/report.jsonl"),
            "UnsupportedPath",
        ),
    ] {
        let e = Evidence::new(label);
        if label == "existing" {
            fs::write(
                e.path.join("reports/report.jsonl"),
                b"existing-original-complete\n",
            )
            .unwrap();
        }
        let prior = if label == "existing" {
            Some(Original::capture(&e.path, "reports/report.jsonl"))
        } else {
            None
        };
        let mut command = e.command(&[], None, grant, report);
        let control = AppControl::new(None);
        let outcome = execute(
            &program,
            LaunchConfig {
                base: e.base().into(),
                read_files: vec!["rules.qrules".into(), "good.qcfg".into()],
                new_utf8: grant.map(str::to_owned),
                argv: vec![
                    "--rules".into(),
                    "rules.qrules".into(),
                    "--report-new".into(),
                    report.into(),
                    "good.qcfg".into(),
                ],
            },
            &limits,
            &control,
        )
        .unwrap();
        assert_eq!(outcome.result.exit_code, 2);
        assert_eq!(control.state(), PublicationState::Pending);
        assert!(outcome.result.usage.execution.instructions > 0);
        assert!(matches!(
            outcome.result.output,
            lyi_vm::application::OutputPlan::None
        ));
        let output = command.output().unwrap();
        e.record(
            label,
            &command,
            &output,
            &format!("\"publication_observed_in_memory\":\"{:?}\",\"instructions_in_memory\":{},\"preflight_calls_in_memory\":{},\"path_check\":\"actual_qi_sys_preflight\"", control.state(), outcome.result.usage.execution.instructions, outcome.result.usage.io.preflight_calls),
        );
        assert_eq!(
            output.status.code(),
            Some(2),
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{label}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stdout.is_empty());
        if let Some(prior) = prior {
            let after = Original::capture(&e.path, "reports/report.jsonl");
            fs::write(
                e.path.join("existing-identity.json"),
                format!("{{\"before\":{},\"after\":{}}}", prior.json(), after.json()),
            )
            .unwrap();
            assert_eq!(prior, after);
        } else {
            assert!(!e.path.join("reports/report.jsonl").exists());
        }
    }
}

#[test]
fn actual_qi_preflight_rejects_owned_junction_without_following_its_target() {
    let e = Evidence::new("junction");
    fs::create_dir(e.path.join("owned-target")).unwrap();
    fs::write(
        e.path.join("owned-target/sentinel"),
        b"target-original-complete\n",
    )
    .unwrap();
    let before = Original::capture(&e.path, "owned-target/sentinel");
    let mut create = Command::new("cmd.exe");
    create
        .creation_flags(0x0800_0000)
        .args(["/d", "/c", "mklink", "/J"])
        .arg(format!("{}\\junction", e.base()))
        .arg(format!("{}\\owned-target", e.base()));
    let created = create.output().unwrap();
    fs::write(e.path.join("junction-create.stdout"), &created.stdout).unwrap();
    fs::write(e.path.join("junction-create.stderr"), &created.stderr).unwrap();
    if !created.status.success() {
        fs::write(e.path.join("junction-unverified.json"), format!("{{\"case\":\"owned_junction\",\"verified\":false,\"creation_exit_code\":{},\"reason\":\"junction creation unavailable; no link-denial claim\"}}\n", created.status.code().unwrap_or(-1))).unwrap();
        println!(
            "junction capability unavailable; explicit unverified evidence: {}",
            e.path.display()
        );
        return;
    }
    let mut command = e.command(
        &[],
        None,
        Some("junction/report.jsonl"),
        "junction/report.jsonl",
    );
    let output = command.output().unwrap();
    e.record("junction", &command, &output, "\"junction_created\":true,\"report_target_exists\":false,\"path_check\":\"actual_qi_preflight_reparse_denial\"");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("UnsupportedPath"));
    assert!(!e.path.join("owned-target/report.jsonl").exists());
    let after = Original::capture(&e.path, "owned-target/sentinel");
    fs::write(
        e.path.join("target-original.json"),
        format!(
            "{{\"before\":{},\"after\":{}}}\n",
            before.json(),
            after.json()
        ),
    )
    .unwrap();
    assert_eq!(before, after);
}

#[test]
fn structured_failure_status_keeps_compile_host_and_published_terminal_failures_distinct() {
    for failure in [
        AppFailure::InvalidProgram,
        AppFailure::InvalidCapabilities,
        AppFailure::Lifecycle,
    ] {
        let error = RunnerError::Application(failure);
        assert_eq!(
            error.exit_code_at(RunnerPhase::Run, PublicationState::Pending),
            70
        );
    }
    let compile = RunnerError::Application(AppFailure::Limit("compile_work"));
    assert_eq!(
        compile.exit_code_at(RunnerPhase::Compile, PublicationState::Pending),
        70
    );
    for error in [
        RunnerError::Artifact("bad".into()),
        RunnerError::Compile("bad".into()),
        RunnerError::Arguments("bad"),
        RunnerError::Terminal {
            publication: PublicationState::Published,
            code: Some(5),
        },
        RunnerError::TerminalControl {
            publication: PublicationState::Published,
            failure: AppFailure::DeadlineExceeded,
        },
    ] {
        assert_eq!(error.exit_code(), 70);
    }
    let cancelled = RunnerError::Application(AppFailure::Cancelled);
    assert_eq!(
        cancelled.exit_code_at(RunnerPhase::Publish, PublicationState::Pending),
        2
    );
    assert_eq!(
        cancelled.exit_code_at(RunnerPhase::Publish, PublicationState::Published),
        70
    );
    assert_eq!(
        cancelled.exit_code_at(RunnerPhase::Publish, PublicationState::PublicationUnknown),
        70
    );
}
