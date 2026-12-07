use lyi_hir::schema::{
    ListSchemaLimitKind as L, ListSchemaLimits, RawDecl, RawDeclKind, RawField, RawList,
    RawListElement as E, RawType as T, RawVariant, Schema, SchemaError, SchemaLimitKind,
    SchemaLimits,
};
use std::collections::{BTreeSet, HashSet};

fn limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 1000,
        max_fields_per_struct: 1000,
        max_variants_per_enum: 1000,
        max_payloads_per_variant: 1000,
        max_total_members: 10000,
        max_name_bytes: 100,
        max_total_name_bytes: 100000,
        max_depth: 1000,
        max_validation_work: 10_000_000,
    }
}
fn lists() -> ListSchemaLimits {
    ListSchemaLimits {
        max_raw_list_descriptors: 10000,
        max_list_descriptors: 1000,
        max_combined_type_nodes: 2000,
        max_combined_type_edges: 10000,
        max_combined_type_depth: 2000,
        max_list_resolution_work: 1_000_000,
    }
}
fn record(id: u32, name: &str, types: &[T]) -> RawDecl {
    RawDecl {
        id,
        name: name.into(),
        kind: RawDeclKind::Struct(
            types
                .iter()
                .enumerate()
                .map(|(i, ty)| RawField {
                    name: format!("f{i}"),
                    ty: *ty,
                })
                .collect(),
        ),
    }
}
fn check(raw: &[RawDecl], explicit: &[RawList]) -> Result<Schema, SchemaError> {
    Schema::validate_with_lists(raw, explicit, &limits(), &lists())
}

#[test]
fn explicit_only_lists_are_normalized_without_named_declarations() {
    let schema = check(
        &[],
        &[
            RawList { element: E::Int },
            RawList { element: E::Int },
            RawList { element: E::Bool },
        ],
    )
    .unwrap();
    assert_eq!(schema.declaration_count(), 0);
    assert_eq!(schema.list_type_count(), 2);
    assert_eq!(schema.list_type(E::Int), schema.clone().list_type(E::Int));
    assert_eq!(
        schema.list_element(&schema.list_type(E::Int).unwrap()),
        Ok(E::Int)
    );
    assert!(schema.list_type(E::String).is_none());
}

#[test]
fn member_and_explicit_requirements_share_one_identity() {
    let raw = [record(
        41,
        "Batch",
        &[T::List(E::String), T::List(E::String)],
    )];
    let schema = check(&raw, &[RawList { element: E::String }]).unwrap();
    assert_eq!(schema.list_type_count(), 1);
    assert!(schema.list_type(E::String).is_some());
    assert_eq!(
        schema.declaration_at(0).unwrap().0,
        schema.type_id(41).unwrap()
    );
    assert!(schema.declaration_at(1).is_none());
}

#[test]
fn list_identity_rejects_an_independent_schema_with_the_same_shape() {
    let a = check(&[], &[RawList { element: E::Int }]).unwrap();
    let b = check(&[], &[RawList { element: E::Int }]).unwrap();
    let first = a.list_type(E::Int).unwrap();
    let second = b.list_type(E::Int).unwrap();
    assert_ne!(first, second);
    assert_eq!(a.list_element(&second), Err(SchemaError::ForeignListSchema));
    assert_eq!(
        HashSet::from([first.clone(), first.clone(), second.clone()]).len(),
        2
    );
    assert_eq!(
        BTreeSet::from([first.clone(), first.clone(), second]).len(),
        2
    );
    drop(a);
    assert_eq!(first, first.clone());
}

#[test]
fn old_validate_rejects_list_fields_and_enum_payloads() {
    for raw in [
        record(1, "Data", &[T::List(E::Int)]),
        RawDecl {
            id: 2,
            name: "Outcome".into(),
            kind: RawDeclKind::Enum(vec![RawVariant {
                name: "Value".into(),
                payloads: vec![T::List(E::Bool)],
            }]),
        },
    ] {
        assert_eq!(
            Schema::validate(&[raw], &limits()),
            Err(SchemaError::ListPolicyRequired)
        );
    }
}

#[test]
fn all_unused_explicit_list_elements_are_validated() {
    assert_eq!(
        check(
            &[],
            &[
                RawList { element: E::Int },
                RawList {
                    element: E::Named(99)
                }
            ]
        ),
        Err(SchemaError::UnknownListElement {
            list_index: 1,
            referenced_id: 99
        })
    );
}

#[test]
fn invalid_list_member_reports_real_member_and_payload_positions() {
    assert_eq!(
        check(&[record(7, "Batch", &[T::Int, T::List(E::Named(99))])], &[]),
        Err(SchemaError::UnknownType {
            type_id: 7,
            member_index: 1,
            payload_index: None,
            referenced_id: 99
        })
    );
    let raw = RawDecl {
        id: 8,
        name: "Choice".into(),
        kind: RawDeclKind::Enum(vec![RawVariant {
            name: "Item".into(),
            payloads: vec![T::Int, T::List(E::Named(99))],
        }]),
    };
    assert_eq!(
        check(&[raw], &[]),
        Err(SchemaError::UnknownType {
            type_id: 8,
            member_index: 0,
            payload_index: Some(1),
            referenced_id: 99
        })
    );
}

#[test]
fn direct_and_mutual_list_cycles_are_rejected_even_when_unused() {
    for raw in [
        vec![record(10, "Node", &[T::List(E::Named(10))])],
        vec![
            record(10, "First", &[T::List(E::Named(20))]),
            record(20, "Second", &[T::List(E::Named(10))]),
        ],
        vec![
            record(10, "First", &[T::Named(20)]),
            record(20, "Second", &[T::List(E::Named(10))]),
        ],
    ] {
        assert!(matches!(
            check(&raw, &[]),
            Err(SchemaError::RecursiveType { .. })
        ));
    }
}

#[test]
fn forward_shared_dag_and_finite_named_list_nesting_are_accepted() {
    let raw = [
        record(40, "Outer", &[T::List(E::Named(30)), T::Named(20)]),
        record(20, "Side", &[T::List(E::Named(10))]),
        record(30, "Inner", &[T::List(E::Named(10))]),
        record(10, "Leaf", &[T::Int]),
    ];
    let schema = check(
        &raw,
        &[RawList {
            element: E::Named(40),
        }],
    )
    .unwrap();
    assert_eq!(schema.list_type_count(), 3);
}

#[test]
fn raw_duplicate_count_is_bounded_before_normalization() {
    let raw = [record(7, "Batch", &[T::List(E::Int)])];
    let explicit = [RawList { element: E::Int }, RawList { element: E::Int }];
    let mut policy = lists();
    policy.max_raw_list_descriptors = 3;
    policy.max_list_descriptors = 1;
    Schema::validate_with_lists(&raw, &explicit, &limits(), &policy).unwrap();
    policy.max_raw_list_descriptors = 2;
    assert_eq!(
        Schema::validate_with_lists(&raw, &explicit, &limits(), &policy),
        Err(SchemaError::ListLimitExceeded {
            kind: L::RawListDescriptors
        })
    );
}

#[test]
fn independent_normalized_graph_limits_have_exact_boundaries() {
    let raw = [
        record(4, "Batch", &[T::List(E::Named(9))]),
        record(9, "Leaf", &[]),
    ];
    for (kind, required) in [
        (L::ListDescriptors, 1),
        (L::CombinedTypeNodes, 3),
        (L::CombinedTypeEdges, 2),
        (L::CombinedTypeDepth, 3),
    ] {
        let mut policy = lists();
        let set = |policy: &mut ListSchemaLimits, value| match kind {
            L::ListDescriptors => policy.max_list_descriptors = value,
            L::CombinedTypeNodes => policy.max_combined_type_nodes = value,
            L::CombinedTypeEdges => policy.max_combined_type_edges = value,
            L::CombinedTypeDepth => policy.max_combined_type_depth = value,
            _ => unreachable!(),
        };
        set(&mut policy, required);
        Schema::validate_with_lists(&raw, &[], &limits(), &policy).unwrap();
        set(&mut policy, required - 1);
        assert_eq!(
            Schema::validate_with_lists(&raw, &[], &limits(), &policy),
            Err(SchemaError::ListLimitExceeded { kind })
        );
    }
}

#[test]
fn named_depth_and_combined_depth_are_separate() {
    let raw = [
        record(4, "Batch", &[T::List(E::Named(9))]),
        record(9, "Leaf", &[]),
    ];
    let mut policy = limits();
    policy.max_depth = 2;
    check(&raw, &[]).unwrap();
    Schema::validate_with_lists(&raw, &[], &policy, &lists()).unwrap();
    policy.max_depth = 1;
    assert_eq!(
        Schema::validate_with_lists(&raw, &[], &policy, &lists()),
        Err(SchemaError::LimitExceeded {
            kind: SchemaLimitKind::Depth
        })
    );
    policy.max_depth = 0;
    Schema::validate_with_lists(&[], &[RawList { element: E::Int }], &policy, &lists()).unwrap();
}

#[test]
fn resolution_and_total_work_have_observable_exact_boundaries() {
    let raw = [
        record(4, "Batch", &[T::List(E::Named(9))]),
        record(9, "Leaf", &[]),
    ];
    for resolution_only in [true, false] {
        let succeeds = |work| {
            let mut base = limits();
            let mut list = lists();
            if resolution_only {
                list.max_list_resolution_work = work;
            } else {
                base.max_validation_work = work;
            }
            Schema::validate_with_lists(&raw, &[], &base, &list)
        };
        let (mut low, mut high) = (0, 100000);
        while low < high {
            let mid = low + (high - low) / 2;
            if succeeds(mid).is_ok() {
                high = mid;
            } else {
                low = mid + 1;
            }
        }
        assert!(low > 0);
        succeeds(low).unwrap();
        assert_eq!(
            succeeds(low - 1),
            Err(if resolution_only {
                SchemaError::ListLimitExceeded {
                    kind: L::ListResolutionWork,
                }
            } else {
                SchemaError::LimitExceeded {
                    kind: SchemaLimitKind::ValidationWork,
                }
            })
        );
    }
}

#[test]
fn new_input_is_owned_and_raw_type_remains_copy() {
    fn needs_copy<T: Copy>(_: T) {}
    needs_copy(T::List(E::Named(99)));
    let mut input = [RawList { element: E::String }];
    let schema = check(&[], &input).unwrap();
    input[0].element = E::Bool;
    assert_eq!(input[0].element, E::Bool);
    assert!(schema.list_type(E::String).is_some());
    assert!(schema.list_type(E::Bool).is_none());
}

#[test]
fn reserved_list_name_is_rejected_by_the_explicit_new_schema_entry() {
    assert!(matches!(
        check(&[record(1, "List", &[])], &[]),
        Err(SchemaError::InvalidName {
            type_id: 1,
            member_index: None
        })
    ));
}

#[test]
fn cached_dag_depth_is_independent_of_declaration_order() {
    let raw = vec![
        record(1, "Leaf", &[]),
        record(2, "Inner", &[T::List(E::Named(1))]),
        record(3, "Outer", &[T::List(E::Named(2))]),
    ];
    for mut raw in [raw.clone(), raw.into_iter().rev().collect()] {
        let mut policy = lists();
        policy.max_combined_type_depth = 5;
        Schema::validate_with_lists(&raw, &[], &limits(), &policy).unwrap();
        policy.max_combined_type_depth = 4;
        assert_eq!(
            Schema::validate_with_lists(&raw, &[], &limits(), &policy),
            Err(SchemaError::ListLimitExceeded {
                kind: L::CombinedTypeDepth
            })
        );
        raw.clear();
    }
}
