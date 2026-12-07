use std::collections::{BTreeSet, HashSet};

use lyi_diagnostics::SourceId;
use lyi_hir::{
    schema::{RawDecl, RawDeclKind, Schema, SchemaLimits},
    BinaryOperator, Builtin, CallTarget, FunctionId, LocalId, ModuleId, ParameterId, Span,
    StdlibFunction, Type, TypeBindingError, TypeBindingLimitKind, TypeBindingLimits, TypedBlock,
    TypedExpr, TypedExprKind, TypedFunction, TypedLocal, TypedModule, TypedParameter, TypedProgram,
    TypedProgramValidationError, TypedStmt, UnaryOperator,
};

fn span(start: u32) -> Span {
    Span::new(SourceId::new(0), start, start + 1)
}

fn schema() -> Schema {
    Schema::validate(
        &[RawDecl {
            id: 42,
            name: "Record".into(),
            kind: RawDeclKind::Struct(vec![]),
        }],
        &SchemaLimits {
            max_declarations: 8,
            max_fields_per_struct: 8,
            max_variants_per_enum: 8,
            max_payloads_per_variant: 8,
            max_total_members: 32,
            max_name_bytes: 32,
            max_total_name_bytes: 256,
            max_depth: 8,
            max_validation_work: 10_000,
        },
    )
    .unwrap()
}

fn named(schema: &Schema) -> Type {
    Type::Named(schema.type_id(42).unwrap())
}

fn function(body: Vec<TypedStmt>) -> TypedFunction {
    TypedFunction::new(
        FunctionId::new(10),
        ModuleId::new(7),
        "main",
        span(1),
        vec![],
        Type::Unit,
        body,
    )
}

fn program(functions: Vec<TypedFunction>, schema: Option<Schema>) -> TypedProgram {
    let entry = functions[0].id;
    let module = TypedModule::new(
        ModuleId::new(7),
        "main",
        "src/main.lyi",
        functions.iter().map(|function| function.id).collect(),
        None,
    );
    match schema {
        Some(schema) => TypedProgram::with_schema(entry, vec![module], functions, schema),
        None => TypedProgram::new(entry, vec![module], functions),
    }
}

// These artificial annotations test ownership validation, not expression-kind
// correctness or the existence of constructors/runtime values for Named types.
fn annotated(ty: Type) -> TypedExpr {
    TypedExpr {
        span: span(90),
        ty,
        kind: TypedExprKind::Int(1),
    }
}

fn assert_binding(program: &TypedProgram, error: TypeBindingError, location: Span) {
    assert_eq!(
        program.validate(),
        Err(TypedProgramValidationError::TypeBinding {
            function: FunctionId::new(10),
            span: location,
            error,
        })
    );
}

#[test]
fn legacy_constructor_and_scalar_names_remain_available() {
    let program = program(vec![function(vec![])], None);
    assert!(program.schema().is_none());
    assert_eq!(program.validate(), Ok(()));
    for (ty, name) in [
        (Type::Unit, "Unit"),
        (Type::String, "String"),
        (Type::Bool, "Bool"),
        (Type::Int, "Int"),
        (Type::OptionInt, "OptionInt"),
        (Type::ResultInt, "ResultInt"),
    ] {
        assert_eq!(ty.name(), name);
        assert_eq!(ty.to_string(), name);
        assert_eq!(program.type_name(&ty), Ok(name));
    }
}

#[test]
fn scalar_order_and_hash_surface_are_preserved() {
    let types = vec![
        Type::Unit,
        Type::String,
        Type::Bool,
        Type::Int,
        Type::OptionInt,
        Type::ResultInt,
    ];
    let ordered: BTreeSet<_> = types.iter().cloned().collect();
    assert_eq!(ordered.into_iter().collect::<Vec<_>>(), types);
    assert_eq!(types.iter().cloned().collect::<HashSet<_>>().len(), 6);
}

#[test]
fn schema_equality_uses_instance_identity() {
    let first = schema();
    assert_eq!(first, first.clone());
    assert_ne!(first, schema());
}

#[test]
fn retained_ids_keep_identity_after_all_schema_handles_are_dropped() {
    let id = {
        let owner = schema();
        let shared_owner = owner.clone();
        let id = owner.type_id(42).unwrap();
        drop(owner);
        drop(shared_owner);
        id
    };
    let copy = id.clone();
    assert_eq!(id, copy);
    assert_eq!(id.cmp(&copy), std::cmp::Ordering::Equal);
    assert_eq!(
        vec![id.clone(), copy.clone()]
            .into_iter()
            .collect::<HashSet<_>>()
            .len(),
        1
    );
    assert_eq!(vec![id, copy].into_iter().collect::<BTreeSet<_>>().len(), 1);
}

#[test]
fn borrowed_type_classification_and_scalar_checks_remain_const() {
    static INT: Type = Type::Int;
    const NAME: &str = INT.name();
    const ACCEPTED: bool = Builtin::Print.accepts_argument_type(&INT);
    const PRELUDE_ACCEPTED: bool = StdlibFunction::StringConcat.accepts_argument_type(&INT);
    assert_eq!(NAME, "Int");
    assert!(ACCEPTED);
    assert!(!PRELUDE_ACCEPTED);
}

#[test]
fn named_eq_order_and_hash_preserve_nominal_identity() {
    let first = schema();
    let same = named(&first.clone());
    let other = named(&schema());
    let ty = named(&first);
    assert_eq!(ty, same);
    assert_ne!(ty, other);
    assert_eq!(ty.cmp(&same), std::cmp::Ordering::Equal);
    assert_ne!(ty.cmp(&other), std::cmp::Ordering::Equal);
    assert_eq!(
        vec![ty.clone(), same.clone()]
            .into_iter()
            .collect::<HashSet<_>>()
            .len(),
        1
    );
    assert_eq!(
        vec![ty.clone(), same, other.clone()]
            .into_iter()
            .collect::<HashSet<_>>()
            .len(),
        2
    );
    assert_eq!(
        vec![ty, other].into_iter().collect::<BTreeSet<_>>().len(),
        2
    );
}

#[test]
fn real_names_require_the_bound_schema() {
    let owner = schema();
    let ty = named(&owner);
    let valid = program(vec![function(vec![])], Some(owner.clone()));
    assert_eq!(ty.name(), "Named");
    assert_eq!(ty.to_string(), "Named");
    assert_eq!(valid.type_name(&ty), Ok("Record"));
    assert_eq!(
        program(vec![function(vec![])], None).type_name(&ty),
        Err(TypeBindingError::MissingSchema)
    );
    assert_eq!(
        program(vec![function(vec![])], Some(schema())).type_name(&ty),
        Err(TypeBindingError::ForeignSchema)
    );
}

#[test]
fn program_clone_keeps_the_schema_and_nominal_bindings() {
    let owner = schema();
    let mut entry = function(vec![TypedStmt::expression(annotated(named(&owner)))]);
    entry.return_type = named(&owner);
    let original = program(vec![entry], Some(owner));
    let copy = original.clone();
    assert_eq!(original, copy);
    assert_eq!(copy.validate(), Ok(()));
    assert_eq!(original.schema(), copy.schema());
}

#[test]
fn program_equality_does_not_merge_independent_schemas() {
    let first = program(vec![function(vec![])], Some(schema()));
    let second = program(vec![function(vec![])], Some(schema()));
    assert_ne!(first, second);
}

#[test]
fn same_schema_is_accepted_at_all_annotation_sites() {
    let owner = schema();
    let mut entry = function(vec![TypedStmt::expression(annotated(named(&owner)))]);
    entry.return_type = named(&owner);
    entry.parameters.push(TypedParameter::new(
        ParameterId::new(0),
        "unused",
        span(3),
        named(&owner),
    ));
    entry.locals.push(TypedLocal::new(
        LocalId::new(0),
        "unused",
        span(4),
        named(&owner),
    ));
    assert_eq!(program(vec![entry], Some(owner)).validate(), Ok(()));
}

fn check_all_annotation_sites(error: TypeBindingError, attach_schema: bool) {
    let owner = schema();
    let foreign = schema();
    let ty = named(&foreign);
    for (site, location) in [(0, span(1)), (1, span(3)), (2, span(4)), (3, span(90))] {
        let mut entry = function(vec![]);
        match site {
            0 => entry.return_type = ty.clone(),
            1 => entry.parameters.push(TypedParameter::new(
                ParameterId::new(0),
                "unused",
                span(3),
                ty.clone(),
            )),
            2 => entry.locals.push(TypedLocal::new(
                LocalId::new(0),
                "unused",
                span(4),
                ty.clone(),
            )),
            _ => entry
                .body
                .push(TypedStmt::expression(annotated(ty.clone()))),
        }
        let schema = attach_schema.then(|| owner.clone());
        assert_binding(&program(vec![entry], schema), error, location);
    }
}

#[test]
fn foreign_schema_is_rejected_at_every_annotation_site() {
    check_all_annotation_sites(TypeBindingError::ForeignSchema, true);
}

#[test]
fn missing_schema_is_rejected_at_every_annotation_site() {
    check_all_annotation_sites(TypeBindingError::MissingSchema, false);
}

#[test]
fn unused_function_signatures_are_also_checked() {
    let owner = schema();
    let mut unused = function(vec![]);
    unused.id = FunctionId::new(22);
    unused.return_type = named(&schema());
    unused.span = span(22);
    let program = program(vec![function(vec![]), unused], Some(owner));
    assert_eq!(
        program.validate(),
        Err(TypedProgramValidationError::TypeBinding {
            function: FunctionId::new(22),
            span: span(22),
            error: TypeBindingError::ForeignSchema,
        })
    );
}

#[test]
fn all_expression_kinds_have_their_own_annotation_checked() {
    let owner = schema();
    let ty = named(&schema());
    let leaf = || Box::new(TypedExpr::integer(span(20), 0));
    let kinds = vec![
        TypedExprKind::Call {
            target: CallTarget::Builtin(Builtin::Println),
            arguments: vec![],
        },
        TypedExprKind::String("text".into()),
        TypedExprKind::Bool(false),
        TypedExprKind::Int(0),
        TypedExprKind::Unary {
            operator: UnaryOperator::Negate,
            operand: leaf(),
        },
        TypedExprKind::Binary {
            operator: BinaryOperator::Add,
            left: leaf(),
            right: leaf(),
        },
        TypedExprKind::Try { container: leaf() },
        TypedExprKind::Parameter(ParameterId::new(0)),
        TypedExprKind::Local(LocalId::new(0)),
    ];
    for kind in kinds {
        let expression = TypedExpr {
            span: span(90),
            ty: ty.clone(),
            kind,
        };
        let program = program(
            vec![function(vec![TypedStmt::expression(expression)])],
            Some(owner.clone()),
        );
        assert_binding(&program, TypeBindingError::ForeignSchema, span(90));
    }
}

#[test]
fn every_expression_child_position_is_traversed() {
    let owner = schema();
    let ty = named(&schema());
    let bad = || annotated(ty.clone());
    let good = || TypedExpr::integer(span(20), 0);
    let mut expressions = vec![
        TypedExpr::unary(span(20), UnaryOperator::Negate, bad()),
        TypedExpr::binary(span(20), BinaryOperator::Add, bad(), good()),
        TypedExpr::binary(span(20), BinaryOperator::Add, good(), bad()),
        TypedExpr::try_unwrap(span(20), bad()),
    ];
    for index in 0..3 {
        let mut arguments = vec![good(), good(), good()];
        arguments[index] = bad();
        expressions.push(TypedExpr::call(
            span(20),
            CallTarget::Builtin(Builtin::Println),
            arguments,
        ));
    }
    for expression in expressions {
        let program = program(
            vec![function(vec![TypedStmt::expression(expression)])],
            Some(owner.clone()),
        );
        assert_binding(&program, TypeBindingError::ForeignSchema, span(90));
    }
}

#[test]
fn every_statement_child_position_is_traversed() {
    let owner = schema();
    let ty = named(&schema());
    let bad = || annotated(ty.clone());
    let block = || TypedBlock::new(span(20), vec![TypedStmt::expression(bad())]);
    let empty = || TypedBlock::new(span(20), vec![]);
    let condition = || TypedExpr::boolean(span(20), false);
    let statements = vec![
        TypedStmt::expression(bad()),
        TypedStmt::return_value(span(20), bad()),
        TypedStmt::let_binding(span(20), LocalId::new(0), bad()),
        TypedStmt::conditional(span(20), bad(), empty(), None),
        TypedStmt::conditional(span(20), condition(), block(), None),
        TypedStmt::conditional(span(20), condition(), empty(), Some(block())),
        TypedStmt::loop_stmt(span(20), bad(), empty()),
        TypedStmt::loop_stmt(span(20), condition(), block()),
    ];
    for statement in statements {
        let program = program(vec![function(vec![statement])], Some(owner.clone()));
        assert_binding(&program, TypeBindingError::ForeignSchema, span(90));
    }
}

#[test]
fn return_break_and_continue_do_not_hide_later_annotations() {
    let owner = schema();
    let ty = named(&schema());
    for prefix in [
        TypedStmt::return_value(span(20), TypedExpr::integer(span(20), 1)),
        TypedStmt::break_stmt(span(20)),
        TypedStmt::continue_stmt(span(20)),
    ] {
        let program = program(
            vec![function(vec![
                prefix,
                TypedStmt::expression(annotated(ty.clone())),
            ])],
            Some(owner.clone()),
        );
        assert_binding(&program, TypeBindingError::ForeignSchema, span(90));
    }
}

#[test]
fn editable_hir_is_rechecked_after_construction() {
    let owner = schema();
    let mut program = program(vec![function(vec![])], Some(owner));
    assert_eq!(program.validate(), Ok(()));
    program.functions[0]
        .body
        .push(TypedStmt::expression(annotated(named(&schema()))));
    assert_binding(&program, TypeBindingError::ForeignSchema, span(90));
}

#[test]
fn nominal_types_are_not_accepted_by_legacy_scalar_builtins() {
    let ty = named(&schema());
    for builtin in [Builtin::Print, Builtin::Println, Builtin::Assert] {
        assert!(!builtin.accepts_argument_type(&ty));
    }
    assert!(!StdlibFunction::StringConcat.accepts_argument_type(&ty));
    assert!(!StdlibFunction::StringConcat.accepts_argument_at(0, &ty));
    assert!(!StdlibFunction::OptionUnwrapOrInt.accepts_argument_at(0, &ty));
}

#[test]
fn structure_errors_still_precede_binding_and_type_limits() {
    let mut entry = function(vec![]);
    entry.return_type = named(&schema());
    let mut program = program(vec![entry], None);
    program.entry = FunctionId::new(999);
    assert_eq!(
        program.validate_with_type_limits(&TypeBindingLimits {
            max_work: 0,
            max_pending_nodes: 0
        }),
        Err(TypedProgramValidationError::MissingEntry {
            entry: FunctionId::new(999)
        })
    );
}

#[test]
fn empty_body_needs_no_pending_slot_but_still_needs_work() {
    let program = program(vec![function(vec![])], None);
    assert_eq!(
        program.validate_with_type_limits(&TypeBindingLimits {
            max_work: 100,
            max_pending_nodes: 0
        }),
        Ok(())
    );
    assert_eq!(
        program.validate_with_type_limits(&TypeBindingLimits {
            max_work: 0,
            max_pending_nodes: 0
        }),
        Err(TypedProgramValidationError::TypeBindingLimitExceeded {
            kind: TypeBindingLimitKind::Work
        })
    );
}

fn wide_program() -> TypedProgram {
    let call = TypedExpr::call(
        span(20),
        CallTarget::Builtin(Builtin::Println),
        (0..3).map(|_| TypedExpr::integer(span(20), 0)).collect(),
    );
    program(vec![function(vec![TypedStmt::expression(call)])], None)
}

#[test]
fn pending_nodes_accept_n_and_reject_n_plus_one() {
    let program = wide_program();
    assert_eq!(
        program.validate_with_type_limits(&TypeBindingLimits {
            max_work: 10_000,
            max_pending_nodes: 3
        }),
        Ok(())
    );
    assert_eq!(
        program.validate_with_type_limits(&TypeBindingLimits {
            max_work: 10_000,
            max_pending_nodes: 2
        }),
        Err(TypedProgramValidationError::TypeBindingLimitExceeded {
            kind: TypeBindingLimitKind::PendingNodes
        })
    );
}

#[test]
fn work_accepts_the_exact_required_budget() {
    let program = wide_program();
    let accepts = |max_work| {
        program.validate_with_type_limits(&TypeBindingLimits {
            max_work,
            max_pending_nodes: 100,
        })
    };
    let mut low = 0;
    let mut high = 10_000;
    assert_eq!(accepts(high), Ok(()));
    while low < high {
        let middle = low + (high - low) / 2;
        if accepts(middle).is_ok() {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    assert!(low > 0);
    assert_eq!(accepts(low), Ok(()));
    assert_eq!(
        accepts(low - 1),
        Err(TypedProgramValidationError::TypeBindingLimitExceeded {
            kind: TypeBindingLimitKind::Work
        })
    );
}

fn deep_program(leaf: TypedExpr, schema: Option<Schema>) -> TypedProgram {
    let mut expression = leaf;
    for _ in 0..4096 {
        expression = TypedExpr::unary(span(20), UnaryOperator::Negate, expression);
    }
    program(
        vec![function(vec![TypedStmt::expression(expression)])],
        schema,
    )
}

// Raw HIR destruction is outside the traversal policy. Dismantle this unusually
// deep fixture iteratively so its Rust Box drop chain does not test the OS stack.
fn dismantle_deep(mut program: TypedProgram) {
    let statement = program.functions[0].body.pop().unwrap();
    let mut expression = match statement.kind {
        lyi_hir::TypedStmtKind::Expression(expression) => expression,
        _ => unreachable!(),
    };
    while let TypedExprKind::Unary { operand, .. } = expression.kind {
        expression = *operand;
    }
}

#[test]
fn deep_tree_uses_iterative_traversal_with_one_pending_slot() {
    let program = deep_program(TypedExpr::integer(span(90), 1), None);
    let result = program.validate_with_type_limits(&TypeBindingLimits {
        max_work: 100_000,
        max_pending_nodes: 1,
    });
    dismantle_deep(program);
    assert_eq!(result, Ok(()));
}

#[test]
fn deep_tree_foreign_leaf_is_not_skipped() {
    let program = deep_program(annotated(named(&schema())), Some(schema()));
    let result = program.validate_with_type_limits(&TypeBindingLimits {
        max_work: 100_000,
        max_pending_nodes: 1,
    });
    dismantle_deep(program);
    assert_eq!(
        result,
        Err(TypedProgramValidationError::TypeBinding {
            function: FunctionId::new(10),
            span: span(90),
            error: TypeBindingError::ForeignSchema
        })
    );
}
