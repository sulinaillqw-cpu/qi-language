use lyi_bytecode::{
    prepare_program, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationLimits, Type,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked_function, CancellationToken, CheckedExecutionLimitKind, CheckedExecutionLimits,
    CheckedRuntimeErrorKind, ExecutionLimits, RuntimeError, ValueContext, ValueLimits, Vm,
};

fn span() -> Span {
    Span::new(SourceId::new(0), 0, 1)
}

fn prep_limits() -> PreparationLimits {
    PreparationLimits {
        max_functions: 64,
        max_instructions: 10_000,
        max_type_slots: 1_024,
        max_stack_depth: 256,
        max_pending_nodes: 10_000,
        max_input_text_bytes: 1_000_000,
        max_saved_state_slots: 10_000_000,
        max_workspace_bytes: 100_000_000,
        max_work: 100_000_000,
    }
}

fn value_limits() -> ValueLimits {
    ValueLimits {
        max_string_bytes: 1024 * 1024,
        max_logical_nodes: 10_000,
        max_logical_slots: 10_000,
        max_logical_string_bytes: 2 * 1024 * 1024,
        max_depth: 64,
        max_stored_nodes: 100_000,
        max_stored_slots: 100_000,
        max_stored_string_bytes: 2 * 1024 * 1024,
        max_reference_copies: 100_000,
        max_work: 10_000_000,
    }
}

fn exec_limits(max_work: u64, cancellation: CancellationToken) -> CheckedExecutionLimits {
    CheckedExecutionLimits {
        execution: ExecutionLimits {
            max_instructions: 10_000,
            deadline: None,
            cancellation,
            max_stdout_bytes: 64 * 1024,
            max_string_bytes: 1024 * 1024,
        },
        values: value_limits(),
        max_call_depth: 64,
        max_operand_slots: 256,
        max_frame_slots: 256,
        max_workspace_bytes: 16 * 1024 * 1024,
        max_work,
    }
}

#[test]
fn v14_bitwise_operations_and_shift_bounds() {
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![
                BytecodeFunction::with_arity_and_locals(
                    "bitwise",
                    span(),
                    0,
                    0,
                    vec![
                        Instruction::ConstInt {
                            value: 0x0F0F_1234,
                            span: span(),
                        },
                        Instruction::ConstInt {
                            value: 0x00FF_00FF,
                            span: span(),
                        },
                        Instruction::IntBitAnd { span: span() },
                        Instruction::ConstInt {
                            value: 0x1000_0000,
                            span: span(),
                        },
                        Instruction::IntBitOr { span: span() },
                        Instruction::ConstInt {
                            value: 0x0000_00FF,
                            span: span(),
                        },
                        Instruction::IntBitXor { span: span() },
                        Instruction::ConstInt {
                            value: 4,
                            span: span(),
                        },
                        Instruction::IntShiftLeft { span: span() },
                        Instruction::ConstInt {
                            value: 4,
                            span: span(),
                        },
                        Instruction::IntShiftRight { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "shl_check",
                    span(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: span(),
                        },
                        Instruction::IntShiftLeft { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "shr_check",
                    span(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: span(),
                        },
                        Instruction::IntShiftRight { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
            ],
            None,
            vec![
                FunctionSignature::new(vec![], Type::Int, vec![]),
                FunctionSignature::new(vec![Type::Int, Type::Int], Type::Int, vec![]),
                FunctionSignature::new(vec![Type::Int, Type::Int], Type::Int, vec![]),
            ],
        ),
        &prep_limits(),
    )
    .unwrap();

    let limits = exec_limits(100_000, CancellationToken::default());
    let mut ctx = ValueContext::scalar_only(limits.values.clone());
    let exec = run_checked_function(&program, FunctionId::new(0), &[], &limits).unwrap();
    let expected = ((((0x0F0F_1234i64 & 0x00FF_00FF) | 0x1000_0000) ^ 0x0000_00FF) << 4) >> 4;
    assert_eq!(ctx.as_int(&exec.return_value.unwrap()).unwrap(), expected);

    // 1 << 63 == i64::MIN and i64::MIN >> 1 == -4611686018427387904
    let a = ctx.integer(1).unwrap();
    let b = ctx.integer(63).unwrap();
    let shifted = run_checked_function(&program, FunctionId::new(1), &[a, b], &limits)
        .unwrap()
        .return_value
        .unwrap();
    assert_eq!(ctx.as_int(&shifted).unwrap(), i64::MIN);

    let one = ctx.integer(1).unwrap();
    let rshifted = run_checked_function(&program, FunctionId::new(2), &[shifted, one], &limits)
        .unwrap()
        .return_value
        .unwrap();
    assert_eq!(ctx.as_int(&rshifted).unwrap(), i64::MIN >> 1);

    // Out-of-range shifts (< 0 or >= 64) fail cleanly with RuntimeError::IntegerArithmetic.
    for bad in [-1i64, 64, 128] {
        let x = ctx.integer(1).unwrap();
        let s = ctx.integer(bad).unwrap();
        let err =
            run_checked_function(&program, FunctionId::new(1), &[x, s], &limits).unwrap_err();
        assert!(matches!(
            err.kind,
            CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
                operation: "<<",
                ..
            })
        ));
        let x2 = ctx.integer(1).unwrap();
        let s2 = ctx.integer(bad).unwrap();
        let err2 =
            run_checked_function(&program, FunctionId::new(2), &[x2, s2], &limits).unwrap_err();
        assert!(matches!(
            err2.kind,
            CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
                operation: ">>",
                ..
            })
        ));
    }
}

#[test]
fn v14_crypto_primitives_and_cooperative_limits() {
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![
                BytecodeFunction::with_arity_and_locals(
                    "main",
                    span(),
                    0,
                    0,
                    vec![Instruction::Return { span: span() }],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "sha",
                    span(),
                    1,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::CryptoSha256 { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "hmac",
                    span(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: span(),
                        },
                        Instruction::CryptoHmacSha256 { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "ct_eq",
                    span(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: span(),
                        },
                        Instruction::CryptoConstantTimeEq { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
            ],
            None,
            vec![
                FunctionSignature::new(vec![], Type::Unit, vec![]),
                FunctionSignature::new(vec![Type::String], Type::String, vec![]),
                FunctionSignature::new(vec![Type::String, Type::String], Type::String, vec![]),
                FunctionSignature::new(vec![Type::String, Type::String], Type::Bool, vec![]),
            ],
        ),
        &prep_limits(),
    )
    .unwrap();

    let limits = exec_limits(100_000, CancellationToken::default());
    let mut ctx = ValueContext::scalar_only(limits.values.clone());

    let abc = ctx.string("abc").unwrap();
    let sha_exec = run_checked_function(&program, FunctionId::new(1), &[abc], &limits).unwrap();
    assert_eq!(
        ctx.as_string(&sha_exec.return_value.unwrap()).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(sha_exec.execution_usage.instructions, 3);

    let key = ctx.string("Jefe").unwrap();
    let msg = ctx.string("what do ya want for nothing?").unwrap();
    let hmac_exec =
        run_checked_function(&program, FunctionId::new(2), &[key, msg], &limits).unwrap();
    assert_eq!(
        ctx.as_string(&hmac_exec.return_value.unwrap()).unwrap(),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(hmac_exec.execution_usage.instructions, 4);

    let left = ctx.string("digest-alpha").unwrap();
    let right_eq = ctx.string("digest-alpha").unwrap();
    let right_ne = ctx.string("digest-beta!").unwrap();
    let eq_val = run_checked_function(&program, FunctionId::new(3), &[left, right_eq], &limits)
        .unwrap()
        .return_value
        .unwrap();
    assert!(ctx.as_bool(&eq_val).unwrap());
    let left2 = ctx.string("digest-alpha").unwrap();
    let ne_val = run_checked_function(&program, FunctionId::new(3), &[left2, right_ne], &limits)
        .unwrap()
        .return_value
        .unwrap();
    assert!(!ctx.as_bool(&ne_val).unwrap());

    // Cooperative max_work limit aborts large SHA-256 deterministically.
    let big_limits = exec_limits(500, CancellationToken::default());
    let mut big_ctx = ValueContext::scalar_only(big_limits.values.clone());
    let big_input = big_ctx.string(&"A".repeat(4096)).unwrap();
    let err = run_checked_function(&program, FunctionId::new(1), &[big_input], &big_limits)
        .unwrap_err();
    assert_eq!(
        err.kind,
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::Work
        }
    );

    // Pre-cancelled token aborts before running crypto.
    let token = CancellationToken::default();
    token.cancel();
    let cancel_limits = exec_limits(100_000, token);
    let mut cancel_ctx = ValueContext::scalar_only(cancel_limits.values.clone());
    let input = cancel_ctx.string("abc").unwrap();
    let err = run_checked_function(&program, FunctionId::new(1), &[input], &cancel_limits)
        .unwrap_err();
    assert_eq!(err.kind, CheckedRuntimeErrorKind::Cancelled);

    // Legacy VM strictly rejects v14 instructions.
    assert!(matches!(
        Vm::default().run(program.program()),
        Err(RuntimeError::UnsupportedLegacyProgram { .. })
    ));
}
