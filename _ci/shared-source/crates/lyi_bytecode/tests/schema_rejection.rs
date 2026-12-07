use lyi_bytecode::{lower_typed_program, BytecodeLoweringError, Instruction};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::schema::{RawDecl, RawDeclKind, Schema, SchemaLimits};
use lyi_hir::{
    BinaryOperator, Builtin, CallTarget, FunctionId, LocalId, ModuleId, ParameterId, Type,
    TypedBlock, TypedExpr, TypedExprKind, TypedFunction, TypedLocal, TypedModule, TypedParameter,
    TypedProgram, UnaryOperator,
};

fn span(offset: u32) -> Span {
    Span::empty(SourceId::new(0), offset)
}

// Synthetic fixture limits, not a production or default profile.
fn schema(declarations: &[RawDecl]) -> Schema {
    Schema::validate(
        declarations,
        &SchemaLimits {
            max_declarations: 2,
            max_fields_per_struct: 2,
            max_variants_per_enum: 2,
            max_payloads_per_variant: 2,
            max_total_members: 4,
            max_name_bytes: 32,
            max_total_name_bytes: 64,
            max_depth: 2,
            max_validation_work: 1_000,
        },
    )
    .expect("synthetic schema validates")
}

fn named_type() -> Type {
    let schema = schema(&[RawDecl {
        id: 7,
        name: "Record".to_owned(),
        kind: RawDeclKind::Struct(Vec::new()),
    }]);
    Type::Named(schema.type_id(7).expect("fixture declaration exists"))
}

fn function(id: u32, body: Vec<lyi_hir::TypedStmt>) -> TypedFunction {
    TypedFunction::new(
        FunctionId::new(id),
        ModuleId::new(0),
        if id == 0 { "main" } else { "helper" },
        span(10 + id),
        Vec::new(),
        Type::Unit,
        body,
    )
}

fn program(functions: Vec<TypedFunction>) -> TypedProgram {
    let module = TypedModule::new(
        ModuleId::new(0),
        "main",
        "src/main.lyi",
        functions.iter().map(|function| function.id).collect(),
        None,
    );
    TypedProgram::new(FunctionId::new(0), vec![module], functions)
}

fn with_helper(helper: TypedFunction) -> TypedProgram {
    program(vec![function(0, Vec::new()), helper])
}

fn named_expression(offset: u32) -> TypedExpr {
    // The literal kind is still Int: lowering by kind must not erase Named.
    TypedExpr {
        span: span(offset),
        ty: named_type(),
        kind: TypedExprKind::Int(1),
    }
}

fn assert_named_rejected(program: &TypedProgram, expected_span: Span) {
    let error = lower_typed_program(program).expect_err("Named must not reach legacy bytecode");
    assert_eq!(
        error,
        BytecodeLoweringError::UnsupportedNamedType {
            function: FunctionId::new(1),
            span: expected_span,
        }
    );
    assert!(error.to_string().contains("named type in function 1"));
}

#[test]
fn attached_empty_schema_is_rejected_before_structural_validation() {
    let program =
        TypedProgram::with_schema(FunctionId::new(99), Vec::new(), Vec::new(), schema(&[]));
    assert_eq!(
        lower_typed_program(&program),
        Err(BytecodeLoweringError::UnsupportedSchema)
    );
    assert!(BytecodeLoweringError::UnsupportedSchema
        .to_string()
        .contains("attached schema"));
}

#[test]
fn attached_schema_is_rejected_even_when_no_annotation_uses_it() {
    let program = program(vec![function(0, Vec::new())]);
    let attached = schema(&[RawDecl {
        id: 7,
        name: "Unused".to_owned(),
        kind: RawDeclKind::Struct(Vec::new()),
    }]);
    let program =
        TypedProgram::with_schema(program.entry, program.modules, program.functions, attached);
    assert_eq!(
        lower_typed_program(&program),
        Err(BytecodeLoweringError::UnsupportedSchema)
    );
}

#[test]
fn unused_named_parameter_in_uncalled_function_is_rejected() {
    let mut helper = function(1, Vec::new());
    helper.parameters.push(TypedParameter::new(
        ParameterId::new(0),
        "unused",
        span(20),
        named_type(),
    ));
    assert_named_rejected(&with_helper(helper), span(20));
}

#[test]
fn unused_named_return_type_in_uncalled_function_is_rejected() {
    let mut helper = function(1, Vec::new());
    helper.return_type = named_type();
    let expected_span = helper.span;
    assert_named_rejected(&with_helper(helper), expected_span);
}

#[test]
fn unused_named_local_in_uncalled_function_is_rejected() {
    let mut helper = function(1, Vec::new());
    helper.locals.push(TypedLocal::new(
        LocalId::new(0),
        "unused",
        span(21),
        named_type(),
    ));
    assert_named_rejected(&with_helper(helper), span(21));
}

#[test]
fn every_expression_kind_checks_its_own_annotation_before_lowering() {
    let expressions = vec![
        TypedExpr::string(span(30), "text"),
        TypedExpr::boolean(span(30), true),
        TypedExpr::integer(span(30), 1),
        TypedExpr::parameter(span(30), ParameterId::new(0), Type::Int),
        TypedExpr::local(span(30), LocalId::new(0), Type::Int),
        TypedExpr::call(span(30), CallTarget::Builtin(Builtin::Println), Vec::new()),
        TypedExpr::unary(
            span(30),
            UnaryOperator::Negate,
            TypedExpr::integer(span(31), 1),
        ),
        TypedExpr::binary(
            span(30),
            BinaryOperator::Add,
            TypedExpr::integer(span(31), 1),
            TypedExpr::integer(span(32), 2),
        ),
        TypedExpr::try_unwrap(span(30), TypedExpr::integer(span(31), 1)),
    ];
    for mut expression in expressions {
        expression.ty = named_type();
        let helper = function(1, vec![lyi_hir::TypedStmt::expression(expression)]);
        assert_named_rejected(&with_helper(helper), span(30));
    }
}

#[test]
fn nested_call_arguments_unary_binary_and_try_annotations_are_rejected() {
    let expressions = vec![
        TypedExpr::call(
            span(39),
            CallTarget::Builtin(Builtin::Println),
            vec![named_expression(40), TypedExpr::integer(span(41), 2)],
        ),
        TypedExpr::call(
            span(39),
            CallTarget::Builtin(Builtin::Println),
            vec![TypedExpr::integer(span(41), 2), named_expression(40)],
        ),
        TypedExpr::unary(span(39), UnaryOperator::Negate, named_expression(40)),
        TypedExpr::binary(
            span(39),
            BinaryOperator::Add,
            named_expression(40),
            TypedExpr::integer(span(41), 2),
        ),
        TypedExpr::binary(
            span(39),
            BinaryOperator::Add,
            TypedExpr::integer(span(41), 2),
            named_expression(40),
        ),
        TypedExpr::try_unwrap(span(39), named_expression(40)),
    ];
    for expression in expressions {
        let helper = function(1, vec![lyi_hir::TypedStmt::expression(expression)]);
        assert_named_rejected(&with_helper(helper), span(40));
    }
}

#[test]
fn every_statement_expression_and_nested_block_is_checked() {
    use lyi_hir::TypedStmt;
    let empty = || TypedBlock::new(span(49), Vec::new());
    let named_block =
        || TypedBlock::new(span(49), vec![TypedStmt::expression(named_expression(50))]);
    let statements = vec![
        TypedStmt::expression(named_expression(50)),
        TypedStmt::return_value(span(49), named_expression(50)),
        TypedStmt::let_binding(span(49), LocalId::new(0), named_expression(50)),
        TypedStmt::conditional(span(49), named_expression(50), empty(), None),
        TypedStmt::conditional(
            span(49),
            TypedExpr::boolean(span(49), false),
            named_block(),
            None,
        ),
        TypedStmt::conditional(
            span(49),
            TypedExpr::boolean(span(49), true),
            empty(),
            Some(named_block()),
        ),
        TypedStmt::loop_stmt(span(49), named_expression(50), empty()),
        TypedStmt::loop_stmt(span(49), TypedExpr::boolean(span(49), false), named_block()),
    ];
    for statement in statements {
        let helper = function(1, vec![statement]);
        assert_named_rejected(&with_helper(helper), span(50));
    }
}

#[test]
fn nested_annotation_after_return_is_still_rejected() {
    use lyi_hir::TypedStmt;
    let helper = function(
        1,
        vec![
            TypedStmt::return_value(
                span(59),
                TypedExpr::call(
                    span(59),
                    CallTarget::Builtin(Builtin::Println),
                    vec![TypedExpr::string(span(59), "done")],
                ),
            ),
            TypedStmt::loop_stmt(
                span(59),
                TypedExpr::boolean(span(59), false),
                TypedBlock::new(
                    span(59),
                    vec![TypedStmt::expression(TypedExpr::unary(
                        span(59),
                        UnaryOperator::Negate,
                        named_expression(60),
                    ))],
                ),
            ),
        ],
    );
    assert_named_rejected(&with_helper(helper), span(60));
}

#[test]
fn structural_validation_errors_keep_precedence_without_a_schema() {
    let mut program = with_helper(function(1, Vec::new()));
    program.functions[1].return_type = named_type();
    program.functions[1].module = ModuleId::new(99);
    let expected = program.validate().expect_err("invalid module ownership");
    assert_eq!(
        lower_typed_program(&program),
        Err(BytecodeLoweringError::InvalidTypedProgram { error: expected })
    );
}

#[test]
fn old_scalar_signatures_locals_and_instructions_are_preserved() {
    use lyi_hir::TypedStmt;
    let mut functions = vec![function(
        0,
        vec![TypedStmt::expression(TypedExpr::call(
            span(70),
            CallTarget::Builtin(Builtin::Println),
            vec![TypedExpr::string(span(71), "unchanged")],
        ))],
    )];
    for (index, ty) in [
        Type::String,
        Type::Bool,
        Type::Int,
        Type::OptionInt,
        Type::ResultInt,
    ]
    .into_iter()
    .enumerate()
    {
        let id = index as u32 + 1;
        functions.push(TypedFunction::with_locals(
            FunctionId::new(id),
            ModuleId::new(0),
            format!("scalar{id}"),
            span(80),
            vec![TypedParameter::new(
                ParameterId::new(0),
                "value",
                span(81),
                ty.clone(),
            )],
            vec![TypedLocal::new(
                LocalId::new(0),
                "unused",
                span(82),
                ty.clone(),
            )],
            ty.clone(),
            vec![TypedStmt::return_value(
                span(83),
                TypedExpr::parameter(span(84), ParameterId::new(0), ty),
            )],
        ));
    }
    let bytecode = lower_typed_program(&program(functions)).expect("old scalar HIR still lowers");
    assert!(bytecode.validate().is_ok());
    assert_eq!(bytecode.functions.len(), 6);
    assert_eq!(
        bytecode.functions[0].instructions,
        vec![
            Instruction::ConstString {
                value: "unchanged".to_owned(),
                span: span(71)
            },
            Instruction::Println { span: span(70) },
            Instruction::Return { span: span(10) },
        ]
    );
    for function in &bytecode.functions[1..] {
        assert_eq!(function.arity, 1);
        assert_eq!(function.local_count, 1);
        assert_eq!(
            function.instructions,
            vec![
                Instruction::LoadParam {
                    index: 0,
                    span: span(84)
                },
                Instruction::ReturnValue { span: span(83) },
            ]
        );
    }
}
