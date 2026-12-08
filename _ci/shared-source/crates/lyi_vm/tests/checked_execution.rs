use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lyi_bytecode::{
    prepare_program, BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationLimits, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{
    run_checked, CheckedExecutionLimits, CheckedRuntimeErrorKind, CheckedValue, ExecutionLimits,
    OptionInt, ResultInt, Value, ValueContext, ValueLimits, Vm,
};

fn span() -> Span {
    Span::empty(SourceId::new(71), 11)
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
fn boolean(value: bool) -> Instruction {
    Instruction::ConstBool {
        value,
        span: span(),
    }
}

// Fixture policies, deliberately explicit rather than application defaults.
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
fn prepare(program: BytecodeProgram) -> VerifiedProgram {
    prepare_program(
        program,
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
    .expect("synthetic typed program verifies")
}
fn function(name: &str, signature: &FunctionSignature, code: Vec<Instruction>) -> BytecodeFunction {
    BytecodeFunction::with_arity_and_locals(
        name,
        span(),
        signature.parameter_types.len(),
        signature.local_types.len(),
        code,
    )
}
fn typed(code: Vec<Instruction>, result: Type) -> VerifiedProgram {
    let sig = FunctionSignature::new(vec![], result, vec![]);
    prepare(BytecodeProgram::typed(
        FunctionId::new(0),
        vec![function("main", &sig, code)],
        None,
        vec![sig],
    ))
}

#[derive(Debug, PartialEq, Eq)]
enum Observed {
    String(String),
    Bool(bool),
    Int(i64),
    Float(lyi_hir::FiniteFloat),
    Option(Option<i64>),
    Result(Result<i64, (String, Span)>),
}
fn observe(value: &CheckedValue, ty: &Type) -> Observed {
    let mut ctx = ValueContext::scalar_only(value_limits());
    match ty {
        Type::String => Observed::String(ctx.as_string(value).unwrap().into()),
        Type::Bool => Observed::Bool(ctx.as_bool(value).unwrap()),
        Type::Int => Observed::Int(ctx.as_int(value).unwrap()),
        Type::Float => Observed::Float(ctx.as_float(value).unwrap()),
        Type::OptionInt => Observed::Option(ctx.as_option_int(value).unwrap()),
        Type::ResultInt => Observed::Result(
            ctx.as_result_int(value)
                .unwrap()
                .map_err(|(m, s)| (m.into(), s)),
        ),
        _ => panic!("only scalar fixture values are observed here"),
    }
}
fn observe_legacy(value: Value) -> Observed {
    match value {
        Value::String(v) => Observed::String(v),
        Value::Bool(v) => Observed::Bool(v),
        Value::Int(v) => Observed::Int(v),
        Value::Float(v) => Observed::Float(v),
        Value::OptionInt(OptionInt::Some(v)) => Observed::Option(Some(v)),
        Value::OptionInt(OptionInt::None) => Observed::Option(None),
        Value::ResultInt(ResultInt::Ok(v)) => Observed::Result(Ok(v)),
        Value::ResultInt(ResultInt::Err(e)) => Observed::Result(Err((e.message, e.origin))),
    }
}

#[test]
fn scalar_and_fixed_container_opcode_matrix_matches_literals_and_legacy() {
    use Observed::{Bool as B, Int as I, Option as O, Result as R, String as S};
    // Each row has a literal oracle as well as an independently constructed
    // Legacy program. Production never erases a Typed proof for execution.
    let cases = vec![
        (
            "const_string",
            vec![text("你🙂")],
            Type::String,
            S("你🙂".into()),
        ),
        ("const_bool", vec![boolean(false)], Type::Bool, B(false)),
        ("const_int", vec![int(i64::MIN)], Type::Int, I(i64::MIN)),
        (
            "empty",
            vec![text(""), op!(StringIsEmpty)],
            Type::Bool,
            B(true),
        ),
        (
            "absolute",
            vec![text("C:/synthetic"), op!(PathIsAbsolute)],
            Type::Bool,
            B(true),
        ),
        (
            "relative",
            vec![text("C:synthetic"), op!(PathIsAbsolute)],
            Type::Bool,
            B(false),
        ),
        (
            "concat",
            vec![text("你"), text("🙂"), op!(StringConcat)],
            Type::String,
            S("你🙂".into()),
        ),
        (
            "contains",
            vec![text("a你🙂z"), text("你🙂"), op!(StringContains)],
            Type::Bool,
            B(true),
        ),
        ("neg", vec![int(7), op!(IntNeg)], Type::Int, I(-7)),
        (
            "multiply",
            vec![int(-3), int(7), op!(IntMultiply)],
            Type::Int,
            I(-21),
        ),
        (
            "divide",
            vec![int(-22), int(7), op!(IntDivide)],
            Type::Int,
            I(-3),
        ),
        ("add", vec![int(19), int(23), op!(IntAdd)], Type::Int, I(42)),
        (
            "subtract",
            vec![int(19), int(23), op!(IntSubtract)],
            Type::Int,
            I(-4),
        ),
        (
            "less",
            vec![int(2), int(3), op!(IntLess)],
            Type::Bool,
            B(true),
        ),
        (
            "less_equal",
            vec![int(3), int(3), op!(IntLessOrEqual)],
            Type::Bool,
            B(true),
        ),
        (
            "greater",
            vec![int(4), int(3), op!(IntGreater)],
            Type::Bool,
            B(true),
        ),
        (
            "greater_equal",
            vec![int(3), int(3), op!(IntGreaterOrEqual)],
            Type::Bool,
            B(true),
        ),
        (
            "equal",
            vec![int(3), int(3), op!(IntEqual)],
            Type::Bool,
            B(true),
        ),
        (
            "not_equal",
            vec![int(2), int(3), op!(IntNotEqual)],
            Type::Bool,
            B(true),
        ),
        (
            "some",
            vec![int(9), op!(OptionSomeInt)],
            Type::OptionInt,
            O(Some(9)),
        ),
        ("none", vec![op!(OptionNoneInt)], Type::OptionInt, O(None)),
        (
            "unwrap_some",
            vec![int(9), op!(OptionSomeInt), int(4), op!(OptionUnwrapOrInt)],
            Type::Int,
            I(9),
        ),
        (
            "unwrap_none",
            vec![op!(OptionNoneInt), int(4), op!(OptionUnwrapOrInt)],
            Type::Int,
            I(4),
        ),
        (
            "is_some",
            vec![int(9), op!(OptionSomeInt), op!(OptionIsSomeInt)],
            Type::Bool,
            B(true),
        ),
        (
            "is_none",
            vec![op!(OptionNoneInt), op!(OptionIsSomeInt)],
            Type::Bool,
            B(false),
        ),
        (
            "ok",
            vec![int(9), op!(ResultOkInt)],
            Type::ResultInt,
            R(Ok(9)),
        ),
        (
            "err",
            vec![text("synthetic"), op!(ResultErrInt)],
            Type::ResultInt,
            R(Err(("synthetic".into(), span()))),
        ),
        (
            "unwrap_ok",
            vec![int(9), op!(ResultOkInt), int(4), op!(ResultUnwrapOrInt)],
            Type::Int,
            I(9),
        ),
        (
            "unwrap_err",
            vec![text("e"), op!(ResultErrInt), int(4), op!(ResultUnwrapOrInt)],
            Type::Int,
            I(4),
        ),
        (
            "is_ok",
            vec![int(9), op!(ResultOkInt), op!(ResultIsOkInt)],
            Type::Bool,
            B(true),
        ),
        (
            "is_err",
            vec![text("e"), op!(ResultErrInt), op!(ResultIsOkInt)],
            Type::Bool,
            B(false),
        ),
        (
            "error_message",
            vec![
                text("e"),
                op!(ResultErrInt),
                text("fallback"),
                op!(ResultErrorOrInt),
            ],
            Type::String,
            S("e".into()),
        ),
        (
            "ok_message",
            vec![
                int(9),
                op!(ResultOkInt),
                text("fallback"),
                op!(ResultErrorOrInt),
            ],
            Type::String,
            S("fallback".into()),
        ),
        (
            "checked_divide",
            vec![int(22), int(7), op!(IntCheckedDivide)],
            Type::ResultInt,
            R(Ok(3)),
        ),
        (
            "checked_zero",
            vec![int(22), int(0), op!(IntCheckedDivide)],
            Type::ResultInt,
            R(Err(("integer division by zero".into(), span()))),
        ),
        (
            "length",
            vec![text("你🙂a"), op!(StringLength)],
            Type::Int,
            I(3),
        ),
        (
            "char_at",
            vec![text("你🙂a"), int(1), op!(StringCharAt)],
            Type::Int,
            I(0x1f642),
        ),
        (
            "from_char",
            vec![int(0x1f642), op!(StringFromChar)],
            Type::String,
            S("🙂".into()),
        ),
        (
            "replace_char",
            vec![text("你🙂a"), int(1), int(0x754c), op!(StringWithCharAt)],
            Type::String,
            S("你界a".into()),
        ),
        (
            "parse",
            vec![text("-9223372036854775808"), op!(IntFromString)],
            Type::ResultInt,
            R(Ok(i64::MIN)),
        ),
        (
            "parse_reject",
            vec![text(" 7"), op!(IntFromString)],
            Type::ResultInt,
            R(Err(("string is not a valid integer".into(), span()))),
        ),
        (
            "string_equal",
            vec![text("你🙂"), text("你🙂"), op!(StringEquals)],
            Type::Bool,
            B(true),
        ),
        (
            "no_normalization",
            vec![text("é"), text("e\u{301}"), op!(StringEquals)],
            Type::Bool,
            B(false),
        ),
        (
            "format",
            vec![int(i64::MIN), op!(IntToString)],
            Type::String,
            S("-9223372036854775808".into()),
        ),
    ];
    for (name, mut code, ty, expected) in cases {
        code.push(op!(ReturnValue));
        let legacy = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new("main", span(), code.clone())],
        );
        let proof = typed(code, ty.clone());
        let result = run_checked(&proof, &limits()).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(
            observe(result.return_value.as_ref().unwrap(), &ty),
            expected,
            "{name}"
        );
        assert_eq!(
            observe_legacy(Vm::default().run(&legacy).unwrap().return_value.unwrap()),
            expected,
            "legacy {name}"
        );
        assert!(result.stdout.is_empty(), "{name}");
        assert_eq!(
            result.instructions_executed,
            result.execution_usage.instructions
        );
    }
}

#[test]
fn calls_parameters_locals_loops_branches_and_buffered_output() {
    let main_sig = FunctionSignature::new(vec![], Type::Int, vec![Type::Int]);
    let echo_sig = FunctionSignature::new(vec![Type::Int], Type::Int, vec![]);
    let main = function(
        "main",
        &main_sig,
        vec![
            int(0),
            Instruction::StoreLocal {
                index: 0,
                span: span(),
            },
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            int(3),
            op!(IntLess),
            Instruction::JumpIfFalse {
                target: 12,
                span: span(),
            },
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            int(1),
            op!(IntAdd),
            Instruction::StoreLocal {
                index: 0,
                span: span(),
            },
            boolean(true),
            op!(Assert),
            text("你"),
            op!(Print),
            boolean(true),
            op!(Println),
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 1,
                span: span(),
            },
            op!(ReturnValue),
        ],
    );
    // Replace the loop body tail with a backward jump; preserve a single exit.
    let mut main = main;
    main.instructions.insert(
        12,
        Instruction::Jump {
            target: 2,
            span: span(),
        },
    );
    if let Instruction::JumpIfFalse { target, .. } = &mut main.instructions[5] {
        *target = 13;
    }
    let echo = function(
        "echo",
        &echo_sig,
        vec![
            Instruction::LoadParam {
                index: 0,
                span: span(),
            },
            op!(ReturnValue),
        ],
    );
    let proof = prepare(BytecodeProgram::typed(
        FunctionId::new(0),
        vec![main.clone(), echo.clone()],
        None,
        vec![main_sig, echo_sig],
    ));
    let result = run_checked(&proof, &limits()).unwrap();
    assert_eq!(
        observe(result.return_value.as_ref().unwrap(), &Type::Int),
        Observed::Int(3)
    );
    assert_eq!(result.stdout, "你true\n");
    assert_eq!(result.execution_usage.peak_frames, 2);
    let legacy = Vm::default()
        .run(&BytecodeProgram::new(FunctionId::new(0), vec![main, echo]))
        .unwrap();
    assert_eq!(legacy.stdout, result.stdout);
    assert_eq!(legacy.return_value, Some(Value::Int(3)));
}

#[test]
fn unit_return_and_pop_leave_no_return_value() {
    let result = run_checked(
        &typed(vec![int(1), op!(Pop), op!(Return)], Type::Unit),
        &limits(),
    )
    .unwrap();
    assert!(result.return_value.is_none());
    assert!(result.stdout.is_empty());
}

#[test]
fn try_success_preserves_prefix_and_failure_discards_multiple_prefix_values() {
    for is_result in [false, true] {
        let ty = if is_result {
            Type::ResultInt
        } else {
            Type::OptionInt
        };
        let wrap = if is_result {
            op!(ResultOkInt)
        } else {
            op!(OptionSomeInt)
        };
        let try_op = if is_result {
            op!(TryResultInt)
        } else {
            op!(TryOptionInt)
        };
        let success = typed(
            vec![
                int(40),
                int(2),
                wrap.clone(),
                try_op.clone(),
                op!(IntAdd),
                wrap.clone(),
                op!(ReturnValue),
            ],
            ty.clone(),
        );
        let result = run_checked(&success, &limits()).unwrap();
        let expected = if is_result {
            Observed::Result(Ok(42))
        } else {
            Observed::Option(Some(42))
        };
        assert_eq!(
            observe(result.return_value.as_ref().unwrap(), &ty),
            expected
        );

        let origin = Span::empty(SourceId::new(71), 101);
        let mut code = vec![int(40), text("unused prefix")];
        if is_result {
            code.extend([
                text("original error"),
                Instruction::ResultErrInt { span: origin },
            ]);
        } else {
            code.push(op!(OptionNoneInt));
        }
        // The success edge remains statically reachable, so dispose its Int and
        // both prefixes, then form a well-typed fallback. Runtime must not run it.
        code.extend([
            try_op,
            op!(Pop),
            op!(Pop),
            op!(Pop),
            int(99),
            wrap,
            op!(ReturnValue),
        ]);
        let proof = typed(code, ty.clone());
        let result = run_checked(&proof, &limits()).unwrap();
        let expected = if is_result {
            Observed::Result(Err(("original error".into(), origin)))
        } else {
            Observed::Option(None)
        };
        assert_eq!(
            observe(result.return_value.as_ref().unwrap(), &ty),
            expected
        );
        assert!(
            result.instructions_executed < proof.program().functions[0].instructions.len() as u64
        );
    }
}

#[test]
fn result_error_origin_survives_try_across_call_frames() {
    let origin = Span::empty(SourceId::new(71), 201);
    let sig = FunctionSignature::new(vec![], Type::ResultInt, vec![]);
    let main = function(
        "main",
        &sig,
        vec![
            int(3),
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 0,
                span: span(),
            },
            op!(TryResultInt),
            op!(IntAdd),
            op!(ResultOkInt),
            op!(ReturnValue),
        ],
    );
    let leaf = function(
        "leaf",
        &sig,
        vec![
            text("kept"),
            Instruction::ResultErrInt { span: origin },
            op!(ReturnValue),
        ],
    );
    let proof = prepare(BytecodeProgram::typed(
        FunctionId::new(0),
        vec![main, leaf],
        None,
        vec![sig.clone(), sig],
    ));
    let result = run_checked(&proof, &limits()).unwrap();
    assert_eq!(
        observe(result.return_value.as_ref().unwrap(), &Type::ResultInt),
        Observed::Result(Err(("kept".into(), origin)))
    );
}

#[test]
fn dynamic_failures_keep_legacy_codes_and_spans() {
    let cases = vec![
        (
            vec![int(i64::MAX), int(1), op!(IntAdd)],
            Type::Int,
            "LYI5017",
        ),
        (vec![int(i64::MIN), op!(IntNeg)], Type::Int, "LYI5017"),
        (vec![int(1), int(0), op!(IntDivide)], Type::Int, "LYI5017"),
        (
            vec![text("你"), int(-1), op!(StringCharAt)],
            Type::Int,
            "LYI5019",
        ),
        (
            vec![int(0xd800), op!(StringFromChar)],
            Type::String,
            "LYI5020",
        ),
        // Historical replacement surrogate mapping is deliberately preserved.
        (
            vec![text("a"), int(0), int(0xd800), op!(StringWithCharAt)],
            Type::String,
            "LYI5019",
        ),
        (vec![boolean(false), op!(Assert)], Type::Unit, "LYI5007"),
    ];
    for (mut code, ty, expected_code) in cases {
        code.push(if ty == Type::Unit {
            op!(Return)
        } else {
            op!(ReturnValue)
        });
        let legacy = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new("main", span(), code.clone())],
        );
        let proof = typed(code, ty);
        let failure = run_checked(&proof, &limits()).unwrap_err();
        assert!(matches!(failure.kind, CheckedRuntimeErrorKind::Runtime(_)));
        assert_eq!(failure.code(), Some(expected_code));
        assert_eq!(failure.span, Some(span()));
        assert_eq!(
            Vm::default().run(&legacy).unwrap_err().code(),
            expected_code
        );
    }
}

#[test]
fn input_line_is_rejected_without_reading_an_open_stdin_pipe() {
    const CHILD_ENV: &str = "LYI_CHECKED_INPUT_DISABLED_CHILD";
    if std::env::var_os(CHILD_ENV).as_deref() == Some(std::ffi::OsStr::new("synthetic")) {
        let proof = typed(vec![op!(InputLine), op!(ReturnValue)], Type::String);
        let failure = run_checked(&proof, &limits()).unwrap_err();
        assert_eq!(failure.kind, CheckedRuntimeErrorKind::InputDisabled);
        assert_eq!(failure.span, Some(span()));
        assert_eq!(failure.code(), None);
        assert_eq!(failure.execution_usage.instructions, 1);
        assert_eq!(failure.value_usage.stored_nodes, 0);
        return;
    }
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "input_line_is_rejected_without_reading_an_open_stdin_pipe",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "synthetic")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .expect("owned, no-GUI synthetic test process");
    let input = child.stdin.take().unwrap();
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= end {
            let _ = child.kill();
            let _ = child.wait();
            drop(input);
            panic!("checked InputLine blocked on the deliberately open empty pipe");
        }
        thread::sleep(Duration::from_millis(10));
    }
    drop(input);
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "synthetic child: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn float(value: f64) -> Instruction {
    Instruction::ConstFloat {
        value: lyi_hir::FiniteFloat::new(value).unwrap(),
        span: span(),
    }
}
#[test]
fn float_checked_and_ordinary_vm_agree_on_arithmetic_comparison_and_conversion() {
    let cases = vec![
        (
            vec![float(2.5), float(1.5), op!(FloatAdd)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(4.0).unwrap()),
        ),
        (
            vec![float(2.5), float(1.5), op!(FloatSubtract)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(1.0).unwrap()),
        ),
        (
            vec![float(2.0), float(1.5), op!(FloatMultiply)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(3.0).unwrap()),
        ),
        (
            vec![float(3.0), float(2.0), op!(FloatDivide)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(1.5).unwrap()),
        ),
        (
            vec![float(0.0), float(-0.0), op!(FloatEqual)],
            Type::Bool,
            Observed::Bool(true),
        ),
        (
            vec![float(0.0), float(-0.0), op!(FloatNotEqual)],
            Type::Bool,
            Observed::Bool(false),
        ),
        (
            vec![float(1.0), float(2.0), op!(FloatLess)],
            Type::Bool,
            Observed::Bool(true),
        ),
        (
            vec![float(1.0), float(1.0), op!(FloatLessOrEqual)],
            Type::Bool,
            Observed::Bool(true),
        ),
        (
            vec![float(2.0), float(1.0), op!(FloatGreater)],
            Type::Bool,
            Observed::Bool(true),
        ),
        (
            vec![float(1.0), float(1.0), op!(FloatGreaterOrEqual)],
            Type::Bool,
            Observed::Bool(true),
        ),
        (
            vec![text("-1.25e1"), op!(FloatFromString)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(-12.5).unwrap()),
        ),
        (
            vec![float(-0.0), op!(FloatToString)],
            Type::String,
            Observed::String("-0.0".into()),
        ),
        (
            vec![int(7), op!(IntToFloat)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(7.0).unwrap()),
        ),
        (
            vec![float(-1.9), op!(FloatToInt)],
            Type::Int,
            Observed::Int(-1),
        ),
        (
            vec![float(1.25), op!(FloatNeg)],
            Type::Float,
            Observed::Float(lyi_hir::FiniteFloat::new(-1.25).unwrap()),
        ),
    ];
    for (mut code, result, expected) in cases {
        code.push(op!(ReturnValue));
        let execution = run_checked(&typed(code.clone(), result.clone()), &limits()).unwrap();
        assert_eq!(
            observe(execution.return_value.as_ref().unwrap(), &result),
            expected
        );
        let legacy = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new("main", span(), code)],
        );
        assert_eq!(
            observe_legacy(Vm::default().run(&legacy).unwrap().return_value.unwrap()),
            expected
        );
    }
}
#[test]
fn float_errors_are_finite_explicit_and_retain_origin_and_usage() {
    for code in [
        vec![float(1.0), float(-0.0), op!(FloatDivide), op!(ReturnValue)],
        vec![
            float(f64::MAX),
            float(2.0),
            op!(FloatMultiply),
            op!(ReturnValue),
        ],
        vec![text("NaN"), op!(FloatFromString), op!(ReturnValue)],
        vec![text("inf"), op!(FloatFromString), op!(ReturnValue)],
        vec![text("1e9999"), op!(FloatFromString), op!(ReturnValue)],
        vec![text("bad"), op!(FloatFromString), op!(ReturnValue)],
    ] {
        let error = run_checked(&typed(code.clone(), Type::Float), &limits()).unwrap_err();
        assert_eq!(error.span, Some(span()));
        assert!(error.execution_usage.instructions > 0);
        assert!(matches!(
            error.kind,
            CheckedRuntimeErrorKind::Runtime(lyi_vm::RuntimeError::FloatingPoint { .. })
        ));
        let legacy = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new("main", span(), code)],
        );
        assert_eq!(Vm::default().run(&legacy).unwrap_err().code(), "LYI5026");
    }
    let code = vec![
        float(9223372036854775808.0),
        op!(FloatToInt),
        op!(ReturnValue),
    ];
    assert!(run_checked(&typed(code, Type::Int), &limits()).is_err());
    let mut budget = limits();
    budget.values.max_stored_nodes = 0;
    assert!(run_checked(
        &typed(vec![float(1.0), op!(ReturnValue)], Type::Float),
        &budget
    )
    .is_err());
    let mut workspace = limits();
    workspace.max_workspace_bytes = 0;
    assert!(run_checked(
        &typed(
            vec![float(1.0), op!(FloatToString), op!(ReturnValue)],
            Type::String
        ),
        &workspace
    )
    .is_err());
}

#[test]
fn observer_reads_current_pc_and_locals_without_charging_program_inspection_work() {
    struct Inspect {
        pcs: Vec<usize>,
        local: Option<i64>,
    }
    impl lyi_vm::ExecutionObserver for Inspect {
        fn before_instruction(&mut self, state: &lyi_vm::DebugState<'_>) -> lyi_vm::DebugAction {
            let frame = state.frames.last().unwrap();
            self.pcs.push(frame.pc);
            if frame.pc == 2 {
                let mut values = ValueContext::scalar_only(value_limits());
                self.local = Some(values.as_int(frame.locals[0].as_ref().unwrap()).unwrap());
            }
            lyi_vm::DebugAction::Continue
        }
    }
    let signature = FunctionSignature::new(vec![], Type::Int, vec![Type::Int]);
    let code = vec![
        int(17),
        Instruction::StoreLocal {
            index: 0,
            span: span(),
        },
        Instruction::LoadLocal {
            index: 0,
            span: span(),
        },
        op!(ReturnValue),
    ];
    let program = prepare(BytecodeProgram::typed(
        FunctionId::new(0),
        vec![function("main", &signature, code)],
        None,
        vec![signature],
    ));
    let ordinary = run_checked(&program, &limits()).unwrap();
    let mut observer = Inspect {
        pcs: Vec::new(),
        local: None,
    };
    let observed = lyi_vm::run_checked_function_with_observer(
        &program,
        FunctionId::new(0),
        &[],
        &limits(),
        None,
        &mut observer,
    )
    .unwrap();
    assert_eq!(observer.pcs, vec![0, 1, 2, 3]);
    assert_eq!(observer.local, Some(17));
    assert_eq!(ordinary.execution_usage, observed.execution_usage);
    assert_eq!(ordinary.value_usage, observed.value_usage);
}
#[test]
fn observer_cancel_stops_before_instruction_execution_and_observes_shared_token() {
    struct Cancel;
    impl lyi_vm::ExecutionObserver for Cancel {
        fn before_instruction(&mut self, state: &lyi_vm::DebugState<'_>) -> lyi_vm::DebugAction {
            if state.frames.last().unwrap().pc == 1 {
                state.limits.execution.cancellation.cancel();
            }
            lyi_vm::DebugAction::Continue
        }
    }
    let program = typed(vec![int(9), op!(ReturnValue)], Type::Int);
    let error = lyi_vm::run_checked_function_with_observer(
        &program,
        FunctionId::new(0),
        &[],
        &limits(),
        None,
        &mut Cancel,
    )
    .unwrap_err();
    assert_eq!(error.kind, CheckedRuntimeErrorKind::Cancelled);
    assert_eq!(error.execution_usage.instructions, 1);
    assert_eq!(error.span, Some(span()));
}

#[test]
fn observer_does_not_see_instruction_beyond_max_instructions() {
    struct Counter {
        seen: Vec<usize>,
    }
    impl lyi_vm::ExecutionObserver for Counter {
        fn before_instruction(&mut self, state: &lyi_vm::DebugState<'_>) -> lyi_vm::DebugAction {
            self.seen.push(state.frames.last().unwrap().pc);
            lyi_vm::DebugAction::Continue
        }
    }
    let program = typed(vec![int(1), int(2), op!(IntAdd), op!(ReturnValue)], Type::Int);
    let mut lim = limits();
    lim.execution.max_instructions = 2;
    let mut observer = Counter { seen: Vec::new() };
    let error = lyi_vm::run_checked_function_with_observer(
        &program,
        FunctionId::new(0),
        &[],
        &lim,
        None,
        &mut observer,
    )
    .unwrap_err();
    assert_eq!(
        error.kind,
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: lyi_vm::CheckedExecutionLimitKind::Instructions
        }
    );
    assert_eq!(error.execution_usage.instructions, 2);
    assert_eq!(
        observer.seen,
        vec![0, 1],
        "observer must not fire for the (N+1)-th instruction past max_instructions"
    );
}

#[test]
fn v15_fast_text_and_codec_enforce_string_and_workspace_limits_before_allocating() {
    // 1. CodecBase64UrlEncode exceeding max_string_bytes must fail before allocating.
    let big = "a".repeat(200);
    let enc_prog = typed(
        vec![text(&big), op!(CodecBase64UrlEncode), op!(ReturnValue)],
        Type::String,
    );
    let mut tight_str = limits();
    tight_str.execution.max_string_bytes = 220;
    tight_str.values.max_string_bytes = 220;
    let err = lyi_vm::run_checked_function(&enc_prog, FunctionId::new(0), &[], &tight_str)
        .unwrap_err();
    assert!(
        matches!(
            err.kind,
            CheckedRuntimeErrorKind::LimitExceeded {
                kind: lyi_vm::CheckedExecutionLimitKind::StringBytes
            } | CheckedRuntimeErrorKind::Value { .. }
        ),
        "expected StringBytes limit failure, got {:?}",
        err.kind
    );

    // 2. CodecHexToBase64Url exceeding max_workspace_bytes must fail before allocating.
    let hex = "61".repeat(400);
    let hex_prog = typed(
        vec![text(&hex), op!(CodecHexToBase64Url), op!(ReturnValue)],
        Type::String,
    );
    let mut tight_ws = limits();
    tight_ws.max_workspace_bytes = 64;
    let err_ws =
        lyi_vm::run_checked_function(&hex_prog, FunctionId::new(0), &[], &tight_ws)
            .unwrap_err();
    assert_eq!(
        err_ws.kind,
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: lyi_vm::CheckedExecutionLimitKind::WorkspaceBytes
        }
    );
}

#[test]
fn runtime_error_populates_multi_frame_backtrace_innermost_first() {
    let call_mid_span = Span::new(SourceId::new(91), 10, 20);
    let call_leaf_span = Span::new(SourceId::new(91), 30, 40);
    let div_zero_span = Span::new(SourceId::new(91), 50, 60);

    let sig = FunctionSignature::new(vec![], Type::Int, vec![]);
    let main_fn = function(
        "main",
        &sig,
        vec![
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 0,
                span: call_mid_span,
            },
            op!(ReturnValue),
        ],
    );
    let mid_fn = function(
        "mid",
        &sig,
        vec![
            Instruction::Call {
                target: FunctionId::new(2),
                argc: 0,
                span: call_leaf_span,
            },
            op!(ReturnValue),
        ],
    );
    let leaf_fn = function(
        "leaf",
        &sig,
        vec![
            int(10),
            int(0),
            Instruction::IntDivide {
                span: div_zero_span,
            },
            op!(ReturnValue),
        ],
    );

    let proof = prepare(BytecodeProgram::typed(
        FunctionId::new(0),
        vec![main_fn, mid_fn, leaf_fn],
        None,
        vec![sig.clone(), sig.clone(), sig],
    ));
    let err = run_checked(&proof, &limits()).unwrap_err();
    assert_eq!(err.code(), Some("LYI5017"));
    assert_eq!(err.span, Some(div_zero_span));
    assert_eq!(err.backtrace.len(), 3);
    assert_eq!(err.backtrace[0].name, "leaf");
    assert_eq!(err.backtrace[0].function, FunctionId::new(2));
    assert_eq!(err.backtrace[0].pc, 2);
    assert_eq!(err.backtrace[0].span, Some(div_zero_span));

    assert_eq!(err.backtrace[1].name, "mid");
    assert_eq!(err.backtrace[1].function, FunctionId::new(1));
    assert_eq!(err.backtrace[1].pc, 0);
    assert_eq!(err.backtrace[1].span, Some(call_leaf_span));

    assert_eq!(err.backtrace[2].name, "main");
    assert_eq!(err.backtrace[2].function, FunctionId::new(0));
    assert_eq!(err.backtrace[2].pc, 0);
    assert_eq!(err.backtrace[2].span, Some(call_mid_span));
}
