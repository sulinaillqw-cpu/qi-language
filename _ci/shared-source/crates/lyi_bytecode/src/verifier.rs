//! Complete static preparation of the existing instruction set for Typed data.
//!
//! This consumes owned input and never executes an instruction or performs I/O.
//! Each call has an independent policy. Host input construction, schema storage,
//! host Clone/Debug, allocator overhead/failure, destruction, and VM execution
//! are outside these limits. Workspace reservations and saved state slots are
//! cumulative and are not refunded on release or on fixed-point reprocessing.

use std::{
    fmt,
    mem::size_of,
    num::NonZeroU64,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

use lyi_diagnostics::Span;
use lyi_hir::{
    schema::{
        ListTypeId, RawDecl, RawDeclKind, RawField, RawListElement, RawType, RawVariant, Schema,
        SchemaTypeId,
    },
    Type,
};

use crate::{
    BytecodeFunction, BytecodeProfile, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    BYTECODE_VERSION,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparationLimits {
    pub max_functions: usize,
    pub max_instructions: usize,
    pub max_type_slots: usize,
    pub max_stack_depth: usize,
    pub max_pending_nodes: usize,
    pub max_input_text_bytes: usize,
    pub max_saved_state_slots: u64,
    pub max_workspace_bytes: u64,
    pub max_work: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparationLimitKind {
    Functions,
    Instructions,
    TypeSlots,
    StackDepth,
    PendingNodes,
    InputTextBytes,
    SavedStateSlots,
    WorkspaceBytes,
    Work,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparationUsage {
    pub work: u64,
    pub workspace_bytes: u64,
    pub saved_state_slots: u64,
    pub peak_pending_nodes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparationErrorKind {
    UnsupportedProfile,
    UnsupportedVersion,
    MissingSignatures,
    SignatureCountMismatch,
    ParameterCountMismatch,
    LocalCountMismatch,
    MissingSchema,
    ForeignSchema,
    InvalidSystemPrelude,
    SystemOperationNotAllowed,
    ControlAborted,
    UnitValueSlot,
    InvalidEntry,
    InvalidEntryArity,
    EmptyFunction,
    InvalidParameter,
    InvalidLocal,
    InvalidBranchTarget,
    InvalidCallTarget,
    InvalidCallArity,
    InvalidAggregateKind,
    InvalidField,
    InvalidVariant,
    UnprovenVariant,
    StackUnderflow,
    OperandTypeMismatch,
    StackMergeMismatch,
    UninitializedLocal,
    InvalidReturn,
    InvalidTryReturn,
    InvalidRodataTable,
    Fallthrough,
    UnreachableInstruction,
    LimitExceeded { kind: PreparationLimitKind },
    ArithmeticOverflow,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparationError {
    pub kind: PreparationErrorKind,
    pub function: Option<FunctionId>,
    pub instruction: Option<usize>,
    pub span: Option<Span>,
}

impl fmt::Display for PreparationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "bytecode preparation {:?}", self.kind)?;
        if let Some(function) = self.function {
            write!(f, " in function {function}")?;
        }
        if let Some(instruction) = self.instruction {
            write!(f, " at instruction {instruction}")?;
        }
        Ok(())
    }
}

impl std::error::Error for PreparationError {}

/// An immutable snapshot of exactly the owned program that was checked.
/// Host Clone only shares the Arc; it is not a metered preparation operation.
#[derive(Clone)]
pub struct VerifiedProgram {
    identity: ProgramIdentity,
    program: Arc<BytecodeProgram>,
    usage: PreparationUsage,
}

static NEXT_PROGRAM_IDENTITY: AtomicU64 = AtomicU64::new(1);

fn next_program_identity() -> ProgramIdentity {
    loop {
        let id = NEXT_PROGRAM_IDENTITY.fetch_add(1, Ordering::Relaxed);
        if let Some(nz) = NonZeroU64::new(id) {
            return ProgramIdentity(nz);
        }
    }
}

/// A process-local immutable invocation identity. Separate preparations differ.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProgramIdentity(NonZeroU64);

impl fmt::Debug for ProgramIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProgramIdentity(())")
    }
}

impl VerifiedProgram {
    pub fn identity(&self) -> &ProgramIdentity {
        &self.identity
    }
    pub fn program(&self) -> &BytecodeProgram {
        &self.program
    }

    pub fn usage(&self) -> PreparationUsage {
        self.usage
    }
}

impl fmt::Debug for VerifiedProgram {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedProgram")
            .field("profile", &self.program.profile())
            .field("functions", &self.program.functions.len())
            .field("usage", &self.usage)
            .finish_non_exhaustive()
    }
}

/// Checks all functions and seals owned Typed input without cloning its strings
/// or instruction arrays. Success is not a termination or runtime-safety proof.
pub fn prepare_program(
    program: BytecodeProgram,
    limits: &PreparationLimits,
) -> Result<VerifiedProgram, PreparationError> {
    prepare_with_profile(program, limits, BytecodeProfile::Typed, None)
}

/// Typed preparation with the caller's cooperative control; legacy entry fees
/// and fields remain unchanged.
pub fn prepare_program_controlled(
    program: BytecodeProgram,
    limits: &PreparationLimits,
    observe: &dyn Fn() -> bool,
) -> Result<VerifiedProgram, PreparationError> {
    prepare_with_profile(program, limits, BytecodeProfile::Typed, Some(observe))
}

/// Application proof is explicit; the existing Typed entry never enables I/O.
pub fn prepare_application(
    program: BytecodeProgram,
    limits: &PreparationLimits,
) -> Result<VerifiedProgram, PreparationError> {
    prepare_with_profile(program, limits, BytecodeProfile::Application, None)
}

/// Observes caller control before every charged visit using the same budget and
/// immutable proof boundary as the application preparation entry.
pub fn prepare_application_controlled(
    program: BytecodeProgram,
    limits: &PreparationLimits,
    observe: &dyn Fn() -> bool,
) -> Result<VerifiedProgram, PreparationError> {
    prepare_with_profile(program, limits, BytecodeProfile::Application, Some(observe))
}

fn prepare_with_profile(
    program: BytecodeProgram,
    limits: &PreparationLimits,
    profile: BytecodeProfile,
    observe: Option<&dyn Fn() -> bool>,
) -> Result<VerifiedProgram, PreparationError> {
    let mut budget = Budget::new(limits);
    budget.observe = observe;
    check_metadata(&program, &mut budget, profile)?;
    let signatures = program
        .signatures()
        .ok_or_else(|| Location::global().error(PreparationErrorKind::MissingSignatures))?;
    for (index, function) in program.functions.iter().enumerate() {
        let id = function_id(index, Location::global())?;
        verify_function(&program, function, &signatures[index], id, &mut budget)?;
    }
    // Input buffers move intact; this is the new proof allocation only.
    budget.workspace::<BytecodeProgram>(1, Location::global())?;
    let usage = budget.usage;
    Ok(VerifiedProgram {
        identity: next_program_identity(),
        program: Arc::new(program),
        usage,
    })
}

#[derive(Clone, Copy)]
struct Location {
    function: Option<FunctionId>,
    instruction: Option<usize>,
    span: Option<Span>,
}

impl Location {
    fn global() -> Self {
        Self {
            function: None,
            instruction: None,
            span: None,
        }
    }

    fn function(function: FunctionId, span: Span) -> Self {
        Self {
            function: Some(function),
            instruction: None,
            span: Some(span),
        }
    }

    fn instruction(function: FunctionId, instruction: usize, span: Span) -> Self {
        Self {
            function: Some(function),
            instruction: Some(instruction),
            span: Some(span),
        }
    }

    fn error(self, kind: PreparationErrorKind) -> PreparationError {
        PreparationError {
            kind,
            function: self.function,
            instruction: self.instruction,
            span: self.span,
        }
    }
}

fn add(a: usize, b: usize, at: Location) -> Result<usize, PreparationError> {
    a.checked_add(b)
        .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))
}

fn count64(value: usize, at: Location) -> Result<u64, PreparationError> {
    u64::try_from(value).map_err(|_| at.error(PreparationErrorKind::ArithmeticOverflow))
}

fn function_id(index: usize, at: Location) -> Result<FunctionId, PreparationError> {
    u32::try_from(index)
        .map(FunctionId::new)
        .map_err(|_| at.error(PreparationErrorKind::ArithmeticOverflow))
}

fn function_index(id: FunctionId, at: Location) -> Result<usize, PreparationError> {
    usize::try_from(id.raw()).map_err(|_| at.error(PreparationErrorKind::ArithmeticOverflow))
}

struct Budget<'a> {
    limits: &'a PreparationLimits,
    usage: PreparationUsage,
    observe: Option<&'a dyn Fn() -> bool>,
}

impl<'a> Budget<'a> {
    fn new(limits: &'a PreparationLimits) -> Self {
        Self {
            limits,
            observe: None,
            usage: PreparationUsage {
                work: 0,
                workspace_bytes: 0,
                saved_state_slots: 0,
                peak_pending_nodes: 0,
            },
        }
    }

    // Each visit/slot read, write, comparison, metadata check, and queue check
    // costs one unit. Byte inspection and slot-copy loops prepay their length.
    fn charge(&mut self, amount: u64, at: Location) -> Result<(), PreparationError> {
        if self.observe.is_some_and(|observe| !observe()) {
            return Err(at.error(PreparationErrorKind::ControlAborted));
        }
        let next = self
            .usage
            .work
            .checked_add(amount)
            .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))?;
        if next > self.limits.max_work {
            return Err(at.error(PreparationErrorKind::LimitExceeded {
                kind: PreparationLimitKind::Work,
            }));
        }
        self.usage.work = next;
        Ok(())
    }

    fn slots_work(&mut self, count: usize, at: Location) -> Result<(), PreparationError> {
        self.charge(count64(count, at)?, at)
    }

    fn check(
        &mut self,
        count: usize,
        max: usize,
        kind: PreparationLimitKind,
        at: Location,
    ) -> Result<(), PreparationError> {
        self.charge(1, at)?;
        if count > max {
            return Err(at.error(PreparationErrorKind::LimitExceeded { kind }));
        }
        Ok(())
    }

    fn saved(&mut self, count: usize, at: Location) -> Result<(), PreparationError> {
        self.charge(1, at)?;
        let next = self
            .usage
            .saved_state_slots
            .checked_add(count64(count, at)?)
            .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))?;
        if next > self.limits.max_saved_state_slots {
            return Err(at.error(PreparationErrorKind::LimitExceeded {
                kind: PreparationLimitKind::SavedStateSlots,
            }));
        }
        self.usage.saved_state_slots = next;
        Ok(())
    }

    fn workspace<T>(&mut self, capacity: usize, at: Location) -> Result<(), PreparationError> {
        self.charge(1, at)?;
        let bytes = capacity
            .checked_mul(size_of::<T>())
            .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))?;
        if bytes > isize::MAX as usize {
            return Err(at.error(PreparationErrorKind::ArithmeticOverflow));
        }
        let next = self
            .usage
            .workspace_bytes
            .checked_add(count64(bytes, at)?)
            .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))?;
        if next > self.limits.max_workspace_bytes {
            return Err(at.error(PreparationErrorKind::LimitExceeded {
                kind: PreparationLimitKind::WorkspaceBytes,
            }));
        }
        self.usage.workspace_bytes = next;
        Ok(())
    }

    fn vector<T>(&mut self, capacity: usize, at: Location) -> Result<Vec<T>, PreparationError> {
        self.workspace::<T>(capacity, at)?;
        Ok(Vec::with_capacity(capacity))
    }

    fn grow<T>(
        &mut self,
        values: &mut Vec<T>,
        needed: usize,
        ceiling: usize,
        at: Location,
    ) -> Result<(), PreparationError> {
        if needed <= values.capacity() {
            return Ok(());
        }
        let capacity = if values.capacity() == 0 {
            1
        } else {
            values
                .capacity()
                .checked_mul(2)
                .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))?
        }
        .max(needed)
        .min(ceiling);
        self.workspace::<T>(capacity, at)?;
        self.slots_work(values.len(), at)?; // Potential realloc relocation.
        let additional = capacity
            .checked_sub(values.len())
            .ok_or_else(|| at.error(PreparationErrorKind::ArithmeticOverflow))?;
        values.reserve_exact(additional);
        Ok(())
    }
}

fn application_types(
    program: &BytecodeProgram,
    budget: &mut Budget<'_>,
    at: Location,
    service_required: bool,
) -> Result<crate::model::SystemTypes, PreparationError> {
    let invalid = at.error(PreparationErrorKind::InvalidSystemPrelude);
    let schema = program.schema().ok_or(invalid)?;
    budget.workspace::<SchemaTypeId>(if service_required { 12 } else { 6 }, at)?;
    crate::model::system_types(
        schema,
        |n| budget.slots_work(n, at),
        invalid,
        service_required,
    )
}

fn list_element(
    program: &BytecodeProgram,
    ty: &ListTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<RawListElement, PreparationError> {
    budget.charge(1, at)?;
    program
        .schema()
        .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?
        .list_element(ty)
        .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))
}

fn list_element_type(
    program: &BytecodeProgram,
    ty: &ListTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<Type, PreparationError> {
    let element = list_element(program, ty, budget, at)?;
    let raw = match element {
        RawListElement::String => RawType::String,
        RawListElement::Bool => RawType::Bool,
        RawListElement::Int => RawType::Int,
        RawListElement::Float => RawType::Float,
        RawListElement::OptionInt => RawType::OptionInt,
        RawListElement::ResultInt => RawType::ResultInt,
        RawListElement::Function(raw) => RawType::Function(raw),
        RawListElement::Named(raw) => RawType::Named(raw),
    };
    bound_type(
        program
            .schema()
            .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?,
        raw,
        budget,
        at,
    )
}

fn list_key_type<'a>(
    program: &'a BytecodeProgram,
    ty: &ListTypeId,
    field: usize,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(&'a Schema, RawType), PreparationError> {
    let RawListElement::Named(raw) = list_element(program, ty, budget, at)? else {
        return Err(at.error(PreparationErrorKind::InvalidAggregateKind));
    };
    let schema = program
        .schema()
        .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?;
    budget.slots_work(schema.declaration_count(), at)?;
    let entry = schema
        .type_id(raw)
        .ok_or_else(|| at.error(PreparationErrorKind::ForeignSchema))?;
    let (_, fields) = struct_fields(program, &entry, budget, at)?;
    let raw = fields
        .get(field)
        .ok_or_else(|| at.error(PreparationErrorKind::InvalidField))?
        .ty;
    if !matches!(
        raw,
        RawType::Int | RawType::Float | RawType::Bool | RawType::String
    ) {
        return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
    }
    Ok((schema, raw))
}

fn function_signature<'a>(
    program: &'a BytecodeProgram,
    ty: &SchemaTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(&'a lyi_hir::schema::Schema, &'a [RawType], Option<RawType>), PreparationError> {
    budget.charge(1, at)?;
    let schema = program
        .schema()
        .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?;
    let (parameters, result) = schema
        .function_signature(ty)
        .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))?;
    budget.slots_work(parameters.len(), at)?;
    Ok((schema, parameters, result))
}

fn check_type(
    program: &BytecodeProgram,
    ty: &Type,
    allow_unit: bool,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    budget.charge(1, at)?;
    match ty {
        Type::Unit if !allow_unit => Err(at.error(PreparationErrorKind::UnitValueSlot)),
        Type::Function(id) => program
            .schema()
            .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?
            .function_signature(id)
            .map(|_| ())
            .map_err(|_| at.error(PreparationErrorKind::ForeignSchema)),
        Type::Named(id) => {
            let schema = program
                .schema()
                .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?;
            schema
                .declaration(id)
                .and_then(|declaration| {
                    if matches!(declaration.kind, RawDeclKind::Function { .. }) {
                        Err(lyi_hir::schema::SchemaError::InvalidTypeKind {
                            referenced_id: declaration.id,
                        })
                    } else {
                        Ok(())
                    }
                })
                .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))
        }
        Type::List(id) => {
            let schema = program
                .schema()
                .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?;
            schema
                .list_element(id)
                .map(|_| ())
                .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))
        }
        Type::Unit
        | Type::String
        | Type::Bool
        | Type::Int
        | Type::Float
        | Type::OptionInt
        | Type::ResultInt
        | Type::BytesView => Ok(()),
    }
}

fn check_metadata(
    program: &BytecodeProgram,
    budget: &mut Budget<'_>,
    profile: BytecodeProfile,
) -> Result<(), PreparationError> {
    let global = Location::global();
    budget.charge(1, global)?;
    if program.version != BYTECODE_VERSION {
        return Err(global.error(PreparationErrorKind::UnsupportedVersion));
    }
    if program.profile() != profile {
        return Err(global.error(PreparationErrorKind::UnsupportedProfile));
    }
    budget.check(
        program.functions.len(),
        budget.limits.max_functions,
        PreparationLimitKind::Functions,
        global,
    )?;
    if !program.functions.is_empty() {
        function_id(program.functions.len() - 1, global)?;
    }
    let signatures = program
        .signatures()
        .ok_or_else(|| global.error(PreparationErrorKind::MissingSignatures))?;
    if signatures.len() != program.functions.len() {
        return Err(global.error(PreparationErrorKind::SignatureCountMismatch));
    }
    let entry = function_index(program.entry, global)?;
    let entry_function = program
        .functions
        .get(entry)
        .ok_or_else(|| global.error(PreparationErrorKind::InvalidEntry))?;
    if entry_function.arity != usize::from(profile == BytecodeProfile::Application) {
        return Err(Location::function(program.entry, entry_function.span)
            .error(PreparationErrorKind::InvalidEntryArity));
    }
    if profile == BytecodeProfile::Application {
        let types = application_types(program, budget, global, false)?;
        budget.slots_work(entry_function.name.len(), global)?;
        budget.charge(3, global)?;
        if entry_function.name != "app_main"
            || signatures[entry].parameter_types.as_slice() != [Type::List(types.strings)]
            || signatures[entry].return_type != Type::Named(types.app_result)
        {
            return Err(global.error(PreparationErrorKind::InvalidSystemPrelude));
        }
    }
    let mut total_rodata_bytes = 0usize;
    for table in program.rodata_tables() {
        budget.charge(1 + (table.data.len() as u64) / 64, global)?;
        total_rodata_bytes = add(total_rodata_bytes, table.data.len(), global)?;
        budget.workspace::<u8>(table.data.len(), global)?;
        table
            .validate()
            .map_err(|_| global.error(PreparationErrorKind::InvalidRodataTable))?;
    }
    let _ = total_rodata_bytes;
    let mut instructions = 0;
    let mut type_slots = 0;
    let mut text_bytes = 0;
    for (index, function) in program.functions.iter().enumerate() {
        let id = function_id(index, global)?;
        let at = Location::function(id, function.span);
        budget.charge(1, at)?;
        let signature = &signatures[index];
        if signature.parameter_types.len() != function.arity {
            return Err(at.error(PreparationErrorKind::ParameterCountMismatch));
        }
        if signature.local_types.len() != function.local_count {
            return Err(at.error(PreparationErrorKind::LocalCountMismatch));
        }
        type_slots = add(
            type_slots,
            add(
                add(
                    signature.parameter_types.len(),
                    signature.local_types.len(),
                    at,
                )?,
                1,
                at,
            )?,
            at,
        )?;
        budget.check(
            type_slots,
            budget.limits.max_type_slots,
            PreparationLimitKind::TypeSlots,
            at,
        )?;
        if signature.return_type == Type::BytesView {
            return Err(at.error(PreparationErrorKind::InvalidReturn));
        }
        check_type(program, &signature.return_type, true, budget, at)?;
        for ty in signature
            .parameter_types
            .iter()
            .chain(&signature.local_types)
        {
            check_type(program, ty, false, budget, at)?;
        }
        instructions = add(instructions, function.instructions.len(), at)?;
        budget.check(
            instructions,
            budget.limits.max_instructions,
            PreparationLimitKind::Instructions,
            at,
        )?;
        if function.instructions.is_empty() {
            return Err(at.error(PreparationErrorKind::EmptyFunction));
        }
        text_bytes = add(text_bytes, function.name.len(), at)?;
        budget.check(
            text_bytes,
            budget.limits.max_input_text_bytes,
            PreparationLimitKind::InputTextBytes,
            at,
        )?;
        budget.slots_work(function.name.len(), at)?;
        for (pc, instruction) in function.instructions.iter().enumerate() {
            let at = Location::instruction(id, pc, instruction.span());
            budget.charge(1, at)?;
            if let Instruction::ConstString { value, .. } = instruction {
                text_bytes = add(text_bytes, value.len(), at)?;
                budget.check(
                    text_bytes,
                    budget.limits.max_input_text_bytes,
                    PreparationLimitKind::InputTextBytes,
                    at,
                )?;
                budget.slots_work(value.len(), at)?;
            }
            match instruction {
                Instruction::ListNew { ty, .. }
                | Instruction::ListLength { ty, .. }
                | Instruction::ListGet { ty, .. }
                | Instruction::ListAppend { ty, .. }
                | Instruction::ListSet { ty, .. }
                | Instruction::ListRemove { ty, .. } => {
                    list_element(program, ty, budget, at)?;
                    aggregate_type_slots(&mut type_slots, 1, budget, at)?;
                }
                Instruction::ListFindKey { ty, field, .. } => {
                    list_key_type(program, ty, *field, budget, at)?;
                    aggregate_type_slots(&mut type_slots, 2, budget, at)?;
                }
                Instruction::MakeClosure {
                    ty,
                    target,
                    capture_count,
                    ..
                } => {
                    let (schema, parameters, result) = function_signature(program, ty, budget, at)?;
                    let target_index = function_index(*target, at)?;
                    let target_signature = signatures
                        .get(target_index)
                        .ok_or_else(|| at.error(PreparationErrorKind::InvalidCallTarget))?;
                    if capture_count.checked_add(parameters.len())
                        != Some(target_signature.parameter_types.len())
                    {
                        return Err(at.error(PreparationErrorKind::InvalidCallArity));
                    }
                    if target_signature.parameter_types[..*capture_count]
                        .iter()
                        .any(|ty| *ty == Type::BytesView)
                    {
                        return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
                    }
                    for (parameter, actual) in parameters
                        .iter()
                        .zip(&target_signature.parameter_types[*capture_count..])
                    {
                        if bound_type(schema, *parameter, budget, at)? != *actual {
                            return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
                        }
                    }
                    let expected = match result {
                        Some(raw) => bound_type(schema, raw, budget, at)?,
                        None => Type::Unit,
                    };
                    if expected != target_signature.return_type {
                        return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
                    }
                    aggregate_type_slots(
                        &mut type_slots,
                        1 + parameters.len() + *capture_count,
                        budget,
                        at,
                    )?;
                }
                Instruction::CallIndirect { ty, argc, .. } => {
                    let (_, parameters, _) = function_signature(program, ty, budget, at)?;
                    if *argc != parameters.len() {
                        return Err(at.error(PreparationErrorKind::InvalidCallArity));
                    }
                    aggregate_type_slots(&mut type_slots, 1 + parameters.len(), budget, at)?;
                }
                Instruction::LoadRodataU32 { table_id, .. } => {
                    if (*table_id as usize) >= program.rodata_tables().len() {
                        return Err(at.error(PreparationErrorKind::InvalidRodataTable));
                    }
                }
                Instruction::ScanRodataAc { table_id, .. } => {
                    let Some(table) = program.rodata_tables().get(*table_id as usize) else {
                        return Err(at.error(PreparationErrorKind::InvalidRodataTable));
                    };
                    if table.kind != lyi_hir::RodataTableKind::AcDfaV1 {
                        return Err(at.error(PreparationErrorKind::InvalidRodataTable));
                    }
                }
                Instruction::SystemCall {
                    operation,
                    result_type,
                    ..
                } => {
                    if profile != BytecodeProfile::Application {
                        return Err(at.error(PreparationErrorKind::SystemOperationNotAllowed));
                    }
                    let types = application_types(program, budget, at, operation.requires_v12())?;
                    if !types.supports(*operation) {
                        return Err(at.error(PreparationErrorKind::InvalidSystemPrelude));
                    }
                    check_type(program, result_type, false, budget, at)?;
                    budget.charge(2, at)?;
                    if *result_type != types.result(*operation) {
                        return Err(at.error(PreparationErrorKind::InvalidSystemPrelude));
                    }
                    let count = crate::model::SystemTypes::arity(*operation);
                    aggregate_type_slots(&mut type_slots, 1 + count, budget, at)?;
                }
                Instruction::InputLine { .. }
                | Instruction::Print { .. }
                | Instruction::Println { .. }
                    if profile == BytecodeProfile::Application =>
                {
                    return Err(at.error(PreparationErrorKind::SystemOperationNotAllowed));
                }
                Instruction::LoadParam { index, .. } => {
                    if *index >= function.arity {
                        return Err(at.error(PreparationErrorKind::InvalidParameter));
                    }
                }
                Instruction::LoadLocal { index, .. } | Instruction::StoreLocal { index, .. } => {
                    if *index >= function.local_count {
                        return Err(at.error(PreparationErrorKind::InvalidLocal));
                    }
                }
                Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
                    if *target >= function.instructions.len() {
                        return Err(at.error(PreparationErrorKind::InvalidBranchTarget));
                    }
                }
                Instruction::Call { target, argc, .. } => {
                    let target = function_index(*target, at)?;
                    let callee = program
                        .functions
                        .get(target)
                        .ok_or_else(|| at.error(PreparationErrorKind::InvalidCallTarget))?;
                    if *argc != callee.arity {
                        return Err(at.error(PreparationErrorKind::InvalidCallArity));
                    }
                }
                Instruction::ConstructStruct { ty, .. } => {
                    let (_, fields) = struct_fields(program, ty, budget, at)?;
                    aggregate_type_slots(&mut type_slots, add(1, fields.len(), at)?, budget, at)?;
                    budget.slots_work(fields.len(), at)?;
                }
                Instruction::ReadField { ty, index, .. } => {
                    let (_, fields) = struct_fields(program, ty, budget, at)?;
                    budget.charge(1, at)?;
                    if *index >= fields.len() {
                        return Err(at.error(PreparationErrorKind::InvalidField));
                    }
                    aggregate_type_slots(&mut type_slots, 2, budget, at)?;
                }
                Instruction::ConstructEnum { ty, variant, .. }
                | Instruction::DecomposeVariant { ty, variant, .. } => {
                    let (_, variants) = enum_variants(program, ty, budget, at)?;
                    budget.charge(1, at)?;
                    let variant = variants
                        .get(*variant)
                        .ok_or_else(|| at.error(PreparationErrorKind::InvalidVariant))?;
                    aggregate_type_slots(
                        &mut type_slots,
                        add(1, variant.payloads.len(), at)?,
                        budget,
                        at,
                    )?;
                    budget.slots_work(variant.payloads.len(), at)?;
                }
                Instruction::TestVariant { ty, variant, .. } => {
                    let (_, variants) = enum_variants(program, ty, budget, at)?;
                    budget.charge(1, at)?;
                    if *variant >= variants.len() {
                        return Err(at.error(PreparationErrorKind::InvalidVariant));
                    }
                    aggregate_type_slots(&mut type_slots, 1, budget, at)?;
                }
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
                | Instruction::Print { .. }
                | Instruction::Println { .. }
                | Instruction::Assert { .. }
                | Instruction::Pop { .. }
                | Instruction::Return { .. }
                | Instruction::ReturnValue { .. }
                | Instruction::LoadViewU8 { .. }
                | Instruction::ViewLen { .. } => {}
            }
        }
    }
    Ok(())
}

fn aggregate_type_slots(
    total: &mut usize,
    count: usize,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    *total = add(*total, count, at)?;
    budget.check(
        *total,
        budget.limits.max_type_slots,
        PreparationLimitKind::TypeSlots,
        at,
    )
}

fn aggregate_declaration<'a>(
    program: &'a BytecodeProgram,
    ty: &SchemaTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(&'a Schema, &'a RawDecl), PreparationError> {
    budget.charge(1, at)?;
    let schema = program
        .schema()
        .ok_or_else(|| at.error(PreparationErrorKind::MissingSchema))?;
    let declaration = schema
        .declaration(ty)
        .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))?;
    Ok((schema, declaration))
}

fn struct_fields<'a>(
    program: &'a BytecodeProgram,
    ty: &SchemaTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(&'a Schema, &'a [RawField]), PreparationError> {
    let (schema, declaration) = aggregate_declaration(program, ty, budget, at)?;
    match &declaration.kind {
        RawDeclKind::Struct(fields) => Ok((schema, fields)),
        RawDeclKind::Enum(_) | RawDeclKind::Function { .. } => {
            Err(at.error(PreparationErrorKind::InvalidAggregateKind))
        }
    }
}

fn enum_variants<'a>(
    program: &'a BytecodeProgram,
    ty: &SchemaTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(&'a Schema, &'a [RawVariant]), PreparationError> {
    let (schema, declaration) = aggregate_declaration(program, ty, budget, at)?;
    match &declaration.kind {
        RawDeclKind::Enum(variants) => Ok((schema, variants)),
        RawDeclKind::Struct(_) | RawDeclKind::Function { .. } => {
            Err(at.error(PreparationErrorKind::InvalidAggregateKind))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct VariantPredicate {
    local: usize,
    variant: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StackFact {
    OriginLocal(usize),
    Predicate(VariantPredicate),
}

impl StackFact {
    fn local(self) -> usize {
        match self {
            Self::OriginLocal(local) => local,
            Self::Predicate(predicate) => predicate.local,
        }
    }
}

#[derive(Clone)]
struct StackSlot {
    ty: Type,
    fact: Option<StackFact>,
}

struct State {
    stack: Vec<StackSlot>,
    initialized: Vec<bool>,
    // Enum locals hold a conservative set in declaration-variant order. Other
    // locals have no tag set. Reassignment discards all facts about that slot.
    local_tags: Vec<Option<Vec<bool>>>,
}

fn copy_state(
    source: &State,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<State, PreparationError> {
    budget.charge(1, at)?;
    budget.saved(
        add(
            add(source.stack.len(), source.initialized.len(), at)?,
            source.local_tags.len(),
            at,
        )?,
        at,
    )?;
    let mut stack = budget.vector(source.stack.len(), at)?;
    budget.slots_work(source.stack.len(), at)?;
    stack.extend(source.stack.iter().cloned());
    let mut initialized = budget.vector(source.initialized.len(), at)?;
    budget.slots_work(source.initialized.len(), at)?;
    initialized.extend_from_slice(&source.initialized);
    let mut local_tags = budget.vector(source.local_tags.len(), at)?;
    for tags in &source.local_tags {
        budget.charge(1, at)?;
        let tags = if let Some(tags) = tags {
            budget.saved(tags.len(), at)?;
            let mut copy = budget.vector(tags.len(), at)?;
            budget.slots_work(tags.len(), at)?;
            copy.extend_from_slice(tags);
            Some(copy)
        } else {
            None
        };
        local_tags.push(tags);
    }
    Ok(State {
        stack,
        initialized,
        local_tags,
    })
}

fn enqueue(
    pc: usize,
    queued: &mut [bool],
    pending: &mut Vec<usize>,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    budget.charge(1, at)?;
    if queued[pc] {
        return Ok(());
    }
    let count = add(pending.len(), 1, at)?;
    budget.check(
        count,
        budget.limits.max_pending_nodes,
        PreparationLimitKind::PendingNodes,
        at,
    )?;
    budget.grow(pending, count, budget.limits.max_pending_nodes, at)?;
    budget.charge(2, at)?;
    pending.push(pc);
    queued[pc] = true;
    budget.usage.peak_pending_nodes = budget.usage.peak_pending_nodes.max(count);
    Ok(())
}

fn propagate(
    target: usize,
    source: &State,
    states: &mut [Option<State>],
    queued: &mut [bool],
    pending: &mut Vec<usize>,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    budget.charge(1, at)?; // Every CFG edge, even if already queued.
    let changed = if let Some(existing) = &mut states[target] {
        budget.charge(1, at)?;
        if existing.stack.len() != source.stack.len() {
            return Err(at.error(PreparationErrorKind::StackMergeMismatch));
        }
        let mut changed = false;
        for (left, right) in existing.stack.iter_mut().zip(&source.stack) {
            budget.charge(1, at)?;
            if left.ty != right.ty {
                return Err(at.error(PreparationErrorKind::StackMergeMismatch));
            }
            if left.fact != right.fact && left.fact.is_some() {
                left.fact = None;
                changed = true;
            }
        }
        for (existing, incoming) in existing.initialized.iter_mut().zip(&source.initialized) {
            budget.charge(1, at)?;
            let next = *existing && *incoming;
            changed |= *existing != next;
            *existing = next;
        }
        for (existing, incoming) in existing.local_tags.iter_mut().zip(&source.local_tags) {
            budget.charge(1, at)?;
            if let (Some(existing), Some(incoming)) = (existing, incoming) {
                for (existing, incoming) in existing.iter_mut().zip(incoming) {
                    budget.charge(1, at)?;
                    let next = *existing || *incoming;
                    changed |= *existing != next;
                    *existing = next;
                }
            }
        }
        changed
    } else {
        let copy = copy_state(source, budget, at)?;
        budget.charge(1, at)?;
        states[target] = Some(copy);
        true
    };
    if changed {
        enqueue(target, queued, pending, budget, at)?;
    }
    Ok(())
}

fn push(
    state: &mut State,
    ty: Type,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    push_fact(state, ty, None, budget, at)
}

fn push_fact(
    state: &mut State,
    ty: Type,
    fact: Option<StackFact>,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    let next = add(state.stack.len(), 1, at)?;
    budget.check(
        next,
        budget.limits.max_stack_depth,
        PreparationLimitKind::StackDepth,
        at,
    )?;
    budget.saved(1, at)?;
    budget.grow(&mut state.stack, next, budget.limits.max_stack_depth, at)?;
    budget.charge(1, at)?;
    state.stack.push(StackSlot { ty, fact });
    Ok(())
}

fn pop(
    state: &mut State,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<StackSlot, PreparationError> {
    budget.charge(1, at)?;
    state
        .stack
        .pop()
        .ok_or_else(|| at.error(PreparationErrorKind::StackUnderflow))
}

fn expect(
    state: &mut State,
    ty: &Type,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    let actual = pop(state, budget, at)?;
    budget.charge(1, at)?;
    if &actual.ty != ty {
        return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
    }
    Ok(())
}

fn expect_view_or_string(
    state: &mut State,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    let actual = pop(state, budget, at)?;
    budget.charge(1, at)?;
    if !matches!(actual.ty, Type::BytesView | Type::String) {
        return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
    }
    Ok(())
}

fn expect_named(
    state: &mut State,
    ty: &SchemaTypeId,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<Option<StackFact>, PreparationError> {
    let actual = pop(state, budget, at)?;
    budget.charge(1, at)?;
    match actual.ty {
        Type::Named(actual_ty) if &actual_ty == ty => Ok(actual.fact),
        _ => Err(at.error(PreparationErrorKind::OperandTypeMismatch)),
    }
}

fn expect_raw(
    state: &mut State,
    schema: &Schema,
    ty: RawType,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    let actual = pop(state, budget, at)?;
    budget.charge(1, at)?;
    let matches = match (ty, actual.ty) {
        (RawType::String, Type::String)
        | (RawType::Bool, Type::Bool)
        | (RawType::Int, Type::Int)
        | (RawType::Float, Type::Float)
        | (RawType::OptionInt, Type::OptionInt)
        | (RawType::ResultInt, Type::ResultInt) => true,
        (RawType::Function(expected), Type::Function(actual)) => {
            schema
                .declaration(&actual)
                .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))?
                .id
                == expected
        }
        (RawType::Named(expected), Type::Named(actual)) => {
            budget.charge(1, at)?;
            schema
                .declaration(&actual)
                .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))?
                .id
                == expected
        }
        (RawType::List(expected), Type::List(actual)) => {
            budget.charge(1, at)?;
            schema
                .list_element(&actual)
                .map_err(|_| at.error(PreparationErrorKind::ForeignSchema))?
                == expected
        }
        _ => false,
    };
    if !matches {
        return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
    }
    Ok(())
}

fn bound_type(
    schema: &Schema,
    ty: RawType,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<Type, PreparationError> {
    budget.charge(1, at)?;
    Ok(match ty {
        RawType::String => Type::String,
        RawType::Bool => Type::Bool,
        RawType::Int => Type::Int,
        RawType::Float => Type::Float,
        RawType::OptionInt => Type::OptionInt,
        RawType::ResultInt => Type::ResultInt,
        RawType::Function(raw) => {
            budget.slots_work(schema.declaration_count(), at)?;
            budget.charge(1, at)?;
            Type::Function(
                schema
                    .type_id(raw)
                    .ok_or_else(|| at.error(PreparationErrorKind::ForeignSchema))?,
            )
        }
        RawType::Named(raw) => {
            // type_id scans original sparse IDs; pay its complete bound before
            // scanning or cloning the schema identity.
            budget.slots_work(schema.declaration_count(), at)?;
            budget.charge(1, at)?;
            Type::Named(
                schema
                    .type_id(raw)
                    .ok_or_else(|| at.error(PreparationErrorKind::ForeignSchema))?,
            )
        }
        RawType::List(element) => {
            budget.slots_work(schema.list_type_count(), at)?;
            budget.charge(1, at)?;
            Type::List(
                schema
                    .list_type(element)
                    .ok_or_else(|| at.error(PreparationErrorKind::ForeignSchema))?,
            )
        }
    })
}

fn initial_local_tags(
    program: &BytecodeProgram,
    signature: &FunctionSignature,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<Vec<Option<Vec<bool>>>, PreparationError> {
    budget.saved(signature.local_types.len(), at)?;
    let mut result = budget.vector(signature.local_types.len(), at)?;
    for ty in &signature.local_types {
        budget.charge(1, at)?;
        let tags = if let Type::Named(ty) = ty {
            let (_, declaration) = aggregate_declaration(program, ty, budget, at)?;
            if let RawDeclKind::Enum(variants) = &declaration.kind {
                budget.saved(variants.len(), at)?;
                let mut tags = budget.vector(variants.len(), at)?;
                budget.slots_work(variants.len(), at)?;
                tags.resize(variants.len(), true);
                Some(tags)
            } else {
                None
            }
        } else {
            None
        };
        result.push(tags);
    }
    Ok(result)
}

fn invalidate_local(
    state: &mut State,
    local: usize,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    if let Some(tags) = &mut state.local_tags[local] {
        budget.slots_work(state.stack.len(), at)?;
        for slot in &mut state.stack {
            if slot.fact.is_some_and(|fact| fact.local() == local) {
                slot.fact = None;
            }
        }
        budget.slots_work(tags.len(), at)?;
        tags.fill(true);
    }
    Ok(())
}

fn refine_tags(
    state: &mut State,
    predicate: VariantPredicate,
    is_true: bool,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<bool, PreparationError> {
    let tags = state.local_tags[predicate.local]
        .as_mut()
        .ok_or_else(|| at.error(PreparationErrorKind::UnprovenVariant))?;
    budget.slots_work(tags.len(), at)?;
    let mut feasible = false;
    for (variant, possible) in tags.iter_mut().enumerate() {
        *possible &= (variant == predicate.variant) == is_true;
        feasible |= *possible;
    }
    Ok(feasible)
}

fn prove_variant(
    state: &State,
    fact: Option<StackFact>,
    variant: usize,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    budget.charge(1, at)?;
    let Some(StackFact::OriginLocal(local)) = fact else {
        return Err(at.error(PreparationErrorKind::UnprovenVariant));
    };
    let tags = state.local_tags[local]
        .as_ref()
        .ok_or_else(|| at.error(PreparationErrorKind::UnprovenVariant))?;
    budget.slots_work(tags.len(), at)?;
    let mut selected = false;
    for (index, possible) in tags.iter().copied().enumerate() {
        if possible && index != variant {
            return Err(at.error(PreparationErrorKind::UnprovenVariant));
        }
        selected |= possible;
    }
    if !selected {
        return Err(at.error(PreparationErrorKind::UnprovenVariant));
    }
    Ok(())
}

fn unary(
    state: &mut State,
    input: Type,
    output: Type,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    expect(state, &input, budget, at)?;
    push(state, output, budget, at)
}

fn binary(
    state: &mut State,
    left: Type,
    right: Type,
    output: Type,
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<(), PreparationError> {
    expect(state, &right, budget, at)?;
    expect(state, &left, budget, at)?;
    push(state, output, budget, at)
}

enum Flow {
    Next,
    Jump(usize),
    Branch(usize, Option<VariantPredicate>),
    Stop,
}

fn transfer(
    program: &BytecodeProgram,
    instruction: &Instruction,
    state: &mut State,
    signature: &FunctionSignature,
    signatures: &[FunctionSignature],
    budget: &mut Budget<'_>,
    at: Location,
) -> Result<Flow, PreparationError> {
    budget.charge(1, at)?;
    match instruction {
        Instruction::ListFindKey { ty, field, .. } => {
            let (schema, raw) = list_key_type(program, ty, *field, budget, at)?;
            expect_raw(state, schema, raw, budget, at)?;
            expect(state, &Type::List(ty.clone()), budget, at)?;
            push(state, Type::Int, budget, at)?;
        }

        Instruction::MakeClosure {
            ty,
            target,
            capture_count,
            ..
        } => {
            let target = signatures
                .get(function_index(*target, at)?)
                .ok_or_else(|| at.error(PreparationErrorKind::InvalidCallTarget))?;
            for parameter in target.parameter_types[..*capture_count].iter().rev() {
                expect(state, parameter, budget, at)?;
            }
            push(state, Type::Function(ty.clone()), budget, at)?;
        }
        Instruction::CallIndirect { ty, .. } => {
            let (schema, parameters, result) = function_signature(program, ty, budget, at)?;
            for parameter in parameters.iter().rev() {
                expect_raw(state, schema, *parameter, budget, at)?;
            }
            expect(state, &Type::Function(ty.clone()), budget, at)?;
            if let Some(result) = result {
                push(state, bound_type(schema, result, budget, at)?, budget, at)?;
            }
        }
        Instruction::ListSet { ty, .. } => {
            let element = list_element_type(program, ty, budget, at)?;
            expect(state, &element, budget, at)?;
            expect(state, &Type::Int, budget, at)?;
            let list = Type::List(ty.clone());
            expect(state, &list, budget, at)?;
            push(state, list, budget, at)?;
        }
        Instruction::ListRemove { ty, .. } => {
            expect(state, &Type::Int, budget, at)?;
            let list = Type::List(ty.clone());
            expect(state, &list, budget, at)?;
            push(state, list, budget, at)?;
        }
        Instruction::ListNew { ty, .. } => {
            budget.charge(1, at)?;
            push(state, Type::List(ty.clone()), budget, at)?;
        }
        Instruction::ListLength { ty, .. } => {
            budget.charge(1, at)?;
            expect(state, &Type::List(ty.clone()), budget, at)?;
            push(state, Type::Int, budget, at)?;
        }
        Instruction::ListGet { ty, .. } => {
            let element = list_element_type(program, ty, budget, at)?;
            expect(state, &Type::Int, budget, at)?;
            budget.charge(1, at)?;
            expect(state, &Type::List(ty.clone()), budget, at)?;
            push(state, element, budget, at)?;
        }
        Instruction::ListAppend { ty, .. } => {
            let element = list_element_type(program, ty, budget, at)?;
            expect(state, &element, budget, at)?;
            budget.charge(1, at)?;
            let list = Type::List(ty.clone());
            expect(state, &list, budget, at)?;
            push(state, list, budget, at)?;
        }
        Instruction::SystemCall {
            operation,
            result_type,
            ..
        } => {
            if program.profile() != BytecodeProfile::Application {
                return Err(at.error(PreparationErrorKind::SystemOperationNotAllowed));
            }
            let types = application_types(program, budget, at, operation.requires_v12())?;
            if !types.supports(*operation) {
                return Err(at.error(PreparationErrorKind::InvalidSystemPrelude));
            }
            let count = crate::model::SystemTypes::arity(*operation);
            budget.workspace::<Type>(count, at)?;
            budget.charge(2, at)?;
            for parameter in types.arguments(*operation).iter().rev() {
                expect(state, parameter, budget, at)?;
            }
            push(state, result_type.clone(), budget, at)?;
        }
        Instruction::ConstructStruct { ty, .. } => {
            let (schema, fields) = struct_fields(program, ty, budget, at)?;
            for field in fields.iter().rev() {
                budget.charge(1, at)?;
                expect_raw(state, schema, field.ty, budget, at)?;
            }
            budget.charge(1, at)?;
            push(state, Type::Named(ty.clone()), budget, at)?;
        }
        Instruction::ConstructEnum { ty, variant, .. } => {
            let (schema, variants) = enum_variants(program, ty, budget, at)?;
            for payload in variants[*variant].payloads.iter().rev() {
                budget.charge(1, at)?;
                expect_raw(state, schema, *payload, budget, at)?;
            }
            budget.charge(1, at)?;
            push(state, Type::Named(ty.clone()), budget, at)?;
        }
        Instruction::ReadField { ty, index, .. } => {
            let (schema, fields) = struct_fields(program, ty, budget, at)?;
            expect_named(state, ty, budget, at)?;
            let result = bound_type(schema, fields[*index].ty, budget, at)?;
            push(state, result, budget, at)?;
        }
        Instruction::TestVariant { ty, variant, .. } => {
            let fact = expect_named(state, ty, budget, at)?;
            let predicate = match fact {
                Some(StackFact::OriginLocal(local)) => {
                    Some(StackFact::Predicate(VariantPredicate {
                        local,
                        variant: *variant,
                    }))
                }
                Some(StackFact::Predicate(_)) | None => None,
            };
            push_fact(state, Type::Bool, predicate, budget, at)?;
        }
        Instruction::DecomposeVariant { ty, variant, .. } => {
            let (schema, variants) = enum_variants(program, ty, budget, at)?;
            let fact = expect_named(state, ty, budget, at)?;
            prove_variant(state, fact, *variant, budget, at)?;
            for payload in &variants[*variant].payloads {
                let result = bound_type(schema, *payload, budget, at)?;
                push(state, result, budget, at)?;
            }
        }
        Instruction::ConstString { .. } | Instruction::InputLine { .. } => {
            push(state, Type::String, budget, at)?
        }
        Instruction::ConstBool { .. } => push(state, Type::Bool, budget, at)?,
        Instruction::ConstInt { .. } => push(state, Type::Int, budget, at)?,
        Instruction::ConstFloat { .. } => push(state, Type::Float, budget, at)?,
        Instruction::FloatNeg { .. } => unary(state, Type::Float, Type::Float, budget, at)?,
        Instruction::FloatAdd { .. }
        | Instruction::FloatSubtract { .. }
        | Instruction::FloatMultiply { .. }
        | Instruction::FloatDivide { .. } => {
            binary(state, Type::Float, Type::Float, Type::Float, budget, at)?
        }
        Instruction::FloatLess { .. }
        | Instruction::FloatLessOrEqual { .. }
        | Instruction::FloatGreater { .. }
        | Instruction::FloatGreaterOrEqual { .. }
        | Instruction::FloatEqual { .. }
        | Instruction::FloatNotEqual { .. } => {
            binary(state, Type::Float, Type::Float, Type::Bool, budget, at)?
        }
        Instruction::FloatFromString { .. } => unary(state, Type::String, Type::Float, budget, at)?,
        Instruction::FloatToString { .. } => unary(state, Type::Float, Type::String, budget, at)?,
        Instruction::IntToFloat { .. } => unary(state, Type::Int, Type::Float, budget, at)?,
        Instruction::FloatToInt { .. } => unary(state, Type::Float, Type::Int, budget, at)?,
        Instruction::StringIsEmpty { .. } | Instruction::PathIsAbsolute { .. } => {
            unary(state, Type::String, Type::Bool, budget, at)?
        }
        Instruction::StringConcat { .. } => {
            binary(state, Type::String, Type::String, Type::String, budget, at)?
        }
        Instruction::StringContains { .. } | Instruction::StringEquals { .. } => {
            binary(state, Type::String, Type::String, Type::Bool, budget, at)?
        }
        Instruction::IntNeg { .. } => unary(state, Type::Int, Type::Int, budget, at)?,
        Instruction::IntMultiply { .. }
        | Instruction::IntDivide { .. }
        | Instruction::IntAdd { .. }
        | Instruction::IntSubtract { .. }
        | Instruction::IntBitAnd { .. }
        | Instruction::IntBitOr { .. }
        | Instruction::IntBitXor { .. }
        | Instruction::IntShiftLeft { .. }
        | Instruction::IntShiftRight { .. } => {
            binary(state, Type::Int, Type::Int, Type::Int, budget, at)?
        }
        Instruction::CryptoSha256 { .. } => {
            unary(state, Type::String, Type::String, budget, at)?
        }
        Instruction::CryptoHmacSha256 { .. } => {
            binary(state, Type::String, Type::String, Type::String, budget, at)?
        }
        Instruction::CryptoConstantTimeEq { .. } => {
            binary(state, Type::String, Type::String, Type::Bool, budget, at)?
        }
        Instruction::StringSliceChars { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            push(state, Type::String, budget, at)?;
        }
        Instruction::StringIndexOf { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            push(state, Type::Int, budget, at)?;
        }
        Instruction::CodecBase64UrlEncode { .. }
        | Instruction::CodecBase64UrlDecode { .. }
        | Instruction::CodecHexToBase64Url { .. }
        | Instruction::StringToLowerAscii { .. }
        | Instruction::StringToUpperAscii { .. }
        | Instruction::StringTrimAscii { .. } => {
            unary(state, Type::String, Type::String, budget, at)?
        }
        Instruction::PatternExecNative { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            push(state, Type::String, budget, at)?;
        }
        Instruction::JsonQueryNative { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            push(state, Type::String, budget, at)?;
        }
        Instruction::NetInspectNative { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            push(state, Type::String, budget, at)?;
        }
        Instruction::ViewLen { .. } => {
            expect_view_or_string(state, budget, at)?;
            push(state, Type::Int, budget, at)?;
        }
        Instruction::LoadViewU8 { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect_view_or_string(state, budget, at)?;
            push(state, Type::Int, budget, at)?;
        }
        Instruction::LoadRodataU32 { table_id, .. } => {
            if (*table_id as usize) >= program.rodata_tables().len() {
                return Err(at.error(PreparationErrorKind::InvalidRodataTable));
            }
            expect(state, &Type::Int, budget, at)?;
            push(state, Type::Int, budget, at)?;
        }
        Instruction::ScanRodataAc { table_id, .. } => {
            let Some(table) = program.rodata_tables().get(*table_id as usize) else {
                return Err(at.error(PreparationErrorKind::InvalidRodataTable));
            };
            if table.kind != lyi_hir::RodataTableKind::AcDfaV1 {
                return Err(at.error(PreparationErrorKind::InvalidRodataTable));
            }
            expect_view_or_string(state, budget, at)?;
            push(state, Type::Bool, budget, at)?;
        }
        Instruction::IntLess { .. }
        | Instruction::IntLessOrEqual { .. }
        | Instruction::IntGreater { .. }
        | Instruction::IntGreaterOrEqual { .. }
        | Instruction::IntEqual { .. }
        | Instruction::IntNotEqual { .. } => {
            binary(state, Type::Int, Type::Int, Type::Bool, budget, at)?
        }
        Instruction::OptionSomeInt { .. } => unary(state, Type::Int, Type::OptionInt, budget, at)?,
        Instruction::OptionNoneInt { .. } => push(state, Type::OptionInt, budget, at)?,
        Instruction::OptionUnwrapOrInt { .. } => {
            binary(state, Type::OptionInt, Type::Int, Type::Int, budget, at)?
        }
        Instruction::OptionIsSomeInt { .. } => {
            unary(state, Type::OptionInt, Type::Bool, budget, at)?
        }
        Instruction::ResultOkInt { .. } => unary(state, Type::Int, Type::ResultInt, budget, at)?,
        Instruction::ResultErrInt { .. } => {
            unary(state, Type::String, Type::ResultInt, budget, at)?
        }
        Instruction::ResultUnwrapOrInt { .. } => {
            binary(state, Type::ResultInt, Type::Int, Type::Int, budget, at)?
        }
        Instruction::ResultIsOkInt { .. } => unary(state, Type::ResultInt, Type::Bool, budget, at)?,
        Instruction::ResultErrorOrInt { .. } => binary(
            state,
            Type::ResultInt,
            Type::String,
            Type::String,
            budget,
            at,
        )?,
        Instruction::IntCheckedDivide { .. } => {
            binary(state, Type::Int, Type::Int, Type::ResultInt, budget, at)?
        }
        Instruction::TryOptionInt { .. } | Instruction::TryResultInt { .. } => {
            let container = if matches!(instruction, Instruction::TryOptionInt { .. }) {
                Type::OptionInt
            } else {
                Type::ResultInt
            };
            expect(state, &container, budget, at)?;
            budget.charge(1, at)?; // The implicit early-return edge; prefix may exist.
            if signature.return_type != container {
                return Err(at.error(PreparationErrorKind::InvalidTryReturn));
            }
            push(state, Type::Int, budget, at)?;
        }
        Instruction::StringLength { .. } => unary(state, Type::String, Type::Int, budget, at)?,
        Instruction::StringCharAt { .. } => {
            binary(state, Type::String, Type::Int, Type::Int, budget, at)?
        }
        Instruction::StringFromChar { .. } | Instruction::IntToString { .. } => {
            unary(state, Type::Int, Type::String, budget, at)?
        }
        Instruction::StringWithCharAt { .. } => {
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::Int, budget, at)?;
            expect(state, &Type::String, budget, at)?;
            push(state, Type::String, budget, at)?;
        }
        Instruction::IntFromString { .. } => {
            unary(state, Type::String, Type::ResultInt, budget, at)?
        }
        Instruction::LoadParam { index, .. } => {
            budget.charge(1, at)?;
            push(state, signature.parameter_types[*index].clone(), budget, at)?;
        }
        Instruction::StoreLocal { index, .. } => {
            expect(state, &signature.local_types[*index], budget, at)?;
            invalidate_local(state, *index, budget, at)?;
            budget.charge(1, at)?;
            state.initialized[*index] = true;
        }
        Instruction::LoadLocal { index, .. } => {
            budget.charge(1, at)?;
            if !state.initialized[*index] {
                return Err(at.error(PreparationErrorKind::UninitializedLocal));
            }
            budget.charge(1, at)?;
            let fact = state.local_tags[*index]
                .as_ref()
                .map(|_| StackFact::OriginLocal(*index));
            push_fact(
                state,
                signature.local_types[*index].clone(),
                fact,
                budget,
                at,
            )?;
        }
        Instruction::JumpIfFalse { target, .. } => {
            let condition = pop(state, budget, at)?;
            budget.charge(1, at)?;
            if condition.ty != Type::Bool {
                return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
            }
            let predicate = match condition.fact {
                Some(StackFact::Predicate(predicate)) => Some(predicate),
                Some(StackFact::OriginLocal(_)) | None => None,
            };
            return Ok(Flow::Branch(*target, predicate));
        }
        Instruction::Jump { target, .. } => return Ok(Flow::Jump(*target)),
        Instruction::Call { target, .. } => {
            let target = function_index(*target, at)?;
            budget.charge(1, at)?;
            let target = &signatures[target];
            for parameter in target.parameter_types.iter().rev() {
                expect(state, parameter, budget, at)?;
            }
            if target.return_type != Type::Unit {
                budget.charge(1, at)?;
                push(state, target.return_type.clone(), budget, at)?;
            }
        }
        Instruction::Print { .. } | Instruction::Println { .. } => {
            let ty = pop(state, budget, at)?;
            budget.charge(1, at)?;
            if !matches!(ty.ty, Type::String | Type::Bool | Type::Int | Type::Float) {
                return Err(at.error(PreparationErrorKind::OperandTypeMismatch));
            }
        }
        Instruction::Assert { .. } => expect(state, &Type::Bool, budget, at)?,
        Instruction::Pop { .. } => {
            let ty = pop(state, budget, at)?;
            budget.charge(1, at)?;
            if ty.ty == Type::Unit {
                return Err(at.error(PreparationErrorKind::UnitValueSlot));
            }
        }
        Instruction::Return { .. } => {
            budget.charge(1, at)?;
            if signature.return_type != Type::Unit || !state.stack.is_empty() {
                return Err(at.error(PreparationErrorKind::InvalidReturn));
            }
            return Ok(Flow::Stop);
        }
        Instruction::ReturnValue { .. } => {
            budget.charge(1, at)?;
            if signature.return_type == Type::Unit
                || state.stack.len() != 1
                || state.stack[0].ty != signature.return_type
            {
                return Err(at.error(PreparationErrorKind::InvalidReturn));
            }
            return Ok(Flow::Stop);
        }
    }
    Ok(Flow::Next)
}

fn verify_function(
    program: &BytecodeProgram,
    function: &BytecodeFunction,
    signature: &FunctionSignature,
    id: FunctionId,
    budget: &mut Budget<'_>,
) -> Result<(), PreparationError> {
    budget.charge(1, Location::function(id, function.span))?;
    let count = function.instructions.len();
    let at = Location::instruction(id, 0, function.instructions[0].span());
    let mut states: Vec<Option<State>> = budget.vector(count, at)?;
    budget.slots_work(count, at)?;
    states.resize_with(count, || None);
    let mut queued = budget.vector(count, at)?;
    budget.slots_work(count, at)?;
    queued.resize(count, false);
    let mut pending = Vec::new();
    budget.saved(function.local_count, at)?;
    let mut initialized = budget.vector(function.local_count, at)?;
    budget.slots_work(function.local_count, at)?;
    initialized.resize(function.local_count, false);
    let local_tags = initial_local_tags(program, signature, budget, at)?;
    budget.charge(1, at)?;
    states[0] = Some(State {
        stack: Vec::new(),
        initialized,
        local_tags,
    });
    enqueue(0, &mut queued, &mut pending, budget, at)?;
    let signatures = program
        .signatures()
        .ok_or_else(|| at.error(PreparationErrorKind::MissingSignatures))?;
    while let Some(pc) = pending.last().copied() {
        let at = Location::instruction(id, pc, function.instructions[pc].span());
        budget.charge(2, at)?;
        pending.pop();
        queued[pc] = false;
        let incoming = states[pc].as_ref().expect("only saved states are queued");
        let mut output = copy_state(incoming, budget, at)?;
        let flow = transfer(
            program,
            &function.instructions[pc],
            &mut output,
            signature,
            signatures,
            budget,
            at,
        )?;
        let next = match flow {
            Flow::Stop => continue,
            Flow::Jump(target) => {
                let target_at =
                    Location::instruction(id, target, function.instructions[target].span());
                propagate(
                    target,
                    &output,
                    &mut states,
                    &mut queued,
                    &mut pending,
                    budget,
                    target_at,
                )?;
                continue;
            }
            Flow::Next | Flow::Branch(_, _) => {
                let next = add(pc, 1, at)?;
                if next >= count {
                    return Err(at.error(PreparationErrorKind::Fallthrough));
                }
                next
            }
        };
        if let Flow::Branch(target, predicate) = flow {
            let target_at = Location::instruction(id, target, function.instructions[target].span());
            if let Some(predicate) = predicate {
                let mut branch = copy_state(&output, budget, at)?;
                if refine_tags(&mut branch, predicate, false, budget, at)? {
                    propagate(
                        target,
                        &branch,
                        &mut states,
                        &mut queued,
                        &mut pending,
                        budget,
                        target_at,
                    )?;
                }
                if !refine_tags(&mut output, predicate, true, budget, at)? {
                    continue;
                }
            } else {
                propagate(
                    target,
                    &output,
                    &mut states,
                    &mut queued,
                    &mut pending,
                    budget,
                    target_at,
                )?;
            }
        }
        let next_at = Location::instruction(id, next, function.instructions[next].span());
        propagate(
            next,
            &output,
            &mut states,
            &mut queued,
            &mut pending,
            budget,
            next_at,
        )?;
    }
    for (pc, state) in states.iter().enumerate() {
        let at = Location::instruction(id, pc, function.instructions[pc].span());
        budget.charge(1, at)?;
        if state.is_none() {
            return Err(at.error(PreparationErrorKind::UnreachableInstruction));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> PreparationLimits {
        PreparationLimits {
            max_functions: usize::MAX,
            max_instructions: usize::MAX,
            max_type_slots: usize::MAX,
            max_stack_depth: usize::MAX,
            max_pending_nodes: usize::MAX,
            max_input_text_bytes: usize::MAX,
            max_saved_state_slots: u64::MAX,
            max_workspace_bytes: u64::MAX,
            max_work: u64::MAX,
        }
    }

    #[test]
    fn checked_counters_and_workspace_sizes_reject_overflow() {
        let at = Location::global();
        assert_eq!(
            add(usize::MAX, 1, at).unwrap_err().kind,
            PreparationErrorKind::ArithmeticOverflow
        );
        let limits = limits();
        let mut budget = Budget::new(&limits);
        assert_eq!(budget.charge(u64::MAX, at), Ok(()));
        assert_eq!(
            budget.charge(1, at).unwrap_err().kind,
            PreparationErrorKind::ArithmeticOverflow
        );
        let mut budget = Budget::new(&limits);
        assert_eq!(
            budget.workspace::<Type>(usize::MAX, at).unwrap_err().kind,
            PreparationErrorKind::ArithmeticOverflow
        );
        budget.usage.saved_state_slots = u64::MAX;
        assert_eq!(
            budget.saved(1, at).unwrap_err().kind,
            PreparationErrorKind::ArithmeticOverflow
        );
        budget.usage.workspace_bytes = u64::MAX;
        assert_eq!(
            budget.workspace::<u8>(1, at).unwrap_err().kind,
            PreparationErrorKind::ArithmeticOverflow
        );
    }
}
