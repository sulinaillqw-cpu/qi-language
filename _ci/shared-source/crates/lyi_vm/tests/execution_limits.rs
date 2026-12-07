use lyi_bytecode::{BytecodeFunction, BytecodeProgram, FunctionId, Instruction};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{ExecutionLimits, RuntimeError, Value, Vm};
use std::time::{Duration, Instant};

fn span() -> Span {
    Span::empty(SourceId::new(0), 17)
}
fn program(code: Vec<Instruction>) -> BytecodeProgram {
    BytecodeProgram::new(
        FunctionId::new(0),
        vec![BytecodeFunction::new("main", span(), code)],
    )
}
fn limits(n: u64) -> ExecutionLimits {
    ExecutionLimits {
        max_instructions: n,
        deadline: None,
        ..ExecutionLimits::default()
    }
}

#[test]
fn backward_loop_exhausts_exact_budget_with_origin() {
    let p = program(vec![Instruction::Jump {
        target: 0,
        span: span(),
    }]);
    let error = Vm::default().run_with_limits(&p, &limits(25)).unwrap_err();
    assert!(matches!(
        error,
        RuntimeError::ExecutionBudgetExceeded { limit: 25, .. }
    ));
    assert_eq!(error.code(), "LYI5021");
    assert_eq!(error.span(), Some(span()));
}

#[test]
fn calls_share_budget_instead_of_resetting_it() {
    let p = BytecodeProgram::new(
        FunctionId::new(0),
        vec![
            BytecodeFunction::new(
                "main",
                span(),
                vec![
                    Instruction::Call {
                        target: FunctionId::new(1),
                        argc: 0,
                        span: span(),
                    },
                    Instruction::Return { span: span() },
                ],
            ),
            BytecodeFunction::new("helper", span(), vec![Instruction::Return { span: span() }]),
        ],
    );
    assert_eq!(
        Vm::default()
            .run_with_limits(&p, &limits(2))
            .unwrap_err()
            .code(),
        "LYI5021"
    );
    assert!(Vm::default().run_with_limits(&p, &limits(3)).is_ok());
}

#[test]
fn zero_budget_cannot_execute_even_return() {
    let p = program(vec![Instruction::Return { span: span() }]);
    assert_eq!(
        Vm::default()
            .run_with_limits(&p, &limits(0))
            .unwrap_err()
            .code(),
        "LYI5021"
    );
}

#[test]
fn cancellation_before_and_during_a_running_loop() {
    let p = program(vec![Instruction::Jump {
        target: 0,
        span: span(),
    }]);
    let opts = limits(u64::MAX);
    let token = opts.cancellation.clone();
    let worker = std::thread::spawn(move || Vm::default().run_with_limits(&p, &opts));
    token.cancel();
    assert_eq!(worker.join().unwrap().unwrap_err().code(), "LYI5022");
    let opts = limits(10);
    opts.cancellation.cancel();
    assert_eq!(
        Vm::default()
            .run_with_limits(&program(vec![Instruction::Return { span: span() }]), &opts)
            .unwrap_err()
            .code(),
        "LYI5022"
    );
}

#[test]
fn expired_and_active_deadline_stop_execution() {
    let p = program(vec![Instruction::Jump {
        target: 0,
        span: span(),
    }]);
    let opts = ExecutionLimits {
        deadline: Some(Instant::now()),
        ..limits(u64::MAX)
    };
    assert_eq!(
        Vm::default().run_with_limits(&p, &opts).unwrap_err().code(),
        "LYI5023"
    );
    let opts = ExecutionLimits {
        deadline: Some(Instant::now() + Duration::from_millis(5)),
        ..limits(u64::MAX)
    };
    assert_eq!(
        Vm::default().run_with_limits(&p, &opts).unwrap_err().code(),
        "LYI5023"
    );
}

#[test]
fn automated_input_is_rejected_before_reading_stdin() {
    let p = program(vec![
        Instruction::InputLine { span: span() },
        Instruction::ReturnValue { span: span() },
    ]);
    assert_eq!(
        Vm::default()
            .run_with_limits(&p, &limits(10))
            .unwrap_err()
            .code(),
        "LYI5024"
    );
}

#[test]
fn string_growth_and_stdout_are_bounded() {
    let p = program(vec![
        Instruction::ConstString {
            value: "abc".into(),
            span: span(),
        },
        Instruction::ConstString {
            value: "def".into(),
            span: span(),
        },
        Instruction::StringConcat { span: span() },
        Instruction::ReturnValue { span: span() },
    ]);
    let opts = ExecutionLimits {
        max_string_bytes: 5,
        ..limits(10)
    };
    assert_eq!(
        Vm::default().run_with_limits(&p, &opts).unwrap_err().code(),
        "LYI5025"
    );
    let p = program(vec![
        Instruction::ConstString {
            value: "abc".into(),
            span: span(),
        },
        Instruction::Println { span: span() },
        Instruction::Return { span: span() },
    ]);
    let opts = ExecutionLimits {
        max_stdout_bytes: 3,
        ..limits(10)
    };
    assert_eq!(
        Vm::default().run_with_limits(&p, &opts).unwrap_err().code(),
        "LYI5025"
    );
}

#[test]
fn embedding_checks_arguments_and_matches_legacy_results() {
    let p = BytecodeProgram::new(
        FunctionId::new(0),
        vec![BytecodeFunction::with_arity(
            "echo",
            span(),
            1,
            vec![
                Instruction::LoadParam {
                    index: 0,
                    span: span(),
                },
                Instruction::ReturnValue { span: span() },
            ],
        )],
    );
    let vm = Vm::default();
    let args = [Value::String("hello".into())];
    assert_eq!(
        vm.run_function(&p, "echo", &args).unwrap(),
        vm.run_function_with_limits(&p, "echo", &args, &limits(2))
            .unwrap()
    );
    let opts = ExecutionLimits {
        max_string_bytes: 4,
        ..limits(2)
    };
    assert_eq!(
        vm.run_function_with_limits(&p, "echo", &args, &opts)
            .unwrap_err()
            .code(),
        "LYI5025"
    );
}

#[test]
fn budgets_reset_between_invocations_but_cancellation_does_not() {
    let p = program(vec![Instruction::Return { span: span() }]);
    let opts = limits(1);
    let vm = Vm::default();
    assert!(vm.run_with_limits(&p, &opts).is_ok());
    assert!(vm.run_with_limits(&p, &opts).is_ok());
    opts.cancellation.cancel();
    assert_eq!(vm.run_with_limits(&p, &opts).unwrap_err().code(), "LYI5022");
}
