use lyi_build::*;
use lyi_bytecode::{
    schema::{ListSchemaLimits, SchemaLimits},
    BytecodeFunction, BytecodeProgram, FunctionId, Instruction, PreparationLimits, Type,
};
use lyi_diagnostics::{SourceId, Span};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

struct Always;
impl CodecControl for Always {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}
struct Policy {
    limits: CodecLimits,
    schema: SchemaLimits,
    lists: ListSchemaLimits,
    preparation: PreparationLimits,
}
impl Policy {
    fn new() -> Self {
        Self {
            limits: CodecLimits {
                max_file_bytes: 16 * 1048576,
                max_sources: 100,
                max_source_path_bytes: 4096,
                max_declared_source_bytes: 16 * 1048576,
                max_one_text_bytes: 1048576,
                max_text_bytes: 16 * 1048576,
                max_named_types: 100,
                max_list_types: 100,
                max_members: 1000,
                max_functions: 1000,
                max_parameters: 10000,
                max_locals: 10000,
                max_instructions: 100000,
                max_workspace_bytes: 256 * 1048576,
                max_work: 100000000,
                max_legacy_cells: 30000,
                checkpoint_bytes: 256,
            },
            schema: SchemaLimits {
                max_declarations: 100,
                max_fields_per_struct: 100,
                max_variants_per_enum: 100,
                max_payloads_per_variant: 100,
                max_total_members: 1000,
                max_name_bytes: 1024,
                max_total_name_bytes: 65536,
                max_depth: 64,
                max_validation_work: 10000000,
            },
            lists: ListSchemaLimits {
                max_raw_list_descriptors: 100,
                max_list_descriptors: 100,
                max_combined_type_nodes: 200,
                max_combined_type_edges: 1000,
                max_combined_type_depth: 64,
                max_list_resolution_work: 10000000,
            },
            preparation: PreparationLimits {
                max_functions: 1000,
                max_instructions: 100000,
                max_type_slots: 100000,
                max_stack_depth: 4096,
                max_pending_nodes: 100000,
                max_input_text_bytes: 16 * 1048576,
                max_saved_state_slots: 10000000,
                max_workspace_bytes: 256 * 1048576,
                max_work: 100000000,
            },
        }
    }
    fn options<'a>(&'a self, control: &'a dyn CodecControl) -> CodecOptions<'a> {
        CodecOptions {
            limits: &self.limits,
            schema: &self.schema,
            lists: &self.lists,
            preparation: &self.preparation,
            control,
        }
    }
}
fn span() -> Span {
    Span::new(SourceId::new(0), 0, 1)
}
fn function(
    name: &str,
    arity: usize,
    locals: usize,
    instructions: Vec<Instruction>,
) -> BytecodeFunction {
    BytecodeFunction::with_arity_and_locals(name, span(), arity, locals, instructions)
}
fn bytes(functions: Vec<BytecodeFunction>) -> Vec<u8> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "lyi-legacy-codec-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("program.lybc");
    write_artifact(&BytecodeProgram::new(FunctionId::new(0), functions), &path).unwrap();
    let bytes = fs::read(&path).unwrap();
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir).unwrap();
    bytes
}
fn decode(bytes: &[u8]) -> Result<DecodedArtifact, CodecError> {
    decode_artifact(bytes, &Policy::new().options(&Always))
}
fn simple() -> Vec<u8> {
    bytes(vec![function(
        "main",
        0,
        0,
        vec![Instruction::Return { span: span() }],
    )])
}

#[test]
fn all_existing_v10_goldens_recover_without_changing_their_bytes() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../qi语言/verification/artifact-v10/golden");
    for name in [
        "minimal.lybc",
        "int-controlflow.lybc",
        "cross-file.lybc",
        "string-equality.lybc",
        "a0-order.lybc",
        "a0-truth-unicode.lybc",
    ] {
        let input = fs::read(root.join(name)).unwrap();
        let decoded = decode(&input).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        let DecodedProgram::Legacy(proof) = decoded.program else {
            panic!("legacy input lost profile")
        };
        assert_eq!(proof.program().version, 1);
        assert!(proof.program().validate().is_ok());
        assert_eq!(input, fs::read(root.join(name)).unwrap());
    }
}
#[test]
fn recursive_constraints_form_a_single_fixed_point_and_produce_checked_types() {
    use Instruction::*;
    let s = span();
    let input = bytes(vec![
        function(
            "main",
            0,
            0,
            vec![
                ConstInt { value: 4, span: s },
                Call {
                    target: FunctionId::new(1),
                    argc: 1,
                    span: s,
                },
                Pop { span: s },
                Return { span: s },
            ],
        ),
        function(
            "count",
            1,
            0,
            vec![
                LoadParam { index: 0, span: s },
                ConstInt { value: 0, span: s },
                IntEqual { span: s },
                JumpIfFalse { target: 6, span: s },
                ConstInt { value: 0, span: s },
                ReturnValue { span: s },
                LoadParam { index: 0, span: s },
                ConstInt { value: 1, span: s },
                IntSubtract { span: s },
                Call {
                    target: FunctionId::new(1),
                    argc: 1,
                    span: s,
                },
                ReturnValue { span: s },
            ],
        ),
    ]);
    let DecodedProgram::Legacy(proof) = decode(&input).unwrap().program else {
        unreachable!()
    };
    let checked = proof.checked_program().unwrap();
    let signatures = checked.program().signatures().unwrap();
    assert_eq!(signatures[1].parameter_types, [Type::Int]);
    assert_eq!(signatures[1].return_type, Type::Int);
}
#[test]
fn private_unused_symbol_is_not_an_unchecked_public_typeref() {
    use Instruction::*;
    let s = span();
    let input = bytes(vec![
        function("main", 0, 0, vec![Return { span: s }]),
        function(
            "unused",
            1,
            0,
            vec![
                LoadParam { index: 0, span: s },
                Pop { span: s },
                Return { span: s },
            ],
        ),
    ]);
    let DecodedProgram::Legacy(proof) = decode(&input).unwrap().program else {
        unreachable!()
    };
    assert_eq!(proof.symbolic_parameter_count(), 1);
    assert!(proof.checked_program().is_none());
}
#[test]
fn conflicting_types_stack_heights_uninitialized_locals_and_unreachable_code_are_rejected() {
    use Instruction::*;
    let s = span();
    for (locals, code) in [
        (
            0,
            vec![
                ConstString {
                    value: "x".into(),
                    span: s,
                },
                IntNeg { span: s },
                Pop { span: s },
                Return { span: s },
            ],
        ),
        (
            0,
            vec![
                ConstBool {
                    value: true,
                    span: s,
                },
                JumpIfFalse { target: 4, span: s },
                ConstInt { value: 1, span: s },
                Jump { target: 5, span: s },
                Jump { target: 5, span: s },
                Return { span: s },
            ],
        ),
        (
            1,
            vec![
                LoadLocal { index: 0, span: s },
                Pop { span: s },
                Return { span: s },
            ],
        ),
        (0, vec![Return { span: s }, Return { span: s }]),
        (0, vec![ConstInt { value: 1, span: s }, Return { span: s }]),
    ] {
        assert!(matches!(
            decode(&bytes(vec![function("main", 0, locals, code)]))
                .unwrap_err()
                .kind,
            CodecErrorKind::LegacyRecovery | CodecErrorKind::Preparation(_)
        ));
    }
    // A print-only unknown parameter is not allowed to bypass scalar proof.
    let input = bytes(vec![
        function("main", 0, 0, vec![Return { span: s }]),
        function(
            "bad",
            1,
            0,
            vec![
                LoadParam { index: 0, span: s },
                Print { span: s },
                Return { span: s },
            ],
        ),
    ]);
    assert!(matches!(
        decode(&input).unwrap_err().kind,
        CodecErrorKind::LegacyRecovery
    ));
}
#[test]
fn exact_consumption_tags_utf8_lengths_and_indices_are_checked() {
    let input = simple();
    for end in 0..input.len() {
        assert!(decode(&input[..end]).is_err(), "accepted truncation {end}");
    }
    let mut trailing = input.clone();
    trailing.push(0);
    assert!(matches!(
        decode(&trailing).unwrap_err().kind,
        CodecErrorKind::TrailingBytes
    ));
    let mut unknown = input.clone();
    let index = unknown.len() - 13;
    unknown[index] = 52;
    assert!(matches!(
        decode(&unknown).unwrap_err().kind,
        CodecErrorKind::InvalidInstruction
    ));
    let mut invalid_utf8 = input.clone();
    invalid_utf8[20] = 0xff;
    assert!(matches!(
        decode(&invalid_utf8).unwrap_err().kind,
        CodecErrorKind::InvalidUtf8
    ));
    let mut entry = input.clone();
    entry[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode(&entry).unwrap_err().kind,
        CodecErrorKind::LegacyRecovery
    ));
    let mut length = input.clone();
    let n = length.len() - 17;
    length[n..n + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        decode(&length).unwrap_err().kind,
        CodecErrorKind::LimitExceeded(_)
    ));
}
#[test]
fn exact_file_work_storage_cell_limits_and_incremental_control_preserve_usage() {
    let input = simple();
    let mut policy = Policy::new();
    policy.limits.max_file_bytes = input.len() as u64;
    let successful = decode_artifact(&input, &policy.options(&Always)).unwrap();
    policy.limits.max_file_bytes -= 1;
    assert!(matches!(
        decode_artifact(&input, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::FileBytes)
    ));
    policy = Policy::new();
    policy.limits.max_work = successful.usage.work;
    assert!(decode_artifact(&input, &policy.options(&Always)).is_ok());
    policy.limits.max_work -= 1;
    let work = decode_artifact(&input, &policy.options(&Always)).unwrap_err();
    assert!(matches!(
        work.kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::Work)
    ));
    assert!(work.usage.work > 0);
    policy = Policy::new();
    policy.limits.max_workspace_bytes = successful.usage.workspace_bytes;
    assert!(decode_artifact(&input, &policy.options(&Always)).is_ok());
    policy.limits.max_workspace_bytes -= 1;
    assert!(matches!(
        decode_artifact(&input, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::WorkspaceBytes)
    ));
    policy = Policy::new();
    policy.limits.max_legacy_cells = 6;
    assert!(matches!(
        decode_artifact(&input, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::LegacyCells)
    ));
    struct Stop(std::cell::Cell<u64>);
    impl CodecControl for Stop {
        fn observe(&self, _: u64) -> Result<(), CodecAbort> {
            let n = self.0.get();
            self.0.set(n + 1);
            if n >= 8 {
                Err(CodecAbort::Cancelled)
            } else {
                Ok(())
            }
        }
    }
    let aborted = decode_artifact(
        &input,
        &Policy::new().options(&Stop(std::cell::Cell::new(0))),
    )
    .unwrap_err();
    assert!(matches!(
        aborted.kind,
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
    ));
    assert!(aborted.usage.work > 0);
}

fn text_and_locals_program(text: &str) -> Vec<u8> {
    use Instruction::*;
    let s = span();
    bytes(vec![
        function(
            "main",
            0,
            1,
            vec![
                ConstString {
                    value: text.into(),
                    span: s,
                },
                StoreLocal { index: 0, span: s },
                LoadLocal { index: 0, span: s },
                Pop { span: s },
                ConstInt { value: 7, span: s },
                Call {
                    target: FunctionId::new(1),
                    argc: 1,
                    span: s,
                },
                Pop { span: s },
                Return { span: s },
            ],
        ),
        function(
            "worker",
            1,
            1,
            vec![
                LoadParam { index: 0, span: s },
                StoreLocal { index: 0, span: s },
                LoadLocal { index: 0, span: s },
                ReturnValue { span: s },
            ],
        ),
    ])
}

#[test]
fn multibyte_text_validation_and_owned_copy_cross_every_small_checkpoint() {
    let text = "aé汉😀z".repeat(31);
    let input = text_and_locals_program(&text);
    for checkpoint in [1, 2, 3, 4, 5, 7, 16, 256, 65_536] {
        let mut policy = Policy::new();
        policy.limits.checkpoint_bytes = checkpoint;
        let decoded = decode_artifact(&input, &policy.options(&Always)).unwrap();
        let DecodedProgram::Legacy(proof) = decoded.program else {
            unreachable!()
        };
        let Instruction::ConstString { value, .. } = &proof.program().functions[0].instructions[0]
        else {
            unreachable!()
        };
        assert_eq!(value, &text, "checkpoint {checkpoint}");
        let Instruction::ConstString { value, .. } =
            &proof.checked_program().unwrap().program().functions[0].instructions[0]
        else {
            unreachable!()
        };
        assert_eq!(value, &text, "checked clone at checkpoint {checkpoint}");
    }
    // Function names use the same chunked validator. Reject an incomplete,
    // overlong, surrogate, out-of-range or stray-continuation scalar at a cut.
    for invalid in [
        vec![0xf0, 0x9f, 0x98],
        vec![0xc0, 0x80],
        vec![0xed, 0xa0, 0x80],
        vec![0xf4, 0x90, 0x80, 0x80],
        vec![0x80],
    ] {
        let valid = bytes(vec![function(
            &"a".repeat(invalid.len() + 3),
            0,
            0,
            vec![Instruction::Return { span: span() }],
        )]);
        let mut bad = valid;
        bad[23..23 + invalid.len()].copy_from_slice(&invalid);
        for checkpoint in [1, 2, 3, 4, 7] {
            let mut policy = Policy::new();
            policy.limits.checkpoint_bytes = checkpoint;
            assert_eq!(
                decode_artifact(&bad, &policy.options(&Always))
                    .unwrap_err()
                    .kind,
                CodecErrorKind::InvalidUtf8
            );
        }
    }
}

#[test]
fn zero_and_exact_n_minus_one_resource_limits_fail_before_excess_requests() {
    let text = "a😀汉é".repeat(32);
    let input = text_and_locals_program(&text);
    let mut policy = Policy::new();
    policy.limits.checkpoint_bytes = 7;
    let successful = decode_artifact(&input, &policy.options(&Always)).unwrap();
    for (limit, kind, n) in [
        (0, CodecLimitKind::FileBytes, input.len() as u64),
        (1, CodecLimitKind::Work, successful.usage.work),
        (
            2,
            CodecLimitKind::WorkspaceBytes,
            successful.usage.workspace_bytes,
        ),
        (3, CodecLimitKind::TextBytes, successful.usage.text_bytes),
        (4, CodecLimitKind::OneTextBytes, text.len() as u64),
        (5, CodecLimitKind::Functions, 2),
        (6, CodecLimitKind::Parameters, 1),
        (7, CodecLimitKind::Locals, 2),
        (8, CodecLimitKind::Instructions, 12),
        (9, CodecLimitKind::LegacyCells, 11),
    ] {
        let set = |policy: &mut Policy, value: u64| match limit {
            0 => policy.limits.max_file_bytes = value,
            1 => policy.limits.max_work = value,
            2 => policy.limits.max_workspace_bytes = value,
            3 => policy.limits.max_text_bytes = value,
            4 => policy.limits.max_one_text_bytes = value as usize,
            5 => policy.limits.max_functions = value as usize,
            6 => policy.limits.max_parameters = value as usize,
            7 => policy.limits.max_locals = value as usize,
            8 => policy.limits.max_instructions = value as usize,
            9 => policy.limits.max_legacy_cells = value,
            _ => unreachable!(),
        };
        let mut exact = Policy::new();
        exact.limits.checkpoint_bytes = 7;
        set(&mut exact, n);
        assert!(
            decode_artifact(&input, &exact.options(&Always)).is_ok(),
            "exact {kind:?}={n}"
        );
        for denied in [0, n - 1] {
            let mut limited = Policy::new();
            limited.limits.checkpoint_bytes = 7;
            set(&mut limited, denied);
            let error = decode_artifact(&input, &limited.options(&Always)).unwrap_err();
            assert_eq!(
                error.kind,
                CodecErrorKind::LimitExceeded(kind),
                "{kind:?}={denied}"
            );
            assert_eq!(error.usage.input_bytes, input.len() as u64);
            if kind == CodecLimitKind::WorkspaceBytes {
                assert!(error.usage.workspace_bytes <= denied);
            }
            if kind == CodecLimitKind::Work {
                assert!(error.usage.work <= denied);
            }
        }
    }
    for checkpoint in [0, 65_537] {
        let mut policy = Policy::new();
        policy.limits.checkpoint_bytes = checkpoint;
        let error = decode_artifact(&input, &policy.options(&Always)).unwrap_err();
        assert_eq!(error.kind, CodecErrorKind::InvalidLength);
        assert_eq!(error.usage.workspace_bytes, 0);
    }
}

#[test]
fn pending_capacity_is_rejected_before_the_first_owned_cfg_state_copy() {
    use Instruction::*;
    let s = span();
    let input = bytes(vec![function("main", 0, 16, vec![Return { span: s }])]);
    struct Record(std::cell::RefCell<Vec<u64>>);
    impl CodecControl for Record {
        fn observe(&self, n: u64) -> Result<(), CodecAbort> {
            self.0.borrow_mut().push(n);
            Ok(())
        }
    }
    let control = Record(std::cell::RefCell::new(Vec::new()));
    let mut policy = Policy::new();
    policy.preparation.max_pending_nodes = 0;
    let error = decode_artifact(&input, &policy.options(&control)).unwrap_err();
    assert_eq!(error.kind, CodecErrorKind::LegacyRecovery);
    // Initial locals are already reserved/filled. The last observation belongs
    // to merge itself; neither the empty stack nor sixteen local bits is cloned.
    let observations = control.0.borrow();
    assert!(observations.ends_with(&[17, 16, 1]), "{observations:?}");
    drop(observations);
    // A branch has two simultaneous successors. N=2 works, N-1 must reject.
    let branch = bytes(vec![function(
        "main",
        0,
        0,
        vec![
            ConstBool {
                value: true,
                span: s,
            },
            JumpIfFalse { target: 3, span: s },
            Return { span: s },
            Return { span: s },
        ],
    )]);
    policy = Policy::new();
    policy.preparation.max_pending_nodes = 2;
    assert!(decode_artifact(&branch, &policy.options(&Always)).is_ok());
    policy.preparation.max_pending_nodes = 1;
    assert_eq!(
        decode_artifact(&branch, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::LegacyRecovery
    );
}

#[test]
fn cancellation_is_observed_at_every_decode_recovery_clone_and_preparation_boundary() {
    let input = text_and_locals_program(&"a😀汉é".repeat(8));
    struct Stop {
        remaining: std::cell::Cell<usize>,
        calls: std::cell::Cell<usize>,
    }
    impl CodecControl for Stop {
        fn observe(&self, _: u64) -> Result<(), CodecAbort> {
            self.calls.set(self.calls.get() + 1);
            if self.remaining.get() == 0 {
                Err(CodecAbort::Cancelled)
            } else {
                self.remaining.set(self.remaining.get() - 1);
                Ok(())
            }
        }
    }
    let mut policy = Policy::new();
    policy.limits.checkpoint_bytes = 3;
    let baseline = Stop {
        remaining: std::cell::Cell::new(usize::MAX),
        calls: std::cell::Cell::new(0),
    };
    let expected = decode_artifact(&input, &policy.options(&baseline)).unwrap();
    let boundaries = baseline.calls.get();
    assert!(boundaries > 200);
    for allowed in 0..boundaries {
        let control = Stop {
            remaining: std::cell::Cell::new(allowed),
            calls: std::cell::Cell::new(0),
        };
        let error = decode_artifact(&input, &policy.options(&control)).unwrap_err();
        assert_eq!(
            error.kind,
            CodecErrorKind::ControlAborted(CodecAbort::Cancelled),
            "boundary {allowed}/{boundaries}"
        );
        assert_eq!(control.calls.get(), allowed + 1);
        assert_eq!(error.usage.input_bytes, input.len() as u64);
        assert!(error.usage.work <= expected.usage.work);
        assert!(error.usage.workspace_bytes <= expected.usage.workspace_bytes);
        assert!(error.offset <= input.len() as u64);
    }
    let exact = Stop {
        remaining: std::cell::Cell::new(boundaries),
        calls: std::cell::Cell::new(0),
    };
    assert_eq!(
        decode_artifact(&input, &policy.options(&exact))
            .unwrap()
            .usage,
        expected.usage
    );
}

#[test]
fn controlled_structure_checks_reject_all_legacy_index_classes() {
    use Instruction::*;
    let s = span();
    let first =
        |input: &[u8]| 20 + u32::from_le_bytes(input[16..20].try_into().unwrap()) as usize + 24;
    let mut arity = simple();
    let arity_at = first(&arity) - 12;
    arity[arity_at..arity_at + 4].copy_from_slice(&1u32.to_le_bytes());
    let mut bad_inputs = vec![arity];
    let branch = bytes(vec![function(
        "main",
        0,
        0,
        vec![Jump { target: 0, span: s }],
    )]);
    let mut bad = branch;
    let at = first(&bad) + 1;
    bad[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    bad_inputs.push(bad);
    let call = bytes(vec![function(
        "main",
        0,
        0,
        vec![
            Call {
                target: FunctionId::new(0),
                argc: 0,
                span: s,
            },
            Return { span: s },
        ],
    )]);
    for field in [1, 5] {
        let mut bad = call.clone();
        let at = first(&bad) + field;
        bad[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        bad_inputs.push(bad);
    }
    let local = bytes(vec![function(
        "main",
        0,
        1,
        vec![
            LoadLocal { index: 0, span: s },
            Pop { span: s },
            Return { span: s },
        ],
    )]);
    let mut bad = local;
    let at = first(&bad) + 1;
    bad[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
    bad_inputs.push(bad);
    let param = bytes(vec![
        function("main", 0, 0, vec![Return { span: s }]),
        function(
            "unused",
            1,
            0,
            vec![
                LoadParam { index: 0, span: s },
                Pop { span: s },
                Return { span: s },
            ],
        ),
    ]);
    // The first function has one 13-byte Return; the second has a six-byte name.
    let second = first(&param) + 13 + 4 + 6 + 24;
    let mut bad = param;
    bad[second + 1..second + 5].copy_from_slice(&1u32.to_le_bytes());
    bad_inputs.push(bad);
    for input in bad_inputs {
        assert_eq!(
            decode(&input).unwrap_err().kind,
            CodecErrorKind::LegacyRecovery
        );
    }
}
