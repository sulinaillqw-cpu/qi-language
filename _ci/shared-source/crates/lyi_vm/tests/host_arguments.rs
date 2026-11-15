use lyi_bytecode::{
    prepare_program,
    schema::{RawDecl, RawDeclKind, RawField, RawType, RawVariant, Schema, SchemaLimits},
    BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationLimits, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked_function, CheckedExecutionLimitKind as Limit, CheckedExecutionLimits,
    CheckedRuntimeError, CheckedRuntimeErrorKind as Error, CheckedValue, ExecutionLimits,
    ValueContext, ValueError, ValueLimitKind, ValueLimits,
};

fn span() -> Span {
    Span::empty(SourceId::new(72), 22)
}
fn values() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 65_536,
        max_logical_nodes: 10_000,
        max_logical_slots: 10_000,
        max_logical_string_bytes: 65_536,
        max_depth: 64,
        max_stored_nodes: 100_000,
        max_stored_slots: 100_000,
        max_stored_string_bytes: 1_000_000,
        max_reference_copies: 100_000,
        max_work: 10_000_000,
    }
}
fn limits() -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions: 10_000,
            deadline: None,
            cancellation: Default::default(),
            max_stdout_bytes: 65_536,
            max_string_bytes: 65_536,
        },
        values: values(),
        max_call_depth: 64,
        max_operand_slots: 1_024,
        max_frame_slots: 1_024,
        max_workspace_bytes: 100_000_000,
        max_work: 100_000_000,
    }
}
fn schema() -> Schema {
    Schema::validate(
        &[
            RawDecl {
                id: 1,
                name: "Expected".into(),
                kind: RawDeclKind::Struct(vec![]),
            },
            RawDecl {
                id: 2,
                name: "Other".into(),
                kind: RawDeclKind::Struct(vec![]),
            },
            RawDecl {
                id: 3,
                name: "Text".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "text".into(),
                    ty: RawType::String,
                }]),
            },
            RawDecl {
                id: 4,
                name: "Wrap".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "value".into(),
                    ty: RawType::Named(3),
                }]),
            },
            RawDecl {
                id: 5,
                name: "Event".into(),
                kind: RawDeclKind::Enum(vec![RawVariant {
                    name: "Message".into(),
                    payloads: vec![RawType::String],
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
            max_total_name_bytes: 1_024,
            max_depth: 16,
            max_validation_work: 100_000,
        },
    )
    .unwrap()
}
fn prepare(
    schema: Option<Schema>,
    parameters: Vec<Type>,
    result: Type,
    locals: Vec<Type>,
    code: Vec<Instruction>,
) -> VerifiedProgram {
    let entry_sig = FunctionSignature::new(vec![], Type::Unit, vec![]);
    let target_sig = FunctionSignature::new(parameters, result, locals);
    let target = BytecodeFunction::with_arity_and_locals(
        "target",
        span(),
        target_sig.parameter_types.len(),
        target_sig.local_types.len(),
        code,
    );
    let raw = BytecodeProgram::typed(
        FunctionId::new(0),
        vec![
            BytecodeFunction::new("main", span(), vec![Instruction::Return { span: span() }]),
            target,
        ],
        schema,
        vec![entry_sig, target_sig],
    );
    prepare_raw(raw)
}
fn prepare_raw(raw: BytecodeProgram) -> VerifiedProgram {
    prepare_program(
        raw,
        &PreparationLimits {
            max_functions: 64,
            max_instructions: 10_000,
            max_type_slots: 1_024,
            max_stack_depth: 256,
            max_pending_nodes: 10_000,
            max_input_text_bytes: 1_000_000,
            max_saved_state_slots: 10_000_000,
            max_workspace_bytes: 100_000_000,
            max_work: 100_000_000,
        },
    )
    .unwrap()
}
fn sink(schema: Option<Schema>, parameters: Vec<Type>) -> VerifiedProgram {
    prepare(
        schema,
        parameters,
        Type::Unit,
        vec![],
        vec![Instruction::Return { span: span() }],
    )
}
fn reject(
    proof: &VerifiedProgram,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
) -> CheckedRuntimeError {
    let error = run_checked_function(proof, FunctionId::new(1), arguments, limits).unwrap_err();
    assert_unstarted(&error);
    error
}
fn assert_unstarted(error: &CheckedRuntimeError) {
    // Public counters demonstrate the accounting contract, not an allocator
    // trace. Host construction/Clone happened outside this invocation.
    assert_eq!(error.execution_usage.peak_frames, 0, "{error:?}");
    assert_eq!(error.execution_usage.instructions, 0, "{error:?}");
    assert_eq!(error.value_usage.reference_copies, 0, "{error:?}");
    assert_eq!(error.value_usage.stored_nodes, 0, "{error:?}");
    assert_eq!(error.value_usage.stored_slots, 0, "{error:?}");
    assert_eq!(error.value_usage.stored_string_bytes, 0, "{error:?}");
}

#[test]
fn function_identity_and_host_arity_are_checked_before_arguments_or_execution() {
    let proof = sink(None, vec![Type::Int, Type::Int]);
    let mut ctx = ValueContext::scalar_only(values());
    let arg = ctx.integer(7).unwrap();
    let error = run_checked_function(&proof, FunctionId::new(u32::MAX), &[arg.clone()], &limits())
        .unwrap_err();
    assert_eq!(
        error.kind,
        Error::InvalidFunction {
            function: FunctionId::new(u32::MAX)
        }
    );
    assert_unstarted(&error);
    for arguments in [
        vec![],
        vec![arg.clone()],
        vec![arg.clone(), arg.clone(), arg],
    ] {
        let error = reject(&proof, &arguments, &limits());
        assert_eq!(
            error.kind,
            Error::HostArity {
                expected: 2,
                actual: arguments.len()
            }
        );
    }
}

#[test]
fn later_bad_scalar_or_fixed_container_never_copies_an_earlier_valid_argument() {
    let mut ctx = ValueContext::scalar_only(values());
    let good = ctx.integer(7).unwrap();
    let bad_values = vec![
        ctx.boolean(true).unwrap(),
        ctx.string("synthetic").unwrap(),
        ctx.option_int(Some(7)).unwrap(),
        ctx.result_ok_int(7).unwrap(),
    ];
    let proof = sink(None, vec![Type::Int, Type::Int]);
    for bad in bad_values {
        let error = reject(&proof, &[good.clone(), bad], &limits());
        assert_eq!(
            error.kind,
            Error::HostType {
                index: 1,
                error: ValueError::ExpectedTypeMismatch
            }
        );
        assert_eq!(error.code(), None);
    }
    let option = ctx.option_int(Some(7)).unwrap();
    let result = ctx.result_ok_int(7).unwrap();
    for (ty, arg) in [(Type::OptionInt, result), (Type::ResultInt, option)] {
        let proof = sink(None, vec![Type::Int, ty]);
        assert_eq!(
            reject(&proof, &[good.clone(), arg], &limits()).kind,
            Error::HostType {
                index: 1,
                error: ValueError::ExpectedTypeMismatch
            }
        );
    }
}

#[test]
fn all_scalar_host_types_accept_exact_matches_including_err_origin() {
    let mut host = ValueContext::scalar_only(values());
    let origin = Span::empty(SourceId::new(72), 222);
    let cases = vec![
        (Type::String, host.string("你🙂").unwrap()),
        (Type::Bool, host.boolean(true).unwrap()),
        (Type::Int, host.integer(-7).unwrap()),
        (Type::OptionInt, host.option_int(None).unwrap()),
        (Type::OptionInt, host.option_int(Some(9)).unwrap()),
        (Type::ResultInt, host.result_ok_int(9).unwrap()),
        (
            Type::ResultInt,
            host.result_err_int("kept", origin).unwrap(),
        ),
    ];
    for (ty, arg) in cases {
        let proof = prepare(
            None,
            vec![ty.clone()],
            ty.clone(),
            vec![],
            vec![
                Instruction::LoadParam {
                    index: 0,
                    span: span(),
                },
                Instruction::ReturnValue { span: span() },
            ],
        );
        let result = run_checked_function(&proof, FunctionId::new(1), &[arg], &limits()).unwrap();
        let returned = result.return_value.unwrap();
        host.validate_type(&returned, &ty).unwrap();
        if ty == Type::ResultInt {
            if let Err((message, actual_origin)) = host.as_result_int(&returned).unwrap() {
                assert_eq!((message, actual_origin), ("kept", origin));
            }
        }
        assert_eq!(result.execution_usage.peak_frames, 1);
        assert_eq!(result.instructions_executed, 2);
        assert!(result.value_usage.reference_copies >= 2);
    }
}

#[test]
fn named_struct_and_enum_cross_parameters_locals_calls_and_returns() {
    let schema = schema();
    let mut host = ValueContext::new(schema.clone(), values());
    let string = host.string("payload").unwrap();
    let cases = vec![
        (
            schema.type_id(1).unwrap(),
            host.structure(&schema.type_id(1).unwrap(), &[]).unwrap(),
        ),
        (
            schema.type_id(5).unwrap(),
            host.enumeration(&schema.type_id(5).unwrap(), 0, &[string])
                .unwrap(),
        ),
    ];
    for (id, arg) in cases {
        let ty = Type::Named(id.clone());
        let target_code = vec![
            Instruction::LoadParam {
                index: 0,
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
            Instruction::Call {
                target: FunctionId::new(2),
                argc: 1,
                span: span(),
            },
            Instruction::ReturnValue { span: span() },
        ];
        let proof = prepare_raw(BytecodeProgram::typed(
            FunctionId::new(0),
            vec![
                BytecodeFunction::new("main", span(), vec![Instruction::Return { span: span() }]),
                BytecodeFunction::with_arity_and_locals("target", span(), 1, 1, target_code),
                BytecodeFunction::with_arity(
                    "identity",
                    span(),
                    1,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
            ],
            Some(schema.clone()),
            vec![
                FunctionSignature::new(vec![], Type::Unit, vec![]),
                FunctionSignature::new(vec![ty.clone()], ty.clone(), vec![ty.clone()]),
                FunctionSignature::new(vec![ty.clone()], ty.clone(), vec![]),
            ],
        ));
        let result = run_checked_function(&proof, FunctionId::new(1), &[arg], &limits()).unwrap();
        assert_eq!(result.execution_usage.peak_frames, 2);
        assert_eq!(
            result.return_value.as_ref().unwrap().nominal_type(),
            Some(&id)
        );
        host.validate_type(result.return_value.as_ref().unwrap(), &ty)
            .unwrap();
    }
}

#[test]
fn same_kind_same_metrics_other_id_and_foreign_schema_are_rejected_late() {
    let schema = schema();
    let mut host = ValueContext::new(schema.clone(), values());
    let good = host.integer(1).unwrap();
    let expected = host.structure(&schema.type_id(1).unwrap(), &[]).unwrap();
    let other = host.structure(&schema.type_id(2).unwrap(), &[]).unwrap();
    assert_eq!(expected.kind(), other.kind());
    assert_eq!(expected.metrics(), other.metrics());
    let proof = sink(
        Some(schema.clone()),
        vec![Type::Int, Type::Named(schema.type_id(1).unwrap())],
    );
    run_checked_function(
        &proof,
        FunctionId::new(1),
        &[good.clone(), expected],
        &limits(),
    )
    .unwrap();
    assert_eq!(
        reject(&proof, &[good.clone(), other], &limits()).kind,
        Error::HostType {
            index: 1,
            error: ValueError::ExpectedTypeMismatch
        }
    );
    let foreign_schema = self::schema();
    let mut foreign = ValueContext::new(foreign_schema.clone(), values());
    let foreign_value = foreign
        .structure(&foreign_schema.type_id(1).unwrap(), &[])
        .unwrap();
    assert_eq!(
        reject(&proof, &[good.clone(), foreign_value.clone()], &limits()).kind,
        Error::HostType {
            index: 1,
            error: ValueError::ForeignSchema
        }
    );
    let scalar = sink(None, vec![Type::Int, Type::Int]);
    assert_eq!(
        reject(&scalar, &[good, foreign_value], &limits()).kind,
        Error::HostType {
            index: 1,
            error: ValueError::MissingSchema
        }
    );
}

#[test]
fn later_import_checks_each_cached_logical_metric_before_any_copy() {
    let schema = schema();
    let mut host = ValueContext::new(schema.clone(), values());
    let good = host.integer(1).unwrap();
    let text = host.string("你🙂").unwrap();
    let leaf = host
        .structure(&schema.type_id(3).unwrap(), &[text])
        .unwrap();
    let value = host
        .structure(&schema.type_id(4).unwrap(), &[leaf])
        .unwrap();
    let metrics = value.metrics();
    let proof = sink(
        Some(schema.clone()),
        vec![Type::Int, Type::Named(schema.type_id(4).unwrap())],
    );
    let cases = [
        ValueLimitKind::StringBytes,
        ValueLimitKind::LogicalNodes,
        ValueLimitKind::LogicalSlots,
        ValueLimitKind::LogicalStringBytes,
        ValueLimitKind::Depth,
    ];
    for kind in cases {
        let mut policy = limits();
        match kind {
            ValueLimitKind::StringBytes => {
                policy.values.max_string_bytes = metrics.largest_string_bytes - 1
            }
            ValueLimitKind::LogicalNodes => {
                policy.values.max_logical_nodes = metrics.logical_nodes - 1
            }
            ValueLimitKind::LogicalSlots => {
                policy.values.max_logical_slots = metrics.logical_slots - 1
            }
            ValueLimitKind::LogicalStringBytes => {
                policy.values.max_logical_string_bytes = metrics.logical_string_bytes - 1
            }
            ValueLimitKind::Depth => policy.values.max_depth = metrics.depth - 1,
            _ => unreachable!(),
        }
        assert_eq!(
            reject(&proof, &[good.clone(), value.clone()], &policy).kind,
            Error::HostType {
                index: 1,
                error: ValueError::LimitExceeded { kind }
            }
        );
    }
    let mut policy = limits();
    policy.execution.max_string_bytes = metrics.largest_string_bytes - 1;
    assert_eq!(
        reject(&proof, &[good, value], &policy).kind,
        Error::LimitExceeded {
            kind: Limit::StringBytes
        }
    );
}

#[test]
fn host_copy_count_and_copy_work_are_preflighted_for_the_entire_batch() {
    let proof = sink(None, vec![Type::Int, Type::Int]);
    let mut host = ValueContext::scalar_only(values());
    let arguments = vec![host.integer(1).unwrap(), host.integer(2).unwrap()];
    let mut policy = limits();
    policy.values.max_reference_copies = 1;
    assert_eq!(
        reject(&proof, &arguments, &policy).kind,
        Error::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::ReferenceCopies
            }
        }
    );
    policy = limits();
    // Two validations cost 6; both copies together need another 8.
    policy.values.max_work = 13;
    assert_eq!(
        reject(&proof, &arguments, &policy).kind,
        Error::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::Work
            }
        }
    );
    policy.values.max_work = 14;
    policy.values.max_reference_copies = 2;
    let result = run_checked_function(&proof, FunctionId::new(1), &arguments, &policy).unwrap();
    assert_eq!(result.value_usage.reference_copies, 2);
    assert_eq!(result.value_usage.work, 14);
}

#[test]
fn initial_depth_frame_slots_capacity_and_vm_work_fail_before_host_copy() {
    let proof = prepare(
        None,
        vec![Type::Int, Type::Int],
        Type::Unit,
        vec![Type::Int, Type::String],
        vec![Instruction::Return { span: span() }],
    );
    let mut host = ValueContext::scalar_only(values());
    let arguments = vec![host.integer(1).unwrap(), host.integer(2).unwrap()];
    for kind in [
        Limit::CallDepth,
        Limit::FrameSlots,
        Limit::WorkspaceBytes,
        Limit::Work,
    ] {
        let mut policy = limits();
        match kind {
            Limit::CallDepth => policy.max_call_depth = 0,
            Limit::FrameSlots => policy.max_frame_slots = 3,
            Limit::WorkspaceBytes => policy.max_workspace_bytes = 0,
            Limit::Work => policy.max_work = 4,
            _ => unreachable!(),
        }
        assert_eq!(
            reject(&proof, &arguments, &policy).kind,
            Error::LimitExceeded { kind }
        );
    }
}

#[test]
fn invalid_last_argument_wins_over_first_instruction_and_zero_instruction_budget() {
    let proof = prepare(
        None,
        vec![Type::Int, Type::Int],
        Type::String,
        vec![],
        vec![
            Instruction::InputLine { span: span() },
            Instruction::ReturnValue { span: span() },
        ],
    );
    let mut host = ValueContext::scalar_only(values());
    let arguments = [host.integer(1).unwrap(), host.boolean(true).unwrap()];
    let mut policy = limits();
    policy.execution.max_instructions = 0;
    assert_eq!(
        reject(&proof, &arguments, &policy).kind,
        Error::HostType {
            index: 1,
            error: ValueError::ExpectedTypeMismatch
        }
    );
}
