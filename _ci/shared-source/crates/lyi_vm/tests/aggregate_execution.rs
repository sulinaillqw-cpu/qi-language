use lyi_bytecode::schema::{
    RawDecl, RawDeclKind, RawField, RawType, RawVariant, Schema, SchemaLimits,
};
use lyi_bytecode::{
    prepare_program, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationLimits, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked, CheckedExecutionLimits, CheckedRuntimeErrorKind, ExecutionLimits, RuntimeError,
    ValueContext, ValueError, ValueLimitKind, ValueLimits, Vm,
};

fn span() -> Span {
    Span::empty(SourceId::new(92), 29)
}
fn int(value: i64) -> Instruction {
    Instruction::ConstInt {
        value,
        span: span(),
    }
}
fn load(index: usize) -> Instruction {
    Instruction::LoadLocal {
        index,
        span: span(),
    }
}
fn store(index: usize) -> Instruction {
    Instruction::StoreLocal {
        index,
        span: span(),
    }
}
fn ret() -> Instruction {
    Instruction::ReturnValue { span: span() }
}
fn schema() -> Schema {
    Schema::validate(
        &[
            RawDecl {
                id: 7,
                name: "Cell".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "value".into(),
                    ty: RawType::Int,
                }]),
            },
            RawDecl {
                id: 19,
                name: "Wrap".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "cell".into(),
                    ty: RawType::Named(7),
                }]),
            },
            RawDecl {
                id: 29,
                name: "Empty".into(),
                kind: RawDeclKind::Struct(vec![]),
            },
            RawDecl {
                id: 31,
                name: "Choice".into(),
                kind: RawDeclKind::Enum(vec![
                    RawVariant {
                        name: "One".into(),
                        payloads: vec![RawType::Int],
                    },
                    RawVariant {
                        name: "Two".into(),
                        payloads: vec![RawType::Int, RawType::Int],
                    },
                ]),
            },
            RawDecl {
                id: 41,
                name: "Pair".into(),
                kind: RawDeclKind::Enum(vec![RawVariant {
                    name: "Pair".into(),
                    payloads: vec![RawType::Int, RawType::Int],
                }]),
            },
            RawDecl {
                id: 47,
                name: "Idle".into(),
                kind: RawDeclKind::Enum(vec![RawVariant {
                    name: "Idle".into(),
                    payloads: vec![],
                }]),
            },
        ],
        &SchemaLimits {
            max_declarations: 8,
            max_fields_per_struct: 8,
            max_variants_per_enum: 8,
            max_payloads_per_variant: 8,
            max_total_members: 64,
            max_name_bytes: 32,
            max_total_name_bytes: 1024,
            max_depth: 8,
            max_validation_work: 100_000,
        },
    )
    .unwrap()
}
fn limits() -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions: 1000,
            deadline: None,
            cancellation: Default::default(),
            max_stdout_bytes: 1024,
            max_string_bytes: 1024,
        },
        values: ValueLimits {
            max_string_bytes: 1024,
            max_logical_nodes: 1000,
            max_logical_slots: 1000,
            max_logical_string_bytes: 1024,
            max_depth: 16,
            max_stored_nodes: 10_000,
            max_stored_slots: 10_000,
            max_stored_string_bytes: 10_000,
            max_reference_copies: 10_000,
            max_work: 100_000,
        },
        max_call_depth: 16,
        max_operand_slots: 64,
        max_frame_slots: 64,
        max_workspace_bytes: 1_000_000,
        max_work: 1_000_000,
    }
}
fn prepare(
    schema: Schema,
    code: Vec<Instruction>,
    result: Type,
    locals: Vec<Type>,
) -> VerifiedProgram {
    let sig = FunctionSignature::new(vec![], result, locals);
    let f = BytecodeFunction::with_arity_and_locals("main", span(), 0, sig.local_types.len(), code);
    prepare_program(
        BytecodeProgram::typed(FunctionId::new(0), vec![f], Some(schema), vec![sig]),
        &PreparationLimits {
            max_functions: 8,
            max_instructions: 1000,
            max_type_slots: 1000,
            max_stack_depth: 64,
            max_pending_nodes: 1000,
            max_input_text_bytes: 100_000,
            max_saved_state_slots: 100_000,
            max_workspace_bytes: 10_000_000,
            max_work: 10_000_000,
        },
    )
    .unwrap()
}
fn pair_program() -> VerifiedProgram {
    let schema = schema();
    let ty = schema.type_id(41).unwrap();
    prepare(
        schema,
        vec![
            int(10),
            int(20),
            Instruction::ConstructEnum {
                ty: ty.clone(),
                variant: 0,
                span: span(),
            },
            store(0),
            load(0),
            Instruction::DecomposeVariant {
                ty: ty.clone(),
                variant: 0,
                span: span(),
            },
            Instruction::IntSubtract { span: span() },
            ret(),
        ],
        Type::Int,
        vec![Type::Named(ty)],
    )
}

#[test]
fn nested_nominal_fields_and_empty_structure_execute() {
    let schema = schema();
    let cell = schema.type_id(7).unwrap();
    let wrap = schema.type_id(19).unwrap();
    let empty = schema.type_id(29).unwrap();
    let program = prepare(
        schema,
        vec![
            Instruction::ConstructStruct {
                ty: empty,
                span: span(),
            },
            Instruction::Pop { span: span() },
            int(17),
            Instruction::ConstructStruct {
                ty: cell.clone(),
                span: span(),
            },
            Instruction::ConstructStruct {
                ty: wrap.clone(),
                span: span(),
            },
            Instruction::ReadField {
                ty: wrap,
                index: 0,
                span: span(),
            },
            Instruction::ReadField {
                ty: cell,
                index: 0,
                span: span(),
            },
            ret(),
        ],
        Type::Int,
        vec![],
    );
    let output = run_checked(&program, &limits()).unwrap();
    assert_eq!(
        ValueContext::scalar_only(limits().values)
            .as_int(output.return_value.as_ref().unwrap())
            .unwrap(),
        17
    );
    assert_eq!(output.value_usage.stored_nodes, 4);
    assert_eq!(output.value_usage.stored_slots, 2);
}

#[test]
fn both_tag_edges_decompose_ordered_payloads_and_join_exclusions() {
    for variant in 0..2 {
        let schema = schema();
        let ty = schema.type_id(31).unwrap();
        let mut code = vec![int(5)];
        if variant == 1 {
            code.push(int(8));
        }
        code.extend([
            Instruction::ConstructEnum {
                ty: ty.clone(),
                variant,
                span: span(),
            },
            store(0),
            load(0),
            Instruction::TestVariant {
                ty: ty.clone(),
                variant: 0,
                span: span(),
            },
        ]);
        let branch = code.len();
        code.push(Instruction::JumpIfFalse {
            target: 0,
            span: span(),
        });
        code.extend([
            load(0),
            Instruction::DecomposeVariant {
                ty: ty.clone(),
                variant: 0,
                span: span(),
            },
            ret(),
        ]);
        let target = code.len();
        code[branch] = Instruction::JumpIfFalse {
            target,
            span: span(),
        };
        code.extend([
            load(0),
            Instruction::DecomposeVariant {
                ty: ty.clone(),
                variant: 1,
                span: span(),
            },
            Instruction::IntSubtract { span: span() },
            ret(),
        ]);
        let program = prepare(schema, code, Type::Int, vec![Type::Named(ty)]);
        let output = run_checked(&program, &limits()).unwrap();
        assert_eq!(
            ValueContext::scalar_only(limits().values)
                .as_int(output.return_value.as_ref().unwrap())
                .unwrap(),
            if variant == 0 { 5 } else { -3 }
        );
    }
}

#[test]
fn empty_enum_decomposition_has_no_payload_copy() {
    let schema = schema();
    let ty = schema.type_id(47).unwrap();
    let program = prepare(
        schema,
        vec![
            Instruction::ConstructEnum {
                ty: ty.clone(),
                variant: 0,
                span: span(),
            },
            store(0),
            load(0),
            Instruction::DecomposeVariant {
                ty: ty.clone(),
                variant: 0,
                span: span(),
            },
            Instruction::Return { span: span() },
        ],
        Type::Unit,
        vec![Type::Named(ty)],
    );
    let output = run_checked(&program, &limits()).unwrap();
    assert!(output.return_value.is_none());
    assert_eq!(output.value_usage.reference_copies, 1);
    // Construct 7, StoreLocal type validation 3, LoadLocal copy 4, tag read 3.
    assert_eq!(output.value_usage.work, 17);
}

#[test]
fn payload_batch_refusal_happens_before_first_payload_copy() {
    let program = pair_program();
    let mut policy = limits();
    policy.values.max_reference_copies = 4;
    let error = run_checked(&program, &policy).unwrap_err();
    assert!(matches!(
        error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::ReferenceCopies
            }
        }
    ));
    assert_eq!(error.value_usage.reference_copies, 3);
    assert_eq!(error.value_usage.work, 31);
    assert_eq!(error.span, Some(span()));
    policy.values.max_reference_copies = 5;
    assert!(run_checked(&program, &policy).is_ok());
}

#[test]
fn payload_batch_work_refusal_happens_before_first_payload_copy() {
    let program = pair_program();
    let mut policy = limits();
    policy.values.max_work = 42;
    let error = run_checked(&program, &policy).unwrap_err();
    assert!(matches!(
        error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::Work
            }
        }
    ));
    assert_eq!(error.value_usage.reference_copies, 3);
    assert_eq!(error.value_usage.work, 31);
}

#[test]
fn aggregate_execution_and_value_budgets_accept_n_and_reject_n_minus_one() {
    let program = pair_program();
    let baseline = run_checked(&program, &limits()).unwrap();
    for resource in 0..8 {
        let mut policy = limits();
        let n = match resource {
            0 => baseline.execution_usage.instructions,
            1 => baseline.execution_usage.work,
            2 => baseline.execution_usage.workspace_bytes,
            3 => baseline.execution_usage.peak_operand_slots as u64,
            4 => baseline.value_usage.stored_nodes,
            5 => baseline.value_usage.stored_slots,
            6 => baseline.value_usage.reference_copies,
            _ => baseline.value_usage.work,
        };
        assert!(n > 0);
        for (limit, accepted) in [(n, true), (n - 1, false)] {
            match resource {
                0 => policy.execution.max_instructions = limit,
                1 => policy.max_work = limit,
                2 => policy.max_workspace_bytes = limit,
                3 => policy.max_operand_slots = limit as usize,
                4 => policy.values.max_stored_nodes = limit,
                5 => policy.values.max_stored_slots = limit,
                6 => policy.values.max_reference_copies = limit,
                _ => policy.values.max_work = limit,
            }
            assert_eq!(
                run_checked(&program, &policy).is_ok(),
                accepted,
                "resource {resource}, limit {limit}"
            );
        }
    }
}

#[test]
fn aggregate_logical_limits_include_members_before_reading_any_field() {
    let program = pair_program();
    for field in 0..3 {
        let mut policy = limits();
        match field {
            0 => policy.values.max_logical_nodes = 2,
            1 => policy.values.max_logical_slots = 1,
            _ => policy.values.max_depth = 1,
        }
        let error = run_checked(&program, &policy).unwrap_err();
        assert!(matches!(
            error.kind,
            CheckedRuntimeErrorKind::Value {
                error: ValueError::LimitExceeded { .. }
            }
        ));
        assert_eq!(error.value_usage.reference_copies, 0);
        assert_eq!(error.value_usage.stored_nodes, 2);
    }
}

#[test]
fn every_aggregate_opcode_is_rejected_by_all_legacy_vm_entry_points() {
    let schema = schema();
    let ty = schema.type_id(7).unwrap();
    for instruction in [
        Instruction::ConstructStruct {
            ty: ty.clone(),
            span: span(),
        },
        Instruction::ConstructEnum {
            ty: ty.clone(),
            variant: 0,
            span: span(),
        },
        Instruction::ReadField {
            ty: ty.clone(),
            index: 0,
            span: span(),
        },
        Instruction::TestVariant {
            ty: ty.clone(),
            variant: 0,
            span: span(),
        },
        Instruction::DecomposeVariant {
            ty,
            variant: 0,
            span: span(),
        },
    ] {
        let raw = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new("main", span(), vec![instruction])],
        );
        let vm = Vm::default();
        let policy = ExecutionLimits::default();
        for result in [
            vm.run(&raw),
            vm.run_with_limits(&raw, &policy),
            vm.run_function(&raw, "main", &[]),
            vm.run_function_with_limits(&raw, "main", &[], &policy),
            lyi_vm::run(&raw),
        ] {
            assert!(matches!(
                result,
                Err(RuntimeError::UnsupportedLegacyProgram { .. })
            ));
        }
    }
}
