use lyi_bytecode::{
    check_legacy_program, schema::*, BytecodeFunction, BytecodeProfile, BytecodeProgram,
    FunctionId, Instruction, Type, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::SystemOperation;
fn span() -> Span {
    Span::empty(SourceId::new(73), 9)
}
fn schema() -> Schema {
    Schema::validate_with_lists(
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
    .unwrap()
}
#[test]
fn every_new_operation_is_rejected_even_as_unreachable_raw_legacy() {
    let schema = schema();
    let ty = schema.list_type(RawListElement::Int).unwrap();
    for operation in [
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
    ] {
        let input = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![Instruction::Return { span: span() }, operation],
            )],
        );
        assert!(check_legacy_program(&input).is_err());
    }
}
#[test]
fn application_profile_cannot_be_disguised_as_legacy_scalar_code() {
    let input = BytecodeProgram::with_metadata(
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
    assert!(check_legacy_program(&input).is_err());
}
