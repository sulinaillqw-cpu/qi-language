use lyi_bytecode::{
    lower_typed_program_for_preparation, prepare_program, Instruction, PreparationErrorKind,
    PreparationLimits, TypedLoweringOptions,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::{
    schema::*, BinaryOperator, FunctionId, ModuleId, ParameterId, Type, TypedExpr, TypedExprKind,
    TypedFunction, TypedModule, TypedParameter, TypedProgram, TypedStmt,
};

fn span() -> Span {
    Span::new(SourceId::new(381), 2, 20)
}
fn options() -> TypedLoweringOptions {
    TypedLoweringOptions {
        max_functions: 100,
        max_instructions: 10000,
        max_type_slots: 1000,
        max_text_bytes: 10000,
        max_pending_nodes: 10000,
        max_workspace_bytes: 10_000_000,
        max_work: 10_000_000,
    }
}
fn limits() -> PreparationLimits {
    PreparationLimits {
        max_functions: 100,
        max_instructions: 10000,
        max_type_slots: 1000,
        max_stack_depth: 1000,
        max_pending_nodes: 10000,
        max_input_text_bytes: 10000,
        max_saved_state_slots: 1_000_000,
        max_workspace_bytes: 10_000_000,
        max_work: 10_000_000,
    }
}
fn input() -> TypedProgram {
    let schema = Schema::validate(
        &[RawDecl {
            id: 30,
            name: "Callback".into(),
            kind: RawDeclKind::Function {
                parameters: vec![RawType::Int],
                return_type: Some(RawType::Int),
            },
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
    )
    .unwrap();
    let callable = schema.type_id(30).unwrap();
    let module = ModuleId::new(10);
    let closure = TypedExpr {
        span: span(),
        ty: Type::Function(callable.clone()),
        kind: TypedExprKind::Closure {
            ty: callable,
            target: FunctionId::new(42),
            captures: vec![TypedExpr::integer(span(), 10)],
        },
    };
    let indirect = TypedExpr {
        span: span(),
        ty: Type::Int,
        kind: TypedExprKind::CallIndirect {
            callee: Box::new(closure),
            arguments: vec![TypedExpr::integer(span(), 32)],
        },
    };
    TypedProgram::with_schema(
        FunctionId::new(7),
        vec![TypedModule::new(
            module,
            "main",
            "main.qi",
            vec![FunctionId::new(7), FunctionId::new(42)],
            None,
        )],
        vec![
            TypedFunction::new(
                FunctionId::new(7),
                module,
                "main",
                span(),
                vec![],
                Type::Int,
                vec![TypedStmt::return_value(span(), indirect)],
            ),
            TypedFunction::new(
                FunctionId::new(42),
                module,
                "capture_add",
                span(),
                vec![
                    TypedParameter::new(ParameterId::new(100), "captured", span(), Type::Int),
                    TypedParameter::new(ParameterId::new(101), "argument", span(), Type::Int),
                ],
                Type::Int,
                vec![TypedStmt::return_value(
                    span(),
                    TypedExpr::binary(
                        span(),
                        BinaryOperator::Add,
                        TypedExpr::parameter(span(), ParameterId::new(100), Type::Int),
                        TypedExpr::parameter(span(), ParameterId::new(101), Type::Int),
                    ),
                )],
            ),
        ],
        schema,
    )
}

#[test]
fn closure_lowering_remaps_target_and_evaluates_callee_before_arguments() {
    let program = input();
    program.validate().unwrap();
    let raw = lower_typed_program_for_preparation(&program, &options()).unwrap();
    let code = &raw.functions[0].instructions;
    assert!(matches!(code[0], Instruction::ConstInt { value: 10, .. }));
    assert!(
        matches!(code[1], Instruction::MakeClosure { target, capture_count: 1, .. } if target.raw() == 1)
    );
    assert!(matches!(code[2], Instruction::ConstInt { value: 32, .. }));
    assert!(matches!(code[3], Instruction::CallIndirect { argc: 1, .. }));
    prepare_program(raw, &limits()).unwrap();
}

#[test]
fn verifier_checks_capture_types_indirect_arity_and_dead_target_metadata() {
    let program = input();
    let raw = lower_typed_program_for_preparation(&program, &options()).unwrap();
    let mut wrong_capture = raw.clone();
    wrong_capture.functions[0].instructions[0] = Instruction::ConstBool {
        value: true,
        span: span(),
    };
    assert_eq!(
        prepare_program(wrong_capture, &limits()).unwrap_err().kind,
        PreparationErrorKind::OperandTypeMismatch
    );
    let mut wrong_arity = raw.clone();
    if let Instruction::CallIndirect { argc, .. } = &mut wrong_arity.functions[0].instructions[3] {
        *argc = 2;
    }
    assert_eq!(
        prepare_program(wrong_arity, &limits()).unwrap_err().kind,
        PreparationErrorKind::InvalidCallArity
    );
    let mut dead_target = raw;
    dead_target.functions[0]
        .instructions
        .push(Instruction::MakeClosure {
            ty: program.schema().unwrap().type_id(30).unwrap(),
            target: lyi_bytecode::FunctionId::new(900),
            capture_count: 0,
            span: span(),
        });
    assert_eq!(
        prepare_program(dead_target, &limits()).unwrap_err().kind,
        PreparationErrorKind::InvalidCallTarget
    );
}
