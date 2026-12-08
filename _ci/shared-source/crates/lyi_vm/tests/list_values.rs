use lyi_hir::{schema::*, Type};
use lyi_vm::{CheckedValue, ExecutionLimits, ListPolicy, ValueContext, ValueError, ValueLimits};

fn limits() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 65536,
        max_logical_nodes: 10000,
        max_logical_slots: 10000,
        max_logical_string_bytes: 100000,
        max_depth: 32,
        max_stored_nodes: 100000,
        max_stored_slots: 100000,
        max_stored_string_bytes: 1000000,
        max_reference_copies: 100000,
        max_work: 10000000,
    }
}
fn control() -> ExecutionLimits {
    ExecutionLimits {
        max_instructions: 100000,
        deadline: None,
        cancellation: Default::default(),
        max_stdout_bytes: 65536,
        max_string_bytes: 65536,
    }
}
fn policy() -> ListPolicy {
    ListPolicy {
        max_list_elements: 1000,
        max_array_request_bytes: 10000000,
        checkpoint_batch_elements: 2,
    }
}
fn schema() -> Schema {
    Schema::validate_with_lists(
        &[
            RawDecl {
                id: 1,
                name: "Leaf".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "text".into(),
                    ty: RawType::String,
                }]),
            },
            RawDecl {
                id: 2,
                name: "Other".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "text".into(),
                    ty: RawType::String,
                }]),
            },
            RawDecl {
                id: 3,
                name: "Holder".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "items".into(),
                    ty: RawType::List(RawListElement::String),
                }]),
            },
        ],
        &[
            RawList {
                element: RawListElement::String,
            },
            RawList {
                element: RawListElement::Int,
            },
            RawList {
                element: RawListElement::Bool,
            },
            RawList {
                element: RawListElement::Named(1),
            },
            RawList {
                element: RawListElement::Named(2),
            },
            RawList {
                element: RawListElement::Named(3),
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
            max_list_descriptors: 100,
            max_combined_type_nodes: 100,
            max_combined_type_edges: 100,
            max_combined_type_depth: 32,
            max_list_resolution_work: 1000000,
        },
    )
    .unwrap()
}
fn context(schema: &Schema) -> ValueContext {
    ValueContext::new_with_lists(schema.clone(), limits(), policy(), &control()).unwrap()
}
fn storage(ctx: &ValueContext) -> (u64, u64, u64, u64) {
    let u = ctx.usage();
    (
        u.stored_nodes,
        u.stored_slots,
        u.stored_string_bytes,
        u.reference_copies,
    )
}
fn fee(ctx: &ValueContext) -> u64 {
    ctx.usage().work - ctx.list_usage().checkpoints
}
fn err<T>(value: Result<T, ValueError>) -> ValueError {
    value.err().expect("operation must fail")
}

#[test]
fn aliases_remain_immutable_and_string_get_shares_bytes_with_logical_occurrences() {
    let schema = schema();
    let id = schema.list_type(RawListElement::String).unwrap();
    let mut ctx = context(&schema);
    let text = ctx.string("你🙂").unwrap();
    let pointer = ctx.as_string(&text).unwrap().as_ptr();
    let first = ctx
        .list_from_values(&id, std::slice::from_ref(&text))
        .unwrap();
    let alias = ctx.copy(&first).unwrap();
    let bytes = ctx.usage().stored_string_bytes;
    let second = ctx.list_append(&first, &text).unwrap();
    assert_eq!(ctx.list_length(&first).unwrap(), 1);
    assert_eq!(ctx.list_length(&alias).unwrap(), 1);
    assert_eq!(ctx.list_length(&second).unwrap(), 2);
    assert_eq!(second.metrics().logical_nodes, 3);
    assert_eq!(second.metrics().logical_slots, 2);
    assert_eq!(second.metrics().logical_string_bytes, 14);
    assert_eq!(second.metrics().largest_string_bytes, 7);
    let got = ctx.list_get(&second, 1).unwrap();
    assert_eq!(ctx.as_string(&got).unwrap().as_ptr(), pointer);
    assert_eq!(ctx.usage().stored_string_bytes, bytes);
}

#[test]
fn exact_design_fees_exclude_explicit_checkpoint_work() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let mut ctx = context(&schema);
    let before = fee(&ctx);
    let empty = ctx.empty_list(&id).unwrap();
    assert_eq!(fee(&ctx) - before, 7);
    let item = ctx.integer(7).unwrap();
    let before = fee(&ctx);
    let one = ctx.list_append(&empty, &item).unwrap();
    assert_eq!(fee(&ctx) - before, 13);
    let before = fee(&ctx);
    let two = ctx.list_append(&one, &item).unwrap();
    assert_eq!(fee(&ctx) - before, 16);
    let before = fee(&ctx);
    assert_eq!(ctx.list_length(&two).unwrap(), 2);
    assert_eq!(fee(&ctx) - before, 3);
    let before = fee(&ctx);
    let got = ctx.list_get(&two, 0).unwrap();
    assert_eq!(fee(&ctx) - before, 6);
    assert_eq!(ctx.as_int(&got).unwrap(), 7);
    assert_eq!(ctx.usage().stored_slots, 3);
}

#[test]
fn empty_and_named_element_depths_are_exact_and_nominal_types_stay_distinct() {
    let schema = schema();
    let mut ctx = context(&schema);
    let ints = schema.list_type(RawListElement::Int).unwrap();
    let empty = ctx.empty_list(&ints).unwrap();
    assert_eq!(empty.metrics().depth, 1);
    let item = ctx.integer(1).unwrap();
    assert_eq!(ctx.list_append(&empty, &item).unwrap().metrics().depth, 2);
    let text = ctx.string("x").unwrap();
    let leaf = ctx
        .structure(&schema.type_id(1).unwrap(), std::slice::from_ref(&text))
        .unwrap();
    let list = ctx
        .empty_list(&schema.list_type(RawListElement::Named(1)).unwrap())
        .unwrap();
    assert_eq!(ctx.list_append(&list, &leaf).unwrap().metrics().depth, 3);
    let other = ctx.structure(&schema.type_id(2).unwrap(), &[text]).unwrap();
    let before = storage(&ctx);
    assert!(matches!(
        err(ctx.list_append(&list, &other)),
        ValueError::TypeMismatch { .. }
    ));
    assert_eq!(storage(&ctx), before);
}

#[test]
fn old_policy_rejects_even_empty_lists_hidden_inside_named_values() {
    let schema = schema();
    let mut ctx = context(&schema);
    let id = schema.list_type(RawListElement::String).unwrap();
    let empty = ctx.empty_list(&id).unwrap();
    let holder = ctx
        .structure(&schema.type_id(3).unwrap(), std::slice::from_ref(&empty))
        .unwrap();
    let mut old = ValueContext::new(schema.clone(), limits());
    assert_eq!(err(old.copy(&empty)), ValueError::ListPolicyRequired);
    assert_eq!(err(old.copy(&holder)), ValueError::ListPolicyRequired);
    assert_eq!(err(old.field(&holder, 0)), ValueError::ListPolicyRequired);
    assert_eq!(
        err(old.structure(&schema.type_id(3).unwrap(), &[empty])),
        ValueError::ListPolicyRequired
    );
    assert_eq!(old.usage().reference_copies, 0);
    assert_eq!(old.usage().stored_nodes, 0);
}

#[test]
fn foreign_roots_nested_lists_and_smaller_new_policy_fail_before_copy() {
    let foreign = schema();
    let local = schema();
    let mut source = context(&foreign);
    let strings = foreign.list_type(RawListElement::String).unwrap();
    let text = source.string("x").unwrap();
    let list = source
        .list_from_values(&strings, &[text.clone(), text])
        .unwrap();
    let holder = source
        .structure(&foreign.type_id(3).unwrap(), std::slice::from_ref(&list))
        .unwrap();
    let mut target = context(&local);
    for value in [&list, &holder] {
        let before = storage(&target);
        assert_eq!(err(target.copy(value)), ValueError::ForeignSchema);
        assert_eq!(storage(&target), before);
    }
    let mut small = policy();
    small.max_list_elements = 1;
    let mut same =
        ValueContext::new_with_lists(foreign.clone(), limits(), small, &control()).unwrap();
    assert_eq!(err(same.copy(&holder)), ValueError::ListElementsExceeded);
    assert_eq!(same.usage().reference_copies, 0);
    assert!(ctx_validate(&mut source, &list, &strings));
}
fn ctx_validate(ctx: &mut ValueContext, value: &CheckedValue, id: &ListTypeId) -> bool {
    ctx.validate_type(value, &Type::List(id.clone())).is_ok()
}

#[test]
fn persistent_chunked_list_scales_subquadratically_and_preserves_all_versions() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let mut lim = limits();
    lim.max_stored_slots = 100_000;
    lim.max_reference_copies = 100_000;
    let mut ctx = ValueContext::new_with_lists(schema, lim, policy(), &control()).unwrap();
    let mut current = ctx.empty_list(&id).unwrap();
    let mut snap32 = None;
    let mut snap33 = None;
    let mut snap500 = None;
    for i in 0..1000 {
        let item = ctx.integer(i).unwrap();
        current = ctx.list_append(&current, &item).unwrap();
        if i == 31 {
            snap32 = Some(current.clone());
        } else if i == 32 {
            snap33 = Some(current.clone());
        } else if i == 499 {
            snap500 = Some(current.clone());
        }
    }
    // Old O(n^2) append would copy 500,500 handles; chunked sharing copies < 40,000.
    assert!(
        ctx.usage().reference_copies < 40_000,
        "expected subquadratic copies, got {}",
        ctx.usage().reference_copies
    );
    assert_eq!(ctx.list_length(&current).unwrap(), 1000);
    assert_eq!(ctx.list_length(snap32.as_ref().unwrap()).unwrap(), 32);
    assert_eq!(ctx.list_length(snap33.as_ref().unwrap()).unwrap(), 33);
    assert_eq!(ctx.list_length(snap500.as_ref().unwrap()).unwrap(), 500);
    for idx in [0, 31, 32, 33, 63, 64, 500, 999] {
        let got = ctx.list_get(&current, idx).unwrap();
        assert_eq!(ctx.as_int(&got).unwrap(), idx);
    }
    // Mutating chunk boundaries preserves older snapshots.
    let marker = ctx.integer(-42).unwrap();
    let updated = ctx.list_set(&current, 64, &marker).unwrap();
    let got = ctx.list_get(&updated, 64).unwrap();
    assert_eq!(ctx.as_int(&got).unwrap(), -42);
    let got = ctx.list_get(&current, 64).unwrap();
    assert_eq!(ctx.as_int(&got).unwrap(), 64);
    let got = ctx.list_get(&updated, 63).unwrap();
    assert_eq!(ctx.as_int(&got).unwrap(), 63);
    let got = ctx.list_get(&updated, 65).unwrap();
    assert_eq!(ctx.as_int(&got).unwrap(), 65);
    // Tail remove shares all preceding chunks.
    let popped = ctx.list_remove(&updated, 999).unwrap();
    assert_eq!(ctx.list_length(&popped).unwrap(), 999);
    let got = ctx.list_get(&popped, 998).unwrap();
    assert_eq!(ctx.as_int(&got).unwrap(), 998);
    let got = ctx.list_get(&updated, 999).unwrap();
    assert_eq!(ctx.as_int(&got).unwrap(), 999);
}
