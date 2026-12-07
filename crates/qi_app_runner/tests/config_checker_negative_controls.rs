#![cfg(windows)]
//! PT30: the host runs deliberately wrong Qi, and an independent acceptance
//! process must reject it. No application-source copy or replacement golden is
//! written; only compiled v11 artifacts and observed evidence leave memory.
use lyi_build::{
    encode_artifact, ArtifactMemberSpans, ArtifactMetadata, ArtifactSource, ArtifactTypeSpans,
    CodecAbort, CodecControl, CodecLimits, CodecOptions,
};
use lyi_bytecode::{
    schema::{ListSchemaLimits, RawDeclKind, SchemaLimits},
    PreparationLimits, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::application::{AppControl, AppFailure, AppUsage, PublicationState};
use qi_app_runner::{
    artifact::{load_application_artifact, MAX_ARTIFACT_BYTES},
    compile_application, development_limits, execute, LaunchConfig, RunnerError,
};
use std::{
    ffi::c_void,
    fs,
    io::{self, Write},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SOURCE_PATH: &str = "apps/config-checker/src/main.qi";
const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
const GOLDEN_PATH: &str = "verification/config-checker/fixtures/original-three.expected.jsonl";
const GOLDEN: &[u8] =
    include_bytes!("../../../verification/config-checker/fixtures/original-three.expected.jsonl");
const FIXTURES: [(&str, &[u8]); 4] = [
    (
        "rules.qrules",
        include_bytes!("../../../verification/config-checker/fixtures/rules.qrules"),
    ),
    (
        "good.qcfg",
        include_bytes!("../../../verification/config-checker/fixtures/good.qcfg"),
    ),
    (
        "bad-values.qcfg",
        include_bytes!("../../../verification/config-checker/fixtures/bad-values.qcfg"),
    ),
    (
        "missing.qcfg",
        include_bytes!("../../../verification/config-checker/fixtures/missing.qcfg"),
    ),
];
const REPORT: &str = "report.jsonl";
const CHILD: &str = "golden_comparator_child";
const CHILD_ENV: &str = "QI_PT30_COMPARE_FIXTURE_JSON";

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
#[link(name = "bcrypt")]
extern "system" {
    fn BCryptOpenAlgorithmProvider(
        algorithm: *mut *mut c_void,
        id: *const u16,
        implementation: *const u16,
        flags: u32,
    ) -> i32;
    fn BCryptHash(
        algorithm: *mut c_void,
        secret: *const u8,
        secret_bytes: u32,
        input: *const u8,
        input_bytes: u32,
        output: *mut u8,
        output_bytes: u32,
    ) -> i32;
    fn BCryptCloseAlgorithmProvider(algorithm: *mut c_void, flags: u32) -> i32;
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn sha256(bytes: &[u8]) -> String {
    let name: Vec<u16> = "SHA256\0".encode_utf16().collect();
    let mut algorithm = std::ptr::null_mut();
    let mut digest = [0u8; 32];
    // SAFETY: all buffers live for the call, lengths match their allocations,
    // and the successful provider handle is closed before returning.
    unsafe {
        assert!(
            BCryptOpenAlgorithmProvider(&mut algorithm, name.as_ptr(), std::ptr::null(), 0) >= 0
        );
        let status = BCryptHash(
            algorithm,
            std::ptr::null(),
            0,
            bytes.as_ptr(),
            u32::try_from(bytes.len()).unwrap(),
            digest.as_mut_ptr(),
            32,
        );
        let closed = BCryptCloseAlgorithmProvider(algorithm, 0);
        assert!(status >= 0 && closed >= 0);
    }
    hex(&digest)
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
fn array(values: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", values.into_iter().collect::<Vec<_>>().join(","))
}
fn save_json(path: impl AsRef<Path>, value: String) {
    fs::write(path, format!("{value}\n")).unwrap();
}
fn project() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn plain(path: &Path) -> String {
    let path = path.to_str().unwrap();
    path.strip_prefix("\\\\?\\").unwrap_or(path).to_owned()
}
fn evidence(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let parent = project().join("target/verification");
    fs::create_dir_all(&parent).unwrap();
    let path = parent.join(format!(
        "continuation-pt18-30-negative-{label}-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&path).unwrap();
    PathBuf::from(plain(&path.canonicalize().unwrap()))
}
fn fixtures(base: &Path) {
    for (name, bytes) in FIXTURES {
        fs::write(base.join(name), bytes).unwrap();
    }
}
#[derive(PartialEq, Eq)]
struct Original {
    path: PathBuf,
    bytes: Vec<u8>,
    volume: u32,
    index: u64,
}
impl Original {
    fn capture(path: PathBuf) -> Self {
        let file = fs::File::open(&path).unwrap();
        let mut info = FileInformation::default();
        // SAFETY: file is live and info has BY_HANDLE_FILE_INFORMATION layout.
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
            0
        );
        Self {
            bytes: fs::read(&path).unwrap(),
            path,
            volume: info.volume,
            index: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
        }
    }
    fn json(&self) -> String {
        // Keep production Qi text in memory. Only source identity and digest
        // enter evidence; complete fixture bytes remain independently recorded.
        let complete_bytes_hex = if self.path.ends_with(SOURCE_PATH) {
            "null".into()
        } else {
            quote(&hex(&self.bytes))
        };
        format!("{{\"path\":{},\"volume\":{},\"file_index\":{},\"byte_length\":{},\"sha256\":{},\"complete_bytes_hex\":{}}}",
            quote(&plain(&self.path)), self.volume, self.index, self.bytes.len(),
            quote(&sha256(&self.bytes)), complete_bytes_hex)
    }
}
fn originals(base: &Path, artifact: &Path) -> Vec<Original> {
    let mut paths = vec![
        project().join(SOURCE_PATH),
        project().join(GOLDEN_PATH),
        artifact.to_owned(),
    ];
    for (name, _) in FIXTURES {
        paths.push(base.join(name));
        paths.push(
            project()
                .join("verification/config-checker/fixtures")
                .join(name),
        );
    }
    paths.into_iter().map(Original::capture).collect()
}
fn no_temporaries(base: &Path) -> bool {
    fs::read_dir(base).unwrap().all(|entry| {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        !name.contains(".tmp") && !name.starts_with(".qi-")
    })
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
fn metadata(program: &VerifiedProgram, source_len: usize) -> ArtifactMetadata {
    let unknown = Span::empty(SourceId::new(u32::MAX), 0);
    let types = program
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
    ArtifactMetadata {
        sources: vec![ArtifactSource {
            id: SourceId::new(0),
            path: SOURCE_PATH.into(),
            utf8_bytes: source_len.try_into().unwrap(),
        }],
        types,
    }
}
fn compile_artifact(source: &str) -> Vec<u8> {
    let control = AppControl::new(Some(Instant::now() + Duration::from_secs(30)));
    let program = compile_application(source, &development_limits(), &control).unwrap();
    let bytes = encode_artifact(
        &program,
        &metadata(&program, source.len()),
        &Policy::new().options(),
    )
    .unwrap();
    assert_eq!(bytes.get(6..8), Some(11u16.to_le_bytes().as_slice()));
    bytes
}
fn original_artifact() -> &'static [u8] {
    static BYTES: OnceLock<Vec<u8>> = OnceLock::new();
    BYTES.get_or_init(|| compile_artifact(SOURCE))
}
fn mutate(before: &str, after: &str) -> String {
    assert_eq!(
        SOURCE.matches(before).count(),
        1,
        "mutation must identify one owner expression"
    );
    SOURCE.replacen(before, after, 1)
}
fn config(base: &Path, report: &str) -> LaunchConfig {
    LaunchConfig {
        base: plain(base),
        read_files: FIXTURES.iter().map(|(n, _)| (*n).into()).collect(),
        new_utf8: Some(report.into()),
        argv: [
            "--rules",
            "rules.qrules",
            "--report-new",
            report,
            "good.qcfg",
            "bad-values.qcfg",
            "missing.qcfg",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    }
}
fn cli_arguments(base: &Path, artifact: Option<&Path>) -> Vec<String> {
    let mut args = vec!["--app-base".into(), plain(base)];
    if let Some(path) = artifact {
        args.extend(["--artifact".into(), plain(path)]);
    }
    for (name, _) in FIXTURES {
        args.extend(["--allow-read-file".into(), name.into()]);
    }
    args.extend(
        [
            "--allow-new-utf8",
            REPORT,
            "--",
            "--rules",
            "rules.qrules",
            "--report-new",
            REPORT,
            "good.qcfg",
            "bad-values.qcfg",
            "missing.qcfg",
        ]
        .into_iter()
        .map(String::from),
    );
    args
}
fn command_vector(program: &Path, arguments: &[String]) -> String {
    array(std::iter::once(quote(&plain(program))).chain(arguments.iter().map(|a| quote(a))))
}
fn store_output(base: &Path, prefix: &str, output: &Output) {
    fs::write(base.join(format!("{prefix}.stdout")), &output.stdout).unwrap();
    fs::write(base.join(format!("{prefix}.stderr")), &output.stderr).unwrap();
    fs::write(
        base.join(format!("{prefix}.exit.txt")),
        output
            .status
            .code()
            .map_or_else(|| "null".into(), |n| n.to_string()),
    )
    .unwrap();
}
fn app_usage(usage: &AppUsage) -> String {
    format!("{{\"instructions\":{},\"execution_work\":{},\"execution_workspace_bytes\":{},\"value_work\":{},\"stored_nodes\":{},\"stored_slots\":{},\"stored_string_bytes\":{},\"list_checkpoints\":{},\"read_attempts\":{},\"read_bytes\":{},\"preflight_calls\":{},\"io_work\":{},\"io_request_bytes\":{},\"gateway_open_handles_snapshot\":{},\"peak_open_handles\":{}}}",
        usage.execution.instructions, usage.execution.work, usage.execution.workspace_bytes,
        usage.values.work, usage.values.stored_nodes, usage.values.stored_slots,
        usage.values.stored_string_bytes, usage.lists.checkpoints, usage.io.read_attempts,
        usage.io.read_bytes, usage.io.preflight_calls, usage.io.work, usage.io.request_bytes,
        usage.io.open_handles, usage.io.peak_open_handles)
}
fn contract() -> String {
    format!("{{\"schema\":\"pt30-fixed-golden-comparison-1\",\"golden_reference\":{},\"golden_sha256\":{},\"golden_bytes\":{},\"exit_code\":1,\"stdout\":\"failed: report saved to report.jsonl\\n\",\"stderr\":\"\",\"diagnostics\":5}}\n",
        quote(GOLDEN_PATH), quote(&sha256(GOLDEN)), GOLDEN.len())
}

/// Only the parent invokes this ignored, fixed comparator. It has no production
/// flag and accepts no alternate expected report, expected status, or assertion.
#[test]
#[ignore = "fixed comparator subprocess used by the PT30 parent tests"]
fn golden_comparator_child() {
    let fixture_json = PathBuf::from(std::env::var_os(CHILD_ENV).expect("PT30 child fixture JSON"));
    let base = fixture_json.parent().unwrap();
    println!("PT30_COMPARATOR_STARTED");
    io::stdout().flush().unwrap();
    assert_eq!(
        fs::read(&fixture_json).unwrap(),
        contract().as_bytes(),
        "PT30 comparator infrastructure: contract"
    );
    let report =
        fs::read(base.join(REPORT)).expect("PT30 comparator infrastructure: published report");
    let exit = fs::read_to_string(base.join("actual.exit.txt")).unwrap();
    let stdout = fs::read(base.join("actual.stdout")).unwrap();
    let stderr = fs::read(base.join("actual.stderr")).unwrap();
    save_json(base.join("comparison.actual.json"), format!("{{\"report_bytes\":{},\"report_sha256\":{},\"exit_code\":{},\"stdout_hex\":{},\"stderr_hex\":{}}}",
        report.len(), quote(&sha256(&report)), exit, quote(&hex(&stdout)), quote(&hex(&stderr))));
    assert_eq!(
        fs::read(base.join("originals.before.json")).unwrap(),
        fs::read(base.join("originals.after.json")).unwrap(),
        "PT30 comparator infrastructure: input identity or bytes changed"
    );
    assert!(
        no_temporaries(base),
        "PT30 comparator infrastructure: temporary leaked"
    );
    for (name, bytes) in FIXTURES {
        assert_eq!(
            fs::read(base.join(name)).unwrap(),
            bytes,
            "PT30 comparator infrastructure: fixture changed"
        );
    }
    assert_eq!(
        report.as_slice(),
        GOLDEN,
        "PT30 comparator mismatch: report_bytes"
    );
    assert_eq!(exit, "1", "PT30 comparator mismatch: exit_code");
    assert_eq!(
        stdout, b"failed: report saved to report.jsonl\n",
        "PT30 comparator mismatch: stdout"
    );
    assert!(stderr.is_empty(), "PT30 comparator mismatch: stderr");
    assert_eq!(GOLDEN.len(), 1251);
    assert!(
        !report.starts_with(&[0xef, 0xbb, 0xbf])
            && !report.contains(&b'\r')
            && report.last() == Some(&b'\n')
    );
    let report = std::str::from_utf8(&report).unwrap();
    assert_eq!(report.matches("\"record\":\"diagnostic\"").count(), 5);
    assert_eq!(report.matches("\"record\":\"file_result\"").count(), 3);
    assert!(report.ends_with("\"diagnostics\":5}\n"));
    println!("PT30_COMPARATOR_PASSED");
}

struct ObservedCase {
    json: String,
    passed: bool,
}

fn run_case(
    group: &Path,
    label: &str,
    artifact: &Path,
    embedded: bool,
    source_sha256: &str,
    expected_mismatch: Option<&str>,
) -> ObservedCase {
    let base = group.join(label);
    fs::create_dir(&base).unwrap();
    fixtures(&base);
    let before = originals(&base, artifact);
    save_json(
        base.join("originals.before.json"),
        array(before.iter().map(Original::json)),
    );
    fs::write(base.join("fixture.json"), contract()).unwrap();
    let executable = Path::new(env!("CARGO_BIN_EXE_qi-config-check"));
    let args = cli_arguments(&base, (!embedded).then_some(artifact));
    let vector = command_vector(executable, &args);
    let started = Instant::now();
    let output = Command::new(executable).args(&args).output().unwrap();
    let seconds = started.elapsed().as_secs_f64();
    store_output(&base, "actual", &output);
    let report = fs::read(base.join(REPORT)).ok();
    let artifact_bytes = fs::read(artifact).unwrap();
    save_json(base.join("manifest.json"), format!("{{\"case\":{},\"mode\":{},\"command_vector\":{},\"source_reference\":{},\"source_sha256\":{},\"production_source_sha256\":{},\"artifact_path\":{},\"artifact_sha256\":{},\"artifact_bytes\":{},\"golden_reference\":{},\"golden_sha256\":{},\"memory_source_only\":true}}",
        quote(label), quote(if embedded { "embedded" } else { "v11-artifact" }), vector,
        quote(SOURCE_PATH), quote(source_sha256), quote(&sha256(SOURCE.as_bytes())),
        quote(&plain(artifact)), quote(&sha256(&artifact_bytes)), artifact_bytes.len(),
        quote(GOLDEN_PATH), quote(&sha256(GOLDEN))));
    save_json(base.join("expected.json"), format!("{{\"acceptance_contract\":{},\"expected_comparator_mismatch\":{},\"expected_report_exists\":true}}",
        contract().trim(), expected_mismatch.map_or_else(|| "null".into(), quote)));
    let report_text = report.as_deref().and_then(|b| std::str::from_utf8(b).ok());
    let diagnostics = report_text.map_or(0, |s| s.matches("\"record\":\"diagnostic\"").count());
    save_json(base.join("actual.json"), format!("{{\"os_exit_code\":{},\"report_present\":{},\"report_bytes\":{},\"report_sha256\":{},\"diagnostics\":{},\"stdout_hex\":{},\"stderr_hex\":{},\"seconds\":{seconds}}}",
        output.status.code().map_or_else(|| "null".into(), |c| c.to_string()), report.is_some(),
        report.as_ref().map_or(0, Vec::len), report.as_ref().map_or_else(|| "null".into(), |b| quote(&sha256(b))),
        diagnostics, quote(&hex(&output.stdout)), quote(&hex(&output.stderr))));

    // CLI counters are not public. Obtain separately labelled real measurements
    // by decoding the very same artifact and executing it with a fresh report.
    // These measurements never stand in for the CLI output or OS exit status.
    let control = AppControl::new(Some(Instant::now() + Duration::from_secs(30)));
    let loaded = load_application_artifact(&plain(artifact), &control).unwrap();
    let measured = execute(
        loaded.program(),
        config(&base, "usage-report.jsonl"),
        &development_limits(),
        &control,
    );
    let measured_matches = match &measured {
        Ok(outcome) => {
            let measured_report = fs::read(base.join("usage-report.jsonl")).unwrap();
            save_json(base.join("usage.json"), format!("{{\"measurement\":\"separate-execute-of-same-v11-artifact\",\"cli_usage_exposed\":false,\"artifact_sha256\":{},\"codec_work\":{},\"codec_workspace_bytes\":{},\"artifact_file_read_bytes\":{},\"prepare_work\":{},\"prepare_workspace_bytes\":{},\"application\":{},\"local_open_handles_final\":{},\"local_cleanup_failures\":{},\"publication\":{},\"metered_exit_code\":{},\"metered_report_sha256\":{}}}",
                quote(&sha256(&artifact_bytes)), loaded.codec_usage.work, loaded.codec_usage.workspace_bytes,
                loaded.file_usage.read_bytes, loaded.program().usage().work, loaded.program().usage().workspace_bytes,
                app_usage(&outcome.result.usage), outcome.local_io.open_handles, outcome.local_io.cleanup_failures,
                quote(&format!("{:?}", outcome.publication)), outcome.result.exit_code, quote(&sha256(&measured_report))));
            Some(measured_report.as_slice()) == report.as_deref()
                && Some(outcome.result.exit_code) == output.status.code().map(i64::from)
                && outcome.result.stdout == "failed: report saved to usage-report.jsonl\n"
                && outcome.result.stderr.is_empty()
                && outcome.publication == PublicationState::Published
                && outcome.local_io.open_handles == 0
                && outcome.local_io.cleanup_failures == 0
        }
        Err(error) => {
            save_json(
                base.join("usage.json"),
                format!(
                    "{{\"measurement\":\"separate-execute-of-same-v11-artifact\",\"error\":{}}}",
                    quote(&format!("{error:?}"))
                ),
            );
            false
        }
    };
    drop(measured);
    drop(loaded);
    let after = originals(&base, artifact);
    save_json(
        base.join("originals.after.json"),
        array(after.iter().map(Original::json)),
    );

    let compare_exe = std::env::current_exe().unwrap();
    let compare_args: Vec<String> = [
        "--exact",
        CHILD,
        "--ignored",
        "--nocapture",
        "--test-threads=1",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let comparison = Command::new(&compare_exe)
        .args(&compare_args)
        .env(CHILD_ENV, base.join("fixture.json"))
        .output()
        .unwrap();
    store_output(&base, "comparator", &comparison);
    // This is the real assertion diagnostic; there is no synthesized failure.
    fs::write(base.join("comparator.failure.txt"), &comparison.stderr).unwrap();
    let child_stdout = String::from_utf8_lossy(&comparison.stdout);
    let child_stderr = String::from_utf8_lossy(&comparison.stderr);
    let child_ran = child_stdout.contains("PT30_COMPARATOR_STARTED")
        && child_stdout.contains("running 1 test")
        && base.join("comparison.actual.json").exists();
    let comparator_expected = match expected_mismatch {
        Some(category) => {
            comparison.status.code() == Some(101)
                && child_ran
                && child_stdout.contains("1 failed")
                && !child_stdout.contains("PT30_COMPARATOR_PASSED")
                && child_stderr.contains("panicked at")
                && child_stderr.contains(&format!("PT30 comparator mismatch: {category}"))
        }
        None => {
            comparison.status.success()
                && child_ran
                && child_stdout.contains("1 passed")
                && child_stdout.contains("PT30_COMPARATOR_PASSED")
                && comparison.stderr.is_empty()
        }
    };
    let report_dimension = if expected_mismatch == Some("report_bytes") {
        report_text.is_some_and(|text| {
            diagnostics == 4
                && text.ends_with("\"diagnostics\":4}\n")
                && !text.contains("\"code\":\"KV_INT_RANGE\"")
                && text.contains(
                    "\"file\":\"bad-values.qcfg\",\"status\":\"failed\",\"diagnostics\":2",
                )
        })
    } else {
        report.as_deref() == Some(GOLDEN)
    };
    let exit_dimension = output.status.code()
        == Some(if expected_mismatch == Some("exit_code") {
            0
        } else {
            1
        });
    let checks = [
        ("real_comparator_expected_result", comparator_expected),
        (
            "fixture_source_golden_artifact_bytes_and_identity_preserved",
            before == after,
        ),
        ("report_dimension", report_dimension),
        ("os_exit_dimension", exit_dimension),
        (
            "cli_stdout_exact",
            output.stdout == b"failed: report saved to report.jsonl\n",
        ),
        ("cli_stderr_empty", output.stderr.is_empty()),
        ("no_temporary", no_temporaries(&base)),
        ("independent_metered_execute_matches_cli", measured_matches),
    ];
    let passed = checks.iter().all(|(_, ok)| *ok);
    let json = format!("{{\"case\":{},\"passed\":{},\"expected_mismatch\":{},\"comparator_os_exit\":{},\"comparator_command_vector\":{},\"comparator_fixture_json\":{},\"checks\":{{{}}}}}",
        quote(label), passed, expected_mismatch.map_or_else(|| "null".into(), quote),
        comparison.status.code().map_or_else(|| "null".into(), |c| c.to_string()),
        command_vector(&compare_exe, &compare_args), quote(&plain(&base.join("fixture.json"))),
        checks.iter().map(|(name, ok)| format!("{}:{ok}", quote(name))).collect::<Vec<_>>().join(","));
    save_json(base.join("parent.json"), json.clone());
    ObservedCase { json, passed }
}

fn run_sequence(
    label: &str,
    mutant: String,
    mutation_before: &str,
    mutation_after: &str,
    mismatch: &str,
) {
    let root = evidence(label);
    let original = root.join("original.v11.lybc");
    let wrong = root.join("mutant.v11.lybc");
    fs::write(&original, original_artifact()).unwrap();
    fs::write(&wrong, compile_artifact(&mutant)).unwrap();
    save_json(root.join("manifest.json"), format!("{{\"group\":{},\"source_reference\":{},\"source_sha256\":{},\"mutant_source_sha256\":{},\"unique_before\":{},\"unique_after\":{},\"mutant_source_saved\":false,\"golden_reference\":{},\"golden_sha256\":{},\"original_artifact_sha256\":{},\"mutant_artifact_sha256\":{},\"sequence\":[\"embedded-green\",\"artifact-green\",\"mutant-red\",\"restored-green\"]}}",
        quote(label), quote(SOURCE_PATH), quote(&sha256(SOURCE.as_bytes())), quote(&sha256(mutant.as_bytes())),
        quote(mutation_before), quote(mutation_after), quote(GOLDEN_PATH), quote(&sha256(GOLDEN)),
        quote(&sha256(original_artifact())), quote(&sha256(&fs::read(&wrong).unwrap()))));
    let original_hash = sha256(SOURCE.as_bytes());
    let mutant_hash = sha256(mutant.as_bytes());
    save_json(root.join("expected.json"), format!("{{\"golden_reference\":{},\"golden_bytes\":1251,\"sequence\":[\"embedded-green\",\"artifact-green\",\"mutant-red\",\"restored-green\"],\"comparator_os_exits\":[0,0,101,0],\"mutant_mismatch\":{}}}",
        quote(GOLDEN_PATH), quote(mismatch)));
    let cases = [
        run_case(
            &root,
            "embedded-green",
            &original,
            true,
            &original_hash,
            None,
        ),
        run_case(
            &root,
            "artifact-green",
            &original,
            false,
            &original_hash,
            None,
        ),
        run_case(
            &root,
            "mutant-red",
            &wrong,
            false,
            &mutant_hash,
            Some(mismatch),
        ),
        run_case(
            &root,
            "restored-green",
            &original,
            false,
            &original_hash,
            None,
        ),
    ];
    let passed = cases.iter().all(|case| case.passed);
    save_json(
        root.join("parent.json"),
        format!(
            "{{\"group\":{},\"passed\":{},\"original_golden_reference\":{},\"sequence\":{}}}",
            quote(label),
            passed,
            quote(GOLDEN_PATH),
            array(cases.iter().map(|case| case.json.clone()))
        ),
    );
    save_json(
        root.join("actual.json"),
        format!(
            "{{\"group\":{},\"passed\":{},\"sequence\":{}}}",
            quote(label),
            passed,
            array(cases.iter().map(|case| case.json.clone()))
        ),
    );
    save_json(root.join("usage.json"), format!("{{\"measurement\":\"per-case-separate-execute-of-same-artifact\",\"cli_usage_exposed\":false,\"per_case_usage_files\":{}}}",
        array(["embedded-green", "artifact-green", "mutant-red", "restored-green"].iter()
            .map(|case| quote(&format!("{case}/usage.json"))))));
    println!("PT30 negative-control evidence: {}", root.display());
    assert!(
        passed,
        "PT30 {label} sequence failed; actual evidence {}",
        root.display()
    );
}

#[test]
fn wrong_qi_business_result_is_rejected_by_real_golden_subprocess_green_red_green() {
    let before = "if number > rule.upper { invalid = true }";
    let after = "if number > rule.upper { invalid = false }";
    run_sequence(
        "business-result",
        mutate(before, after),
        before,
        after,
        "report_bytes",
    );
}

#[test]
fn wrong_qi_app_result_exit_is_independently_rejected_green_red_green() {
    let before = "return AppResult(exit_code: exit_code, stdout: status";
    let after = "return AppResult(exit_code: 0, stdout: status";
    run_sequence(
        "app-result-exit",
        mutate(before, after),
        before,
        after,
        "exit_code",
    );
}

#[test]
fn report_export_capacity_fault_fails_checked_execution_without_final_report_or_fallback() {
    let root = evidence("report-export-fault");
    fixtures(&root);
    let artifact = root.join("original.v11.lybc");
    fs::write(&artifact, original_artifact()).unwrap();
    let before = originals(&root, &artifact);
    save_json(
        root.join("originals.before.json"),
        array(before.iter().map(Original::json)),
    );
    let control = AppControl::new(Some(Instant::now() + Duration::from_secs(30)));
    let loaded = load_application_artifact(&plain(&artifact), &control).unwrap();
    let mut limits = development_limits();
    limits.max_report_bytes = 0;
    let launch = config(&root, REPORT);
    save_json(root.join("manifest.json"), format!("{{\"case\":\"report-export-capacity-zero\",\"entry\":\"execute\",\"process_os_exit_code\":null,\"source_reference\":{},\"source_sha256\":{},\"artifact_sha256\":{},\"golden_reference\":{},\"max_report_bytes\":0,\"business_argv\":{},\"command_vector\":null,\"host_report_fallback\":false}}",
        quote(SOURCE_PATH), quote(&sha256(SOURCE.as_bytes())), quote(&sha256(original_artifact())),
        quote(GOLDEN_PATH), array(launch.argv.iter().map(|v| quote(v)))));
    save_json(root.join("expected.json"), "{\"kind\":\"RunnerError::Application\",\"root_cause\":\"Limit(export_list_bytes)\",\"measured_usage\":true,\"report_present\":false,\"publication\":\"Pending\",\"golden_fallback\":false}".into());
    let started = Instant::now();
    let executed = execute(loaded.program(), launch, &limits, &control);
    let seconds = started.elapsed().as_secs_f64();
    let (failure, root_cause, usage, recognized) = match &executed {
        Err(RunnerError::Application(failure)) => (
            format!("{failure:?}"),
            format!("{:?}", failure.root_cause()),
            failure.usage(),
            matches!(failure.root_cause(), AppFailure::Limit("export_list_bytes")),
        ),
        Err(error) => (
            format!("{error:?}"),
            "unexpected runner failure".into(),
            None,
            false,
        ),
        Ok(outcome) => (
            format!("unexpected AppResult: {:?}", outcome.result),
            "AppResult".into(),
            None,
            false,
        ),
    };
    fs::write(root.join("failure.raw.txt"), &failure).unwrap();
    // execute returns an error before terminal delivery; these are observed
    // absent terminal emissions, not a fabricated CLI exit code.
    fs::write(root.join("actual.stdout"), b"").unwrap();
    fs::write(root.join("actual.stderr"), b"").unwrap();
    save_json(root.join("actual.json"), format!("{{\"root_cause\":{},\"failure\":{},\"report_present\":{},\"publication\":{},\"seconds\":{seconds},\"process_os_exit_code\":null}}",
        quote(&root_cause), quote(&failure), root.join(REPORT).exists(), quote(&format!("{:?}", control.state()))));
    save_json(
        root.join("usage.json"),
        usage.map_or_else(|| "{\"available\":false}".into(), app_usage),
    );
    let after = originals(&root, &artifact);
    save_json(
        root.join("originals.after.json"),
        array(after.iter().map(Original::json)),
    );
    let checks = [
        ("real_checked_export_failure", recognized),
        (
            "measured_execution_and_four_reads",
            usage.is_some_and(|u| {
                u.execution.instructions > 0 && u.io.read_attempts == 4 && u.io.preflight_calls == 1
            }),
        ),
        ("no_final_report", !root.join(REPORT).exists()),
        (
            "publication_pending",
            control.state() == PublicationState::Pending,
        ),
        ("originals_preserved", before == after),
        ("no_temporary", no_temporaries(&root)),
    ];
    let passed = checks.iter().all(|(_, ok)| *ok);
    save_json(
        root.join("parent.json"),
        format!(
            "{{\"case\":\"report-export-capacity-zero\",\"passed\":{},\"checks\":{{{}}}}}",
            passed,
            checks
                .iter()
                .map(|(name, ok)| format!("{}:{ok}", quote(name)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    );
    println!("PT30 report-export fault evidence: {}", root.display());
    assert!(
        passed,
        "PT30 report export fault failed; evidence {}",
        root.display()
    );
}
