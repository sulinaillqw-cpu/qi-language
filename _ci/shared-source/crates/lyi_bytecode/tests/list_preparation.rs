use lyi_bytecode::schema::*;
use lyi_bytecode::{
    prepare_application, prepare_program, BytecodeFunction, BytecodeProfile, BytecodeProgram,
    FunctionId, FunctionSignature, Instruction, PreparationErrorKind as Error, PreparationLimits,
    Type, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::SystemOperation;

fn span() -> Span {
    Span::new(SourceId::new(72), 11, 23)
}
fn limits() -> PreparationLimits {
    PreparationLimits {
        max_functions: 100,
        max_instructions: 10000,
        max_type_slots: 10000,
        max_stack_depth: 1000,
        max_pending_nodes: 10000,
        max_input_text_bytes: 100000,
        max_saved_state_slots: 1000000,
        max_workspace_bytes: 10000000,
        max_work: 10000000,
    }
}
fn schema_limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 100,
        max_fields_per_struct: 20,
        max_variants_per_enum: 20,
        max_payloads_per_variant: 10,
        max_total_members: 1000,
        max_name_bytes: 100,
        max_total_name_bytes: 10000,
        max_depth: 16,
        max_validation_work: 1000000,
    }
}
fn list_limits() -> ListSchemaLimits {
    ListSchemaLimits {
        max_raw_list_descriptors: 100,
        max_list_descriptors: 100,
        max_combined_type_nodes: 200,
        max_combined_type_edges: 1000,
        max_combined_type_depth: 32,
        max_list_resolution_work: 1000000,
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
        ],
        &schema_limits(),
        &list_limits(),
    )
    .unwrap()
}
fn typed(
    schema: Schema,
    code: Vec<Instruction>,
    result: Type,
    locals: Vec<Type>,
) -> BytecodeProgram {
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
    )
}
fn int() -> Instruction {
    Instruction::ConstInt {
        value: 0,
        span: span(),
    }
}
fn text() -> Instruction {
    Instruction::ConstString {
        value: "x".into(),
        span: span(),
    }
}
fn pop() -> Instruction {
    Instruction::Pop { span: span() }
}
fn ret() -> Instruction {
    Instruction::Return { span: span() }
}

#[test]
fn four_operations_prove_precise_stack_local_and_return_types() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let code = vec![
        Instruction::ListNew {
            ty: id.clone(),
            span: span(),
        },
        int(),
        Instruction::ListAppend {
            ty: id.clone(),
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
        Instruction::ListLength {
            ty: id.clone(),
            span: span(),
        },
        pop(),
        Instruction::LoadLocal {
            index: 0,
            span: span(),
        },
        int(),
        Instruction::ListGet {
            ty: id.clone(),
            span: span(),
        },
        Instruction::ReturnValue { span: span() },
    ];
    let proof = prepare_program(
        typed(schema, code, Type::Int, vec![Type::List(id)]),
        &limits(),
    )
    .unwrap();
    let mut exact = limits();
    exact.max_work = proof.usage().work;
    prepare_program(proof.program().clone(), &exact).unwrap();
    exact.max_work -= 1;
    assert!(matches!(
        prepare_program(proof.program().clone(), &exact)
            .unwrap_err()
            .kind,
        Error::LimitExceeded { .. }
    ));
}
#[test]
fn append_index_and_return_element_mismatches_are_rejected() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    for (code, result) in [
        (
            vec![
                Instruction::ListNew {
                    ty: id.clone(),
                    span: span(),
                },
                text(),
                Instruction::ListAppend {
                    ty: id.clone(),
                    span: span(),
                },
                pop(),
                ret(),
            ],
            Type::Unit,
        ),
        (
            vec![
                Instruction::ListNew {
                    ty: id.clone(),
                    span: span(),
                },
                Instruction::ConstBool {
                    value: false,
                    span: span(),
                },
                Instruction::ListGet {
                    ty: id.clone(),
                    span: span(),
                },
                pop(),
                ret(),
            ],
            Type::Unit,
        ),
        (
            vec![
                Instruction::ListNew {
                    ty: id.clone(),
                    span: span(),
                },
                int(),
                Instruction::ListGet {
                    ty: id.clone(),
                    span: span(),
                },
                Instruction::ReturnValue { span: span() },
            ],
            Type::String,
        ),
    ] {
        let error =
            prepare_program(typed(schema.clone(), code, result, vec![]), &limits()).unwrap_err();
        assert!(matches!(
            error.kind,
            Error::OperandTypeMismatch | Error::InvalidReturn
        ));
        assert_eq!(error.span, Some(span()));
    }
}
#[test]
fn foreign_identity_is_rejected_in_dead_instruction_and_signature() {
    let foreign = schema();
    let local = schema();
    let id = foreign.list_type(RawListElement::Int).unwrap();
    let code = vec![
        ret(),
        Instruction::ListLength {
            ty: id.clone(),
            span: span(),
        },
    ];
    assert_eq!(
        prepare_program(typed(local.clone(), code, Type::Unit, vec![]), &limits())
            .unwrap_err()
            .kind,
        Error::ForeignSchema
    );
    assert_eq!(
        prepare_program(
            typed(local, vec![ret()], Type::Unit, vec![Type::List(id)]),
            &limits()
        )
        .unwrap_err()
        .kind,
        Error::ForeignSchema
    );
}
#[test]
fn list_element_identity_is_preserved_across_calls_and_merges() {
    let schema = schema();
    let ints = schema.list_type(RawListElement::Int).unwrap();
    let strings = schema.list_type(RawListElement::String).unwrap();
    let main = BytecodeFunction::new(
        "main",
        span(),
        vec![
            Instruction::ListNew {
                ty: strings.clone(),
                span: span(),
            },
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 1,
                span: span(),
            },
            ret(),
        ],
    );
    let worker = BytecodeFunction::with_arity("worker", span(), 1, vec![ret()]);
    let input = BytecodeProgram::typed(
        FunctionId::new(0),
        vec![main, worker],
        Some(schema.clone()),
        vec![
            FunctionSignature::new(vec![], Type::Unit, vec![]),
            FunctionSignature::new(vec![Type::List(ints.clone())], Type::Unit, vec![]),
        ],
    );
    assert_eq!(
        prepare_program(input, &limits()).unwrap_err().kind,
        Error::OperandTypeMismatch
    );
    let code = vec![
        Instruction::ConstBool {
            value: true,
            span: span(),
        },
        Instruction::JumpIfFalse {
            target: 4,
            span: span(),
        },
        Instruction::ListNew {
            ty: ints,
            span: span(),
        },
        Instruction::Jump {
            target: 5,
            span: span(),
        },
        Instruction::ListNew {
            ty: strings,
            span: span(),
        },
        pop(),
        ret(),
    ];
    assert_eq!(
        prepare_program(typed(schema, code, Type::Unit, vec![]), &limits())
            .unwrap_err()
            .kind,
        Error::StackMergeMismatch
    );
}

fn variants(names: &[(&str, Vec<RawType>)]) -> RawDeclKind {
    RawDeclKind::Enum(
        names
            .iter()
            .map(|(name, payloads)| RawVariant {
                name: (*name).into(),
                payloads: payloads.clone(),
            })
            .collect(),
    )
}
fn prelude(malformed: bool) -> Schema {
    use RawType::{Int as I, Named as N, String as S};
    let mut declarations = vec![
        RawDecl {
            id: 10,
            name: "IoError".into(),
            kind: variants(&[
                ("NotFound", vec![S]),
                ("Denied", vec![S]),
                ("InvalidPath", vec![S]),
                ("UnsupportedPath", vec![S]),
                ("NotRegularFile", vec![S]),
                ("Changed", vec![S]),
                ("InvalidUtf8", vec![S, I]),
                ("TooLarge", vec![S]),
                ("IoFailure", vec![S, I]),
            ]),
        },
        RawDecl {
            id: 20,
            name: "ReadText".into(),
            kind: variants(&[("Ok", vec![S]), ("Err", vec![N(10)])]),
        },
        RawDecl {
            id: 30,
            name: "OutputError".into(),
            kind: variants(&[
                ("ParentNotFound", vec![S]),
                ("Denied", vec![S]),
                ("InvalidPath", vec![S]),
                ("UnsupportedPath", vec![S]),
                ("NotDirectory", vec![S]),
                ("AlreadyExists", vec![S]),
                ("ProtectedPath", vec![S]),
                ("Changed", vec![S]),
                ("IoFailure", vec![S, I]),
            ]),
        },
        RawDecl {
            id: 40,
            name: "OutputPreflight".into(),
            kind: variants(&[("Clear", vec![]), ("Err", vec![N(30)])]),
        },
        RawDecl {
            id: 50,
            name: "OutputPlan".into(),
            kind: variants(&[
                ("None", vec![]),
                (
                    "NewUtf8",
                    vec![
                        S,
                        RawType::List(RawListElement::String),
                        RawType::List(RawListElement::String),
                    ],
                ),
            ]),
        },
        RawDecl {
            id: 60,
            name: "AppResult".into(),
            kind: RawDeclKind::Struct(vec![
                RawField {
                    name: "exit_code".into(),
                    ty: I,
                },
                RawField {
                    name: "stdout".into(),
                    ty: S,
                },
                RawField {
                    name: "stderr".into(),
                    ty: S,
                },
                RawField {
                    name: "output".into(),
                    ty: N(50),
                },
            ]),
        },
    ];
    if malformed {
        if let RawDeclKind::Enum(ref mut variants) = declarations[0].kind {
            variants[6].payloads.pop();
        }
    }
    Schema::validate_with_lists(
        &declarations,
        &[RawList {
            element: RawListElement::String,
        }],
        &schema_limits(),
        &list_limits(),
    )
    .unwrap()
}
fn application(schema: Schema, mut prefix: Vec<Instruction>) -> BytecodeProgram {
    prefix.extend([
        int(),
        text(),
        text(),
        Instruction::ConstructEnum {
            ty: schema.type_id(50).unwrap(),
            variant: 0,
            span: span(),
        },
        Instruction::ConstructStruct {
            ty: schema.type_id(60).unwrap(),
            span: span(),
        },
        Instruction::ReturnValue { span: span() },
    ]);
    BytecodeProgram::with_metadata(
        BYTECODE_VERSION,
        FunctionId::new(0),
        vec![BytecodeFunction::with_arity("app_main", span(), 1, prefix)],
        BytecodeProfile::Application,
        Some(schema.clone()),
        Some(vec![FunctionSignature::new(
            vec![Type::List(
                schema.list_type(RawListElement::String).unwrap(),
            )],
            Type::Named(schema.type_id(60).unwrap()),
            vec![],
        )]),
    )
}
#[test]
fn explicit_application_entry_proves_all_fixed_system_operations() {
    let schema = prelude(false);
    let strings = schema.list_type(RawListElement::String).unwrap();
    let prefix = vec![
        text(),
        Instruction::SystemCall {
            operation: SystemOperation::ReadUtf8,
            result_type: Type::Named(schema.type_id(20).unwrap()),
            span: span(),
        },
        pop(),
        text(),
        Instruction::ListNew {
            ty: strings.clone(),
            span: span(),
        },
        Instruction::SystemCall {
            operation: SystemOperation::PreflightNewUtf8,
            result_type: Type::Named(schema.type_id(40).unwrap()),
            span: span(),
        },
        pop(),
        text(),
        text(),
        Instruction::SystemCall {
            operation: SystemOperation::StringSplit,
            result_type: Type::List(strings),
            span: span(),
        },
        pop(),
    ];
    let input = application(schema, prefix);
    input.validate().unwrap();
    assert_eq!(
        prepare_program(input.clone(), &limits()).unwrap_err().kind,
        Error::UnsupportedProfile
    );
    prepare_application(input, &limits()).unwrap();
}
#[test]
fn system_shape_spoofs_and_wrong_arguments_are_rejected() {
    assert_eq!(
        prepare_application(application(prelude(true), vec![]), &limits())
            .unwrap_err()
            .kind,
        Error::InvalidSystemPrelude
    );
    let schema = prelude(false);
    let strings = schema.list_type(RawListElement::String).unwrap();
    let prefix = vec![
        int(),
        text(),
        Instruction::SystemCall {
            operation: SystemOperation::StringSplit,
            result_type: Type::List(strings),
            span: span(),
        },
        pop(),
    ];
    assert_eq!(
        prepare_application(application(schema, prefix), &limits())
            .unwrap_err()
            .kind,
        Error::OperandTypeMismatch
    );
}
#[test]
fn dead_system_metadata_never_bypasses_profile_or_nominal_identity() {
    let schema = prelude(false);
    let strings = schema.list_type(RawListElement::String).unwrap();
    let ordinary = typed(
        schema.clone(),
        vec![
            ret(),
            Instruction::SystemCall {
                operation: SystemOperation::StringSplit,
                result_type: Type::List(strings),
                span: span(),
            },
        ],
        Type::Unit,
        vec![],
    );
    assert_eq!(
        prepare_program(ordinary, &limits()).unwrap_err().kind,
        Error::SystemOperationNotAllowed
    );
    let foreign = prelude(false);
    let mut input = application(schema, vec![]);
    input.functions[0]
        .instructions
        .push(Instruction::SystemCall {
            operation: SystemOperation::ReadUtf8,
            result_type: Type::Named(foreign.type_id(20).unwrap()),
            span: span(),
        });
    assert_eq!(
        prepare_application(input, &limits()).unwrap_err().kind,
        Error::ForeignSchema
    );
}
#[test]
fn application_rejects_old_terminal_and_input_instructions_in_dead_code() {
    for forbidden in [
        Instruction::Print { span: span() },
        Instruction::Println { span: span() },
        Instruction::InputLine { span: span() },
    ] {
        let mut input = application(prelude(false), vec![]);
        input.functions[0].instructions.push(forbidden);
        assert_eq!(
            prepare_application(input, &limits()).unwrap_err().kind,
            Error::SystemOperationNotAllowed
        );
    }
}

#[test]
fn named_fields_and_enum_payloads_keep_list_identity() {
    let schema = Schema::validate_with_lists(
        &[
            RawDecl {
                id: 5,
                name: "Holder".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "items".into(),
                    ty: RawType::List(RawListElement::Int),
                }]),
            },
            RawDecl {
                id: 6,
                name: "Choice".into(),
                kind: variants(&[("Items", vec![RawType::List(RawListElement::Int)])]),
            },
        ],
        &[],
        &schema_limits(),
        &list_limits(),
    )
    .unwrap();
    let ints = schema.list_type(RawListElement::Int).unwrap();
    let holder = schema.type_id(5).unwrap();
    let choice = schema.type_id(6).unwrap();
    let code = vec![
        Instruction::ListNew {
            ty: ints.clone(),
            span: span(),
        },
        Instruction::ConstructStruct {
            ty: holder.clone(),
            span: span(),
        },
        Instruction::ReadField {
            ty: holder,
            index: 0,
            span: span(),
        },
        Instruction::ListLength {
            ty: ints.clone(),
            span: span(),
        },
        pop(),
        Instruction::ListNew {
            ty: ints.clone(),
            span: span(),
        },
        Instruction::ConstructEnum {
            ty: choice.clone(),
            variant: 0,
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
        Instruction::DecomposeVariant {
            ty: choice.clone(),
            variant: 0,
            span: span(),
        },
        Instruction::ListLength {
            ty: ints,
            span: span(),
        },
        pop(),
        ret(),
    ];
    prepare_program(
        typed(schema, code, Type::Unit, vec![Type::Named(choice)]),
        &limits(),
    )
    .unwrap();
}

#[test]
fn bounded_text_operations_have_exact_metadata_and_operands() {
    let good = vec![
        text(),
        Instruction::SystemCall {
            operation: SystemOperation::StringUtf8Length,
            result_type: Type::Int,
            span: span(),
        },
        pop(),
        text(),
        int(),
        int(),
        Instruction::SystemCall {
            operation: SystemOperation::StringSlice,
            result_type: Type::String,
            span: span(),
        },
        pop(),
    ];
    prepare_application(application(prelude(false), good), &limits()).unwrap();
    for operation in [
        SystemOperation::StringUtf8Length,
        SystemOperation::StringSlice,
    ] {
        let mut dead = application(prelude(false), vec![]);
        dead.functions[0]
            .instructions
            .push(Instruction::SystemCall {
                operation,
                result_type: Type::Bool,
                span: span(),
            });
        assert_eq!(
            prepare_application(dead, &limits()).unwrap_err().kind,
            Error::InvalidSystemPrelude
        );
        let ordinary = typed(
            prelude(false),
            vec![
                ret(),
                Instruction::SystemCall {
                    operation,
                    result_type: Type::Bool,
                    span: span(),
                },
            ],
            Type::Unit,
            vec![],
        );
        assert_eq!(
            prepare_program(ordinary, &limits()).unwrap_err().kind,
            Error::SystemOperationNotAllowed
        );
    }
    let bad_length = vec![
        int(),
        Instruction::SystemCall {
            operation: SystemOperation::StringUtf8Length,
            result_type: Type::Int,
            span: span(),
        },
        pop(),
    ];
    assert_eq!(
        prepare_application(application(prelude(false), bad_length), &limits())
            .unwrap_err()
            .kind,
        Error::OperandTypeMismatch
    );
    let bad_slice = vec![
        text(),
        text(),
        int(),
        Instruction::SystemCall {
            operation: SystemOperation::StringSlice,
            result_type: Type::String,
            span: span(),
        },
        pop(),
    ];
    assert_eq!(
        prepare_application(application(prelude(false), bad_slice), &limits())
            .unwrap_err()
            .kind,
        Error::OperandTypeMismatch
    );
}

fn application_hir(
    schema: Schema,
    mut statements: Vec<lyi_hir::TypedStmt>,
) -> lyi_hir::TypedProgram {
    use lyi_hir::{
        FunctionId as F, ModuleId, ParameterId, TypedExpr, TypedExprKind, TypedFieldInitializer,
        TypedFunction, TypedModule, TypedParameter, TypedProgram, TypedStmt,
    };
    let plan_id = schema.type_id(50).unwrap();
    let result_id = schema.type_id(60).unwrap();
    let plan = TypedExpr {
        span: span(),
        ty: Type::Named(plan_id.clone()),
        kind: TypedExprKind::EnumConstruct {
            ty: plan_id,
            variant: 0,
            payloads: vec![],
            variant_span: span(),
        },
    };
    let values = [
        TypedExpr::integer(span(), 0),
        TypedExpr::string(span(), ""),
        TypedExpr::string(span(), ""),
        plan,
    ];
    let fields = values
        .into_iter()
        .enumerate()
        .map(|(field, value)| TypedFieldInitializer {
            field,
            span: span(),
            value,
        })
        .collect();
    statements.push(TypedStmt::return_value(
        span(),
        TypedExpr {
            span: span(),
            ty: Type::Named(result_id.clone()),
            kind: TypedExprKind::StructConstruct {
                ty: result_id.clone(),
                fields,
            },
        },
    ));
    let args = Type::List(schema.list_type(RawListElement::String).unwrap());
    TypedProgram::with_schema(
        F::new(0),
        vec![TypedModule::new(
            ModuleId::new(0),
            "app",
            "app.qi",
            vec![F::new(0)],
            None,
        )],
        vec![TypedFunction::new(
            F::new(0),
            ModuleId::new(0),
            "app_main",
            span(),
            vec![TypedParameter::new(
                ParameterId::new(0),
                "args",
                span(),
                args,
            )],
            Type::Named(result_id),
            statements,
        )],
        schema,
    )
}

#[test]
fn real_application_lowering_checks_text_calls_and_dead_hir() {
    use lyi_bytecode::{
        lower_application_for_preparation, lower_typed_program_for_preparation,
        TypedLoweringOptions,
    };
    use lyi_hir::{TypedExpr, TypedExprKind, TypedStmt};
    let options = TypedLoweringOptions {
        max_functions: 100,
        max_instructions: 10000,
        max_type_slots: 10000,
        max_text_bytes: 100000,
        max_pending_nodes: 10000,
        max_workspace_bytes: 10000000,
        max_work: 10000000,
    };
    let call = |operation, result_type: Type, arguments: Vec<TypedExpr>| TypedExpr {
        span: span(),
        ty: result_type.clone(),
        kind: TypedExprKind::SystemCall {
            operation,
            arguments,
            result_type,
        },
    };
    let calls = vec![
        TypedStmt::expression(call(
            SystemOperation::StringUtf8Length,
            Type::Int,
            vec![TypedExpr::string(span(), "你🙂")],
        )),
        TypedStmt::expression(call(
            SystemOperation::StringSlice,
            Type::String,
            vec![
                TypedExpr::string(span(), "你🙂"),
                TypedExpr::integer(span(), 0),
                TypedExpr::integer(span(), 1),
            ],
        )),
    ];
    let input = application_hir(prelude(false), calls);
    assert!(lower_typed_program_for_preparation(&input, &options).is_err());
    let raw = lower_application_for_preparation(&input, &options).unwrap();
    assert_eq!(raw.profile(), BytecodeProfile::Application);
    prepare_application(raw, &limits()).unwrap();
    let mut bad = input;
    bad.functions[0].body.push(TypedStmt::expression(call(
        SystemOperation::StringSlice,
        Type::String,
        vec![
            TypedExpr::string(span(), "x"),
            TypedExpr::boolean(span(), false),
            TypedExpr::integer(span(), 1),
        ],
    )));
    assert!(lower_application_for_preparation(&bad, &options).is_err());
}

#[test]
fn application_control_observers_abort_early_or_mid_visit_without_extra_fees() {
    use lyi_bytecode::{
        lower_application_for_preparation, lower_application_for_preparation_controlled,
        prepare_application_controlled, BytecodeLoweringError, TypedLoweringErrorKind,
        TypedLoweringOptions,
    };
    use std::cell::Cell;
    let options = TypedLoweringOptions {
        max_functions: 100,
        max_instructions: 10000,
        max_type_slots: 10000,
        max_text_bytes: 100000,
        max_pending_nodes: 10000,
        max_workspace_bytes: 10000000,
        max_work: 10000000,
    };
    let input = application_hir(prelude(false), vec![]);
    let original = input.clone();
    let ordinary = lower_application_for_preparation(&input, &options).unwrap();
    assert!(matches!(
        lower_application_for_preparation_controlled(&input, &options, &|| false),
        Err(BytecodeLoweringError::Typed {
            kind: TypedLoweringErrorKind::ControlAborted,
            ..
        })
    ));
    let visits = Cell::new(0usize);
    let observe = || {
        visits.set(visits.get() + 1);
        true
    };
    let controlled =
        lower_application_for_preparation_controlled(&input, &options, &observe).unwrap();
    assert_eq!(controlled, ordinary);
    assert!(visits.get() > 10);
    let stop = visits.get() / 2;
    let seen = Cell::new(0usize);
    let observe = || {
        seen.set(seen.get() + 1);
        seen.get() <= stop
    };
    assert!(matches!(
        lower_application_for_preparation_controlled(&input, &options, &observe),
        Err(BytecodeLoweringError::Typed {
            kind: TypedLoweringErrorKind::ControlAborted,
            ..
        })
    ));
    assert_eq!(seen.get(), stop + 1);
    assert_eq!(input, original);
    assert_eq!(
        prepare_application_controlled(ordinary.clone(), &limits(), &|| false)
            .unwrap_err()
            .kind,
        Error::ControlAborted
    );
    let visits = Cell::new(0usize);
    let observe = || {
        visits.set(visits.get() + 1);
        true
    };
    let proof = prepare_application_controlled(ordinary.clone(), &limits(), &observe).unwrap();
    assert_eq!(
        proof.usage(),
        prepare_application(ordinary.clone(), &limits())
            .unwrap()
            .usage()
    );
    let stop = visits.get() / 2;
    let seen = Cell::new(0usize);
    let observe = || {
        seen.set(seen.get() + 1);
        seen.get() <= stop
    };
    assert_eq!(
        prepare_application_controlled(ordinary, &limits(), &observe)
            .unwrap_err()
            .kind,
        Error::ControlAborted
    );
    assert_eq!(seen.get(), stop + 1);
}
