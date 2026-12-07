use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use lyi_bytecode::schema::{RawDecl, RawDeclKind, Schema, SchemaLimits};
use lyi_bytecode::{
    check_legacy_program, BytecodeFunction, BytecodeProfile, BytecodeProgram, FunctionId,
    FunctionSignature, Instruction, LegacyProgramError, Type, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};
use lyi_vm::{run, ExecutionLimits, RuntimeError, Value, Vm, VmExecution};

fn span() -> Span {
    Span::empty(SourceId::new(0), 17)
}

fn schema(nonempty: bool) -> Schema {
    let declarations = if nonempty {
        vec![RawDecl {
            id: 7,
            name: "Unused".to_owned(),
            kind: RawDeclKind::Struct(Vec::new()),
        }]
    } else {
        Vec::new()
    };
    Schema::validate(
        &declarations,
        &SchemaLimits {
            max_declarations: 1,
            max_fields_per_struct: 0,
            max_variants_per_enum: 0,
            max_payloads_per_variant: 0,
            max_total_members: 0,
            max_name_bytes: 16,
            max_total_name_bytes: 16,
            max_depth: 1,
            max_validation_work: 1_000,
        },
    )
    .expect("synthetic schema validates")
}

fn signature() -> FunctionSignature {
    FunctionSignature::new(Vec::new(), Type::Unit, Vec::new())
}

fn functions() -> Vec<BytecodeFunction> {
    // If the gate is bypassed, this first instruction fails with stack
    // underflow. None of the rejection assertions can pass after execution.
    vec![BytecodeFunction::new(
        "main",
        span(),
        vec![Instruction::Assert { span: span() }],
    )]
}

fn raw(
    profile: BytecodeProfile,
    schema: Option<Schema>,
    signatures: Option<Vec<FunctionSignature>>,
) -> BytecodeProgram {
    BytecodeProgram::with_metadata(
        BYTECODE_VERSION,
        FunctionId::new(0),
        functions(),
        profile,
        schema,
        signatures,
    )
}

fn rejected_programs() -> Vec<BytecodeProgram> {
    vec![
        BytecodeProgram::typed(FunctionId::new(0), functions(), None, vec![signature()]),
        raw(BytecodeProfile::Typed, None, None),
        // Synthetic unknown in-memory profile, not a wire allocation.
        raw(BytecodeProfile::Unsupported(u32::MAX), None, None),
        raw(BytecodeProfile::Legacy, Some(schema(false)), None),
        raw(BytecodeProfile::Legacy, Some(schema(true)), None),
        raw(BytecodeProfile::Legacy, None, Some(Vec::new())),
        raw(BytecodeProfile::Legacy, None, Some(vec![signature()])),
        raw(
            BytecodeProfile::Legacy,
            None,
            Some(vec![FunctionSignature::new(
                vec![Type::Int],
                Type::Unit,
                vec![Type::String],
            )]),
        ),
        raw(
            BytecodeProfile::Legacy,
            Some(schema(false)),
            Some(vec![signature()]),
        ),
    ]
}

fn assert_rejected(result: Result<VmExecution, RuntimeError>, expected: LegacyProgramError) {
    let error = result.expect_err("non-legacy shape must be rejected before execution");
    assert_eq!(
        error,
        RuntimeError::UnsupportedLegacyProgram { error: expected }
    );
    assert_eq!(error.code(), "LYI5001");
    assert_eq!(error.span(), None);
    assert!(error.to_string().contains("legacy execution"));
}

#[test]
fn every_old_entry_point_rejects_new_unknown_and_disguised_shapes() {
    let vm = Vm::default();
    let limits = ExecutionLimits::default();
    for program in rejected_programs() {
        let expected = check_legacy_program(&program).expect_err("fixture is not legacy");
        assert_rejected(vm.run(&program), expected);
        assert_rejected(vm.run_with_limits(&program, &limits), expected);
        assert_rejected(vm.run_function(&program, "main", &[]), expected);
        assert_rejected(
            vm.run_function_with_limits(&program, "main", &[], &limits),
            expected,
        );
        assert_rejected(run(&program), expected);
    }
}

#[test]
fn profile_rejection_precedes_name_arity_budget_and_argument_size_checks() {
    let limits = ExecutionLimits {
        max_instructions: 0,
        max_string_bytes: 0,
        max_stdout_bytes: 0,
        ..ExecutionLimits::default()
    };
    let arguments = [Value::String("synthetic argument".to_owned())];
    for program in rejected_programs() {
        let expected = check_legacy_program(&program).expect_err("fixture is not legacy");
        assert_rejected(Vm::default().run_with_limits(&program, &limits), expected);
        assert_rejected(
            Vm::default().run_function(&program, "missing", &arguments),
            expected,
        );
        assert_rejected(
            Vm::default().run_function_with_limits(&program, "main", &arguments, &limits),
            expected,
        );
    }
    // The placement of the shared gate before arguments.to_vec is also reviewed
    // in source. These results alone do not dynamically observe allocation.
}

#[test]
fn unsupported_versions_keep_the_original_error_and_take_precedence() {
    let program = BytecodeProgram::with_metadata(
        BYTECODE_VERSION + 1,
        FunctionId::new(0),
        functions(),
        BytecodeProfile::Typed,
        Some(schema(false)),
        Some(vec![signature()]),
    );
    let limits = ExecutionLimits::default();
    for result in [
        Vm::default().run(&program),
        Vm::default().run_with_limits(&program, &limits),
        Vm::default().run_function(&program, "main", &[]),
        Vm::default().run_function_with_limits(&program, "main", &[], &limits),
        run(&program),
    ] {
        let error = result.unwrap_err();
        assert_eq!(
            error,
            RuntimeError::UnsupportedBytecodeVersion {
                found: BYTECODE_VERSION + 1
            }
        );
        assert_eq!(error.code(), "LYI5001");
        assert_eq!(error.span(), None);
        assert!(error.to_string().contains("unsupported bytecode version"));
    }
}

#[test]
fn legal_legacy_programs_keep_all_five_entry_point_behaviors() {
    let program = BytecodeProgram::new(
        FunctionId::new(0),
        vec![
            BytecodeFunction::new(
                "main",
                span(),
                vec![
                    Instruction::ConstString {
                        value: "legacy".to_owned(),
                        span: span(),
                    },
                    Instruction::Println { span: span() },
                    Instruction::Return { span: span() },
                ],
            ),
            BytecodeFunction::with_arity(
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
            ),
        ],
    );
    let limits = ExecutionLimits::default();
    for execution in [
        Vm::default().run(&program).unwrap(),
        Vm::default().run_with_limits(&program, &limits).unwrap(),
        run(&program).unwrap(),
    ] {
        assert_eq!(execution.stdout, "legacy\n");
        assert_eq!(execution.return_value, None);
    }
    for execution in [
        Vm::default()
            .run_function(&program, "echo", &[Value::Int(7)])
            .unwrap(),
        Vm::default()
            .run_function_with_limits(&program, "echo", &[Value::Int(7)], &limits)
            .unwrap(),
    ] {
        assert_eq!(execution.stdout, "");
        assert_eq!(execution.return_value, Some(Value::Int(7)));
    }
}

#[test]
fn the_legacy_gate_does_not_replace_existing_runtime_stack_errors() {
    let program = BytecodeProgram::new(FunctionId::new(0), functions());
    assert!(check_legacy_program(&program).is_ok());
    assert_eq!(Vm::default().run(&program).unwrap_err().code(), "LYI5004");
}

#[test]
fn stdin_is_not_read_before_profile_rejection() {
    const CHILD_ENV: &str = "LYI_PROFILE_REJECTION_STDIN_CHILD";
    if std::env::var_os(CHILD_ENV).as_deref() == Some(std::ffi::OsStr::new("probe")) {
        let limits = ExecutionLimits::default();
        for mut program in rejected_programs() {
            program.functions[0].instructions = vec![
                Instruction::InputLine { span: span() },
                Instruction::Pop { span: span() },
                Instruction::Return { span: span() },
            ];
            let expected = check_legacy_program(&program).expect_err("fixture is not legacy");
            assert_rejected(Vm::default().run(&program), expected);
            assert_rejected(run(&program), expected);
            assert_rejected(Vm::default().run_function(&program, "main", &[]), expected);
            assert_rejected(Vm::default().run_with_limits(&program, &limits), expected);
            assert_rejected(
                Vm::default().run_function_with_limits(&program, "main", &[], &limits),
                expected,
            );
        }
        return;
    }

    let mut command = Command::new(std::env::current_exe().expect("current test executable"));
    command
        .args([
            "--exact",
            "stdin_is_not_read_before_profile_rejection",
            "--test-threads=1",
        ])
        .env(CHILD_ENV, "probe")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW for this synthetic child only.
    }
    let mut child = command.spawn().expect("spawn isolated stdin probe");
    // Keep the pipe open without bytes. A regression that executes InputLine
    // would block; only this owned synthetic test process is ever terminated.
    let input = child.stdin.take().expect("owned stdin pipe");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if child.try_wait().expect("observe synthetic child").is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            drop(input);
            panic!("synthetic stdin probe timed out; InputLine may have run before rejection");
        }
        thread::sleep(Duration::from_millis(10));
    }
    drop(input);
    let output = child
        .wait_with_output()
        .expect("collect synthetic child result");
    assert!(
        output.status.success(),
        "stdin probe failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
