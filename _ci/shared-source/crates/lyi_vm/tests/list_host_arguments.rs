use lyi_bytecode::{
    prepare_program, schema::*, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature,
    Instruction, PreparationLimits, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked_function, run_checked_function_with_lists, CheckedExecutionLimits,
    CheckedRuntimeErrorKind, CheckedValue, ExecutionLimits, ListPolicy, ValueContext, ValueError,
    ValueLimitKind, ValueLimits,
};
fn span() -> Span {
    Span::new(SourceId::new(83), 5, 14)
}
fn values() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 65536,
        max_logical_nodes: 10000,
        max_logical_slots: 10000,
        max_logical_string_bytes: 100000,
        max_depth: 32,
        max_stored_nodes: 100000,
        max_stored_slots: 100000,
        max_stored_string_bytes: 1000000,
        max_reference_copies: 100000,
        max_work: 10000000,
    }
}
fn limits() -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions: 100000,
            deadline: None,
            cancellation: Default::default(),
            max_stdout_bytes: 65536,
            max_string_bytes: 65536,
        },
        values: values(),
        max_call_depth: 32,
        max_operand_slots: 1000,
        max_frame_slots: 1000,
        max_workspace_bytes: 10000000,
        max_work: 10000000,
    }
}
fn policy() -> ListPolicy {
    ListPolicy {
        max_list_elements: 1000,
        max_array_request_bytes: 10000000,
        checkpoint_batch_elements: 2,
    }
}
fn schema() -> Schema {
    Schema::validate_with_lists(
        &[RawDecl {
            id: 5,
            name: "Holder".into(),
            kind: RawDeclKind::Struct(vec![RawField {
                name: "items".into(),
                ty: RawType::List(RawListElement::String),
            }]),
        }],
        &[RawList {
            element: RawListElement::String,
        }],
        &SchemaLimits {
            max_declarations: 10,
            max_fields_per_struct: 10,
            max_variants_per_enum: 10,
            max_payloads_per_variant: 10,
            max_total_members: 100,
            max_name_bytes: 100,
            max_total_name_bytes: 1000,
            max_depth: 16,
            max_validation_work: 100000,
        },
        &ListSchemaLimits {
            max_raw_list_descriptors: 10,
            max_list_descriptors: 10,
            max_combined_type_nodes: 20,
            max_combined_type_edges: 20,
            max_combined_type_depth: 20,
            max_list_resolution_work: 100000,
        },
    )
    .unwrap()
}
fn factory(schema: &Schema) -> ValueContext {
    ValueContext::new_with_lists(schema.clone(), values(), policy(), &limits().execution).unwrap()
}
fn list(ctx: &mut ValueContext, schema: &Schema, n: usize) -> CheckedValue {
    let text = ctx.string("hello").unwrap();
    let items: Vec<_> = (0..n).map(|_| text.clone()).collect();
    ctx.list_from_values(&schema.list_type(RawListElement::String).unwrap(), &items)
        .unwrap()
}
fn program(schema: Schema, parameters: Vec<Type>) -> VerifiedProgram {
    let count = parameters.len();
    prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![
                BytecodeFunction::new("main", span(), vec![Instruction::Return { span: span() }]),
                BytecodeFunction::with_arity(
                    "accept",
                    span(),
                    count,
                    vec![Instruction::Return { span: span() }],
                ),
            ],
            Some(schema),
            vec![
                FunctionSignature::new(vec![], Type::Unit, vec![]),
                FunctionSignature::new(parameters, Type::Unit, vec![]),
            ],
        ),
        &PreparationLimits {
            max_functions: 10,
            max_instructions: 1000,
            max_type_slots: 1000,
            max_stack_depth: 100,
            max_pending_nodes: 1000,
            max_input_text_bytes: 100000,
            max_saved_state_slots: 100000,
            max_workspace_bytes: 10000000,
            max_work: 10000000,
        },
    )
    .unwrap()
}

#[test]
fn late_foreign_argument_is_rejected_before_first_host_copy_or_frame() {
    let foreign = schema();
    let local = schema();
    let mut good_ctx = factory(&local);
    let good = list(&mut good_ctx, &local, 1);
    let mut bad_ctx = factory(&foreign);
    let bad = list(&mut bad_ctx, &foreign, 1);
    let ty = Type::List(local.list_type(RawListElement::String).unwrap());
    let proof = program(local, vec![ty.clone(), ty]);
    let error = run_checked_function_with_lists(
        &proof,
        FunctionId::new(1),
        &[good, bad],
        &limits(),
        &policy(),
    )
    .unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::HostType {
            index: 1,
            error: ValueError::ForeignSchema
        }
    ));
    assert_eq!(error.error.value_usage.reference_copies, 0);
    assert_eq!(error.error.value_usage.stored_nodes, 0);
    assert_eq!(error.error.execution_usage.peak_frames, 0);
    assert_eq!(error.list_usage.array_request_bytes, 0);
}

#[test]
fn old_host_entry_and_nested_list_policy_cannot_bypass_opt_in() {
    let schema = schema();
    let mut ctx = factory(&schema);
    let empty = list(&mut ctx, &schema, 0);
    let holder = ctx
        .structure(&schema.type_id(5).unwrap(), std::slice::from_ref(&empty))
        .unwrap();
    for (value, ty) in [
        (
            empty,
            Type::List(schema.list_type(RawListElement::String).unwrap()),
        ),
        (holder, Type::Named(schema.type_id(5).unwrap())),
    ] {
        let proof = program(schema.clone(), vec![ty]);
        let error =
            run_checked_function(&proof, FunctionId::new(1), &[value], &limits()).unwrap_err();
        assert!(matches!(
            error.kind,
            CheckedRuntimeErrorKind::HostType {
                index: 0,
                error: ValueError::ListPolicyRequired
            }
        ));
        assert_eq!(error.value_usage.reference_copies, 0);
    }
    let two = list(&mut ctx, &schema, 2);
    let holder = ctx.structure(&schema.type_id(5).unwrap(), &[two]).unwrap();
    let proof = program(
        schema.clone(),
        vec![Type::Named(schema.type_id(5).unwrap())],
    );
    let mut small = policy();
    small.max_list_elements = 1;
    let error =
        run_checked_function_with_lists(&proof, FunctionId::new(1), &[holder], &limits(), &small)
            .unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::HostType {
            index: 0,
            error: ValueError::ListElementsExceeded
        }
    ));
    assert_eq!(error.error.value_usage.reference_copies, 0);
}

#[test]
fn root_copy_limits_are_prechecked_for_the_complete_argument_batch() {
    let schema = schema();
    let mut ctx = factory(&schema);
    let one = list(&mut ctx, &schema, 1);
    let ty = Type::List(schema.list_type(RawListElement::String).unwrap());
    let proof = program(schema, vec![ty.clone(), ty]);
    let args = [one.clone(), one];
    let mut limits = limits();
    limits.values.max_reference_copies = 2;
    let good =
        run_checked_function_with_lists(&proof, FunctionId::new(1), &args, &limits, &policy())
            .unwrap();
    assert_eq!(good.execution.value_usage.reference_copies, 2);
    assert_eq!(good.execution.value_usage.stored_slots, 0);
    limits.values.max_reference_copies = 1;
    let bad =
        run_checked_function_with_lists(&proof, FunctionId::new(1), &args, &limits, &policy())
            .unwrap_err();
    assert!(matches!(
        bad.error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::ReferenceCopies
            }
        }
    ));
    assert_eq!(bad.error.value_usage.reference_copies, 0);
    assert_eq!(bad.error.execution_usage.peak_frames, 0);
    limits.values.max_reference_copies = 2;
    limits.values.max_work = 6;
    let bad =
        run_checked_function_with_lists(&proof, FunctionId::new(1), &args, &limits, &policy())
            .unwrap_err();
    assert!(matches!(
        bad.error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::Work
            }
        }
    ));
    assert_eq!(bad.error.value_usage.reference_copies, 0);
    assert_eq!(bad.error.execution_usage.peak_frames, 0);
}

#[test]
fn cancelled_host_call_observes_the_same_token_before_copying_arguments() {
    let schema = schema();
    let mut ctx = factory(&schema);
    let one = list(&mut ctx, &schema, 1);
    let proof = program(
        schema.clone(),
        vec![Type::List(
            schema.list_type(RawListElement::String).unwrap(),
        )],
    );
    let limits = limits();
    limits.execution.cancellation.cancel();
    let error =
        run_checked_function_with_lists(&proof, FunctionId::new(1), &[one], &limits, &policy())
            .unwrap_err();
    assert_eq!(error.error.kind, CheckedRuntimeErrorKind::Cancelled);
    assert_eq!(error.error.value_usage.reference_copies, 0);
    assert_eq!(error.error.execution_usage.peak_frames, 0);
}
