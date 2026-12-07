use lyi_bytecode::{
    lower_typed_program, lower_typed_program_for_preparation, prepare_program,
    BytecodeLoweringError, BytecodeProgram, Instruction, PreparationLimits, TypedLoweringErrorKind,
    TypedLoweringLimitKind, TypedLoweringOptions,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::schema::{RawDecl, RawDeclKind, RawField, RawType, RawVariant, Schema, SchemaLimits};
use lyi_hir::{
    FunctionId, LocalId, ModuleId, Type, TypeBindingError, TypedBlock, TypedExpr, TypedExprKind,
    TypedFieldInitializer, TypedFunction, TypedLocal, TypedMatchArm, TypedMatchPattern,
    TypedModule, TypedProgram, TypedStmt, TypedStmtKind,
};

fn span() -> Span {
    Span::empty(SourceId::new(0), 17)
}

fn schema() -> Schema {
    Schema::validate(
        &[
            RawDecl {
                id: 10,
                name: "Point".into(),
                kind: RawDeclKind::Struct(vec![
                    RawField {
                        name: "x".into(),
                        ty: RawType::Int,
                    },
                    RawField {
                        name: "y".into(),
                        ty: RawType::Int,
                    },
                ]),
            },
            RawDecl {
                id: 20,
                name: "Event".into(),
                kind: RawDeclKind::Enum(vec![
                    RawVariant {
                        name: "Idle".into(),
                        payloads: vec![],
                    },
                    RawVariant {
                        name: "Pair".into(),
                        payloads: vec![RawType::Int, RawType::String],
                    },
                    RawVariant {
                        name: "Point".into(),
                        payloads: vec![RawType::Named(10)],
                    },
                ]),
            },
        ],
        &SchemaLimits {
            max_declarations: 8,
            max_fields_per_struct: 8,
            max_variants_per_enum: 8,
            max_payloads_per_variant: 8,
            max_total_members: 32,
            max_name_bytes: 32,
            max_total_name_bytes: 256,
            max_depth: 8,
            max_validation_work: 100_000,
        },
    )
    .unwrap()
}

fn options() -> TypedLoweringOptions {
    TypedLoweringOptions {
        max_functions: 16,
        max_instructions: 4096,
        max_type_slots: 256,
        max_text_bytes: 4096,
        max_pending_nodes: 1024,
        max_workspace_bytes: 32_000_000,
        max_work: 2_000_000,
    }
}

fn preparation() -> PreparationLimits {
    PreparationLimits {
        max_functions: 16,
        max_instructions: 4096,
        max_type_slots: 256,
        max_stack_depth: 256,
        max_pending_nodes: 4096,
        max_input_text_bytes: 4096,
        max_saved_state_slots: 1_000_000,
        max_workspace_bytes: 32_000_000,
        max_work: 2_000_000,
    }
}

fn program(
    schema: Schema,
    locals: Vec<TypedLocal>,
    return_type: Type,
    body: Vec<TypedStmt>,
) -> TypedProgram {
    TypedProgram::with_schema(
        FunctionId::new(0),
        vec![TypedModule::new(
            ModuleId::new(0),
            "main",
            "main.qi",
            vec![FunctionId::new(0)],
            None,
        )],
        vec![TypedFunction::with_locals(
            FunctionId::new(0),
            ModuleId::new(0),
            "main",
            span(),
            vec![],
            locals,
            return_type,
            body,
        )],
        schema,
    )
}

fn lower(input: &TypedProgram) -> BytecodeProgram {
    lower_typed_program_for_preparation(input, &options()).unwrap()
}

fn prepared(input: &TypedProgram) -> BytecodeProgram {
    let raw = lower(input);
    prepare_program(raw.clone(), &preparation()).unwrap();
    raw
}

fn point(schema: &Schema) -> TypedExpr {
    let ty = schema.type_id(10).unwrap();
    TypedExpr {
        span: span(),
        ty: Type::Named(ty.clone()),
        kind: TypedExprKind::StructConstruct {
            ty,
            fields: vec![
                TypedFieldInitializer {
                    field: 1,
                    span: span(),
                    value: TypedExpr::integer(span(), 20),
                },
                TypedFieldInitializer {
                    field: 0,
                    span: span(),
                    value: TypedExpr::integer(span(), 10),
                },
            ],
        },
    }
}

fn event(schema: &Schema, variant: usize, payloads: Vec<TypedExpr>) -> TypedExpr {
    let ty = schema.type_id(20).unwrap();
    TypedExpr {
        span: span(),
        ty: Type::Named(ty.clone()),
        kind: TypedExprKind::EnumConstruct {
            ty,
            variant,
            payloads,
            variant_span: span(),
        },
    }
}

fn arm(variant: usize, bindings: Vec<Option<LocalId>>, body: Vec<TypedStmt>) -> TypedMatchArm {
    TypedMatchArm {
        span: span(),
        pattern: TypedMatchPattern::Variant { variant, bindings },
        body: TypedBlock::new(span(), body),
    }
}

fn wildcard(body: Vec<TypedStmt>) -> TypedMatchArm {
    TypedMatchArm {
        span: span(),
        pattern: TypedMatchPattern::Wildcard,
        body: TypedBlock::new(span(), body),
    }
}

fn match_stmt(scrutinee: TypedExpr, arms: Vec<TypedMatchArm>) -> TypedStmt {
    TypedStmt {
        span: span(),
        kind: TypedStmtKind::Match { scrutinee, arms },
    }
}

fn pair_match(schema: &Schema, pair_body: Vec<TypedStmt>) -> TypedStmt {
    match_stmt(
        event(
            schema,
            1,
            vec![
                TypedExpr::integer(span(), 7),
                TypedExpr::string(span(), "ok"),
            ],
        ),
        vec![
            arm(0, vec![], vec![]),
            arm(
                1,
                vec![Some(LocalId::new(3)), Some(LocalId::new(8))],
                pair_body,
            ),
            arm(2, vec![None], vec![]),
        ],
    )
}

fn pair_locals(schema: &Schema) -> Vec<TypedLocal> {
    vec![
        TypedLocal::pattern(
            LocalId::new(3),
            "code",
            span(),
            Type::Int,
            schema.type_id(20).unwrap(),
            1,
            0,
        ),
        TypedLocal::pattern(
            LocalId::new(8),
            "message",
            span(),
            Type::String,
            schema.type_id(20).unwrap(),
            1,
            1,
        ),
    ]
}

fn assert_kind(input: &TypedProgram, expected: TypedLoweringErrorKind) {
    assert!(
        matches!(lower_typed_program_for_preparation(input, &options()), Err(BytecodeLoweringError::Typed { kind, .. }) if kind == expected)
    );
}

#[test]
fn named_fields_evaluate_in_source_order_and_construct_in_declaration_order() {
    let schema = schema();
    let input = program(
        schema.clone(),
        vec![],
        Type::Unit,
        vec![TypedStmt::expression(point(&schema))],
    );
    let raw = prepared(&input);
    let code = &raw.functions[0].instructions;
    assert!(matches!(
        code.as_slice(),
        [
            Instruction::ConstInt { value: 20, .. },
            Instruction::StoreLocal { index: 0, .. },
            Instruction::ConstInt { value: 10, .. },
            Instruction::StoreLocal { index: 1, .. },
            Instruction::LoadLocal { index: 1, .. },
            Instruction::LoadLocal { index: 0, .. },
            Instruction::ConstructStruct { .. },
            Instruction::Pop { .. },
            Instruction::Return { .. }
        ]
    ));
    assert_eq!(
        raw.signatures().unwrap()[0].local_types,
        vec![Type::Int, Type::Int]
    );
    assert_eq!(raw.schema(), Some(&schema));
}

#[test]
fn nested_named_payload_and_field_read_prepare() {
    let schema = schema();
    let read = TypedExpr {
        span: span(),
        ty: Type::Int,
        kind: TypedExprKind::FieldRead {
            value: Box::new(point(&schema)),
            field: 0,
            field_span: span(),
        },
    };
    let input = program(
        schema.clone(),
        vec![],
        Type::Unit,
        vec![
            TypedStmt::expression(read),
            TypedStmt::expression(event(&schema, 2, vec![point(&schema)])),
        ],
    );
    let raw = prepared(&input);
    assert_eq!(raw.functions[0].local_count, 4);
    assert!(raw.functions[0]
        .instructions
        .iter()
        .any(|i| matches!(i, Instruction::ReadField { index: 0, .. })));
}

#[test]
fn match_saves_scrutinee_once_and_last_variant_uses_exclusion_proof() {
    let schema = schema();
    let input = program(
        schema.clone(),
        pair_locals(&schema),
        Type::Unit,
        vec![pair_match(
            &schema,
            vec![TypedStmt::expression(TypedExpr::local(
                span(),
                LocalId::new(3),
                Type::Int,
            ))],
        )],
    );
    let raw = prepared(&input);
    let code = &raw.functions[0].instructions;
    assert_eq!(raw.functions[0].local_count, 3);
    assert_eq!(
        code.iter()
            .filter(|i| matches!(i, Instruction::ConstructEnum { .. }))
            .count(),
        1
    );
    assert_eq!(
        code.iter()
            .filter(|i| matches!(i, Instruction::TestVariant { .. }))
            .count(),
        2
    );
    assert_eq!(
        code.iter()
            .filter(|i| matches!(i, Instruction::DecomposeVariant { .. }))
            .count(),
        3
    );
    let pair = code
        .iter()
        .position(|i| matches!(i, Instruction::DecomposeVariant { variant: 1, .. }))
        .unwrap();
    assert!(matches!(
        code[pair + 1],
        Instruction::StoreLocal { index: 1, .. }
    ));
    assert!(matches!(
        code[pair + 2],
        Instruction::StoreLocal { index: 0, .. }
    ));
}

#[test]
fn wildcard_and_middle_payload_discard_prepare() {
    let schema = schema();
    let local = TypedLocal::pattern(
        LocalId::new(3),
        "code",
        span(),
        Type::Int,
        schema.type_id(20).unwrap(),
        1,
        0,
    );
    let statement = match_stmt(
        event(&schema, 0, vec![]),
        vec![
            arm(1, vec![Some(LocalId::new(3)), None], vec![]),
            wildcard(vec![]),
        ],
    );
    let raw = prepared(&program(schema, vec![local], Type::Unit, vec![statement]));
    let code = &raw.functions[0].instructions;
    assert_eq!(
        code.iter()
            .filter(|i| matches!(i, Instruction::TestVariant { .. }))
            .count(),
        1
    );
    assert_eq!(
        code.iter()
            .filter(|i| matches!(i, Instruction::DecomposeVariant { .. }))
            .count(),
        1
    );
    assert!(code.windows(2).any(|w| matches!(
        w,
        [
            Instruction::DecomposeVariant { .. },
            Instruction::Pop { .. }
        ]
    )));
}

#[test]
fn all_match_arms_return_without_a_false_fallthrough() {
    let schema = schema();
    let statement = match_stmt(
        event(&schema, 0, vec![]),
        vec![
            arm(
                0,
                vec![],
                vec![TypedStmt::return_value(
                    span(),
                    TypedExpr::integer(span(), 1),
                )],
            ),
            wildcard(vec![TypedStmt::return_value(
                span(),
                TypedExpr::integer(span(), 2),
            )]),
        ],
    );
    prepared(&program(schema, vec![], Type::Int, vec![statement]));
}

#[test]
fn match_break_and_continue_target_the_enclosing_loop() {
    let schema = schema();
    let statement = match_stmt(
        event(&schema, 0, vec![]),
        vec![
            arm(0, vec![], vec![TypedStmt::continue_stmt(span())]),
            wildcard(vec![TypedStmt::break_stmt(span())]),
        ],
    );
    let body = vec![TypedStmt::loop_stmt(
        span(),
        TypedExpr::boolean(span(), true),
        TypedBlock::new(span(), vec![statement]),
    )];
    prepared(&program(schema, vec![], Type::Unit, body));
}

#[test]
fn malformed_struct_fields_in_dead_code_are_rejected() {
    let schema = schema();
    for field_index in [1, 9] {
        let mut malformed = point(&schema);
        if let TypedExprKind::StructConstruct { fields, .. } = &mut malformed.kind {
            fields[1].field = field_index;
        }
        let statement = TypedStmt::conditional(
            span(),
            TypedExpr::boolean(span(), false),
            TypedBlock::new(span(), vec![TypedStmt::expression(malformed)]),
            None,
        );
        assert_kind(
            &program(schema.clone(), vec![], Type::Unit, vec![statement]),
            TypedLoweringErrorKind::InvalidAggregate,
        );
    }
}

#[test]
fn foreign_constructor_metadata_is_checked_even_with_a_scalar_annotation() {
    let bound = schema();
    let foreign = schema();
    let mut malformed = point(&foreign);
    malformed.ty = Type::Int;
    let input = program(
        bound,
        vec![],
        Type::Unit,
        vec![TypedStmt::expression(malformed)],
    );
    assert_kind(
        &input,
        TypedLoweringErrorKind::TypeBinding {
            error: TypeBindingError::ForeignSchema,
        },
    );
    assert!(input.validate().is_err());
}

#[test]
fn wrong_field_annotations_and_named_payload_identity_are_rejected() {
    let schema = schema();
    let read = TypedExpr {
        span: span(),
        ty: Type::String,
        kind: TypedExprKind::FieldRead {
            value: Box::new(point(&schema)),
            field: 0,
            field_span: span(),
        },
    };
    assert_kind(
        &program(
            schema.clone(),
            vec![],
            Type::Unit,
            vec![TypedStmt::expression(read)],
        ),
        TypedLoweringErrorKind::AnnotationMismatch,
    );
    let wrong = event(&schema, 2, vec![event(&schema, 0, vec![])]);
    assert_kind(
        &program(
            schema,
            vec![],
            Type::Unit,
            vec![TypedStmt::expression(wrong)],
        ),
        TypedLoweringErrorKind::OperandTypeMismatch,
    );
}

#[test]
fn incomplete_duplicate_and_unreachable_patterns_are_rejected() {
    let schema = schema();
    for arms in [
        vec![arm(0, vec![], vec![])],
        vec![
            arm(0, vec![], vec![]),
            arm(0, vec![], vec![]),
            wildcard(vec![]),
        ],
        vec![wildcard(vec![]), arm(0, vec![], vec![])],
    ] {
        let statement = match_stmt(event(&schema, 0, vec![]), arms);
        assert_kind(
            &program(schema.clone(), vec![], Type::Unit, vec![statement]),
            TypedLoweringErrorKind::InvalidMatch,
        );
    }
}

#[test]
fn pattern_bindings_are_read_only_even_in_dead_code() {
    let schema = schema();
    let body = vec![TypedStmt::conditional(
        span(),
        TypedExpr::boolean(span(), false),
        TypedBlock::new(
            span(),
            vec![TypedStmt::let_binding(
                span(),
                LocalId::new(3),
                TypedExpr::integer(span(), 1),
            )],
        ),
        None,
    )];
    assert_kind(
        &program(
            schema.clone(),
            pair_locals(&schema),
            Type::Unit,
            vec![pair_match(&schema, body)],
        ),
        TypedLoweringErrorKind::ReadOnlyPattern,
    );
}

#[test]
fn pattern_reads_outside_their_own_arm_are_rejected() {
    let schema = schema();
    for outside in [false, true] {
        let mut statement = pair_match(&schema, vec![]);
        let read = TypedStmt::expression(TypedExpr::local(span(), LocalId::new(3), Type::Int));
        let mut body = vec![];
        if outside {
            body.push(read);
        } else if let TypedStmtKind::Match { arms, .. } = &mut statement.kind {
            arms[2].body.statements.push(read);
        }
        body.insert(0, statement);
        assert_kind(
            &program(schema.clone(), pair_locals(&schema), Type::Unit, body),
            TypedLoweringErrorKind::PatternOutsideArm,
        );
    }
}

#[test]
fn payload_provenance_and_binding_reuse_are_rejected() {
    let schema = schema();
    let mut locals = pair_locals(&schema);
    locals[0] = TypedLocal::new(LocalId::new(3), "code", span(), Type::Int);
    assert_kind(
        &program(
            schema.clone(),
            locals,
            Type::Unit,
            vec![pair_match(&schema, vec![])],
        ),
        TypedLoweringErrorKind::InvalidPatternBinding,
    );
    assert_kind(
        &program(
            schema.clone(),
            pair_locals(&schema),
            Type::Unit,
            vec![pair_match(&schema, vec![]), pair_match(&schema, vec![])],
        ),
        TypedLoweringErrorKind::InvalidPatternBinding,
    );
}

#[test]
fn synthetic_struct_and_match_locals_count_toward_type_slot_limits() {
    let schema = schema();
    let input = program(
        schema.clone(),
        vec![],
        Type::Unit,
        vec![TypedStmt::expression(point(&schema))],
    );
    let mut limits = options();
    limits.max_type_slots = 2;
    assert!(matches!(
        lower_typed_program_for_preparation(&input, &limits),
        Err(BytecodeLoweringError::Typed {
            kind: TypedLoweringErrorKind::LimitExceeded {
                kind: TypedLoweringLimitKind::TypeSlots
            },
            ..
        })
    ));
    limits.max_type_slots = 3;
    lower_typed_program_for_preparation(&input, &limits).unwrap();
    let statement = match_stmt(event(&schema, 0, vec![]), vec![wildcard(vec![])]);
    let input = program(schema, vec![], Type::Unit, vec![statement]);
    limits.max_type_slots = 1;
    assert!(matches!(
        lower_typed_program_for_preparation(&input, &limits),
        Err(BytecodeLoweringError::Typed {
            kind: TypedLoweringErrorKind::LimitExceeded {
                kind: TypedLoweringLimitKind::TypeSlots
            },
            ..
        })
    ));
}

#[test]
fn aggregate_metadata_and_pending_growth_obey_explicit_budgets() {
    let schema = schema();
    let input = program(
        schema.clone(),
        vec![],
        Type::Unit,
        vec![TypedStmt::expression(point(&schema))],
    );
    for (work, workspace, pending, expected) in [
        (0, 32_000_000, 1024, TypedLoweringLimitKind::Work),
        (2_000_000, 0, 1024, TypedLoweringLimitKind::WorkspaceBytes),
        (
            2_000_000,
            32_000_000,
            0,
            TypedLoweringLimitKind::PendingNodes,
        ),
    ] {
        let mut limits = options();
        limits.max_work = work;
        limits.max_workspace_bytes = workspace;
        limits.max_pending_nodes = pending;
        assert!(
            matches!(lower_typed_program_for_preparation(&input, &limits), Err(BytecodeLoweringError::Typed { kind: TypedLoweringErrorKind::LimitExceeded { kind }, .. }) if kind == expected)
        );
    }
}

#[test]
fn legacy_lowerer_rejects_aggregate_nodes_and_attached_schema() {
    let schema = schema();
    let input = program(
        schema.clone(),
        vec![],
        Type::Unit,
        vec![TypedStmt::expression(point(&schema))],
    );
    assert_eq!(
        lower_typed_program(&input),
        Err(BytecodeLoweringError::UnsupportedSchema)
    );
    let forged = TypedExpr {
        span: span(),
        ty: Type::Int,
        kind: TypedExprKind::FieldRead {
            value: Box::new(TypedExpr::integer(span(), 1)),
            field: 0,
            field_span: span(),
        },
    };
    let mut input = program(
        schema,
        vec![],
        Type::Unit,
        vec![TypedStmt::expression(forged)],
    );
    input = TypedProgram::new(input.entry, input.modules, input.functions);
    assert!(matches!(
        lower_typed_program(&input),
        Err(BytecodeLoweringError::UnsupportedNamedType { .. })
    ));
}
