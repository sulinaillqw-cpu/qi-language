use std::thread;
use std::time::{Duration, Instant};

use lyi_bytecode::{
    prepare_program, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationLimits, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked, CheckedExecutionLimitKind as Limit, CheckedExecutionLimits, CheckedRuntimeError,
    CheckedRuntimeErrorKind as Error, ExecutionLimits, ValueContext, ValueError, ValueLimitKind,
    ValueLimits,
};

fn span() -> Span {
    Span::empty(SourceId::new(73), 33)
}
macro_rules! op {
    ($name:ident) => {
        Instruction::$name { span: span() }
    };
}
fn int(value: i64) -> Instruction {
    Instruction::ConstInt {
        value,
        span: span(),
    }
}
fn text(value: &str) -> Instruction {
    Instruction::ConstString {
        value: value.into(),
        span: span(),
    }
}
fn value_limits() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 65_536,
        max_logical_nodes: 10_000,
        max_logical_slots: 10_000,
        max_logical_string_bytes: 65_536,
        max_depth: 64,
        max_stored_nodes: 100_000,
        max_stored_slots: 100_000,
        max_stored_string_bytes: 1_000_000,
        max_reference_copies: 100_000,
        max_work: 10_000_000,
    }
}
fn limits() -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions: 100_000,
            deadline: None,
            cancellation: Default::default(),
            max_stdout_bytes: 65_536,
            max_string_bytes: 65_536,
        },
        values: value_limits(),
        max_call_depth: 64,
        max_operand_slots: 1_024,
        max_frame_slots: 1_024,
        max_workspace_bytes: 100_000_000,
        max_work: 100_000_000,
    }
}
fn prepare(parts: Vec<(FunctionSignature, Vec<Instruction>)>) -> VerifiedProgram {
    let (functions, signatures): (Vec<_>, Vec<_>) = parts
        .into_iter()
        .enumerate()
        .map(|(index, (signature, code))| {
            let f = BytecodeFunction::with_arity_and_locals(
                format!("f{index}"),
                span(),
                signature.parameter_types.len(),
                signature.local_types.len(),
                code,
            );
            (f, signature)
        })
        .unzip();
    prepare_program(
        BytecodeProgram::typed(FunctionId::new(0), functions, None, signatures),
        &PreparationLimits {
            max_functions: 64,
            max_instructions: 10_000,
            max_type_slots: 1_024,
            max_stack_depth: 256,
            max_pending_nodes: 10_000,
            max_input_text_bytes: 1_000_000,
            max_saved_state_slots: 10_000_000,
            max_workspace_bytes: 100_000_000,
            max_work: 100_000_000,
        },
    )
    .unwrap()
}
fn scalar(code: Vec<Instruction>, result: Type) -> VerifiedProgram {
    prepare(vec![(FunctionSignature::new(vec![], result, vec![]), code)])
}
fn call() -> Instruction {
    Instruction::Call {
        target: FunctionId::new(1),
        argc: 1,
        span: span(),
    }
}
fn multi_frame() -> VerifiedProgram {
    // The caller's retained operand survives two calls. Both caller locals and
    // callee params/locals exist together, including unused local slots.
    prepare(vec![
        (
            FunctionSignature::new(vec![], Type::Int, vec![Type::Int, Type::String]),
            vec![
                int(100),
                int(1),
                call(),
                call(),
                op!(IntAdd),
                op!(ReturnValue),
            ],
        ),
        (
            FunctionSignature::new(vec![Type::Int], Type::Int, vec![Type::Int, Type::String]),
            vec![
                Instruction::LoadParam {
                    index: 0,
                    span: span(),
                },
                int(1),
                op!(IntAdd),
                op!(ReturnValue),
            ],
        ),
    ])
}
fn vm_error(
    proof: &VerifiedProgram,
    policy: &CheckedExecutionLimits,
    kind: Limit,
) -> CheckedRuntimeError {
    let failure = run_checked(proof, policy).unwrap_err();
    assert_eq!(failure.kind, Error::LimitExceeded { kind }, "{failure:?}");
    assert!(failure.execution_usage.instructions <= policy.execution.max_instructions);
    assert!(failure.execution_usage.work <= policy.max_work);
    assert!(failure.execution_usage.workspace_bytes <= policy.max_workspace_bytes);
    assert!(failure.execution_usage.peak_frames <= policy.max_call_depth);
    assert!(failure.execution_usage.peak_operand_slots <= policy.max_operand_slots);
    assert!(failure.execution_usage.peak_frame_slots <= policy.max_frame_slots);
    failure
}
fn value_error(proof: &VerifiedProgram, policy: &CheckedExecutionLimits, kind: ValueLimitKind) {
    let failure = run_checked(proof, policy).unwrap_err();
    assert_eq!(
        failure.kind,
        Error::Value {
            error: ValueError::LimitExceeded { kind }
        },
        "{failure:?}"
    );
    assert!(failure.value_usage.stored_nodes <= policy.values.max_stored_nodes);
    assert!(failure.value_usage.stored_slots <= policy.values.max_stored_slots);
    assert!(failure.value_usage.stored_string_bytes <= policy.values.max_stored_string_bytes);
    assert!(failure.value_usage.reference_copies <= policy.values.max_reference_copies);
    assert!(failure.value_usage.work <= policy.values.max_work);
}

#[test]
fn instruction_budget_is_cumulative_across_calls_with_an_exact_boundary() {
    let proof = multi_frame();
    let full = run_checked(&proof, &limits()).unwrap();
    assert_eq!(full.instructions_executed, 14);
    let mut policy = limits();
    policy.execution.max_instructions = 14;
    run_checked(&proof, &policy).unwrap();
    policy.execution.max_instructions = 13;
    let failure = vm_error(&proof, &policy, Limit::Instructions);
    assert_eq!(failure.execution_usage.instructions, 13);
}

#[test]
fn operand_and_frame_slots_count_all_simultaneously_live_frames() {
    let proof = multi_frame();
    let full = run_checked(&proof, &limits()).unwrap();
    assert_eq!(full.execution_usage.peak_operand_slots, 3);
    assert_eq!(full.execution_usage.peak_frames, 2);
    assert_eq!(full.execution_usage.peak_frame_slots, 5);
    let mut read = ValueContext::scalar_only(value_limits());
    assert_eq!(
        read.as_int(full.return_value.as_ref().unwrap()).unwrap(),
        103
    );
    for kind in [Limit::CallDepth, Limit::OperandSlots, Limit::FrameSlots] {
        let mut policy = limits();
        match kind {
            Limit::CallDepth => policy.max_call_depth = 2,
            Limit::OperandSlots => policy.max_operand_slots = 3,
            Limit::FrameSlots => policy.max_frame_slots = 5,
            _ => unreachable!(),
        }
        run_checked(&proof, &policy).unwrap();
        match kind {
            Limit::CallDepth => policy.max_call_depth -= 1,
            Limit::OperandSlots => policy.max_operand_slots -= 1,
            Limit::FrameSlots => policy.max_frame_slots -= 1,
            _ => unreachable!(),
        }
        vm_error(&proof, &policy, kind);
    }
}

#[test]
fn vm_work_and_requested_workspace_have_exact_cumulative_boundaries() {
    let proof = multi_frame();
    let full = run_checked(&proof, &limits()).unwrap();
    assert!(full.execution_usage.work > full.instructions_executed);
    assert!(full.execution_usage.workspace_bytes > 0);
    for kind in [Limit::Work, Limit::WorkspaceBytes] {
        let mut policy = limits();
        match kind {
            Limit::Work => policy.max_work = full.execution_usage.work,
            Limit::WorkspaceBytes => {
                policy.max_workspace_bytes = full.execution_usage.workspace_bytes
            }
            _ => unreachable!(),
        }
        run_checked(&proof, &policy).unwrap();
        match kind {
            Limit::Work => policy.max_work -= 1,
            Limit::WorkspaceBytes => policy.max_workspace_bytes -= 1,
            _ => unreachable!(),
        }
        vm_error(&proof, &policy, kind);
    }
}

#[test]
fn value_work_storage_and_reference_usage_never_reset_on_a_call() {
    let proof = multi_frame();
    let full = run_checked(&proof, &limits()).unwrap();
    assert!(full.value_usage.stored_nodes >= 6);
    assert!(full.value_usage.reference_copies >= 2);
    for kind in [
        ValueLimitKind::StoredNodes,
        ValueLimitKind::ReferenceCopies,
        ValueLimitKind::Work,
    ] {
        let mut policy = limits();
        match kind {
            ValueLimitKind::StoredNodes => {
                policy.values.max_stored_nodes = full.value_usage.stored_nodes
            }
            ValueLimitKind::ReferenceCopies => {
                policy.values.max_reference_copies = full.value_usage.reference_copies
            }
            ValueLimitKind::Work => policy.values.max_work = full.value_usage.work,
            _ => unreachable!(),
        }
        run_checked(&proof, &policy).unwrap();
        match kind {
            ValueLimitKind::StoredNodes => policy.values.max_stored_nodes -= 1,
            ValueLimitKind::ReferenceCopies => policy.values.max_reference_copies -= 1,
            ValueLimitKind::Work => policy.values.max_work -= 1,
            _ => unreachable!(),
        }
        value_error(&proof, &policy, kind);
    }
}

#[test]
fn recursion_shares_call_depth_and_absolute_controls() {
    let proof = prepare(vec![
        (
            FunctionSignature::new(vec![], Type::Unit, vec![]),
            vec![
                Instruction::Call {
                    target: FunctionId::new(1),
                    argc: 0,
                    span: span(),
                },
                op!(Return),
            ],
        ),
        (
            FunctionSignature::new(vec![], Type::Unit, vec![]),
            vec![
                Instruction::Call {
                    target: FunctionId::new(1),
                    argc: 0,
                    span: span(),
                },
                op!(Return),
            ],
        ),
    ]);
    let mut policy = limits();
    policy.max_call_depth = 4;
    let failure = vm_error(&proof, &policy, Limit::CallDepth);
    assert_eq!(failure.execution_usage.peak_frames, 4);
    assert_eq!(failure.execution_usage.instructions, 4);
    policy.execution.deadline = Some(Instant::now() - Duration::from_millis(1));
    let error = run_checked(&proof, &policy).unwrap_err();
    assert_eq!(error.kind, Error::DeadlineExceeded);
    assert_eq!(error.execution_usage.instructions, 0);
}

#[test]
fn stdout_bytes_include_utf8_and_newline_and_do_not_refund() {
    let proof = scalar(
        vec![
            text("你"),
            op!(Print),
            text("🙂"),
            op!(Println),
            op!(Return),
        ],
        Type::Unit,
    );
    let mut policy = limits();
    policy.execution.max_stdout_bytes = 8;
    let full = run_checked(&proof, &policy).unwrap();
    assert_eq!(full.stdout, "你🙂\n");
    assert_eq!(full.execution_usage.stdout_bytes, 8);
    policy.execution.max_stdout_bytes = 7;
    let failure = vm_error(&proof, &policy, Limit::StdoutBytes);
    // No partial stdout is returned; only the completed first Print is counted.
    assert_eq!(failure.execution_usage.stdout_bytes, 3);
}

#[test]
fn generated_strings_and_err_messages_obey_both_string_policies() {
    let proof = scalar(
        vec![text("你"), text("🙂"), op!(StringConcat), op!(ReturnValue)],
        Type::String,
    );
    let mut policy = limits();
    policy.execution.max_string_bytes = 7;
    policy.values.max_string_bytes = 7;
    run_checked(&proof, &policy).unwrap();
    policy.execution.max_string_bytes = 6;
    vm_error(&proof, &policy, Limit::StringBytes);
    policy.execution.max_string_bytes = 7;
    policy.values.max_string_bytes = 6;
    value_error(&proof, &policy, ValueLimitKind::StringBytes);

    let err = scalar(
        vec![text("你🙂"), op!(ResultErrInt), op!(ReturnValue)],
        Type::ResultInt,
    );
    let full = run_checked(&err, &limits()).unwrap();
    assert_eq!(
        full.return_value
            .as_ref()
            .unwrap()
            .metrics()
            .largest_string_bytes,
        7
    );
    assert_eq!(full.value_usage.stored_string_bytes, 14);
    policy = limits();
    policy.values.max_stored_string_bytes = 14;
    run_checked(&err, &policy).unwrap();
    policy.values.max_stored_string_bytes = 13;
    value_error(&err, &policy, ValueLimitKind::StoredStringBytes);
}

#[test]
fn text_scans_charge_internal_work_beyond_instruction_count() {
    let operations: Vec<fn(&str) -> (Vec<Instruction>, Type)> = vec![
        |s| {
            (
                vec![text(s), op!(StringLength), op!(ReturnValue)],
                Type::Int,
            )
        },
        |s| {
            (
                vec![
                    text(s),
                    int((s.chars().count() - 1) as i64),
                    op!(StringCharAt),
                    op!(ReturnValue),
                ],
                Type::Int,
            )
        },
        |s| {
            (
                vec![text(s), text(s), op!(StringEquals), op!(ReturnValue)],
                Type::Bool,
            )
        },
        |s| {
            (
                vec![text(s), text("z"), op!(StringContains), op!(ReturnValue)],
                Type::Bool,
            )
        },
        |s| {
            (
                vec![text(s), op!(IntFromString), op!(ReturnValue)],
                Type::ResultInt,
            )
        },
        |s| {
            (
                vec![
                    text(s),
                    int(0),
                    int(0x754c),
                    op!(StringWithCharAt),
                    op!(ReturnValue),
                ],
                Type::String,
            )
        },
        |s| {
            (
                vec![text(s), text("x"), op!(StringConcat), op!(ReturnValue)],
                Type::String,
            )
        },
    ];
    for build in operations {
        let (small_code, ty) = build("1");
        let (large_code, _) = build(&"1".repeat(512));
        let small = run_checked(&scalar(small_code, ty.clone()), &limits()).unwrap();
        let proof = scalar(large_code, ty);
        let large = run_checked(&proof, &limits()).unwrap();
        assert_eq!(small.instructions_executed, large.instructions_executed);
        assert!(large.execution_usage.work >= small.execution_usage.work + 511);
        let mut policy = limits();
        policy.max_work = large.execution_usage.work - 1;
        vm_error(&proof, &policy, Limit::Work);
    }
}

#[test]
fn cancellation_and_expired_deadlines_precede_first_instruction() {
    let proof = scalar(vec![op!(InputLine), op!(ReturnValue)], Type::String);
    let mut policy = limits();
    policy.execution.cancellation.cancel();
    let cancelled = run_checked(&proof, &policy).unwrap_err();
    assert_eq!(cancelled.kind, Error::Cancelled);
    assert_eq!(cancelled.execution_usage.instructions, 0);
    assert_eq!(cancelled.value_usage.reference_copies, 0);
    policy = limits();
    policy.execution.deadline = Some(Instant::now() - Duration::from_millis(1));
    for _ in 0..2 {
        let expired = run_checked(&proof, &policy).unwrap_err();
        assert_eq!(expired.kind, Error::DeadlineExceeded);
        assert_eq!(expired.execution_usage.instructions, 0);
    }
}

#[test]
fn a_running_loop_observes_shared_cancellation_with_a_bounded_fallback() {
    let proof = scalar(
        vec![Instruction::Jump {
            target: 0,
            span: span(),
        }],
        Type::Unit,
    );
    let mut policy = limits();
    policy.execution.max_instructions = u64::MAX;
    policy.max_work = u64::MAX;
    // This is a cooperative checkpoint test, not a hard preemption guarantee.
    policy.execution.deadline = Some(Instant::now() + Duration::from_secs(5));
    let token = policy.execution.cancellation.clone();
    let worker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(10));
        token.cancel();
    });
    let result = run_checked(&proof, &policy);
    worker.join().unwrap();
    let error = result.unwrap_err();
    assert_eq!(error.kind, Error::Cancelled);
}

#[test]
fn text_capacity_is_prechecked_before_any_value_storage_commit() {
    let proof = scalar(vec![text("synthetic text"), op!(ReturnValue)], Type::String);
    let mut policy = limits();
    // Entry-frame requests are allowed. Exact total workspace still bounds the
    // additional string temporary, without relying on an allocator's capacity.
    let baseline = run_checked(&proof, &policy).unwrap();
    policy.max_workspace_bytes = baseline.execution_usage.workspace_bytes - 1;
    let error = vm_error(&proof, &policy, Limit::WorkspaceBytes);
    assert_eq!(error.value_usage.stored_nodes, 0);
    assert_eq!(error.value_usage.stored_string_bytes, 0);
}
