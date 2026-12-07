use lyi_bytecode::{
    prepare_program, schema::*, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature,
    Instruction, PreparationLimits, Type,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked_with_lists, CheckedExecutionLimits, CheckedRuntimeErrorKind, CheckedValue,
    ExecutionLimits, ListPolicy, ValueContext, ValueError, ValueLimitKind, ValueLimits,
};
use std::{
    mem::size_of,
    time::{Duration, Instant},
};
fn values() -> ValueLimits {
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
        checkpoint_batch_elements: 1,
    }
}
fn schema() -> Schema {
    Schema::validate_with_lists(
        &[],
        &[
            RawList {
                element: RawListElement::Int,
            },
            RawList {
                element: RawListElement::String,
            },
        ],
        &SchemaLimits {
            max_declarations: 0,
            max_fields_per_struct: 0,
            max_variants_per_enum: 0,
            max_payloads_per_variant: 0,
            max_total_members: 0,
            max_name_bytes: 1,
            max_total_name_bytes: 0,
            max_depth: 1,
            max_validation_work: 10000,
        },
        &ListSchemaLimits {
            max_raw_list_descriptors: 10,
            max_list_descriptors: 10,
            max_combined_type_nodes: 10,
            max_combined_type_edges: 10,
            max_combined_type_depth: 10,
            max_list_resolution_work: 10000,
        },
    )
    .unwrap()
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
fn append_four(limits: ValueLimits, policy: ListPolicy) -> Result<ValueContext, ValueError> {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let mut ctx = ValueContext::new_with_lists(schema, limits, policy, &control())?;
    let item = ctx.integer(7)?;
    let mut list = ctx.empty_list(&id)?;
    for _ in 0..4 {
        list = ctx.list_append(&list, &item)?;
    }
    Ok(ctx)
}
#[test]
fn cumulative_slots_references_array_bytes_and_elements_have_exact_boundaries() {
    let mut exact = values();
    exact.max_stored_slots = 10;
    exact.max_reference_copies = 10;
    let mut p = policy();
    p.max_list_elements = 4;
    p.max_array_request_bytes = 10 * size_of::<CheckedValue>() as u64;
    let ctx = append_four(exact, p).unwrap();
    assert_eq!(ctx.usage().stored_slots, 10);
    assert_eq!(ctx.usage().reference_copies, 10);
    assert_eq!(
        ctx.list_usage().array_request_bytes,
        p.max_array_request_bytes
    );
    let mut less = exact;
    less.max_stored_slots = 9;
    assert_eq!(
        append_four(less, p).err().unwrap(),
        ValueError::LimitExceeded {
            kind: ValueLimitKind::StoredSlots
        }
    );
    let mut less = exact;
    less.max_reference_copies = 9;
    assert_eq!(
        append_four(less, p).err().unwrap(),
        ValueError::LimitExceeded {
            kind: ValueLimitKind::ReferenceCopies
        }
    );
    let mut fewer = p;
    fewer.max_array_request_bytes -= 1;
    assert_eq!(
        append_four(exact, fewer).err().unwrap(),
        ValueError::ArrayRequestBytesExceeded
    );
    let mut fewer = p;
    fewer.max_list_elements = 3;
    assert_eq!(
        append_four(exact, fewer).err().unwrap(),
        ValueError::ListElementsExceeded
    );
}

#[test]
fn late_invalid_batch_and_preallocation_failures_commit_no_storage_or_references() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let mut ctx =
        ValueContext::new_with_lists(schema.clone(), values(), policy(), &control()).unwrap();
    let first = ctx.integer(1).unwrap();
    let wrong = ctx.boolean(false).unwrap();
    let before = storage(&ctx);
    let arrays = ctx.list_usage().array_request_bytes;
    assert!(matches!(
        ctx.list_from_values(&id, &[first, wrong]),
        Err(ValueError::TypeMismatch { index: 1 })
    ));
    assert_eq!(storage(&ctx), before);
    assert_eq!(ctx.list_usage().array_request_bytes, arrays);
    let mut narrow = values();
    narrow.max_stored_slots = 1;
    let mut ctx = ValueContext::new_with_lists(schema, narrow, policy(), &control()).unwrap();
    let one = ctx.integer(1).unwrap();
    let two = ctx.integer(2).unwrap();
    let before = storage(&ctx);
    assert_eq!(
        ctx.list_from_values(&id, &[one, two]).err().unwrap(),
        ValueError::LimitExceeded {
            kind: ValueLimitKind::StoredSlots
        }
    );
    assert_eq!(storage(&ctx), before);
    assert_eq!(ctx.list_usage().array_request_bytes, 0);
}

#[test]
fn whole_batch_work_preflight_includes_copy_checkpoints_before_any_array_request() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let build = |maximum: u64| {
        let mut limits = values();
        limits.max_work = maximum;
        let mut ctx =
            ValueContext::new_with_lists(schema.clone(), limits, policy(), &control()).unwrap();
        let items: Vec<_> = (0..8).map(|n| ctx.integer(n).unwrap()).collect();
        let before = storage(&ctx);
        let outcome = ctx.list_from_values(&id, &items).map(|_| ());
        (ctx, before, outcome)
    };
    let (complete, _, outcome) = build(values().max_work);
    outcome.unwrap();
    let (interrupted, before, outcome) = build(complete.usage().work - 1);
    assert_eq!(
        outcome,
        Err(ValueError::LimitExceeded {
            kind: ValueLimitKind::Work
        })
    );
    assert_eq!(storage(&interrupted), before);
    assert_eq!(interrupted.list_usage().array_request_bytes, 0);
    assert!(interrupted.list_usage().checkpoints < complete.list_usage().checkpoints);
    assert!(interrupted.usage().work > 32); // Preflight visits remain paid.
}

#[test]
fn token_and_absolute_deadline_are_shared_by_the_value_context() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let control = control();
    let mut ctx =
        ValueContext::new_with_lists(schema.clone(), values(), policy(), &control).unwrap();
    let list = ctx.empty_list(&id).unwrap();
    let item = ctx.integer(1).unwrap();
    let before = storage(&ctx);
    control.cancellation.cancel();
    assert_eq!(
        ctx.list_append(&list, &item).err().unwrap(),
        ValueError::Cancelled
    );
    assert_eq!(storage(&ctx), before);
    let mut expired = control.clone();
    expired.cancellation = Default::default();
    expired.deadline = Some(Instant::now() - Duration::from_secs(1));
    let mut ctx = ValueContext::new_with_lists(schema, values(), policy(), &expired).unwrap();
    assert_eq!(
        ctx.empty_list(&id).err().unwrap(),
        ValueError::DeadlineExceeded
    );
    assert_eq!(ctx.usage().stored_nodes, 0);
}

#[test]
fn invalid_policies_fail_without_any_list_allocation() {
    for batch in [0, 4097] {
        let mut p = policy();
        p.checkpoint_batch_elements = batch;
        assert!(matches!(
            ValueContext::new_with_lists(schema(), values(), p, &control()),
            Err(ValueError::InvalidListPolicy)
        ));
    }
}

#[test]
fn list_logical_occurrences_and_depth_obey_their_own_limits() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    for dimension in 0..3 {
        let mut exact = values();
        exact.max_logical_nodes = 3;
        exact.max_logical_slots = 2;
        exact.max_depth = 2;
        let build = |limits: ValueLimits| {
            let mut ctx =
                ValueContext::new_with_lists(schema.clone(), limits, policy(), &control()).unwrap();
            let item = ctx.integer(1).unwrap();
            let empty = ctx.empty_list(&id).unwrap();
            let first = ctx.list_append(&empty, &item)?;
            ctx.list_append(&first, &item).map(|_| ())
        };
        build(exact).unwrap();
        let (kind, maximum) = match dimension {
            0 => (ValueLimitKind::LogicalNodes, &mut exact.max_logical_nodes),
            1 => (ValueLimitKind::LogicalSlots, &mut exact.max_logical_slots),
            _ => (ValueLimitKind::Depth, &mut exact.max_depth),
        };
        *maximum -= 1;
        assert_eq!(
            build(exact).err().unwrap(),
            ValueError::LimitExceeded { kind }
        );
    }
    let strings = schema.list_type(RawListElement::String).unwrap();
    let build = |maximum: usize| {
        let mut limits = values();
        limits.max_logical_string_bytes = maximum;
        limits.max_stored_string_bytes = 1;
        let mut ctx =
            ValueContext::new_with_lists(schema.clone(), limits, policy(), &control()).unwrap();
        let text = ctx.string("x").unwrap();
        let empty = ctx.empty_list(&strings).unwrap();
        let first = ctx.list_append(&empty, &text)?;
        ctx.list_append(&first, &text)?;
        assert_eq!(ctx.usage().stored_string_bytes, 1);
        Ok::<_, ValueError>(())
    };
    build(2).unwrap();
    assert_eq!(
        build(1).err().unwrap(),
        ValueError::LimitExceeded {
            kind: ValueLimitKind::LogicalStringBytes
        }
    );
}

#[test]
fn calls_share_one_cumulative_list_budget_instead_of_resetting_it() {
    let schema = schema();
    let id = schema.list_type(RawListElement::Int).unwrap();
    let span = Span::new(SourceId::new(82), 8, 19);
    let main = BytecodeFunction::new(
        "main",
        span,
        vec![
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 0,
                span,
            },
            Instruction::Pop { span },
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 0,
                span,
            },
            Instruction::Pop { span },
            Instruction::Return { span },
        ],
    );
    let worker = BytecodeFunction::new(
        "worker",
        span,
        vec![
            Instruction::ListNew {
                ty: id.clone(),
                span,
            },
            Instruction::ConstInt { value: 1, span },
            Instruction::ListAppend {
                ty: id.clone(),
                span,
            },
            Instruction::ReturnValue { span },
        ],
    );
    let input = BytecodeProgram::typed(
        FunctionId::new(0),
        vec![main, worker],
        Some(schema),
        vec![
            FunctionSignature::new(vec![], Type::Unit, vec![]),
            FunctionSignature::new(vec![], Type::List(id), vec![]),
        ],
    );
    let proof = prepare_program(
        input,
        &PreparationLimits {
            max_functions: 10,
            max_instructions: 1000,
            max_type_slots: 1000,
            max_stack_depth: 100,
            max_pending_nodes: 1000,
            max_input_text_bytes: 100000,
            max_saved_state_slots: 100000,
            max_workspace_bytes: 10000000,
            max_work: 10000000,
        },
    )
    .unwrap();
    let mut limits = CheckedExecutionLimits {
        execution: control(),
        values: values(),
        max_call_depth: 32,
        max_operand_slots: 1000,
        max_frame_slots: 1000,
        max_workspace_bytes: 10000000,
        max_work: 10000000,
    };
    limits.values.max_stored_slots = 2;
    assert_eq!(
        run_checked_with_lists(&proof, &limits, &policy())
            .unwrap()
            .execution
            .value_usage
            .stored_slots,
        2
    );
    limits.values.max_stored_slots = 1;
    let error = run_checked_with_lists(&proof, &limits, &policy()).unwrap_err();
    assert!(matches!(
        error.error.kind,
        CheckedRuntimeErrorKind::Value {
            error: ValueError::LimitExceeded {
                kind: ValueLimitKind::StoredSlots
            }
        }
    ));
    assert_eq!(error.error.value_usage.stored_slots, 1);
    assert_eq!(error.error.span, Some(span));
}
