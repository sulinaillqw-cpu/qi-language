use lyi_diagnostics::{SourceId, Span};
use lyi_hir::schema::{
    RawDecl, RawDeclKind, RawField, RawType, RawVariant, Schema, SchemaLimits, SchemaTypeId,
};
use lyi_hir::Type;
use lyi_vm::{
    CheckedValue, CheckedValueKind, ValueContext, ValueError, ValueLimitKind, ValueLimits,
};

const EMPTY: u32 = 1;
const LEAF: u32 = 7;
const PAIR: u32 = 19;
const EVENT: u32 = 41;
const ONE: u32 = 2;
const TWO: u32 = 3;
const THREE: u32 = 4;
const TEXT_PAIR: u32 = 5;
const WRAP: u32 = 6;
const OTHER_EMPTY: u32 = 9;

// Explicit small fixture policies; these are not application defaults.
fn limits() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 32,
        max_logical_nodes: 128,
        max_logical_slots: 128,
        max_logical_string_bytes: 128,
        max_depth: 64,
        max_stored_nodes: 256,
        max_stored_slots: 256,
        max_stored_string_bytes: 1_024,
        max_reference_copies: 512,
        max_work: 100_000,
    }
}

fn schema_limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 64,
        max_fields_per_struct: 8,
        max_variants_per_enum: 8,
        max_payloads_per_variant: 8,
        max_total_members: 128,
        max_name_bytes: 32,
        max_total_name_bytes: 4_096,
        max_depth: 64,
        max_validation_work: 100_000,
    }
}

fn field(name: &str, ty: RawType) -> RawField {
    RawField {
        name: name.to_owned(),
        ty,
    }
}

fn structure(id: u32, name: &str, fields: Vec<RawField>) -> RawDecl {
    RawDecl {
        id,
        name: name.to_owned(),
        kind: RawDeclKind::Struct(fields),
    }
}

fn schema() -> Schema {
    Schema::validate(
        &[
            structure(EMPTY, "Empty", vec![]),
            structure(
                LEAF,
                "Leaf",
                vec![
                    field("text", RawType::String),
                    field("number", RawType::Int),
                    field("flag", RawType::Bool),
                ],
            ),
            structure(
                PAIR,
                "Pair",
                vec![
                    field("left", RawType::Named(LEAF)),
                    field("right", RawType::Named(LEAF)),
                ],
            ),
            RawDecl {
                id: EVENT,
                name: "Event".to_owned(),
                kind: RawDeclKind::Enum(vec![
                    RawVariant {
                        name: "Idle".to_owned(),
                        payloads: vec![],
                    },
                    RawVariant {
                        name: "Present".to_owned(),
                        payloads: vec![RawType::Named(LEAF), RawType::Int],
                    },
                ]),
            },
            structure(ONE, "One", vec![field("a", RawType::Int)]),
            structure(
                TWO,
                "Two",
                vec![field("a", RawType::Int), field("b", RawType::Int)],
            ),
            structure(
                THREE,
                "Three",
                vec![
                    field("a", RawType::Int),
                    field("b", RawType::Int),
                    field("c", RawType::Int),
                ],
            ),
            structure(
                TEXT_PAIR,
                "TextPair",
                vec![field("a", RawType::String), field("b", RawType::String)],
            ),
            structure(WRAP, "Wrap", vec![field("item", RawType::Named(LEAF))]),
            structure(OTHER_EMPTY, "OtherEmpty", vec![]),
        ],
        &schema_limits(),
    )
    .expect("synthetic declarations are valid")
}

fn id(schema: &Schema, raw: u32) -> SchemaTypeId {
    schema.type_id(raw).expect("fixture declaration exists")
}

fn context(schema: &Schema) -> ValueContext {
    ValueContext::new(schema.clone(), limits())
}

fn leaf(ctx: &mut ValueContext, schema: &Schema, text: &str) -> CheckedValue {
    let text = ctx.string(text).expect("fixture string");
    let number = ctx.integer(7).expect("fixture integer");
    let flag = ctx.boolean(true).expect("fixture boolean");
    ctx.structure(&id(schema, LEAF), &[text, number, flag])
        .expect("fixture leaf")
}

fn metrics(value: &CheckedValue) -> (usize, usize, usize, usize, usize) {
    let metric = value.metrics();
    (
        metric.logical_nodes,
        metric.logical_slots,
        metric.logical_string_bytes,
        metric.depth,
        metric.largest_string_bytes,
    )
}

fn resources(ctx: &ValueContext) -> (u64, u64, u64, u64) {
    let usage = ctx.usage();
    (
        usage.stored_nodes,
        usage.stored_slots,
        usage.stored_string_bytes,
        usage.reference_copies,
    )
}

fn error<T>(result: Result<T, ValueError>) -> ValueError {
    match result {
        Ok(_) => panic!("fixture operation should fail"),
        Err(error) => error,
    }
}

fn assert_limit<T>(result: Result<T, ValueError>, expected: ValueLimitKind) {
    match error(result) {
        ValueError::LimitExceeded { kind } => {
            assert!(std::mem::discriminant(&kind) == std::mem::discriminant(&expected));
        }
        _ => panic!("expected the isolated value limit"),
    }
}

#[test]
fn scalar_kinds_values_and_metrics_are_preserved() {
    let schema = schema();
    let mut ctx = context(&schema);
    for expected in [i64::MIN, 0, i64::MAX] {
        let value = ctx.integer(expected).unwrap();
        assert!(matches!(value.kind(), CheckedValueKind::Int));
        assert_eq!(ctx.as_int(&value).unwrap(), expected);
        assert_eq!(metrics(&value), (1, 0, 0, 1, 0));
        assert!(value.nominal_type().is_none());
    }
    for expected in [false, true] {
        let value = ctx.boolean(expected).unwrap();
        assert!(matches!(value.kind(), CheckedValueKind::Bool));
        assert_eq!(ctx.as_bool(&value).unwrap(), expected);
        assert_eq!(metrics(&value), (1, 0, 0, 1, 0));
        assert!(value.nominal_type().is_none());
    }
}

#[test]
fn string_metrics_use_utf8_bytes_and_the_read_borrows_the_value() {
    let schema = schema();
    let mut ctx = context(&schema);
    let value = ctx.string("你🙂a").unwrap();
    assert!(matches!(value.kind(), CheckedValueKind::String));
    assert_eq!(metrics(&value), (1, 0, 8, 1, 8));
    assert!(value.nominal_type().is_none());
    let borrowed = ctx.as_string(&value).unwrap();
    // A successful read must not keep the context mutably borrowed.
    let number = ctx.integer(11).unwrap();
    assert_eq!(borrowed, "你🙂a");
    assert_eq!(ctx.as_int(&number).unwrap(), 11);
}

#[test]
fn empty_string_still_has_one_node_and_depth_one() {
    let schema = schema();
    let mut ctx = context(&schema);
    let value = ctx.string("").unwrap();
    assert_eq!(metrics(&value), (1, 0, 0, 1, 0));
    assert_eq!(ctx.as_string(&value).unwrap(), "");
    assert_eq!(resources(&ctx), (1, 0, 0, 0));
}

#[test]
fn empty_struct_and_payload_free_enum_keep_nominal_types() {
    let schema = schema();
    let mut ctx = context(&schema);
    let empty_id = id(&schema, EMPTY);
    let event_id = id(&schema, EVENT);
    let empty = ctx.structure(&empty_id, &[]).unwrap();
    let idle = ctx.enumeration(&event_id, 0, &[]).unwrap();
    assert!(matches!(empty.kind(), CheckedValueKind::Struct));
    assert!(matches!(idle.kind(), CheckedValueKind::Enum));
    assert!(empty.nominal_type().unwrap() == &empty_id);
    assert!(idle.nominal_type().unwrap() == &event_id);
    assert_eq!(metrics(&empty), (1, 0, 0, 1, 0));
    assert_eq!(metrics(&idle), (1, 0, 0, 1, 0));
    assert_eq!(ctx.variant(&idle).unwrap(), 0);
    assert_eq!(resources(&ctx), (2, 0, 0, 0));
}

#[test]
fn struct_fields_keep_declaration_order_and_read_only_contents() {
    let schema = schema();
    let mut ctx = context(&schema);
    let value = leaf(&mut ctx, &schema, "abc");
    assert_eq!(metrics(&value), (4, 3, 3, 2, 3));
    let text = ctx.field(&value, 0).unwrap();
    let number = ctx.field(&value, 1).unwrap();
    let flag = ctx.field(&value, 2).unwrap();
    assert_eq!(ctx.as_string(&text).unwrap(), "abc");
    assert_eq!(ctx.as_int(&number).unwrap(), 7);
    assert!(ctx.as_bool(&flag).unwrap());
    assert_eq!(metrics(&value), (4, 3, 3, 2, 3));
}

#[test]
fn enum_variant_and_payload_order_are_explicit() {
    let schema = schema();
    let mut ctx = context(&schema);
    let item = leaf(&mut ctx, &schema, "abc");
    let number = ctx.integer(-9).unwrap();
    let event = ctx
        .enumeration(&id(&schema, EVENT), 1, &[item, number])
        .unwrap();
    assert_eq!(ctx.variant(&event).unwrap(), 1);
    assert_eq!(metrics(&event), (6, 5, 3, 3, 3));
    let nested = ctx.payload(&event, 0).unwrap();
    let count = ctx.payload(&event, 1).unwrap();
    assert!(nested.nominal_type().unwrap() == &id(&schema, LEAF));
    assert_eq!(ctx.as_int(&count).unwrap(), -9);
}

#[test]
fn constructors_reject_the_wrong_declaration_kind() {
    let schema = schema();
    let mut ctx = context(&schema);
    assert!(matches!(
        error(ctx.structure(&id(&schema, EVENT), &[])),
        ValueError::WrongKind {
            expected: CheckedValueKind::Struct,
            actual: CheckedValueKind::Enum
        }
    ));
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EMPTY), 0, &[])),
        ValueError::WrongKind {
            expected: CheckedValueKind::Enum,
            actual: CheckedValueKind::Struct
        }
    ));
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn scalar_and_aggregate_accessors_reject_wrong_kinds() {
    let schema = schema();
    let mut ctx = context(&schema);
    let integer = ctx.integer(1).unwrap();
    let text = ctx.string("x").unwrap();
    let empty = ctx.structure(&id(&schema, EMPTY), &[]).unwrap();
    assert!(matches!(
        error(ctx.as_string(&integer)),
        ValueError::WrongKind {
            expected: CheckedValueKind::String,
            actual: CheckedValueKind::Int
        }
    ));
    assert!(matches!(
        error(ctx.as_bool(&integer)),
        ValueError::WrongKind {
            expected: CheckedValueKind::Bool,
            actual: CheckedValueKind::Int
        }
    ));
    assert!(matches!(
        error(ctx.as_int(&text)),
        ValueError::WrongKind {
            expected: CheckedValueKind::Int,
            actual: CheckedValueKind::String
        }
    ));
    assert!(matches!(
        error(ctx.field(&integer, 0)),
        ValueError::WrongKind {
            expected: CheckedValueKind::Struct,
            actual: CheckedValueKind::Int
        }
    ));
    assert!(matches!(
        error(ctx.variant(&empty)),
        ValueError::WrongKind {
            expected: CheckedValueKind::Enum,
            actual: CheckedValueKind::Struct
        }
    ));
    assert!(matches!(
        error(ctx.payload(&empty, 0)),
        ValueError::WrongKind {
            expected: CheckedValueKind::Enum,
            actual: CheckedValueKind::Struct
        }
    ));
}

#[test]
fn exact_struct_field_count_is_required() {
    let schema = schema();
    let mut ctx = context(&schema);
    let integer = ctx.integer(1).unwrap();
    assert!(matches!(
        error(ctx.structure(&id(&schema, TWO), &[integer.clone()])),
        ValueError::FieldCount {
            expected: 2,
            actual: 1
        }
    ));
    assert!(matches!(
        error(ctx.structure(
            &id(&schema, TWO),
            &[integer.clone(), integer.clone(), integer]
        )),
        ValueError::FieldCount {
            expected: 2,
            actual: 3
        }
    ));
}

#[test]
fn every_struct_field_type_is_checked_at_its_position() {
    let schema = schema();
    let mut ctx = context(&schema);
    let text = ctx.string("x").unwrap();
    let number = ctx.integer(1).unwrap();
    let flag = ctx.boolean(true).unwrap();
    for (index, values) in [
        (0, vec![number.clone(), number.clone(), flag.clone()]),
        (1, vec![text.clone(), flag.clone(), flag.clone()]),
        (2, vec![text.clone(), number.clone(), text.clone()]),
    ] {
        assert!(
            matches!(error(ctx.structure(&id(&schema, LEAF), &values)), ValueError::TypeMismatch { index: actual } if actual == index)
        );
    }
}

#[test]
fn invalid_variant_index_is_rejected_before_payload_shape() {
    let schema = schema();
    let mut ctx = context(&schema);
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EVENT), 2, &[])),
        ValueError::VariantOutOfBounds { index: 2 }
    ));
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EVENT), usize::MAX, &[])),
        ValueError::VariantOutOfBounds { index: usize::MAX }
    ));
}

#[test]
fn exact_enum_payload_count_is_required() {
    let schema = schema();
    let mut ctx = context(&schema);
    let item = leaf(&mut ctx, &schema, "x");
    let number = ctx.integer(1).unwrap();
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EVENT), 1, &[item.clone()])),
        ValueError::PayloadCount {
            expected: 2,
            actual: 1
        }
    ));
    assert!(matches!(
        error(ctx.enumeration(
            &id(&schema, EVENT),
            1,
            &[item, number.clone(), number.clone()]
        )),
        ValueError::PayloadCount {
            expected: 2,
            actual: 3
        }
    ));
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EVENT), 0, &[number])),
        ValueError::PayloadCount {
            expected: 0,
            actual: 1
        }
    ));
}

#[test]
fn every_enum_payload_type_is_checked_at_its_position() {
    let schema = schema();
    let mut ctx = context(&schema);
    let item = leaf(&mut ctx, &schema, "x");
    let number = ctx.integer(1).unwrap();
    let flag = ctx.boolean(false).unwrap();
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EVENT), 1, &[number.clone(), number])),
        ValueError::TypeMismatch { index: 0 }
    ));
    assert!(matches!(
        error(ctx.enumeration(&id(&schema, EVENT), 1, &[item, flag])),
        ValueError::TypeMismatch { index: 1 }
    ));
}

#[test]
fn field_and_payload_bounds_do_not_publish_copies() {
    let schema = schema();
    let mut ctx = context(&schema);
    let item = leaf(&mut ctx, &schema, "x");
    let count = ctx.integer(1).unwrap();
    let event = ctx
        .enumeration(&id(&schema, EVENT), 1, &[item.clone(), count])
        .unwrap();
    let before = resources(&ctx);
    assert!(matches!(
        error(ctx.field(&item, 3)),
        ValueError::FieldOutOfBounds { index: 3 }
    ));
    assert!(matches!(
        error(ctx.field(&item, usize::MAX)),
        ValueError::FieldOutOfBounds { index: usize::MAX }
    ));
    assert!(matches!(
        error(ctx.payload(&event, 2)),
        ValueError::PayloadOutOfBounds { index: 2 }
    ));
    assert!(matches!(
        error(ctx.payload(&event, usize::MAX)),
        ValueError::PayloadOutOfBounds { index: usize::MAX }
    ));
    assert_eq!(resources(&ctx), before);
}

#[test]
fn same_text_revalidated_schema_cannot_supply_root_type_ids() {
    let local = schema();
    let foreign = schema();
    let mut ctx = context(&local);
    assert!(matches!(
        error(ctx.structure(&id(&foreign, EMPTY), &[])),
        ValueError::ForeignSchema
    ));
    assert!(matches!(
        error(ctx.enumeration(&id(&foreign, EVENT), 0, &[])),
        ValueError::ForeignSchema
    ));
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn foreign_named_values_are_rejected_inside_structs_and_enums() {
    let local = schema();
    let foreign = schema();
    let mut foreign_ctx = context(&foreign);
    let foreign_item = leaf(&mut foreign_ctx, &foreign, "same text");
    let mut ctx = context(&local);
    let local_item = leaf(&mut ctx, &local, "same text");
    let number = ctx.integer(1).unwrap();
    let before = resources(&ctx);
    assert!(matches!(
        error(ctx.structure(&id(&local, PAIR), &[local_item, foreign_item.clone()])),
        ValueError::ForeignSchema
    ));
    assert!(matches!(
        error(ctx.enumeration(&id(&local, EVENT), 1, &[foreign_item, number])),
        ValueError::ForeignSchema
    ));
    assert_eq!(resources(&ctx), before);
}

#[test]
fn same_schema_different_named_type_is_not_shape_compatible() {
    let schema = Schema::validate(
        &[
            structure(EMPTY, "Expected", vec![]),
            structure(OTHER_EMPTY, "Other", vec![]),
            structure(
                WRAP,
                "Container",
                vec![field("item", RawType::Named(EMPTY))],
            ),
        ],
        &schema_limits(),
    )
    .unwrap();
    let mut ctx = context(&schema);
    let expected = ctx.structure(&id(&schema, EMPTY), &[]).unwrap();
    let wrong = ctx.structure(&id(&schema, OTHER_EMPTY), &[]).unwrap();
    assert_eq!(expected.kind(), wrong.kind());
    assert_eq!(metrics(&expected), metrics(&wrong));
    ctx.structure(&id(&schema, WRAP), &[expected]).unwrap();
    let before = resources(&ctx);
    assert!(matches!(
        error(ctx.structure(&id(&schema, WRAP), &[wrong])),
        ValueError::TypeMismatch { index: 0 }
    ));
    assert_eq!(resources(&ctx), before);
}

#[test]
fn foreign_values_fail_copy_and_read_before_wrong_kind_or_index_checks() {
    let local = schema();
    let foreign = schema();
    let mut foreign_ctx = context(&foreign);
    let item = leaf(&mut foreign_ctx, &foreign, "x");
    let number = foreign_ctx.integer(1).unwrap();
    let event = foreign_ctx
        .enumeration(&id(&foreign, EVENT), 1, &[item.clone(), number])
        .unwrap();
    let mut ctx = context(&local);
    assert!(matches!(error(ctx.copy(&item)), ValueError::ForeignSchema));
    assert!(matches!(
        error(ctx.field(&item, 0)),
        ValueError::ForeignSchema
    ));
    assert!(matches!(
        error(ctx.payload(&event, 0)),
        ValueError::ForeignSchema
    ));
    assert!(matches!(
        error(ctx.variant(&event)),
        ValueError::ForeignSchema
    ));
    assert!(matches!(
        error(ctx.as_int(&item)),
        ValueError::ForeignSchema
    ));
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn scalar_values_can_cross_schema_contexts_without_rebuilding_storage() {
    let source_schema = schema();
    let target_schema = schema();
    let mut source = context(&source_schema);
    let text = source.string("abc").unwrap();
    let number = source.integer(9).unwrap();
    let flag = source.boolean(true).unwrap();
    let mut target = context(&target_schema);
    assert_eq!(target.as_string(&text).unwrap(), "abc");
    assert_eq!(target.as_int(&number).unwrap(), 9);
    assert!(target.as_bool(&flag).unwrap());
    let record = target
        .structure(&id(&target_schema, LEAF), &[text, number, flag])
        .unwrap();
    assert_eq!(metrics(&record), (4, 3, 3, 2, 3));
    assert_eq!(resources(&target), (1, 3, 0, 3));
}

#[test]
fn ordinary_clone_is_external_sharing_and_does_not_use_context_budget() {
    let schema = schema();
    let mut ctx = context(&schema);
    let value = ctx.string("你好").unwrap();
    let before = ctx.usage();
    let cloned = value.clone();
    assert_eq!(
        resources(&ctx),
        (
            before.stored_nodes,
            before.stored_slots,
            before.stored_string_bytes,
            before.reference_copies
        )
    );
    assert_eq!(ctx.usage().work, before.work);
    let original_text = ctx.as_string(&value).unwrap();
    let cloned_text = ctx.as_string(&cloned).unwrap();
    assert!(std::ptr::eq(original_text.as_ptr(), cloned_text.as_ptr()));
    assert_eq!(metrics(&value), metrics(&cloned));
}

#[test]
fn metered_copy_charges_one_reference_without_new_storage() {
    let schema = schema();
    let mut ctx = context(&schema);
    let value = ctx.string("abc").unwrap();
    let before = ctx.usage();
    let copied = ctx.copy(&value).unwrap();
    assert_eq!(
        resources(&ctx),
        (
            before.stored_nodes,
            before.stored_slots,
            before.stored_string_bytes,
            before.reference_copies + 1
        )
    );
    assert_eq!(ctx.usage().work - before.work, 4);
    assert_eq!(metrics(&copied), metrics(&value));
}

#[test]
fn field_and_payload_return_only_metered_shared_references() {
    let schema = schema();
    let mut ctx = context(&schema);
    let item = leaf(&mut ctx, &schema, "abc");
    let number = ctx.integer(9).unwrap();
    let event = ctx
        .enumeration(&id(&schema, EVENT), 1, &[item.clone(), number])
        .unwrap();
    let before = ctx.usage();
    let copied_field = ctx.field(&item, 1).unwrap();
    let copied_payload = ctx.payload(&event, 0).unwrap();
    assert!(matches!(copied_field.kind(), CheckedValueKind::Int));
    assert_eq!(metrics(&copied_payload), metrics(&item));
    assert_eq!(
        resources(&ctx),
        (
            before.stored_nodes,
            before.stored_slots,
            before.stored_string_bytes,
            before.reference_copies + 2
        )
    );
    assert_eq!(ctx.usage().work - before.work, 12);
}

#[test]
fn borrowed_reads_and_variant_queries_do_not_copy_references_or_storage() {
    let schema = schema();
    let mut ctx = context(&schema);
    let text = ctx.string("abc").unwrap();
    let number = ctx.integer(9).unwrap();
    let flag = ctx.boolean(true).unwrap();
    let event = ctx.enumeration(&id(&schema, EVENT), 0, &[]).unwrap();
    let before = resources(&ctx);
    let work = ctx.usage().work;
    assert_eq!(ctx.as_string(&text).unwrap(), "abc");
    assert_eq!(ctx.as_int(&number).unwrap(), 9);
    assert!(ctx.as_bool(&flag).unwrap());
    assert_eq!(ctx.variant(&event).unwrap(), 0);
    assert_eq!(resources(&ctx), before);
    assert_eq!(ctx.usage().work - work, 12);
}

#[test]
fn shared_subtrees_count_each_logical_occurrence_like_independent_subtrees() {
    let schema = schema();
    let mut shared_ctx = context(&schema);
    let item = leaf(&mut shared_ctx, &schema, "abc");
    let shared = shared_ctx
        .structure(&id(&schema, PAIR), &[item.clone(), item])
        .unwrap();
    let mut distinct_ctx = context(&schema);
    let left = leaf(&mut distinct_ctx, &schema, "abc");
    let right = leaf(&mut distinct_ctx, &schema, "abc");
    let distinct = distinct_ctx
        .structure(&id(&schema, PAIR), &[left, right])
        .unwrap();
    assert_eq!(metrics(&shared), (9, 8, 6, 3, 3));
    assert_eq!(metrics(&shared), metrics(&distinct));
    assert_eq!(resources(&shared_ctx), (5, 5, 3, 5));
    assert_eq!(resources(&distinct_ctx), (9, 8, 6, 8));
}

#[test]
fn successful_operations_follow_the_registered_work_table() {
    let schema = schema();
    let mut ctx = context(&schema);
    let mut before = ctx.usage().work;
    let number = ctx.integer(1).unwrap();
    assert_eq!(ctx.usage().work - before, 4);
    before = ctx.usage().work;
    ctx.boolean(true).unwrap();
    assert_eq!(ctx.usage().work - before, 4);
    before = ctx.usage().work;
    ctx.string("你🙂a").unwrap();
    assert_eq!(ctx.usage().work - before, 13); // 5 + eight UTF-8 bytes.
    before = ctx.usage().work;
    ctx.structure(&id(&schema, EMPTY), &[]).unwrap();
    assert_eq!(ctx.usage().work - before, 7);
    before = ctx.usage().work;
    ctx.structure(&id(&schema, TWO), &[number.clone(), number])
        .unwrap();
    assert_eq!(ctx.usage().work - before, 13); // 7 + 3 * two direct members.
    before = ctx.usage().work;
    ctx.enumeration(&id(&schema, EVENT), 0, &[]).unwrap();
    assert_eq!(ctx.usage().work - before, 7);
}

#[test]
fn aggregate_work_uses_direct_members_not_the_size_of_shared_subtrees() {
    let schema = schema();
    let mut ctx = context(&schema);
    let number = ctx.integer(1).unwrap();
    let item = leaf(&mut ctx, &schema, "abc");
    let before = ctx.usage().work;
    let flat = ctx
        .structure(&id(&schema, TWO), &[number.clone(), number])
        .unwrap();
    let flat_work = ctx.usage().work - before;
    let before = ctx.usage().work;
    let nested = ctx
        .structure(&id(&schema, PAIR), &[item.clone(), item])
        .unwrap();
    let nested_work = ctx.usage().work - before;
    assert_eq!(flat_work, 13);
    assert_eq!(nested_work, flat_work);
    assert!(nested.metrics().logical_nodes > flat.metrics().logical_nodes);
}

#[test]
fn single_string_byte_limit_accepts_n_and_rejects_n_plus_one() {
    let schema = schema();
    let mut policy = limits();
    policy.max_string_bytes = 8;
    let mut ctx = ValueContext::new(schema, policy);
    ctx.string("你🙂a").unwrap();
    let before = resources(&ctx);
    assert_limit(ctx.string("你🙂ab"), ValueLimitKind::StringBytes);
    assert_eq!(resources(&ctx), before);
}

#[test]
fn logical_node_limit_accepts_n_and_rejects_n_plus_one() {
    let schema = schema();
    let mut policy = limits();
    policy.max_logical_nodes = 3;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let number = ctx.integer(1).unwrap();
    let accepted = ctx
        .structure(&id(&schema, TWO), &[number.clone(), number.clone()])
        .unwrap();
    assert_eq!(accepted.metrics().logical_nodes, 3);
    let before = resources(&ctx);
    assert_limit(
        ctx.structure(
            &id(&schema, THREE),
            &[number.clone(), number.clone(), number],
        ),
        ValueLimitKind::LogicalNodes,
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn logical_slot_limit_accepts_n_and_rejects_n_plus_one() {
    let schema = schema();
    let mut policy = limits();
    policy.max_logical_slots = 2;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let number = ctx.integer(1).unwrap();
    let accepted = ctx
        .structure(&id(&schema, TWO), &[number.clone(), number.clone()])
        .unwrap();
    assert_eq!(accepted.metrics().logical_slots, 2);
    let before = resources(&ctx);
    assert_limit(
        ctx.structure(
            &id(&schema, THREE),
            &[number.clone(), number.clone(), number],
        ),
        ValueLimitKind::LogicalSlots,
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn logical_string_bytes_accumulate_even_when_individual_strings_fit() {
    let schema = schema();
    let mut policy = limits();
    policy.max_logical_string_bytes = 8;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let first = ctx.string("你").unwrap();
    let second = ctx.string("hello").unwrap();
    let longer = ctx.string("hello!").unwrap();
    let accepted = ctx
        .structure(&id(&schema, TEXT_PAIR), &[first.clone(), second])
        .unwrap();
    assert_eq!(accepted.metrics().logical_string_bytes, 8);
    let before = resources(&ctx);
    assert_limit(
        ctx.structure(&id(&schema, TEXT_PAIR), &[first, longer]),
        ValueLimitKind::LogicalStringBytes,
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn value_depth_limit_counts_the_aggregate_root() {
    let schema = schema();
    let mut policy = limits();
    policy.max_depth = 2;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let item = leaf(&mut ctx, &schema, "abc");
    assert_eq!(item.metrics().depth, 2);
    let before = resources(&ctx);
    assert_limit(
        ctx.structure(&id(&schema, WRAP), &[item]),
        ValueLimitKind::Depth,
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn shared_children_do_not_evade_the_parent_logical_node_limit() {
    let schema = schema();
    let mut source = context(&schema);
    let item = leaf(&mut source, &schema, "abc");
    let mut policy = limits();
    policy.max_logical_nodes = 8;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    assert_limit(
        ctx.structure(&id(&schema, PAIR), &[item.clone(), item]),
        ValueLimitKind::LogicalNodes,
    );
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn strict_copy_rechecks_every_cached_per_value_metric() {
    let schema = schema();
    let mut source = context(&schema);
    let item = leaf(&mut source, &schema, "你🙂a");
    for kind in [
        ValueLimitKind::StringBytes,
        ValueLimitKind::LogicalNodes,
        ValueLimitKind::LogicalSlots,
        ValueLimitKind::LogicalStringBytes,
        ValueLimitKind::Depth,
    ] {
        let mut policy = limits();
        match kind {
            ValueLimitKind::StringBytes => policy.max_string_bytes = 7,
            ValueLimitKind::LogicalNodes => policy.max_logical_nodes = 3,
            ValueLimitKind::LogicalSlots => policy.max_logical_slots = 2,
            ValueLimitKind::LogicalStringBytes => policy.max_logical_string_bytes = 7,
            ValueLimitKind::Depth => policy.max_depth = 1,
            _ => unreachable!(),
        }
        let mut target = ValueContext::new(schema.clone(), policy);
        assert_limit(target.copy(&item), kind);
        assert_eq!(resources(&target), (0, 0, 0, 0));
    }
}

#[test]
fn field_access_checks_the_whole_parent_before_copying_a_small_child() {
    let schema = schema();
    let mut source = context(&schema);
    let item = leaf(&mut source, &schema, "你🙂a");
    let mut policy = limits();
    policy.max_string_bytes = 7;
    let mut target = ValueContext::new(schema, policy);
    // Field 1 is an Int, but the parent contains an eight-byte String.
    assert_limit(target.field(&item, 1), ValueLimitKind::StringBytes);
    assert_eq!(resources(&target), (0, 0, 0, 0));
}

#[test]
fn payload_access_checks_the_whole_parent_before_copying_a_small_child() {
    let schema = schema();
    let mut source = context(&schema);
    let item = leaf(&mut source, &schema, "你🙂a");
    let number = source.integer(1).unwrap();
    let event = source
        .enumeration(&id(&schema, EVENT), 1, &[item, number])
        .unwrap();
    let mut policy = limits();
    policy.max_string_bytes = 7;
    let mut target = ValueContext::new(schema, policy);
    assert_limit(target.payload(&event, 1), ValueLimitKind::StringBytes);
    assert_eq!(resources(&target), (0, 0, 0, 0));
}

#[test]
fn scalar_import_checks_the_receiving_context_limits() {
    let source_schema = schema();
    let target_schema = schema();
    let mut source = context(&source_schema);
    let text = source.string("你🙂a").unwrap();
    let mut policy = limits();
    policy.max_string_bytes = 7;
    let mut target = ValueContext::new(target_schema, policy);
    assert_limit(target.copy(&text), ValueLimitKind::StringBytes);
    assert_limit(target.as_string(&text), ValueLimitKind::StringBytes);
    assert_eq!(resources(&target), (0, 0, 0, 0));
}

#[test]
fn stored_nodes_accumulate_and_drop_does_not_refund_them() {
    let schema = schema();
    let mut policy = limits();
    policy.max_stored_nodes = 2;
    let mut ctx = ValueContext::new(schema, policy);
    let first = ctx.integer(1).unwrap();
    ctx.boolean(true).unwrap();
    assert_eq!(resources(&ctx), (2, 0, 0, 0));
    drop(first);
    let before = resources(&ctx);
    assert_limit(ctx.integer(2), ValueLimitKind::StoredNodes);
    assert_eq!(resources(&ctx), before);
}

#[test]
fn stored_slots_accumulate_across_distinct_constructions() {
    let schema = schema();
    let mut source = context(&schema);
    let number = source.integer(1).unwrap();
    let mut policy = limits();
    policy.max_stored_slots = 3;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    ctx.structure(&id(&schema, TWO), &[number.clone(), number.clone()])
        .unwrap();
    ctx.structure(&id(&schema, ONE), &[number.clone()]).unwrap();
    assert_eq!(resources(&ctx), (2, 3, 0, 3));
    let before = resources(&ctx);
    assert_limit(
        ctx.structure(&id(&schema, ONE), &[number]),
        ValueLimitKind::StoredSlots,
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn stored_string_bytes_accumulate_across_individually_small_strings() {
    let schema = schema();
    let mut policy = limits();
    policy.max_stored_string_bytes = 8;
    let mut ctx = ValueContext::new(schema, policy);
    ctx.string("你").unwrap();
    ctx.string("hello").unwrap();
    assert_eq!(resources(&ctx), (2, 0, 8, 0));
    let before = resources(&ctx);
    assert_limit(ctx.string("a"), ValueLimitKind::StoredStringBytes);
    assert_eq!(resources(&ctx), before);
}

#[test]
fn reference_copies_accumulate_across_construction_copy_and_field_access() {
    let schema = schema();
    let mut source = context(&schema);
    let number = source.integer(1).unwrap();
    let mut policy = limits();
    policy.max_reference_copies = 3;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let parent = ctx
        .structure(&id(&schema, TWO), &[number.clone(), number.clone()])
        .unwrap();
    ctx.copy(&number).unwrap();
    assert_eq!(resources(&ctx), (1, 2, 0, 3));
    let before = resources(&ctx);
    assert_limit(ctx.field(&parent, 0), ValueLimitKind::ReferenceCopies);
    assert_eq!(resources(&ctx), before);
}

#[test]
fn initial_result_handle_does_not_use_a_reference_copy() {
    let schema = schema();
    let mut policy = limits();
    policy.max_reference_copies = 0;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let integer = ctx.integer(1).unwrap();
    ctx.structure(&id(&schema, EMPTY), &[]).unwrap();
    assert_eq!(resources(&ctx), (2, 0, 0, 0));
    assert_limit(ctx.copy(&integer), ValueLimitKind::ReferenceCopies);
    assert_eq!(resources(&ctx), (2, 0, 0, 0));
}

#[test]
fn work_limit_accumulates_without_reset_between_operations() {
    let schema = schema();
    let mut policy = limits();
    policy.max_work = 8;
    let mut ctx = ValueContext::new(schema, policy);
    ctx.integer(1).unwrap();
    ctx.boolean(true).unwrap();
    assert_eq!(ctx.usage().work, 8);
    assert_limit(ctx.integer(2), ValueLimitKind::Work);
    assert_eq!(ctx.usage().work, 8);
    assert_eq!(resources(&ctx), (2, 0, 0, 0));
}

#[test]
fn string_work_boundary_checks_copy_cost_before_publication() {
    let schema = schema();
    let mut exact = limits();
    exact.max_work = 13;
    let mut accepted = ValueContext::new(schema.clone(), exact);
    accepted.string("你🙂a").unwrap();
    assert_eq!(accepted.usage().work, 13);
    let mut short = limits();
    short.max_work = 12;
    let mut rejected = ValueContext::new(schema, short);
    assert_limit(rejected.string("你🙂a"), ValueLimitKind::Work);
    assert!(rejected.usage().work > 0);
    assert!(rejected.usage().work <= 12);
    assert_eq!(resources(&rejected), (0, 0, 0, 0));
}

#[test]
fn aggregate_work_boundary_never_partially_commits_storage_or_references() {
    let schema = schema();
    let mut source = context(&schema);
    let number = source.integer(1).unwrap();
    let number_metrics = metrics(&number);
    let mut exact = limits();
    exact.max_work = 13;
    let mut accepted = ValueContext::new(schema.clone(), exact);
    accepted
        .structure(&id(&schema, TWO), &[number.clone(), number.clone()])
        .unwrap();
    assert_eq!(accepted.usage().work, 13);
    assert_eq!(resources(&accepted), (1, 2, 0, 2));
    let mut short = limits();
    short.max_work = 12;
    let mut rejected = ValueContext::new(schema.clone(), short);
    assert_limit(
        rejected.structure(&id(&schema, TWO), &[number.clone(), number.clone()]),
        ValueLimitKind::Work,
    );
    assert!(rejected.usage().work > 0);
    assert!(rejected.usage().work <= 12);
    assert_eq!(resources(&rejected), (0, 0, 0, 0));
    assert_eq!(metrics(&number), number_metrics);
}

#[test]
fn semantic_failures_preserve_resources_and_do_not_refund_spent_work() {
    let schema = schema();
    let mut ctx = context(&schema);
    let number = ctx.integer(1).unwrap();
    let before = resources(&ctx);
    let first_work = ctx.usage().work;
    assert!(matches!(
        error(ctx.structure(&id(&schema, TWO), &[number.clone()])),
        ValueError::FieldCount { .. }
    ));
    let after_first_failure = ctx.usage().work;
    assert!(after_first_failure > first_work);
    assert_eq!(resources(&ctx), before);
    assert!(matches!(
        error(ctx.structure(&id(&schema, TWO), &[number])),
        ValueError::FieldCount { .. }
    ));
    assert!(ctx.usage().work > after_first_failure);
    assert_eq!(resources(&ctx), before);
}

#[test]
fn zero_work_never_publishes_a_scalar() {
    let schema = schema();
    let mut policy = limits();
    policy.max_work = 0;
    let mut ctx = ValueContext::new(schema, policy);
    assert_limit(ctx.integer(1), ValueLimitKind::Work);
    assert_eq!(ctx.usage().work, 0);
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn bounded_deep_values_use_cached_metrics_and_direct_member_work() {
    let declarations: Vec<_> = (1..=33)
        .map(|raw| {
            structure(
                raw,
                &format!("Layer{raw}"),
                if raw == 1 {
                    vec![]
                } else {
                    vec![field("child", RawType::Named(raw - 1))]
                },
            )
        })
        .collect();
    let schema = Schema::validate(&declarations, &schema_limits()).unwrap();
    let mut policy = limits();
    policy.max_depth = 32;
    let mut ctx = ValueContext::new(schema.clone(), policy);
    let mut current = ctx.structure(&id(&schema, 1), &[]).unwrap();
    for raw in 2..=32 {
        let work = ctx.usage().work;
        current = ctx.structure(&id(&schema, raw), &[current]).unwrap();
        assert_eq!(ctx.usage().work - work, 10);
    }
    assert_eq!(metrics(&current), (32, 31, 0, 32, 0));
    let before = resources(&ctx);
    assert_limit(
        ctx.structure(&id(&schema, 33), &[current]),
        ValueLimitKind::Depth,
    );
    assert_eq!(resources(&ctx), before);
}

fn origin() -> Span {
    Span::new(SourceId::new(73), 12, 31)
}

#[test]
fn scalar_only_context_preserves_builtin_operations_and_v1_work() {
    let mut ctx = ValueContext::scalar_only(limits());
    let number = ctx.integer(9).unwrap();
    let flag = ctx.boolean(true).unwrap();
    let text = ctx.string("你").unwrap();
    assert_eq!(ctx.usage().work, 4 + 4 + 5 + 3);
    assert_eq!(ctx.as_int(&number), Ok(9));
    assert_eq!(ctx.as_bool(&flag), Ok(true));
    assert_eq!(ctx.as_string(&text), Ok("你"));
    assert_eq!(resources(&ctx), (3, 0, 3, 0));
}

#[test]
fn scalar_only_context_rejects_nominal_construction_before_publication() {
    let schema = schema();
    let mut ctx = ValueContext::scalar_only(limits());
    assert_eq!(
        error(ctx.structure(&id(&schema, EMPTY), &[])),
        ValueError::MissingSchema
    );
    assert_eq!(
        error(ctx.enumeration(&id(&schema, EVENT), 0, &[])),
        ValueError::MissingSchema
    );
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
    assert!(ctx.usage().work > 0);
}

#[test]
fn scalar_only_context_checks_nominal_parents_before_kind_or_index() {
    let schema = schema();
    let mut source = context(&schema);
    let item = source.structure(&id(&schema, EMPTY), &[]).unwrap();
    let event = source.enumeration(&id(&schema, EVENT), 0, &[]).unwrap();
    let mut ctx = ValueContext::scalar_only(limits());
    assert_eq!(error(ctx.copy(&item)), ValueError::MissingSchema);
    assert_eq!(
        error(ctx.field(&item, usize::MAX)),
        ValueError::MissingSchema
    );
    assert_eq!(
        error(ctx.payload(&event, usize::MAX)),
        ValueError::MissingSchema
    );
    assert_eq!(error(ctx.variant(&event)), ValueError::MissingSchema);
    assert_eq!(error(ctx.as_string(&item)), ValueError::MissingSchema);
    assert_eq!(error(ctx.as_bool(&item)), ValueError::MissingSchema);
    assert_eq!(error(ctx.as_int(&item)), ValueError::MissingSchema);
    assert_eq!(error(ctx.as_option_int(&item)), ValueError::MissingSchema);
    assert_eq!(error(ctx.as_result_int(&item)), ValueError::MissingSchema);
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn fixed_option_some_and_none_are_inline_and_preserve_integer_extremes() {
    let mut ctx = ValueContext::scalar_only(limits());
    for expected in [None, Some(i64::MIN), Some(0), Some(i64::MAX)] {
        let item = ctx.option_int(expected).unwrap();
        assert_eq!(item.kind(), CheckedValueKind::OptionInt);
        assert_eq!(item.nominal_type(), None);
        assert_eq!(metrics(&item), (1, 0, 0, 1, 0));
        assert_eq!(ctx.as_option_int(&item), Ok(expected));
    }
    assert_eq!(resources(&ctx), (4, 0, 0, 0));
}

#[test]
fn fixed_result_ok_and_err_have_inline_metrics_and_original_origin() {
    let mut ctx = ValueContext::scalar_only(limits());
    let ok = ctx.result_ok_int(i64::MIN).unwrap();
    let err = ctx.result_err_int("你🙂a", origin()).unwrap();
    assert_eq!(ok.kind(), CheckedValueKind::ResultInt);
    assert_eq!(err.kind(), CheckedValueKind::ResultInt);
    assert_eq!(ok.nominal_type(), None);
    assert_eq!(err.nominal_type(), None);
    assert_eq!(metrics(&ok), (1, 0, 0, 1, 0));
    assert_eq!(metrics(&err), (1, 0, 8, 1, 8));
    assert_eq!(ctx.as_result_int(&ok), Ok(Ok(i64::MIN)));
    assert_eq!(ctx.as_result_int(&err), Ok(Err(("你🙂a", origin()))));
    assert_eq!(resources(&ctx), (2, 0, 8, 0));
    assert!(!format!("{err:?}").contains("你🙂a"));
}

#[test]
fn fixed_error_borrow_outlives_the_reading_context_and_is_not_a_copy() {
    let mut source = ValueContext::scalar_only(limits());
    let item = source.result_err_int("message", origin()).unwrap();
    let first = source.as_result_int(&item).unwrap().unwrap_err();
    let second = {
        let mut reading = ValueContext::scalar_only(limits());
        let result = reading.as_result_int(&item).unwrap().unwrap_err();
        assert_eq!(resources(&reading), (0, 0, 0, 0));
        assert_eq!(reading.usage().work, 3);
        result
    };
    assert_eq!(first, second);
    assert!(std::ptr::eq(first.0.as_ptr(), second.0.as_ptr()));
}

#[test]
fn fixed_accessors_reject_scalar_and_other_container_kinds() {
    let mut ctx = ValueContext::scalar_only(limits());
    let int = ctx.integer(1).unwrap();
    let option = ctx.option_int(Some(2)).unwrap();
    let result = ctx.result_ok_int(3).unwrap();
    let before = resources(&ctx);
    for value in [&int, &result] {
        assert_eq!(
            error(ctx.as_option_int(value)),
            ValueError::WrongKind {
                expected: CheckedValueKind::OptionInt,
                actual: value.kind(),
            }
        );
    }
    for value in [&int, &option] {
        assert_eq!(
            error(ctx.as_result_int(value)),
            ValueError::WrongKind {
                expected: CheckedValueKind::ResultInt,
                actual: value.kind(),
            }
        );
    }
    assert_eq!(
        error(ctx.as_int(&option)),
        ValueError::WrongKind {
            expected: CheckedValueKind::Int,
            actual: CheckedValueKind::OptionInt,
        }
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn fixed_values_cross_schema_and_scalar_only_contexts_without_storage_growth() {
    let schema = schema();
    let mut source = context(&schema);
    let option = source.option_int(Some(9)).unwrap();
    let result = source.result_err_int("x", origin()).unwrap();
    let mut receiver = ValueContext::scalar_only(limits());
    assert_eq!(receiver.as_option_int(&option), Ok(Some(9)));
    assert_eq!(receiver.as_result_int(&result), Ok(Err(("x", origin()))));
    receiver.validate_type(&option, &Type::OptionInt).unwrap();
    receiver.validate_type(&result, &Type::ResultInt).unwrap();
    assert_eq!(resources(&receiver), (0, 0, 0, 0));
    let copied = receiver.copy(&result).unwrap();
    assert_eq!(receiver.as_result_int(&copied), Ok(Err(("x", origin()))));
    assert_eq!(resources(&receiver), (0, 0, 0, 1));
}

#[test]
fn fixed_containers_do_not_extend_schema_member_types() {
    let schema = schema();
    let mut ctx = context(&schema);
    let option = ctx.option_int(Some(1)).unwrap();
    let result = ctx.result_ok_int(1).unwrap();
    let before = resources(&ctx);
    for value in [option, result] {
        assert_eq!(
            error(ctx.structure(&id(&schema, ONE), &[value])),
            ValueError::TypeMismatch { index: 0 }
        );
    }
    assert_eq!(resources(&ctx), before);
}

#[test]
fn fixed_successful_work_and_borrowed_reads_follow_registered_costs() {
    let mut ctx = ValueContext::scalar_only(limits());
    let mut before = ctx.usage().work;
    let none = ctx.option_int(None).unwrap();
    assert_eq!(ctx.usage().work - before, 4);
    before = ctx.usage().work;
    let some = ctx.option_int(Some(2)).unwrap();
    assert_eq!(ctx.usage().work - before, 4);
    before = ctx.usage().work;
    let ok = ctx.result_ok_int(3).unwrap();
    assert_eq!(ctx.usage().work - before, 4);
    before = ctx.usage().work;
    let err = ctx.result_err_int("你🙂a", origin()).unwrap();
    assert_eq!(ctx.usage().work - before, 13);
    let resources_before = resources(&ctx);
    for item in [&none, &some] {
        before = ctx.usage().work;
        ctx.as_option_int(item).unwrap();
        assert_eq!(ctx.usage().work - before, 3);
    }
    for item in [&ok, &err] {
        before = ctx.usage().work;
        let _ = ctx.as_result_int(item).unwrap();
        assert_eq!(ctx.usage().work - before, 3);
    }
    assert_eq!(resources(&ctx), resources_before);
}

#[test]
fn fixed_constructor_work_boundaries_never_publish_partial_resources() {
    for max_work in [0, 1, 2, 3] {
        let mut policy = limits();
        policy.max_work = max_work;
        let mut ctx = ValueContext::scalar_only(policy);
        assert_limit(ctx.option_int(Some(1)), ValueLimitKind::Work);
        assert_eq!(resources(&ctx), (0, 0, 0, 0));
        assert!(ctx.usage().work <= max_work);
        let mut ctx = ValueContext::scalar_only(policy);
        assert_limit(ctx.result_ok_int(1), ValueLimitKind::Work);
        assert_eq!(resources(&ctx), (0, 0, 0, 0));
    }
    let mut policy = limits();
    policy.max_work = 4;
    ValueContext::scalar_only(policy).option_int(None).unwrap();
    ValueContext::scalar_only(policy).result_ok_int(1).unwrap();
    let mut policy = limits();
    policy.max_work = 13;
    let mut ctx = ValueContext::scalar_only(policy);
    ctx.result_err_int("你🙂a", origin()).unwrap();
    assert_eq!(ctx.usage().work, 13);
    policy.max_work = 12;
    let mut ctx = ValueContext::scalar_only(policy);
    assert_limit(ctx.result_err_int("你🙂a", origin()), ValueLimitKind::Work);
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
    assert!(ctx.usage().work > 0);
}

#[test]
fn result_error_utf8_bytes_and_logical_bytes_have_exact_limits() {
    let mut policy = limits();
    policy.max_string_bytes = 8;
    policy.max_logical_string_bytes = 8;
    let mut ctx = ValueContext::scalar_only(policy);
    ctx.result_err_int("你🙂a", origin()).unwrap();
    let before = resources(&ctx);
    assert_limit(
        ctx.result_err_int("你🙂ab", origin()),
        ValueLimitKind::StringBytes,
    );
    assert_eq!(resources(&ctx), before);
    let mut policy = limits();
    policy.max_logical_string_bytes = 7;
    let mut ctx = ValueContext::scalar_only(policy);
    assert_limit(
        ctx.result_err_int("你🙂a", origin()),
        ValueLimitKind::LogicalStringBytes,
    );
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn result_error_stored_bytes_accumulate_and_empty_messages_are_still_nodes() {
    let mut policy = limits();
    policy.max_stored_string_bytes = 8;
    let mut ctx = ValueContext::scalar_only(policy);
    let empty = ctx.result_err_int("", origin()).unwrap();
    assert_eq!(metrics(&empty), (1, 0, 0, 1, 0));
    ctx.result_err_int("你", origin()).unwrap();
    ctx.result_err_int("🙂a", origin()).unwrap();
    assert_eq!(resources(&ctx), (3, 0, 8, 0));
    let before = resources(&ctx);
    assert_limit(
        ctx.result_err_int("a", origin()),
        ValueLimitKind::StoredStringBytes,
    );
    assert_eq!(resources(&ctx), before);
}

#[test]
fn fixed_node_budget_is_cumulative_and_never_charges_child_slots() {
    let mut policy = limits();
    policy.max_stored_nodes = 2;
    policy.max_stored_slots = 0;
    policy.max_reference_copies = 0;
    let mut ctx = ValueContext::scalar_only(policy);
    let option = ctx.option_int(Some(1)).unwrap();
    ctx.result_ok_int(2).unwrap();
    drop(option);
    let before = resources(&ctx);
    assert_limit(
        ctx.result_err_int("x", origin()),
        ValueLimitKind::StoredNodes,
    );
    assert_eq!(resources(&ctx), before);
    assert_eq!(before, (2, 0, 0, 0));
}

#[test]
fn strict_import_rechecks_fixed_error_metrics_before_copy_or_borrow() {
    let mut source = ValueContext::scalar_only(limits());
    let value = source.result_err_int("你🙂a", origin()).unwrap();
    for (kind, policy) in [
        (
            ValueLimitKind::StringBytes,
            ValueLimits {
                max_string_bytes: 7,
                ..limits()
            },
        ),
        (
            ValueLimitKind::LogicalStringBytes,
            ValueLimits {
                max_logical_string_bytes: 7,
                ..limits()
            },
        ),
        (
            ValueLimitKind::LogicalNodes,
            ValueLimits {
                max_logical_nodes: 0,
                ..limits()
            },
        ),
        (
            ValueLimitKind::Depth,
            ValueLimits {
                max_depth: 0,
                ..limits()
            },
        ),
    ] {
        let mut ctx = ValueContext::scalar_only(policy);
        assert_limit(ctx.copy(&value), kind);
        assert_limit(ctx.as_result_int(&value), kind);
        assert_limit(ctx.validate_type(&value, &Type::ResultInt), kind);
        assert_eq!(resources(&ctx), (0, 0, 0, 0));
    }
}

#[test]
fn copied_fixed_error_retains_message_storage_and_origin_and_charges_one_reference() {
    let mut source = ValueContext::scalar_only(limits());
    let original = source.result_err_int("retained", origin()).unwrap();
    let mut ctx = ValueContext::scalar_only(limits());
    let copied = ctx.copy(&original).unwrap();
    assert_eq!(resources(&ctx), (0, 0, 0, 1));
    assert_eq!(ctx.usage().work, 4);
    let original_error = ctx.as_result_int(&original).unwrap().unwrap_err();
    let copied_error = ctx.as_result_int(&copied).unwrap().unwrap_err();
    assert_eq!(original_error, copied_error);
    assert!(std::ptr::eq(
        original_error.0.as_ptr(),
        copied_error.0.as_ptr()
    ));
    assert_eq!(resources(&ctx), (0, 0, 0, 1));
}

#[test]
fn validate_type_checks_all_builtin_types_without_storage_or_reference_growth() {
    let mut source = ValueContext::scalar_only(limits());
    let values = vec![
        (source.string("text").unwrap(), Type::String),
        (source.boolean(true).unwrap(), Type::Bool),
        (source.integer(1).unwrap(), Type::Int),
        (source.option_int(None).unwrap(), Type::OptionInt),
        (source.option_int(Some(1)).unwrap(), Type::OptionInt),
        (source.result_ok_int(1).unwrap(), Type::ResultInt),
        (
            source.result_err_int("failure", origin()).unwrap(),
            Type::ResultInt,
        ),
    ];
    let mut policy = limits();
    policy.max_stored_nodes = 0;
    policy.max_stored_slots = 0;
    policy.max_stored_string_bytes = 0;
    policy.max_reference_copies = 0;
    let mut ctx = ValueContext::scalar_only(policy);
    for (value, expected) in &values {
        let before = ctx.usage().work;
        ctx.validate_type(value, expected).unwrap();
        assert_eq!(ctx.usage().work - before, 3);
        assert_eq!(resources(&ctx), (0, 0, 0, 0));
    }
    for (value, expected) in &values {
        assert_eq!(
            error(ctx.validate_type(value, &Type::Unit)),
            ValueError::ExpectedTypeMismatch
        );
        let wrong = if *expected == Type::String {
            Type::Int
        } else {
            Type::String
        };
        assert_eq!(
            error(ctx.validate_type(value, &wrong)),
            ValueError::ExpectedTypeMismatch
        );
    }
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn validate_type_checks_exact_nominal_id_even_for_same_shape() {
    let schema = schema();
    let mut source = context(&schema);
    let expected = source.structure(&id(&schema, EMPTY), &[]).unwrap();
    let other = source.structure(&id(&schema, OTHER_EMPTY), &[]).unwrap();
    assert_eq!(metrics(&expected), metrics(&other));
    let mut ctx = context(&schema);
    ctx.validate_type(&expected, &Type::Named(id(&schema, EMPTY)))
        .unwrap();
    assert_eq!(
        error(ctx.validate_type(&other, &Type::Named(id(&schema, EMPTY)))),
        ValueError::ExpectedTypeMismatch
    );
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}

#[test]
fn validate_type_rejects_foreign_inputs_before_expected_kind_and_foreign_expected_ids() {
    let local = schema();
    let foreign = schema();
    let mut source = context(&foreign);
    let value = source.structure(&id(&foreign, EMPTY), &[]).unwrap();
    let mut ctx = context(&local);
    assert_eq!(
        error(ctx.validate_type(&value, &Type::Int)),
        ValueError::ForeignSchema
    );
    let number = source.integer(1).unwrap();
    assert_eq!(
        error(ctx.validate_type(&number, &Type::Named(id(&foreign, EMPTY)))),
        ValueError::ForeignSchema
    );
    let mut scalar = ValueContext::scalar_only(limits());
    assert_eq!(
        error(scalar.validate_type(&number, &Type::Named(id(&local, EMPTY)))),
        ValueError::MissingSchema
    );
    assert_eq!(
        error(scalar.validate_type(&value, &Type::Int)),
        ValueError::MissingSchema
    );
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
    assert_eq!(resources(&scalar), (0, 0, 0, 0));
}

#[test]
fn validate_type_rechecks_all_five_cached_limits_on_whole_nominal_value() {
    let schema = schema();
    let mut source = context(&schema);
    let value = leaf(&mut source, &schema, "你");
    let m = value.metrics();
    for (kind, policy) in [
        (
            ValueLimitKind::StringBytes,
            ValueLimits {
                max_string_bytes: m.largest_string_bytes - 1,
                ..limits()
            },
        ),
        (
            ValueLimitKind::LogicalNodes,
            ValueLimits {
                max_logical_nodes: m.logical_nodes - 1,
                ..limits()
            },
        ),
        (
            ValueLimitKind::LogicalSlots,
            ValueLimits {
                max_logical_slots: m.logical_slots - 1,
                ..limits()
            },
        ),
        (
            ValueLimitKind::LogicalStringBytes,
            ValueLimits {
                max_logical_string_bytes: m.logical_string_bytes - 1,
                ..limits()
            },
        ),
        (
            ValueLimitKind::Depth,
            ValueLimits {
                max_depth: m.depth - 1,
                ..limits()
            },
        ),
    ] {
        let mut ctx = ValueContext::new(schema.clone(), policy);
        assert_limit(
            ctx.validate_type(&value, &Type::Named(id(&schema, LEAF))),
            kind,
        );
        assert_eq!(resources(&ctx), (0, 0, 0, 0));
        assert_eq!(ctx.usage().work, 2);
    }
}

#[test]
fn validate_type_work_boundary_preserves_value_and_other_usage() {
    let mut source = ValueContext::scalar_only(limits());
    let value = source.option_int(Some(7)).unwrap();
    let mut policy = limits();
    policy.max_work = 3;
    let mut ctx = ValueContext::scalar_only(policy);
    ctx.validate_type(&value, &Type::OptionInt).unwrap();
    assert_eq!(ctx.usage().work, 3);
    assert_limit(
        ctx.validate_type(&value, &Type::OptionInt),
        ValueLimitKind::Work,
    );
    assert_eq!(ctx.usage().work, 3);
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
    policy.max_work = 2;
    let mut ctx = ValueContext::scalar_only(policy);
    assert_limit(
        ctx.validate_type(&value, &Type::OptionInt),
        ValueLimitKind::Work,
    );
    assert_eq!(ctx.usage().work, 2);
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
    assert_eq!(source.as_option_int(&value), Ok(Some(7)));
}

#[test]
fn validated_large_shared_value_uses_cached_metadata_in_constant_work() {
    let schema = schema();
    let mut source = context(&schema);
    let child = leaf(&mut source, &schema, "large");
    let parent = source
        .structure(&id(&schema, PAIR), &[child.clone(), child.clone()])
        .unwrap();
    assert!(parent.metrics().logical_nodes > child.metrics().logical_nodes);
    let mut ctx = context(&schema);
    ctx.validate_type(&child, &Type::Named(id(&schema, LEAF)))
        .unwrap();
    let before = ctx.usage().work;
    ctx.validate_type(&parent, &Type::Named(id(&schema, PAIR)))
        .unwrap();
    assert_eq!(before, 3);
    assert_eq!(ctx.usage().work - before, 3);
    assert_eq!(resources(&ctx), (0, 0, 0, 0));
}
