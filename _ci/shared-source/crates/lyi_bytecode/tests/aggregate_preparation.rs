use lyi_bytecode::{
    check_legacy_program, prepare_program,
    schema::{
        RawDecl, RawDeclKind, RawField, RawType, RawVariant, Schema, SchemaLimits, SchemaTypeId,
    },
    BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    LegacyProgramError, PreparationError, PreparationErrorKind as Error,
    PreparationLimitKind as Limit, PreparationLimits, Type,
};
use lyi_diagnostics::{SourceId, Span};

const RECORD: u32 = 101;
const WRAPPER: u32 = 207;
const EVENT: u32 = 409;
const OTHER: u32 = 503;

fn span() -> Span {
    Span::new(SourceId::new(31), 40, 55)
}

fn limits() -> PreparationLimits {
    PreparationLimits {
        max_functions: 100,
        max_instructions: 10_000,
        max_type_slots: 10_000,
        max_stack_depth: 1_000,
        max_pending_nodes: 10_000,
        max_input_text_bytes: 100_000,
        max_saved_state_slots: 10_000_000,
        max_workspace_bytes: 100_000_000,
        max_work: 100_000_000,
    }
}

fn schema_limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 100,
        max_fields_per_struct: 100,
        max_variants_per_enum: 1_000,
        max_payloads_per_variant: 100,
        max_total_members: 10_000,
        max_name_bytes: 100,
        max_total_name_bytes: 100_000,
        max_depth: 100,
        max_validation_work: 1_000_000,
    }
}

fn schema() -> Schema {
    let fields = vec![
        RawField {
            name: "label".into(),
            ty: RawType::String,
        },
        RawField {
            name: "number".into(),
            ty: RawType::Int,
        },
    ];
    Schema::validate(
        &[
            RawDecl {
                id: RECORD,
                name: "Record".into(),
                kind: RawDeclKind::Struct(fields.clone()),
            },
            RawDecl {
                id: WRAPPER,
                name: "Wrapper".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "record".into(),
                    ty: RawType::Named(RECORD),
                }]),
            },
            RawDecl {
                id: EVENT,
                name: "Event".into(),
                kind: RawDeclKind::Enum(vec![
                    RawVariant {
                        name: "Idle".into(),
                        payloads: vec![],
                    },
                    RawVariant {
                        name: "Moved".into(),
                        payloads: vec![RawType::Named(RECORD)],
                    },
                    RawVariant {
                        name: "Failed".into(),
                        payloads: vec![RawType::Int, RawType::String],
                    },
                ]),
            },
            RawDecl {
                id: OTHER,
                name: "Other".into(),
                kind: RawDeclKind::Struct(fields),
            },
        ],
        &schema_limits(),
    )
    .unwrap()
}

fn id(schema: &Schema, raw: u32) -> SchemaTypeId {
    schema.type_id(raw).unwrap()
}

fn program(
    schema: Option<Schema>,
    code: Vec<Instruction>,
    result: Type,
    locals: Vec<Type>,
) -> BytecodeProgram {
    let signature = FunctionSignature::new(vec![], result, locals);
    let function = BytecodeFunction::with_arity_and_locals(
        "main",
        span(),
        0,
        signature.local_types.len(),
        code,
    );
    BytecodeProgram::typed(FunctionId::new(0), vec![function], schema, vec![signature])
}

fn int() -> Instruction {
    Instruction::ConstInt {
        value: 7,
        span: span(),
    }
}

fn text() -> Instruction {
    Instruction::ConstString {
        value: "record".into(),
        span: span(),
    }
}

fn boolean() -> Instruction {
    Instruction::ConstBool {
        value: true,
        span: span(),
    }
}

fn ret() -> Instruction {
    Instruction::Return { span: span() }
}

fn ret_value() -> Instruction {
    Instruction::ReturnValue { span: span() }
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

fn jump(target: usize) -> Instruction {
    Instruction::Jump {
        target,
        span: span(),
    }
}

fn branch(target: usize) -> Instruction {
    Instruction::JumpIfFalse {
        target,
        span: span(),
    }
}

fn construct(schema: &Schema, raw: u32) -> Instruction {
    Instruction::ConstructStruct {
        ty: id(schema, raw),
        span: span(),
    }
}

fn construct_variant(schema: &Schema, variant: usize) -> Instruction {
    Instruction::ConstructEnum {
        ty: id(schema, EVENT),
        variant,
        span: span(),
    }
}

fn test(schema: &Schema, variant: usize) -> Instruction {
    Instruction::TestVariant {
        ty: id(schema, EVENT),
        variant,
        span: span(),
    }
}

fn decompose(schema: &Schema, variant: usize) -> Instruction {
    Instruction::DecomposeVariant {
        ty: id(schema, EVENT),
        variant,
        span: span(),
    }
}

fn field(schema: &Schema, raw: u32, index: usize) -> Instruction {
    Instruction::ReadField {
        ty: id(schema, raw),
        index,
        span: span(),
    }
}

fn error(program: BytecodeProgram) -> PreparationError {
    prepare_program(program, &limits()).unwrap_err()
}

fn assert_error(program: BytecodeProgram, expected: Error, pc: usize) {
    let actual = error(program);
    assert_eq!(actual.kind, expected);
    assert_eq!(actual.function, Some(FunctionId::new(0)));
    assert_eq!(actual.instruction, Some(pc));
    assert_eq!(actual.span, Some(span()));
}

fn matched_program(schema: &Schema) -> BytecodeProgram {
    program(
        Some(schema.clone()),
        vec![
            construct_variant(schema, 0), // 0: constructor tags are deliberately conservative
            store(0),
            load(0),
            test(schema, 0),
            branch(9),
            load(0),
            decompose(schema, 0),
            int(),
            ret_value(),
            load(0), // 9: Idle excluded
            test(schema, 1),
            branch(16),
            load(0),
            decompose(schema, 1),
            field(schema, RECORD, 1),
            ret_value(),
            load(0), // 16: only Failed remains
            decompose(schema, 2),
            Instruction::Pop { span: span() },
            ret_value(),
        ],
        Type::Int,
        vec![Type::Named(id(schema, EVENT))],
    )
}

#[test]
fn constructs_ordered_members_and_resolves_nested_named_fields() {
    let schema = schema();
    let input = program(
        Some(schema.clone()),
        vec![
            text(),
            int(),
            construct(&schema, RECORD),
            construct(&schema, WRAPPER),
            field(&schema, WRAPPER, 0),
            field(&schema, RECORD, 1),
            ret_value(),
        ],
        Type::Int,
        vec![],
    );
    prepare_program(input, &limits()).unwrap();
    prepare_program(
        program(
            Some(schema.clone()),
            vec![int(), text(), construct_variant(&schema, 2), ret_value()],
            Type::Named(id(&schema, EVENT)),
            vec![],
        ),
        &limits(),
    )
    .unwrap();
}

#[test]
fn branch_predicates_prove_payload_types_and_last_variant_by_exclusion() {
    let schema = schema();
    let raw = matched_program(&schema);
    let unrelated = raw.clone();
    let proof = prepare_program(raw, &limits()).unwrap();
    assert_eq!(proof.program(), &unrelated);
    assert_eq!(proof.program().schema(), Some(&schema));
    assert_eq!(proof.usage(), proof.clone().usage());
}

#[test]
fn metadata_rejects_wrong_kinds_indices_and_foreign_identity_even_when_unreachable() {
    let schema = schema();
    let foreign = self::schema();
    let cases = [
        (
            Instruction::ConstructStruct {
                ty: id(&schema, EVENT),
                span: span(),
            },
            Error::InvalidAggregateKind,
        ),
        (
            Instruction::ReadField {
                ty: id(&schema, EVENT),
                index: 0,
                span: span(),
            },
            Error::InvalidAggregateKind,
        ),
        (
            Instruction::ReadField {
                ty: id(&schema, RECORD),
                index: 2,
                span: span(),
            },
            Error::InvalidField,
        ),
        (
            Instruction::ConstructEnum {
                ty: id(&schema, RECORD),
                variant: 0,
                span: span(),
            },
            Error::InvalidAggregateKind,
        ),
        (
            Instruction::ConstructEnum {
                ty: id(&schema, EVENT),
                variant: 3,
                span: span(),
            },
            Error::InvalidVariant,
        ),
        (
            Instruction::TestVariant {
                ty: id(&schema, RECORD),
                variant: 0,
                span: span(),
            },
            Error::InvalidAggregateKind,
        ),
        (
            Instruction::TestVariant {
                ty: id(&schema, EVENT),
                variant: 3,
                span: span(),
            },
            Error::InvalidVariant,
        ),
        (
            Instruction::DecomposeVariant {
                ty: id(&schema, RECORD),
                variant: 0,
                span: span(),
            },
            Error::InvalidAggregateKind,
        ),
        (
            Instruction::DecomposeVariant {
                ty: id(&schema, EVENT),
                variant: 3,
                span: span(),
            },
            Error::InvalidVariant,
        ),
        (
            Instruction::ConstructStruct {
                ty: id(&foreign, RECORD),
                span: span(),
            },
            Error::ForeignSchema,
        ),
    ];
    for (instruction, expected) in cases {
        assert_error(
            program(
                Some(schema.clone()),
                vec![ret(), instruction],
                Type::Unit,
                vec![],
            ),
            expected,
            1,
        );
    }
    assert_error(
        program(
            None,
            vec![construct(&schema, RECORD), ret()],
            Type::Unit,
            vec![],
        ),
        Error::MissingSchema,
        0,
    );
}

#[test]
fn aggregate_operands_require_exact_types_and_declared_member_order() {
    let schema = schema();
    let cases = [
        (
            vec![int(), text(), construct(&schema, RECORD), ret()],
            Error::OperandTypeMismatch,
            2,
        ),
        (
            vec![construct(&schema, RECORD), ret()],
            Error::StackUnderflow,
            0,
        ),
        (
            vec![
                text(),
                int(),
                construct(&schema, OTHER),
                construct(&schema, WRAPPER),
                ret(),
            ],
            Error::OperandTypeMismatch,
            3,
        ),
        (
            vec![
                text(),
                int(),
                construct(&schema, OTHER),
                field(&schema, RECORD, 0),
                ret(),
            ],
            Error::OperandTypeMismatch,
            3,
        ),
        (
            vec![text(), int(), construct_variant(&schema, 2), ret()],
            Error::OperandTypeMismatch,
            2,
        ),
        (
            vec![int(), test(&schema, 0), ret()],
            Error::OperandTypeMismatch,
            1,
        ),
    ];
    for (code, expected, pc) in cases {
        assert_error(
            program(Some(schema.clone()), code, Type::Unit, vec![]),
            expected,
            pc,
        );
    }
}

#[test]
fn decomposition_requires_live_local_singleton_proof() {
    let schema = schema();
    let enum_local = vec![Type::Named(id(&schema, EVENT))];
    assert_error(
        program(
            Some(schema.clone()),
            vec![construct_variant(&schema, 0), decompose(&schema, 0), ret()],
            Type::Unit,
            vec![],
        ),
        Error::UnprovenVariant,
        1,
    );
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                decompose(&schema, 0),
                ret(),
            ],
            Type::Unit,
            enum_local,
        ),
        Error::UnprovenVariant,
        3,
    );
    let mut wrong = matched_program(&schema);
    wrong.functions[0].instructions[6] = decompose(&schema, 1);
    assert_error(wrong, Error::UnprovenVariant, 6);
}

#[test]
fn overwriting_a_local_invalidates_surviving_predicates_and_loaded_aliases() {
    let schema = schema();
    let enum_local = vec![Type::Named(id(&schema, EVENT))];
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                test(&schema, 0),
                construct_variant(&schema, 0),
                store(0),
                branch(10),
                load(0),
                decompose(&schema, 0),
                ret(),
                ret(),
            ],
            Type::Unit,
            enum_local.clone(),
        ),
        Error::UnprovenVariant,
        8,
    );
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                test(&schema, 0),
                branch(10),
                load(0),
                construct_variant(&schema, 0),
                store(0),
                decompose(&schema, 0),
                ret(),
                ret(),
            ],
            Type::Unit,
            enum_local,
        ),
        Error::UnprovenVariant,
        8,
    );
}

#[test]
fn merging_tag_sets_weakens_prior_proofs_and_requeues_consumers() {
    let schema = schema();
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                test(&schema, 0),
                branch(6),
                jump(7),
                jump(7),
                load(0),
                decompose(&schema, 0),
                ret(),
            ],
            Type::Unit,
            vec![Type::Named(id(&schema, EVENT))],
        ),
        Error::UnprovenVariant,
        8,
    );
}

#[test]
fn merging_different_bool_predicates_drops_the_fact_and_requeues() {
    let schema = schema();
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                construct_variant(&schema, 0),
                store(1),
                boolean(),
                branch(9),
                load(0),
                test(&schema, 0),
                jump(11),
                load(1),
                test(&schema, 0),
                branch(15),
                load(0),
                decompose(&schema, 0),
                ret(),
                ret(),
            ],
            Type::Unit,
            vec![
                Type::Named(id(&schema, EVENT)),
                Type::Named(id(&schema, EVENT)),
            ],
        ),
        Error::UnprovenVariant,
        13,
    );
}

#[test]
fn storing_a_bool_conservatively_drops_its_variant_predicate() {
    let schema = schema();
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                test(&schema, 0),
                store(1),
                load(1),
                branch(10),
                load(0),
                decompose(&schema, 0),
                ret(),
                ret(),
            ],
            Type::Unit,
            vec![Type::Named(id(&schema, EVENT)), Type::Bool],
        ),
        Error::UnprovenVariant,
        8,
    );
}

#[test]
fn tag_branch_merges_preserve_definite_local_initialization_intersection() {
    let schema = schema();
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                test(&schema, 0),
                branch(8),
                int(),
                store(1),
                jump(9),
                jump(9),
                load(1),
                Instruction::Pop { span: span() },
                ret(),
            ],
            Type::Unit,
            vec![Type::Named(id(&schema, EVENT)), Type::Int],
        ),
        Error::UninitializedLocal,
        9,
    );
}

#[test]
fn loop_backedges_that_widen_tags_recheck_decomposition() {
    let schema = schema();
    assert_error(
        program(
            Some(schema.clone()),
            vec![
                construct_variant(&schema, 0),
                store(0),
                load(0),
                test(&schema, 0),
                branch(12),
                load(0),
                decompose(&schema, 0),
                boolean(),
                branch(12),
                construct_variant(&schema, 0),
                store(0),
                jump(5),
                ret(),
            ],
            Type::Unit,
            vec![Type::Named(id(&schema, EVENT))],
        ),
        Error::UnprovenVariant,
        6,
    );
}

#[test]
fn aggregate_preparation_has_exact_cumulative_budget_boundaries() {
    let schema = schema();
    let raw = matched_program(&schema);
    let usage = prepare_program(raw.clone(), &limits()).unwrap().usage();
    for (kind, exact) in [
        (Limit::Work, usage.work),
        (Limit::WorkspaceBytes, usage.workspace_bytes),
        (Limit::SavedStateSlots, usage.saved_state_slots),
    ] {
        let mut policy = limits();
        match kind {
            Limit::Work => policy.max_work = exact,
            Limit::WorkspaceBytes => policy.max_workspace_bytes = exact,
            Limit::SavedStateSlots => policy.max_saved_state_slots = exact,
            _ => unreachable!(),
        }
        prepare_program(raw.clone(), &policy).unwrap();
        match kind {
            Limit::Work => policy.max_work -= 1,
            Limit::WorkspaceBytes => policy.max_workspace_bytes -= 1,
            Limit::SavedStateSlots => policy.max_saved_state_slots -= 1,
            _ => unreachable!(),
        }
        assert_eq!(
            prepare_program(raw.clone(), &policy).unwrap_err().kind,
            Error::LimitExceeded { kind }
        );
    }
    let raw = program(
        Some(schema.clone()),
        vec![
            text(),
            int(),
            construct(&schema, RECORD),
            field(&schema, RECORD, 1),
            ret_value(),
        ],
        Type::Int,
        vec![],
    );
    let mut policy = limits();
    policy.max_type_slots = 6; // result + (owner, two fields) + (owner, field)
    prepare_program(raw.clone(), &policy).unwrap();
    policy.max_type_slots = 5;
    assert_eq!(
        prepare_program(raw, &policy).unwrap_err().kind,
        Error::LimitExceeded {
            kind: Limit::TypeSlots
        }
    );
}

#[test]
fn variant_bitsets_are_metered_independently_of_type_slots() {
    let usage = |variants: usize| {
        let schema = Schema::validate(
            &[RawDecl {
                id: EVENT,
                name: "Event".into(),
                kind: RawDeclKind::Enum(
                    (0..variants)
                        .map(|index| RawVariant {
                            name: format!("Variant{index}"),
                            payloads: vec![],
                        })
                        .collect(),
                ),
            }],
            &schema_limits(),
        )
        .unwrap();
        let raw = program(
            Some(schema.clone()),
            vec![construct_variant(&schema, 0), store(0), ret()],
            Type::Unit,
            vec![Type::Named(id(&schema, EVENT))],
        );
        let mut policy = limits();
        policy.max_type_slots = 3;
        prepare_program(raw, &policy).unwrap().usage()
    };
    let small = usage(8);
    let large = usage(128);
    assert!(large.work > small.work);
    assert!(large.workspace_bytes > small.workspace_bytes);
    assert!(large.saved_state_slots > small.saved_state_slots);
}

#[test]
fn legacy_gate_rejects_every_aggregate_operation_without_schema_metadata() {
    let schema = schema();
    for instruction in [
        construct(&schema, RECORD),
        construct_variant(&schema, 0),
        field(&schema, RECORD, 0),
        test(&schema, 0),
        decompose(&schema, 0),
    ] {
        assert_eq!(instruction.span(), span());
        let typed = program(None, vec![instruction], Type::Unit, vec![]);
        let legacy = BytecodeProgram::new(FunctionId::new(0), typed.functions);
        legacy.validate().unwrap();
        assert_eq!(
            check_legacy_program(&legacy),
            Err(LegacyProgramError::UnsupportedInstruction {
                function: FunctionId::new(0),
                instruction: 0,
            })
        );
    }
}
