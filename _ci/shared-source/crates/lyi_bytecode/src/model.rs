//! The stable bytecode data model and structural validation.
//!
//! Instructions retain frontend spans so the VM can attach a precise source
//! location to runtime errors without depending on parser or semantic crates.

use std::fmt;

use lyi_diagnostics::Span;
use lyi_hir::{
    schema::{ListTypeId, RawDeclKind, RawListElement, RawType, Schema, SchemaTypeId},
    RodataTable, SystemOperation, Type,
};

/// In-memory bytecode format version accepted by this CPU reference VM
/// generation. (The artifact envelope version lives in `lyi_build` and is a
/// separate on-disk contract.)
pub const BYTECODE_VERSION: u16 = 1;

/// Index of one bytecode function inside [`BytecodeProgram::functions`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FunctionId(u32);

impl FunctionId {
    /// Creates a function index from a checked raw position.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the index used by the enclosing bytecode function table.
    pub const fn raw(self) -> u32 {
        self.0
    }

    /// Returns a table index where it can be represented on this host.
    pub fn index(self) -> usize {
        self.0 as usize
    }
}

impl fmt::Display for FunctionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// One named bytecode function with fixed frame storage requirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytecodeFunction {
    /// Stable developer-facing name used in diagnostics and the embedding API.
    pub name: String,
    /// Span covering the originating declaration when one exists.
    pub span: Span,
    /// Number of positional arguments required by every direct call.
    pub arity: usize,
    /// Number of immutable local slots owned by each invocation frame.
    ///
    /// Values never travel between frames through this storage: a call creates
    /// a fresh vector with exactly this many slots.
    pub local_count: usize,
    /// Instructions executed from offset zero through an explicit `Return`.
    pub instructions: Vec<Instruction>,
}

impl BytecodeFunction {
    /// Creates a zero-parameter function for existing producers.
    pub fn new(name: impl Into<String>, span: Span, instructions: Vec<Instruction>) -> Self {
        Self::with_arity_and_locals(name, span, 0, 0, instructions)
    }

    /// Creates a function with an explicit positional-parameter arity.
    pub fn with_arity(
        name: impl Into<String>,
        span: Span,
        arity: usize,
        instructions: Vec<Instruction>,
    ) -> Self {
        Self::with_arity_and_locals(name, span, arity, 0, instructions)
    }

    /// Creates a function with explicit positional parameters and frame-local
    /// storage. Producers use the typed function-local declaration order as
    /// the stable slot order.
    pub fn with_arity_and_locals(
        name: impl Into<String>,
        span: Span,
        arity: usize,
        local_count: usize,
        instructions: Vec<Instruction>,
    ) -> Self {
        Self {
            name: name.into(),
            span,
            arity,
            local_count,
            instructions,
        }
    }
}

/// In-memory semantics only; these are not artifact tags or wire numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BytecodeProfile {
    Legacy,
    Typed,
    Application,
    Unsupported(u32),
}

/// Fixed nominal identities resolved and shape-checked for one schema instance.
pub(crate) struct SystemTypes {
    pub read_text: SchemaTypeId,
    pub output_preflight: SchemaTypeId,
    pub app_result: SchemaTypeId,
    pub strings: ListTypeId,
    services: Option<ServiceTypes>,
}

struct ServiceTypes {
    time: SchemaTypeId,
    json: SchemaTypeId,
    http: SchemaTypeId,
    database: SchemaTypeId,
}

impl SystemTypes {
    pub fn arity(operation: SystemOperation) -> usize {
        match operation {
            SystemOperation::NowMillis => 0,
            SystemOperation::JsonGet => 2,
            SystemOperation::HttpGet => 1,
            SystemOperation::DbQuery => 3,
            SystemOperation::ReadUtf8 | SystemOperation::StringUtf8Length => 1,
            SystemOperation::PreflightNewUtf8 | SystemOperation::StringSplit => 2,
            SystemOperation::StringSlice => 3,
        }
    }

    pub fn result(&self, operation: SystemOperation) -> Type {
        match operation {
            SystemOperation::NowMillis => self
                .services
                .as_ref()
                .map_or(Type::Unit, |types| Type::Named(types.time.clone())),
            SystemOperation::JsonGet => self
                .services
                .as_ref()
                .map_or(Type::Unit, |types| Type::Named(types.json.clone())),
            SystemOperation::HttpGet => self
                .services
                .as_ref()
                .map_or(Type::Unit, |types| Type::Named(types.http.clone())),
            SystemOperation::DbQuery => self
                .services
                .as_ref()
                .map_or(Type::Unit, |types| Type::Named(types.database.clone())),
            SystemOperation::ReadUtf8 => Type::Named(self.read_text.clone()),
            SystemOperation::PreflightNewUtf8 => Type::Named(self.output_preflight.clone()),
            SystemOperation::StringSplit => Type::List(self.strings.clone()),
            SystemOperation::StringUtf8Length => Type::Int,
            SystemOperation::StringSlice => Type::String,
        }
    }

    pub fn arguments(&self, operation: SystemOperation) -> Vec<Type> {
        match operation {
            SystemOperation::NowMillis => vec![],
            SystemOperation::JsonGet => vec![Type::String, Type::String],
            SystemOperation::HttpGet => vec![Type::String],
            SystemOperation::DbQuery => vec![Type::String, Type::String, Type::String],
            SystemOperation::ReadUtf8 | SystemOperation::StringUtf8Length => vec![Type::String],
            SystemOperation::PreflightNewUtf8 => {
                vec![Type::String, Type::List(self.strings.clone())]
            }
            SystemOperation::StringSplit => vec![Type::String, Type::String],
            SystemOperation::StringSlice => vec![Type::String, Type::Int, Type::Int],
        }
    }
    pub fn supports(&self, operation: SystemOperation) -> bool {
        !operation.requires_v12() || self.services.is_some()
    }
}

/// Every lookup/comparison is paid by the calling preparation/lowering meter.
/// The schema is already immutable and graph-validated; names alone never prove
/// a system shape. All fixed declarations and List<String> are checked here.
pub(crate) fn system_types<E: Clone>(
    schema: &Schema,
    mut charge: impl FnMut(usize) -> Result<(), E>,
    invalid: E,
    service_required: bool,
) -> Result<SystemTypes, E> {
    let mut ids = Vec::with_capacity(6);
    for name in [
        "IoError",
        "ReadText",
        "OutputError",
        "OutputPreflight",
        "OutputPlan",
        "AppResult",
    ] {
        let mut found = None;
        for index in 0..schema.declaration_count() {
            charge(1)?;
            let (id, declaration) = schema
                .declaration_at(index)
                .ok_or_else(|| invalid.clone())?;
            charge(declaration.name.len())?;
            charge(name.len())?;
            if declaration.name == name {
                if found.is_some() {
                    return Err(invalid.clone());
                }
                found = Some(id);
            }
        }
        ids.push(found.ok_or_else(|| invalid.clone())?);
    }
    charge(schema.list_type_count())?;
    charge(1)?;
    let strings = schema
        .list_type(RawListElement::String)
        .ok_or_else(|| invalid.clone())?;
    let raw = |index: usize| {
        schema
            .declaration(&ids[index])
            .map(|decl| decl.id)
            .map_err(|_| invalid.clone())
    };
    let io = raw(0)?;
    let output_error = raw(2)?;
    let output_plan = raw(4)?;
    let expected_variants: [&[(&str, &[RawType])]; 5] = [
        &[
            ("NotFound", &[RawType::String]),
            ("Denied", &[RawType::String]),
            ("InvalidPath", &[RawType::String]),
            ("UnsupportedPath", &[RawType::String]),
            ("NotRegularFile", &[RawType::String]),
            ("Changed", &[RawType::String]),
            ("InvalidUtf8", &[RawType::String, RawType::Int]),
            ("TooLarge", &[RawType::String]),
            ("IoFailure", &[RawType::String, RawType::Int]),
        ],
        &[("Ok", &[RawType::String]), ("Err", &[RawType::Named(io)])],
        &[
            ("ParentNotFound", &[RawType::String]),
            ("Denied", &[RawType::String]),
            ("InvalidPath", &[RawType::String]),
            ("UnsupportedPath", &[RawType::String]),
            ("NotDirectory", &[RawType::String]),
            ("AlreadyExists", &[RawType::String]),
            ("ProtectedPath", &[RawType::String]),
            ("Changed", &[RawType::String]),
            ("IoFailure", &[RawType::String, RawType::Int]),
        ],
        &[("Clear", &[]), ("Err", &[RawType::Named(output_error)])],
        &[
            ("None", &[]),
            (
                "NewUtf8",
                &[
                    RawType::String,
                    RawType::List(RawListElement::String),
                    RawType::List(RawListElement::String),
                ],
            ),
        ],
    ];
    for (index, expected) in expected_variants.iter().enumerate() {
        charge(1)?;
        let decl = schema
            .declaration(&ids[index])
            .map_err(|_| invalid.clone())?;
        let RawDeclKind::Enum(variants) = &decl.kind else {
            return Err(invalid.clone());
        };
        if variants.len() != expected.len() {
            return Err(invalid.clone());
        }
        for (actual, (name, payloads)) in variants.iter().zip(*expected) {
            charge(1)?;
            charge(actual.name.len())?;
            charge(payloads.len())?;
            if actual.name != *name || actual.payloads.as_slice() != *payloads {
                return Err(invalid.clone());
            }
        }
    }
    charge(1)?;
    let decl = schema.declaration(&ids[5]).map_err(|_| invalid.clone())?;
    let RawDeclKind::Struct(fields) = &decl.kind else {
        return Err(invalid.clone());
    };
    let expected = [
        ("exit_code", RawType::Int),
        ("stdout", RawType::String),
        ("stderr", RawType::String),
        ("output", RawType::Named(output_plan)),
    ];
    if fields.len() != expected.len() {
        return Err(invalid.clone());
    }
    for (field, (name, ty)) in fields.iter().zip(expected) {
        charge(field.name.len())?;
        charge(1)?;
        if field.name != name || field.ty != ty {
            return Err(invalid.clone());
        }
    }
    charge(4)?;
    Ok(SystemTypes {
        read_text: ids[1].clone(),
        output_preflight: ids[3].clone(),
        app_result: ids[5].clone(),
        strings,
        services: if service_required {
            service_types(schema, &mut charge, invalid)?
        } else {
            None
        },
    })
}

fn service_types<E: Clone>(
    schema: &Schema,
    charge: &mut impl FnMut(usize) -> Result<(), E>,
    invalid: E,
) -> Result<Option<ServiceTypes>, E> {
    let names = [
        "SysServiceError",
        "SysTimeResult",
        "SysJsonResult",
        "SysHttpResponse",
        "SysHttpResult",
        "SysDbResult",
    ];
    let mut ids = Vec::with_capacity(names.len());
    for name in names {
        let mut found = None;
        for index in 0..schema.declaration_count() {
            charge(1)?;
            let (id, declaration) = schema
                .declaration_at(index)
                .ok_or_else(|| invalid.clone())?;
            charge(declaration.name.len() + name.len())?;
            if declaration.name == name {
                found = Some(id);
                break;
            }
        }
        ids.push(found);
    }
    if ids.iter().all(Option::is_none) {
        return Ok(None);
    }
    let ids = ids
        .into_iter()
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| invalid.clone())?;
    let raw = |index: usize| {
        schema
            .declaration(&ids[index])
            .map(|declaration| RawType::Named(declaration.id))
            .map_err(|_| invalid.clone())
    };
    let error = raw(0)?;
    let response = raw(3)?;
    let structures = [
        (
            0,
            vec![("code", RawType::String), ("message", RawType::String)],
        ),
        (
            3,
            vec![
                ("status", RawType::Int),
                ("headers_json", RawType::String),
                ("body", RawType::String),
            ],
        ),
    ];
    for (index, expected) in structures {
        let declaration = schema
            .declaration(&ids[index])
            .map_err(|_| invalid.clone())?;
        let RawDeclKind::Struct(fields) = &declaration.kind else {
            return Err(invalid.clone());
        };
        if fields.len() != expected.len() {
            return Err(invalid.clone());
        }
        for (field, (name, ty)) in fields.iter().zip(expected) {
            charge(name.len() + 1)?;
            if field.name != name || field.ty != ty {
                return Err(invalid.clone());
            }
        }
    }
    let enumerations = [
        (1, vec![("Ok", vec![RawType::Int]), ("Err", vec![error])]),
        (
            2,
            vec![
                ("Found", vec![RawType::String]),
                ("Missing", vec![]),
                ("Err", vec![error]),
            ],
        ),
        (4, vec![("Ok", vec![response]), ("Err", vec![error])]),
        (
            5,
            vec![("Rows", vec![RawType::String]), ("Err", vec![error])],
        ),
    ];
    for (index, expected) in enumerations {
        let declaration = schema
            .declaration(&ids[index])
            .map_err(|_| invalid.clone())?;
        let RawDeclKind::Enum(variants) = &declaration.kind else {
            return Err(invalid.clone());
        };
        if variants.len() != expected.len() {
            return Err(invalid.clone());
        }
        for (variant, (name, payloads)) in variants.iter().zip(expected) {
            charge(name.len() + payloads.len() + 1)?;
            if variant.name != name || variant.payloads != payloads {
                return Err(invalid.clone());
            }
        }
    }
    Ok(Some(ServiceTypes {
        time: ids[1].clone(),
        json: ids[2].clone(),
        http: ids[4].clone(),
        database: ids[5].clone(),
    }))
}

/// Complete raw type metadata, checked only by explicit preparation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionSignature {
    pub parameter_types: Vec<Type>,
    pub return_type: Type,
    pub local_types: Vec<Type>,
}

impl FunctionSignature {
    pub fn new(parameter_types: Vec<Type>, return_type: Type, local_types: Vec<Type>) -> Self {
        Self {
            parameter_types,
            return_type,
            local_types,
        }
    }
}

/// One versioned, self-contained raw CPU program. Metadata is not a proof.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BytecodeProgram {
    /// Version consumed by the VM before it executes an instruction.
    pub version: u16,
    /// Function invoked when the VM starts execution.
    pub entry: FunctionId,
    /// Function table addressed by [`FunctionId`].
    pub functions: Vec<BytecodeFunction>,
    profile: BytecodeProfile,
    schema: Option<Schema>,
    signatures: Option<Vec<FunctionSignature>>,
    /// Shared v17: compile-time built read-only constant tables (`.rodata_tbl`).
    rodata_tables: Vec<RodataTable>,
}

impl BytecodeProgram {
    /// Creates a program using the current bytecode version.
    pub fn new(entry: FunctionId, functions: Vec<BytecodeFunction>) -> Self {
        Self::with_version(BYTECODE_VERSION, entry, functions)
    }

    /// Creates a program with an explicit version for loaders and compatibility tests.
    pub fn with_version(version: u16, entry: FunctionId, functions: Vec<BytecodeFunction>) -> Self {
        Self {
            version,
            entry,
            functions,
            profile: BytecodeProfile::Legacy,
            schema: None,
            signatures: None,
            rodata_tables: Vec::new(),
        }
    }

    /// Creates raw metadata, including malformed combinations for loaders and
    /// rejection tests. This constructor performs no preparation.
    pub fn with_metadata(
        version: u16,
        entry: FunctionId,
        functions: Vec<BytecodeFunction>,
        profile: BytecodeProfile,
        schema: Option<Schema>,
        signatures: Option<Vec<FunctionSignature>>,
    ) -> Self {
        Self {
            version,
            entry,
            functions,
            profile,
            schema,
            signatures,
            rodata_tables: Vec::new(),
        }
    }

    /// Attaches `.rodata_tbl` immutable constant tables (`.lybc v17`).
    pub fn with_rodata_tables(mut self, rodata_tables: Vec<RodataTable>) -> Self {
        self.rodata_tables = rodata_tables;
        self
    }

    /// Returns the `.rodata_tbl` immutable constant tables.
    pub fn rodata_tables(&self) -> &[RodataTable] {
        &self.rodata_tables
    }

    /// Returns true if this program requires `.lybc v17` features
    /// (`.rodata_tbl`, `Type::BytesView`, or v17 opcodes `102..=105`).
    pub fn requires_v17(&self) -> bool {
        if !self.rodata_tables.is_empty() {
            return true;
        }
        if let Some(sigs) = &self.signatures {
            if sigs.iter().any(|sig| {
                sig.parameter_types.contains(&Type::BytesView)
                    || sig.local_types.contains(&Type::BytesView)
                    || sig.return_type == Type::BytesView
            }) {
                return true;
            }
        }
        self.functions
            .iter()
            .any(|f| f.instructions.iter().any(Instruction::requires_v17))
    }

    pub fn typed(
        entry: FunctionId,
        functions: Vec<BytecodeFunction>,
        schema: Option<Schema>,
        signatures: Vec<FunctionSignature>,
    ) -> Self {
        Self::with_metadata(
            BYTECODE_VERSION,
            entry,
            functions,
            BytecodeProfile::Typed,
            schema,
            Some(signatures),
        )
    }

    pub fn profile(&self) -> BytecodeProfile {
        self.profile
    }

    pub fn schema(&self) -> Option<&Schema> {
        self.schema.as_ref()
    }

    pub fn signatures(&self) -> Option<&[FunctionSignature]> {
        self.signatures.as_deref()
    }

    /// Looks up one function without treating an invalid ID as a panic.
    pub fn function(&self, id: FunctionId) -> Option<&BytecodeFunction> {
        self.functions.get(id.index())
    }

    /// Finds a function by its source-level name (first match wins).
    pub fn by_name(&self, name: &str) -> Option<FunctionId> {
        self.functions
            .iter()
            .position(|function| function.name == name)
            .and_then(|index| u32::try_from(index).ok())
            .map(FunctionId::new)
    }

    /// Checks structural properties without deciding runtime stack behavior.
    ///
    /// Validation deliberately keeps programs as data even when invalid. The VM
    /// repeats essential checks at runtime so untrusted or deserialized input
    /// still receives a stable `LYI5xxx` diagnostic instead of a process panic.
    pub fn validate(&self) -> Result<(), BytecodeValidationError> {
        if self.version != BYTECODE_VERSION {
            return Err(BytecodeValidationError::UnsupportedVersion {
                found: self.version,
            });
        }
        let Some(entry_function) = self.function(self.entry) else {
            return Err(BytecodeValidationError::InvalidEntry { entry: self.entry });
        };
        let expected_arity = usize::from(self.profile == BytecodeProfile::Application);
        if entry_function.arity != expected_arity {
            return Err(BytecodeValidationError::InvalidEntryArity {
                entry: self.entry,
                found: entry_function.arity,
            });
        }

        for (function_index, function) in self.functions.iter().enumerate() {
            for (instruction_index, instruction) in function.instructions.iter().enumerate() {
                let owner = FunctionId::new(function_index as u32);
                match instruction {
                    Instruction::LoadParam { index, .. } if *index >= function.arity => {
                        return Err(BytecodeValidationError::InvalidParameterIndex {
                            function: owner,
                            instruction: instruction_index,
                            index: *index,
                            arity: function.arity,
                        });
                    }
                    Instruction::StoreLocal { index, .. }
                    | Instruction::LoadLocal { index, .. }
                        if *index >= function.local_count =>
                    {
                        return Err(BytecodeValidationError::InvalidLocalIndex {
                            function: owner,
                            instruction: instruction_index,
                            index: *index,
                            local_count: function.local_count,
                        });
                    }
                    // Since the shared v9 evolution, branch targets may sit at
                    // or below the current instruction so structured loops can
                    // re-run their condition; only the function bounds count.
                    Instruction::JumpIfFalse { target, .. } | Instruction::Jump { target, .. }
                        if *target >= function.instructions.len() =>
                    {
                        return Err(BytecodeValidationError::InvalidBranchTarget {
                            function: owner,
                            instruction: instruction_index,
                            target: *target,
                            instruction_count: function.instructions.len(),
                        });
                    }
                    Instruction::Call { target, argc, .. } => {
                        let Some(target_function) = self.function(*target) else {
                            return Err(BytecodeValidationError::InvalidCallTarget {
                                function: owner,
                                instruction: instruction_index,
                                target: *target,
                            });
                        };
                        if target_function.arity != *argc {
                            return Err(BytecodeValidationError::InvalidCallArity {
                                function: owner,
                                instruction: instruction_index,
                                target: *target,
                                expected: target_function.arity,
                                found: *argc,
                            });
                        }
                    }
                    Instruction::ConstString { .. }
                    | Instruction::ConstBool { .. }
                    | Instruction::ConstInt { .. }
                    | Instruction::ConstFloat { .. }
                    | Instruction::FloatNeg { .. }
                    | Instruction::FloatMultiply { .. }
                    | Instruction::FloatDivide { .. }
                    | Instruction::FloatAdd { .. }
                    | Instruction::FloatSubtract { .. }
                    | Instruction::FloatLess { .. }
                    | Instruction::FloatLessOrEqual { .. }
                    | Instruction::FloatGreater { .. }
                    | Instruction::FloatGreaterOrEqual { .. }
                    | Instruction::FloatEqual { .. }
                    | Instruction::FloatNotEqual { .. }
                    | Instruction::FloatFromString { .. }
                    | Instruction::FloatToString { .. }
                    | Instruction::IntToFloat { .. }
                    | Instruction::FloatToInt { .. }
                    | Instruction::StringIsEmpty { .. }
                    | Instruction::PathIsAbsolute { .. }
                    | Instruction::StringConcat { .. }
                    | Instruction::StringContains { .. }
                    | Instruction::IntNeg { .. }
                    | Instruction::IntMultiply { .. }
                    | Instruction::IntDivide { .. }
                    | Instruction::IntAdd { .. }
                    | Instruction::IntSubtract { .. }
                    | Instruction::IntBitAnd { .. }
                    | Instruction::IntBitOr { .. }
                    | Instruction::IntBitXor { .. }
                    | Instruction::IntShiftLeft { .. }
                    | Instruction::IntShiftRight { .. }
                    | Instruction::CryptoSha256 { .. }
                    | Instruction::CryptoHmacSha256 { .. }
                    | Instruction::CryptoConstantTimeEq { .. }
                    | Instruction::StringSliceChars { .. }
                    | Instruction::StringIndexOf { .. }
                    | Instruction::CodecBase64UrlEncode { .. }
                    | Instruction::CodecBase64UrlDecode { .. }
                    | Instruction::CodecHexToBase64Url { .. }
                    | Instruction::StringToLowerAscii { .. }
                    | Instruction::StringToUpperAscii { .. }
                    | Instruction::StringTrimAscii { .. }
                    | Instruction::PatternExecNative { .. }
                    | Instruction::JsonQueryNative { .. }
                    | Instruction::NetInspectNative { .. }
                    | Instruction::LoadViewU8 { .. }
                    | Instruction::LoadRodataU32 { .. }
                    | Instruction::ViewLen { .. }
                    | Instruction::ScanRodataAc { .. }
                    | Instruction::IntLess { .. }
                    | Instruction::IntLessOrEqual { .. }
                    | Instruction::IntGreater { .. }
                    | Instruction::IntGreaterOrEqual { .. }
                    | Instruction::IntEqual { .. }
                    | Instruction::IntNotEqual { .. }
                    | Instruction::OptionSomeInt { .. }
                    | Instruction::OptionNoneInt { .. }
                    | Instruction::OptionUnwrapOrInt { .. }
                    | Instruction::OptionIsSomeInt { .. }
                    | Instruction::ResultOkInt { .. }
                    | Instruction::ResultErrInt { .. }
                    | Instruction::ResultUnwrapOrInt { .. }
                    | Instruction::ResultIsOkInt { .. }
                    | Instruction::ResultErrorOrInt { .. }
                    | Instruction::IntCheckedDivide { .. }
                    | Instruction::TryOptionInt { .. }
                    | Instruction::TryResultInt { .. }
                    | Instruction::StringLength { .. }
                    | Instruction::StringCharAt { .. }
                    | Instruction::StringFromChar { .. }
                    | Instruction::StringWithCharAt { .. }
                    | Instruction::IntFromString { .. }
                    | Instruction::StringEquals { .. }
                    | Instruction::IntToString { .. }
                    | Instruction::InputLine { .. }
                    | Instruction::LoadParam { .. }
                    | Instruction::StoreLocal { .. }
                    | Instruction::LoadLocal { .. }
                    | Instruction::JumpIfFalse { .. }
                    | Instruction::Jump { .. }
                    | Instruction::Print { .. }
                    | Instruction::Println { .. }
                    | Instruction::Assert { .. }
                    | Instruction::Pop { .. }
                    | Instruction::Return { .. }
                    | Instruction::ReturnValue { .. }
                    // Typed metadata and operand proofs are the preparation
                    // boundary; these operations add no branch or call index.
                    | Instruction::ConstructStruct { .. }
                    | Instruction::ConstructEnum { .. }
                    | Instruction::ReadField { .. }
                    | Instruction::TestVariant { .. }
                    | Instruction::DecomposeVariant { .. }
                    | Instruction::ListNew { .. }
                    | Instruction::ListLength { .. }
                    | Instruction::ListGet { .. }
                    | Instruction::ListAppend { .. }
                    | Instruction::MakeClosure { .. }
                    | Instruction::CallIndirect { .. }
                    | Instruction::ListFindKey { .. }
                    | Instruction::ListSet { .. }
                    | Instruction::ListRemove { .. }
                    | Instruction::SystemCall { .. } => {}
                }
            }
        }

        Ok(())
    }
}

/// A legacy representability error, not a typed preparation result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LegacyProgramError {
    UnsupportedVersion {
        found: u16,
    },
    UnsupportedProfile {
        found: BytecodeProfile,
    },
    SchemaPresent,
    SignaturesPresent,
    FunctionIndexOverflow,
    UnsupportedInstruction {
        function: FunctionId,
        instruction: usize,
    },
}

impl fmt::Display for LegacyProgramError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { found } => write!(
                f,
                "unsupported legacy bytecode version {found}; expected {BYTECODE_VERSION}"
            ),
            Self::UnsupportedProfile { found } => {
                write!(f, "legacy entry does not accept profile {found:?}")
            }
            Self::SchemaPresent => f.write_str("legacy entry cannot preserve schema metadata"),
            Self::SignaturesPresent => {
                f.write_str("legacy entry cannot preserve signature metadata")
            }
            Self::FunctionIndexOverflow => {
                f.write_str("legacy function index is not representable")
            }
            Self::UnsupportedInstruction {
                function,
                instruction,
            } => write!(
                f,
                "legacy entry does not support instruction {instruction} in function {function}"
            ),
        }
    }
}

impl std::error::Error for LegacyProgramError {}

/// The common VM/writer gate. This only proves legacy representability;
/// it does not validate stacks, initialization, or typed metadata. Its scan
/// is outside PreparationLimits and the old VM instruction counter.
pub fn check_legacy_program(program: &BytecodeProgram) -> Result<(), LegacyProgramError> {
    if program.version != BYTECODE_VERSION {
        return Err(LegacyProgramError::UnsupportedVersion {
            found: program.version,
        });
    }
    if program.profile != BytecodeProfile::Legacy {
        return Err(LegacyProgramError::UnsupportedProfile {
            found: program.profile,
        });
    }
    if program.schema.is_some() {
        return Err(LegacyProgramError::SchemaPresent);
    }
    if program.signatures.is_some() {
        return Err(LegacyProgramError::SignaturesPresent);
    }
    for (index, function) in program.functions.iter().enumerate() {
        let function_id = FunctionId::new(
            u32::try_from(index).map_err(|_| LegacyProgramError::FunctionIndexOverflow)?,
        );
        for (instruction_index, instruction) in function.instructions.iter().enumerate() {
            if !is_legacy_instruction(instruction) {
                return Err(LegacyProgramError::UnsupportedInstruction {
                    function: function_id,
                    instruction: instruction_index,
                });
            }
        }
    }
    Ok(())
}

// Exhaustive rather than a wildcard: any future variant requires an explicit
// compatibility decision before this crate compiles.
fn is_legacy_instruction(instruction: &Instruction) -> bool {
    match instruction {
        Instruction::ConstFloat { .. }
        | Instruction::FloatNeg { .. }
        | Instruction::FloatMultiply { .. }
        | Instruction::FloatDivide { .. }
        | Instruction::FloatAdd { .. }
        | Instruction::FloatSubtract { .. }
        | Instruction::FloatLess { .. }
        | Instruction::FloatLessOrEqual { .. }
        | Instruction::FloatGreater { .. }
        | Instruction::FloatGreaterOrEqual { .. }
        | Instruction::FloatEqual { .. }
        | Instruction::FloatNotEqual { .. }
        | Instruction::FloatFromString { .. }
        | Instruction::FloatToString { .. }
        | Instruction::IntToFloat { .. }
        | Instruction::FloatToInt { .. }
        | Instruction::ConstString { .. }
        | Instruction::ConstBool { .. }
        | Instruction::ConstInt { .. }
        | Instruction::StringIsEmpty { .. }
        | Instruction::PathIsAbsolute { .. }
        | Instruction::StringConcat { .. }
        | Instruction::StringContains { .. }
        | Instruction::IntNeg { .. }
        | Instruction::IntMultiply { .. }
        | Instruction::IntDivide { .. }
        | Instruction::IntAdd { .. }
        | Instruction::IntSubtract { .. }
        | Instruction::IntLess { .. }
        | Instruction::IntLessOrEqual { .. }
        | Instruction::IntGreater { .. }
        | Instruction::IntGreaterOrEqual { .. }
        | Instruction::IntEqual { .. }
        | Instruction::IntNotEqual { .. }
        | Instruction::OptionSomeInt { .. }
        | Instruction::OptionNoneInt { .. }
        | Instruction::OptionUnwrapOrInt { .. }
        | Instruction::OptionIsSomeInt { .. }
        | Instruction::ResultOkInt { .. }
        | Instruction::ResultErrInt { .. }
        | Instruction::ResultUnwrapOrInt { .. }
        | Instruction::ResultIsOkInt { .. }
        | Instruction::ResultErrorOrInt { .. }
        | Instruction::IntCheckedDivide { .. }
        | Instruction::TryOptionInt { .. }
        | Instruction::TryResultInt { .. }
        | Instruction::StringLength { .. }
        | Instruction::StringCharAt { .. }
        | Instruction::StringFromChar { .. }
        | Instruction::StringWithCharAt { .. }
        | Instruction::IntFromString { .. }
        | Instruction::StringEquals { .. }
        | Instruction::IntToString { .. }
        | Instruction::InputLine { .. }
        | Instruction::LoadParam { .. }
        | Instruction::StoreLocal { .. }
        | Instruction::LoadLocal { .. }
        | Instruction::JumpIfFalse { .. }
        | Instruction::Jump { .. }
        | Instruction::Call { .. }
        | Instruction::Print { .. }
        | Instruction::Println { .. }
        | Instruction::Assert { .. }
        | Instruction::Pop { .. }
        | Instruction::Return { .. }
        | Instruction::ReturnValue { .. } => true,
        Instruction::ConstructStruct { .. }
        | Instruction::ConstructEnum { .. }
        | Instruction::ReadField { .. }
        | Instruction::TestVariant { .. }
        | Instruction::DecomposeVariant { .. }
        | Instruction::ListNew { .. }
        | Instruction::ListLength { .. }
        | Instruction::ListGet { .. }
        | Instruction::ListAppend { .. }
        | Instruction::MakeClosure { .. }
        | Instruction::CallIndirect { .. }
        | Instruction::ListFindKey { .. }
        | Instruction::ListSet { .. }
        | Instruction::ListRemove { .. }
        | Instruction::IntBitAnd { .. }
        | Instruction::IntBitOr { .. }
        | Instruction::IntBitXor { .. }
        | Instruction::IntShiftLeft { .. }
        | Instruction::IntShiftRight { .. }
        | Instruction::CryptoSha256 { .. }
        | Instruction::CryptoHmacSha256 { .. }
        | Instruction::CryptoConstantTimeEq { .. }
        | Instruction::StringSliceChars { .. }
        | Instruction::StringIndexOf { .. }
        | Instruction::CodecBase64UrlEncode { .. }
        | Instruction::CodecBase64UrlDecode { .. }
        | Instruction::CodecHexToBase64Url { .. }
        | Instruction::StringToLowerAscii { .. }
        | Instruction::StringToUpperAscii { .. }
        | Instruction::StringTrimAscii { .. }
        | Instruction::PatternExecNative { .. }
        | Instruction::JsonQueryNative { .. }
        | Instruction::NetInspectNative { .. }
        | Instruction::LoadViewU8 { .. }
        | Instruction::LoadRodataU32 { .. }
        | Instruction::ViewLen { .. }
        | Instruction::ScanRodataAc { .. }
        | Instruction::SystemCall { .. } => false,
    }
}

/// One CPU VM instruction. Every variant carries its originating source span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Instruction {
    ListFindKey {
        ty: ListTypeId,
        field: usize,
        span: Span,
    },
    MakeClosure {
        ty: SchemaTypeId,
        target: FunctionId,
        capture_count: usize,
        span: Span,
    },
    CallIndirect {
        ty: SchemaTypeId,
        argc: usize,
        span: Span,
    },
    ListSet {
        ty: ListTypeId,
        span: Span,
    },
    ListRemove {
        ty: ListTypeId,
        span: Span,
    },
    /// Bitwise signed 64-bit AND (`&`).
    IntBitAnd {
        span: Span,
    },
    /// Bitwise signed 64-bit OR (`|`).
    IntBitOr {
        span: Span,
    },
    /// Bitwise signed 64-bit XOR (`^`).
    IntBitXor {
        span: Span,
    },
    /// Checked signed 64-bit shift left (`<<`, shift count in `0..64`).
    IntShiftLeft {
        span: Span,
    },
    /// Checked signed 64-bit arithmetic shift right (`>>`, shift count in `0..64`).
    IntShiftRight {
        span: Span,
    },
    /// Checked FIPS 180-4 SHA-256 hex digest over a UTF-8 string.
    CryptoSha256 {
        span: Span,
    },
    /// Checked RFC 2104 HMAC-SHA256 hex digest over `(key, message)` UTF-8 strings.
    CryptoHmacSha256 {
        span: Span,
    },
    /// Checked constant-time UTF-8 string equality.
    CryptoConstantTimeEq {
        span: Span,
    },
    /// Shared v15: checked clamped character slice `string_slice_chars(s, start, end) -> String`.
    StringSliceChars {
        span: Span,
    },
    /// Shared v15: checked substring char index `string_index_of(haystack, needle, from) -> Int`.
    StringIndexOf {
        span: Span,
    },
    /// Shared v15: unpadded RFC 4648 Base64URL encode `codec_base64url_encode(s) -> String`.
    CodecBase64UrlEncode {
        span: Span,
    },
    /// Shared v15: RFC 4648 Base64URL decode `codec_base64url_decode(s) -> String` (`+<utf8>` / `-<err>`).
    CodecBase64UrlDecode {
        span: Span,
    },
    /// Shared v15: even-length hex to unpadded Base64URL `codec_hex_to_base64url(hex) -> String`.
    CodecHexToBase64Url {
        span: Span,
    },
    /// Shared v16: checked ASCII lowercase `string_to_lower_ascii(s) -> String`.
    StringToLowerAscii {
        span: Span,
    },
    /// Shared v16: checked ASCII uppercase `string_to_upper_ascii(s) -> String`.
    StringToUpperAscii {
        span: Span,
    },
    /// Shared v16: checked ASCII trim `string_trim_ascii(s) -> String`.
    StringTrimAscii {
        span: Span,
    },
    /// Shared v16: cached Thompson NFA regex engine `pattern_exec_native(regex, text, mode) -> String`.
    PatternExecNative {
        span: Span,
    },
    /// Shared v16: strict RFC 8259 duplicate-key-rejecting JSON query `json_query_native(src, path, max_depth, max_nodes) -> String`.
    JsonQueryNative {
        span: Span,
    },
    /// Shared v16: strict URL & SSRF egress classifier `net_inspect_native(input, mode) -> String`.
    NetInspectNative {
        span: Span,
    },
    /// Shared v17 (opcode 102): bounds-checked read of unsigned byte (`0..=255`) from `BytesView | String`.
    LoadViewU8 {
        span: Span,
    },
    /// Shared v17 (opcode 103): bounds-checked read of LE `u32` from `.rodata_tbl[table_id]`.
    LoadRodataU32 {
        table_id: u32,
        span: Span,
    },
    /// Shared v17 (opcode 104): byte length of `BytesView | String` (`-> Int`).
    ViewLen {
        span: Span,
    },
    /// Shared v17 (opcode 105): linear-time Byte-Class DFA scan against `.rodata_tbl[table_id]` (`AcDfaV1`) (`-> Bool`).
    ScanRodataAc {
        table_id: u32,
        span: Span,
    },
    ConstFloat {
        value: lyi_hir::FiniteFloat,
        span: Span,
    },
    FloatNeg {
        span: Span,
    },
    FloatMultiply {
        span: Span,
    },
    FloatDivide {
        span: Span,
    },
    FloatAdd {
        span: Span,
    },
    FloatSubtract {
        span: Span,
    },
    FloatLess {
        span: Span,
    },
    FloatLessOrEqual {
        span: Span,
    },
    FloatGreater {
        span: Span,
    },
    FloatGreaterOrEqual {
        span: Span,
    },
    FloatEqual {
        span: Span,
    },
    FloatNotEqual {
        span: Span,
    },
    FloatFromString {
        span: Span,
    },
    FloatToString {
        span: Span,
    },
    IntToFloat {
        span: Span,
    },
    FloatToInt {
        span: Span,
    },
    /// In-memory immutable List operations; no artifact opcodes are assigned.
    ListNew {
        ty: ListTypeId,
        span: Span,
    },
    ListLength {
        ty: ListTypeId,
        span: Span,
    },
    ListGet {
        ty: ListTypeId,
        span: Span,
    },
    ListAppend {
        ty: ListTypeId,
        span: Span,
    },
    /// A fixed application service, accepted only in the Application profile.
    SystemCall {
        operation: SystemOperation,
        result_type: Type,
        span: Span,
    },
    /// Pushes an owned UTF-8 string onto the current function's value stack.
    ConstString {
        value: String,
        span: Span,
    },
    /// Pushes a boolean onto the current function's value stack.
    ConstBool {
        value: bool,
        span: Span,
    },
    /// Pushes one signed 64-bit integer onto the current function's value stack.
    ///
    /// The artifact encoder assigns this append-only instruction opcode 20
    /// and writes `value` as eight little-endian bytes.
    ConstInt {
        value: i64,
        span: Span,
    },
    /// Replaces the top String with whether it is empty via the standard library.
    StringIsEmpty {
        span: Span,
    },
    /// Replaces the top String with whether it is absolute via the standard library.
    PathIsAbsolute {
        span: Span,
    },
    /// Replaces two current-frame Strings with their deterministic concatenation.
    ///
    /// The right argument is at the top of the operand stack and the left
    /// argument is immediately below it, matching source argument order.
    StringConcat {
        span: Span,
    },
    /// Replaces two current-frame Strings with whether the left contains the
    /// right through the dependency-free standard library.
    StringContains {
        span: Span,
    },
    /// Replaces the current-frame Int with its checked additive inverse.
    IntNeg {
        span: Span,
    },
    /// Replaces two current-frame Ints with their checked product.
    IntMultiply {
        span: Span,
    },
    /// Replaces two current-frame Ints with their checked quotient.
    IntDivide {
        span: Span,
    },
    /// Replaces two current-frame Ints with their checked sum.
    IntAdd {
        span: Span,
    },
    /// Replaces two current-frame Ints with their checked difference.
    IntSubtract {
        span: Span,
    },
    /// Replaces two current-frame Ints with whether the left is less than the right.
    IntLess {
        span: Span,
    },
    /// Replaces two current-frame Ints with whether the left is at most the right.
    IntLessOrEqual {
        span: Span,
    },
    /// Replaces two current-frame Ints with whether the left is greater than the right.
    IntGreater {
        span: Span,
    },
    /// Replaces two current-frame Ints with whether the left is at least the right.
    IntGreaterOrEqual {
        span: Span,
    },
    /// Replaces two current-frame Ints with whether the left equals the right.
    IntEqual {
        span: Span,
    },
    /// Replaces two current-frame Ints with whether the left differs from the right.
    IntNotEqual {
        span: Span,
    },
    /// Consumes an Int and wraps it as `OptionInt::Some`.
    OptionSomeInt {
        span: Span,
    },
    /// Pushes the fixed empty `OptionInt` value.
    OptionNoneInt {
        span: Span,
    },
    /// Consumes `OptionInt` then an Int fallback and yields an Int.
    OptionUnwrapOrInt {
        span: Span,
    },
    /// Consumes `OptionInt` and yields whether it contains an Int.
    OptionIsSomeInt {
        span: Span,
    },
    /// Consumes an Int and wraps it as `ResultInt::Ok`.
    ResultOkInt {
        span: Span,
    },
    /// Consumes a String and builds `ResultInt::Err` with this instruction's
    /// span retained as the original error construction provenance.
    ResultErrInt {
        span: Span,
    },
    /// Consumes `ResultInt` then an Int fallback and yields an Int.
    ResultUnwrapOrInt {
        span: Span,
    },
    /// Consumes `ResultInt` and yields whether it is `Ok`.
    ResultIsOkInt {
        span: Span,
    },
    /// Consumes `ResultInt` then a String fallback and yields a String error
    /// message or the fallback when the result is `Ok`.
    ResultErrorOrInt {
        span: Span,
    },
    /// Consumes two Ints and returns `ResultInt` rather than raising for a
    /// zero divisor or signed division overflow.
    IntCheckedDivide {
        span: Span,
    },
    /// Propagates `OptionInt::None` unchanged by returning from the current
    /// frame; a `Some` value instead leaves its inner Int on the stack.
    TryOptionInt {
        span: Span,
    },
    /// Propagates `ResultInt::Err` unchanged (including its original error
    /// provenance) by returning from the current frame; `Ok` leaves its Int.
    TryResultInt {
        span: Span,
    },
    /// Replaces the top String with its Unicode character count.
    StringLength {
        span: Span,
    },
    /// Consumes a String then an Int character index and yields the Unicode
    /// scalar value at that zero-based position as an Int.
    StringCharAt {
        span: Span,
    },
    /// Consumes an Int Unicode scalar value and yields a one-character String.
    StringFromChar {
        span: Span,
    },
    /// Consumes a String, an Int character index, and an Int replacement
    /// scalar value; yields the string with that one character replaced.
    StringWithCharAt {
        span: Span,
    },
    /// Consumes a String and yields `ResultInt`: strict signed decimal parse.
    IntFromString {
        span: Span,
    },
    /// Consumes two Strings and yields whether they are exactly equal.
    StringEquals {
        span: Span,
    },
    /// Consumes an Int and yields its plain decimal rendering as a String.
    IntToString {
        span: Span,
    },
    /// Consumes nothing and pushes one line read from process stdin with the
    /// trailing newline removed; EOF pushes the empty string.
    InputLine {
        span: Span,
    },
    /// Reads one positional argument owned by the current call frame.
    LoadParam {
        index: usize,
        span: Span,
    },
    /// Consumes a value and initializes (or re-stores) one slot in the current
    /// call frame. The frame owns the slot rather than the shared operand stack.
    StoreLocal {
        index: usize,
        span: Span,
    },
    /// Clones one initialized immutable slot from the current call frame onto
    /// its operand stack.
    LoadLocal {
        index: usize,
        span: Span,
    },
    /// Consumes a Bool and continues at `target` when that condition is false.
    ///
    /// Targets are instruction indices in the current function. Since the
    /// shared v9 evolution the target may be backward, which is how structured
    /// `while` lowering forms its re-evaluation jump; the target must still
    /// stay inside the function.
    JumpIfFalse {
        target: usize,
        span: Span,
    },
    /// Continues at an in-function instruction index, forward or backward.
    /// Structured `if` lowering skips an else block with a forward jump and
    /// structured `while` lowering re-runs its condition with a backward one.
    Jump {
        target: usize,
        span: Span,
    },
    /// Consumes positional arguments and enters one bytecode function call frame.
    Call {
        target: FunctionId,
        argc: usize,
        span: Span,
    },
    /// Pops a value and appends its display form to collected stdout.
    Print {
        span: Span,
    },
    /// Pops a value and appends its display form plus a newline to stdout.
    Println {
        span: Span,
    },
    /// Pops a boolean and stops execution if its value is false.
    Assert {
        span: Span,
    },
    /// Pops and discards one value from the current frame's stack segment.
    Pop {
        span: Span,
    },
    /// Leaves the current frame without returning a value.
    Return {
        span: Span,
    },
    /// Leaves the current frame and returns its top local value to the caller.
    ReturnValue {
        span: Span,
    },
    /// Builds one same-schema struct from fields in declaration order.
    /// This Typed instruction has no legacy artifact opcode.
    ConstructStruct {
        ty: SchemaTypeId,
        span: Span,
    },
    /// Builds one same-schema enum variant from positional payloads.
    ConstructEnum {
        ty: SchemaTypeId,
        variant: usize,
        span: Span,
    },
    /// Consumes a struct and yields its field at the declared position.
    ReadField {
        ty: SchemaTypeId,
        index: usize,
        span: Span,
    },
    /// Consumes an enum and yields a Bool that preparation may refine.
    TestVariant {
        ty: SchemaTypeId,
        variant: usize,
        span: Span,
    },
    /// Consumes a proven enum variant and yields its positional payloads.
    DecomposeVariant {
        ty: SchemaTypeId,
        variant: usize,
        span: Span,
    },
}

impl Instruction {
    pub const fn requires_v17(&self) -> bool {
        matches!(
            self,
            Self::LoadViewU8 { .. }
                | Self::LoadRodataU32 { .. }
                | Self::ViewLen { .. }
                | Self::ScanRodataAc { .. }
        )
    }
    pub const fn requires_v16(&self) -> bool {
        matches!(
            self,
            Self::StringToLowerAscii { .. }
                | Self::StringToUpperAscii { .. }
                | Self::StringTrimAscii { .. }
                | Self::PatternExecNative { .. }
                | Self::JsonQueryNative { .. }
                | Self::NetInspectNative { .. }
        )
    }
    pub const fn requires_v15(&self) -> bool {
        matches!(
            self,
            Self::StringSliceChars { .. }
                | Self::StringIndexOf { .. }
                | Self::CodecBase64UrlEncode { .. }
                | Self::CodecBase64UrlDecode { .. }
                | Self::CodecHexToBase64Url { .. }
        )
    }
    pub const fn requires_v14(&self) -> bool {
        matches!(
            self,
            Self::IntBitAnd { .. }
                | Self::IntBitOr { .. }
                | Self::IntBitXor { .. }
                | Self::IntShiftLeft { .. }
                | Self::IntShiftRight { .. }
                | Self::CryptoSha256 { .. }
                | Self::CryptoHmacSha256 { .. }
                | Self::CryptoConstantTimeEq { .. }
        )
    }
    pub const fn requires_v13(&self) -> bool {
        matches!(
            self,
            Self::ListFindKey { .. }
                | Self::MakeClosure { .. }
                | Self::CallIndirect { .. }
                | Self::ListSet { .. }
                | Self::ListRemove { .. }
        )
    }
    pub const fn requires_v12(&self) -> bool {
        if let Self::SystemCall { operation, .. } = self {
            return operation.requires_v12();
        }
        matches!(
            self,
            Self::ConstFloat { .. }
                | Self::FloatNeg { .. }
                | Self::FloatMultiply { .. }
                | Self::FloatDivide { .. }
                | Self::FloatAdd { .. }
                | Self::FloatSubtract { .. }
                | Self::FloatLess { .. }
                | Self::FloatLessOrEqual { .. }
                | Self::FloatGreater { .. }
                | Self::FloatGreaterOrEqual { .. }
                | Self::FloatEqual { .. }
                | Self::FloatNotEqual { .. }
                | Self::FloatFromString { .. }
                | Self::FloatToString { .. }
                | Self::IntToFloat { .. }
                | Self::FloatToInt { .. }
        )
    }

    /// Source range retained for runtime diagnostics.
    pub const fn span(&self) -> Span {
        match self {
            Self::ListFindKey { span, .. }
            | Self::MakeClosure { span, .. }
            | Self::CallIndirect { span, .. }
            | Self::ListSet { span, .. }
            | Self::ListRemove { span, .. }
            | Self::IntBitAnd { span }
            | Self::IntBitOr { span }
            | Self::IntBitXor { span }
            | Self::IntShiftLeft { span }
            | Self::IntShiftRight { span }
            | Self::CryptoSha256 { span }
            | Self::CryptoHmacSha256 { span }
            | Self::CryptoConstantTimeEq { span }
            | Self::StringSliceChars { span }
            | Self::StringIndexOf { span }
            | Self::CodecBase64UrlEncode { span }
            | Self::CodecBase64UrlDecode { span }
            | Self::CodecHexToBase64Url { span }
            | Self::StringToLowerAscii { span }
            | Self::StringToUpperAscii { span }
            | Self::StringTrimAscii { span }
            | Self::PatternExecNative { span }
            | Self::JsonQueryNative { span }
            | Self::NetInspectNative { span }
            | Self::LoadViewU8 { span }
            | Self::LoadRodataU32 { span, .. }
            | Self::ViewLen { span }
            | Self::ScanRodataAc { span, .. }
            | Self::ListNew { span, .. }
            | Self::ListLength { span, .. }
            | Self::ListGet { span, .. }
            | Self::ListAppend { span, .. }
            | Self::SystemCall { span, .. }
            | Self::ConstFloat { span, .. }
            | Self::FloatNeg { span }
            | Self::FloatMultiply { span }
            | Self::FloatDivide { span }
            | Self::FloatAdd { span }
            | Self::FloatSubtract { span }
            | Self::FloatLess { span }
            | Self::FloatLessOrEqual { span }
            | Self::FloatGreater { span }
            | Self::FloatGreaterOrEqual { span }
            | Self::FloatEqual { span }
            | Self::FloatNotEqual { span }
            | Self::FloatFromString { span }
            | Self::FloatToString { span }
            | Self::IntToFloat { span }
            | Self::FloatToInt { span }
            | Self::ConstString { span, .. }
            | Self::ConstBool { span, .. }
            | Self::ConstInt { span, .. }
            | Self::StringIsEmpty { span }
            | Self::PathIsAbsolute { span }
            | Self::StringConcat { span }
            | Self::StringContains { span }
            | Self::IntNeg { span }
            | Self::IntMultiply { span }
            | Self::IntDivide { span }
            | Self::IntAdd { span }
            | Self::IntSubtract { span }
            | Self::IntLess { span }
            | Self::IntLessOrEqual { span }
            | Self::IntGreater { span }
            | Self::IntGreaterOrEqual { span }
            | Self::IntEqual { span }
            | Self::IntNotEqual { span }
            | Self::OptionSomeInt { span }
            | Self::OptionNoneInt { span }
            | Self::OptionUnwrapOrInt { span }
            | Self::OptionIsSomeInt { span }
            | Self::ResultOkInt { span }
            | Self::ResultErrInt { span }
            | Self::ResultUnwrapOrInt { span }
            | Self::ResultIsOkInt { span }
            | Self::ResultErrorOrInt { span }
            | Self::IntCheckedDivide { span }
            | Self::TryOptionInt { span }
            | Self::TryResultInt { span }
            | Self::StringLength { span }
            | Self::StringCharAt { span }
            | Self::StringFromChar { span }
            | Self::StringWithCharAt { span }
            | Self::IntFromString { span }
            | Self::StringEquals { span }
            | Self::IntToString { span }
            | Self::InputLine { span }
            | Self::LoadParam { span, .. }
            | Self::StoreLocal { span, .. }
            | Self::LoadLocal { span, .. }
            | Self::JumpIfFalse { span, .. }
            | Self::Jump { span, .. }
            | Self::Call { span, .. }
            | Self::Print { span }
            | Self::Println { span }
            | Self::Assert { span }
            | Self::Pop { span }
            | Self::Return { span }
            | Self::ReturnValue { span }
            | Self::ConstructStruct { span, .. }
            | Self::ConstructEnum { span, .. }
            | Self::ReadField { span, .. }
            | Self::TestVariant { span, .. }
            | Self::DecomposeVariant { span, .. } => *span,
        }
    }
}

/// Structural issues a producer can detect before attempting VM execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BytecodeValidationError {
    UnsupportedVersion {
        found: u16,
    },
    InvalidEntry {
        entry: FunctionId,
    },
    InvalidEntryArity {
        entry: FunctionId,
        found: usize,
    },
    InvalidCallTarget {
        function: FunctionId,
        instruction: usize,
        target: FunctionId,
    },
    InvalidCallArity {
        function: FunctionId,
        instruction: usize,
        target: FunctionId,
        expected: usize,
        found: usize,
    },
    InvalidParameterIndex {
        function: FunctionId,
        instruction: usize,
        index: usize,
        arity: usize,
    },
    InvalidLocalIndex {
        function: FunctionId,
        instruction: usize,
        index: usize,
        local_count: usize,
    },
    InvalidBranchTarget {
        function: FunctionId,
        instruction: usize,
        target: usize,
        instruction_count: usize,
    },
}

impl fmt::Display for BytecodeValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { found } => write!(
                formatter,
                "bytecode version {found} is unsupported; expected {BYTECODE_VERSION}"
            ),
            Self::InvalidEntry { entry } => {
                write!(formatter, "entry function {entry} is outside the function table")
            }
            Self::InvalidEntryArity { entry, found } => write!(
                formatter,
                "entry function {entry} requires {found} argument(s), but program entry must be zero-parameter"
            ),
            Self::InvalidCallTarget {
                function,
                instruction,
                target,
            } => write!(
                formatter,
                "function {function} instruction {instruction} calls missing function {target}"
            ),
            Self::InvalidCallArity {
                function,
                instruction,
                target,
                expected,
                found,
            } => write!(
                formatter,
                "function {function} instruction {instruction} calls {target} with {found} argument(s), expected {expected}"
            ),
            Self::InvalidParameterIndex {
                function,
                instruction,
                index,
                arity,
            } => write!(
                formatter,
                "function {function} instruction {instruction} reads parameter {index}, but the arity is {arity}"
            ),
            Self::InvalidLocalIndex {
                function,
                instruction,
                index,
                local_count,
            } => write!(
                formatter,
                "function {function} instruction {instruction} accesses local {index}, but its local count is {local_count}"
            ),
            Self::InvalidBranchTarget {
                function,
                instruction,
                target,
                instruction_count,
            } => write!(
                formatter,
                "function {function} instruction {instruction} branches to {target}, but targets must stay within the function's instruction count {instruction_count}"
            ),
        }
    }
}

impl std::error::Error for BytecodeValidationError {}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_diagnostics::SourceId;

    fn span() -> Span {
        Span::empty(SourceId::new(0), 0)
    }

    #[test]
    fn validation_accepts_forward_and_backward_in_function_branch_targets() {
        let branch_span = Span::new(SourceId::new(3), 3, 18);
        let valid = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![
                    Instruction::ConstBool {
                        value: true,
                        span: branch_span,
                    },
                    Instruction::JumpIfFalse {
                        target: 4,
                        span: branch_span,
                    },
                    Instruction::ConstString {
                        value: "then".to_owned(),
                        span: branch_span,
                    },
                    Instruction::Jump {
                        target: 5,
                        span: branch_span,
                    },
                    Instruction::ConstString {
                        value: "else".to_owned(),
                        span: branch_span,
                    },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        assert_eq!(valid.validate(), Ok(()));

        // Since the shared v9 evolution a backward branch inside the function
        // is the documented loop shape.
        let valid_backward = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![
                    Instruction::ConstBool {
                        value: false,
                        span: branch_span,
                    },
                    Instruction::JumpIfFalse {
                        target: 1,
                        span: branch_span,
                    },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        assert_eq!(valid_backward.validate(), Ok(()));

        let invalid_out_of_range = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![Instruction::Jump {
                    target: 1,
                    span: branch_span,
                }],
            )],
        );
        assert!(matches!(
            invalid_out_of_range.validate(),
            Err(BytecodeValidationError::InvalidBranchTarget {
                function: FunctionId(0),
                instruction: 0,
                target: 1,
                instruction_count: 1,
            })
        ));
    }

    #[test]
    fn validation_rejects_bad_entry_and_index_shapes() {
        let missing_entry = BytecodeProgram::new(FunctionId::new(3), vec![]);
        assert!(matches!(
            missing_entry.validate(),
            Err(BytecodeValidationError::InvalidEntry { .. })
        ));

        let entry_with_params = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::with_arity("main", span(), 2, vec![])],
        );
        assert!(matches!(
            entry_with_params.validate(),
            Err(BytecodeValidationError::InvalidEntryArity { .. })
        ));

        let bad_local = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::new(
                "main",
                span(),
                vec![Instruction::LoadLocal {
                    index: 4,
                    span: span(),
                }],
            )],
        );
        assert!(matches!(
            bad_local.validate(),
            Err(BytecodeValidationError::InvalidLocalIndex { .. })
        ));

        let wrong_version = BytecodeProgram::with_version(
            99,
            FunctionId::new(0),
            vec![BytecodeFunction::new("main", span(), vec![])],
        );
        assert!(matches!(
            wrong_version.validate(),
            Err(BytecodeValidationError::UnsupportedVersion { found: 99 })
        ));
    }

    #[test]
    fn by_name_finds_functions_for_the_embedding_api() {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![
                BytecodeFunction::new("main", span(), vec![]),
                BytecodeFunction::with_arity("helper", span(), 1, vec![]),
            ],
        );
        assert_eq!(program.by_name("helper"), Some(FunctionId::new(1)));
        assert_eq!(program.by_name("missing"), None);
    }
}
