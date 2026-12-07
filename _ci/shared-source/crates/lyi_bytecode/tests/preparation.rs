use lyi_bytecode::{
    prepare_program,
    schema::{RawDecl, RawDeclKind, Schema, SchemaLimits},
    BytecodeFunction, BytecodeProfile, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationError, PreparationErrorKind as Error, PreparationLimitKind as Limit,
    PreparationLimits, Type, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};

fn span() -> Span {
    Span::new(SourceId::new(17), 20, 29)
}

macro_rules! op {
    ($variant:ident) => {
        Instruction::$variant { span: span() }
    };
}

fn int() -> Instruction {
    Instruction::ConstInt {
        value: 7,
        span: span(),
    }
}

fn string() -> Instruction {
    Instruction::ConstString {
        value: "你🙂".into(),
        span: span(),
    }
}

fn boolean() -> Instruction {
    Instruction::ConstBool {
        value: true,
        span: span(),
    }
}

fn limits() -> PreparationLimits {
    PreparationLimits {
        max_functions: 1_000,
        max_instructions: 100_000,
        max_type_slots: 10_000,
        max_stack_depth: 1_000,
        max_pending_nodes: 100_000,
        max_input_text_bytes: 1_000_000,
        max_saved_state_slots: 10_000_000,
        max_workspace_bytes: 100_000_000,
        max_work: 100_000_000,
    }
}

fn signature(parameters: Vec<Type>, result: Type, locals: Vec<Type>) -> FunctionSignature {
    FunctionSignature::new(parameters, result, locals)
}

fn function(
    name: &str,
    signature: &FunctionSignature,
    instructions: Vec<Instruction>,
) -> BytecodeFunction {
    BytecodeFunction::with_arity_and_locals(
        name,
        span(),
        signature.parameter_types.len(),
        signature.local_types.len(),
        instructions,
    )
}

fn program(instructions: Vec<Instruction>, result: Type, locals: Vec<Type>) -> BytecodeProgram {
    let sig = signature(vec![], result, locals);
    BytecodeProgram::typed(
        FunctionId::new(0),
        vec![function("main", &sig, instructions)],
        None,
        vec![sig],
    )
}

fn unit(instructions: Vec<Instruction>) -> BytecodeProgram {
    program(instructions, Type::Unit, vec![])
}

fn minimal() -> BytecodeProgram {
    unit(vec![op!(Return)])
}

fn error(program: BytecodeProgram) -> PreparationError {
    prepare_program(program, &limits()).unwrap_err()
}

fn expect(program: BytecodeProgram, expected: Error) {
    assert_eq!(error(program).kind, expected);
}

fn succeeds(program: BytecodeProgram) {
    prepare_program(program, &limits()).unwrap();
}

fn schema() -> Schema {
    Schema::validate(
        &[RawDecl {
            id: 41,
            name: "Record".into(),
            kind: RawDeclKind::Struct(vec![]),
        }],
        &SchemaLimits {
            max_declarations: 1,
            max_fields_per_struct: 0,
            max_variants_per_enum: 0,
            max_payloads_per_variant: 0,
            max_total_members: 0,
            max_name_bytes: 16,
            max_total_name_bytes: 16,
            max_depth: 1,
            max_validation_work: 10_000,
        },
    )
    .unwrap()
}

#[test]
fn immutable_owned_snapshot_and_clone_share_the_exact_program() {
    let input = unit(vec![string(), op!(Pop), op!(Return)]);
    let mut unrelated_input_clone = input.clone();
    let proof = prepare_program(input, &limits()).unwrap();
    unrelated_input_clone.functions[0].name = "changed".into();
    unrelated_input_clone.functions[0].instructions.clear();
    let clone = proof.clone();
    assert!(std::ptr::eq(proof.program(), clone.program()));
    assert_eq!(proof.program().functions[0].name, "main");
    assert_eq!(proof.program().functions[0].instructions.len(), 3);
    assert_eq!(proof.usage(), clone.usage());
    assert!(!format!("{proof:?}").contains("你🙂"));
}

#[test]
fn legacy_unsupported_and_version_are_not_preparation_profiles() {
    let raw = minimal();
    expect(
        BytecodeProgram::new(raw.entry, raw.functions.clone()),
        Error::UnsupportedProfile,
    );
    expect(
        BytecodeProgram::with_metadata(
            BYTECODE_VERSION,
            raw.entry,
            raw.functions.clone(),
            BytecodeProfile::Unsupported(99),
            None,
            Some(raw.signatures().unwrap().to_vec()),
        ),
        Error::UnsupportedProfile,
    );
    let mut bad = raw;
    bad.version = BYTECODE_VERSION + 1;
    expect(bad, Error::UnsupportedVersion);
}

#[test]
fn complete_signature_table_is_mandatory() {
    let raw = minimal();
    expect(
        BytecodeProgram::with_metadata(
            BYTECODE_VERSION,
            raw.entry,
            raw.functions.clone(),
            BytecodeProfile::Typed,
            None,
            None,
        ),
        Error::MissingSignatures,
    );
    expect(
        BytecodeProgram::typed(raw.entry, raw.functions, None, vec![]),
        Error::SignatureCountMismatch,
    );
}

#[test]
fn parameter_and_local_counts_must_match_the_frame() {
    let raw = minimal();
    expect(
        BytecodeProgram::typed(
            raw.entry,
            raw.functions.clone(),
            None,
            vec![signature(vec![Type::Int], Type::Unit, vec![])],
        ),
        Error::ParameterCountMismatch,
    );
    expect(
        BytecodeProgram::typed(
            raw.entry,
            raw.functions,
            None,
            vec![signature(vec![], Type::Unit, vec![Type::Int])],
        ),
        Error::LocalCountMismatch,
    );
}

#[test]
fn entry_must_exist_and_have_zero_arity() {
    let mut raw = minimal();
    raw.entry = FunctionId::new(1);
    expect(raw, Error::InvalidEntry);
    expect(
        BytecodeProgram::typed(FunctionId::new(0), vec![], None, vec![]),
        Error::InvalidEntry,
    );
    let sig = signature(vec![Type::Int], Type::Unit, vec![]);
    expect(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![function("main", &sig, vec![op!(Return)])],
            None,
            vec![sig],
        ),
        Error::InvalidEntryArity,
    );
}

#[test]
fn empty_function_and_fallthrough_are_rejected() {
    expect(unit(vec![]), Error::EmptyFunction);
    expect(unit(vec![int()]), Error::Fallthrough);
    expect(
        unit(vec![
            boolean(),
            Instruction::JumpIfFalse {
                target: 0,
                span: span(),
            },
        ]),
        Error::Fallthrough,
    );
}

#[test]
fn unit_is_only_a_return_type_in_every_function() {
    let sig = signature(vec![Type::Unit], Type::Unit, vec![]);
    let main = minimal();
    let unused = function("unused", &sig, vec![op!(Return)]);
    let mut functions = main.functions;
    functions.push(unused);
    expect(
        BytecodeProgram::typed(
            FunctionId::new(0),
            functions,
            None,
            vec![signature(vec![], Type::Unit, vec![]), sig],
        ),
        Error::UnitValueSlot,
    );
    expect(
        program(vec![op!(Return)], Type::Unit, vec![Type::Unit]),
        Error::UnitValueSlot,
    );
}

#[test]
fn nominal_bindings_require_the_exact_attached_schema() {
    let owned = schema();
    let foreign = schema();
    let named = Type::Named(owned.type_id(41).unwrap());
    let sig = signature(vec![named.clone()], named.clone(), vec![named.clone()]);
    let main_sig = signature(vec![], Type::Unit, vec![]);
    let functions = vec![
        function("main", &main_sig, vec![op!(Return)]),
        function(
            "unused",
            &sig,
            vec![
                Instruction::LoadParam {
                    index: 0,
                    span: span(),
                },
                Instruction::StoreLocal {
                    index: 0,
                    span: span(),
                },
                Instruction::LoadLocal {
                    index: 0,
                    span: span(),
                },
                op!(ReturnValue),
            ],
        ),
    ];
    let sigs = vec![main_sig, sig];
    expect(
        BytecodeProgram::typed(FunctionId::new(0), functions.clone(), None, sigs.clone()),
        Error::MissingSchema,
    );
    expect(
        BytecodeProgram::typed(
            FunctionId::new(0),
            functions.clone(),
            Some(foreign),
            sigs.clone(),
        ),
        Error::ForeignSchema,
    );
    let proof = prepare_program(
        BytecodeProgram::typed(FunctionId::new(0), functions, Some(owned.clone()), sigs),
        &limits(),
    )
    .unwrap();
    assert_eq!(proof.program().schema(), Some(&owned));
    assert_eq!(proof.program().signatures().unwrap()[1].return_type, named);
}

#[test]
fn foreign_named_return_of_an_uncalled_function_is_checked() {
    let first = schema();
    let second = schema();
    let sigs = vec![
        signature(vec![], Type::Unit, vec![]),
        signature(vec![], Type::Named(second.type_id(41).unwrap()), vec![]),
    ];
    let functions = vec![
        function("main", &sigs[0], vec![op!(Return)]),
        function("unused", &sigs[1], vec![op!(Return)]),
    ];
    expect(
        BytecodeProgram::typed(FunctionId::new(0), functions, Some(first), sigs),
        Error::ForeignSchema,
    );
}

#[test]
fn all_scalar_string_option_and_result_transfers_have_valid_operands_and_outputs() {
    let o = || vec![op!(OptionNoneInt)];
    let r = || vec![int(), op!(ResultOkInt)];
    let mut cases: Vec<(&str, Vec<Instruction>, Instruction, Type)> = vec![
        (
            "StringIsEmpty",
            vec![string()],
            op!(StringIsEmpty),
            Type::Bool,
        ),
        (
            "PathIsAbsolute",
            vec![string()],
            op!(PathIsAbsolute),
            Type::Bool,
        ),
        (
            "StringConcat",
            vec![string(), string()],
            op!(StringConcat),
            Type::String,
        ),
        (
            "StringContains",
            vec![string(), string()],
            op!(StringContains),
            Type::Bool,
        ),
        ("IntNeg", vec![int()], op!(IntNeg), Type::Int),
        (
            "IntMultiply",
            vec![int(), int()],
            op!(IntMultiply),
            Type::Int,
        ),
        ("IntDivide", vec![int(), int()], op!(IntDivide), Type::Int),
        ("IntAdd", vec![int(), int()], op!(IntAdd), Type::Int),
        (
            "IntSubtract",
            vec![int(), int()],
            op!(IntSubtract),
            Type::Int,
        ),
        ("IntLess", vec![int(), int()], op!(IntLess), Type::Bool),
        (
            "IntLessOrEqual",
            vec![int(), int()],
            op!(IntLessOrEqual),
            Type::Bool,
        ),
        (
            "IntGreater",
            vec![int(), int()],
            op!(IntGreater),
            Type::Bool,
        ),
        (
            "IntGreaterOrEqual",
            vec![int(), int()],
            op!(IntGreaterOrEqual),
            Type::Bool,
        ),
        ("IntEqual", vec![int(), int()], op!(IntEqual), Type::Bool),
        (
            "IntNotEqual",
            vec![int(), int()],
            op!(IntNotEqual),
            Type::Bool,
        ),
        (
            "OptionSomeInt",
            vec![int()],
            op!(OptionSomeInt),
            Type::OptionInt,
        ),
        ("OptionNoneInt", vec![], op!(OptionNoneInt), Type::OptionInt),
        ("OptionIsSomeInt", o(), op!(OptionIsSomeInt), Type::Bool),
        (
            "ResultOkInt",
            vec![int()],
            op!(ResultOkInt),
            Type::ResultInt,
        ),
        (
            "ResultErrInt",
            vec![string()],
            op!(ResultErrInt),
            Type::ResultInt,
        ),
        ("ResultIsOkInt", r(), op!(ResultIsOkInt), Type::Bool),
        (
            "IntCheckedDivide",
            vec![int(), int()],
            op!(IntCheckedDivide),
            Type::ResultInt,
        ),
        ("StringLength", vec![string()], op!(StringLength), Type::Int),
        (
            "StringCharAt",
            vec![string(), int()],
            op!(StringCharAt),
            Type::Int,
        ),
        (
            "StringFromChar",
            vec![int()],
            op!(StringFromChar),
            Type::String,
        ),
        (
            "StringWithCharAt",
            vec![string(), int(), int()],
            op!(StringWithCharAt),
            Type::String,
        ),
        (
            "IntFromString",
            vec![string()],
            op!(IntFromString),
            Type::ResultInt,
        ),
        (
            "StringEquals",
            vec![string(), string()],
            op!(StringEquals),
            Type::Bool,
        ),
        ("IntToString", vec![int()], op!(IntToString), Type::String),
        ("InputLine", vec![], op!(InputLine), Type::String),
        ("ConstString", vec![], string(), Type::String),
        ("ConstBool", vec![], boolean(), Type::Bool),
        ("ConstInt", vec![], int(), Type::Int),
    ];
    let mut inputs = o();
    inputs.push(int());
    cases.push((
        "OptionUnwrapOrInt",
        inputs,
        op!(OptionUnwrapOrInt),
        Type::Int,
    ));
    let mut inputs = r();
    inputs.push(int());
    cases.push((
        "ResultUnwrapOrInt",
        inputs,
        op!(ResultUnwrapOrInt),
        Type::Int,
    ));
    let mut inputs = r();
    inputs.push(string());
    cases.push((
        "ResultErrorOrInt",
        inputs,
        op!(ResultErrorOrInt),
        Type::String,
    ));
    for (name, mut instructions, instruction, output) in cases {
        instructions.push(instruction);
        instructions.push(op!(ReturnValue));
        let raw = program(instructions, output, vec![]);
        assert!(prepare_program(raw, &limits()).is_ok(), "{name}");
    }
}

#[test]
fn noncommutative_operand_order_is_checked() {
    expect(
        program(
            vec![int(), string(), op!(StringCharAt), op!(ReturnValue)],
            Type::Int,
            vec![],
        ),
        Error::OperandTypeMismatch,
    );
    expect(
        program(
            vec![
                int(),
                op!(OptionNoneInt),
                op!(OptionUnwrapOrInt),
                op!(ReturnValue),
            ],
            Type::Int,
            vec![],
        ),
        Error::OperandTypeMismatch,
    );
    expect(
        program(
            vec![
                string(),
                int(),
                op!(ResultOkInt),
                op!(ResultErrorOrInt),
                op!(ReturnValue),
            ],
            Type::String,
            vec![],
        ),
        Error::OperandTypeMismatch,
    );
}

#[test]
fn stack_underflow_and_scalar_mismatch_keep_exact_location() {
    let raw = unit(vec![op!(IntAdd), op!(Return)]);
    assert_eq!(
        error(raw),
        PreparationError {
            kind: Error::StackUnderflow,
            function: Some(FunctionId::new(0)),
            instruction: Some(0),
            span: Some(span()),
        }
    );
    expect(
        unit(vec![string(), int(), op!(IntAdd), op!(Pop), op!(Return)]),
        Error::OperandTypeMismatch,
    );
}

#[test]
fn print_println_assert_and_pop_accept_only_their_defined_types() {
    succeeds(unit(vec![
        string(),
        op!(Print),
        boolean(),
        op!(Println),
        int(),
        op!(Print),
        boolean(),
        op!(Assert),
        op!(OptionNoneInt),
        op!(Pop),
        op!(Return),
    ]));
    for instruction in [op!(Print), op!(Println), op!(Assert)] {
        expect(
            unit(vec![op!(OptionNoneInt), instruction, op!(Return)]),
            Error::OperandTypeMismatch,
        );
    }
    expect(unit(vec![op!(Pop), op!(Return)]), Error::StackUnderflow);
}

#[test]
fn return_and_return_value_enforce_the_complete_frame_stack() {
    succeeds(minimal());
    succeeds(program(vec![int(), op!(ReturnValue)], Type::Int, vec![]));
    expect(unit(vec![int(), op!(Return)]), Error::InvalidReturn);
    expect(
        program(vec![op!(Return)], Type::Int, vec![]),
        Error::InvalidReturn,
    );
    expect(unit(vec![int(), op!(ReturnValue)]), Error::InvalidReturn);
    expect(
        program(vec![op!(ReturnValue)], Type::Int, vec![]),
        Error::InvalidReturn,
    );
    expect(
        program(vec![int(), int(), op!(ReturnValue)], Type::Int, vec![]),
        Error::InvalidReturn,
    );
    expect(
        program(vec![boolean(), op!(ReturnValue)], Type::Int, vec![]),
        Error::InvalidReturn,
    );
}

#[test]
fn try_option_and_result_preserve_arbitrary_prefix_on_success() {
    for (container, make, try_op, wrap) in [
        (
            Type::OptionInt,
            op!(OptionSomeInt),
            op!(TryOptionInt),
            op!(OptionSomeInt),
        ),
        (
            Type::ResultInt,
            op!(ResultOkInt),
            op!(TryResultInt),
            op!(ResultOkInt),
        ),
    ] {
        succeeds(program(
            vec![
                string(),
                boolean(),
                int(),
                make,
                try_op,
                op!(Pop),
                op!(Pop),
                op!(Pop),
                int(),
                wrap,
                op!(ReturnValue),
            ],
            container,
            vec![],
        ));
    }
}

#[test]
fn try_requires_matching_container_and_implicit_function_return() {
    expect(
        program(
            vec![op!(OptionNoneInt), op!(TryOptionInt), op!(ReturnValue)],
            Type::Int,
            vec![],
        ),
        Error::InvalidTryReturn,
    );
    expect(
        program(
            vec![int(), op!(ResultOkInt), op!(TryResultInt), op!(ReturnValue)],
            Type::OptionInt,
            vec![],
        ),
        Error::InvalidTryReturn,
    );
    expect(
        program(
            vec![int(), op!(TryOptionInt), op!(ReturnValue)],
            Type::OptionInt,
            vec![],
        ),
        Error::OperandTypeMismatch,
    );
    expect(
        program(
            vec![op!(TryResultInt), op!(ReturnValue)],
            Type::ResultInt,
            vec![],
        ),
        Error::StackUnderflow,
    );
}

#[test]
fn parameters_locals_calls_and_unit_calls_have_complete_signatures() {
    let main_sig = signature(vec![], Type::Int, vec![Type::Int]);
    let worker_sig = signature(vec![Type::String, Type::Int], Type::Int, vec![]);
    let unit_sig = signature(vec![], Type::Unit, vec![]);
    let functions = vec![
        function(
            "main",
            &main_sig,
            vec![
                Instruction::Call {
                    target: FunctionId::new(2),
                    argc: 0,
                    span: span(),
                },
                string(),
                int(),
                Instruction::Call {
                    target: FunctionId::new(1),
                    argc: 2,
                    span: span(),
                },
                Instruction::StoreLocal {
                    index: 0,
                    span: span(),
                },
                int(),
                Instruction::StoreLocal {
                    index: 0,
                    span: span(),
                },
                Instruction::LoadLocal {
                    index: 0,
                    span: span(),
                },
                op!(ReturnValue),
            ],
        ),
        function(
            "worker",
            &worker_sig,
            vec![
                Instruction::LoadParam {
                    index: 0,
                    span: span(),
                },
                op!(Pop),
                Instruction::LoadParam {
                    index: 1,
                    span: span(),
                },
                op!(ReturnValue),
            ],
        ),
        function("unit", &unit_sig, vec![op!(Return)]),
    ];
    succeeds(BytecodeProgram::typed(
        FunctionId::new(0),
        functions,
        None,
        vec![main_sig, worker_sig, unit_sig],
    ));
}

#[test]
fn invalid_parameter_local_and_call_indices_are_structural_errors() {
    expect(
        unit(vec![
            Instruction::LoadParam {
                index: 0,
                span: span(),
            },
            op!(Return),
        ]),
        Error::InvalidParameter,
    );
    expect(
        unit(vec![
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            op!(Return),
        ]),
        Error::InvalidLocal,
    );
    expect(
        unit(vec![
            int(),
            Instruction::StoreLocal {
                index: 0,
                span: span(),
            },
            op!(Return),
        ]),
        Error::InvalidLocal,
    );
    expect(
        unit(vec![
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 0,
                span: span(),
            },
            op!(Return),
        ]),
        Error::InvalidCallTarget,
    );
    expect(
        unit(vec![
            Instruction::Call {
                target: FunctionId::new(0),
                argc: 1,
                span: span(),
            },
            op!(Return),
        ]),
        Error::InvalidCallArity,
    );
}

#[test]
fn call_argument_types_and_local_store_types_are_checked() {
    let main_sig = signature(vec![], Type::Unit, vec![]);
    let worker_sig = signature(vec![Type::String, Type::Int], Type::Unit, vec![]);
    let functions = vec![
        function(
            "main",
            &main_sig,
            vec![
                int(),
                string(),
                Instruction::Call {
                    target: FunctionId::new(1),
                    argc: 2,
                    span: span(),
                },
                op!(Return),
            ],
        ),
        function("worker", &worker_sig, vec![op!(Return)]),
    ];
    expect(
        BytecodeProgram::typed(
            FunctionId::new(0),
            functions,
            None,
            vec![main_sig, worker_sig],
        ),
        Error::OperandTypeMismatch,
    );
    expect(
        program(
            vec![
                string(),
                Instruction::StoreLocal {
                    index: 0,
                    span: span(),
                },
                op!(Return),
            ],
            Type::Unit,
            vec![Type::Int],
        ),
        Error::OperandTypeMismatch,
    );
}

#[test]
fn all_functions_are_analyzed_even_when_not_called() {
    let main_sig = signature(vec![], Type::Unit, vec![]);
    let functions = vec![
        function("main", &main_sig, vec![op!(Return)]),
        function("unused", &main_sig, vec![op!(IntAdd), op!(Return)]),
    ];
    let failure = error(BytecodeProgram::typed(
        FunctionId::new(0),
        functions,
        None,
        vec![main_sig.clone(), main_sig],
    ));
    assert_eq!(failure.kind, Error::StackUnderflow);
    assert_eq!(failure.function, Some(FunctionId::new(1)));
}

#[test]
fn unreachable_code_is_rejected_and_invalid_dead_references_are_not_hidden() {
    expect(
        unit(vec![op!(Return), int(), op!(Pop), op!(Return)]),
        Error::UnreachableInstruction,
    );
    expect(
        unit(vec![
            op!(Return),
            Instruction::LoadLocal {
                index: 7,
                span: span(),
            },
        ]),
        Error::InvalidLocal,
    );
    expect(
        unit(vec![
            op!(Return),
            Instruction::Jump {
                target: 99,
                span: span(),
            },
        ]),
        Error::InvalidBranchTarget,
    );
}

#[test]
fn jumps_must_target_an_instruction_and_conditions_are_bool() {
    expect(
        unit(vec![Instruction::Jump {
            target: 1,
            span: span(),
        }]),
        Error::InvalidBranchTarget,
    );
    expect(
        unit(vec![
            boolean(),
            Instruction::JumpIfFalse {
                target: 3,
                span: span(),
            },
            op!(Return),
        ]),
        Error::InvalidBranchTarget,
    );
    expect(
        unit(vec![
            int(),
            Instruction::JumpIfFalse {
                target: 2,
                span: span(),
            },
            op!(Return),
        ]),
        Error::OperandTypeMismatch,
    );
    succeeds(unit(vec![Instruction::Jump {
        target: 0,
        span: span(),
    }]));
}

fn diamond(
    left: Vec<Instruction>,
    right: Vec<Instruction>,
    tail: Vec<Instruction>,
    locals: Vec<Type>,
) -> BytecodeProgram {
    let right_pc = 3 + left.len();
    let tail_pc = right_pc + right.len();
    let mut code = vec![
        boolean(),
        Instruction::JumpIfFalse {
            target: right_pc,
            span: span(),
        },
    ];
    code.extend(left);
    code.push(Instruction::Jump {
        target: tail_pc,
        span: span(),
    });
    code.extend(right);
    code.extend(tail);
    program(code, Type::Unit, locals)
}

#[test]
fn merge_requires_identical_ordered_stack_types_and_height() {
    expect(
        diamond(
            vec![int()],
            vec![boolean()],
            vec![op!(Pop), op!(Return)],
            vec![],
        ),
        Error::StackMergeMismatch,
    );
    expect(
        diamond(vec![int()], vec![], vec![op!(Pop), op!(Return)], vec![]),
        Error::StackMergeMismatch,
    );
    expect(
        diamond(
            vec![int(), string()],
            vec![string(), int()],
            vec![op!(Pop), op!(Pop), op!(Return)],
            vec![],
        ),
        Error::StackMergeMismatch,
    );
    succeeds(diamond(
        vec![int()],
        vec![int()],
        vec![op!(Pop), op!(Return)],
        vec![],
    ));
}

#[test]
fn local_initialization_is_the_intersection_and_late_reduction_is_reprocessed() {
    let store = || {
        vec![
            int(),
            Instruction::StoreLocal {
                index: 0,
                span: span(),
            },
        ]
    };
    let tail = || {
        vec![
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            op!(Pop),
            op!(Return),
        ]
    };
    // The fallthrough arm reaches and successfully checks the load first. The
    // later arm must reduce its saved bit and enqueue it again.
    expect(
        diamond(store(), vec![], tail(), vec![Type::Int]),
        Error::UninitializedLocal,
    );
    expect(
        diamond(vec![], store(), tail(), vec![Type::Int]),
        Error::UninitializedLocal,
    );
    succeeds(diamond(store(), store(), tail(), vec![Type::Int]));
}

#[test]
fn loops_reach_a_fixed_point_and_never_assume_the_first_iteration_initialized() {
    succeeds(program(
        vec![
            int(),
            Instruction::StoreLocal {
                index: 0,
                span: span(),
            },
            boolean(),
            Instruction::JumpIfFalse {
                target: 7,
                span: span(),
            },
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            op!(Pop),
            Instruction::Jump {
                target: 2,
                span: span(),
            },
            op!(Return),
        ],
        Type::Unit,
        vec![Type::Int],
    ));
    expect(
        program(
            vec![
                boolean(),
                Instruction::JumpIfFalse {
                    target: 5,
                    span: span(),
                },
                int(),
                Instruction::StoreLocal {
                    index: 0,
                    span: span(),
                },
                Instruction::Jump {
                    target: 0,
                    span: span(),
                },
                Instruction::LoadLocal {
                    index: 0,
                    span: span(),
                },
                op!(Pop),
                op!(Return),
            ],
            Type::Unit,
            vec![Type::Int],
        ),
        Error::UninitializedLocal,
    );
}

#[test]
fn no_constant_condition_or_known_try_tag_prunes_a_cfg_edge() {
    expect(
        diamond(
            vec![
                int(),
                Instruction::StoreLocal {
                    index: 0,
                    span: span(),
                },
            ],
            vec![],
            vec![
                Instruction::LoadLocal {
                    index: 0,
                    span: span(),
                },
                op!(Pop),
                op!(Return),
            ],
            vec![Type::Int],
        ),
        Error::UninitializedLocal,
    );
    expect(
        program(
            vec![
                op!(OptionNoneInt),
                op!(TryOptionInt),
                string(),
                op!(ReturnValue),
            ],
            Type::OptionInt,
            vec![],
        ),
        Error::InvalidReturn,
    );
}

fn limit_failure(raw: BytecodeProgram, policy: PreparationLimits, expected: Limit) {
    assert_eq!(
        prepare_program(raw, &policy).unwrap_err().kind,
        Error::LimitExceeded { kind: expected }
    );
}

#[test]
fn function_instruction_and_type_slot_limits_have_exact_boundaries() {
    let mut policy = limits();
    policy.max_functions = 1;
    prepare_program(minimal(), &policy).unwrap();
    policy.max_functions = 0;
    limit_failure(minimal(), policy, Limit::Functions);
    let mut policy = limits();
    policy.max_instructions = 1;
    prepare_program(minimal(), &policy).unwrap();
    policy.max_instructions = 0;
    limit_failure(minimal(), policy, Limit::Instructions);
    let mut policy = limits();
    policy.max_type_slots = 1; // A Unit return occupies one metadata slot too.
    prepare_program(minimal(), &policy).unwrap();
    policy.max_type_slots = 0;
    limit_failure(minimal(), policy, Limit::TypeSlots);
}

#[test]
fn type_slot_limit_counts_all_parameters_locals_and_returns() {
    let sig = signature(vec![Type::Int], Type::Int, vec![Type::Bool]);
    let main_sig = signature(vec![], Type::Unit, vec![]);
    let raw = BytecodeProgram::typed(
        FunctionId::new(0),
        vec![
            function("main", &main_sig, vec![op!(Return)]),
            function(
                "worker",
                &sig,
                vec![
                    Instruction::LoadParam {
                        index: 0,
                        span: span(),
                    },
                    op!(ReturnValue),
                ],
            ),
        ],
        None,
        vec![main_sig, sig],
    );
    let mut policy = limits();
    policy.max_type_slots = 4;
    prepare_program(raw.clone(), &policy).unwrap();
    policy.max_type_slots = 3;
    limit_failure(raw, policy, Limit::TypeSlots);
}

#[test]
fn utf8_text_budget_counts_names_and_all_literal_bytes() {
    let raw = unit(vec![string(), op!(Pop), op!(Return)]);
    let mut policy = limits();
    policy.max_input_text_bytes = "main".len() + "你🙂".len();
    prepare_program(raw.clone(), &policy).unwrap();
    policy.max_input_text_bytes -= 1;
    limit_failure(raw, policy, Limit::InputTextBytes);
    let mut policy = limits();
    policy.max_input_text_bytes = "main".len();
    limit_failure(
        unit(vec![op!(Return), string()]),
        policy,
        Limit::InputTextBytes,
    );
}

#[test]
fn stack_and_pending_limits_are_checked_at_the_actual_push() {
    let raw = unit(vec![int(), int(), op!(Pop), op!(Pop), op!(Return)]);
    let mut policy = limits();
    policy.max_stack_depth = 2;
    prepare_program(raw.clone(), &policy).unwrap();
    policy.max_stack_depth = 1;
    limit_failure(raw, policy, Limit::StackDepth);
    let raw = diamond(vec![], vec![], vec![op!(Return)], vec![]);
    let peak = prepare_program(raw.clone(), &limits())
        .unwrap()
        .usage()
        .peak_pending_nodes;
    assert!(peak >= 2);
    let mut policy = limits();
    policy.max_pending_nodes = peak;
    prepare_program(raw.clone(), &policy).unwrap();
    policy.max_pending_nodes = peak - 1;
    limit_failure(raw, policy, Limit::PendingNodes);
}

#[test]
fn cumulative_work_workspace_and_saved_state_limits_have_exact_boundaries() {
    let raw = program(
        vec![
            int(),
            Instruction::StoreLocal {
                index: 0,
                span: span(),
            },
            Instruction::LoadLocal {
                index: 0,
                span: span(),
            },
            op!(Pop),
            op!(Return),
        ],
        Type::Unit,
        vec![Type::Int],
    );
    let usage = prepare_program(raw.clone(), &limits()).unwrap().usage();
    assert!(usage.work > 0 && usage.workspace_bytes > 0 && usage.saved_state_slots > 0);
    for (kind, exact) in [
        (Limit::Work, usage.work),
        (Limit::WorkspaceBytes, usage.workspace_bytes),
        (Limit::SavedStateSlots, usage.saved_state_slots),
    ] {
        let mut policy = limits();
        match kind {
            Limit::Work => policy.max_work = exact,
            Limit::WorkspaceBytes => policy.max_workspace_bytes = exact,
            Limit::SavedStateSlots => policy.max_saved_state_slots = exact,
            _ => unreachable!(),
        }
        prepare_program(raw.clone(), &policy).unwrap();
        match kind {
            Limit::Work => policy.max_work -= 1,
            Limit::WorkspaceBytes => policy.max_workspace_bytes -= 1,
            Limit::SavedStateSlots => policy.max_saved_state_slots -= 1,
            _ => unreachable!(),
        }
        limit_failure(raw.clone(), policy, kind);
    }
}

#[test]
fn text_scanning_and_state_copying_are_charged_as_data_grows() {
    let short = minimal();
    let mut long = short.clone();
    long.functions[0].name = "m".repeat(300);
    let a = prepare_program(short, &limits()).unwrap().usage();
    let b = prepare_program(long, &limits()).unwrap().usage();
    assert!(b.work >= a.work + 296);
    let narrow = prepare_program(
        program(vec![op!(Return)], Type::Unit, vec![Type::Int]),
        &limits(),
    )
    .unwrap()
    .usage();
    let wide = prepare_program(
        program(vec![op!(Return)], Type::Unit, vec![Type::Int; 100]),
        &limits(),
    )
    .unwrap()
    .usage();
    assert!(wide.work > narrow.work);
    assert!(wide.workspace_bytes > narrow.workspace_bytes);
    assert!(wide.saved_state_slots >= narrow.saved_state_slots + 198);
}

#[test]
fn fresh_preparation_has_independent_usage_and_zero_work_rejects_before_proof() {
    let raw = minimal();
    let a = prepare_program(raw.clone(), &limits()).unwrap();
    let b = prepare_program(raw, &limits()).unwrap();
    assert_eq!(a.usage(), b.usage());
    let mut policy = limits();
    policy.max_work = 0;
    limit_failure(minimal(), policy, Limit::Work);
}

#[test]
fn large_linear_cfg_is_iterative_and_budgeted() {
    let mut instructions = Vec::new();
    for target in 1..5_000 {
        instructions.push(Instruction::Jump {
            target,
            span: span(),
        });
    }
    instructions.push(op!(Return));
    let proof = prepare_program(unit(instructions), &limits()).unwrap();
    assert_eq!(proof.program().functions[0].instructions.len(), 5_000);
    assert_eq!(proof.usage().peak_pending_nodes, 1);
}
