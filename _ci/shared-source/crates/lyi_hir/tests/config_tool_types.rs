use lyi_hir::schema::{
    RawDecl, RawDeclKind, RawField, RawType, RawVariant, Schema, SchemaError, SchemaLimitKind,
    SchemaLimits,
};

// Explicit synthetic-fixture limits, not a default or application profile.
fn limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 8,
        max_fields_per_struct: 8,
        max_variants_per_enum: 8,
        max_payloads_per_variant: 8,
        max_total_members: 32,
        max_name_bytes: 32,
        max_total_name_bytes: 256,
        max_depth: 8,
        max_validation_work: 10_000,
    }
}

fn field(name: &str, ty: RawType) -> RawField {
    RawField {
        name: name.to_owned(),
        ty,
    }
}

fn variant(name: &str, payloads: Vec<RawType>) -> RawVariant {
    RawVariant {
        name: name.to_owned(),
        payloads,
    }
}

fn structure(id: u32, name: &str, fields: Vec<RawField>) -> RawDecl {
    RawDecl {
        id,
        name: name.to_owned(),
        kind: RawDeclKind::Struct(fields),
    }
}

fn enumeration(id: u32, name: &str, variants: Vec<RawVariant>) -> RawDecl {
    RawDecl {
        id,
        name: name.to_owned(),
        kind: RawDeclKind::Enum(variants),
    }
}

fn node(id: u32, references: &[u32]) -> RawDecl {
    structure(
        id,
        &format!("Node{id}"),
        references
            .iter()
            .enumerate()
            .map(|(index, target)| field(&format!("field{index}"), RawType::Named(*target)))
            .collect(),
    )
}

fn chain(length: u32) -> Vec<RawDecl> {
    (1..=length)
        .map(|index| {
            if index == length {
                node(index * 7, &[])
            } else {
                node(index * 7, &[(index + 1) * 7])
            }
        })
        .collect()
}

fn valid(raw: &[RawDecl], configuration: &SchemaLimits) -> Schema {
    match Schema::validate(raw, configuration) {
        Ok(schema) => schema,
        Err(_) => panic!("synthetic schema should validate"),
    }
}

fn error(raw: &[RawDecl], configuration: &SchemaLimits) -> SchemaError {
    match Schema::validate(raw, configuration) {
        Ok(_) => panic!("synthetic schema should be rejected"),
        Err(error) => error,
    }
}

fn assert_limit(raw: &[RawDecl], configuration: &SchemaLimits, expected: SchemaLimitKind) {
    match error(raw, configuration) {
        SchemaError::LimitExceeded { kind } => {
            assert!(std::mem::discriminant(&kind) == std::mem::discriminant(&expected));
        }
        _ => panic!("expected the isolated schema limit"),
    }
}

#[test]
fn empty_schema_accepts_zero_structural_limits() {
    let configuration = SchemaLimits {
        max_declarations: 0,
        max_fields_per_struct: 0,
        max_variants_per_enum: 0,
        max_payloads_per_variant: 0,
        max_total_members: 0,
        max_name_bytes: 0,
        max_total_name_bytes: 0,
        max_depth: 0,
        max_validation_work: 100,
    };
    let schema = valid(&[], &configuration);
    assert!(schema.type_id(0).is_none());
}

#[test]
fn sparse_ids_and_forward_references_keep_declared_layout() {
    let raw = [
        structure(
            900,
            "Container",
            vec![
                field("last", RawType::Named(7)),
                field("first", RawType::String),
                field("enabled", RawType::Bool),
                field("count", RawType::Int),
            ],
        ),
        enumeration(
            7,
            "Outcome",
            vec![
                variant("Second", vec![RawType::Int, RawType::String]),
                variant("First", vec![]),
            ],
        ),
    ];
    let schema = valid(&raw, &limits());
    let container = schema.type_id(900).expect("declared sparse ID");
    let outcome = schema.type_id(7).expect("declared sparse ID");
    assert!(schema.type_id(0).is_none());
    assert!(schema.type_id(1).is_none());
    let declaration = schema.declaration(&container).expect("own ID");
    assert_eq!(declaration.id, 900);
    assert_eq!(declaration.name, "Container");
    match &declaration.kind {
        RawDeclKind::Struct(fields) => {
            assert_eq!(fields[0].name, "last");
            assert_eq!(fields[1].name, "first");
            assert!(matches!(fields[0].ty, RawType::Named(7)));
            assert!(matches!(fields[1].ty, RawType::String));
            assert!(matches!(fields[2].ty, RawType::Bool));
            assert!(matches!(fields[3].ty, RawType::Int));
        }
        _ => panic!("expected original struct layout"),
    }
    match &schema.declaration(&outcome).expect("own ID").kind {
        RawDeclKind::Enum(variants) => {
            assert_eq!(variants[0].name, "Second");
            assert_eq!(variants[1].name, "First");
            assert!(matches!(variants[0].payloads[0], RawType::Int));
            assert!(matches!(variants[0].payloads[1], RawType::String));
            assert!(variants[1].payloads.is_empty());
        }
        _ => panic!("expected original enum layout"),
    }
}

#[test]
fn empty_struct_and_payload_free_variant_are_valid() {
    let schema = valid(
        &[
            structure(3, "Empty", vec![]),
            enumeration(4, "Flag", vec![variant("Off", vec![])]),
        ],
        &limits(),
    );
    assert!(schema.type_id(3).is_some());
    assert!(schema.type_id(4).is_some());
}

#[test]
fn fields_and_variants_use_local_name_spaces() {
    valid(
        &[
            structure(1, "One", vec![field("String", RawType::String)]),
            structure(2, "Two", vec![field("String", RawType::Bool)]),
            enumeration(3, "Three", vec![variant("Int", vec![])]),
            enumeration(4, "Four", vec![variant("Int", vec![])]),
        ],
        &limits(),
    );
}

#[test]
fn validated_schema_owns_an_immutable_input_snapshot() {
    let mut raw = [structure(1, "Original", vec![field("value", RawType::Int)])];
    let schema = valid(&raw, &limits());
    raw[0].name = "Changed".to_owned();
    raw[0].kind = RawDeclKind::Struct(vec![]);
    let id = schema.type_id(1).expect("declared ID");
    let saved = schema.declaration(&id).expect("own ID");
    assert_eq!(saved.name, "Original");
    assert!(matches!(&saved.kind, RawDeclKind::Struct(fields) if fields.len() == 1));
}

#[test]
fn same_shape_with_distinct_ids_remains_nominal() {
    let schema = valid(
        &[
            structure(19, "Point", vec![]),
            structure(23, "Vector", vec![]),
        ],
        &limits(),
    );
    let point = schema.type_id(19).expect("declared ID");
    let vector = schema.type_id(23).expect("declared ID");
    assert!(point != vector);
    assert_eq!(schema.declaration(&point).expect("own ID").name, "Point");
    assert_eq!(schema.declaration(&vector).expect("own ID").name, "Vector");
}

#[test]
fn schema_and_id_clones_preserve_identity() {
    let schema = valid(&[structure(42, "Record", vec![])], &limits());
    let id = schema.type_id(42).expect("declared ID");
    let schema_clone = schema.clone();
    let id_clone = id.clone();
    assert!(id == id_clone);
    assert_eq!(
        schema_clone.declaration(&id).expect("shared identity").id,
        42
    );
    assert_eq!(
        schema.declaration(&id_clone).expect("shared identity").id,
        42
    );
}

#[test]
fn independent_schemas_reject_each_others_identical_ids() {
    let raw = [structure(42, "Record", vec![])];
    let first = valid(&raw, &limits());
    let second = valid(&raw, &limits());
    let first_id = first.type_id(42).expect("declared ID");
    let second_id = second.type_id(42).expect("declared ID");
    assert!(first_id != second_id);
    assert!(matches!(
        first.declaration(&second_id),
        Err(SchemaError::ForeignSchema { type_id: 42 })
    ));
    assert!(matches!(
        second.declaration(&first_id),
        Err(SchemaError::ForeignSchema { type_id: 42 })
    ));
}

#[test]
fn duplicate_type_ids_are_rejected() {
    assert!(matches!(
        error(
            &[
                structure(9, "First", vec![]),
                structure(9, "Second", vec![])
            ],
            &limits()
        ),
        SchemaError::DuplicateTypeId { type_id: 9 }
    ));
}

#[test]
fn duplicate_type_names_are_rejected() {
    assert!(matches!(
        error(
            &[
                structure(9, "Record", vec![]),
                structure(10, "Record", vec![])
            ],
            &limits()
        ),
        SchemaError::DuplicateTypeName { type_id: 10 }
    ));
}

#[test]
fn duplicate_fields_are_rejected_at_the_later_member() {
    assert!(matches!(
        error(
            &[structure(
                1,
                "Record",
                vec![field("item", RawType::Int), field("item", RawType::Bool)]
            )],
            &limits()
        ),
        SchemaError::DuplicateField {
            type_id: 1,
            member_index: 1
        }
    ));
}

#[test]
fn duplicate_variants_are_rejected_at_the_later_member() {
    assert!(matches!(
        error(
            &[enumeration(
                1,
                "Outcome",
                vec![
                    variant("Ready", vec![]),
                    variant("Ready", vec![RawType::Int])
                ]
            )],
            &limits()
        ),
        SchemaError::DuplicateVariant {
            type_id: 1,
            member_index: 1
        }
    ));
}

#[test]
fn empty_enum_is_rejected() {
    assert!(matches!(
        error(&[enumeration(1, "Empty", vec![])], &limits()),
        SchemaError::EmptyEnum { type_id: 1 }
    ));
}

#[test]
fn invalid_type_names_and_reserved_builtins_are_rejected() {
    for name in [
        "",
        "1Bad",
        "a-b",
        "a.b",
        " a",
        "a ",
        "类型",
        "Unit",
        "String",
        "Bool",
        "Int",
        "OptionInt",
        "ResultInt",
    ] {
        assert!(matches!(
            error(&[structure(1, name, vec![])], &limits()),
            SchemaError::InvalidName {
                type_id: 1,
                member_index: None
            }
        ));
    }
}

#[test]
fn valid_ascii_identifier_boundaries_are_accepted() {
    valid(
        &[
            structure(1, "_", vec![field("_9", RawType::Int)]),
            enumeration(2, "aZ09_", vec![variant("Z_0", vec![])]),
        ],
        &limits(),
    );
}

#[test]
fn invalid_field_names_are_rejected() {
    for name in ["", "9field", "bad-name", "字段", "item\n"] {
        assert!(matches!(
            error(
                &[structure(1, "Record", vec![field(name, RawType::Int)])],
                &limits()
            ),
            SchemaError::InvalidName {
                type_id: 1,
                member_index: Some(0)
            }
        ));
    }
}

#[test]
fn invalid_variant_names_are_rejected() {
    for name in ["", "9variant", "bad-name", "变体", "item\t"] {
        assert!(matches!(
            error(
                &[enumeration(1, "Outcome", vec![variant(name, vec![])])],
                &limits()
            ),
            SchemaError::InvalidName {
                type_id: 1,
                member_index: Some(0)
            }
        ));
    }
}

#[test]
fn unknown_field_type_reports_the_reference_location() {
    assert!(matches!(
        error(
            &[structure(
                3,
                "Record",
                vec![field("item", RawType::Named(999))]
            )],
            &limits()
        ),
        SchemaError::UnknownType {
            type_id: 3,
            member_index: 0,
            payload_index: None,
            referenced_id: 999
        }
    ));
}

#[test]
fn unknown_payload_type_reports_the_payload_position() {
    assert!(matches!(
        error(
            &[enumeration(
                3,
                "Outcome",
                vec![variant("Ready", vec![RawType::Int, RawType::Named(999)])]
            )],
            &limits()
        ),
        SchemaError::UnknownType {
            type_id: 3,
            member_index: 0,
            payload_index: Some(1),
            referenced_id: 999
        }
    ));
}

#[test]
fn directly_recursive_struct_is_rejected() {
    assert!(matches!(
        error(&[node(1, &[1])], &limits()),
        SchemaError::RecursiveType { .. }
    ));
}

#[test]
fn indirectly_recursive_structs_are_rejected() {
    assert!(matches!(
        error(&[node(1, &[2]), node(2, &[3]), node(3, &[1])], &limits()),
        SchemaError::RecursiveType { .. }
    ));
}

#[test]
fn enum_payload_cycle_is_rejected() {
    assert!(matches!(
        error(
            &[enumeration(
                1,
                "Cycle",
                vec![variant("Again", vec![RawType::Named(1)])]
            )],
            &limits()
        ),
        SchemaError::RecursiveType { .. }
    ));
}

#[test]
fn mixed_struct_and_enum_cycle_is_rejected() {
    assert!(matches!(
        error(
            &[
                node(1, &[2]),
                enumeration(2, "Cycle", vec![variant("Again", vec![RawType::Named(1)])]),
            ],
            &limits()
        ),
        SchemaError::RecursiveType { .. }
    ));
}

#[test]
fn a_shared_diamond_is_not_a_cycle() {
    let mut configuration = limits();
    configuration.max_depth = 3;
    valid(
        &[node(1, &[2, 3]), node(2, &[4]), node(3, &[4]), node(4, &[])],
        &configuration,
    );
}

#[test]
fn declaration_limit_accepts_n_and_rejects_n_plus_one() {
    let mut configuration = limits();
    configuration.max_declarations = 2;
    valid(&[node(1, &[]), node(2, &[])], &configuration);
    assert_limit(
        &[node(1, &[]), node(2, &[]), node(3, &[])],
        &configuration,
        SchemaLimitKind::Declarations,
    );
}

#[test]
fn field_limit_accepts_n_and_rejects_n_plus_one() {
    let mut configuration = limits();
    configuration.max_fields_per_struct = 2;
    valid(
        &[structure(
            1,
            "Record",
            vec![field("a", RawType::Int), field("b", RawType::Bool)],
        )],
        &configuration,
    );
    assert_limit(
        &[structure(
            1,
            "Record",
            vec![
                field("a", RawType::Int),
                field("b", RawType::Bool),
                field("c", RawType::String),
            ],
        )],
        &configuration,
        SchemaLimitKind::FieldsPerStruct,
    );
}

#[test]
fn variant_limit_accepts_n_and_rejects_n_plus_one() {
    let mut configuration = limits();
    configuration.max_variants_per_enum = 2;
    valid(
        &[enumeration(
            1,
            "Outcome",
            vec![variant("A", vec![]), variant("B", vec![])],
        )],
        &configuration,
    );
    assert_limit(
        &[enumeration(
            1,
            "Outcome",
            vec![
                variant("A", vec![]),
                variant("B", vec![]),
                variant("C", vec![]),
            ],
        )],
        &configuration,
        SchemaLimitKind::VariantsPerEnum,
    );
}

#[test]
fn payload_limit_accepts_n_and_rejects_n_plus_one() {
    let mut configuration = limits();
    configuration.max_payloads_per_variant = 2;
    valid(
        &[enumeration(
            1,
            "Outcome",
            vec![variant("Ready", vec![RawType::Int, RawType::Bool])],
        )],
        &configuration,
    );
    assert_limit(
        &[enumeration(
            1,
            "Outcome",
            vec![variant(
                "Ready",
                vec![RawType::Int, RawType::Bool, RawType::String],
            )],
        )],
        &configuration,
        SchemaLimitKind::PayloadsPerVariant,
    );
}

#[test]
fn total_members_counts_fields_variants_and_payload_slots() {
    let mut configuration = limits();
    configuration.max_total_members = 3;
    valid(
        &[
            structure(
                1,
                "Record",
                vec![field("a", RawType::Int), field("b", RawType::Int)],
            ),
            enumeration(2, "Outcome", vec![variant("Ready", vec![])]),
        ],
        &configuration,
    );
    assert_limit(
        &[
            structure(
                1,
                "Record",
                vec![field("a", RawType::Int), field("b", RawType::Int)],
            ),
            enumeration(2, "Outcome", vec![variant("Ready", vec![RawType::Int])]),
        ],
        &configuration,
        SchemaLimitKind::TotalMembers,
    );
}

#[test]
fn individual_name_byte_limit_covers_type_field_and_variant_names() {
    let mut configuration = limits();
    configuration.max_name_bytes = 3;
    valid(
        &[structure(1, "Abc", vec![field("def", RawType::Int)])],
        &configuration,
    );
    valid(
        &[enumeration(1, "Abc", vec![variant("Def", vec![])])],
        &configuration,
    );
    for raw in [
        structure(1, "Abcd", vec![]),
        structure(1, "Abc", vec![field("defg", RawType::Int)]),
        enumeration(1, "Abc", vec![variant("Defg", vec![])]),
    ] {
        assert_limit(&[raw], &configuration, SchemaLimitKind::NameBytes);
    }
}

#[test]
fn total_name_byte_limit_is_cumulative_across_member_kinds() {
    let mut configuration = limits();
    configuration.max_total_name_bytes = 6;
    valid(
        &[
            structure(1, "Ab", vec![field("a", RawType::Int)]),
            enumeration(2, "Cd", vec![variant("B", vec![])]),
        ],
        &configuration,
    );
    assert_limit(
        &[
            structure(1, "Ab", vec![field("a", RawType::Int)]),
            enumeration(2, "Cd", vec![variant("B", vec![]), variant("C", vec![])]),
        ],
        &configuration,
        SchemaLimitKind::TotalNameBytes,
    );
}

#[test]
fn depth_limit_counts_declarations_on_a_named_path() {
    let mut configuration = limits();
    configuration.max_depth = 3;
    valid(&chain(3), &configuration);
    assert_limit(&chain(4), &configuration, SchemaLimitKind::Depth);
}

#[test]
fn shared_subgraph_longest_path_is_independent_of_declaration_order() {
    for order in [[1, 2, 3, 4], [4, 3, 2, 1], [3, 4, 1, 2]] {
        let raw: Vec<_> = order
            .iter()
            .map(|id| match id {
                1 => node(1, &[4, 2]),
                2 => node(2, &[3]),
                3 => node(3, &[4]),
                4 => node(4, &[]),
                _ => unreachable!(),
            })
            .collect();
        let mut configuration = limits();
        configuration.max_depth = 4;
        valid(&raw, &configuration);
        configuration.max_depth = 3;
        assert_limit(&raw, &configuration, SchemaLimitKind::Depth);
    }
}

#[test]
fn bounded_deep_graph_handles_both_traversal_orders() {
    let mut raw = chain(256);
    let configuration = SchemaLimits {
        max_declarations: 256,
        max_fields_per_struct: 1,
        max_variants_per_enum: 0,
        max_payloads_per_variant: 0,
        max_total_members: 255,
        max_name_bytes: 16,
        max_total_name_bytes: 4_096,
        max_depth: 256,
        max_validation_work: 2_000_000,
    };
    valid(&raw, &configuration);
    raw.reverse();
    valid(&raw, &configuration);
    let shallower = SchemaLimits {
        max_depth: 255,
        ..configuration
    };
    assert_limit(&raw, &shallower, SchemaLimitKind::Depth);
}

fn succeeds_with_work(raw: &[RawDecl], work: u64) -> bool {
    let mut configuration = limits();
    configuration.max_validation_work = work;
    match Schema::validate(raw, &configuration) {
        Ok(_) => true,
        Err(SchemaError::LimitExceeded {
            kind: SchemaLimitKind::ValidationWork,
        }) => false,
        Err(_) => panic!("work fixture failed outside its isolated work budget"),
    }
}

fn minimum_successful_work(raw: &[RawDecl]) -> u64 {
    let mut low = 0;
    let mut high = limits().max_validation_work;
    assert!(succeeds_with_work(raw, high));
    assert!(!succeeds_with_work(raw, low));
    while low < high {
        let middle = low + (high - low) / 2;
        if succeeds_with_work(raw, middle) {
            high = middle;
        } else {
            low = middle + 1;
        }
    }
    low
}

#[test]
fn validation_work_uses_an_observed_exact_acceptance_boundary() {
    let raw = [
        structure(
            91,
            "Container",
            vec![
                field("first", RawType::Named(7)),
                field("second", RawType::Named(7)),
            ],
        ),
        enumeration(
            7,
            "Outcome",
            vec![
                variant(
                    "Present",
                    vec![RawType::String, RawType::Bool, RawType::Int],
                ),
                variant("Absent", vec![]),
            ],
        ),
    ];
    let boundary = minimum_successful_work(&raw);
    assert!(boundary > 0);
    assert!(succeeds_with_work(&raw, boundary));
    assert!(!succeeds_with_work(&raw, boundary - 1));
    assert!(succeeds_with_work(&raw, boundary + 1));
}

#[test]
fn longer_names_require_work_beyond_the_same_declaration_count() {
    let short = [
        structure(1, "A", vec![]),
        structure(2, "B", vec![]),
        structure(3, "C", vec![]),
        structure(4, "D", vec![]),
    ];
    let long = [
        structure(1, "Alphabet", vec![]),
        structure(2, "BravoOne", vec![]),
        structure(3, "CharlieA", vec![]),
        structure(4, "DeltaOne", vec![]),
    ];
    assert!(minimum_successful_work(&long) > minimum_successful_work(&short));
}

#[test]
fn shared_name_prefixes_charge_actual_comparison_work() {
    let different_prefixes = [
        structure(1, "Aaaaaaaa", vec![]),
        structure(2, "Bbbbbbbb", vec![]),
        structure(3, "Cccccccc", vec![]),
        structure(4, "Dddddddd", vec![]),
    ];
    let shared_prefixes = [
        structure(1, "PrefixaA", vec![]),
        structure(2, "PrefixaB", vec![]),
        structure(3, "PrefixaC", vec![]),
        structure(4, "PrefixaD", vec![]),
    ];
    // Equal declaration/member counts and 32 name bytes in each fixture:
    // this isolates comparison prefixes from input length and copy size.
    assert!(
        minimum_successful_work(&shared_prefixes) > minimum_successful_work(&different_prefixes)
    );
}

#[test]
fn zero_work_budget_rejects_nonempty_declarations() {
    let mut configuration = limits();
    configuration.max_validation_work = 0;
    assert_limit(
        &[structure(1, "Empty", vec![])],
        &configuration,
        SchemaLimitKind::ValidationWork,
    );
}

#[test]
fn zero_member_limits_still_allow_an_empty_struct() {
    let mut configuration = limits();
    configuration.max_fields_per_struct = 0;
    configuration.max_total_members = 0;
    valid(&[structure(1, "Empty", vec![])], &configuration);
    assert_limit(
        &[structure(1, "Empty", vec![field("item", RawType::Int)])],
        &configuration,
        SchemaLimitKind::FieldsPerStruct,
    );
}

#[test]
fn a_depth_of_zero_cannot_admit_a_declared_type() {
    let mut configuration = limits();
    configuration.max_depth = 0;
    assert_limit(
        &[structure(1, "Empty", vec![])],
        &configuration,
        SchemaLimitKind::Depth,
    );
}
