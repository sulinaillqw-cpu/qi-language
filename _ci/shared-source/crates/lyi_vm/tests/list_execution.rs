use lyi_bytecode::{
    check_legacy_program, prepare_program, schema::*, BytecodeFunction, BytecodeProfile,
    BytecodeProgram, FunctionId, FunctionSignature, Instruction, PreparationLimits,
    SystemOperation, Type, VerifiedProgram, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked, run_checked_with_lists, CheckedExecutionLimits, CheckedRuntimeErrorKind,
    ExecutionLimits, ListPolicy, RuntimeError, ValueContext, ValueError, ValueLimits, Vm,
};
fn span() -> Span {
    Span::new(SourceId::new(81), 2, 6)
}
fn operation_span() -> Span {
    Span::new(SourceId::new(81), 40, 58)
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
        &[],
        &[
            RawList {
                element: RawListElement::Int,
            },
            RawList {
                element: RawListElement::String,
            },
            RawList {
                element: RawListElement::Bool,
            },
        ],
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
fn program(
    schema: Schema,
    code: Vec<Instruction>,
    result: Type,
    locals: Vec<Type>,
) -> VerifiedProgram {
    prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::with_arity_and_locals(
                "main",
                span(),
                0,
                locals.len(),
                code,
            )],
            Some(schema),
            vec![FunctionSignature::new(vec![], result, locals)],
        ),
        &PreparationLimits {
            max_functions: 10,
            max_instructions: 10000,
            max_type_slots: 1000,
            max_stack_depth: 1000,
            max_pending_nodes: 10000,
            max_input_text_bytes: 100000,
            max_saved_state_slots: 1000000,
            max_workspace_bytes: 10000000,
            max_work: 10000000,
        },
    )
    .unwrap()
}
fn int(value: i64) -> Instruction {
    Instruction::ConstInt {
        value,
        span: span(),
    }
}

#[test]
fn all_five_legacy_entries_reject_lists_system_calls_and_application_before_execution() {
    let schema = schema();
    let ty = schema.list_type(RawListElement::Int).unwrap();
    let mut operations = vec![
        Instruction::ListNew {
            ty: ty.clone(),
            span: operation_span(),
        },
        Instruction::ListLength {
            ty: ty.clone(),
            span: operation_span(),
        },
        Instruction::ListGet {
            ty: ty.clone(),
            span: operation_span(),
        },
        Instruction::ListAppend {
            ty,
            span: operation_span(),
        },
    ];
    operations.extend(
        [
            SystemOperation::ReadUtf8,
            SystemOperation::PreflightNewUtf8,
            SystemOperation::StringSplit,
            SystemOperation::StringUtf8Length,
            SystemOperation::StringSlice,
        ]
        .into_iter()
        .map(|operation| Instruction::SystemCall {
            operation,
            result_type: Type::Int,
            span: operation_span(),
        }),
    );
    let mut programs: Vec<_> = operations
        .into_iter()
        .map(|operation| {
            // The forbidden instruction is dead, after a prefix that could print.
            // Raw Legacy carries neither schema nor signatures to mask that gate.
            BytecodeProgram::new(
                FunctionId::new(0),
                vec![BytecodeFunction::new(
                    "main",
                    span(),
                    vec![
                        Instruction::ConstString {
                            value: "must not execute".into(),
                            span: span(),
                        },
                        Instruction::Print { span: span() },
                        Instruction::Return { span: span() },
                        operation,
                    ],
                )],
            )
        })
        .collect();
    programs.push(BytecodeProgram::with_metadata(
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
    ));
    let vm = Vm::default();
    let limits = ExecutionLimits {
        max_instructions: 0,
        ..ExecutionLimits::default()
    };
    let mut rejections = 0;
    for program in programs {
        let expected = check_legacy_program(&program).unwrap_err();
        for result in [
            vm.run(&program),
            vm.run_with_limits(&program, &limits),
            vm.run_function(&program, "main", &[]),
            vm.run_function_with_limits(&program, "main", &[], &limits),
            lyi_vm::run(&program),
        ] {
            assert_eq!(
                result.unwrap_err(),
                RuntimeError::UnsupportedLegacyProgram { error: expected }
            );
            rejections += 1;
        }
    }
    assert_eq!(rejections, 50); // (List4 + finite SystemCall5 + Application1) × five entries.
}

#[test]
fn four_operations_keep_old_local_aliases_unchanged() {
    let schema = schema();
    let ty = schema.list_type(RawListElement::Int).unwrap();
    let code = vec![
        Instruction::ListNew {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::StoreLocal {
            index: 0,
            span: span(),
        },
        Instruction::LoadLocal {
            index: 0,
            span: span(),
        },
        Instruction::StoreLocal {
            index: 1,
            span: span(),
        },
        Instruction::LoadLocal {
            index: 0,
            span: span(),
        },
        int(42),
        Instruction::ListAppend {
            ty: ty.clone(),
            span: operation_span(),
        },
        Instruction::StoreLocal {
            index: 0,
            span: span(),
        },
        Instruction::LoadLocal {
            index: 1,
            span: span(),
        },
        Instruction::ListLength {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::Print { span: span() },
        Instruction::LoadLocal {
            index: 0,
            span: span(),
        },
        Instruction::ListLength {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::Print { span: span() },
        Instruction::LoadLocal {
            index: 0,
            span: span(),
        },
        int(0),
        Instruction::ListGet {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::Print { span: span() },
        Instruction::Return { span: span() },
    ];
    let proof = program(
        schema,
        code,
        Type::Unit,
        vec![Type::List(ty.clone()), Type::List(ty)],
    );
    let result = run_checked_with_lists(&proof, &limits(), &policy()).unwrap();
    assert_eq!(result.execution.stdout, "0142");
    assert_eq!(result.execution.value_usage.stored_slots, 1);
    assert!(result.list_usage.checkpoints > 0);
    assert!(matches!(
        run_checked(&proof, &limits()).unwrap_err().kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::ListPolicyRequired
        }
    ));
}

#[test]
fn index_boundaries_have_real_operation_span_and_no_partial_stdout_delivery() {
    for index in [-1, 1, i64::MAX] {
        let schema = schema();
        let ty = schema.list_type(RawListElement::Int).unwrap();
        let code = vec![
            Instruction::ConstString {
                value: "private-prefix".into(),
                span: span(),
            },
            Instruction::Print { span: span() },
            Instruction::ListNew {
                ty: ty.clone(),
                span: span(),
            },
            int(9),
            Instruction::ListAppend {
                ty: ty.clone(),
                span: span(),
            },
            int(index),
            Instruction::ListGet {
                ty,
                span: operation_span(),
            },
            Instruction::ReturnValue { span: span() },
        ];
        let error = run_checked_with_lists(
            &program(schema, code, Type::Int, vec![]),
            &limits(),
            &policy(),
        )
        .unwrap_err();
        assert_eq!(error.error.span, Some(operation_span()));
        assert!(
            matches!(error.error.kind,CheckedRuntimeErrorKind::Value{error:ValueError::ListIndexOutOfBounds{index:actual,length:1}} if actual==index)
        );
        assert!(error.error.execution_usage.stdout_bytes > 0);
        assert!(!format!("{error:?}").contains("private-prefix"));
    }
}

#[test]
fn scalar_gets_return_the_exact_element_kind() {
    for element in [
        RawListElement::String,
        RawListElement::Bool,
        RawListElement::Int,
    ] {
        let schema = schema();
        let ty = schema.list_type(element).unwrap();
        let (item, result_type) = match element {
            RawListElement::String => (
                Instruction::ConstString {
                    value: "你🙂".into(),
                    span: span(),
                },
                Type::String,
            ),
            RawListElement::Bool => (
                Instruction::ConstBool {
                    value: true,
                    span: span(),
                },
                Type::Bool,
            ),
            _ => (int(99), Type::Int),
        };
        let code = vec![
            Instruction::ListNew {
                ty: ty.clone(),
                span: span(),
            },
            item,
            Instruction::ListAppend {
                ty: ty.clone(),
                span: span(),
            },
            int(0),
            Instruction::ListGet { ty, span: span() },
            Instruction::ReturnValue { span: span() },
        ];
        let result = run_checked_with_lists(
            &program(schema, code, result_type.clone(), vec![]),
            &limits(),
            &policy(),
        )
        .unwrap()
        .execution
        .return_value
        .unwrap();
        let mut observer = ValueContext::scalar_only(values());
        match result_type {
            Type::String => assert_eq!(observer.as_string(&result).unwrap(), "你🙂"),
            Type::Bool => assert!(observer.as_bool(&result).unwrap()),
            Type::Int => assert_eq!(observer.as_int(&result).unwrap(), 99),
            _ => unreachable!(),
        }
    }
}
