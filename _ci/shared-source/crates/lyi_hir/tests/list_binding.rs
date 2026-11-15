use lyi_diagnostics::SourceId;
use lyi_hir::{
    schema::{ListSchemaLimits, ListTypeId, RawList, RawListElement as E, Schema, SchemaLimits},
    FunctionId, LocalId, ModuleId, ParameterId, Span, SystemOperation, Type, TypeBindingError,
    TypeBindingLimits, TypedExpr, TypedExprKind, TypedFunction, TypedLocal, TypedModule,
    TypedParameter, TypedProgram, TypedProgramValidationError, TypedStmt,
};

fn span(n: u32) -> Span {
    Span::new(SourceId::new(0), n, n + 1)
}
fn schema() -> Schema {
    Schema::validate_with_lists(
        &[],
        &[RawList { element: E::Int }],
        &SchemaLimits {
            max_declarations: 8,
            max_fields_per_struct: 8,
            max_variants_per_enum: 8,
            max_payloads_per_variant: 8,
            max_total_members: 64,
            max_name_bytes: 32,
            max_total_name_bytes: 256,
            max_depth: 8,
            max_validation_work: 10000,
        },
        &ListSchemaLimits {
            max_raw_list_descriptors: 8,
            max_list_descriptors: 8,
            max_combined_type_nodes: 16,
            max_combined_type_edges: 32,
            max_combined_type_depth: 16,
            max_list_resolution_work: 1000,
        },
    )
    .unwrap()
}
fn id(s: &Schema) -> ListTypeId {
    s.list_type(E::Int).unwrap()
}
fn leaf(s: &Schema, n: u32) -> TypedExpr {
    TypedExpr {
        span: span(n),
        ty: Type::List(id(s)),
        kind: TypedExprKind::ListNew { ty: id(s) },
    }
}
fn program(s: Option<Schema>, expressions: Vec<TypedExpr>) -> TypedProgram {
    let function = TypedFunction::new(
        FunctionId::new(0),
        ModuleId::new(0),
        "main",
        span(0),
        vec![],
        Type::Unit,
        expressions.into_iter().map(TypedStmt::expression).collect(),
    );
    let modules = vec![TypedModule::new(
        ModuleId::new(0),
        "main",
        "src/main.qi",
        vec![FunctionId::new(0)],
        None,
    )];
    match s {
        Some(s) => TypedProgram::with_schema(FunctionId::new(0), modules, vec![function], s),
        None => TypedProgram::new(FunctionId::new(0), modules, vec![function]),
    }
}
fn binding(p: &TypedProgram, n: u32, error: TypeBindingError) {
    assert_eq!(
        p.validate(),
        Err(TypedProgramValidationError::TypeBinding {
            function: FunctionId::new(0),
            span: span(n),
            error
        })
    );
}
fn operation(which: usize, ty: ListTypeId, value: TypedExpr, child: TypedExpr) -> TypedExpr {
    let kind = match which {
        0 => TypedExprKind::ListNew { ty },
        1 => TypedExprKind::ListLength {
            ty,
            value: Box::new(value),
        },
        2 => TypedExprKind::ListGet {
            ty,
            value: Box::new(value),
            index: Box::new(child),
        },
        3 => TypedExprKind::ListAppend {
            ty,
            value: Box::new(value),
            item: Box::new(child),
        },
        _ => unreachable!(),
    };
    // Binding validation intentionally does not assert operation typing.
    TypedExpr {
        span: span(20),
        ty: Type::Int,
        kind,
    }
}

#[test]
fn same_schema_list_annotations_and_operations_are_accepted() {
    let s = schema();
    for which in 0..4 {
        let expression = operation(which, id(&s), leaf(&s, 30), TypedExpr::integer(span(31), 0));
        program(Some(s.clone()), vec![expression])
            .validate()
            .unwrap();
    }
}

#[test]
fn list_type_names_require_the_actual_bound_instance() {
    let s = schema();
    let foreign = schema();
    let p = program(Some(s.clone()), vec![]);
    assert_eq!(p.type_name(&Type::List(id(&s))), Ok("List"));
    assert_eq!(
        p.type_name(&Type::List(id(&foreign))),
        Err(TypeBindingError::ForeignSchema)
    );
    assert_eq!(
        program(None, vec![]).type_name(&Type::List(id(&s))),
        Err(TypeBindingError::MissingSchema)
    );
}

#[test]
fn every_list_operation_checks_its_own_metadata_even_with_scalar_annotation() {
    let s = schema();
    let foreign = schema();
    for which in 0..4 {
        let expr = operation(
            which,
            id(&foreign),
            TypedExpr::integer(span(30), 0),
            TypedExpr::integer(span(31), 0),
        );
        binding(
            &program(Some(s.clone()), vec![expr.clone()]),
            20,
            TypeBindingError::ForeignSchema,
        );
        binding(
            &program(None, vec![expr]),
            20,
            TypeBindingError::MissingSchema,
        );
    }
}

#[test]
fn every_list_child_position_is_traversed() {
    let s = schema();
    let foreign = schema();
    for which in 1..4 {
        let expr = operation(
            which,
            id(&s),
            leaf(&foreign, 80),
            TypedExpr::integer(span(31), 0),
        );
        binding(
            &program(Some(s.clone()), vec![expr]),
            80,
            TypeBindingError::ForeignSchema,
        );
        if which >= 2 {
            let expr = operation(which, id(&s), leaf(&s, 30), leaf(&foreign, 81));
            binding(
                &program(Some(s.clone()), vec![expr]),
                81,
                TypeBindingError::ForeignSchema,
            );
        }
    }
}

#[test]
fn system_result_metadata_and_each_argument_are_bound() {
    let s = schema();
    let foreign = schema();
    for operation in [
        SystemOperation::ReadUtf8,
        SystemOperation::PreflightNewUtf8,
        SystemOperation::StringSplit,
    ] {
        let expr = TypedExpr {
            span: span(20),
            ty: Type::Int,
            kind: TypedExprKind::SystemCall {
                operation,
                result_type: Type::List(id(&foreign)),
                arguments: vec![],
            },
        };
        binding(
            &program(Some(s.clone()), vec![expr]),
            20,
            TypeBindingError::ForeignSchema,
        );
        for position in 0..2 {
            let mut arguments = vec![
                TypedExpr::integer(span(30), 0),
                TypedExpr::integer(span(31), 0),
            ];
            arguments[position] = leaf(&foreign, 80 + position as u32);
            let expr = TypedExpr {
                span: span(20),
                ty: Type::Int,
                kind: TypedExprKind::SystemCall {
                    operation,
                    result_type: Type::Int,
                    arguments,
                },
            };
            binding(
                &program(Some(s.clone()), vec![expr]),
                80 + position as u32,
                TypeBindingError::ForeignSchema,
            );
        }
    }
}

#[test]
fn unused_signatures_parameters_locals_and_return_tails_are_checked() {
    let s = schema();
    let foreign = schema();
    for site in 0..3 {
        let mut p = program(Some(s.clone()), vec![]);
        match site {
            0 => p.functions[0].return_type = Type::List(id(&foreign)),
            1 => p.functions[0].parameters.push(TypedParameter::new(
                ParameterId::new(0),
                "arg",
                span(0),
                Type::List(id(&foreign)),
            )),
            2 => p.functions[0].locals.push(TypedLocal::new(
                LocalId::new(0),
                "item",
                span(0),
                Type::List(id(&foreign)),
            )),
            _ => unreachable!(),
        }
        binding(&p, 0, TypeBindingError::ForeignSchema);
    }
    let mut p = program(Some(s), vec![leaf(&foreign, 70)]);
    p.functions[0].body.insert(
        0,
        TypedStmt::return_value(span(5), TypedExpr::integer(span(5), 0)),
    );
    binding(&p, 70, TypeBindingError::ForeignSchema);
}

#[test]
fn new_list_traversal_obeys_pending_and_work_limits() {
    let s = schema();
    let expr = operation(3, id(&s), leaf(&s, 30), TypedExpr::integer(span(31), 0));
    let p = program(Some(s), vec![expr]);
    p.validate_with_type_limits(&TypeBindingLimits {
        max_work: 1000,
        max_pending_nodes: 2,
    })
    .unwrap();
    assert!(p
        .validate_with_type_limits(&TypeBindingLimits {
            max_work: 1000,
            max_pending_nodes: 1
        })
        .is_err());
    assert!(p
        .validate_with_type_limits(&TypeBindingLimits {
            max_work: 1,
            max_pending_nodes: 2
        })
        .is_err());
}
