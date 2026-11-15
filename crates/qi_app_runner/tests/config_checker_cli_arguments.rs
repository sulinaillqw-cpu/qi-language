#![cfg(windows)]

//! Real Windows argv delivery and independent, fixed report expectations.
//! OS observations and the same-argv library metering run are separate modes.
use lyi_build::{
    encode_artifact, ArtifactMemberSpans, ArtifactMetadata, ArtifactSource, ArtifactTypeSpans,
    CodecAbort, CodecControl, CodecLimits, CodecOptions,
};
use lyi_bytecode::{
    schema::{ListSchemaLimits, RawDeclKind, SchemaLimits},
    PreparationLimits, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::application::{AppControl, OutputPlan, PublicationState};
use qi_app_runner::{
    artifact::{load_application_artifact, MAX_ARTIFACT_BYTES},
    compile_application, development_limits, execute, parse_command, RunOutcome,
};
use std::{
    ffi::{c_void, OsString},
    fs,
    os::windows::{io::AsRawHandle, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{SystemTime, UNIX_EPOCH},
};

const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
const RULES: &str = "rules 1\nunknown error\nenabled | Bool | required | - | -\n";
const PASS: &str = "enabled=true\n";
const BOOL: &str = "enabled=maybe\n";
const UNKNOWN: &str = "enabled=true\nextra=x\n";

fn program() -> &'static VerifiedProgram {
    static PROGRAM: OnceLock<VerifiedProgram> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        compile_application(SOURCE, &development_limits(), &AppControl::new(None))
            .expect("compile the unchanged Qi product once")
    })
}

struct Always;
impl CodecControl for Always {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}

// This encodes the unchanged in-memory product, never a copied Qi source file.
fn artifact_bytes() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| {
        let unknown = Span::empty(SourceId::new(u32::MAX), 0);
        let types = program()
            .program()
            .schema()
            .map(|schema| {
                (0..schema.declaration_count())
                    .map(|index| {
                        let (_, declaration) = schema.declaration_at(index).unwrap();
                        let members = match &declaration.kind {
                            RawDeclKind::Struct(fields) => fields
                                .iter()
                                .map(|_| ArtifactMemberSpans {
                                    span: unknown,
                                    payloads: vec![],
                                })
                                .collect(),
                            RawDeclKind::Enum(variants) => variants
                                .iter()
                                .map(|variant| ArtifactMemberSpans {
                                    span: unknown,
                                    payloads: vec![unknown; variant.payloads.len()],
                                })
                                .collect(),
                            RawDeclKind::Function { .. } => Vec::new(),
                        };
                        ArtifactTypeSpans {
                            declaration: unknown,
                            members,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let metadata = ArtifactMetadata {
            sources: vec![ArtifactSource {
                id: SourceId::new(0),
                path: "apps/config-checker/src/main.qi".into(),
                utf8_bytes: SOURCE.len() as u32,
            }],
            types,
        };
        let codec = CodecLimits {
            max_file_bytes: MAX_ARTIFACT_BYTES as u64,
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
        };
        let schema = SchemaLimits {
            max_declarations: 4096,
            max_fields_per_struct: 4096,
            max_variants_per_enum: 4096,
            max_payloads_per_variant: 4096,
            max_total_members: 65_536,
            max_name_bytes: 4096,
            max_total_name_bytes: 1_048_576,
            max_depth: 128,
            max_validation_work: 100_000_000,
        };
        let lists = ListSchemaLimits {
            max_raw_list_descriptors: 65_536,
            max_list_descriptors: 65_536,
            max_combined_type_nodes: 131_072,
            max_combined_type_edges: 262_144,
            max_combined_type_depth: 128,
            max_list_resolution_work: 100_000_000,
        };
        let preparation = PreparationLimits {
            max_functions: 4096,
            max_instructions: 1_000_000,
            max_type_slots: 262_144,
            max_stack_depth: 16_384,
            max_pending_nodes: 262_144,
            max_input_text_bytes: 16 * 1_048_576,
            max_saved_state_slots: 16_777_216,
            max_workspace_bytes: 256 * 1_048_576,
            max_work: 100_000_000,
        };
        encode_artifact(
            program(),
            &metadata,
            &CodecOptions {
                limits: &codec,
                schema: &schema,
                lists: &lists,
                preparation: &preparation,
                control: &Always,
            },
        )
        .expect("encode the real format eleven application")
    })
}

#[repr(C)]
#[derive(Default)]
struct FileInformation {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut FileInformation) -> i32;
}
fn identity(path: &Path) -> (u32, u64) {
    let file = fs::File::open(path).unwrap();
    let mut info = FileInformation::default();
    // SAFETY: a live file handle and the Windows BY_HANDLE_FILE_INFORMATION layout.
    assert_ne!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
        0,
        "{}",
        path.display()
    );
    (
        info.volume,
        (u64::from(info.index_high) << 32) | u64::from(info.index_low),
    )
}

fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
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
fn array(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|s| quote(s))
            .collect::<Vec<_>>()
            .join(",")
    )
}
fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).into()).collect()
}

struct Original {
    path: PathBuf,
    bytes: Vec<u8>,
    identity: (u32, u64),
}
struct Case {
    root: PathBuf,
    app: PathBuf,
    cwd: PathBuf,
    originals: Vec<Original>,
}
impl Case {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/verification")
            .join(format!(
                "continuation-pt18-30-arguments-{label}-{}-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir(&root).unwrap();
        let canonical = root.canonicalize().unwrap();
        let root = PathBuf::from(
            canonical
                .to_str()
                .unwrap()
                .strip_prefix(r"\\?\")
                .unwrap_or(canonical.to_str().unwrap()),
        );
        let app = root.join("app");
        let cwd = root.join("other cwd 中文 😀");
        fs::create_dir(&app).unwrap();
        fs::create_dir(&cwd).unwrap();
        fs::create_dir(app.join("reports")).unwrap();
        fs::create_dir(app.join("sub")).unwrap();
        Self {
            root,
            app,
            cwd,
            originals: vec![],
        }
    }
    fn put(&mut self, name: &str, bytes: &[u8]) {
        let path = self.app.join(name);
        fs::write(&path, bytes).unwrap();
        self.originals.push(Original {
            identity: identity(&path),
            path,
            bytes: bytes.to_vec(),
        });
    }
    fn standard(&mut self) {
        self.put("rules.qrules", RULES.as_bytes());
        self.put("input.qcfg", PASS.as_bytes());
    }
    fn argv(
        &mut self,
        reads: &[&str],
        grant: &str,
        business: &[String],
        artifact: bool,
    ) -> Vec<String> {
        let mut args = vec!["--app-base".into(), self.app.to_str().unwrap().into()];
        if artifact {
            self.put("program v11 中文 😀.lybc", artifact_bytes());
            args.extend([
                "--artifact".into(),
                self.app
                    .join("program v11 中文 😀.lybc")
                    .to_str()
                    .unwrap()
                    .into(),
            ]);
        }
        for read in reads {
            args.extend(["--allow-read-file".into(), (*read).into()]);
        }
        args.extend(["--allow-new-utf8".into(), grant.into(), "--".into()]);
        args.extend_from_slice(business);
        args
    }
    fn snapshot(&self, mode: &str) -> bool {
        let mut entries = Vec::new();
        let mut unchanged = true;
        for (index, original) in self.originals.iter().enumerate() {
            let bytes = fs::read(&original.path).unwrap();
            let actual = identity(&original.path);
            fs::write(
                self.root.join(format!("{mode}-original-{index}.bin")),
                &bytes,
            )
            .unwrap();
            let preserved = bytes == original.bytes && actual == original.identity;
            unchanged &= preserved;
            entries.push(format!(
                "{{\"path\":{},\"expected_volume\":{},\"expected_file_index\":{},\"actual_volume\":{},\"actual_file_index\":{},\"expected_bytes\":{},\"actual_bytes\":{},\"complete_bytes_and_identity_preserved\":{}}}",
                quote(original.path.to_str().unwrap()), original.identity.0, original.identity.1,
                actual.0, actual.1, original.bytes.len(), bytes.len(), preserved
            ));
        }
        fs::write(
            self.root.join(format!("{mode}-originals.json")),
            format!("[{}]\n", entries.join(",")),
        )
        .unwrap();
        unchanged
    }
    fn residue(&self, mode: &str) -> Vec<String> {
        fn walk(path: &Path, found: &mut Vec<String>) {
            for entry in fs::read_dir(path).unwrap() {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                if (name.starts_with(".qi-report-") && name.ends_with(".tmp"))
                    || matches!(
                        name.as_str(),
                        "PT18-PWSH-MARKER" | "PT18-CMD-MARKER" | "PT18-NAME-MARKER"
                    )
                {
                    found.push(entry.path().to_string_lossy().into_owned());
                }
                if entry.file_type().unwrap().is_dir() {
                    walk(&entry.path(), found);
                }
            }
        }
        let mut found = Vec::new();
        walk(&self.root, &mut found);
        fs::write(
            self.root.join(format!("{mode}-residue.json")),
            array(&found),
        )
        .unwrap();
        found
    }
}

// All categories are selected by test data, without inspecting product output.
#[derive(Clone, Copy)]
enum Fixed {
    Pass,
    Bool,
    Unknown,
}
fn golden(files: &[(&str, Fixed)]) -> (Vec<u8>, i32, &'static str) {
    let mut out =
        String::from("{\"record\":\"header\",\"schema\":\"qi-config-check-report-candidate-1\"}\n");
    let mut failed = 0;
    for (file, kind) in files {
        let path = quote(file);
        let diagnostics = match kind {
            Fixed::Pass => 0,
            Fixed::Bool => {
                out.push_str(&format!("{{\"record\":\"diagnostic\",\"file\":{path},\"line\":1,\"column\":9,\"key\":\"enabled\",\"code\":\"KV_BOOL_TYPE\",\"message\":\"布尔值必须为true或false\"}}\n"));
                1
            }
            Fixed::Unknown => {
                out.push_str(&format!("{{\"record\":\"diagnostic\",\"file\":{path},\"line\":2,\"column\":1,\"key\":\"extra\",\"code\":\"KV_UNKNOWN_KEY\",\"message\":\"规则未声明此键\"}}\n"));
                1
            }
        };
        let status = if diagnostics == 0 {
            "passed"
        } else {
            failed += 1;
            "failed"
        };
        out.push_str(&format!("{{\"record\":\"file_result\",\"file\":{path},\"status\":\"{status}\",\"diagnostics\":{diagnostics}}}\n"));
    }
    let status = if failed == 0 { "passed" } else { "failed" };
    let count = files.len();
    let passed = count - failed;
    out.push_str(&format!("{{\"record\":\"summary\",\"status\":\"{status}\",\"complete\":true,\"files_requested\":{count},\"files_processed\":{count},\"files_passed\":{passed},\"files_failed\":{failed},\"files_unreadable\":0,\"files_not_checked\":0,\"diagnostics\":{failed}}}\n"));
    (out.into_bytes(), i32::from(failed != 0), status)
}

enum MeterExpectation {
    Published(usize),
    UsageRejected,
    PreflightRejected,
}
struct Expected {
    exit: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    report: Option<Vec<u8>>,
    meter: MeterExpectation,
}
impl Expected {
    fn published(report: &str, files: &[(&str, Fixed)]) -> Self {
        let (bytes, exit, status) = golden(files);
        Self {
            exit,
            stdout: format!("{status}: report saved to {report}\n").into_bytes(),
            stderr: vec![],
            report: Some(bytes),
            meter: MeterExpectation::Published(files.len()),
        }
    }
    fn rejected(message: &str, preflight: bool) -> Self {
        Self {
            exit: 2,
            stdout: vec![],
            stderr: format!("{message}\n").into_bytes(),
            report: None,
            meter: if preflight {
                MeterExpectation::PreflightRejected
            } else {
                MeterExpectation::UsageRejected
            },
        }
    }
}

fn report_observation(path: &Path) -> (Option<Vec<u8>>, String) {
    match fs::read(path) {
        Ok(bytes) => {
            let id = identity(path);
            let json = format!(
                "{{\"exists\":true,\"bytes\":{},\"volume\":{},\"file_index\":{}}}",
                bytes.len(),
                id.0,
                id.1
            );
            (Some(bytes), json)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (None, "{\"exists\":false}".into())
        }
        Err(error) => panic!("report observation failed: {error}"),
    }
}
fn usage(out: &RunOutcome) -> String {
    let g = out.result.usage.io;
    let b = out.local_io;
    format!(concat!(
        "{{\"mode\":\"same_argv_parse_command_execute\",\"os_process_metered\":false,",
        "\"note\":\"These counters belong only to the separate library run. Base binding already performs local metadata; no process-wide zero-I/O claim.\",",
        "\"gateway\":{{\"read_attempts\":{},\"preflight_calls\":{},\"metadata_ops\":{},\"read_bytes\":{},\"work\":{},\"request_bytes\":{}}},",
        "\"local\":{{\"read_attempts\":{},\"preflight_calls\":{},\"metadata_ops\":{},\"read_bytes\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{},\"cleanup_failures\":{}}}}}\n"),
        g.read_attempts, g.preflight_calls, g.metadata_ops, g.read_bytes, g.work, g.request_bytes,
        b.read_attempts, b.preflight_calls, b.metadata_ops, b.read_bytes, b.work, b.request_bytes,
        b.open_handles, b.peak_open_handles, b.cleanup_failures)
}

fn run(case: &Case, raw: &[String], business: &[String], report: &str, expected: Expected) {
    fs::write(case.root.join("argv.json"), array(raw)).unwrap();
    fs::write(case.root.join("expected.stdout"), &expected.stdout).unwrap();
    fs::write(case.root.join("expected.stderr"), &expected.stderr).unwrap();
    if let Some(bytes) = &expected.report {
        fs::write(case.root.join("expected.report.jsonl"), bytes).unwrap();
    }
    let before = case.snapshot("before");
    let parsed_result = parse_command(raw.iter().map(OsString::from));
    fs::write(
        case.root.join("parse-command.txt"),
        format!("{parsed_result:?}\n"),
    )
    .unwrap();

    // Native argv: no cmd.exe, PowerShell, shell interpolation, or command string.
    let os = Command::new(env!("CARGO_BIN_EXE_qi-config-check"))
        .args(raw)
        .current_dir(&case.cwd)
        .creation_flags(0x0800_0000)
        .output()
        .unwrap();
    fs::write(case.root.join("os.stdout"), &os.stdout).unwrap();
    fs::write(case.root.join("os.stderr"), &os.stderr).unwrap();
    fs::write(
        case.root.join("os.exit.txt"),
        format!("{:?}\n", os.status.code()),
    )
    .unwrap();
    let report_path = case.app.join(report);
    let (os_report, os_report_info) = report_observation(&report_path);
    if let Some(bytes) = &os_report {
        fs::write(case.root.join("os.actual-report.jsonl"), bytes).unwrap();
    }
    let os_preserved = case.snapshot("os-after");
    let os_residue = case.residue("os-after");

    // Preserve process report evidence, then remove only this synthetic output
    // to replay exactly the same argv/base/grants without AlreadyExists.
    if os_report.is_some() {
        fs::remove_file(&report_path).unwrap();
    }
    let parsed = parsed_result.expect("the host must accept this argv");
    let control = AppControl::new(None);
    let loaded = parsed
        .artifact
        .as_ref()
        .map(|path| load_application_artifact(path, &control).unwrap());
    if let Some(loaded) = &loaded {
        fs::write(
            case.root.join("direct-artifact-file-usage.txt"),
            format!("{:?}\n", loaded.file_usage),
        )
        .unwrap();
    }
    let selected = match &loaded {
        Some(loaded) => loaded.program(),
        None => program(),
    };
    let outcome = execute(
        selected,
        parsed.config.clone(),
        &development_limits(),
        &control,
    );
    fs::write(
        case.root.join("direct-result.txt"),
        match &outcome {
            Ok(out) => format!(
                "exit={} publication={:?}\n",
                out.result.exit_code, out.publication
            ),
            Err(error) => format!("{error:?}\n"),
        },
    )
    .unwrap();
    let (direct_report, direct_report_info) = report_observation(&report_path);
    if let Some(bytes) = &direct_report {
        fs::write(case.root.join("direct.actual-report.jsonl"), bytes).unwrap();
    }
    let direct_preserved = case.snapshot("direct-after");
    let direct_residue = case.residue("direct-after");
    if let Ok(out) = &outcome {
        fs::write(
            case.root.join("direct.stdout"),
            out.result.stdout.as_bytes(),
        )
        .unwrap();
        fs::write(
            case.root.join("direct.stderr"),
            out.result.stderr.as_bytes(),
        )
        .unwrap();
        fs::write(case.root.join("direct-usage.json"), usage(out)).unwrap();
    }
    let manifest = format!(concat!(
        "{{\"raw_argv\":{},\"business_argv_expected\":{},\"business_argv_actual\":{},",
        "\"read_grants\":{},\"new_utf8_grant\":{},\"cwd\":{},\"base\":{},\"artifact\":{},",
        "\"expected_exit\":{},\"expected_report_exists\":{},\"expected_report_bytes\":{},",
        "\"os_process\":{{\"exit\":{},\"stdout_exact\":{},\"stderr_exact\":{},\"report_exact\":{},\"report\":{},\"originals_preserved\":{},\"usage\":null}},",
        "\"same_argv_parse_command_execute\":{{\"succeeded\":{},\"report_exact\":{},\"report\":{},\"originals_preserved\":{},\"usage_file\":\"direct-usage.json\"}},",
        "\"meter_scope\":\"Only the separate library invocation has gateway/local counters. OS stdout/stderr and exit are separately captured.\"}}\n"),
        array(raw), array(business), array(&parsed.config.argv), array(&parsed.config.read_files),
        parsed.config.new_utf8.as_deref().map(quote).unwrap_or_else(|| "null".into()),
        quote(case.cwd.to_str().unwrap()), quote(&parsed.config.base),
        parsed.artifact.as_deref().map(quote).unwrap_or_else(|| "null".into()),
        expected.exit, expected.report.is_some(), expected.report.as_ref().map_or(0, Vec::len),
        os.status.code().map(|n| n.to_string()).unwrap_or_else(|| "null".into()),
        os.stdout == expected.stdout, os.stderr == expected.stderr, os_report == expected.report,
        os_report_info, os_preserved, outcome.is_ok(), direct_report == expected.report,
        direct_report_info, direct_preserved);
    fs::write(case.root.join("case-manifest.json"), manifest).unwrap();
    println!("argument evidence: {}", case.root.display());

    // Evidence is written before any behavior/byte/identity assertion.
    assert_eq!(parsed.config.argv, business);
    assert_eq!(os.status.code(), Some(expected.exit));
    assert_eq!(os.stdout, expected.stdout);
    assert_eq!(os.stderr, expected.stderr);
    assert_eq!(os_report, expected.report);
    let direct = outcome.expect("same-argv execution must return an AppResult");
    assert_eq!(direct.result.exit_code, i64::from(expected.exit));
    assert_eq!(direct.result.stdout.as_bytes(), expected.stdout);
    assert_eq!(direct.result.stderr.as_bytes(), expected.stderr);
    assert_eq!(direct_report, expected.report);
    assert!(before && os_preserved && direct_preserved);
    assert!(os_residue.is_empty() && direct_residue.is_empty());
    let gateway = direct.result.usage.io;
    let local = direct.local_io;
    match expected.meter {
        MeterExpectation::Published(inputs) => {
            assert_eq!(direct.publication, PublicationState::Published);
            assert!(matches!(direct.result.output, OutputPlan::NewUtf8 { .. }));
            assert_eq!(gateway.read_attempts, inputs as u64 + 1);
            assert_eq!(gateway.preflight_calls, 1);
            assert_eq!(local.read_attempts, inputs as u64 + 1);
        }
        MeterExpectation::UsageRejected => {
            assert!(matches!(direct.result.output, OutputPlan::None));
            assert_eq!(gateway.read_attempts, 0);
            assert_eq!(gateway.preflight_calls, 0);
            assert_eq!(gateway.metadata_ops, 0);
            assert_eq!(gateway.read_bytes, 0);
            assert_eq!(local.read_attempts, 0);
            assert_eq!(local.preflight_calls, 0);
            assert_eq!(local.read_bytes, 0);
            assert!(
                local.metadata_ops > 0,
                "authorized base binding has local metadata"
            );
        }
        MeterExpectation::PreflightRejected => {
            assert!(matches!(direct.result.output, OutputPlan::None));
            assert_eq!(gateway.preflight_calls, 1);
            assert_eq!(gateway.read_attempts, 0);
            assert_eq!(gateway.read_bytes, 0);
            assert_eq!(local.preflight_calls, 1);
            assert_eq!(local.read_attempts, 0);
            assert_eq!(local.read_bytes, 0);
        }
    }
    assert_eq!(local.open_handles, 0);
    assert_eq!(local.cleanup_failures, 0);
}

#[test]
fn native_cli_preserves_unicode_punctuation_boundaries_order_and_file_identity() {
    let mut case = Case::new("unicode");
    let rules = "规则 中文 😀.qrules";
    let input = "输入 中文 😀.qcfg";
    let report = "reports/报告 中文 😀.jsonl";
    case.put(rules, RULES.as_bytes());
    case.put(input, PASS.as_bytes());
    let business = strings(&["--rules", rules, "--report-new", report, input]);
    let raw = case.argv(&[rules, input], report, &business, false);
    run(
        &case,
        &raw,
        &business,
        report,
        Expected::published(report, &[(input, Fixed::Pass)]),
    );

    let mut case = Case::new("punctuation-and-cwd");
    let pass = "pass [ ] #= & ();$%!'`.qcfg";
    let boolean = "bool [ ] #= & ();$%!'`.qcfg";
    let unknown = "unknown [ ] #= & ();$%!'`.qcfg";
    case.put("rules.qrules", RULES.as_bytes());
    for (name, bytes) in [(pass, PASS), (boolean, BOOL), (unknown, UNKNOWN)] {
        case.put(name, bytes.as_bytes());
    }
    let report = "reports/report.jsonl";
    let business = strings(&[
        "--rules",
        "rules.qrules",
        "--report-new",
        report,
        pass,
        boolean,
        unknown,
    ]);
    let raw = case.argv(
        &["rules.qrules", pass, boolean, unknown],
        report,
        &business,
        false,
    );
    run(
        &case,
        &raw,
        &business,
        report,
        Expected::published(
            report,
            &[
                (pass, Fixed::Pass),
                (boolean, Fixed::Bool),
                (unknown, Fixed::Unknown),
            ],
        ),
    );
    let ids: Vec<_> = case.originals.iter().map(|o| o.identity).collect();
    assert!(ids.iter().enumerate().all(|(i, id)| !ids[..i].contains(id)));

    let mut case = Case::new("decomposed-unicode");
    let decomposed = "e\u{301}.qcfg";
    case.put("rules.qrules", RULES.as_bytes());
    case.put(decomposed, BOOL.as_bytes());
    case.put("e.qcfg", PASS.as_bytes());
    let business = strings(&[
        "--rules",
        "rules.qrules",
        "--report-new",
        report,
        decomposed,
        "e.qcfg",
    ]);
    let raw = case.argv(
        &["rules.qrules", decomposed, "e.qcfg"],
        report,
        &business,
        false,
    );
    run(
        &case,
        &raw,
        &business,
        report,
        Expected::published(
            report,
            &[(decomposed, Fixed::Bool), ("e.qcfg", Fixed::Pass)],
        ),
    );
    assert_ne!(case.originals[1].identity, case.originals[2].identity);

    let mut case = Case::new("option-like-values");
    case.put("--", RULES.as_bytes());
    case.put("input.qcfg", PASS.as_bytes());
    let business = strings(&[
        "--rules",
        "--",
        "--report-new",
        "--report-new",
        "input.qcfg",
    ]);
    let raw = case.argv(
        &[r".\--", "input.qcfg"],
        r".\--report-new",
        &business,
        false,
    );
    run(
        &case,
        &raw,
        &business,
        "--report-new",
        Expected::published("--report-new", &[("input.qcfg", Fixed::Pass)]),
    );

    let mut case = Case::new("artifact-second-boundary");
    case.put("rules.qrules", RULES.as_bytes());
    for (name, contents) in [
        ("--rules", PASS),
        ("--report-new", BOOL),
        ("--artifact", UNKNOWN),
        ("--", PASS),
    ] {
        case.put(name, contents.as_bytes());
    }
    let business = strings(&[
        "--rules",
        "rules.qrules",
        "--report-new",
        report,
        "--",
        "--rules",
        "--report-new",
        "--artifact",
        "--",
    ]);
    let raw = case.argv(
        &[
            "rules.qrules",
            r".\--rules",
            r".\--report-new",
            r".\--artifact",
            r".\--",
        ],
        report,
        &business,
        true,
    );
    run(
        &case,
        &raw,
        &business,
        report,
        Expected::published(
            report,
            &[
                ("--rules", Fixed::Pass),
                ("--report-new", Fixed::Bool),
                ("--artifact", Fixed::Unknown),
                ("--", Fixed::Pass),
            ],
        ),
    );

    let mut case = Case::new("interleaving-duplicates-and-dash");
    case.put("rules.qrules", RULES.as_bytes());
    for (name, contents) in [("first.qcfg", PASS), ("-", BOOL), ("last.qcfg", UNKNOWN)] {
        case.put(name, contents.as_bytes());
    }
    let business = strings(&[
        "first.qcfg",
        "--report-new",
        report,
        "first.qcfg",
        "--rules",
        "rules.qrules",
        "-",
        "last.qcfg",
    ]);
    let raw = case.argv(
        &["rules.qrules", "first.qcfg", "-", "last.qcfg"],
        report,
        &business,
        false,
    );
    run(
        &case,
        &raw,
        &business,
        report,
        Expected::published(
            report,
            &[
                ("first.qcfg", Fixed::Pass),
                ("first.qcfg", Fixed::Pass),
                ("-", Fixed::Bool),
                ("last.qcfg", Fixed::Unknown),
            ],
        ),
    );

    let mut case = Case::new("equivalent-capability-spellings");
    case.standard();
    let requested = "reports/../reports/report.jsonl";
    let business = strings(&[
        "--rules",
        r".\rules.qrules",
        "--report-new",
        requested,
        r".\input.qcfg",
        "sub/../input.qcfg",
        "../app/input.qcfg",
    ]);
    let raw = case.argv(
        &["rules.qrules", "input.qcfg"],
        r".\reports\report.jsonl",
        &business,
        false,
    );
    run(
        &case,
        &raw,
        &business,
        requested,
        Expected::published(
            requested,
            &[
                (r".\input.qcfg", Fixed::Pass),
                ("sub/../input.qcfg", Fixed::Pass),
                ("../app/input.qcfg", Fixed::Pass),
            ],
        ),
    );

    let mut case = Case::new("injection-shaped-literals");
    let value = "$(New-Item PT18-PWSH-MARKER) & mkdir PT18-CMD-MARKER & rem";
    case.put(
        "rules.qrules",
        format!("{RULES}payload | String | required | 0 | 2048\n").as_bytes(),
    );
    let shellish = "name & mkdir PT18-CMD-MARKER & rem.qcfg";
    let psish = "literal $(New-Item PT18-NAME-MARKER).qcfg";
    for name in [shellish, psish] {
        case.put(name, format!("enabled=true\npayload={value}\n").as_bytes());
    }
    let business = strings(&[
        "--rules",
        "rules.qrules",
        "--report-new",
        report,
        shellish,
        psish,
    ]);
    let raw = case.argv(&["rules.qrules", shellish, psish], report, &business, true);
    run(
        &case,
        &raw,
        &business,
        report,
        Expected::published(report, &[(shellish, Fixed::Pass), (psish, Fixed::Pass)]),
    );
    for name in [
        "os.stdout",
        "os.stderr",
        "os.actual-report.jsonl",
        "direct.stdout",
        "direct.stderr",
        "direct.actual-report.jsonl",
    ] {
        let text = String::from_utf8(fs::read(case.root.join(name)).unwrap()).unwrap();
        assert!(
            !text.contains(value),
            "configuration value escaped into {name}"
        );
    }
}

#[test]
fn native_cli_usage_matrix_has_fixed_error_precedence_and_no_business_io() {
    let p = strings(&[
        "--rules",
        "rules.qrules",
        "--report-new",
        "reports/report.jsonl",
        "input.qcfg",
    ]);
    let mut cases: Vec<(&str, Vec<String>, &str, bool)> = vec![
        ("empty", vec![], "at least one input is required", false),
        (
            "options-only",
            p[..4].to_vec(),
            "at least one input is required",
            false,
        ),
        (
            "no-rules",
            strings(&["--report-new", "reports/report.jsonl", "input.qcfg"]),
            "rules path must not be empty",
            false,
        ),
        (
            "empty-rules",
            strings(&[
                "--rules",
                "",
                "--report-new",
                "reports/report.jsonl",
                "input.qcfg",
            ]),
            "rules path must not be empty",
            false,
        ),
        (
            "missing-last-rules",
            strings(&[
                "--report-new",
                "reports/report.jsonl",
                "input.qcfg",
                "--rules",
            ]),
            "rules path must not be empty",
            false,
        ),
        (
            "no-report",
            strings(&["--rules", "rules.qrules", "input.qcfg"]),
            "report path must not be empty",
            false,
        ),
        (
            "empty-report",
            strings(&["--rules", "rules.qrules", "--report-new", "", "input.qcfg"]),
            "report path must not be empty",
            false,
        ),
        (
            "missing-last-report",
            strings(&["--rules", "rules.qrules", "input.qcfg", "--report-new"]),
            "report path must not be empty",
            false,
        ),
    ];
    for (label, tail, error) in [
        (
            "duplicate-rules",
            vec!["--rules", "rules.qrules"],
            "duplicate --rules",
        ),
        (
            "duplicate-report",
            vec!["--report-new", "reports/report.jsonl"],
            "duplicate --report-new",
        ),
        ("unknown", vec!["--unknown"], "unknown application option"),
        ("help", vec!["--help"], "unknown application option"),
        (
            "rules-equals",
            vec!["--rules=rules.qrules"],
            "unknown application option",
        ),
        (
            "report-equals",
            vec!["--report-new=reports/report.jsonl"],
            "unknown application option",
        ),
        (
            "business-artifact",
            vec!["--artifact"],
            "unknown application option",
        ),
        (
            "business-host-flag",
            vec!["--allow-read-file"],
            "unknown application option",
        ),
    ] {
        let mut argv = p.clone();
        argv.extend(strings(&tail));
        cases.push((label, argv, error, false));
    }
    let mut positional = vec!["--".into()];
    positional.extend_from_slice(&p);
    cases.push((
        "first-business-boundary",
        positional,
        "report path must not be empty",
        false,
    ));
    let mut duplicate = p.clone();
    duplicate.extend(strings(&["--rules", "rules.qrules"]));
    cases.push(("artifact-duplicate", duplicate, "duplicate --rules", true));
    let mut unknown = p;
    unknown.push("--artifact".into());
    cases.push((
        "artifact-business-unknown",
        unknown,
        "unknown application option",
        true,
    ));
    for (label, business, error, artifact) in cases {
        let mut case = Case::new(label);
        case.standard();
        let raw = case.argv(
            &["rules.qrules", "input.qcfg"],
            "reports/report.jsonl",
            &business,
            artifact,
        );
        run(
            &case,
            &raw,
            &business,
            "reports/report.jsonl",
            Expected::rejected(&format!("usage: {error}"), false),
        );
    }
}

#[test]
fn native_cli_preflight_rejects_empty_input_and_mismatched_report_grant_before_reads() {
    for (label, input, grant, message) in [
        (
            "empty-input",
            "",
            "reports/report.jsonl",
            "output preflight failed: InvalidPath",
        ),
        (
            "mismatched-report-grant",
            "input.qcfg",
            "reports/other.jsonl",
            "output preflight failed: Denied",
        ),
    ] {
        let mut case = Case::new(label);
        case.standard();
        let business = strings(&[
            "--rules",
            "rules.qrules",
            "--report-new",
            "reports/report.jsonl",
            input,
        ]);
        let reads = if input.is_empty() {
            vec!["rules.qrules"]
        } else {
            vec!["rules.qrules", "input.qcfg"]
        };
        let raw = case.argv(&reads, grant, &business, false);
        run(
            &case,
            &raw,
            &business,
            "reports/report.jsonl",
            Expected::rejected(message, true),
        );
        assert!(!case.app.join(grant).exists());
    }
}

#[test]
fn native_cli_host_rejects_bad_boundaries_values_and_unsupported_capability_paths() {
    let mut cases = vec![
        (
            "host-missing-boundary",
            vec![],
            "the -- boundary is required",
        ),
        (
            "host-unknown",
            strings(&["--not-a-runner-flag", "x", "--"]),
            "unknown runner flag",
        ),
        (
            "host-option-value",
            strings(&["--allow-read-file", "--name", "--"]),
            "runner flag requires a separate value",
        ),
    ];
    for (label, path) in [
        ("host-cased-unicode", "é.qcfg"),
        ("host-kelvin", "K.qcfg"),
        ("host-tilde", "til~de.qcfg"),
        ("host-trailing-dot", "tail."),
        ("host-trailing-space", "tail "),
        ("host-ads", "input.qcfg:stream"),
        ("host-device", "NUL.txt"),
        ("host-control", "control\u{1f}.qcfg"),
    ] {
        cases.push((
            label,
            strings(&["--allow-read-file", path, "--"]),
            "invalid capability path",
        ));
    }
    for (label, tail, error) in cases {
        let mut case = Case::new(label);
        case.standard();
        let mut raw = vec!["--app-base".into(), case.app.to_str().unwrap().into()];
        raw.extend(tail);
        let expected_stderr = format!("qi runner: Arguments({})\n", quote(error));
        fs::write(case.root.join("argv.json"), array(&raw)).unwrap();
        fs::write(case.root.join("expected.stdout"), []).unwrap();
        fs::write(
            case.root.join("expected.stderr"),
            expected_stderr.as_bytes(),
        )
        .unwrap();
        let before = case.snapshot("before");
        let os = Command::new(env!("CARGO_BIN_EXE_qi-config-check"))
            .args(&raw)
            .current_dir(&case.cwd)
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        fs::write(case.root.join("os.stdout"), &os.stdout).unwrap();
        fs::write(case.root.join("os.stderr"), &os.stderr).unwrap();
        fs::write(
            case.root.join("os.exit.txt"),
            format!("{:?}\n", os.status.code()),
        )
        .unwrap();
        let parsed = parse_command(raw.iter().map(OsString::from));
        let parsed_text = format!("{parsed:?}\n");
        fs::write(case.root.join("parse-command.txt"), &parsed_text).unwrap();
        let preserved = case.snapshot("os-after");
        let residue = case.residue("os-after");
        let report_exists = case.app.join("reports/report.jsonl").exists();
        fs::write(case.root.join("case-manifest.json"), format!(concat!(
            "{{\"mode\":\"os_process_and_parse_command_only\",\"raw_argv\":{},\"expected_exit\":70,\"actual_exit\":{},",
            "\"stdout_exact\":{},\"stderr_exact\":{},\"expected_error\":{},\"actual_parse\":{},\"report_exists\":{},",
            "\"originals_preserved\":{},\"usage\":null,\"note\":\"Host rejection; execute was not called. No OS process I/O counters are claimed.\"}}\n"),
            array(&raw), os.status.code().map(|n| n.to_string()).unwrap_or_else(|| "null".into()),
            os.stdout.is_empty(), os.stderr == expected_stderr.as_bytes(), quote(error), quote(&parsed_text),
            report_exists, preserved)).unwrap();
        println!("argument evidence: {}", case.root.display());
        assert_eq!(os.status.code(), Some(70));
        assert!(os.stdout.is_empty());
        assert_eq!(os.stderr, expected_stderr.as_bytes());
        assert_eq!(
            parsed.err().map(|e| format!("{e:?}")),
            Some(format!("Arguments({})", quote(error)))
        );
        assert!(before && preserved && residue.is_empty());
        assert!(!report_exists);
    }
}
