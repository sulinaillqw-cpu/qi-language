use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use lyi_build::{write_artifact, BuildError};
use lyi_bytecode::schema::{RawDecl, RawDeclKind, Schema, SchemaLimits};
use lyi_bytecode::{BytecodeFunction, BytecodeProgram, FunctionId, Instruction};
use lyi_diagnostics::{SourceId, Span};

#[test]
fn every_aggregate_operation_is_rejected_before_creating_or_touching_output() {
    let span = Span::empty(SourceId::new(8), 23);
    let schema = Schema::validate(
        &[RawDecl {
            id: 17,
            name: "Empty".into(),
            kind: RawDeclKind::Struct(vec![]),
        }],
        &SchemaLimits {
            max_declarations: 1,
            max_fields_per_struct: 0,
            max_variants_per_enum: 0,
            max_payloads_per_variant: 0,
            max_total_members: 0,
            max_name_bytes: 16,
            max_total_name_bytes: 16,
            max_depth: 1,
            max_validation_work: 1000,
        },
    )
    .unwrap();
    let ty = schema.type_id(17).unwrap();
    let operations = [
        Instruction::ConstructStruct {
            ty: ty.clone(),
            span,
        },
        Instruction::ConstructEnum {
            ty: ty.clone(),
            variant: 0,
            span,
        },
        Instruction::ReadField {
            ty: ty.clone(),
            index: 0,
            span,
        },
        Instruction::TestVariant {
            ty: ty.clone(),
            variant: 0,
            span,
        },
        Instruction::DecomposeVariant {
            ty,
            variant: 0,
            span,
        },
    ];
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/verification/v3b-writer-rejection")
        .join(format!(
            "{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
    fs::create_dir_all(&directory).unwrap();
    let sentinel = directory.join("sentinel.lybc");
    fs::write(&sentinel, b"original artifact sentinel").unwrap();
    for (index, operation) in operations.into_iter().enumerate() {
        // A raw Legacy wrapper must not hide an instruction without a wire code.
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span,
                vec![operation, Instruction::Return { span }],
            )],
        );
        let path = directory.join(format!("missing-{index}/program.lybc"));
        assert!(matches!(
            write_artifact(&program, &path),
            Err(BuildError::BytecodeValidation { .. })
        ));
        assert!(!path.parent().unwrap().exists());
        assert!(matches!(
            write_artifact(&program, &sentinel),
            Err(BuildError::BytecodeValidation { .. })
        ));
        assert_eq!(fs::read(&sentinel).unwrap(), b"original artifact sentinel");
    }
}
