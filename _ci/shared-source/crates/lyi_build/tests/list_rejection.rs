use lyi_build::{write_artifact, BuildError};
use lyi_bytecode::SystemOperation;
use lyi_bytecode::{
    schema::*, BytecodeFunction, BytecodeProfile, BytecodeProgram, FunctionId, Instruction, Type,
    BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};
fn span() -> Span {
    Span::empty(SourceId::new(74), 3)
}
#[test]
fn list_system_and_application_rejection_precedes_directory_creation() {
    let schema = Schema::validate_with_lists(
        &[],
        &[RawList {
            element: RawListElement::Int,
        }],
        &SchemaLimits {
            max_declarations: 0,
            max_fields_per_struct: 0,
            max_variants_per_enum: 0,
            max_payloads_per_variant: 0,
            max_total_members: 0,
            max_name_bytes: 1,
            max_total_name_bytes: 0,
            max_depth: 1,
            max_validation_work: 10000,
        },
        &ListSchemaLimits {
            max_raw_list_descriptors: 10,
            max_list_descriptors: 10,
            max_combined_type_nodes: 10,
            max_combined_type_edges: 10,
            max_combined_type_depth: 10,
            max_list_resolution_work: 10000,
        },
    )
    .unwrap();
    let ty = schema.list_type(RawListElement::Int).unwrap();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let parent = std::env::temp_dir().join(format!(
        "lyi-list-rejection-{}-{unique}",
        std::process::id()
    ));
    assert!(!parent.exists());
    for (index, operation) in [
        Instruction::ListNew {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::ListLength {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::ListGet {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::ListAppend { ty, span: span() },
        Instruction::SystemCall {
            operation: SystemOperation::StringSplit,
            result_type: Type::Int,
            span: span(),
        },
    ]
    .into_iter()
    .enumerate()
    {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![Instruction::Return { span: span() }, operation],
            )],
        );
        assert!(matches!(
            write_artifact(
                &program,
                &parent.join(index.to_string()).join("program.lybc")
            ),
            Err(BuildError::BytecodeValidation { .. })
        ));
        assert!(!parent.exists());
    }
    let program = BytecodeProgram::with_metadata(
        BYTECODE_VERSION,
        FunctionId::new(0),
        vec![BytecodeFunction::new(
            "main",
            span(),
            vec![Instruction::Return { span: span() }],
        )],
        BytecodeProfile::Application,
        None,
        None,
    );
    assert!(matches!(
        write_artifact(&program, &parent.join("app").join("program.lybc")),
        Err(BuildError::BytecodeValidation { .. })
    ));
    assert!(!parent.exists());
}
