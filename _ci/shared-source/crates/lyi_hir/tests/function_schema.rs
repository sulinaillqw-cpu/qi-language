use lyi_hir::{schema::*, Type};

fn limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 32,
        max_fields_per_struct: 16,
        max_variants_per_enum: 16,
        max_payloads_per_variant: 16,
        max_total_members: 128,
        max_name_bytes: 100,
        max_total_name_bytes: 10000,
        max_depth: 16,
        max_validation_work: 1_000_000,
    }
}
fn lists() -> ListSchemaLimits {
    ListSchemaLimits {
        max_raw_list_descriptors: 100,
        max_list_descriptors: 32,
        max_combined_type_nodes: 64,
        max_combined_type_edges: 128,
        max_combined_type_depth: 32,
        max_list_resolution_work: 1_000_000,
    }
}
fn record(ty: RawType) -> RawDecl {
    RawDecl {
        id: 1,
        name: "Record".into(),
        kind: RawDeclKind::Struct(vec![RawField {
            name: "item".into(),
            ty,
        }]),
    }
}
fn signature(parameters: Vec<RawType>, result: Option<RawType>) -> RawDecl {
    RawDecl {
        id: 10,
        name: "Callback".into(),
        kind: RawDeclKind::Function {
            parameters,
            return_type: result,
        },
    }
}

#[test]
fn inferred_signatures_append_canonically_and_preserve_older_type_and_list_ids() {
    let mut schema = Schema::validate_with_lists(
        &[record(RawType::Int)],
        &[RawList {
            element: RawListElement::Int,
        }],
        &limits(),
        &lists(),
    )
    .unwrap();
    let earlier = schema.clone();
    let record = schema.type_id(1).unwrap();
    let integers = schema.list_type(RawListElement::Int).unwrap();
    let function = schema
        .intern_function(vec![RawType::Int], Some(RawType::Int), &limits(), &lists())
        .unwrap();
    let raw_function = schema.declaration(&function).unwrap().id;
    assert_eq!(schema.type_id(1).unwrap(), record);
    assert_eq!(schema.list_type(RawListElement::Int).unwrap(), integers);
    assert!(earlier.declaration(&function).is_err());
    assert_eq!(
        schema.bind_type(RawType::Function(raw_function)).unwrap(),
        Type::Function(function.clone())
    );
    let count = schema.declaration_count();
    assert_eq!(
        schema
            .intern_function(vec![RawType::Int], Some(RawType::Int), &limits(), &lists())
            .unwrap(),
        function
    );
    assert_eq!(schema.declaration_count(), count);
    assert!(schema
        .list_type(RawListElement::Function(raw_function))
        .is_some());
    let higher = schema
        .intern_function(
            vec![
                RawType::Function(raw_function),
                RawType::List(RawListElement::Named(1)),
            ],
            Some(RawType::Function(raw_function)),
            &limits(),
            &lists(),
        )
        .unwrap();
    assert!(schema.function_signature(&higher).is_ok());
    assert!(schema.list_type(RawListElement::Named(1)).is_some());
    let count = schema.declaration_count();
    let mut bounded = limits();
    bounded.max_declarations = count;
    assert!(matches!(
        schema.intern_function(vec![RawType::String], None, &bounded, &lists()),
        Err(SchemaError::LimitExceeded {
            kind: SchemaLimitKind::Declarations
        })
    ));
    assert_eq!(schema.declaration_count(), count);
    assert!(schema.function_signature(&function).is_ok());
}

#[test]
fn signature_type_graphs_allow_callable_edges_and_reject_invalid_ownership_or_kinds() {
    let raw = [
        record(RawType::Function(10)),
        signature(vec![RawType::Named(1), RawType::Function(10)], None),
    ];
    let mut schema = Schema::validate_with_lists(&raw, &[], &limits(), &lists()).unwrap();
    let function = schema.type_id(10).unwrap();
    // An existing annotated signature also receives its List descriptor on intern.
    assert_eq!(
        schema
            .intern_function(
                vec![RawType::Named(1), RawType::Function(10)],
                None,
                &limits(),
                &lists()
            )
            .unwrap(),
        function
    );
    assert!(schema.list_type(RawListElement::Function(10)).is_some());
    assert!(matches!(
        Schema::validate(&[record(RawType::Named(1))], &limits()),
        Err(SchemaError::RecursiveType { .. })
    ));
    assert!(matches!(
        Schema::validate(
            &[record(RawType::Named(10)), signature(vec![], None)],
            &limits()
        ),
        Err(SchemaError::InvalidTypeKind { referenced_id: 10 })
    ));
    assert!(matches!(
        Schema::validate(&[record(RawType::Function(1))], &limits()),
        Err(SchemaError::InvalidTypeKind { referenced_id: 1 })
    ));
    assert!(matches!(
        Schema::validate(&[signature(vec![RawType::Function(900)], None)], &limits()),
        Err(SchemaError::UnknownType {
            referenced_id: 900,
            ..
        })
    ));
    assert!(matches!(
        Schema::validate_with_lists(
            &[record(RawType::Int)],
            &[RawList {
                element: RawListElement::Function(1)
            }],
            &limits(),
            &lists()
        ),
        Err(SchemaError::InvalidTypeKind { referenced_id: 1 })
    ));
}
