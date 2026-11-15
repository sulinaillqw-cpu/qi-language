use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use lyi_build::{write_artifact, BuildError};
use lyi_bytecode::schema::{RawDecl, RawDeclKind, Schema, SchemaLimits};
use lyi_bytecode::{
    check_legacy_program, BytecodeFunction, BytecodeProfile, BytecodeProgram, FunctionId,
    FunctionSignature, Instruction, LegacyProgramError, Type, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};

fn span() -> Span {
    Span::empty(SourceId::new(0), 17)
}

fn schema(nonempty: bool) -> Schema {
    let declarations = if nonempty {
        vec![RawDecl {
            id: 7,
            name: "Unused".to_owned(),
            kind: RawDeclKind::Struct(Vec::new()),
        }]
    } else {
        Vec::new()
    };
    Schema::validate(
        &declarations,
        &SchemaLimits {
            max_declarations: 1,
            max_fields_per_struct: 0,
            max_variants_per_enum: 0,
            max_payloads_per_variant: 0,
            max_total_members: 0,
            max_name_bytes: 16,
            max_total_name_bytes: 16,
            max_depth: 1,
            max_validation_work: 1_000,
        },
    )
    .expect("synthetic schema validates")
}

fn signature() -> FunctionSignature {
    FunctionSignature::new(Vec::new(), Type::Unit, Vec::new())
}

fn functions() -> Vec<BytecodeFunction> {
    vec![BytecodeFunction::new(
        "main",
        span(),
        vec![Instruction::Return { span: span() }],
    )]
}

fn raw(
    profile: BytecodeProfile,
    schema: Option<Schema>,
    signatures: Option<Vec<FunctionSignature>>,
) -> BytecodeProgram {
    BytecodeProgram::with_metadata(
        BYTECODE_VERSION,
        FunctionId::new(0),
        functions(),
        profile,
        schema,
        signatures,
    )
}

fn rejected_programs() -> Vec<BytecodeProgram> {
    vec![
        BytecodeProgram::typed(FunctionId::new(0), functions(), None, vec![signature()]),
        raw(BytecodeProfile::Typed, None, None),
        // Synthetic unknown in-memory profile, not a wire allocation.
        raw(BytecodeProfile::Unsupported(u32::MAX), None, None),
        raw(BytecodeProfile::Legacy, Some(schema(false)), None),
        raw(BytecodeProfile::Legacy, Some(schema(true)), None),
        raw(BytecodeProfile::Legacy, None, Some(Vec::new())),
        raw(BytecodeProfile::Legacy, None, Some(vec![signature()])),
        raw(
            BytecodeProfile::Legacy,
            None,
            Some(vec![FunctionSignature::new(
                vec![Type::Int],
                Type::Unit,
                vec![Type::String],
            )]),
        ),
        raw(
            BytecodeProfile::Legacy,
            Some(schema(false)),
            Some(vec![signature()]),
        ),
    ]
}

fn fixture_directory() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    // Retain these isolated fixtures for inspection; never remove or overwrite
    // existing artifacts, and never use a user-provided output directory.
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/verification/v2-writer-rejection");
    fs::create_dir_all(&root).expect("create synthetic fixture root");
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    for _ in 0..32 {
        let directory = root.join(format!(
            "run-{}-{timestamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&directory) {
            Ok(()) => return directory,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("cannot create synthetic fixture directory: {error}"),
        }
    }
    panic!("could not allocate a fresh synthetic fixture directory");
}

fn assert_rejected(program: &BytecodeProgram, path: &Path, expected: LegacyProgramError) {
    match write_artifact(program, path) {
        Err(BuildError::BytecodeValidation { detail }) => assert_eq!(detail, expected.to_string()),
        other => panic!("expected legacy-shape validation failure, got {other:?}"),
    }
}

#[test]
fn new_unknown_and_disguised_metadata_never_create_parent_directories_or_files() {
    let directory = fixture_directory();
    for (index, program) in rejected_programs().into_iter().enumerate() {
        let parent = directory
            .join(format!("not-created-{index}"))
            .join("nested");
        let artifact = parent.join("program.lybc");
        let expected = check_legacy_program(&program).expect_err("fixture is not legacy");
        assert_rejected(&program, &artifact, expected);
        assert!(!directory.join(format!("not-created-{index}")).exists());
        assert!(!parent.exists());
        assert!(!artifact.exists());
    }
}

#[test]
fn profile_rejection_precedes_existing_file_checks_and_preserves_sentinels() {
    let directory = fixture_directory();
    let artifact = directory.join("sentinel.lybc");
    let sentinel = b"synthetic existing artifact: preserve exact bytes";
    fs::write(&artifact, sentinel).unwrap();
    for program in rejected_programs() {
        let expected = check_legacy_program(&program).expect_err("fixture is not legacy");
        assert_rejected(&program, &artifact, expected);
        assert_eq!(fs::read(&artifact).unwrap(), sentinel);
    }
}

#[test]
fn profile_rejection_precedes_unusable_parent_path_errors() {
    let directory = fixture_directory();
    let parent_file = directory.join("regular-file");
    fs::write(&parent_file, b"synthetic parent sentinel").unwrap();
    for program in rejected_programs() {
        let expected = check_legacy_program(&program).expect_err("fixture is not legacy");
        assert_rejected(&program, &parent_file.join("program.lybc"), expected);
        assert_eq!(
            fs::read(&parent_file).unwrap(),
            b"synthetic parent sentinel"
        );
    }
}

#[test]
fn unsupported_versions_use_the_existing_validation_error_before_creation() {
    let directory = fixture_directory();
    let parent = directory.join("not-created");
    let program = BytecodeProgram::with_metadata(
        BYTECODE_VERSION + 1,
        FunctionId::new(0),
        functions(),
        BytecodeProfile::Typed,
        Some(schema(false)),
        Some(vec![signature()]),
    );
    assert_rejected(
        &program,
        &parent.join("program.lybc"),
        LegacyProgramError::UnsupportedVersion {
            found: BYTECODE_VERSION + 1,
        },
    );
    assert!(!parent.exists());
}

#[test]
fn legal_legacy_bytes_and_no_overwrite_behavior_are_unchanged() {
    let directory = fixture_directory();
    let artifact = directory.join("program.lybc");
    let program = BytecodeProgram::new(FunctionId::new(0), functions());
    write_artifact(&program, &artifact).expect("legacy artifact still writes");
    // Historical v10 envelope for main(), one Return, source 0 offset 17.
    // This fixed byte sequence is independent of the production writer helpers.
    const EXPECTED: &[u8] = &[
        76, 89, 73, 66, 67, 0, 10, 0, 0, 0, 0, 0, 1, 0, 0, 0, 4, 0, 0, 0, 109, 97, 105, 110, 0, 0,
        0, 0, 17, 0, 0, 0, 17, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 7, 0, 0, 0, 0, 17, 0,
        0, 0, 17, 0, 0, 0,
    ];
    assert_eq!(fs::read(&artifact).unwrap(), EXPECTED);
    assert!(matches!(
        write_artifact(&program, &artifact),
        Err(BuildError::ArtifactExists { .. })
    ));
    assert_eq!(fs::read(&artifact).unwrap(), EXPECTED);
}

#[test]
fn legacy_structural_validation_still_rejects_before_creation() {
    let directory = fixture_directory();
    let parent = directory.join("not-created");
    let program = BytecodeProgram::new(FunctionId::new(99), functions());
    assert!(check_legacy_program(&program).is_ok());
    assert!(matches!(
        write_artifact(&program, &parent.join("program.lybc")),
        Err(BuildError::BytecodeValidation { .. })
    ));
    assert!(!parent.exists());
}
