#![cfg(windows)]
use lyi_build::*;
use lyi_bytecode::{
    prepare_program,
    schema::{ListSchemaLimits, RawDeclKind, SchemaLimits},
    BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationLimits, Type,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::application::{AppControl, AppFailure};
use qi_app_runner::{
    artifact::{load_application_artifact, MAX_ARTIFACT_BYTES},
    compile_application, development_limits, execute, LaunchConfig, RunnerError,
};
use std::{
    ffi::c_void,
    fs::{self, OpenOptions},
    io::{self, Read},
    os::windows::{
        io::{AsRawHandle, FromRawHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
const GOLDEN: &[u8] =
    include_bytes!("../../../verification/config-checker/fixtures/original-three.expected.jsonl");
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
    fn CreatePipe(
        read: *mut *mut c_void,
        write: *mut *mut c_void,
        security: *const c_void,
        size: u32,
    ) -> i32;
    fn GetNamedPipeInfo(
        pipe: *mut c_void,
        flags: *mut u32,
        outbound: *mut u32,
        inbound: *mut u32,
        instances: *mut u32,
    ) -> i32;
    fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
}
fn identity(path: &Path) -> (u32, u64) {
    let file = fs::File::open(path).unwrap();
    let mut info = FileInformation::default();
    // SAFETY: the file remains live and info has BY_HANDLE_FILE_INFORMATION layout.
    assert_ne!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
        0
    );
    (
        info.volume,
        (u64::from(info.index_high) << 32) | u64::from(info.index_low),
    )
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
fn metadata(program: &lyi_bytecode::VerifiedProgram) -> ArtifactMetadata {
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
            path: "apps/config-checker/src/main.qi".into(),
            utf8_bytes: SOURCE.len() as u32,
        }],
        types,
    }
}
fn real_artifact() -> &'static [u8] {
    static ENCODED: OnceLock<Vec<u8>> = OnceLock::new();
    ENCODED.get_or_init(|| {
        let control = AppControl::new(Some(Instant::now() + Duration::from_secs(30)));
        let program = compile_application(SOURCE, &development_limits(), &control).unwrap();
        encode_artifact(&program, &metadata(&program), &Policy::new().options()).unwrap()
    })
}
fn evidence(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/verification")
        .join(format!(
            "continuation-pt15-27-artifact-{label}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir(&path).unwrap();
    let full = path.canonicalize().unwrap();
    PathBuf::from(
        full.to_str()
            .unwrap()
            .strip_prefix("\\\\?\\")
            .unwrap_or(full.to_str().unwrap()),
    )
}
fn fixture(root: &Path) {
    for (name, contents) in [
        (
            "rules.qrules",
            include_bytes!("../../../verification/config-checker/fixtures/rules.qrules").as_slice(),
        ),
        (
            "good.qcfg",
            include_bytes!("../../../verification/config-checker/fixtures/good.qcfg").as_slice(),
        ),
        (
            "bad-values.qcfg",
            include_bytes!("../../../verification/config-checker/fixtures/bad-values.qcfg")
                .as_slice(),
        ),
        (
            "missing.qcfg",
            include_bytes!("../../../verification/config-checker/fixtures/missing.qcfg").as_slice(),
        ),
    ] {
        fs::write(root.join(name), contents).unwrap();
    }
}
fn invoke(root: &Path, artifact: Option<&Path>, report: &str, label: &str) -> Output {
    invoke_with_base(root, root, artifact, report, label)
}
fn invoke_with_base(
    root: &Path,
    base: &Path,
    artifact: Option<&Path>,
    report: &str,
    label: &str,
) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_qi-config-check"));
    command.args(["--app-base", base.to_str().unwrap()]);
    if let Some(path) = artifact {
        command.args(["--artifact", path.to_str().unwrap()]);
    }
    for name in [
        "rules.qrules",
        "good.qcfg",
        "bad-values.qcfg",
        "missing.qcfg",
    ] {
        command.args(["--allow-read-file", name]);
    }
    command.args([
        "--allow-new-utf8",
        report,
        "--",
        "--rules",
        "rules.qrules",
        "--report-new",
        report,
        "good.qcfg",
        "bad-values.qcfg",
        "missing.qcfg",
    ]);
    let output = command.output().unwrap();
    fs::write(root.join(format!("{label}.stdout")), &output.stdout).unwrap();
    fs::write(root.join(format!("{label}.stderr")), &output.stderr).unwrap();
    fs::write(
        root.join(format!("{label}.exit.txt")),
        format!("{:?}\n", output.status.code()),
    )
    .unwrap();
    output
}

#[test]
fn real_application_artifact_cli_matches_embedded_source_and_original_golden() {
    let root = evidence("golden");
    fixture(&root);
    let path = root.join("program.v11.lybc");
    fs::write(&path, real_artifact()).unwrap();
    let names = [
        "rules.qrules",
        "good.qcfg",
        "bad-values.qcfg",
        "missing.qcfg",
        "program.v11.lybc",
    ];
    let before: Vec<_> = names
        .iter()
        .map(|name| fs::read(root.join(name)).unwrap())
        .collect();
    for (mode, artifact) in [("source", None), ("artifact", Some(path.as_path()))] {
        let report = format!("{mode}.jsonl");
        let output = invoke(&root, artifact, &report, mode);
        assert_eq!(
            output.status.code(),
            Some(1),
            "{mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            output.stdout,
            format!("failed: report saved to {report}\n").as_bytes()
        );
        assert!(output.stderr.is_empty());
        assert_eq!(fs::read(root.join(report)).unwrap(), GOLDEN);
    }
    for (name, bytes) in names.iter().zip(before) {
        assert_eq!(fs::read(root.join(name)).unwrap(), bytes);
    }
    let control = AppControl::new(Some(Instant::now() + Duration::from_secs(30)));
    let loaded = load_application_artifact(path.to_str().unwrap(), &control).unwrap();
    fs::write(root.join("usage.json"), format!(
        "{{\"artifact_bytes\":{},\"file_read_bytes\":{},\"file_request_bytes\":{},\"file_metadata_ops\":{},\"peak_open_handles\":{},\"codec_work\":{},\"codec_workspace_bytes\":{},\"prepare_work\":{},\"prepare_workspace_bytes\":{}}}\n",
        real_artifact().len(), loaded.file_usage.read_bytes, loaded.file_usage.request_bytes,
        loaded.file_usage.metadata_ops, loaded.file_usage.peak_open_handles,
        loaded.codec_usage.work, loaded.codec_usage.workspace_bytes,
        loaded.program().usage().work, loaded.program().usage().workspace_bytes)).unwrap();
    println!("artifact golden evidence: {}", root.display());
}

#[test]
fn artifact_binding_prevents_writes_and_parent_replacement_until_release() {
    let root = evidence("binding");
    let parent = root.join("owned");
    fs::create_dir(&parent).unwrap();
    let path = parent.join("program.v11.lybc");
    let alias = parent.join("alias.lybc");
    fs::write(&path, real_artifact()).unwrap();
    fs::hard_link(&path, &alias).unwrap();
    let original_identity = identity(&path);
    assert_eq!(identity(&alias), original_identity);
    let control = AppControl::new(Some(Instant::now() + Duration::from_secs(30)));
    let loaded = load_application_artifact(path.to_str().unwrap(), &control).unwrap();
    assert!(loaded.file_usage.open_handles > 1);
    for selected in [&path, &alias] {
        assert_eq!(
            OpenOptions::new()
                .write(true)
                .open(selected)
                .unwrap_err()
                .raw_os_error(),
            Some(32),
            "writes through {} must be denied",
            selected.display()
        );
    }
    assert_eq!(
        fs::remove_file(&path).unwrap_err().raw_os_error(),
        Some(32),
        "the selected artifact name must remain bound"
    );
    // Windows sharing locks protect the opened name and file data; they do not
    // pin every other hardlink name. Unlinking the alias is allowed, while the
    // selected artifact identity, name and complete bytes must survive.
    fs::remove_file(&alias).unwrap();
    assert!(!alias.exists());
    assert_eq!(identity(&path), original_identity);
    let moved = root.join("moved");
    assert_eq!(
        fs::rename(&parent, &moved).unwrap_err().raw_os_error(),
        Some(32)
    );
    assert_eq!(fs::read(&path).unwrap(), real_artifact());
    fs::write(root.join("binding.json"), format!(
        "{{\"selected_volume\":{},\"selected_file_index\":{},\"selected_unlink_os_code\":32,\"all_hardlink_write_os_codes\":[32,32],\"alias_unlink_allowed\":true,\"alias_name_pinned\":false,\"parent_rename_os_code\":32,\"selected_identity_preserved\":true,\"selected_complete_bytes_preserved\":true}}\n",
        original_identity.0, original_identity.1)).unwrap();
    drop(loaded);
    drop(OpenOptions::new().write(true).open(&path).unwrap());
    fs::rename(&parent, &moved).unwrap();
    fs::rename(&moved, &parent).unwrap();
    println!("artifact binding evidence: {}", root.display());
}

#[test]
fn rejected_artifacts_fail_before_business_base_probe_and_do_not_fall_back() {
    let root = evidence("reject");
    let unknown = Span::empty(SourceId::new(u32::MAX), 0);
    let typed = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                unknown,
                vec![Instruction::Return { span: unknown }],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &Policy::new().preparation,
    )
    .unwrap();
    let typed_bytes = encode_artifact(
        &typed,
        &ArtifactMetadata::default(),
        &Policy::new().options(),
    )
    .unwrap();
    let mut corrupt = real_artifact().to_vec();
    corrupt[0] = 0;
    let mut trailing = real_artifact().to_vec();
    trailing.push(0);
    let mut count_limit = real_artifact().to_vec();
    count_limit[36..40].copy_from_slice(&101_u32.to_le_bytes());
    let legacy = include_bytes!("../../../verification/artifact-v10/golden/minimal.lybc");
    let cases = [
        ("corrupt", corrupt, "BadMagic"),
        ("trailing", trailing, "InvalidLength"),
        ("source-count", count_limit, "LimitExceeded(Sources)"),
        ("typed", typed_bytes, "requires Application profile"),
        ("legacy", legacy.to_vec(), "requires artifact format 11"),
    ];
    // A missing business base proves that loader rejection precedes business
    // LocalServices construction, which would otherwise fail while binding it.
    let missing = root.join("nonexistent-business-base");
    for (label, bytes, expected) in cases {
        let path = root.join(format!("{label}.lybc"));
        fs::write(&path, &bytes).unwrap();
        let output = invoke_with_base(&root, &missing, Some(&path), "never.jsonl", label);
        assert_eq!(output.status.code(), Some(70));
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains(expected), "{label}: {stderr}");
        assert!(output.stdout.is_empty());
        assert!(!missing.exists());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
    println!("artifact rejection evidence: {}", root.display());
}

#[test]
fn artifact_file_limit_and_control_reject_before_decoding_or_business_io() {
    let root = evidence("limits");
    let large = root.join("large.lybc");
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&large)
        .unwrap();
    file.set_len(MAX_ARTIFACT_BYTES as u64 + 1).unwrap();
    drop(file);
    let error = load_application_artifact(large.to_str().unwrap(), &AppControl::new(None))
        .err()
        .unwrap();
    assert!(format!("{error}").contains("file byte limit"));
    let absent = root.join("never-created.lybc");
    let cancelled = AppControl::new(None);
    assert!(cancelled.cancel());
    assert!(matches!(
        load_application_artifact(absent.to_str().unwrap(), &cancelled),
        Err(RunnerError::Application(AppFailure::Cancelled))
    ));
    let expired = AppControl::new(Some(Instant::now() - Duration::from_secs(1)));
    assert!(matches!(
        load_application_artifact(absent.to_str().unwrap(), &expired),
        Err(RunnerError::Application(AppFailure::DeadlineExceeded))
    ));
    let valid = root.join("program.v11.lybc");
    fs::write(&valid, real_artifact()).unwrap();
    let running = AppControl::new(None);
    let loaded = load_application_artifact(valid.to_str().unwrap(), &running).unwrap();
    assert!(running.cancel());
    let report = root.join("never.jsonl");
    let config = LaunchConfig {
        base: root.to_str().unwrap().into(),
        read_files: vec![],
        new_utf8: Some("never.jsonl".into()),
        argv: vec![],
    };
    assert!(matches!(
        execute(loaded.program(), config, &development_limits(), &running),
        Err(RunnerError::Application(AppFailure::Cancelled))
    ));
    assert!(!report.exists());
    println!("artifact limits evidence: {}", root.display());
}

#[test]
fn artifact_grant_is_not_a_business_read_grant_and_never_allows_output_overwrite() {
    let root = evidence("capabilities");
    fixture(&root);
    let path = root.join("program.v11.lybc");
    let alias = root.join("artifact-alias.lybc");
    fs::write(&path, real_artifact()).unwrap();
    fs::hard_link(&path, &alias).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_qi-config-check"))
        .args([
            "--artifact",
            path.to_str().unwrap(),
            "--app-base",
            root.to_str().unwrap(),
            "--allow-new-utf8",
            "never.jsonl",
            "--",
            "--rules",
            "program.v11.lybc",
            "--report-new",
            "never.jsonl",
            "good.qcfg",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("KV_IO_DENIED"));
    assert!(!root.join("never.jsonl").exists());
    fs::write(root.join("ungranted.stderr"), &output.stderr).unwrap();
    for (label, report) in [
        ("same-artifact", "program.v11.lybc"),
        ("alias-artifact", "artifact-alias.lybc"),
    ] {
        let output = invoke(&root, Some(&path), report, label);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("AlreadyExists"));
        assert!(output.stdout.is_empty());
    }
    assert_eq!(fs::read(&path).unwrap(), real_artifact());
    assert_eq!(fs::read(&alias).unwrap(), real_artifact());
    println!("artifact capabilities evidence: {}", root.display());
}

/// Own every spawned process and reader, including assertion/timeout failures.
/// Killing closes the last pipe writer, which unblocks a prefix/drain reader.
struct TerminalChild {
    process: Child,
    readers: Vec<JoinHandle<()>>,
}
impl Drop for TerminalChild {
    fn drop(&mut self) {
        if self.process.try_wait().ok().flatten().is_none() {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }
}

#[test]
fn loaded_artifact_remains_pinned_until_final_runner_error_stderr_completes() {
    const PREFIX: usize = 32;
    const MAX_DIAGNOSTIC: u64 = 65_536;
    let root = evidence("final-error-pin");
    let path = root.join("program.v11.lybc");
    fs::write(&path, real_artifact()).unwrap();
    let original_identity = identity(&path);

    // One missing component is enough to fail business-base binding. Many
    // short lexical components make its debug-escaped diagnostic exceed the
    // real pipe capacity, while the normalized path remains below 4096 bytes.
    let mut missing_base = root.join("nonexistent").to_str().unwrap().to_owned();
    while missing_base.len() + 2 <= 3900 {
        missing_base.push_str("\\x");
    }
    assert!(missing_base.len() + "\\.qi-base-check".len() < 4096);

    let mut read_handle = std::ptr::null_mut();
    let mut write_handle = std::ptr::null_mut();
    // SAFETY: outputs are valid and the non-inheritable handles are separately
    // owned below. Command duplicates only the chosen writer for child stderr.
    assert_ne!(
        unsafe { CreatePipe(&mut read_handle, &mut write_handle, std::ptr::null(), 4096) },
        0,
        "CreatePipe: {}",
        io::Error::last_os_error()
    );
    let mut reader = unsafe { fs::File::from_raw_handle(read_handle) };
    let writer = unsafe { fs::File::from_raw_handle(write_handle) };
    let mut outbound = 0u32;
    let mut inbound = 0u32;
    // SAFETY: reader is live and the two output DWORDs are valid.
    assert_ne!(
        unsafe {
            GetNamedPipeInfo(
                reader.as_raw_handle(),
                std::ptr::null_mut(),
                &mut outbound,
                &mut inbound,
                std::ptr::null_mut(),
            )
        },
        0
    );
    let capacity = outbound.max(inbound) as usize;
    assert_eq!(
        capacity, 4096,
        "acceptance requires the requested finite pipe capacity"
    );
    let minimum_diagnostic = format!("{:?}", format!("{missing_base}\\.qi-base-check")).len();
    assert!(minimum_diagnostic > capacity + PREFIX);

    // This temporary Command is dropped after spawn, closing the parent's
    // writer copy. Only the actual product process can keep the pipe open.
    let process = Command::new(env!("CARGO_BIN_EXE_qi-config-check"))
        .creation_flags(0x0800_0000)
        .args([
            "--artifact",
            path.to_str().unwrap(),
            "--app-base",
            &missing_base,
            "--",
            "--help",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(writer))
        .spawn()
        .unwrap();
    let mut child = TerminalChild {
        process,
        readers: Vec::new(),
    };
    let (send_prefix, receive_prefix) = mpsc::sync_channel(1);
    child.readers.push(thread::spawn(move || {
        let mut prefix = [0u8; PREFIX];
        let result = reader.read_exact(&mut prefix).map(|()| (reader, prefix));
        let _ = send_prefix.send(result);
    }));
    let (reader, prefix) = receive_prefix
        .recv_timeout(Duration::from_secs(45))
        .expect("product did not begin its final error diagnostic")
        .unwrap();
    fs::write(root.join("stderr-prefix.bin"), prefix).unwrap();
    assert!(prefix.starts_with(b"qi runner: Output("));
    // No reader consumes beyond PREFIX until the pin assertion. The entire
    // diagnostic cannot fit in capacity + PREFIX, so completion requires us to
    // drain it. This is IPC coordination, not a timing sleep or test hook.
    assert!(child.process.try_wait().unwrap().is_none());
    let denial = OpenOptions::new().write(true).open(&path).unwrap_err();
    assert_eq!(
        denial.raw_os_error(),
        Some(32),
        "successfully loaded artifact must stay pinned while main reports its final error"
    );
    assert_eq!(identity(&path), original_identity);
    assert_eq!(fs::read(&path).unwrap(), real_artifact());

    let (send_diagnostic, receive_diagnostic) = mpsc::sync_channel(1);
    child.readers.push(thread::spawn(move || {
        let mut diagnostic = prefix.to_vec();
        let result = reader
            .take(MAX_DIAGNOSTIC + 1)
            .read_to_end(&mut diagnostic)
            .map(|_| diagnostic);
        let _ = send_diagnostic.send(result);
    }));
    let diagnostic = receive_diagnostic
        .recv_timeout(Duration::from_secs(45))
        .expect("bounded stderr drain timed out")
        .unwrap();
    assert!(diagnostic.len() <= MAX_DIAGNOSTIC as usize);
    assert!(diagnostic.len() > capacity + PREFIX);
    assert!(String::from_utf8_lossy(&diagnostic).contains("ParentNotFound"));
    // SAFETY: the process handle remains owned by child, and the wait is finite.
    assert_eq!(
        unsafe { WaitForSingleObject(child.process.as_raw_handle(), 45_000) },
        0,
        "product did not exit after final diagnostic drain"
    );
    let status = child.process.wait().unwrap();
    assert_eq!(status.code(), Some(2));
    drop(OpenOptions::new().write(true).open(&path).unwrap());
    assert_eq!(identity(&path), original_identity);
    assert_eq!(fs::read(&path).unwrap(), real_artifact());
    fs::write(root.join("stderr.txt"), &diagnostic).unwrap();
    fs::write(root.join("evidence.json"), format!(
        "{{\"case\":\"loaded_artifact_pin_during_final_error_stderr\",\"pipe_capacity_bytes\":{capacity},\"prefix_bytes_consumed\":{PREFIX},\"diagnostic_bytes\":{},\"artifact_write_os_code_while_stderr_incomplete\":32,\"artifact_write_open_after_exit\":true,\"artifact_identity_preserved\":true,\"artifact_complete_bytes_preserved\":true,\"exit_code\":2}}\n",
        diagnostic.len())).unwrap();
    println!("artifact final error pin evidence: {}", root.display());
}
