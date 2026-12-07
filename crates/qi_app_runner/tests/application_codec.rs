#![cfg(windows)]
use lyi_build::*;
use lyi_bytecode::{
    schema::{ListSchemaLimits, RawDeclKind, SchemaLimits},
    PreparationLimits,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::application::{AppControl, AppFailure};
use qi_app_runner::{compile_application, development_limits, execute, LaunchConfig};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};
const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
struct Control<'a>(&'a AppControl);
impl CodecControl for Control<'_> {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        self.0.checkpoint().map_err(|error| match error {
            AppFailure::Cancelled => CodecAbort::Cancelled,
            AppFailure::DeadlineExceeded => CodecAbort::DeadlineExceeded,
            _ => CodecAbort::ArithmeticOverflow,
        })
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
                max_file_bytes: 16 * 1048576,
                max_sources: 100,
                max_source_path_bytes: 4096,
                max_declared_source_bytes: 4 * 1048576,
                max_one_text_bytes: 1048576,
                max_text_bytes: 16 * 1048576,
                max_named_types: 4096,
                max_list_types: 4096,
                max_members: 65536,
                max_functions: 4096,
                max_parameters: 262144,
                max_locals: 262144,
                max_instructions: 1000000,
                max_workspace_bytes: 512 * 1048576,
                max_work: 100000000,
                max_legacy_cells: 1000000,
                checkpoint_bytes: 256,
            },
            schema: SchemaLimits {
                max_declarations: 4096,
                max_fields_per_struct: 4096,
                max_variants_per_enum: 4096,
                max_payloads_per_variant: 4096,
                max_total_members: 65536,
                max_name_bytes: 4096,
                max_total_name_bytes: 1048576,
                max_depth: 128,
                max_validation_work: 100000000,
            },
            lists: ListSchemaLimits {
                max_raw_list_descriptors: 65536,
                max_list_descriptors: 65536,
                max_combined_type_nodes: 131072,
                max_combined_type_edges: 262144,
                max_combined_type_depth: 128,
                max_list_resolution_work: 100000000,
            },
            preparation: PreparationLimits {
                max_functions: 4096,
                max_instructions: 1000000,
                max_type_slots: 262144,
                max_stack_depth: 16384,
                max_pending_nodes: 262144,
                max_input_text_bytes: 16 * 1048576,
                max_saved_state_slots: 16777216,
                max_workspace_bytes: 512 * 1048576,
                max_work: 100000000,
            },
        }
    }
    fn options<'a>(&'a self, control: &'a dyn CodecControl) -> CodecOptions<'a> {
        CodecOptions {
            limits: &self.codec,
            schema: &self.schema,
            lists: &self.lists,
            preparation: &self.preparation,
            control,
        }
    }
}
fn evidence() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/verification")
        .join(format!(
            "application-codec-329-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(&path).unwrap();
    path.canonicalize().unwrap()
}
fn metadata(program: &lyi_bytecode::VerifiedProgram) -> ArtifactMetadata {
    let unknown = Span::empty(SourceId::new(u32::MAX), 0);
    let schema = program.program().schema().unwrap();
    let types = (0..schema.declaration_count())
        .map(|index| {
            let (_, decl) = schema.declaration_at(index).unwrap();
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
        .collect();
    ArtifactMetadata {
        sources: vec![ArtifactSource {
            id: SourceId::new(0),
            path: "apps/config-checker/src/main.qi".into(),
            utf8_bytes: SOURCE.len() as u32,
        }],
        types,
    }
}
#[test]
fn decoded_real_qi_application_matches_source_execution_and_has_fresh_schema_identity() {
    let root = evidence();
    let base = root
        .to_str()
        .unwrap()
        .strip_prefix("\\\\?\\")
        .unwrap_or(root.to_str().unwrap())
        .to_owned();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../verification/config-checker/fixtures");
    for name in [
        "rules.qrules",
        "good.qcfg",
        "bad-values.qcfg",
        "missing.qcfg",
    ] {
        fs::copy(fixture.join(name), root.join(name)).unwrap();
    }
    let limits = development_limits();
    let deadline = Some(Instant::now() + Duration::from_secs(30));
    let control = AppControl::new(deadline);
    let original = compile_application(SOURCE, &limits, &control).unwrap();
    let policy = Policy::new();
    let adapter = Control(&control);
    let options = policy.options(&adapter);
    let source_metadata = metadata(&original);
    let encoded = encode_artifact(&original, &source_metadata, &options).unwrap();
    fs::write(root.join("program.v11.lybc"), &encoded).unwrap();
    let decoded = decode_artifact(&encoded, &options).unwrap();
    assert_eq!(decoded.metadata, source_metadata);
    let DecodedProgram::Application(program) = decoded.program else {
        panic!("lost application profile")
    };
    let first = original
        .program()
        .schema()
        .unwrap()
        .declaration_at(0)
        .unwrap()
        .0;
    let second = program
        .program()
        .schema()
        .unwrap()
        .declaration_at(0)
        .unwrap()
        .0;
    assert_ne!(first, second);
    assert_eq!(
        encode_artifact(&program, &decoded.metadata, &options).unwrap(),
        encoded
    );
    // These are two independent application invocations. Each publication
    // consumes its own lifecycle; both retain the same absolute deadline.
    let source_control = AppControl::new(deadline);
    for (name, prepared, run_control) in [
        ("source", &original, &source_control),
        ("decoded", &program, &control),
    ] {
        let report = format!("{name}.jsonl");
        let argv = [
            "--rules",
            "rules.qrules",
            "--report-new",
            &report,
            "good.qcfg",
            "bad-values.qcfg",
            "missing.qcfg",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        let result = execute(
            prepared,
            LaunchConfig {
                base: base.clone(),
                read_files: [
                    "rules.qrules",
                    "good.qcfg",
                    "bad-values.qcfg",
                    "missing.qcfg",
                ]
                .iter()
                .map(|s| (*s).into())
                .collect(),
                new_utf8: Some(report.clone()),
                argv,
            },
            &limits,
            run_control,
        )
        .unwrap();
        assert_eq!(result.result.exit_code, 1);
        assert_eq!(
            result.result.stdout,
            format!("failed: report saved to {report}\n")
        );
        assert!(result.result.stderr.is_empty());
        let report_bytes = fs::read(root.join(report)).unwrap();
        assert_eq!(
            report_bytes,
            include_bytes!(
                "../../../verification/config-checker/fixtures/original-three.expected.jsonl"
            )
        );
    }
    let mut broken = encoded.clone();
    broken.push(0);
    assert!(decode_artifact(&broken, &options).is_err());
    fs::write(root.join("codec-usage.json"),format!("{{\"bytes\":{},\"decode_work\":{},\"decode_workspace_bytes\":{},\"prepare_work\":{},\"prepare_workspace_bytes\":{}}}\n",encoded.len(),decoded.usage.work,decoded.usage.workspace_bytes,program.usage().work,program.usage().workspace_bytes)).unwrap();
    println!("decoded real Qi evidence: {}", root.display());
}

#[test]
fn decoded_historical_v10_artifacts_execute_with_original_stdout() {
    struct Always;
    impl CodecControl for Always {
        fn observe(&self, _: u64) -> Result<(), CodecAbort> {
            Ok(())
        }
    }
    let policy = Policy::new();
    let options = policy.options(&Always);
    let fixtures =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../verification/artifact-v10/golden");
    for (name, stdout) in [
        ("minimal", ""),
        ("int-controlflow", "4\n"),
        ("string-equality", "界Qi\ntrue\nfalse\n-9\n"),
        ("cross-file", "跨文件\n6\n"),
        ("a0-truth-unicode", "a0 ok\n"),
        ("a0-order", "LRtrue\nABtrue\nLRtrue\n"),
    ] {
        let path = fixtures.join(format!("{name}.lybc"));
        let bytes = fs::read(&path).unwrap();
        let decoded =
            decode_artifact(&bytes, &options).unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let DecodedProgram::Legacy(proof) = decoded.program else {
            panic!("{name}: wrong profile")
        };
        let limits = lyi_vm::ExecutionLimits {
            max_instructions: 1_000_000,
            deadline: Some(Instant::now() + Duration::from_secs(10)),
            cancellation: lyi_vm::CancellationToken::default(),
            max_stdout_bytes: 65_536,
            max_string_bytes: 65_536,
        };
        let result = lyi_vm::Vm::with_max_call_depth(1024)
            .run_with_limits(proof.program(), &limits)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(result.stdout, stdout, "{name}");
        assert_eq!(
            fs::read(path).unwrap(),
            bytes,
            "immutable historical artifact: {name}"
        );
    }
}
