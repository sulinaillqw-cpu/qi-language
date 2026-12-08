use lyi_bytecode::{
    prepare_program, schema::*, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature,
    Instruction, PreparationLimits, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked_function_with_lists, CheckedExecutionLimits, CheckedRuntimeErrorKind,
    ExecutionLimits, ListPolicy, ValueContext, ValueError, ValueLimitKind, ValueLimits,
};

fn span() -> Span {
    Span::new(SourceId::new(381), 10, 20)
}
fn operation_span() -> Span {
    Span::new(SourceId::new(381), 40, 58)
}
fn schema_limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 100,
        max_fields_per_struct: 100,
        max_variants_per_enum: 100,
        max_payloads_per_variant: 100,
        max_total_members: 1000,
        max_name_bytes: 100,
        max_total_name_bytes: 10000,
        max_depth: 32,
        max_validation_work: 10_000_000,
    }
}
fn list_schema_limits() -> ListSchemaLimits {
    ListSchemaLimits {
        max_raw_list_descriptors: 100,
        max_list_descriptors: 100,
        max_combined_type_nodes: 200,
        max_combined_type_edges: 1000,
        max_combined_type_depth: 64,
        max_list_resolution_work: 10_000_000,
    }
}
fn value_limits() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 65536,
        max_logical_nodes: 100_000,
        max_logical_slots: 100_000,
        max_logical_string_bytes: 1_000_000,
        max_depth: 32,
        max_stored_nodes: 1_000_000,
        max_stored_slots: 1_000_000,
        max_stored_string_bytes: 1_000_000,
        max_reference_copies: 1_000_000,
        max_work: 10_000_000,
    }
}
fn limits() -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions: 100_000,
            deadline: None,
            cancellation: Default::default(),
            max_stdout_bytes: 1000,
            max_string_bytes: 65536,
        },
        values: value_limits(),
        max_call_depth: 32,
        max_operand_slots: 1000,
        max_frame_slots: 1000,
        max_workspace_bytes: 10_000_000,
        max_work: 10_000_000,
    }
}
fn policy() -> ListPolicy {
    ListPolicy {
        max_list_elements: 1000,
        max_array_request_bytes: 10_000_000,
        checkpoint_batch_elements: 8,
    }
}
fn preparation() -> PreparationLimits {
    PreparationLimits {
        max_functions: 100,
        max_instructions: 10_000,
        max_type_slots: 1000,
        max_stack_depth: 1000,
        max_pending_nodes: 10_000,
        max_input_text_bytes: 100_000,
        max_saved_state_slots: 1_000_000,
        max_workspace_bytes: 10_000_000,
        max_work: 10_000_000,
    }
}
fn declaration(id: u32, name: &str, kind: RawDeclKind) -> RawDecl {
    RawDecl {
        id,
        name: name.into(),
        kind,
    }
}
fn field(name: &str, ty: RawType) -> RawField {
    RawField {
        name: name.into(),
        ty,
    }
}
fn schema() -> Schema {
    Schema::validate_with_lists(
        &[
            declaration(
                10,
                "IntFunction",
                RawDeclKind::Function {
                    parameters: vec![RawType::Int],
                    return_type: Some(RawType::Int),
                },
            ),
            declaration(
                11,
                "HigherFunction",
                RawDeclKind::Function {
                    parameters: vec![RawType::Function(10), RawType::Int],
                    return_type: Some(RawType::Int),
                },
            ),
            declaration(
                30,
                "Bundle",
                RawDeclKind::Struct(vec![field("call", RawType::Function(10))]),
            ),
            declaration(
                40,
                "Choice",
                RawDeclKind::Enum(vec![RawVariant {
                    name: "Some".into(),
                    payloads: vec![RawType::Function(10)],
                }]),
            ),
            declaration(
                50,
                "Entry",
                RawDeclKind::Struct(vec![
                    field("key", RawType::String),
                    field("value", RawType::Function(10)),
                ]),
            ),
            declaration(
                51,
                "Map",
                RawDeclKind::Struct(vec![field(
                    "entries",
                    RawType::List(RawListElement::Named(50)),
                )]),
            ),
            declaration(
                60,
                "Record",
                RawDeclKind::Struct(vec![field("amount", RawType::Int)]),
            ),
        ],
        &[
            RawList {
                element: RawListElement::Function(10),
            },
            RawList {
                element: RawListElement::Named(50),
            },
            RawList {
                element: RawListElement::Int,
            },
        ],
        &schema_limits(),
        &list_schema_limits(),
    )
    .unwrap()
}
fn parameter(index: usize) -> Instruction {
    Instruction::LoadParam {
        index,
        span: span(),
    }
}
fn integer(value: i64) -> Instruction {
    Instruction::ConstInt {
        value,
        span: span(),
    }
}
fn returned() -> Instruction {
    Instruction::ReturnValue { span: span() }
}
fn function(
    name: &str,
    parameters: Vec<Type>,
    result: Type,
    code: Vec<Instruction>,
) -> (BytecodeFunction, FunctionSignature) {
    (
        BytecodeFunction::with_arity_and_locals(name, span(), parameters.len(), 0, code),
        FunctionSignature::new(parameters, result, vec![]),
    )
}
fn proof(schema: Schema) -> VerifiedProgram {
    let callable = schema.type_id(10).unwrap();
    let higher = schema.type_id(11).unwrap();
    let bundle = schema.type_id(30).unwrap();
    let map = schema.type_id(51).unwrap();
    let entry = schema.type_id(50).unwrap();
    let functions = schema.list_type(RawListElement::Function(10)).unwrap();
    let entries = schema.list_type(RawListElement::Named(50)).unwrap();
    let ints = schema.list_type(RawListElement::Int).unwrap();
    let call = || Instruction::CallIndirect {
        ty: callable.clone(),
        argc: 1,
        span: operation_span(),
    };
    let mut captures = vec![
        Type::Bool,
        Type::String,
        Type::Float,
        Type::OptionInt,
        Type::ResultInt,
        Type::List(ints),
        Type::Named(schema.type_id(60).unwrap()),
        Type::Function(callable.clone()),
        Type::Named(map.clone()),
    ];
    captures.push(Type::Int);
    let definitions = vec![
        function(
            "main",
            vec![],
            Type::Function(callable.clone()),
            vec![
                integer(12),
                Instruction::MakeClosure {
                    ty: callable.clone(),
                    target: FunctionId::new(1),
                    capture_count: 1,
                    span: span(),
                },
                returned(),
            ],
        ),
        function(
            "add",
            vec![Type::Int, Type::Int],
            Type::Int,
            vec![
                parameter(0),
                parameter(1),
                Instruction::IntAdd {
                    span: operation_span(),
                },
                returned(),
            ],
        ),
        function(
            "invoke",
            vec![Type::Function(callable.clone()), Type::Int],
            Type::Int,
            vec![parameter(0), parameter(1), call(), returned()],
        ),
        function(
            "identity",
            vec![Type::Function(callable.clone())],
            Type::Function(callable.clone()),
            vec![parameter(0), returned()],
        ),
        function(
            "from_bundle",
            vec![Type::Named(bundle.clone())],
            Type::Function(callable.clone()),
            vec![
                parameter(0),
                Instruction::ReadField {
                    ty: bundle,
                    index: 0,
                    span: span(),
                },
                returned(),
            ],
        ),
        function(
            "capture_callable",
            vec![Type::Function(callable.clone())],
            Type::Function(callable.clone()),
            vec![
                parameter(0),
                Instruction::MakeClosure {
                    ty: callable.clone(),
                    target: FunctionId::new(2),
                    capture_count: 1,
                    span: span(),
                },
                returned(),
            ],
        ),
        function(
            "higher",
            vec![],
            Type::Function(higher.clone()),
            vec![
                Instruction::MakeClosure {
                    ty: higher.clone(),
                    target: FunctionId::new(2),
                    capture_count: 0,
                    span: span(),
                },
                returned(),
            ],
        ),
        function(
            "invoke_higher",
            vec![
                Type::Function(higher.clone()),
                Type::Function(callable.clone()),
                Type::Int,
            ],
            Type::Int,
            vec![
                parameter(0),
                parameter(1),
                parameter(2),
                Instruction::CallIndirect {
                    ty: higher,
                    argc: 2,
                    span: span(),
                },
                returned(),
            ],
        ),
        function(
            "from_list",
            vec![Type::List(functions.clone())],
            Type::Int,
            vec![
                parameter(0),
                integer(0),
                Instruction::ListGet {
                    ty: functions,
                    span: span(),
                },
                integer(30),
                call(),
                returned(),
            ],
        ),
        function(
            "from_map",
            vec![Type::Named(map.clone())],
            Type::Int,
            vec![
                parameter(0),
                Instruction::ReadField {
                    ty: map,
                    index: 0,
                    span: span(),
                },
                integer(0),
                Instruction::ListGet {
                    ty: entries,
                    span: span(),
                },
                Instruction::ReadField {
                    ty: entry,
                    index: 1,
                    span: span(),
                },
                integer(30),
                call(),
                returned(),
            ],
        ),
        function(
            "all_captures",
            captures,
            Type::Int,
            vec![parameter(7), parameter(9), call(), returned()],
        ),
        function(
            "divide",
            vec![Type::Int, Type::Int],
            Type::Int,
            vec![
                parameter(0),
                parameter(1),
                Instruction::IntDivide {
                    span: operation_span(),
                },
                returned(),
            ],
        ),
    ];
    let (functions, signatures) = definitions.into_iter().unzip();
    prepare_program(
        BytecodeProgram::typed(FunctionId::new(0), functions, Some(schema), signatures),
        &preparation(),
    )
    .unwrap()
}
fn invoke(
    program: &VerifiedProgram,
    id: u32,
    arguments: &[lyi_vm::CheckedValue],
) -> lyi_vm::CheckedValue {
    run_checked_function_with_lists(
        program,
        FunctionId::new(id),
        arguments,
        &limits(),
        &policy(),
    )
    .unwrap()
    .execution
    .return_value
    .unwrap()
}

#[test]
fn escaped_captures_parameters_returns_and_higher_order_calls_share_program_identity() {
    let schema = schema();
    let program = proof(schema.clone());
    let callable = invoke(&program, 0, &[]);
    let mut values =
        ValueContext::new_with_lists(schema, value_limits(), policy(), &limits().execution)
            .unwrap();
    let argument = values.integer(30).unwrap();
    let result = invoke(&program, 2, &[callable.clone(), argument.clone()]);
    assert_eq!(values.as_int(&result).unwrap(), 42);
    let escaped = invoke(&program, 3, &[callable.clone()]);
    let nested = invoke(&program, 5, &[escaped]);
    assert_eq!(
        values
            .as_int(&invoke(&program, 2, &[nested, argument.clone()]))
            .unwrap(),
        42
    );
    let higher = invoke(&program, 6, &[]);
    assert_eq!(
        values
            .as_int(&invoke(&program, 7, &[higher, callable.clone(), argument]))
            .unwrap(),
        42
    );
    let second = proof(program.program().schema().unwrap().clone());
    let error = run_checked_function_with_lists(
        &second,
        FunctionId::new(3),
        &[callable],
        &limits(),
        &policy(),
    )
    .unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::HostType {
            error: ValueError::ForeignProgram,
            ..
        }
    ));
}

#[test]
fn functions_in_struct_enum_list_map_and_captured_type_graphs_roundtrip() {
    let schema = schema();
    let program = proof(schema.clone());
    let callable = invoke(&program, 0, &[]);
    let mut values = ValueContext::new_with_lists(
        schema.clone(),
        value_limits(),
        policy(),
        &limits().execution,
    )
    .unwrap();
    let bundle = values
        .structure(&schema.type_id(30).unwrap(), &[callable.clone()])
        .unwrap();
    let other_program = proof(schema.clone());
    let error = run_checked_function_with_lists(
        &other_program,
        FunctionId::new(4),
        &[bundle.clone()],
        &limits(),
        &policy(),
    )
    .unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::HostType {
            error: ValueError::ForeignProgram,
            ..
        }
    ));
    let foreign = invoke(&other_program, 0, &[]);
    assert_eq!(
        values
            .list_from_values(
                &schema.list_type(RawListElement::Function(10)).unwrap(),
                &[callable.clone(), foreign],
            )
            .unwrap_err(),
        ValueError::ForeignProgram,
    );
    let escaped = invoke(&program, 4, &[bundle]);
    let list = values
        .list_from_values(
            &schema.list_type(RawListElement::Function(10)).unwrap(),
            &[escaped],
        )
        .unwrap();
    assert_eq!(values.as_int(&invoke(&program, 8, &[list])).unwrap(), 42);
    let choice = values
        .enumeration(&schema.type_id(40).unwrap(), 0, &[callable.clone()])
        .unwrap();
    assert_eq!(
        values.payload(&choice, 0).unwrap().function_type(),
        callable.function_type()
    );
    let key = values.string("callback").unwrap();
    let entry = values
        .structure(&schema.type_id(50).unwrap(), &[key, callable.clone()])
        .unwrap();
    let entries = values
        .list_from_values(
            &schema.list_type(RawListElement::Named(50)).unwrap(),
            &[entry],
        )
        .unwrap();
    let map = values
        .structure(&schema.type_id(51).unwrap(), &[entries])
        .unwrap();
    assert_eq!(
        values.as_int(&invoke(&program, 9, &[map.clone()])).unwrap(),
        42
    );
    let integer = values.integer(3).unwrap();
    let ints = values
        .list_from_values(
            &schema.list_type(RawListElement::Int).unwrap(),
            &[integer.clone()],
        )
        .unwrap();
    let record = values
        .structure(&schema.type_id(60).unwrap(), &[integer])
        .unwrap();
    let captures = vec![
        values.boolean(true).unwrap(),
        values.string("text").unwrap(),
        values
            .float(lyi_bytecode::FiniteFloat::new(-0.0).unwrap())
            .unwrap(),
        values.option_int(Some(1)).unwrap(),
        values.result_ok_int(2).unwrap(),
        ints,
        record,
        callable,
        map,
    ];
    let captured = values
        .closure(
            &program,
            &schema.type_id(10).unwrap(),
            FunctionId::new(10),
            &captures,
            span(),
        )
        .unwrap();
    let argument = values.integer(30).unwrap();
    assert_eq!(
        values
            .as_int(&invoke(&program, 2, &[captured, argument]))
            .unwrap(),
        42
    );
}

#[test]
fn closure_signature_resources_cancellation_and_runtime_source_are_checked() {
    let schema = schema();
    let program = proof(schema.clone());
    let mut values = ValueContext::new_with_lists(
        schema.clone(),
        value_limits(),
        policy(),
        &limits().execution,
    )
    .unwrap();
    assert_eq!(
        values
            .closure(
                &program,
                &schema.type_id(11).unwrap(),
                FunctionId::new(1),
                &[],
                span()
            )
            .unwrap_err(),
        ValueError::FunctionSignatureMismatch
    );
    let one = values.integer(1).unwrap();
    let closure = values
        .closure(
            &program,
            &schema.type_id(10).unwrap(),
            FunctionId::new(11),
            &[one],
            span(),
        )
        .unwrap();
    let zero = values.integer(0).unwrap();
    let error = run_checked_function_with_lists(
        &program,
        FunctionId::new(2),
        &[closure.clone(), zero.clone()],
        &limits(),
        &policy(),
    )
    .unwrap_err();
    assert_eq!(error.error.span, Some(operation_span()));
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::Runtime(lyi_vm::RuntimeError::IntegerArithmetic { .. })
    ));
    let mut bounded = limits();
    bounded.values.max_reference_copies = 0;
    let error = run_checked_function_with_lists(
        &program,
        FunctionId::new(2),
        &[closure.clone(), zero.clone()],
        &bounded,
        &policy(),
    )
    .unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::ReferenceCopies
            }
        }
    ));
    let mut shallow = limits();
    shallow.max_call_depth = 1;
    let error = run_checked_function_with_lists(
        &program,
        FunctionId::new(2),
        &[closure.clone(), zero.clone()],
        &shallow,
        &policy(),
    )
    .unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: lyi_vm::CheckedExecutionLimitKind::CallDepth,
        }
    ));
    assert_eq!(error.error.span, Some(operation_span()));
    let cancelled = limits();
    cancelled.execution.cancellation.cancel();
    assert!(matches!(
        run_checked_function_with_lists(
            &program,
            FunctionId::new(2),
            &[closure, zero],
            &cancelled,
            &policy()
        )
        .unwrap_err()
        .error
        .kind,
        CheckedRuntimeErrorKind::Cancelled
    ));
}

#[test]
fn bulk_set_remove_copy_once_preserve_old_lists_and_observe_cancellation() {
    let schema = schema();
    let ty = schema.list_type(RawListElement::Int).unwrap();
    let control = limits();
    let mut values =
        ValueContext::new_with_lists(schema, value_limits(), policy(), &control.execution).unwrap();
    let items = (0..1000)
        .map(|value| values.integer(value).unwrap())
        .collect::<Vec<_>>();
    let original = values.list_from_values(&ty, &items).unwrap();
    let replacement = values.integer(9001).unwrap();
    let before = values.usage();
    let changed = values.list_set(&original, 500, &replacement).unwrap();
    let set_copies = values.usage().reference_copies - before.reference_copies;
    assert_eq!(set_copies, 64);
    assert!(set_copies < 1000);
    let original_item = values.list_get(&original, 500).unwrap();
    let changed_item = values.list_get(&changed, 500).unwrap();
    assert_eq!(values.as_int(&original_item).unwrap(), 500);
    assert_eq!(values.as_int(&changed_item).unwrap(), 9001);
    let before = values.usage();
    let removed = values.list_remove(&changed, 500).unwrap();
    let remove_copies = values.usage().reference_copies - before.reference_copies;
    assert_eq!(remove_copies, 534);
    assert!(remove_copies < 999);
    assert_eq!(values.list_length(&removed).unwrap(), 999);
    let removed_item = values.list_get(&removed, 500).unwrap();
    assert_eq!(values.as_int(&removed_item).unwrap(), 501);
    assert!(matches!(
        values.list_remove(&removed, -1),
        Err(ValueError::ListIndexOutOfBounds { .. })
    ));
    control.execution.cancellation.cancel();
    let before = values.usage();
    assert_eq!(
        values.list_set(&original, 0, &replacement).unwrap_err(),
        ValueError::Cancelled
    );
    assert_eq!(values.usage().stored_slots, before.stored_slots);
}

#[test]
fn native_primitive_key_search_preserves_first_match_float_zero_and_exact_text() {
    for raw in [RawType::Int, RawType::Float, RawType::Bool, RawType::String] {
        let schema = Schema::validate_with_lists(
            &[declaration(
                1,
                "KeyEntry",
                RawDeclKind::Struct(vec![field("key", raw)]),
            )],
            &[RawList {
                element: RawListElement::Named(1),
            }],
            &schema_limits(),
            &list_schema_limits(),
        )
        .unwrap();
        let control = limits();
        let mut values = ValueContext::new_with_lists(
            schema.clone(),
            value_limits(),
            policy(),
            &control.execution,
        )
        .unwrap();
        let (stored, key, missing) = match raw {
            RawType::Int => (
                values.integer(42).unwrap(),
                values.integer(42).unwrap(),
                values.integer(99).unwrap(),
            ),
            RawType::Float => (
                values
                    .float(lyi_bytecode::FiniteFloat::new(0.0).unwrap())
                    .unwrap(),
                values
                    .float(lyi_bytecode::FiniteFloat::new(-0.0).unwrap())
                    .unwrap(),
                values
                    .float(lyi_bytecode::FiniteFloat::new(1.0).unwrap())
                    .unwrap(),
            ),
            RawType::Bool => (
                values.boolean(true).unwrap(),
                values.boolean(true).unwrap(),
                values.boolean(false).unwrap(),
            ),
            RawType::String => (
                values.string("中\0🙂e\u{301}").unwrap(),
                values.string("中\0🙂e\u{301}").unwrap(),
                values.string("中\0🙂é").unwrap(),
            ),
            _ => unreachable!("fixed primitive cases"),
        };
        let entry = values
            .structure(&schema.type_id(1).unwrap(), &[stored])
            .unwrap();
        let list = values
            .list_from_values(
                &schema.list_type(RawListElement::Named(1)).unwrap(),
                &[entry.clone(), entry],
            )
            .unwrap();
        let before = values.usage();
        assert_eq!(values.list_find_key(&list, 0, &key).unwrap(), 0);
        assert_eq!(values.list_find_key(&list, 0, &missing).unwrap(), -1);
        assert_eq!(values.usage().reference_copies, before.reference_copies);
        assert_eq!(values.usage().stored_nodes, before.stored_nodes);
        let wrong = values.option_int(None).unwrap();
        assert_eq!(
            values.list_find_key(&list, 0, &wrong).unwrap_err(),
            ValueError::ExpectedTypeMismatch
        );
        control.execution.cancellation.cancel();
        assert_eq!(
            values.list_find_key(&list, 0, &key).unwrap_err(),
            ValueError::Cancelled
        );
    }
}

#[test]
fn native_key_lookup_verifies_field_signature_and_retains_runtime_budget_location() {
    let schema = schema();
    let original = proof(schema.clone());
    let entries = schema.list_type(RawListElement::Named(50)).unwrap();
    let mut raw = original.program().clone();
    raw.functions[9].instructions = vec![
        parameter(0),
        Instruction::ReadField {
            ty: schema.type_id(51).unwrap(),
            index: 0,
            span: span(),
        },
        Instruction::ConstString {
            value: "absent".into(),
            span: span(),
        },
        Instruction::ListFindKey {
            ty: entries.clone(),
            field: 0,
            span: operation_span(),
        },
        returned(),
    ];
    let mut invalid = raw.clone();
    invalid.functions[9].instructions[3] = Instruction::ListFindKey {
        ty: entries.clone(),
        field: 1,
        span: span(),
    };
    assert_eq!(
        prepare_program(invalid, &preparation()).unwrap_err().kind,
        lyi_bytecode::PreparationErrorKind::OperandTypeMismatch
    );
    let mut invalid = raw.clone();
    invalid.functions[9].instructions[3] = Instruction::ListFindKey {
        ty: entries.clone(),
        field: 2,
        span: span(),
    };
    assert_eq!(
        prepare_program(invalid, &preparation()).unwrap_err().kind,
        lyi_bytecode::PreparationErrorKind::InvalidField
    );
    let program = prepare_program(raw, &preparation()).unwrap();
    let callback = invoke(&program, 0, &[]);
    let mut values = ValueContext::new_with_lists(
        schema.clone(),
        value_limits(),
        policy(),
        &limits().execution,
    )
    .unwrap();
    let key = values.string("present").unwrap();
    let entry = values
        .structure(&schema.type_id(50).unwrap(), &[key, callback])
        .unwrap();
    let records = vec![entry; 1000];
    let records = values.list_from_values(&entries, &records).unwrap();
    let map = values
        .structure(&schema.type_id(51).unwrap(), &[records])
        .unwrap();
    let mut bounded = limits();
    bounded.values.max_work = 200;
    let error =
        run_checked_function_with_lists(&program, FunctionId::new(9), &[map], &bounded, &policy())
            .unwrap_err();
    assert_eq!(error.error.span, Some(operation_span()));
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::Work
            },
        }
    ));
}
