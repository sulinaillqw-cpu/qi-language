//! Strict version-ten decoding and conservative scalar constraint recovery.
//! Symbolic cells are private proof terms, never public TypeRefs or wildcards.
use crate::codec::*;
use lyi_bytecode::{
    BytecodeFunction, BytecodeProgram, FunctionId, FunctionSignature, Instruction, Type,
    VerifiedProgram,
};
use lyi_diagnostics::{SourceId, Span};
use std::mem::size_of;

/// An immutable legacy program with a complete stack/type/control-flow proof.
/// Only copy/discard-only parameters may remain symbolic. Such proof terms
/// cannot be exported as new-format types or a checked-program credential.
#[derive(Debug)]
pub struct VerifiedLegacyArtifact {
    program: BytecodeProgram,
    checked: Option<VerifiedProgram>,
    symbolic_parameters: usize,
}
impl VerifiedLegacyArtifact {
    pub fn program(&self) -> &BytecodeProgram {
        &self.program
    }
    pub fn checked_program(&self) -> Option<&VerifiedProgram> {
        self.checked.as_ref()
    }
    pub fn symbolic_parameter_count(&self) -> usize {
        self.symbolic_parameters
    }
}

struct Meter<'a> {
    options: &'a CodecOptions<'a>,
    usage: CodecUsage,
    offset: usize,
}
impl<'a> Meter<'a> {
    fn error(&self, kind: CodecErrorKind) -> CodecError {
        CodecError {
            kind,
            offset: self.offset as u64,
            usage: self.usage,
        }
    }
    fn charge(&mut self, n: u64) -> Result<(), CodecError> {
        self.options
            .control
            .observe(n)
            .map_err(|e| self.error(CodecErrorKind::ControlAborted(e)))?;
        let work = self
            .usage
            .work
            .checked_add(n)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow))?;
        if work > self.options.limits.max_work {
            return Err(self.error(CodecErrorKind::LimitExceeded(CodecLimitKind::Work)));
        }
        self.usage.work = work;
        Ok(())
    }
    fn reserve<T>(&mut self, n: usize) -> Result<(), CodecError> {
        let bytes = n
            .checked_mul(size_of::<T>())
            .filter(|n| *n <= isize::MAX as usize)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow))?;
        self.charge(n as u64 + 1)?;
        let next = self
            .usage
            .workspace_bytes
            .checked_add(bytes as u64)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow))?;
        if next > self.options.limits.max_workspace_bytes {
            return Err(self.error(CodecErrorKind::LimitExceeded(
                CodecLimitKind::WorkspaceBytes,
            )));
        }
        self.usage.workspace_bytes = next;
        Ok(())
    }
    fn recovery(&self) -> CodecError {
        self.error(CodecErrorKind::LegacyRecovery)
    }
}

// Validation and copying alternate with observations. A checkpoint may end in
// the middle of a scalar, so at most three continuation bytes join its chunk.
fn owned_utf8(bytes: &[u8], m: &mut Meter<'_>) -> Result<String, CodecError> {
    m.reserve::<u8>(bytes.len())?;
    let mut result = String::with_capacity(bytes.len());
    let batch = m.options.limits.checkpoint_bytes;
    let mut start = 0;
    while start < bytes.len() {
        let mut end = start + batch.min(bytes.len() - start);
        let mut continuation = 0;
        while end < bytes.len() && (bytes[end] & 0xc0) == 0x80 && continuation < 3 {
            end += 1;
            continuation += 1;
        }
        m.charge((end - start) as u64)?;
        let chunk = std::str::from_utf8(&bytes[start..end])
            .map_err(|_| m.error(CodecErrorKind::InvalidUtf8))?;
        m.charge(chunk.len() as u64)?;
        result.push_str(chunk);
        start = end;
    }
    Ok(result)
}

fn copy_values<T: Copy>(values: &[T], m: &mut Meter<'_>) -> Result<Vec<T>, CodecError> {
    m.reserve::<T>(values.len())?;
    let mut result = Vec::with_capacity(values.len());
    let batch = (m.options.limits.checkpoint_bytes / size_of::<T>().max(1)).max(1);
    for chunk in values.chunks(batch) {
        m.charge(chunk.len() as u64)?;
        result.extend_from_slice(chunk);
    }
    Ok(result)
}

fn validate_structure(program: &BytecodeProgram, m: &mut Meter<'_>) -> Result<(), CodecError> {
    m.charge(1)?;
    let entry = program
        .functions
        .get(program.entry.index())
        .ok_or_else(|| m.recovery())?;
    if entry.arity != 0 {
        return Err(m.recovery());
    }
    for function in &program.functions {
        m.charge(1)?;
        for instruction in &function.instructions {
            m.charge(1)?;
            match instruction {
                Instruction::LoadParam { index, .. } if *index >= function.arity => {
                    return Err(m.recovery())
                }
                Instruction::LoadLocal { index, .. } | Instruction::StoreLocal { index, .. }
                    if *index >= function.local_count =>
                {
                    return Err(m.recovery())
                }
                Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. }
                    if *target >= function.instructions.len() =>
                {
                    return Err(m.recovery())
                }
                Instruction::Call { target, argc, .. } => {
                    let callee = program
                        .functions
                        .get(target.index())
                        .ok_or_else(|| m.recovery())?;
                    if *argc != callee.arity {
                        return Err(m.recovery());
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn copy_functions(
    program: &BytecodeProgram,
    m: &mut Meter<'_>,
) -> Result<Vec<BytecodeFunction>, CodecError> {
    m.reserve::<BytecodeFunction>(program.functions.len())?;
    let mut functions = Vec::with_capacity(program.functions.len());
    for function in &program.functions {
        m.charge(1)?;
        let name = owned_utf8(function.name.as_bytes(), m)?;
        m.reserve::<Instruction>(function.instructions.len())?;
        let mut instructions = Vec::with_capacity(function.instructions.len());
        for instruction in &function.instructions {
            m.charge(1)?;
            // The decoder only admits legacy scalar instructions. ConstString
            // is their sole owned payload; all other clones are constant size.
            instructions.push(match instruction {
                Instruction::ConstString { value, span } => Instruction::ConstString {
                    value: owned_utf8(value.as_bytes(), m)?,
                    span: *span,
                },
                _ => instruction.clone(),
            });
        }
        functions.push(BytecodeFunction::with_arity_and_locals(
            name,
            function.span,
            function.arity,
            function.local_count,
            instructions,
        ));
    }
    Ok(functions)
}

struct Reader<'b, 'a> {
    bytes: &'b [u8],
    meter: Meter<'a>,
}
impl<'b, 'a> Reader<'b, 'a> {
    fn take(&mut self, n: usize) -> Result<&'b [u8], CodecError> {
        let end = self
            .meter
            .offset
            .checked_add(n)
            .ok_or_else(|| self.meter.error(CodecErrorKind::ArithmeticOverflow))?;
        if end > self.bytes.len() {
            return Err(self.meter.error(CodecErrorKind::Truncated));
        }
        self.meter.charge(n as u64)?;
        let result = &self.bytes[self.meter.offset..end];
        self.meter.offset = end;
        Ok(result)
    }
    fn u8(&mut self) -> Result<u8, CodecError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, CodecError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, CodecError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn span(&mut self) -> Result<Span, CodecError> {
        let id = self.u32()?;
        let start = self.u32()?;
        let end = self.u32()?;
        if end < start {
            return Err(self.meter.error(CodecErrorKind::InvalidSource));
        }
        Ok(Span::new(SourceId::new(id), start, end))
    }
    fn count(&mut self, max: usize, kind: CodecLimitKind) -> Result<usize, CodecError> {
        let n = self.u32()? as usize;
        if n > max {
            return Err(self.meter.error(CodecErrorKind::LimitExceeded(kind)));
        }
        Ok(n)
    }
    fn text(&mut self) -> Result<String, CodecError> {
        let n = self.count(
            self.meter.options.limits.max_one_text_bytes,
            CodecLimitKind::OneTextBytes,
        )?;
        let next = self
            .meter
            .usage
            .text_bytes
            .checked_add(n as u64)
            .ok_or_else(|| self.meter.error(CodecErrorKind::ArithmeticOverflow))?;
        if next > self.meter.options.limits.max_text_bytes {
            return Err(self
                .meter
                .error(CodecErrorKind::LimitExceeded(CodecLimitKind::TextBytes)));
        }
        let bytes = self.take(n)?;
        let text = owned_utf8(bytes, &mut self.meter)?;
        self.meter.usage.text_bytes = next;
        Ok(text)
    }
    fn instruction(&mut self) -> Result<Instruction, CodecError> {
        let op = self.u8()?;
        let text = if op == 1 { Some(self.text()?) } else { None };
        let boolean = if op == 2 {
            let b = self.u8()?;
            if b > 1 {
                return Err(self.meter.error(CodecErrorKind::InvalidBool));
            }
            b != 0
        } else {
            false
        };
        let a = if matches!(op, 9 | 10 | 14 | 15 | 16 | 17) {
            self.u32()? as usize
        } else {
            0
        };
        let b = if op == 9 { self.u32()? as usize } else { 0 };
        let integer = if op == 20 {
            i64::from_le_bytes(self.take(8)?.try_into().unwrap())
        } else {
            0
        };
        if !matches!(op, 1 | 2 | 4..=51) {
            return Err(self.meter.error(CodecErrorKind::InvalidInstruction));
        }
        let span = self.span()?;
        use Instruction::*;
        Ok(match op {
            1 => ConstString {
                value: text.unwrap(),
                span,
            },
            2 => ConstBool {
                value: boolean,
                span,
            },
            4 => Print { span },
            5 => Println { span },
            6 => Pop { span },
            7 => Return { span },
            8 => Assert { span },
            9 => Call {
                target: FunctionId::new(a as u32),
                argc: b,
                span,
            },
            10 => LoadParam { index: a, span },
            11 => ReturnValue { span },
            12 => StringIsEmpty { span },
            13 => PathIsAbsolute { span },
            14 => StoreLocal { index: a, span },
            15 => LoadLocal { index: a, span },
            16 => JumpIfFalse { target: a, span },
            17 => Jump { target: a, span },
            18 => StringConcat { span },
            19 => StringContains { span },
            20 => ConstInt {
                value: integer,
                span,
            },
            21 => IntNeg { span },
            22 => IntMultiply { span },
            23 => IntDivide { span },
            24 => IntAdd { span },
            25 => IntSubtract { span },
            26 => IntLess { span },
            27 => IntLessOrEqual { span },
            28 => IntGreater { span },
            29 => IntGreaterOrEqual { span },
            30 => IntEqual { span },
            31 => IntNotEqual { span },
            32 => OptionSomeInt { span },
            33 => OptionNoneInt { span },
            34 => OptionUnwrapOrInt { span },
            35 => OptionIsSomeInt { span },
            36 => ResultOkInt { span },
            37 => ResultErrInt { span },
            38 => ResultUnwrapOrInt { span },
            39 => ResultIsOkInt { span },
            40 => ResultErrorOrInt { span },
            41 => IntCheckedDivide { span },
            42 => TryOptionInt { span },
            43 => TryResultInt { span },
            44 => StringLength { span },
            45 => StringCharAt { span },
            46 => StringFromChar { span },
            47 => StringWithCharAt { span },
            48 => IntFromString { span },
            49 => InputLine { span },
            50 => StringEquals { span },
            51 => IntToString { span },
            _ => unreachable!(),
        })
    }
}

const UNIT: u8 = 1;
const STRING: u8 = 2;
const BOOL: u8 = 4;
const INT: u8 = 8;
const OPTION: u8 = 16;
const RESULT: u8 = 32;
const VALUES: u8 = 62;
const U: usize = 0;
const S: usize = 1;
const B: usize = 2;
const I: usize = 3;
const O: usize = 4;
const R: usize = 5;
#[derive(Clone, Copy)]
struct Cell {
    parent: usize,
    rank: u8,
    domain: u8,
    sensitive: bool,
}
struct Cells {
    items: Vec<Cell>,
}
impl Cells {
    fn new(capacity: usize, m: &mut Meter<'_>) -> Result<Self, CodecError> {
        if capacity as u64 > m.options.limits.max_legacy_cells {
            return Err(m.error(CodecErrorKind::LimitExceeded(CodecLimitKind::LegacyCells)));
        }
        m.reserve::<Cell>(capacity)?;
        let mut result = Self {
            items: Vec::with_capacity(capacity),
        };
        for bit in [UNIT, STRING, BOOL, INT, OPTION, RESULT] {
            result.add(bit, m)?;
        }
        Ok(result)
    }
    fn add(&mut self, domain: u8, m: &mut Meter<'_>) -> Result<usize, CodecError> {
        if self.items.len() as u64 >= m.options.limits.max_legacy_cells {
            return Err(m.error(CodecErrorKind::LimitExceeded(CodecLimitKind::LegacyCells)));
        }
        m.charge(1)?;
        if self.items.len() == self.items.capacity() {
            return Err(m.error(CodecErrorKind::ArithmeticOverflow));
        }
        let id = self.items.len();
        self.items.push(Cell {
            parent: id,
            rank: 0,
            domain,
            sensitive: false,
        });
        Ok(id)
    }
    fn root(&mut self, mut n: usize, m: &mut Meter<'_>) -> Result<usize, CodecError> {
        while self.items[n].parent != n {
            m.charge(1)?;
            let parent = self.items[n].parent;
            self.items[n].parent = self.items[parent].parent;
            n = parent;
        }
        Ok(n)
    }
    fn domain(&mut self, n: usize, m: &mut Meter<'_>) -> Result<u8, CodecError> {
        let root = self.root(n, m)?;
        Ok(self.items[root].domain)
    }
    fn intersect(
        &mut self,
        n: usize,
        domain: u8,
        sensitive: bool,
        m: &mut Meter<'_>,
    ) -> Result<(), CodecError> {
        let root = self.root(n, m)?;
        m.charge(1)?;
        let next = self.items[root].domain & domain;
        if next == 0 {
            return Err(m.recovery());
        }
        self.items[root].domain = next;
        self.items[root].sensitive |= sensitive;
        Ok(())
    }
    fn unify(&mut self, a: usize, b: usize, m: &mut Meter<'_>) -> Result<(), CodecError> {
        let mut a = self.root(a, m)?;
        let mut b = self.root(b, m)?;
        m.charge(1)?;
        if a == b {
            return Ok(());
        }
        let domain = self.items[a].domain & self.items[b].domain;
        if domain == 0 {
            return Err(m.recovery());
        }
        if self.items[a].rank < self.items[b].rank {
            std::mem::swap(&mut a, &mut b);
        }
        self.items[b].parent = a;
        self.items[a].domain = domain;
        self.items[a].sensitive |= self.items[b].sensitive;
        if self.items[a].rank == self.items[b].rank {
            self.items[a].rank += 1;
        }
        Ok(())
    }
}
struct Signature {
    params: Vec<usize>,
    locals: Vec<usize>,
    result: usize,
    has_value: bool,
}
struct State {
    stack: Vec<usize>,
    initialized: Vec<bool>,
}
fn state_copy(s: &State, m: &mut Meter<'_>) -> Result<State, CodecError> {
    Ok(State {
        stack: copy_values(&s.stack, m)?,
        initialized: copy_values(&s.initialized, m)?,
    })
}
fn pop(s: &mut State, m: &mut Meter<'_>) -> Result<usize, CodecError> {
    m.charge(1)?;
    s.stack.pop().ok_or_else(|| m.recovery())
}
fn capacity<T>(values: &mut Vec<T>, m: &mut Meter<'_>) -> Result<(), CodecError> {
    if values.len() == values.capacity() {
        let target = values
            .capacity()
            .max(1)
            .checked_mul(2)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow))?;
        m.reserve::<T>(target)?;
        values.reserve_exact(target - values.len());
    }
    Ok(())
}
fn push(s: &mut State, id: usize, m: &mut Meter<'_>) -> Result<(), CodecError> {
    if s.stack.len() >= m.options.preparation.max_stack_depth {
        return Err(m.recovery());
    }
    capacity(&mut s.stack, m)?;
    m.charge(1)?;
    s.stack.push(id);
    Ok(())
}
fn expect(s: &mut State, id: usize, c: &mut Cells, m: &mut Meter<'_>) -> Result<(), CodecError> {
    let actual = pop(s, m)?;
    c.unify(actual, id, m)
}
fn unary(
    s: &mut State,
    a: usize,
    out: usize,
    c: &mut Cells,
    m: &mut Meter<'_>,
) -> Result<(), CodecError> {
    expect(s, a, c, m)?;
    push(s, out, m)
}
fn binary(
    s: &mut State,
    a: usize,
    b: usize,
    out: usize,
    c: &mut Cells,
    m: &mut Meter<'_>,
) -> Result<(), CodecError> {
    expect(s, b, c, m)?;
    expect(s, a, c, m)?;
    push(s, out, m)
}
fn merge(
    target: usize,
    state: &State,
    states: &mut [Option<State>],
    pending: &mut Vec<usize>,
    c: &mut Cells,
    m: &mut Meter<'_>,
) -> Result<(), CodecError> {
    m.charge(1)?;
    let slot = states.get_mut(target).ok_or_else(|| m.recovery())?;
    if let Some(previous) = slot {
        if previous.stack.len() != state.stack.len() {
            return Err(m.recovery());
        }
        for (a, b) in previous.stack.iter().zip(&state.stack) {
            c.unify(*a, *b, m)?;
        }
        let mut changed = false;
        for (a, b) in previous.initialized.iter_mut().zip(&state.initialized) {
            m.charge(1)?;
            if *a && !*b {
                *a = false;
                changed = true;
            }
        }
        if changed {
            if pending.len() >= m.options.preparation.max_pending_nodes {
                return Err(m.recovery());
            }
            capacity(pending, m)?;
            pending.push(target);
        }
    } else {
        if pending.len() >= m.options.preparation.max_pending_nodes {
            return Err(m.recovery());
        }
        capacity(pending, m)?;
        *slot = Some(state_copy(state, m)?);
        pending.push(target);
    }
    Ok(())
}
fn recover(
    program: &BytecodeProgram,
    m: &mut Meter<'_>,
) -> Result<(Option<VerifiedProgram>, usize), CodecError> {
    // All recursive call constraints use the same union-find cells, giving a
    // monotone fixed point over recursive SCCs without executing any program.
    let mut cell_capacity = 6usize;
    for function in &program.functions {
        cell_capacity = cell_capacity
            .checked_add(function.arity)
            .and_then(|n| n.checked_add(function.local_count))
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow))?;
        m.charge(1)?;
    }
    let mut cells = Cells::new(cell_capacity, m)?;
    m.reserve::<Signature>(program.functions.len())?;
    let mut signatures = Vec::with_capacity(program.functions.len());
    for function in &program.functions {
        let mut has_value = false;
        let mut has_unit = false;
        for instruction in &function.instructions {
            m.charge(1)?;
            has_value |= matches!(instruction, Instruction::ReturnValue { .. });
            has_unit |= matches!(instruction, Instruction::Return { .. });
        }
        if has_value && has_unit {
            return Err(m.recovery());
        }
        m.reserve::<usize>(function.arity)?;
        m.reserve::<usize>(function.local_count)?;
        let mut params = Vec::with_capacity(function.arity);
        for _ in 0..function.arity {
            params.push(cells.add(VALUES, m)?);
        }
        let mut locals = Vec::with_capacity(function.local_count);
        for _ in 0..function.local_count {
            locals.push(cells.add(VALUES, m)?);
        }
        let result = if has_value {
            let id = cells.add(VALUES, m)?;
            cells.intersect(id, VALUES, true, m)?;
            id
        } else {
            U
        };
        signatures.push(Signature {
            params,
            locals,
            result,
            has_value,
        });
    }
    for (function_index, function) in program.functions.iter().enumerate() {
        if function.instructions.is_empty() {
            return Err(m.recovery());
        }
        let signature = &signatures[function_index];
        m.reserve::<Option<State>>(function.instructions.len())?;
        let mut states = Vec::with_capacity(function.instructions.len());
        let batch = (m.options.limits.checkpoint_bytes / size_of::<Option<State>>()).max(1);
        while states.len() < function.instructions.len() {
            let n = batch.min(function.instructions.len() - states.len());
            m.charge(n as u64)?;
            states.resize_with(states.len() + n, || None);
        }
        m.reserve::<bool>(function.local_count)?;
        let mut initialized = Vec::with_capacity(function.local_count);
        while initialized.len() < function.local_count {
            let n = m
                .options
                .limits
                .checkpoint_bytes
                .min(function.local_count - initialized.len());
            m.charge(n as u64)?;
            initialized.resize(initialized.len() + n, false);
        }
        let initial = State {
            stack: Vec::new(),
            initialized,
        };
        let mut pending = Vec::new();
        merge(0, &initial, &mut states, &mut pending, &mut cells, m)?;
        while let Some(pc) = pending.pop() {
            m.charge(1)?;
            let mut state = state_copy(states[pc].as_ref().unwrap(), m)?;
            let instruction = &function.instructions[pc];
            let mut stop = false;
            let mut jump = None;
            let mut branch = None;
            use Instruction::*;
            match instruction {
                ConstString { .. } | InputLine { .. } => push(&mut state, S, m)?,
                ConstBool { .. } => push(&mut state, B, m)?,
                ConstInt { .. } => push(&mut state, I, m)?,
                OptionNoneInt { .. } => push(&mut state, O, m)?,
                LoadParam { index, .. } => push(
                    &mut state,
                    *signature.params.get(*index).ok_or_else(|| m.recovery())?,
                    m,
                )?,
                LoadLocal { index, .. } => {
                    if !*state.initialized.get(*index).ok_or_else(|| m.recovery())? {
                        return Err(m.recovery());
                    }
                    push(&mut state, signature.locals[*index], m)?;
                }
                StoreLocal { index, .. } => {
                    let target = *signature.locals.get(*index).ok_or_else(|| m.recovery())?;
                    expect(&mut state, target, &mut cells, m)?;
                    state.initialized[*index] = true;
                }
                Pop { .. } => {
                    pop(&mut state, m)?;
                }
                Print { .. } | Println { .. } => {
                    let id = pop(&mut state, m)?;
                    cells.intersect(id, STRING | BOOL | INT, true, m)?;
                }
                Assert { .. } | JumpIfFalse { .. } => {
                    expect(&mut state, B, &mut cells, m)?;
                    if let JumpIfFalse { target, .. } = instruction {
                        branch = Some(*target);
                    }
                }
                Jump { target, .. } => jump = Some(*target),
                Call { target, argc, .. } => {
                    let callee = signatures.get(target.index()).ok_or_else(|| m.recovery())?;
                    if *argc != callee.params.len() {
                        return Err(m.recovery());
                    }
                    for arg in callee.params.iter().rev() {
                        expect(&mut state, *arg, &mut cells, m)?;
                    }
                    if callee.has_value {
                        push(&mut state, callee.result, m)?;
                    }
                }
                Return { .. } => {
                    if !state.stack.is_empty() || signature.has_value {
                        return Err(m.recovery());
                    }
                    stop = true;
                }
                ReturnValue { .. } => {
                    if state.stack.len() != 1 || !signature.has_value {
                        return Err(m.recovery());
                    }
                    expect(&mut state, signature.result, &mut cells, m)?;
                    stop = true;
                }
                StringIsEmpty { .. } | PathIsAbsolute { .. } => {
                    unary(&mut state, S, B, &mut cells, m)?
                }
                StringConcat { .. } => binary(&mut state, S, S, S, &mut cells, m)?,
                StringContains { .. } | StringEquals { .. } => {
                    binary(&mut state, S, S, B, &mut cells, m)?
                }
                IntNeg { .. } => unary(&mut state, I, I, &mut cells, m)?,
                IntMultiply { .. } | IntDivide { .. } | IntAdd { .. } | IntSubtract { .. } => {
                    binary(&mut state, I, I, I, &mut cells, m)?
                }
                IntLess { .. }
                | IntLessOrEqual { .. }
                | IntGreater { .. }
                | IntGreaterOrEqual { .. }
                | IntEqual { .. }
                | IntNotEqual { .. } => binary(&mut state, I, I, B, &mut cells, m)?,
                OptionSomeInt { .. } => unary(&mut state, I, O, &mut cells, m)?,
                OptionUnwrapOrInt { .. } => binary(&mut state, O, I, I, &mut cells, m)?,
                OptionIsSomeInt { .. } => unary(&mut state, O, B, &mut cells, m)?,
                ResultOkInt { .. } => unary(&mut state, I, R, &mut cells, m)?,
                ResultErrInt { .. } => unary(&mut state, S, R, &mut cells, m)?,
                ResultUnwrapOrInt { .. } => binary(&mut state, R, I, I, &mut cells, m)?,
                ResultIsOkInt { .. } => unary(&mut state, R, B, &mut cells, m)?,
                ResultErrorOrInt { .. } => binary(&mut state, R, S, S, &mut cells, m)?,
                IntCheckedDivide { .. } => binary(&mut state, I, I, R, &mut cells, m)?,
                TryOptionInt { .. } | TryResultInt { .. } => {
                    let container = if matches!(instruction, TryOptionInt { .. }) {
                        O
                    } else {
                        R
                    };
                    if !signature.has_value {
                        return Err(m.recovery());
                    }
                    cells.unify(signature.result, container, m)?;
                    unary(&mut state, container, I, &mut cells, m)?;
                }
                StringLength { .. } => unary(&mut state, S, I, &mut cells, m)?,
                StringCharAt { .. } => binary(&mut state, S, I, I, &mut cells, m)?,
                StringFromChar { .. } | IntToString { .. } => {
                    unary(&mut state, I, S, &mut cells, m)?
                }
                StringWithCharAt { .. } => {
                    expect(&mut state, I, &mut cells, m)?;
                    binary(&mut state, S, I, S, &mut cells, m)?;
                }
                IntFromString { .. } => unary(&mut state, S, R, &mut cells, m)?,
                _ => return Err(m.recovery()),
            }
            if stop {
                continue;
            }
            if let Some(target) = jump {
                merge(target, &state, &mut states, &mut pending, &mut cells, m)?;
                continue;
            }
            if let Some(target) = branch {
                merge(target, &state, &mut states, &mut pending, &mut cells, m)?;
            }
            merge(pc + 1, &state, &mut states, &mut pending, &mut cells, m)?;
        }
        for state in &states {
            m.charge(1)?;
            if state.is_none() {
                return Err(m.recovery());
            }
        }
    }
    // Unknowns may only survive operations whose safety is type-independent.
    for index in 0..cells.items.len() {
        m.charge(1)?;
        let root = cells.root(index, m)?;
        let cell = cells.items[root];
        if cell.sensitive && !cell.domain.is_power_of_two() {
            return Err(m.recovery());
        }
    }
    let mut symbolic = 0;
    let mut all_concrete = true;
    for signature in &signatures {
        m.charge(1)?;
        for param in &signature.params {
            m.charge(1)?;
            if !cells.domain(*param, m)?.is_power_of_two() {
                symbolic += 1;
                all_concrete = false;
            }
        }
        for local in &signature.locals {
            m.charge(1)?;
            if !cells.domain(*local, m)?.is_power_of_two() {
                all_concrete = false;
            }
        }
    }
    if !all_concrete {
        return Ok((None, symbolic));
    }
    let scalar = |domain| match domain {
        UNIT => Type::Unit,
        STRING => Type::String,
        BOOL => Type::Bool,
        INT => Type::Int,
        OPTION => Type::OptionInt,
        RESULT => Type::ResultInt,
        _ => unreachable!(),
    };
    m.reserve::<FunctionSignature>(signatures.len())?;
    let mut typed = Vec::with_capacity(signatures.len());
    for sig in &signatures {
        m.charge(1)?;
        let slots = sig
            .params
            .len()
            .checked_add(sig.locals.len())
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow))?;
        m.reserve::<Type>(slots)?;
        let mut params = Vec::with_capacity(sig.params.len());
        for id in &sig.params {
            m.charge(1)?;
            params.push(scalar(cells.domain(*id, m)?));
        }
        let mut locals = Vec::with_capacity(sig.locals.len());
        for id in &sig.locals {
            m.charge(1)?;
            locals.push(scalar(cells.domain(*id, m)?));
        }
        typed.push(FunctionSignature::new(
            params,
            scalar(cells.domain(sig.result, m)?),
            locals,
        ));
    }
    // Preserve the proven legacy snapshot separately. This clone is explicitly
    // charged, and the checked adapter repeats the standard complete verifier.
    let functions = copy_functions(program, m)?;
    let typed_program = BytecodeProgram::typed(program.entry, functions, None, typed);
    let aborted = std::cell::Cell::new(None);
    let observe = || match m.options.control.observe(0) {
        Ok(()) => true,
        Err(error) => {
            aborted.set(Some(error));
            false
        }
    };
    // prepare_program has independent finite limits; raw parser/recovery work
    // and allocation counters remain in the codec usage, never reset here.
    let prepared =
        lyi_bytecode::prepare_program_controlled(typed_program, m.options.preparation, &observe);
    if let Some(error) = aborted.get() {
        return Err(m.error(CodecErrorKind::ControlAborted(error)));
    }
    let checked = prepared.map_err(|error| m.error(CodecErrorKind::Preparation(error.kind)))?;
    Ok((Some(checked), symbolic))
}

pub(crate) fn decode_v10(
    bytes: &[u8],
    options: &CodecOptions<'_>,
) -> Result<DecodedArtifact, CodecError> {
    let meter = Meter {
        options,
        usage: CodecUsage {
            input_bytes: bytes.len() as u64,
            ..CodecUsage::default()
        },
        offset: 0,
    };
    if options.limits.checkpoint_bytes == 0 || options.limits.checkpoint_bytes > 65536 {
        return Err(meter.error(CodecErrorKind::InvalidLength));
    }
    if bytes.len() as u64 > options.limits.max_file_bytes {
        return Err(meter.error(CodecErrorKind::LimitExceeded(CodecLimitKind::FileBytes)));
    }
    let mut r = Reader { bytes, meter };
    if r.take(6)? != b"LYIBC\0" {
        return Err(r.meter.error(CodecErrorKind::BadMagic));
    }
    if r.u16()? != 10 {
        return Err(r.meter.error(CodecErrorKind::UnsupportedVersion));
    }
    let entry = FunctionId::new(r.u32()?);
    let count = r.count(options.limits.max_functions, CodecLimitKind::Functions)?;
    if count > bytes.len().saturating_sub(r.meter.offset) / 28 {
        return Err(r.meter.error(CodecErrorKind::Truncated));
    }
    r.meter.reserve::<BytecodeFunction>(count)?;
    let mut functions = Vec::with_capacity(count);
    let mut total_instructions = 0usize;
    let mut total_parameters = 0usize;
    let mut total_locals = 0usize;
    for _ in 0..count {
        let name = r.text()?;
        let span = r.span()?;
        let arity = r.count(options.limits.max_parameters, CodecLimitKind::Parameters)?;
        total_parameters = total_parameters
            .checked_add(arity)
            .ok_or_else(|| r.meter.error(CodecErrorKind::ArithmeticOverflow))?;
        if total_parameters > options.limits.max_parameters {
            return Err(r
                .meter
                .error(CodecErrorKind::LimitExceeded(CodecLimitKind::Parameters)));
        }
        let local_count = r.count(options.limits.max_locals, CodecLimitKind::Locals)?;
        total_locals = total_locals
            .checked_add(local_count)
            .ok_or_else(|| r.meter.error(CodecErrorKind::ArithmeticOverflow))?;
        if total_locals > options.limits.max_locals {
            return Err(r
                .meter
                .error(CodecErrorKind::LimitExceeded(CodecLimitKind::Locals)));
        }
        let length = r.count(
            options.limits.max_instructions,
            CodecLimitKind::Instructions,
        )?;
        total_instructions = total_instructions
            .checked_add(length)
            .ok_or_else(|| r.meter.error(CodecErrorKind::ArithmeticOverflow))?;
        if total_instructions > options.limits.max_instructions {
            return Err(r
                .meter
                .error(CodecErrorKind::LimitExceeded(CodecLimitKind::Instructions)));
        }
        if length > bytes.len().saturating_sub(r.meter.offset) / 13 {
            return Err(r.meter.error(CodecErrorKind::Truncated));
        }
        r.meter.reserve::<Instruction>(length)?;
        let mut instructions = Vec::with_capacity(length);
        for _ in 0..length {
            instructions.push(r.instruction()?);
        }
        functions.push(BytecodeFunction::with_arity_and_locals(
            name,
            span,
            arity,
            local_count,
            instructions,
        ));
    }
    if r.meter.offset != bytes.len() {
        return Err(r.meter.error(CodecErrorKind::TrailingBytes));
    }
    let program = BytecodeProgram::new(entry, functions);
    // Bounded structural checks catch every index before the recovery walk.
    validate_structure(&program, &mut r.meter)?;
    let (checked, symbolic_parameters) = recover(&program, &mut r.meter)?;
    Ok(DecodedArtifact {
        program: DecodedProgram::Legacy(VerifiedLegacyArtifact {
            program,
            checked,
            symbolic_parameters,
        }),
        metadata: ArtifactMetadata {
            sources: Vec::new(),
            types: Vec::new(),
        },
        usage: r.meter.usage,
    })
}
