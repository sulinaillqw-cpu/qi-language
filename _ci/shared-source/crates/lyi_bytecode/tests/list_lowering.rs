use lyi_bytecode::{
    lower_application_for_preparation, lower_typed_program, lower_typed_program_for_preparation,
    prepare_program, Instruction, PreparationLimits, TypedLoweringOptions,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::{
    schema::*, CallTarget, FunctionId, ModuleId, SystemOperation, Type, TypedExpr, TypedExprKind,
    TypedFunction, TypedModule, TypedProgram, TypedStmt,
};

fn span() -> Span {
    Span::new(SourceId::new(71), 5, 17)
}
fn options() -> TypedLoweringOptions {
    TypedLoweringOptions {
        max_functions: 100,
        max_instructions: 10000,
        max_type_slots: 10000,
        max_text_bytes: 100000,
        max_pending_nodes: 10000,
        max_workspace_bytes: 10000000,
        max_work: 10000000,
    }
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
fn schema() -> Schema {
    Schema::validate_with_lists(
        &[RawDecl {
            id: 41,
            name: "Record".into(),
            kind: RawDeclKind::Struct(vec![]),
        }],
        &[
            RawList {
                element: RawListElement::String,
            },
            RawList {
                element: RawListElement::Bool,
            },
            RawList {
                element: RawListElement::Int,
            },
            RawList {
                element: RawListElement::Float,
            },
            RawList {
                element: RawListElement::Named(41),
            },
        ],
        &SchemaLimits {
            max_declarations: 10,
            max_fields_per_struct: 10,
            max_variants_per_enum: 10,
            max_payloads_per_variant: 10,
            max_total_members: 100,
            max_name_bytes: 100,
            max_total_name_bytes: 1000,
            max_depth: 16,
            max_validation_work: 1000000,
        },
        &ListSchemaLimits {
            max_raw_list_descriptors: 100,
            max_list_descriptors: 10,
            max_combined_type_nodes: 100,
            max_combined_type_edges: 100,
            max_combined_type_depth: 32,
            max_list_resolution_work: 1000000,
        },
    )
    .unwrap()
}
fn expr(ty: Type, kind: TypedExprKind) -> TypedExpr {
    TypedExpr {
        span: span(),
        ty,
        kind,
    }
}
fn program(schema: Schema, body: Vec<TypedStmt>) -> TypedProgram {
    TypedProgram::with_schema(
        FunctionId::new(0),
        vec![TypedModule::new(
            ModuleId::new(0),
            "main",
            "main.qi",
            vec![FunctionId::new(0)],
            None,
        )],
        vec![TypedFunction::new(
            FunctionId::new(0),
            ModuleId::new(0),
            "main",
            span(),
            vec![],
            Type::Unit,
            body,
        )],
        schema,
    )
}
#[test]
fn all_element_kinds_lower_to_the_four_typed_operations() {
    for element in [
        RawListElement::String,
        RawListElement::Bool,
        RawListElement::Int,
        RawListElement::Float,
        RawListElement::Named(41),
    ] {
        let schema = schema();
        let id = schema.list_type(element).unwrap();
        let item = match element {
            RawListElement::OptionInt | RawListElement::ResultInt | RawListElement::Function(_) => {
                unreachable!("separate callable/fixed-container coverage")
            }
            RawListElement::String => TypedExpr::string(span(), "hello"),
            RawListElement::Bool => TypedExpr::boolean(span(), true),
            RawListElement::Int => TypedExpr::integer(span(), 3),
            RawListElement::Float => {
                TypedExpr::float(span(), lyi_hir::FiniteFloat::new(3.5).unwrap())
            }
            RawListElement::Named(_) => {
                let ty = schema.type_id(41).unwrap();
                expr(
                    Type::Named(ty.clone()),
                    TypedExprKind::StructConstruct { ty, fields: vec![] },
                )
            }
        };
        let new = expr(
            Type::List(id.clone()),
            TypedExprKind::ListNew { ty: id.clone() },
        );
        let append = expr(
            Type::List(id.clone()),
            TypedExprKind::ListAppend {
                ty: id.clone(),
                value: Box::new(new),
                item: Box::new(item.clone()),
            },
        );
        let length = expr(
            Type::Int,
            TypedExprKind::ListLength {
                ty: id.clone(),
                value: Box::new(append.clone()),
            },
        );
        let get = expr(
            item.ty.clone(),
            TypedExprKind::ListGet {
                ty: id,
                value: Box::new(append),
                index: Box::new(TypedExpr::integer(span(), 0)),
            },
        );
        let raw = lower_typed_program_for_preparation(
            &program(
                schema,
                vec![TypedStmt::expression(length), TypedStmt::expression(get)],
            ),
            &options(),
        )
        .unwrap();
        let code = &raw.functions[0].instructions;
        assert!(code
            .iter()
            .any(|x| matches!(x, Instruction::ListNew { .. })));
        assert!(code
            .iter()
            .any(|x| matches!(x, Instruction::ListAppend { .. })));
        assert!(code
            .iter()
            .any(|x| matches!(x, Instruction::ListLength { .. })));
        assert!(code
            .iter()
            .any(|x| matches!(x, Instruction::ListGet { .. })));
        prepare_program(raw, &limits()).unwrap();
    }
}
#[test]
fn append_evaluates_list_then_item_once() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let mut input = program(schema, vec![]);
    let list_fun = TypedFunction::new(
        FunctionId::new(1),
        ModuleId::new(0),
        "make_list",
        span(),
        vec![],
        Type::List(id.clone()),
        vec![TypedStmt::return_value(
            span(),
            expr(
                Type::List(id.clone()),
                TypedExprKind::ListNew { ty: id.clone() },
            ),
        )],
    );
    let item_fun = TypedFunction::new(
        FunctionId::new(2),
        ModuleId::new(0),
        "make_item",
        span(),
        vec![],
        Type::Int,
        vec![TypedStmt::return_value(
            span(),
            TypedExpr::integer(span(), 9),
        )],
    );
    input.modules[0]
        .functions
        .extend([FunctionId::new(1), FunctionId::new(2)]);
    input.functions.extend([list_fun, item_fun]);
    input.functions[0].body.push(TypedStmt::expression(expr(
        Type::List(id.clone()),
        TypedExprKind::ListAppend {
            ty: id.clone(),
            value: Box::new(TypedExpr::call_with_type(
                span(),
                Type::List(id),
                CallTarget::Function(FunctionId::new(1)),
                vec![],
            )),
            item: Box::new(TypedExpr::call_with_type(
                span(),
                Type::Int,
                CallTarget::Function(FunctionId::new(2)),
                vec![],
            )),
        },
    )));
    let raw = lower_typed_program_for_preparation(&input, &options()).unwrap();
    let calls: Vec<_> = raw.functions[0]
        .instructions
        .iter()
        .filter_map(|x| {
            if let Instruction::Call { target, .. } = x {
                Some(target.raw())
            } else {
                None
            }
        })
        .collect();
    assert_eq!(calls, vec![1, 2]);
}
#[test]
fn dead_list_metadata_and_annotations_are_checked_before_pruning() {
    let foreign = schema();
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let bad = expr(
        Type::Int,
        TypedExprKind::ListLength {
            ty: foreign.list_type(RawListElement::Int).unwrap(),
            value: Box::new(expr(
                Type::List(id.clone()),
                TypedExprKind::ListNew { ty: id },
            )),
        },
    );
    let input = program(
        schema,
        vec![
            TypedStmt::return_value(
                span(),
                TypedExpr::call(
                    span(),
                    CallTarget::Builtin(lyi_hir::Builtin::Assert),
                    vec![TypedExpr::boolean(span(), true)],
                ),
            ),
            TypedStmt::expression(bad),
        ],
    );
    assert!(lower_typed_program_for_preparation(&input, &options()).is_err());
    assert!(lower_typed_program(&input).is_err());
}
#[test]
fn ordinary_lowering_never_enables_system_operations() {
    let schema = schema();
    let id = schema.list_type(RawListElement::String).unwrap();
    let call = expr(
        Type::List(id.clone()),
        TypedExprKind::SystemCall {
            operation: SystemOperation::StringSplit,
            arguments: vec![
                TypedExpr::string(span(), "a"),
                TypedExpr::string(span(), ","),
            ],
            result_type: Type::List(id),
        },
    );
    let input = program(schema, vec![TypedStmt::expression(call)]);
    assert!(lower_typed_program_for_preparation(&input, &options()).is_err());
    assert!(lower_application_for_preparation(&input, &options()).is_err());
}
