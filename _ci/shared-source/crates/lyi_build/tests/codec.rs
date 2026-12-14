use lyi_build::*;
use lyi_bytecode::{
    prepare_application, prepare_program, schema::*, BytecodeFunction, BytecodeProfile,
    BytecodeProgram, FunctionId, FunctionSignature, Instruction, PreparationLimits,
    SystemOperation, Type, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use std::{
    cell::Cell,
    fs,
    sync::atomic::{AtomicU64, Ordering},
};

struct Always;
impl CodecControl for Always {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}
struct Stop {
    calls: Cell<u64>,
    after: u64,
    abort: CodecAbort,
}
impl CodecControl for Stop {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        let n = self.calls.get();
        self.calls.set(n + 1);
        if n >= self.after {
            Err(self.abort)
        } else {
            Ok(())
        }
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
                checkpoint_bytes: 7,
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
fn s() -> Span {
    Span::new(SourceId::new(3), 2, 8)
}
fn unknown() -> Span {
    Span::new(SourceId::new(u32::MAX), 0, 0)
}
fn metadata(program: &VerifiedProgram) -> ArtifactMetadata {
    let types = program
        .program()
        .schema()
        .map(|schema| {
            (0..schema.declaration_count())
                .map(|index| {
                    let (_, decl) = schema.declaration_at(index).unwrap();
                    let members = match &decl.kind {
                        RawDeclKind::Function { .. } => Vec::new(),
                        RawDeclKind::Struct(fields) => fields
                            .iter()
                            .map(|_| ArtifactMemberSpans {
                                span: unknown(),
                                payloads: vec![],
                            })
                            .collect(),
                        RawDeclKind::Enum(variants) => variants
                            .iter()
                            .map(|v| ArtifactMemberSpans {
                                span: unknown(),
                                payloads: vec![unknown(); v.payloads.len()],
                            })
                            .collect(),
                    };
                    ArtifactTypeSpans {
                        declaration: unknown(),
                        members,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    ArtifactMetadata {
        sources: vec![
            ArtifactSource {
                id: SourceId::new(3),
                path: "源/α.qi".into(),
                utf8_bytes: 1024,
            },
            ArtifactSource {
                id: SourceId::new(77),
                path: "other.qi".into(),
                utf8_bytes: 32,
            },
        ],
        types,
    }
}
fn text() -> Instruction {
    Instruction::ConstString {
        value: "a🦀中\0z".into(),
        span: s(),
    }
}
fn int() -> Instruction {
    Instruction::ConstInt {
        value: -7,
        span: s(),
    }
}
fn pop() -> Instruction {
    Instruction::Pop { span: s() }
}
fn unit(schema: Option<Schema>) -> VerifiedProgram {
    prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                s(),
                vec![Instruction::Return { span: s() }],
            )],
            schema,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &Policy::new().preparation,
    )
    .unwrap()
}
fn encode(program: &VerifiedProgram) -> Vec<u8> {
    encode_artifact(program, &metadata(program), &Policy::new().options(&Always)).unwrap()
}
fn decode(bytes: &[u8]) -> DecodedArtifact {
    decode_artifact(bytes, &Policy::new().options(&Always)).unwrap()
}
fn typed(decoded: &DecodedArtifact) -> &VerifiedProgram {
    match &decoded.program {
        DecodedProgram::Typed(p) | DecodedProgram::Application(p) => p,
        _ => panic!("unexpected legacy"),
    }
}
fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap())
}
fn section(bytes: &[u8], index: usize) -> usize {
    u64_at(bytes, 32 + 24 * index + 8) as usize
}
fn set32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
fn opcode_offsets(bytes: &[u8]) -> Vec<(u8, usize)> {
    let mut at = section(bytes, 3);
    let mut result = Vec::new();
    while at < bytes.len() {
        let start = at;
        let opcode = bytes[at];
        at += 1;
        at += match opcode {
            1 => {
                let n = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
                4 + n
            }
            2 => 1,
            20 => 8,
            9 | 53..=56 => 8,
            10 | 14..=17 | 52 | 57..=60 => 4,
            61 => 2 + if matches!(bytes[at + 1], 6 | 7) { 4 } else { 0 },
            _ => 0,
        };
        at += 12;
        result.push((opcode, start));
    }
    assert_eq!(at, bytes.len());
    result
}
fn first_result_offset(bytes: &[u8]) -> usize {
    let mut at = section(bytes, 2) + 8;
    let name = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
    at += 4 + name + 12;
    let count = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    at += 4;
    for _ in 0..count {
        at += if matches!(bytes[at], 6 | 7) { 5 } else { 1 };
    }
    at
}

fn full_typed() -> VerifiedProgram {
    use Instruction::*;
    let p = Policy::new();
    let schema = Schema::validate_with_lists(
        &[
            RawDecl {
                id: 41,
                name: "Record".into(),
                kind: RawDeclKind::Struct(vec![
                    RawField {
                        name: "number".into(),
                        ty: RawType::Int,
                    },
                    RawField {
                        name: "texts".into(),
                        ty: RawType::List(RawListElement::String),
                    },
                ]),
            },
            RawDecl {
                id: 7,
                name: "Choice".into(),
                kind: RawDeclKind::Enum(vec![
                    RawVariant {
                        name: "Empty".into(),
                        payloads: vec![],
                    },
                    RawVariant {
                        name: "Value".into(),
                        payloads: vec![RawType::Named(41)],
                    },
                ]),
            },
        ],
        &[
            RawList {
                element: RawListElement::Named(41),
            },
            RawList {
                element: RawListElement::Int,
            },
            RawList {
                element: RawListElement::Bool,
            },
            RawList {
                element: RawListElement::String,
            },
        ],
        &p.schema,
        &p.lists,
    )
    .unwrap();
    let record = schema.type_id(41).unwrap();
    let choice = schema.type_id(7).unwrap();
    let li = schema.list_type(RawListElement::Int).unwrap();
    let ls = schema.list_type(RawListElement::String).unwrap();
    let span = s();
    let mut code = vec![
        text(),
        Print { span },
        text(),
        Println { span },
        ConstBool { value: true, span },
        Assert { span },
        int(),
        StoreLocal { index: 0, span },
        LoadLocal { index: 0, span },
        pop(),
        int(),
        Call {
            target: FunctionId::new(1),
            argc: 1,
            span,
        },
        pop(),
    ];
    code.push(ConstBool { value: false, span });
    let target = code.len() + 1;
    code.push(JumpIfFalse { target, span });
    let target = code.len() + 1;
    code.push(Jump { target, span });
    for op in [
        StringIsEmpty { span },
        PathIsAbsolute { span },
        StringLength { span },
        IntFromString { span },
    ] {
        code.extend([text(), op, pop()]);
    }
    for op in [
        StringConcat { span },
        StringContains { span },
        StringEquals { span },
    ] {
        code.extend([text(), text(), op, pop()]);
    }
    for op in [
        IntMultiply { span },
        IntDivide { span },
        IntAdd { span },
        IntSubtract { span },
        IntLess { span },
        IntLessOrEqual { span },
        IntGreater { span },
        IntGreaterOrEqual { span },
        IntEqual { span },
        IntNotEqual { span },
        IntCheckedDivide { span },
    ] {
        code.extend([int(), int(), op, pop()]);
    }
    for op in [
        IntNeg { span },
        IntToString { span },
        StringFromChar { span },
    ] {
        code.extend([int(), op, pop()]);
    }
    code.extend([
        InputLine { span },
        pop(),
        text(),
        int(),
        StringCharAt { span },
        pop(),
        text(),
        int(),
        int(),
        StringWithCharAt { span },
        pop(),
    ]);
    code.extend([
        int(),
        OptionSomeInt { span },
        OptionIsSomeInt { span },
        pop(),
        OptionNoneInt { span },
        int(),
        OptionUnwrapOrInt { span },
        pop(),
        int(),
        OptionSomeInt { span },
        Call {
            target: FunctionId::new(2),
            argc: 1,
            span,
        },
        pop(),
    ]);
    code.extend([
        int(),
        ResultOkInt { span },
        ResultIsOkInt { span },
        pop(),
        text(),
        ResultErrInt { span },
        int(),
        ResultUnwrapOrInt { span },
        pop(),
        text(),
        ResultErrInt { span },
        text(),
        ResultErrorOrInt { span },
        pop(),
        int(),
        ResultOkInt { span },
        Call {
            target: FunctionId::new(3),
            argc: 1,
            span,
        },
        pop(),
    ]);
    code.extend([
        ListNew {
            ty: li.clone(),
            span,
        },
        int(),
        ListAppend {
            ty: li.clone(),
            span,
        },
        ListLength {
            ty: li.clone(),
            span,
        },
        pop(),
        ListNew {
            ty: li.clone(),
            span,
        },
        int(),
        ListGet {
            ty: li.clone(),
            span,
        },
        pop(),
    ]);
    code.extend([
        int(),
        ListNew { ty: ls, span },
        ConstructStruct {
            ty: record.clone(),
            span,
        },
        StoreLocal { index: 1, span },
        LoadLocal { index: 1, span },
        ReadField {
            ty: record.clone(),
            index: 0,
            span,
        },
        pop(),
        LoadLocal { index: 1, span },
        ConstructEnum {
            ty: choice.clone(),
            variant: 1,
            span,
        },
        Call {
            target: FunctionId::new(4),
            argc: 1,
            span,
        },
        Return { span },
    ]);
    let locals = vec![Type::Int, Type::Named(record)];
    let functions = vec![
        BytecodeFunction::with_arity_and_locals("main", span, 0, 2, code),
        BytecodeFunction::with_arity(
            "identity",
            span,
            1,
            vec![LoadParam { index: 0, span }, ReturnValue { span }],
        ),
        BytecodeFunction::with_arity(
            "try_option",
            span,
            1,
            vec![
                LoadParam { index: 0, span },
                TryOptionInt { span },
                OptionSomeInt { span },
                ReturnValue { span },
            ],
        ),
        BytecodeFunction::with_arity(
            "try_result",
            span,
            1,
            vec![
                LoadParam { index: 0, span },
                TryResultInt { span },
                ResultOkInt { span },
                ReturnValue { span },
            ],
        ),
        BytecodeFunction::with_arity_and_locals(
            "decompose",
            span,
            1,
            1,
            vec![
                LoadParam { index: 0, span },
                StoreLocal { index: 0, span },
                LoadLocal { index: 0, span },
                TestVariant {
                    ty: choice.clone(),
                    variant: 1,
                    span,
                },
                JumpIfFalse { target: 8, span },
                LoadLocal { index: 0, span },
                DecomposeVariant {
                    ty: choice.clone(),
                    variant: 1,
                    span,
                },
                pop(),
                Return { span },
            ],
        ),
    ];
    prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            functions,
            Some(schema),
            vec![
                FunctionSignature::new(vec![], Type::Unit, locals),
                FunctionSignature::new(vec![Type::Int], Type::Int, vec![]),
                FunctionSignature::new(vec![Type::OptionInt], Type::OptionInt, vec![]),
                FunctionSignature::new(vec![Type::ResultInt], Type::ResultInt, vec![]),
                FunctionSignature::new(
                    vec![Type::Named(choice.clone())],
                    Type::Unit,
                    vec![Type::Named(choice)],
                ),
            ],
        ),
        &p.preparation,
    )
    .unwrap()
}

fn app() -> VerifiedProgram {
    use Instruction::*;
    use RawType::{Int as I, Named as N, String as S};
    let p = Policy::new();
    let variants = |items: Vec<(&str, Vec<RawType>)>| {
        RawDeclKind::Enum(
            items
                .into_iter()
                .map(|(name, payloads)| RawVariant {
                    name: name.into(),
                    payloads,
                })
                .collect(),
        )
    };
    let raw = vec![
        RawDecl {
            id: 10,
            name: "IoError".into(),
            kind: variants(vec![
                ("NotFound", vec![S]),
                ("Denied", vec![S]),
                ("InvalidPath", vec![S]),
                ("UnsupportedPath", vec![S]),
                ("NotRegularFile", vec![S]),
                ("Changed", vec![S]),
                ("InvalidUtf8", vec![S, I]),
                ("TooLarge", vec![S]),
                ("IoFailure", vec![S, I]),
            ]),
        },
        RawDecl {
            id: 20,
            name: "ReadText".into(),
            kind: variants(vec![("Ok", vec![S]), ("Err", vec![N(10)])]),
        },
        RawDecl {
            id: 30,
            name: "OutputError".into(),
            kind: variants(vec![
                ("ParentNotFound", vec![S]),
                ("Denied", vec![S]),
                ("InvalidPath", vec![S]),
                ("UnsupportedPath", vec![S]),
                ("NotDirectory", vec![S]),
                ("AlreadyExists", vec![S]),
                ("ProtectedPath", vec![S]),
                ("Changed", vec![S]),
                ("IoFailure", vec![S, I]),
            ]),
        },
        RawDecl {
            id: 40,
            name: "OutputPreflight".into(),
            kind: variants(vec![("Clear", vec![]), ("Err", vec![N(30)])]),
        },
        RawDecl {
            id: 50,
            name: "OutputPlan".into(),
            kind: variants(vec![
                ("None", vec![]),
                (
                    "NewUtf8",
                    vec![
                        S,
                        RawType::List(RawListElement::String),
                        RawType::List(RawListElement::String),
                    ],
                ),
            ]),
        },
        RawDecl {
            id: 60,
            name: "AppResult".into(),
            kind: RawDeclKind::Struct(vec![
                RawField {
                    name: "exit_code".into(),
                    ty: I,
                },
                RawField {
                    name: "stdout".into(),
                    ty: S,
                },
                RawField {
                    name: "stderr".into(),
                    ty: S,
                },
                RawField {
                    name: "output".into(),
                    ty: N(50),
                },
            ]),
        },
    ];
    let schema = Schema::validate_with_lists(&raw, &[], &p.schema, &p.lists).unwrap();
    let ls = schema.list_type(RawListElement::String).unwrap();
    let span = s();
    let code = vec![
        LoadParam { index: 0, span },
        pop(),
        text(),
        SystemCall {
            operation: SystemOperation::ReadUtf8,
            result_type: Type::Named(schema.type_id(20).unwrap()),
            span,
        },
        pop(),
        text(),
        ListNew {
            ty: ls.clone(),
            span,
        },
        SystemCall {
            operation: SystemOperation::PreflightNewUtf8,
            result_type: Type::Named(schema.type_id(40).unwrap()),
            span,
        },
        pop(),
        text(),
        text(),
        SystemCall {
            operation: SystemOperation::StringSplit,
            result_type: Type::List(ls.clone()),
            span,
        },
        pop(),
        text(),
        SystemCall {
            operation: SystemOperation::StringUtf8Length,
            result_type: Type::Int,
            span,
        },
        pop(),
        text(),
        int(),
        int(),
        SystemCall {
            operation: SystemOperation::StringSlice,
            result_type: Type::String,
            span,
        },
        pop(),
        int(),
        text(),
        text(),
        ConstructEnum {
            ty: schema.type_id(50).unwrap(),
            variant: 0,
            span,
        },
        ConstructStruct {
            ty: schema.type_id(60).unwrap(),
            span,
        },
        ReturnValue { span },
    ];
    prepare_application(
        BytecodeProgram::with_metadata(
            1,
            FunctionId::new(0),
            vec![BytecodeFunction::with_arity("app_main", span, 1, code)],
            BytecodeProfile::Application,
            Some(schema.clone()),
            Some(vec![FunctionSignature::new(
                vec![Type::List(ls)],
                Type::Named(schema.type_id(60).unwrap()),
                vec![],
            )]),
        ),
        &p.preparation,
    )
    .unwrap()
}

#[test]
fn complete_typed_vocabulary_roundtrips_and_rebinds_every_nominal_id() {
    let original = full_typed();
    let bytes = encode(&original);
    let decoded = decode(&bytes);
    let proof = typed(&decoded);
    assert_eq!(decoded.metadata, metadata(&original));
    assert_eq!(
        bytes,
        encode_artifact(proof, &decoded.metadata, &Policy::new().options(&Always)).unwrap()
    );
    assert_eq!(proof.program().functions.len(), 5);
    let schema = proof.program().schema().unwrap();
    assert_eq!(schema.list_type_count(), 4);
    assert_eq!(schema.declaration_count(), 2);
    let old = original.program().schema().unwrap().type_id(41).unwrap();
    assert!(schema.declaration(&old).is_err());
    let old_list = original
        .program()
        .schema()
        .unwrap()
        .list_type(RawListElement::Int)
        .unwrap();
    assert!(schema.list_element(&old_list).is_err());
    assert_eq!(schema.declaration_at(0).unwrap().1.id, 0);
    assert_eq!(schema.declaration_at(1).unwrap().1.id, 1);
    assert_eq!(
        proof.program().signatures().unwrap()[0].local_types[1],
        Type::Named(schema.type_id(0).unwrap())
    );
    assert_eq!(&bytes[..6], ARTIFACT_MAGIC);
    assert_eq!(u16::from_le_bytes(bytes[6..8].try_into().unwrap()), 11);
    assert_eq!(u16::from_le_bytes(bytes[8..10].try_into().unwrap()), 1);
}

#[test]
fn known_sparse_source_spans_roundtrip_in_declaration_field_variant_payload_order() {
    let program = full_typed();
    let mut meta = metadata(&program);
    let mut serial = 0u32;
    let mut next_span = || {
        let n = serial;
        serial += 1;
        let (source, start) = if n % 2 == 0 {
            (3, 100 + n * 3)
        } else {
            (77, n * 2)
        };
        Span::new(SourceId::new(source), start, start + 1)
    };
    for declaration in &mut meta.types {
        declaration.declaration = next_span();
        for member in &mut declaration.members {
            member.span = next_span();
            for payload in &mut member.payloads {
                *payload = next_span();
            }
        }
    }
    assert_eq!(
        serial, 7,
        "two declarations, two fields, two variants, one payload"
    );
    let policy = Policy::new();
    let bytes = encode_artifact(&program, &meta, &policy.options(&Always)).unwrap();
    let decoded = decode_artifact(&bytes, &policy.options(&Always)).unwrap();
    assert_eq!(decoded.metadata, meta);
    assert_eq!(
        encode_artifact(typed(&decoded), &decoded.metadata, &policy.options(&Always)).unwrap(),
        bytes
    );
    // Source 77 has exactly 32 bytes; a field span ending at 33 is invalid.
    meta.types[0].members[1].span = Span::new(SourceId::new(77), 31, 33);
    assert_eq!(
        encode_artifact(&program, &meta, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidSource
    );
}
#[test]
fn application_all_five_system_services_roundtrip_with_strict_profile() {
    let original = app();
    let bytes = encode(&original);
    let decoded = decode(&bytes);
    assert!(matches!(decoded.program, DecodedProgram::Application(_)));
    assert_eq!(
        bytes,
        encode_artifact(
            typed(&decoded),
            &decoded.metadata,
            &Policy::new().options(&Always)
        )
        .unwrap()
    );
    let code = &typed(&decoded).program().functions[0].instructions;
    assert_eq!(
        code.iter()
            .filter(|i| matches!(i, Instruction::SystemCall { .. }))
            .count(),
        5
    );
    let mut wrong = bytes.clone();
    let function = section(&wrong, 2);
    wrong[function] = 1;
    assert!(matches!(
        decode_artifact(&wrong, &Policy::new().options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::Preparation(_)
    ));
}
#[test]
fn absent_schema_and_present_empty_schema_are_distinct() {
    let p = Policy::new();
    let empty = Schema::validate_with_lists(&[], &[], &p.schema, &p.lists).unwrap();
    for schema in [None, Some(empty)] {
        let expected = schema.is_some();
        let bytes = encode(&unit(schema));
        let decoded = decode(&bytes);
        assert_eq!(typed(&decoded).program().schema().is_some(), expected);
        assert_eq!(bytes[section(&bytes, 1)], u8::from(expected));
    }
}
#[test]
fn truncations_and_unclaimed_or_overlapping_bytes_never_decode() {
    let bytes = encode(&full_typed());
    let p = Policy::new();
    for end in 0..bytes.len() {
        assert!(
            decode_artifact(&bytes[..end], &p.options(&Always)).is_err(),
            "prefix {end}"
        );
    }
    let mut extra = bytes.clone();
    extra.push(0);
    assert!(decode_artifact(&extra, &p.options(&Always)).is_err());
    for at in [12, 28, 32, 34, 40, 56, 64, 80, 88, 104, 112] {
        let mut bad = bytes.clone();
        bad[at] ^= 1;
        assert!(
            decode_artifact(&bad, &p.options(&Always)).is_err(),
            "directory {at}"
        );
    }
}
#[test]
fn closed_tags_booleans_utf8_and_source_ranges_are_checked() {
    let original = unit(None);
    let bytes = encode(&original);
    let p = Policy::new();
    for (at, value, kind) in [
        (0, b'X', CodecErrorKind::BadMagic),
        (
            6,
            (LATEST_ARTIFACT_FORMAT_VERSION + 1) as u8,
            CodecErrorKind::UnsupportedVersion,
        ),
        (8, 2, CodecErrorKind::UnsupportedModel),
        (10, 1, CodecErrorKind::InvalidFlags),
    ] {
        let mut bad = bytes.clone();
        bad[at] = value;
        assert_eq!(
            decode_artifact(&bad, &p.options(&Always)).unwrap_err().kind,
            kind
        );
    }
    let mut float_in_v11 = bytes.clone();
    let result = first_result_offset(&float_in_v11);
    float_in_v11[result] = 8;
    assert_eq!(
        decode_artifact(&float_in_v11, &p.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidTag
    );
    let mut bad = bytes.clone();
    let sources = section(&bad, 0);
    bad[sources + 12] = 0xff;
    assert_eq!(
        decode_artifact(&bad, &p.options(&Always)).unwrap_err().kind,
        CodecErrorKind::InvalidUtf8
    );
    let mut bad = bytes.clone();
    let sources = section(&bad, 0);
    set32(&mut bad, sources + 4, u32::MAX);
    assert_eq!(
        decode_artifact(&bad, &p.options(&Always)).unwrap_err().kind,
        CodecErrorKind::InvalidSource
    );
    let mut bad = bytes.clone();
    let code = section(&bad, 3);
    set32(&mut bad, code + 5, 99);
    set32(&mut bad, code + 9, 1);
    assert_eq!(
        decode_artifact(&bad, &p.options(&Always)).unwrap_err().kind,
        CodecErrorKind::InvalidSource
    );
    let mut bad = bytes.clone();
    let code = section(&bad, 3);
    bad[code] = 3;
    assert_eq!(
        decode_artifact(&bad, &p.options(&Always)).unwrap_err().kind,
        CodecErrorKind::InvalidInstruction
    );
}
#[test]
fn unknown_spans_have_one_encoding_and_sources_cannot_claim_the_sentinel() {
    let program = full_typed();
    let mut meta = metadata(&program);
    let p = Policy::new();
    encode_artifact(&program, &meta, &p.options(&Always)).unwrap();
    meta.types[0].declaration = Span::new(SourceId::new(u32::MAX), 0, 1);
    assert_eq!(
        encode_artifact(&program, &meta, &p.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidSource
    );
    meta = metadata(&program);
    meta.sources.push(ArtifactSource {
        id: SourceId::new(u32::MAX),
        path: "implicit".into(),
        utf8_bytes: 0,
    });
    assert_eq!(
        encode_artifact(&program, &meta, &p.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidSource
    );
}
#[test]
fn finite_decode_dimensions_are_exact_and_independent() {
    let bytes = encode(&full_typed());
    let baseline = decode(&bytes);
    let mut p = Policy::new();
    p.limits.max_file_bytes = bytes.len() as u64;
    p.limits.max_workspace_bytes = baseline.usage.workspace_bytes;
    p.limits.max_work = baseline.usage.work;
    p.limits.max_text_bytes = baseline.usage.text_bytes;
    decode_artifact(&bytes, &p.options(&Always)).unwrap();
    for kind in [
        CodecLimitKind::FileBytes,
        CodecLimitKind::WorkspaceBytes,
        CodecLimitKind::Work,
        CodecLimitKind::TextBytes,
    ] {
        let mut limited = Policy::new();
        match kind {
            CodecLimitKind::FileBytes => limited.limits.max_file_bytes = bytes.len() as u64 - 1,
            CodecLimitKind::WorkspaceBytes => {
                limited.limits.max_workspace_bytes = baseline.usage.workspace_bytes - 1
            }
            CodecLimitKind::Work => limited.limits.max_work = baseline.usage.work - 1,
            CodecLimitKind::TextBytes => {
                limited.limits.max_text_bytes = baseline.usage.text_bytes - 1
            }
            _ => unreachable!(),
        };
        assert_eq!(
            decode_artifact(&bytes, &limited.options(&Always))
                .unwrap_err()
                .kind,
            CodecErrorKind::LimitExceeded(kind)
        );
    }
    assert_eq!(baseline.usage.input_bytes, bytes.len() as u64);
    assert_eq!(baseline.usage.output_bytes, 0);
}
#[test]
fn oversized_counts_and_path_limits_reject_before_large_allocations() {
    let bytes = encode(&unit(None));
    let mut bad = bytes.clone();
    set32(&mut bad, 36, u32::MAX);
    let error = decode_artifact(&bad, &Policy::new().options(&Always)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::Sources)
    );
    assert_eq!(error.usage.workspace_bytes, 0);
    let mut policy = Policy::new();
    policy.limits.max_source_path_bytes = 1;
    let error = decode_artifact(&bytes, &policy.options(&Always)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::SourcePathBytes)
    );
    assert_eq!(error.usage.text_bytes, 0);
    let mut policy = Policy::new();
    policy.limits.checkpoint_bytes = 0;
    assert_eq!(
        decode_artifact(&bytes, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidLength
    );
}
#[test]
fn caller_control_interrupts_encoding_decoding_and_preparation_visits() {
    let program = full_typed();
    let bytes = encode(&program);
    let p = Policy::new();
    for after in [0, 20, 200] {
        let control = Stop {
            calls: Cell::new(0),
            after,
            abort: CodecAbort::Cancelled,
        };
        assert_eq!(
            decode_artifact(&bytes, &p.options(&control))
                .unwrap_err()
                .kind,
            CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
        );
        assert_eq!(control.calls.get(), after + 1);
        let control = Stop {
            calls: Cell::new(0),
            after,
            abort: CodecAbort::DeadlineExceeded,
        };
        assert_eq!(
            encode_artifact(&program, &metadata(&program), &p.options(&control))
                .unwrap_err()
                .kind,
            CodecErrorKind::ControlAborted(CodecAbort::DeadlineExceeded)
        );
    }
    let counter = Stop {
        calls: Cell::new(0),
        after: u64::MAX,
        abort: CodecAbort::Cancelled,
    };
    decode_artifact(&bytes, &p.options(&counter)).unwrap();
    let total = counter.calls.get();
    let control = Stop {
        calls: Cell::new(0),
        after: total - 1,
        abort: CodecAbort::WorkExceeded,
    };
    assert_eq!(
        decode_artifact(&bytes, &p.options(&control))
            .unwrap_err()
            .kind,
        CodecErrorKind::ControlAborted(CodecAbort::WorkExceeded)
    );
}
#[test]
fn new_writer_validates_before_creation_and_never_overwrites() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "lyi-v11-codec-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let path = dir.join("nested/program.lybc");
    let p = Policy::new();
    let program = full_typed();
    let mut meta = metadata(&program);
    meta.types.clear();
    assert!(write_new_artifact(&program, &meta, &path, &p.options(&Always)).is_err());
    assert!(!dir.exists());
    let meta = metadata(&program);
    write_new_artifact(&program, &meta, &path, &p.options(&Always)).unwrap();
    let before = fs::read(&path).unwrap();
    assert_eq!(
        write_new_artifact(&program, &meta, &path, &p.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::ArtifactExists
    );
    assert_eq!(before, fs::read(&path).unwrap());
    assert!(matches!(decode(&before).program, DecodedProgram::Typed(_)));
    fs::remove_file(path).unwrap();
    fs::remove_dir(dir.join("nested")).unwrap();
    fs::remove_dir(dir).unwrap();
}

#[test]
fn parameter_and_local_limits_accumulate_across_small_functions() {
    let p = Policy::new();
    let span = s();
    let mut functions = vec![BytecodeFunction::new(
        "main",
        span,
        vec![Instruction::Return { span }],
    )];
    let mut signatures = vec![FunctionSignature::new(vec![], Type::Unit, vec![])];
    for name in ["one", "two"] {
        functions.push(BytecodeFunction::with_arity_and_locals(
            name,
            span,
            1,
            1,
            vec![
                Instruction::LoadParam { index: 0, span },
                Instruction::StoreLocal { index: 0, span },
                Instruction::Return { span },
            ],
        ));
        signatures.push(FunctionSignature::new(
            vec![Type::Int],
            Type::Unit,
            vec![Type::Int],
        ));
    }
    let program = prepare_program(
        BytecodeProgram::typed(FunctionId::new(0), functions, None, signatures),
        &p.preparation,
    )
    .unwrap();
    let meta = metadata(&program);
    let bytes = encode_artifact(&program, &meta, &p.options(&Always)).unwrap();
    let mut exact = Policy::new();
    exact.limits.max_parameters = 2;
    exact.limits.max_locals = 2;
    decode_artifact(&bytes, &exact.options(&Always)).unwrap();
    encode_artifact(&program, &meta, &exact.options(&Always)).unwrap();
    for kind in [CodecLimitKind::Parameters, CodecLimitKind::Locals] {
        let mut less = Policy::new();
        if kind == CodecLimitKind::Parameters {
            less.limits.max_parameters = 1;
        } else {
            less.limits.max_locals = 1;
        }
        assert_eq!(
            decode_artifact(&bytes, &less.options(&Always))
                .unwrap_err()
                .kind,
            CodecErrorKind::LimitExceeded(kind)
        );
        assert_eq!(
            encode_artifact(&program, &meta, &less.options(&Always))
                .unwrap_err()
                .kind,
            CodecErrorKind::LimitExceeded(kind)
        );
    }
}

#[test]
fn corrupt_types_signatures_and_instruction_metadata_reject_before_proof() {
    let bytes = encode(&full_typed());
    let policy = Policy::new();
    let mut bad = bytes.clone();
    let types = section(&bad, 1);
    bad[types] = 0;
    assert_eq!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidMetadata
    );
    let mut bad = bytes.clone();
    let types = section(&bad, 1);
    bad[types + 1] = 1;
    assert_eq!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidFlags
    );
    // List records follow the two Named records. A List<List<...>> descriptor
    // cannot be smuggled into the closed element vocabulary.
    let types = section(&bytes, 1);
    let mut list = types + 12;
    for _ in 0..2 {
        let n = u32::from_le_bytes(bytes[list..list + 4].try_into().unwrap()) as usize;
        list += 4 + n;
    }
    let mut bad = bytes.clone();
    bad[list + 4] = 7;
    assert!(decode_artifact(&bad, &policy.options(&Always)).is_err());
    let mut bad = bytes.clone();
    bad[list + 4] = 0;
    assert_eq!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidType
    );
    // Return -> LoadParam needs an absent operand, so exact code length fails.
    let minimal = encode(&unit(None));
    let mut bad = minimal.clone();
    let code = section(&bad, 3);
    bad[code] = 10;
    assert!(decode_artifact(&bad, &policy.options(&Always)).is_err());
    // A syntactically valid altered return instruction still requires CFG proof.
    let mut bad = minimal;
    let code = section(&bad, 3);
    bad[code] = 11;
    assert!(matches!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::Preparation(_)
    ));
}

#[test]
fn app_syscall_service_and_result_metadata_are_not_trusted() {
    let program = app();
    let bytes = encode(&program);
    let policy = Policy::new();
    // The first ReadUtf8 follows LoadParam(17), Pop(13), ConstString(17+n).
    let code = section(&bytes, 3);
    let first = code + 17 + 13 + 17 + "a🦀中\0z".len();
    assert_eq!(bytes[first], 61);
    assert_eq!(bytes[first + 1], 0);
    assert_eq!(bytes[first + 2], 6);
    let mut bad = bytes.clone();
    bad[first + 1] = 255;
    assert_eq!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidInstruction
    );
    let mut bad = bytes.clone();
    set32(&mut bad, first + 3, 0);
    assert!(matches!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::Preparation(_)
    ));
}

#[test]
fn long_unicode_text_is_copied_in_controlled_chunks() {
    let policy = Policy::new();
    let span = s();
    let value = "🦀中x".repeat(8192);
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span,
                vec![
                    Instruction::ConstString {
                        value: value.clone(),
                        span,
                    },
                    pop(),
                    Instruction::Return { span },
                ],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &policy.preparation,
    )
    .unwrap();
    let bytes = encode(&program);
    assert_eq!(
        typed(&decode(&bytes)).program().functions[0].instructions[0],
        Instruction::ConstString { value, span }
    );
    let control = Stop {
        calls: Cell::new(0),
        after: 4000,
        abort: CodecAbort::Cancelled,
    };
    let error = decode_artifact(&bytes, &policy.options(&control)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
    );
    assert!(error.usage.workspace_bytes > 0);
    assert!(error.usage.work > 0);
    let control = Stop {
        calls: Cell::new(0),
        after: 4000,
        abort: CodecAbort::Cancelled,
    };
    let error =
        encode_artifact(&program, &metadata(&program), &policy.options(&control)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
    );
    assert!(error.usage.work > 0);
}

#[test]
fn all_sixty_legal_opcodes_are_present_and_reserved_three_is_absent() {
    use std::collections::BTreeSet;
    let mut actual = BTreeSet::new();
    for program in [full_typed(), app()] {
        let bytes = encode(&program);
        let decoded = decode(&bytes);
        assert_eq!(
            bytes,
            encode_artifact(
                typed(&decoded),
                &decoded.metadata,
                &Policy::new().options(&Always)
            )
            .unwrap()
        );
        for (opcode, _) in opcode_offsets(&bytes) {
            actual.insert(opcode);
        }
    }
    let expected: BTreeSet<u8> = (1..=61).filter(|opcode| *opcode != 3).collect();
    assert_eq!(actual, expected);
    assert_eq!(actual.len(), 60);
}

#[test]
fn invalid_bool_typeref_and_nominal_indices_have_explicit_rejections() {
    let bytes = encode(&full_typed());
    let policy = Policy::new();
    let positions = opcode_offsets(&bytes);
    let bool_at = positions.iter().find(|(op, _)| *op == 2).unwrap().1;
    let mut bad = bytes.clone();
    bad[bool_at + 1] = 2;
    assert_eq!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidBool
    );
    let result = first_result_offset(&bytes);
    let mut bad = bytes.clone();
    bad[result] = 255;
    assert_eq!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::InvalidTag
    );
    for opcode in [52, 57] {
        let at = positions.iter().find(|(op, _)| *op == opcode).unwrap().1;
        let mut bad = bytes.clone();
        set32(&mut bad, at + 1, u32::MAX);
        assert_eq!(
            decode_artifact(&bad, &policy.options(&Always))
                .unwrap_err()
                .kind,
            CodecErrorKind::InvalidType
        );
    }
    // A well-formed Bool-list ID disagrees with the following Int-list append.
    let at = positions.iter().find(|(op, _)| *op == 57).unwrap().1;
    let mut bad = bytes.clone();
    set32(&mut bad, at + 1, 1);
    assert!(matches!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::Preparation(_)
    ));
    let mut bad = bytes;
    bad[result] = 3;
    assert!(matches!(
        decode_artifact(&bad, &policy.options(&Always))
            .unwrap_err()
            .kind,
        CodecErrorKind::Preparation(_)
    ));
}

#[test]
fn cancellation_occurs_inside_real_text_copy_and_output_copy() {
    struct CopyStop {
        seen: Cell<u64>,
        copied: Cell<u64>,
        minimum: u64,
    }
    impl CodecControl for CopyStop {
        fn observe(&self, work: u64) -> Result<(), CodecAbort> {
            let seen = self.seen.get();
            self.seen.set(seen + work);
            // Reader byte prepayment uses seven-byte increments; actual UTF-8
            // validation/copy uses 8..11 including its per-window visit.
            if seen >= self.minimum && (8..=11).contains(&work) {
                let copied = self.copied.get() + 1;
                self.copied.set(copied);
                if copied == 100 {
                    return Err(CodecAbort::Cancelled);
                }
            }
            Ok(())
        }
    }
    let p = Policy::new();
    let value = "🦀中x".repeat(8192);
    let span = s();
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span,
                vec![
                    Instruction::ConstString {
                        value: value.clone(),
                        span,
                    },
                    pop(),
                    Instruction::Return { span },
                ],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &p.preparation,
    )
    .unwrap();
    let meta = metadata(&program);
    let bytes = encode(&program);
    let content = section(&bytes, 3) + 5;
    let control = CopyStop {
        seen: Cell::new(0),
        copied: Cell::new(0),
        minimum: value.len() as u64,
    };
    let error = decode_artifact(&bytes, &p.options(&control)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
    );
    assert_eq!(control.copied.get(), 100);
    assert!(error.offset > content as u64 + 100);
    assert!(error.offset < (content + value.len()) as u64);
    let counter = Stop {
        calls: Cell::new(0),
        after: u64::MAX,
        abort: CodecAbort::Cancelled,
    };
    encode_artifact(&program, &meta, &p.options(&counter)).unwrap();
    let calls = counter.calls.get();
    let control = Stop {
        calls: Cell::new(0),
        after: calls - 5000,
        abort: CodecAbort::Cancelled,
    };
    let error = encode_artifact(&program, &meta, &p.options(&control)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
    );
    assert!(error.usage.output_bytes > 1024);
    assert!(error.usage.output_bytes < bytes.len() as u64);
}

#[test]
fn encoding_text_failures_preserve_only_previously_accepted_text() {
    let program = unit(None);
    let meta = metadata(&program);
    let first = meta.sources[0].path.len() as u64;
    let sources = meta
        .sources
        .iter()
        .map(|s| s.path.len() as u64)
        .sum::<u64>();
    let mut limited = Policy::new();
    limited.limits.max_text_bytes = first;
    let counter = Stop {
        calls: Cell::new(0),
        after: u64::MAX,
        abort: CodecAbort::Cancelled,
    };
    let error = encode_artifact(&program, &meta, &limited.options(&counter)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::TextBytes)
    );
    assert_eq!(error.usage.text_bytes, first);
    assert_eq!(error.usage.output_bytes, 0);
    // Interrupt the last charged visit before the second Text is accepted.
    // This includes the nested record-size pass without double charging text.
    let control = Stop {
        calls: Cell::new(0),
        after: counter.calls.get() - 1,
        abort: CodecAbort::Cancelled,
    };
    let error = encode_artifact(&program, &meta, &Policy::new().options(&control)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled)
    );
    assert_eq!(error.usage.text_bytes, first);
    // Sources use one section; the function name is in a later section.
    limited.limits.max_text_bytes = sources;
    let error = encode_artifact(&program, &meta, &limited.options(&Always)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::TextBytes)
    );
    assert_eq!(error.usage.text_bytes, sources);
}

#[test]
fn encoding_text_is_counted_once_across_record_sizing_and_output_passes() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let program = unit(None);
    let meta = metadata(&program);
    let expected = meta
        .sources
        .iter()
        .map(|s| s.path.len() as u64)
        .sum::<u64>()
        + "main".len() as u64;
    let mut exact = Policy::new();
    exact.limits.max_text_bytes = expected;
    let bytes = encode_artifact(&program, &meta, &exact.options(&Always)).unwrap();
    assert_eq!(decode(&bytes).usage.text_bytes, expected);
    // Existing-path failure exposes the completed encoder's usage, including
    // both measurements and actual output, without requiring a new public API.
    let path = std::env::temp_dir().join(format!(
        "lyi-v11-text-usage-{}-{}.lybc",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::write(&path, b"existing").unwrap();
    let error = write_new_artifact(&program, &meta, &path, &exact.options(&Always)).unwrap_err();
    assert_eq!(error.kind, CodecErrorKind::ArtifactExists);
    assert_eq!(error.usage.text_bytes, expected);
    assert_eq!(error.usage.output_bytes, bytes.len() as u64);
    assert_eq!(fs::read(&path).unwrap(), b"existing");
    fs::remove_file(path).unwrap();
    exact.limits.max_text_bytes = expected - 1;
    let error = encode_artifact(&program, &meta, &exact.options(&Always)).unwrap_err();
    assert_eq!(
        error.kind,
        CodecErrorKind::LimitExceeded(CodecLimitKind::TextBytes)
    );
    assert_eq!(error.usage.text_bytes, expected - "main".len() as u64);
}

#[test]
fn v12_float_roundtrip_preserves_bits_and_v11_rejects_constants_and_signatures() {
    let value = lyi_bytecode::FiniteFloat::new(-0.0).unwrap();
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                s(),
                vec![
                    Instruction::ConstFloat { value, span: s() },
                    Instruction::ReturnValue { span: s() },
                ],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Float, vec![])],
        ),
        &Policy::new().preparation,
    )
    .unwrap();
    let policy = Policy::new();
    let options = policy.options(&Always);
    assert!(encode_artifact(&program, &metadata(&program), &options).is_err());
    let bytes = encode_v12_artifact(&program, &metadata(&program), &options).unwrap();
    assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]), 12);
    let decoded = decode_artifact(&bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded) = decoded.program else {
        panic!()
    };
    let Instruction::ConstFloat { value: actual, .. } =
        decoded.program().functions[0].instructions[0]
    else {
        panic!()
    };
    assert_eq!(actual.to_bits(), value.to_bits());
    assert_eq!(
        bytes,
        encode_v12_artifact(&decoded, &metadata(&decoded), &options).unwrap()
    );
    let mut malformed = bytes.clone();
    let mut pattern = vec![62];
    pattern.extend_from_slice(&value.to_bits().to_le_bytes());
    let position = malformed
        .windows(pattern.len())
        .position(|part| part == pattern)
        .unwrap();
    malformed[position + 1..position + 9].copy_from_slice(&f64::NAN.to_bits().to_le_bytes());
    assert!(decode_artifact(&malformed, &options).is_err());
    let mut v11 = bytes.clone();
    v11[6..8].copy_from_slice(&11u16.to_le_bytes());
    assert!(decode_artifact(&v11, &options).is_err());
}
#[test]
fn v11_rejects_unused_float_schema_and_float_list_while_v12_accepts_them() {
    let policy = Policy::new();
    let schema = Schema::validate_with_lists(
        &[RawDecl {
            id: 1,
            name: "Reading".into(),
            kind: RawDeclKind::Struct(vec![RawField {
                name: "amount".into(),
                ty: RawType::Float,
            }]),
        }],
        &[RawList {
            element: RawListElement::Float,
        }],
        &policy.schema,
        &policy.lists,
    )
    .unwrap();
    let program = unit(Some(schema));
    let options = policy.options(&Always);
    assert!(encode_artifact(&program, &metadata(&program), &options).is_err());
    let bytes = encode_v12_artifact(&program, &metadata(&program), &options).unwrap();
    assert!(decode_artifact(&bytes, &options).is_ok());
}

#[test]
fn v13_function_signatures_captures_indirect_calls_and_bulk_lists_roundtrip() {
    let policy = Policy::new();
    let schema = Schema::validate_with_lists(
        &[
            RawDecl {
                id: 90,
                name: "Callback".into(),
                kind: RawDeclKind::Function {
                    parameters: vec![RawType::Int],
                    return_type: Some(RawType::Int),
                },
            },
            RawDecl {
                id: 91,
                name: "KeyEntry".into(),
                kind: RawDeclKind::Struct(vec![RawField {
                    name: "key".into(),
                    ty: RawType::String,
                }]),
            },
        ],
        &[
            RawList {
                element: RawListElement::Function(90),
            },
            RawList {
                element: RawListElement::OptionInt,
            },
            RawList {
                element: RawListElement::ResultInt,
            },
            RawList {
                element: RawListElement::Int,
            },
            RawList {
                element: RawListElement::Named(91),
            },
        ],
        &policy.schema,
        &policy.lists,
    )
    .unwrap();
    let ty = schema.type_id(90).unwrap();
    let integers = schema.list_type(RawListElement::Int).unwrap();
    let entries = schema.list_type(RawListElement::Named(91)).unwrap();
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![
                BytecodeFunction::new(
                    "main",
                    s(),
                    vec![
                        Instruction::ConstInt {
                            value: 10,
                            span: s(),
                        },
                        Instruction::MakeClosure {
                            ty: ty.clone(),
                            target: FunctionId::new(1),
                            capture_count: 1,
                            span: s(),
                        },
                        Instruction::ReturnValue { span: s() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "add",
                    s(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: s(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: s(),
                        },
                        Instruction::IntAdd { span: s() },
                        Instruction::ReturnValue { span: s() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "invoke",
                    s(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: s(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: s(),
                        },
                        Instruction::CallIndirect {
                            ty: ty.clone(),
                            argc: 1,
                            span: s(),
                        },
                        Instruction::ReturnValue { span: s() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "bulk",
                    s(),
                    1,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: s(),
                        },
                        Instruction::ConstInt {
                            value: 0,
                            span: s(),
                        },
                        Instruction::ConstInt {
                            value: 4,
                            span: s(),
                        },
                        Instruction::ListSet {
                            ty: integers.clone(),
                            span: s(),
                        },
                        Instruction::ConstInt {
                            value: 0,
                            span: s(),
                        },
                        Instruction::ListRemove {
                            ty: integers.clone(),
                            span: s(),
                        },
                        Instruction::ReturnValue { span: s() },
                    ],
                ),
                BytecodeFunction::with_arity_and_locals(
                    "find",
                    s(),
                    2,
                    0,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: s(),
                        },
                        Instruction::LoadParam {
                            index: 1,
                            span: s(),
                        },
                        Instruction::ListFindKey {
                            ty: entries.clone(),
                            field: 0,
                            span: s(),
                        },
                        Instruction::ReturnValue { span: s() },
                    ],
                ),
            ],
            Some(schema),
            vec![
                FunctionSignature::new(vec![], Type::Function(ty.clone()), vec![]),
                FunctionSignature::new(vec![Type::Int, Type::Int], Type::Int, vec![]),
                FunctionSignature::new(vec![Type::Function(ty), Type::Int], Type::Int, vec![]),
                FunctionSignature::new(
                    vec![Type::List(integers.clone())],
                    Type::List(integers),
                    vec![],
                ),
                FunctionSignature::new(vec![Type::List(entries), Type::String], Type::Int, vec![]),
            ],
        ),
        &policy.preparation,
    )
    .unwrap();
    let meta = metadata(&program);
    let options = policy.options(&Always);
    assert!(encode_artifact(&program, &meta, &options).is_err());
    assert!(encode_v12_artifact(&program, &meta, &options).is_err());
    let bytes = encode_v13_artifact(&program, &meta, &options).unwrap();
    assert_eq!(&bytes[6..8], &13u16.to_le_bytes());
    let decoded = decode_artifact(&bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded) = decoded.program else {
        panic!("typed proof required")
    };
    assert_eq!(
        bytes,
        encode_v13_artifact(&decoded, &metadata(&decoded), &options).unwrap()
    );
    assert!(matches!(
        decoded.program().functions[0].instructions[1],
        Instruction::MakeClosure {
            capture_count: 1,
            ..
        }
    ));
    assert!(matches!(
        decoded.program().functions[2].instructions[2],
        Instruction::CallIndirect { argc: 1, .. }
    ));
    for version in [11u16, 12] {
        let mut older = bytes.clone();
        older[6..8].copy_from_slice(&version.to_le_bytes());
        assert!(decode_artifact(&older, &options).is_err());
    }
}

#[test]
fn v14_bitwise_and_crypto_roundtrip_and_older_versions_reject() {
    let policy = Policy::new();
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::with_arity_and_locals(
                "main",
                s(),
                0,
                0,
                vec![
                    Instruction::ConstInt {
                        value: 0x0F0F,
                        span: s(),
                    },
                    Instruction::ConstInt {
                        value: 0x00FF,
                        span: s(),
                    },
                    Instruction::IntBitAnd { span: s() },
                    Instruction::ConstInt {
                        value: 0xF000,
                        span: s(),
                    },
                    Instruction::IntBitOr { span: s() },
                    Instruction::ConstInt {
                        value: 0x00AA,
                        span: s(),
                    },
                    Instruction::IntBitXor { span: s() },
                    Instruction::ConstInt { value: 4, span: s() },
                    Instruction::IntShiftLeft { span: s() },
                    Instruction::ConstInt { value: 2, span: s() },
                    Instruction::IntShiftRight { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstString {
                        value: "abc".into(),
                        span: s(),
                    },
                    Instruction::CryptoSha256 { span: s() },
                    Instruction::ConstString {
                        value: "Jefe".into(),
                        span: s(),
                    },
                    Instruction::ConstString {
                        value: "what do ya want for nothing?".into(),
                        span: s(),
                    },
                    Instruction::CryptoHmacSha256 { span: s() },
                    Instruction::CryptoConstantTimeEq { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::Return { span: s() },
                ],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &policy.preparation,
    )
    .unwrap();
    let meta = metadata(&program);
    let options = policy.options(&Always);
    assert!(encode_artifact(&program, &meta, &options).is_err());
    assert!(encode_v12_artifact(&program, &meta, &options).is_err());
    assert!(encode_v13_artifact(&program, &meta, &options).is_err());
    let v14_bytes = encode_v14_artifact(&program, &meta, &options).unwrap();
    assert_eq!(&v14_bytes[6..8], &14u16.to_le_bytes());
    let decoded_v14 = decode_artifact(&v14_bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded_v14) = decoded_v14.program else {
        panic!("typed proof required")
    };
    assert_eq!(
        v14_bytes,
        encode_v14_artifact(&decoded_v14, &metadata(&decoded_v14), &options).unwrap()
    );
    let bytes = encode_latest_artifact(&program, &meta, &options).unwrap();
    assert_eq!(&bytes[6..8], &LATEST_ARTIFACT_FORMAT_VERSION.to_le_bytes());
    let decoded = decode_artifact(&bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded) = decoded.program else {
        panic!("typed proof required")
    };
    assert_eq!(
        bytes,
        encode_latest_artifact(&decoded, &metadata(&decoded), &options).unwrap()
    );
    for version in [11u16, 12, 13] {
        let mut older = bytes.clone();
        older[6..8].copy_from_slice(&version.to_le_bytes());
        assert!(decode_artifact(&older, &options).is_err());
    }
}

#[test]
fn v15_fast_text_and_base64url_roundtrip_and_older_versions_reject() {
    let policy = Policy::new();
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                s(),
                vec![
                    Instruction::ConstString {
                        value: "hello.world".into(),
                        span: s(),
                    },
                    Instruction::ConstInt { value: 0, span: s() },
                    Instruction::ConstInt { value: 5, span: s() },
                    Instruction::StringSliceChars { span: s() },
                    Instruction::CodecBase64UrlEncode { span: s() },
                    Instruction::CodecBase64UrlDecode { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstString {
                        value: "hello.world".into(),
                        span: s(),
                    },
                    Instruction::ConstString {
                        value: ".".into(),
                        span: s(),
                    },
                    Instruction::ConstInt { value: 0, span: s() },
                    Instruction::StringIndexOf { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstString {
                        value: "00ff".into(),
                        span: s(),
                    },
                    Instruction::CodecHexToBase64Url { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::Return { span: s() },
                ],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &policy.preparation,
    )
    .unwrap();
    let meta = metadata(&program);
    let options = policy.options(&Always);
    assert!(encode_artifact(&program, &meta, &options).is_err());
    assert!(encode_v12_artifact(&program, &meta, &options).is_err());
    assert!(encode_v13_artifact(&program, &meta, &options).is_err());
    assert!(encode_v14_artifact(&program, &meta, &options).is_err());
    let bytes = encode_v15_artifact(&program, &meta, &options).unwrap();
    assert_eq!(&bytes[6..8], &15u16.to_le_bytes());
    let decoded = decode_artifact(&bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded) = decoded.program else {
        panic!("typed proof required")
    };
    assert_eq!(
        bytes,
        encode_v15_artifact(&decoded, &metadata(&decoded), &options).unwrap()
    );
    for version in [11u16, 12, 13, 14] {
        let mut older = bytes.clone();
        older[6..8].copy_from_slice(&version.to_le_bytes());
        assert!(decode_artifact(&older, &options).is_err());
    }
}

#[test]
fn v16_pattern_json_net_and_text_roundtrip_and_older_versions_reject() {
    let policy = Policy::new();
    let program = prepare_program(
        BytecodeProgram::typed(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                s(),
                vec![
                    Instruction::ConstString {
                        value: "  AbC  ".into(),
                        span: s(),
                    },
                    Instruction::StringTrimAscii { span: s() },
                    Instruction::StringToLowerAscii { span: s() },
                    Instruction::StringToUpperAscii { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstString {
                        value: "(?i)drop\\s+table".into(),
                        span: s(),
                    },
                    Instruction::ConstString {
                        value: "DROP TABLE users".into(),
                        span: s(),
                    },
                    Instruction::ConstInt { value: 0, span: s() },
                    Instruction::PatternExecNative { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstString {
                        value: "{\"sub\":\"u-1\"}".into(),
                        span: s(),
                    },
                    Instruction::ConstString {
                        value: "sub".into(),
                        span: s(),
                    },
                    Instruction::ConstInt { value: 32, span: s() },
                    Instruction::ConstInt { value: 2048, span: s() },
                    Instruction::JsonQueryNative { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstString {
                        value: "https://api.example.com/v1".into(),
                        span: s(),
                    },
                    Instruction::ConstInt { value: 0, span: s() },
                    Instruction::NetInspectNative { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::Return { span: s() },
                ],
            )],
            None,
            vec![FunctionSignature::new(vec![], Type::Unit, vec![])],
        ),
        &policy.preparation,
    )
    .unwrap();
    let meta = metadata(&program);
    let options = policy.options(&Always);
    assert!(encode_artifact(&program, &meta, &options).is_err());
    assert!(encode_v12_artifact(&program, &meta, &options).is_err());
    assert!(encode_v13_artifact(&program, &meta, &options).is_err());
    assert!(encode_v14_artifact(&program, &meta, &options).is_err());
    assert!(encode_v15_artifact(&program, &meta, &options).is_err());
    let bytes = encode_v16_artifact(&program, &meta, &options).unwrap();
    assert_eq!(&bytes[6..8], &16u16.to_le_bytes());
    let decoded = decode_artifact(&bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded) = decoded.program else {
        panic!("typed proof required")
    };
    assert_eq!(
        bytes,
        encode_v16_artifact(&decoded, &metadata(&decoded), &options).unwrap()
    );
    for version in [11u16, 12, 13, 14, 15] {
        let mut older = bytes.clone();
        older[6..8].copy_from_slice(&version.to_le_bytes());
        assert!(decode_artifact(&older, &options).is_err());
    }
}

#[test]
fn v17_bytes_view_rodata_tbl_and_ac_roundtrip_and_v16_rejects() {
    let policy = Policy::new();
    let ac_tbl = lyi_bytecode::RodataTable::compile_ac_dfa(
        &["DROP TABLE", "UNION SELECT", "rm -rf /", "联谊非法"],
        false,
    )
    .unwrap();
    let u32_tbl = lyi_bytecode::RodataTable::from_u32_slice(&[0x11223344, 0x55667788, 99]);
    let raw = BytecodeProgram::typed(
        FunctionId::new(0),
        vec![
            BytecodeFunction::new("main", s(), vec![Instruction::Return { span: s() }]),
            BytecodeFunction::with_arity(
                "scan_view",
                s(),
                1,
                vec![
                    Instruction::LoadParam { index: 0, span: s() },
                    Instruction::ViewLen { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::LoadParam { index: 0, span: s() },
                    Instruction::ConstInt { value: 0, span: s() },
                    Instruction::LoadViewU8 { span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::ConstInt { value: 2, span: s() },
                    Instruction::LoadRodataU32 { table_id: 1, span: s() },
                    Instruction::Pop { span: s() },
                    Instruction::LoadParam { index: 0, span: s() },
                    Instruction::ScanRodataAc { table_id: 0, span: s() },
                    Instruction::ReturnValue { span: s() },
                ],
            ),
        ],
        None,
        vec![
            FunctionSignature::new(vec![], Type::Unit, vec![]),
            FunctionSignature::new(vec![Type::BytesView], Type::Bool, vec![]),
        ],
    )
    .with_rodata_tables(vec![ac_tbl, u32_tbl]);
    assert!(raw.requires_v17());
    let program = prepare_program(raw, &policy.preparation).unwrap();
    let meta = metadata(&program);
    let options = policy.options(&Always);
    assert!(encode_v16_artifact(&program, &meta, &options).is_err());
    let bytes = encode_latest_artifact(&program, &meta, &options).unwrap();
    assert_eq!(&bytes[6..8], &17u16.to_le_bytes());
    assert_eq!(u32::from_le_bytes(bytes[12..16].try_into().unwrap()), 152);
    assert_eq!(u32::from_le_bytes(bytes[28..32].try_into().unwrap()), 5);
    let decoded = decode_artifact(&bytes, &options).unwrap();
    let DecodedProgram::Typed(decoded) = decoded.program else {
        panic!("typed proof required")
    };
    assert_eq!(decoded.program().rodata_tables().len(), 2);
    assert_eq!(
        bytes,
        encode_latest_artifact(&decoded, &metadata(&decoded), &options).unwrap()
    );
    // BytesView return type MUST be rejected by preparation verifier (non-escaping!).
    let escaping = BytecodeProgram::typed(
        FunctionId::new(0),
        vec![
            BytecodeFunction::new("main", s(), vec![Instruction::Return { span: s() }]),
            BytecodeFunction::with_arity(
                "escape_view",
                s(),
                1,
                vec![
                    Instruction::LoadParam { index: 0, span: s() },
                    Instruction::ReturnValue { span: s() },
                ],
            ),
        ],
        None,
        vec![
            FunctionSignature::new(vec![], Type::Unit, vec![]),
            FunctionSignature::new(vec![Type::BytesView], Type::BytesView, vec![]),
        ],
    );
    assert_eq!(
        prepare_program(escaping, &policy.preparation).unwrap_err().kind,
        lyi_bytecode::PreparationErrorKind::InvalidReturn
    );
}

#[test]
fn older_writers_reject_unused_function_declarations_before_file_creation() {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let policy = Policy::new();
    let schema = Schema::validate(
        &[RawDecl {
            id: 20,
            name: "UnusedCallback".into(),
            kind: RawDeclKind::Function {
                parameters: vec![],
                return_type: None,
            },
        }],
        &policy.schema,
    )
    .unwrap();
    let program = unit(Some(schema));
    let meta = metadata(&program);
    let dir = std::env::temp_dir().join(format!(
        "lyi-v13-old-writer-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let path = dir.join("nested/program.lybc");
    assert!(write_new_artifact(&program, &meta, &path, &policy.options(&Always)).is_err());
    assert!(!dir.exists());
    assert!(write_v12_artifact(&program, &meta, &path, &policy.options(&Always)).is_err());
    assert!(!dir.exists());
    assert!(decode_artifact(
        &encode_latest_artifact(&program, &meta, &policy.options(&Always)).unwrap(),
        &policy.options(&Always)
    )
    .is_ok());
}
