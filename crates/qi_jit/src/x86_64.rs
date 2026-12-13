#![allow(dead_code)]

//! Native x86-64 machine-code compiler for verified `lyi_bytecode` programs.
//!
//! Compiles all JIT-eligible scalar functions in a `VerifiedProgram` into a
//! single contiguous, 64-byte cache-line-aligned W^X (`RX`) executable buffer
//! with direct `call rel32` linking, basic-block fuel metering, periodic
//! cooperative cancellation/deadline checks, hardware overflow/div-zero/shift
//! traps, and O(1) trap unwinding.

use std::collections::{HashMap, HashSet};

use lyi_bytecode::{BytecodeFunction, BytecodeProgram, FunctionId, Instruction, Type};
use lyi_diagnostics::Span;
use lyi_hir::schema::{RawDeclKind, RawType, Schema, SchemaTypeId};

use crate::memory::ExecutableBuffer;

/// Fault codes written by JIT machine code into `JitContext::fault_code`.
pub const FAULT_NONE: u64 = 0;
pub const FAULT_LIMIT_INSTRUCTIONS: u64 = 1;
pub const FAULT_CANCELLED: u64 = 2;
pub const FAULT_DIV_ZERO: u64 = 3;
pub const FAULT_INT_OVERFLOW: u64 = 4;
pub const FAULT_SHIFT_RANGE: u64 = 5;
pub const FAULT_ASSERT_FAILED: u64 = 6;
pub const FAULT_CALL_DEPTH: u64 = 7;
pub const FAULT_FLOAT_NON_FINITE: u64 = 8;
pub const FAULT_DEADLINE: u64 = 9;
pub const FAULT_FLOAT_DIV_ZERO: u64 = 10;
pub const FAULT_FLOAT_OUT_OF_RANGE: u64 = 11;
pub const FAULT_HOST_ERROR: u64 = 12;

/// Shared C-layout execution context pinned in `rbx` (x86-64) / `x19` (AArch64).
#[repr(C)]
pub struct JitContext {
    pub instructions: u64,          // +0
    pub max_instructions: u64,      // +8
    pub host_state: *const u8,      // +16 (points to HostInterruptState)
    pub call_depth: u64,            // +24
    pub max_call_depth: u64,        // +32
    pub entry_rsp: u64,             // +40 (16-byte aligned rsp/sp saved by trampoline)
    pub trap_target: u64,           // +48 (absolute address of trampoline trap_exit)
    pub fault_code: u64,            // +56
    pub fault_pc: u64,              // +64
    pub fault_fn: u64,              // +72
    pub return_value: i64,          // +80
    pub interrupt_fn: u64,          // +88 (extern "C" fn(*mut JitContext) -> u64)
    pub fault_op_kind: u64,         // +96 (0=+, 1=-, 2=*, 3=/, 4=neg, 5=<<, 6=>>)
    pub host_call_fn: u64,          // +104 (extern "C" fn(*mut JitContext, u32, *const i64, usize) -> u64)
    pub pod_in_ptr: *const u8,      // +112 (base pointer to caller C99 POD input buffer)
    pub pod_out_ptr: *mut u8,       // +120 (base pointer to caller C99 POD output buffer)
}

pub(crate) const OFF_INSTRUCTIONS: i32 = 0;
pub(crate) const OFF_MAX_INSTRUCTIONS: i32 = 8;
pub(crate) const OFF_CALL_DEPTH: i32 = 24;
pub(crate) const OFF_MAX_CALL_DEPTH: i32 = 32;
pub(crate) const OFF_ENTRY_RSP: i32 = 40;
pub(crate) const OFF_TRAP_TARGET: i32 = 48;
pub(crate) const OFF_FAULT_CODE: i32 = 56;
pub(crate) const OFF_FAULT_PC: i32 = 64;
pub(crate) const OFF_FAULT_FN: i32 = 72;
pub(crate) const OFF_RETURN_VALUE: i32 = 80;
pub(crate) const OFF_INTERRUPT_FN: i32 = 88;
pub(crate) const OFF_FAULT_OP_KIND: i32 = 96;
pub(crate) const OFF_HOST_CALL_FN: i32 = 104;
pub(crate) const OFF_POD_IN_PTR: i32 = 112;
pub(crate) const OFF_POD_OUT_PTR: i32 = 120;

pub const OP_ADD: u64 = 0;
pub const OP_SUB: u64 = 1;
pub const OP_MUL: u64 = 2;
pub const OP_DIV: u64 = 3;
pub const OP_NEG: u64 = 4;
pub const OP_SHL: u64 = 5;
pub const OP_SHR: u64 = 6;

pub(crate) const CANCEL_STRIDE: i32 = 64;

/// Ingress validation error returned directly by the unboxed POD native fast path
/// (exact 1:1 parity with `qi_host_sdk::pod::PodError`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PodJitInputError {
    SizeMismatch {
        direction: &'static str,
        expected: usize,
        actual: usize,
    },
    NonFiniteFloat {
        offset: usize,
    },
    InvalidBool {
        offset: usize,
        byte: u8,
    },
}

#[derive(Debug, Clone)]
pub(crate) enum JitPodType {
    Unit,
    Int,
    Float,
    Bool,
    Struct {
        size: usize,
        align: usize,
        fields: Vec<(usize, JitPodType)>,
    },
}

impl JitPodType {
    pub(crate) fn size(&self) -> usize {
        match self {
            Self::Unit => 0,
            Self::Int | Self::Float => 8,
            Self::Bool => 1,
            Self::Struct { size, .. } => *size,
        }
    }

    pub(crate) fn align(&self) -> usize {
        match self {
            Self::Unit | Self::Bool => 1,
            Self::Int | Self::Float => 8,
            Self::Struct { align, .. } => *align,
        }
    }

    pub(crate) fn has_padding(&self) -> bool {
        match self {
            Self::Unit | Self::Int | Self::Float | Self::Bool => false,
            Self::Struct { size, fields, .. } => {
                let mut cursor = 0usize;
                for (foff, fty) in fields {
                    if *foff != cursor || fty.has_padding() {
                        return true;
                    }
                    cursor += fty.size();
                }
                cursor != *size
            }
        }
    }

    pub(crate) fn all_scalar_fields(&self) -> bool {
        match self {
            Self::Struct { fields, .. } => fields
                .iter()
                .all(|(_, fty)| !matches!(fty, Self::Struct { .. })),
            _ => false,
        }
    }

    pub(crate) fn collect_checks(
        &self,
        base_offset: usize,
        floats: &mut Vec<usize>,
        bools: &mut Vec<usize>,
    ) {
        match self {
            Self::Unit | Self::Int => {}
            Self::Float => floats.push(base_offset),
            Self::Bool => bools.push(base_offset),
            Self::Struct { fields, .. } => {
                for (foff, fty) in fields {
                    fty.collect_checks(base_offset + *foff, floats, bools);
                }
            }
        }
    }
}

pub(crate) fn align_up(offset: usize, align: usize) -> usize {
    if align <= 1 {
        offset
    } else {
        (offset + align - 1) & !(align - 1)
    }
}

fn resolve_pod_raw_type(schema: &Schema, raw: &RawType, depth: usize) -> Option<JitPodType> {
    if depth > 16 {
        return None;
    }
    match raw {
        RawType::Int => Some(JitPodType::Int),
        RawType::Float => Some(JitPodType::Float),
        RawType::Bool => Some(JitPodType::Bool),
        RawType::Named(id) => {
            let tid = schema.type_id(*id)?;
            resolve_pod_schema_struct(schema, &tid, depth + 1)
        }
        _ => None,
    }
}

pub(crate) fn resolve_pod_type(
    schema: Option<&Schema>,
    ty: &Type,
    depth: usize,
) -> Option<JitPodType> {
    if depth > 16 {
        return None;
    }
    match ty {
        Type::Unit => Some(JitPodType::Unit),
        Type::Int => Some(JitPodType::Int),
        Type::Float => Some(JitPodType::Float),
        Type::Bool => Some(JitPodType::Bool),
        Type::Named(id) => resolve_pod_schema_struct(schema?, id, depth + 1),
        _ => None,
    }
}

pub(crate) fn resolve_pod_schema_struct(
    schema: &Schema,
    id: &SchemaTypeId,
    depth: usize,
) -> Option<JitPodType> {
    if depth > 16 {
        return None;
    }
    let decl = schema.declaration(id).ok()?;
    let RawDeclKind::Struct(raw_fields) = &decl.kind else {
        return None;
    };
    let mut offset = 0usize;
    let mut max_align = 1usize;
    let mut fields = Vec::with_capacity(raw_fields.len());
    for rf in raw_fields {
        let fty = resolve_pod_raw_type(schema, &rf.ty, depth + 1)?;
        let fa = fty.align();
        max_align = max_align.max(fa);
        offset = align_up(offset, fa);
        let fsize = fty.size();
        fields.push((offset, fty));
        offset = offset.checked_add(fsize)?;
    }
    let size = align_up(offset, max_align);
    // Guard against huge structs overflowing stack arena budget
    if size > 4096 {
        return None;
    }
    Some(JitPodType::Struct {
        size,
        align: max_align,
        fields,
    })
}

pub(crate) struct PodEntryMeta {
    pub(crate) entry_offset: usize,
    pub(crate) in_bytes: usize,
    pub(crate) out_bytes: usize,
    pub(crate) out_has_padding: bool,
    pub(crate) param_count: usize,
    pub(crate) float_offsets: Vec<usize>,
    pub(crate) bool_offsets: Vec<usize>,
}

pub(crate) fn map_to_dense<T>(map: HashMap<u32, T>, num_fns: usize) -> Box<[Option<T>]> {
    let mut vec: Vec<Option<T>> = (0..num_fns).map(|_| None).collect();
    for (fid, val) in map {
        let idx = fid as usize;
        if idx >= vec.len() {
            vec.resize_with(idx + 1, || None);
        }
        vec[idx] = Some(val);
    }
    vec.into_boxed_slice()
}

/// A compiled native x86-64 module containing one or more JIT-eligible scalar
/// and/or `@repr(c)` POD functions packed into a single 64-byte-aligned W^X
/// executable memory region.
///
/// Uses dense `FunctionId`-indexed `Box<[Option<...>]>` tables for O(1) zero-hash
/// dispatch on the nanosecond hot path.
pub struct CompiledX86Module {
    buffer: ExecutableBuffer,
    /// Dense `FunctionId -> byte offset` of outer C-ABI entry trampoline.
    entries: Box<[Option<usize>]>,
    /// Dense `FunctionId -> PodEntryMeta` for native unboxed Frame/POD entry & checks.
    pod_entries: Box<[Option<PodEntryMeta>]>,
    /// Exact instruction spans copied out for O(1) fault span lookup without retaining program.
    spans: HashMap<u32, Vec<Span>>,
    /// Dense `FunctionId -> return Type`.
    return_types: Box<[Option<Type>]>,
    /// Dense `FunctionId -> parameter Types`.
    param_types: Box<[Option<Vec<Type>>]>,
}

impl CompiledX86Module {
    pub fn mapped_bytes(&self) -> usize {
        self.buffer.mapped_bytes()
    }

    pub fn code_bytes(&self) -> usize {
        self.buffer.code_bytes()
    }

    #[inline(always)]
    pub fn has_function(&self, id: FunctionId) -> bool {
        self.entries
            .get(id.raw() as usize)
            .is_some_and(Option::is_some)
    }

    #[inline(always)]
    pub fn has_pod_function(&self, id: FunctionId) -> bool {
        self.pod_entries
            .get(id.raw() as usize)
            .is_some_and(Option::is_some)
    }

    #[inline(always)]
    pub fn param_types(&self, id: FunctionId) -> Option<&[Type]> {
        self.param_types
            .get(id.raw() as usize)
            .and_then(|o| o.as_deref())
    }

    #[inline(always)]
    pub fn return_type(&self, id: FunctionId) -> Option<&Type> {
        self.return_types
            .get(id.raw() as usize)
            .and_then(Option::as_ref)
    }

    pub fn fault_span(&self, fn_id: u32, pc: usize) -> Option<Span> {
        self.spans.get(&fn_id).and_then(|s| s.get(pc).copied())
    }

    /// Invokes a JIT-compiled scalar function directly on the host x86-64 CPU.
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    #[inline]
    pub fn invoke(&self, id: FunctionId, ctx: &mut JitContext, args: &[i64]) -> u64 {
        let offset = self.entries[id.raw() as usize].expect("verified JIT entry");
        // SAFETY: `offset` points to a valid C-ABI trampoline inside `self.buffer`
        // whose pages are marked `PAGE_EXECUTE_READ` / `PROT_READ | PROT_EXEC`.
        unsafe {
            let entry_ptr = self.buffer.as_ptr().add(offset);
            let func: extern "C" fn(*mut JitContext, *const i64) -> u64 =
                std::mem::transmute(entry_ptr);
            func(ctx as *mut JitContext, args.as_ptr())
        }
    }

    /// Invokes an unboxed `@repr(c)` POD function directly on the host x86-64 CPU
    /// with zero `ValueContext` / `CheckedValue` boxing and zero heap allocation.
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    #[inline]
    pub fn invoke_pod(
        &self,
        id: FunctionId,
        ctx: &mut JitContext,
        in_bytes: &[u8],
        out_buf: &mut [u8],
    ) -> Result<(u64, usize, usize), PodJitInputError> {
        let meta = self.pod_entries[id.raw() as usize]
            .as_ref()
            .expect("verified POD JIT entry");
        if in_bytes.len() != meta.in_bytes {
            return Err(PodJitInputError::SizeMismatch {
                direction: "input",
                expected: meta.in_bytes,
                actual: in_bytes.len(),
            });
        }
        if out_buf.len() < meta.out_bytes {
            return Err(PodJitInputError::SizeMismatch {
                direction: "output",
                expected: meta.out_bytes,
                actual: out_buf.len(),
            });
        }
        for &off in &meta.float_offsets {
            let bits = u64::from_le_bytes(in_bytes[off..off + 8].try_into().unwrap());
            if !f64::from_bits(bits).is_finite() {
                return Err(PodJitInputError::NonFiniteFloat { offset: off });
            }
        }
        for &off in &meta.bool_offsets {
            let b = in_bytes[off];
            if b > 1 {
                return Err(PodJitInputError::InvalidBool {
                    offset: off,
                    byte: b,
                });
            }
        }
        if meta.out_has_padding && meta.out_bytes > 0 {
            out_buf[..meta.out_bytes].fill(0);
        }
        // SAFETY: `meta.entry_offset` points to a verified C-ABI POD trampoline inside
        // `self.buffer` (RX pages), and `in_bytes`/`out_buf` sizes were just verified.
        let fault = unsafe {
            let entry_ptr = self.buffer.as_ptr().add(meta.entry_offset);
            let func: extern "C" fn(*mut JitContext, *const u8, *mut u8) -> u64 =
                std::mem::transmute(entry_ptr);
            func(ctx as *mut JitContext, in_bytes.as_ptr(), out_buf.as_mut_ptr())
        };
        if fault != FAULT_NONE && meta.out_bytes > 0 {
            out_buf[..meta.out_bytes].fill(0);
        }
        Ok((fault, meta.out_bytes, meta.param_count))
    }

    #[cfg(not(all(target_arch = "x86_64", any(windows, unix))))]
    pub fn invoke(&self, _id: FunctionId, _ctx: &mut JitContext, _args: &[i64]) -> u64 {
        FAULT_CANCELLED
    }

    #[cfg(not(all(target_arch = "x86_64", any(windows, unix))))]
    pub fn invoke_pod(
        &self,
        _id: FunctionId,
        _ctx: &mut JitContext,
        _in_bytes: &[u8],
        _out_buf: &mut [u8],
    ) -> Result<(u64, usize, usize), PodJitInputError> {
        Ok((FAULT_CANCELLED, 0, 0))
    }
}

fn is_scalar_type(ty: &Type) -> bool {
    matches!(ty, Type::Int | Type::Bool | Type::Float | Type::Unit)
}

fn is_jit_instruction(inst: &Instruction) -> bool {
    matches!(
        inst,
        Instruction::ConstInt { .. }
            | Instruction::ConstBool { .. }
            | Instruction::ConstFloat { .. }
            | Instruction::LoadParam { .. }
            | Instruction::LoadLocal { .. }
            | Instruction::StoreLocal { .. }
            | Instruction::Pop { .. }
            | Instruction::IntAdd { .. }
            | Instruction::IntSubtract { .. }
            | Instruction::IntMultiply { .. }
            | Instruction::IntDivide { .. }
            | Instruction::IntNeg { .. }
            | Instruction::IntBitAnd { .. }
            | Instruction::IntBitOr { .. }
            | Instruction::IntBitXor { .. }
            | Instruction::IntShiftLeft { .. }
            | Instruction::IntShiftRight { .. }
            | Instruction::IntLess { .. }
            | Instruction::IntLessOrEqual { .. }
            | Instruction::IntGreater { .. }
            | Instruction::IntGreaterOrEqual { .. }
            | Instruction::IntEqual { .. }
            | Instruction::IntNotEqual { .. }
            | Instruction::FloatAdd { .. }
            | Instruction::FloatSubtract { .. }
            | Instruction::FloatMultiply { .. }
            | Instruction::FloatDivide { .. }
            | Instruction::FloatNeg { .. }
            | Instruction::FloatLess { .. }
            | Instruction::FloatLessOrEqual { .. }
            | Instruction::FloatGreater { .. }
            | Instruction::FloatGreaterOrEqual { .. }
            | Instruction::FloatEqual { .. }
            | Instruction::FloatNotEqual { .. }
            | Instruction::IntToFloat { .. }
            | Instruction::FloatToInt { .. }
            | Instruction::Jump { .. }
            | Instruction::JumpIfFalse { .. }
            | Instruction::Call { .. }
            | Instruction::ReturnValue { .. }
            | Instruction::Return { .. }
            | Instruction::Assert { .. }
    )
}

fn is_pod_jit_instruction(inst: &Instruction) -> bool {
    is_jit_instruction(inst)
        || matches!(
            inst,
            Instruction::ReadField { .. } | Instruction::ConstructStruct { .. }
        )
}

pub(crate) const MAX_POD_STACK_ARENA_BYTES: usize = 65_536;

/// Computes the exact stack-frame arena footprint of a POD function so
/// eligibility checking rejects oversized frames before fixed-point call pruning.
pub(crate) fn estimate_pod_arena_bytes(program: &BytecodeProgram, fid: u32) -> Option<usize> {
    let f = program.functions.get(fid as usize)?;
    let sig = program.signatures()?.get(fid as usize)?;
    let schema = program.schema();
    let (_, max_stack) = compute_stack_depths(program, f).ok()?;
    let (is_bb_start, _) = compute_basic_blocks(f);
    let n = f.instructions.len();
    let mut arena_bytes = (f.local_count + max_stack).checked_mul(8)?;
    for lty in &sig.local_types {
        if let Some(JitPodType::Struct { size, .. }) = resolve_pod_type(schema, lty, 0) {
            arena_bytes = arena_bytes.checked_add(align_up(size.max(8), 8))?;
        }
    }
    for (pc_idx, inst) in f.instructions.iter().enumerate() {
        match inst {
            Instruction::ConstructStruct { ty, .. } => {
                let st = schema.and_then(|s| resolve_pod_schema_struct(s, ty, 0))?;
                let direct_to_out = pc_idx + 1 < n
                    && !is_bb_start[pc_idx + 1]
                    && matches!(f.instructions[pc_idx + 1], Instruction::ReturnValue { .. })
                    && sig.return_type == Type::Named(ty.clone());
                let direct_to_local = pc_idx + 1 < n
                    && !is_bb_start[pc_idx + 1]
                    && matches!(
                        f.instructions[pc_idx + 1],
                        Instruction::StoreLocal { index, .. }
                            if sig.local_types.get(index) == Some(&Type::Named(ty.clone()))
                    )
                    && st.all_scalar_fields();
                if !direct_to_out && !direct_to_local {
                    arena_bytes = arena_bytes.checked_add(align_up(st.size().max(8), 8))?;
                }
            }
            Instruction::Call { target, .. } => {
                let callee_sig = program.signatures()?.get(target.index())?;
                if let Some(JitPodType::Struct { size, .. }) =
                    resolve_pod_type(schema, &callee_sig.return_type, 0)
                {
                    if size > 0 {
                        // Scratch buffer + 8B saved caller `pod_out_ptr` slot.
                        arena_bytes = arena_bytes
                            .checked_add(align_up(size.max(8), 8))?
                            .checked_add(8)?;
                    }
                }
            }
            _ => {}
        }
    }
    Some(arena_bytes)
}

/// Computes the set of functions eligible for register-unboxed `@repr(c)` / `@layout(c)`
/// Frame native compilation. Every parameter, local, and return type must be a scalar or
/// recursively flat POD struct; `Call` instructions may target ANY function in
/// `scalar_eligible ∪ pod_eligible` (including synthetic `&&`/`||` logical helpers and
/// POD-struct-returning helpers!) via direct `call rel32` / `bl` linking inside the W^X module.
pub fn find_pod_eligible_functions(
    program: &BytecodeProgram,
    scalar_eligible: &HashSet<u32>,
) -> HashSet<u32> {
    let mut pod_eligible = HashSet::new();
    let Some(sigs) = program.signatures() else {
        return pod_eligible;
    };
    if sigs.len() != program.functions.len() {
        return pod_eligible;
    }
    let schema = program.schema();
    for (idx, (f, sig)) in program.functions.iter().zip(sigs.iter()).enumerate() {
        if f.instructions.is_empty() || f.instructions.len() > 8192 {
            continue;
        }
        if sig.parameter_types.len() != f.arity || sig.local_types.len() != f.local_count {
            continue;
        }
        let params_ok = sig
            .parameter_types
            .iter()
            .all(|t| resolve_pod_type(schema, t, 0).is_some());
        let locals_ok = sig
            .local_types
            .iter()
            .all(|t| resolve_pod_type(schema, t, 0).is_some());
        let ret_ok = resolve_pod_type(schema, &sig.return_type, 0).is_some();
        if !(params_ok && locals_ok && ret_ok) {
            continue;
        }
        if !f.instructions.iter().all(is_pod_jit_instruction) {
            continue;
        }
        let mut ops_ok = true;
        for inst in &f.instructions {
            match inst {
                Instruction::ReadField { ty, index, .. } => {
                    let Some(JitPodType::Struct { fields, .. }) =
                        schema.and_then(|s| resolve_pod_schema_struct(s, ty, 0))
                    else {
                        ops_ok = false;
                        break;
                    };
                    if *index >= fields.len() {
                        ops_ok = false;
                        break;
                    }
                }
                Instruction::ConstructStruct { ty, .. } => {
                    if schema
                        .and_then(|s| resolve_pod_schema_struct(s, ty, 0))
                        .is_none()
                    {
                        ops_ok = false;
                        break;
                    }
                }
                _ => {}
            }
        }
        if !ops_ok {
            continue;
        }
        let Some(arena) = estimate_pod_arena_bytes(program, idx as u32) else {
            continue;
        };
        if arena <= MAX_POD_STACK_ARENA_BYTES {
            pod_eligible.insert(idx as u32);
        }
    }

    // Fixed-point prune: every `Call` inside a POD function must target a compiled
    // scalar or POD function (POD-to-POD calls including `&&`/`||` helpers stay 100% native!).
    loop {
        let mut removed = Vec::new();
        for &fid in &pod_eligible {
            if let Some(f) = program.function(FunctionId::new(fid)) {
                for inst in &f.instructions {
                    if let Instruction::Call { target, .. } = inst {
                        let t = target.raw();
                        if !scalar_eligible.contains(&t) && !pod_eligible.contains(&t) {
                            removed.push(fid);
                            break;
                        }
                    }
                }
            }
        }
        if removed.is_empty() {
            break;
        }
        for fid in removed {
            pod_eligible.remove(&fid);
        }
    }

    pod_eligible
}

/// Computes the exact set of functions in `program` that are transitively
/// JIT-eligible (every instruction and every reachable callee is scalar/JIT-supported).
pub fn find_eligible_functions(program: &BytecodeProgram) -> HashSet<u32> {
    let Some(sigs) = program.signatures() else {
        return HashSet::new();
    };
    if sigs.len() != program.functions.len() {
        return HashSet::new();
    }
    let mut eligible: HashSet<u32> = HashSet::new();
    for (idx, (f, sig)) in program.functions.iter().zip(sigs.iter()).enumerate() {
        if f.instructions.is_empty() {
            continue;
        }
        let sig_ok = sig.parameter_types.len() == f.arity
            && sig.local_types.len() == f.local_count
            && sig.parameter_types.iter().all(is_scalar_type)
            && sig.local_types.iter().all(is_scalar_type)
            && is_scalar_type(&sig.return_type);
        if sig_ok && f.instructions.iter().all(is_jit_instruction) {
            eligible.insert(idx as u32);
        }
    }
    // Fixed-point prune: keep functions whose callees are either JIT-eligible
    // OR have scalar-only ABI signatures (invoked via Host Call Trampoline).
    loop {
        let mut removed = Vec::new();
        for &fid in &eligible {
            if let Some(f) = program.function(FunctionId::new(fid)) {
                for inst in &f.instructions {
                    if let Instruction::Call { target, .. } = inst {
                        if !eligible.contains(&target.raw()) {
                            let host_callable = sigs.get(target.index()).is_some_and(|csig| {
                                csig.parameter_types.iter().all(is_scalar_type)
                                    && is_scalar_type(&csig.return_type)
                            });
                            if !host_callable {
                                removed.push(fid);
                                break;
                            }
                        }
                    }
                }
            }
        }
        if removed.is_empty() {
            break;
        }
        for fid in removed {
            eligible.remove(&fid);
        }
    }
    eligible
}

/// Computes the maximal set of functions that can execute 100% natively in a
/// standalone `.qiaot` AOT artifact with ZERO VM/host-call trampoline callbacks.
pub(crate) fn find_standalone_aot_functions(program: &BytecodeProgram) -> HashSet<u32> {
    let mut eligible = HashSet::new();
    let Some(sigs) = program.signatures() else {
        return eligible;
    };
    for (idx, f) in program.functions.iter().enumerate() {
        let Some(sig) = sigs.get(idx) else {
            continue;
        };
        if f.instructions.is_empty() || f.instructions.len() > 8192 {
            continue;
        }
        let sig_ok = sig.parameter_types.len() == f.arity
            && sig.local_types.len() == f.local_count
            && sig.parameter_types.iter().all(is_scalar_type)
            && sig.local_types.iter().all(is_scalar_type)
            && is_scalar_type(&sig.return_type);
        if sig_ok && f.instructions.iter().all(is_jit_instruction) {
            eligible.insert(idx as u32);
        }
    }
    loop {
        let mut removed = Vec::new();
        for &fid in &eligible {
            if let Some(f) = program.function(FunctionId::new(fid)) {
                for inst in &f.instructions {
                    if let Instruction::Call { target, .. } = inst {
                        if !eligible.contains(&target.raw()) {
                            removed.push(fid);
                            break;
                        }
                    }
                }
            }
        }
        if removed.is_empty() {
            break;
        }
        for fid in removed {
            eligible.remove(&fid);
        }
    }
    eligible
}

/// Computes static operand stack height right BEFORE every instruction in `f`.
pub(crate) fn compute_stack_depths(
    program: &BytecodeProgram,
    f: &BytecodeFunction,
) -> Result<(Vec<usize>, usize), &'static str> {
    let n = f.instructions.len();
    let mut depths: Vec<Option<usize>> = vec![None; n];
    let mut worklist = vec![(0usize, 0usize)];
    let mut max_depth = 0usize;

    while let Some((pc, sp)) = worklist.pop() {
        if pc >= n {
            return Err("pc out of bounds during stack depth analysis");
        }
        if let Some(prev) = depths[pc] {
            if prev != sp {
                return Err("inconsistent stack height at merge point");
            }
            continue;
        }
        depths[pc] = Some(sp);
        if sp > max_depth {
            max_depth = sp;
        }
        let inst = &f.instructions[pc];
        match inst {
            Instruction::ConstInt { .. }
            | Instruction::ConstBool { .. }
            | Instruction::ConstFloat { .. }
            | Instruction::LoadParam { .. }
            | Instruction::LoadLocal { .. } => {
                let next_sp = sp + 1;
                if next_sp > max_depth {
                    max_depth = next_sp;
                }
                worklist.push((pc + 1, next_sp));
            }
            Instruction::StoreLocal { .. } | Instruction::Pop { .. } | Instruction::Assert { .. } => {
                if sp < 1 {
                    return Err("stack underflow");
                }
                worklist.push((pc + 1, sp - 1));
            }
            Instruction::IntNeg { .. }
            | Instruction::FloatNeg { .. }
            | Instruction::IntToFloat { .. }
            | Instruction::FloatToInt { .. } => {
                if sp < 1 {
                    return Err("stack underflow");
                }
                worklist.push((pc + 1, sp));
            }
            Instruction::IntAdd { .. }
            | Instruction::IntSubtract { .. }
            | Instruction::IntMultiply { .. }
            | Instruction::IntDivide { .. }
            | Instruction::IntBitAnd { .. }
            | Instruction::IntBitOr { .. }
            | Instruction::IntBitXor { .. }
            | Instruction::IntShiftLeft { .. }
            | Instruction::IntShiftRight { .. }
            | Instruction::IntLess { .. }
            | Instruction::IntLessOrEqual { .. }
            | Instruction::IntGreater { .. }
            | Instruction::IntGreaterOrEqual { .. }
            | Instruction::IntEqual { .. }
            | Instruction::IntNotEqual { .. }
            | Instruction::FloatAdd { .. }
            | Instruction::FloatSubtract { .. }
            | Instruction::FloatMultiply { .. }
            | Instruction::FloatDivide { .. }
            | Instruction::FloatLess { .. }
            | Instruction::FloatLessOrEqual { .. }
            | Instruction::FloatGreater { .. }
            | Instruction::FloatGreaterOrEqual { .. }
            | Instruction::FloatEqual { .. }
            | Instruction::FloatNotEqual { .. } => {
                if sp < 2 {
                    return Err("stack underflow");
                }
                worklist.push((pc + 1, sp - 1));
            }
            Instruction::Jump { target, .. } => {
                worklist.push((*target, sp));
            }
            Instruction::JumpIfFalse { target, .. } => {
                if sp < 1 {
                    return Err("stack underflow");
                }
                worklist.push((pc + 1, sp - 1));
                worklist.push((*target, sp - 1));
            }
            Instruction::Call { target, argc, .. } => {
                if sp < *argc {
                    return Err("stack underflow on Call");
                }
                let sig = program
                    .signatures()
                    .and_then(|s| s.get(target.index()))
                    .ok_or("missing callee signature")?;
                let pushes = usize::from(sig.return_type != Type::Unit);
                let next_sp = sp - *argc + pushes;
                if next_sp > max_depth {
                    max_depth = next_sp;
                }
                worklist.push((pc + 1, next_sp));
            }
            Instruction::ReadField { .. } => {
                if sp < 1 {
                    return Err("stack underflow on ReadField");
                }
                worklist.push((pc + 1, sp));
            }
            Instruction::ConstructStruct { ty, .. } => {
                let Some(schema) = program.schema() else {
                    return Err("missing schema for ConstructStruct");
                };
                let Ok(decl) = schema.declaration(ty) else {
                    return Err("missing struct declaration for ConstructStruct");
                };
                let RawDeclKind::Struct(fields) = &decl.kind else {
                    return Err("ConstructStruct target is not a struct");
                };
                let k = fields.len();
                if sp < k {
                    return Err("stack underflow on ConstructStruct");
                }
                let next_sp = sp - k + 1;
                if next_sp > max_depth {
                    max_depth = next_sp;
                }
                worklist.push((pc + 1, next_sp));
            }
            Instruction::ReturnValue { .. } => {
                if sp < 1 {
                    return Err("stack underflow on ReturnValue");
                }
            }
            Instruction::Return { .. } => {}
            _ => return Err("unsupported instruction for JIT"),
        }
    }

    let resolved: Vec<usize> = depths.into_iter().map(|d| d.unwrap_or(0)).collect();
    Ok((resolved, max_depth))
}

/// Identifies basic block starts and lengths for batched exact fuel metering.
/// Every jump target, instruction after a branch/call, and PC 0 begins a block.
pub(crate) fn compute_basic_blocks(f: &BytecodeFunction) -> (Vec<bool>, Vec<usize>) {
    let n = f.instructions.len();
    let mut is_start = vec![false; n];
    if n > 0 {
        is_start[0] = true;
    }
    for (pc, inst) in f.instructions.iter().enumerate() {
        match inst {
            Instruction::Jump { target, .. } => {
                if *target < n {
                    is_start[*target] = true;
                }
                if pc + 1 < n {
                    is_start[pc + 1] = true;
                }
            }
            Instruction::JumpIfFalse { target, .. } => {
                if *target < n {
                    is_start[*target] = true;
                }
                if pc + 1 < n {
                    is_start[pc + 1] = true;
                }
            }
            Instruction::Call { .. }
            | Instruction::Return { .. }
            | Instruction::ReturnValue { .. } => {
                if pc + 1 < n {
                    is_start[pc + 1] = true;
                }
            }
            _ => {}
        }
    }
    let mut block_len = vec![0usize; n];
    let mut pc = 0usize;
    while pc < n {
        if is_start[pc] {
            let mut end = pc + 1;
            while end < n && !is_start[end] {
                end += 1;
            }
            block_len[pc] = end - pc;
            pc = end;
        } else {
            pc += 1;
        }
    }
    (is_start, block_len)
}

// ---------- Low-level x86-64 Assembler ----------

const RAX: u8 = 0;
const RCX: u8 = 1;
const RDX: u8 = 2;
const RBX: u8 = 3;
const RSP: u8 = 4;
const RBP: u8 = 5;
#[allow(dead_code)]
const RSI: u8 = 6;
#[allow(dead_code)]
const RDI: u8 = 7;
const R8: u8 = 8;
#[allow(dead_code)]
const R9: u8 = 9;
const R11: u8 = 11;
const R12: u8 = 12;
const R13: u8 = 13;
const R14: u8 = 14;
const R15: u8 = 15;

// x86-64 `jcc rel32` second-byte opcodes (following `0x0F`).
const CC_O: u8 = 0x80;
const CC_E: u8 = 0x84;
const CC_NE: u8 = 0x85;
const CC_A: u8 = 0x87;
const CC_L: u8 = 0x8C;
const CC_GE: u8 = 0x8D;
const CC_LE: u8 = 0x8E;
const CC_G: u8 = 0x8F;

struct Asm {
    code: Vec<u8>,
}

impl Asm {
    fn new() -> Self {
        Self {
            code: Vec::with_capacity(4096),
        }
    }

    #[inline]
    fn pos(&self) -> usize {
        self.code.len()
    }

    #[inline]
    fn emit(&mut self, b: u8) {
        self.code.push(b);
    }

    #[inline]
    fn emit_slice(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    #[inline]
    fn emit_i32(&mut self, v: i32) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    fn emit_u64(&mut self, v: u64) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }

    /// Aligns code offset to a 64-byte CPU cache line boundary using NOPs.
    fn align64(&mut self) {
        while self.code.len() & 63 != 0 {
            self.emit(0x90);
        }
    }

    #[inline]
    fn rex(w: u8, r: u8, x: u8, b: u8) -> u8 {
        0x40 | ((w & 1) << 3) | (((r >> 3) & 1) << 2) | (((x >> 3) & 1) << 1) | ((b >> 3) & 1)
    }

    #[inline]
    fn modrm(m: u8, reg: u8, rm: u8) -> u8 {
        ((m & 3) << 6) | ((reg & 7) << 3) | (rm & 7)
    }

    fn push_r(&mut self, r: u8) {
        if r >= 8 {
            self.emit(0x41);
        }
        self.emit(0x50 + (r & 7));
    }

    fn pop_r(&mut self, r: u8) {
        if r >= 8 {
            self.emit(0x41);
        }
        self.emit(0x58 + (r & 7));
    }

    fn mov_rr(&mut self, dst: u8, src: u8) {
        self.emit(Self::rex(1, src, 0, dst));
        self.emit(0x89);
        self.emit(Self::modrm(3, src, dst));
    }

    fn mov_ri64(&mut self, dst: u8, val: i64) {
        if val == 0 && dst < 8 {
            // `xor r32, r32` (2 bytes, zero-extends to 64-bit!)
            self.emit(0x31);
            self.emit(Self::modrm(3, dst, dst));
        } else if let Ok(v32) = i32::try_from(val) {
            self.emit(Self::rex(1, 0, 0, dst));
            self.emit(0xC7);
            self.emit(Self::modrm(3, 0, dst));
            self.emit_i32(v32);
        } else {
            self.emit(Self::rex(1, 0, 0, dst));
            self.emit(0xB8 + (dst & 7));
            self.emit_u64(val as u64);
        }
    }

    fn sub_rsp(&mut self, bytes: i32) {
        if bytes == 0 {
            return;
        }
        if let Ok(b8) = i8::try_from(bytes) {
            self.emit_slice(&[0x48, 0x83, 0xEC, b8 as u8]);
        } else {
            self.emit_slice(&[0x48, 0x81, 0xEC]);
            self.emit_i32(bytes);
        }
    }

    fn add_rsp(&mut self, bytes: i32) {
        if bytes == 0 {
            return;
        }
        if let Ok(b8) = i8::try_from(bytes) {
            self.emit_slice(&[0x48, 0x83, 0xC4, b8 as u8]);
        } else {
            self.emit_slice(&[0x48, 0x81, 0xC4]);
            self.emit_i32(bytes);
        }
    }

    fn load_rbp(&mut self, dst: u8, disp: i32) {
        self.emit(Self::rex(1, dst, 0, RBP));
        self.emit(0x8B);
        if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, dst, RBP));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, dst, RBP));
            self.emit_i32(disp);
        }
    }

    fn store_rbp(&mut self, disp: i32, src: u8) {
        self.emit(Self::rex(1, src, 0, RBP));
        self.emit(0x89);
        if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, src, RBP));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, src, RBP));
            self.emit_i32(disp);
        }
    }

    fn load_rbx(&mut self, dst: u8, disp: i32) {
        self.emit(Self::rex(1, dst, 0, RBX));
        self.emit(0x8B);
        if disp == 0 {
            self.emit(Self::modrm(0, dst, RBX));
        } else if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, dst, RBX));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, dst, RBX));
            self.emit_i32(disp);
        }
    }

    fn store_rbx(&mut self, disp: i32, src: u8) {
        self.emit(Self::rex(1, src, 0, RBX));
        self.emit(0x89);
        if disp == 0 {
            self.emit(Self::modrm(0, src, RBX));
        } else if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, src, RBX));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, src, RBX));
            self.emit_i32(disp);
        }
    }

    fn store_rbx_imm32(&mut self, disp: i32, val: i32) {
        self.emit(0x48);
        self.emit(0xC7);
        if disp == 0 {
            self.emit(Self::modrm(0, 0, RBX));
        } else if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, 0, RBX));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, 0, RBX));
            self.emit_i32(disp);
        }
        self.emit_i32(val);
    }

    /// `jmp qword [rbx + disp]`
    fn jmp_rbx_indirect(&mut self, disp: i32) {
        self.emit(0xFF);
        if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, 4, RBX));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, 4, RBX));
            self.emit_i32(disp);
        }
    }

    /// `call qword [rbx + disp]`
    #[allow(dead_code)]
    fn call_rbx_indirect(&mut self, disp: i32) {
        self.emit(0xFF);
        if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, 2, RBX));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, 2, RBX));
            self.emit_i32(disp);
        }
    }

    /// `lea dst, [rip + disp32]` -> returns offset of the rel32 field to patch.
    fn lea_rip_placeholder(&mut self, dst: u8) -> usize {
        self.emit(Self::rex(1, dst, 0, 0));
        self.emit(0x8D);
        self.emit(Self::modrm(0, dst, 5)); // RIP-relative
        let patch = self.pos();
        self.emit_i32(0);
        patch
    }

    /// `jmp rel32` -> returns offset of the rel32 field to patch.
    fn jmp_placeholder(&mut self) -> usize {
        self.emit(0xE9);
        let patch = self.pos();
        self.emit_i32(0);
        patch
    }

    /// `jcc rel32` -> returns offset of the rel32 field to patch.
    fn jcc_placeholder(&mut self, cc: u8) -> usize {
        self.emit(0x0F);
        self.emit(cc);
        let patch = self.pos();
        self.emit_i32(0);
        patch
    }

    /// `call rel32` -> returns offset of the rel32 field to patch.
    fn call_placeholder(&mut self) -> usize {
        self.emit(0xE8);
        let patch = self.pos();
        self.emit_i32(0);
        patch
    }

    fn patch_rel32(&mut self, patch_pos: usize, target_pos: usize) -> Result<(), &'static str> {
        let next_rip = patch_pos + 4;
        let diff = (target_pos as isize) - (next_rip as isize);
        let rel = i32::try_from(diff).map_err(|_| "x86-64 rel32 jump target out of range")?;
        self.code[patch_pos..patch_pos + 4].copy_from_slice(&rel.to_le_bytes());
        Ok(())
    }

    fn ret(&mut self) {
        self.emit(0xC3);
    }

    /// `mov rax, [r11 + disp32]` (for loading args in outer trampoline).
    fn load_r11(&mut self, dst: u8, disp: i32) {
        self.load_mem64(dst, R11, disp);
    }

    fn emit_mem_modrm(&mut self, reg: u8, base: u8, disp: i32) {
        debug_assert!((base & 7) != 4 && (base & 7) != 5, "base must not be RSP/R12/RBP/R13");
        if disp == 0 {
            self.emit(Self::modrm(0, reg, base));
        } else if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, reg, base));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, reg, base));
            self.emit_i32(disp);
        }
    }

    /// `mov dst, [base + disp]` (64-bit load).
    fn load_mem64(&mut self, dst: u8, base: u8, disp: i32) {
        self.emit(Self::rex(1, dst, 0, base));
        self.emit(0x8B);
        self.emit_mem_modrm(dst, base, disp);
    }

    /// `movzx dst, byte ptr [base + disp]` (zero-extended 8-bit load into 64-bit reg).
    fn load_mem8_zx(&mut self, dst: u8, base: u8, disp: i32) {
        self.emit(Self::rex(1, dst, 0, base));
        self.emit(0x0F);
        self.emit(0xB6);
        self.emit_mem_modrm(dst, base, disp);
    }

    /// `mov [base + disp], src` (64-bit store).
    fn store_mem64(&mut self, base: u8, disp: i32, src: u8) {
        self.emit(Self::rex(1, src, 0, base));
        self.emit(0x89);
        self.emit_mem_modrm(src, base, disp);
    }

    /// `mov byte ptr [base + disp], src_low8` (8-bit store).
    fn store_mem8(&mut self, base: u8, disp: i32, src: u8) {
        self.emit(Self::rex(0, src, 0, base));
        self.emit(0x88);
        self.emit_mem_modrm(src, base, disp);
    }

    /// `lea dst, [base + disp]`.
    fn lea_mem(&mut self, dst: u8, base: u8, disp: i32) {
        if disp == 0 {
            if dst != base {
                self.mov_rr(dst, base);
            }
            return;
        }
        self.emit(Self::rex(1, dst, 0, base));
        self.emit(0x8D);
        self.emit_mem_modrm(dst, base, disp);
    }

    /// `lea dst, [rbp + disp]`.
    fn lea_rbp(&mut self, dst: u8, disp: i32) {
        self.emit(Self::rex(1, dst, 0, RBP));
        self.emit(0x8D);
        if let Ok(d8) = i8::try_from(disp) {
            self.emit(Self::modrm(1, dst, RBP));
            self.emit(d8 as u8);
        } else {
            self.emit(Self::modrm(2, dst, RBP));
            self.emit_i32(disp);
        }
    }

    /// Copies `bytes` from `[src_reg + src_off]` to `[dst_reg + dst_off]`.
    /// Clobbers `RDX` only (and `R8`/`R9` for huge >256B copies).
    fn emit_memcpy_const(
        &mut self,
        dst_reg: u8,
        dst_off: i32,
        src_reg: u8,
        src_off: i32,
        bytes: usize,
    ) {
        let mut off = 0usize;
        while off + 8 <= bytes {
            self.load_mem64(RDX, src_reg, src_off + off as i32);
            self.store_mem64(dst_reg, dst_off + off as i32, RDX);
            off += 8;
        }
        while off < bytes {
            self.load_mem8_zx(RDX, src_reg, src_off + off as i32);
            self.store_mem8(dst_reg, dst_off + off as i32, RDX);
            off += 1;
        }
    }

    /// Zero-fills `bytes` at `[dst_reg + dst_off]`. Clobbers `RDX` only.
    fn emit_memzero_const(&mut self, dst_reg: u8, dst_off: i32, bytes: usize) {
        if bytes == 0 {
            return;
        }
        self.mov_ri64(RDX, 0);
        let mut off = 0usize;
        while off + 8 <= bytes {
            self.store_mem64(dst_reg, dst_off + off as i32, RDX);
            off += 8;
        }
        while off < bytes {
            self.store_mem8(dst_reg, dst_off + off as i32, RDX);
            off += 1;
        }
    }
}

struct ColdTrap {
    patch_pos: usize,
    fault_code: u64,
    fault_pc: usize,
    fault_fn: u32,
    op_kind: u64,
    /// Adjustment subtracted from `r13` on fault so `instructions` matches exact faulting PC.
    /// When `is_limit_trap` is true, `r13` has NOT been incremented yet; we compute
    /// `fault_pc = bb_start + (r14 - r13)` and set `r13 = r14`!
    bb_rewind: Option<i32>,
    is_limit_trap: bool,
    bb_start_pc: usize,
}

struct ColdInterrupt {
    patch_pos: usize,
    resume_pos: usize,
    fault_pc: usize,
    fault_fn: u32,
    bb_rewind: i32,
}

fn slot_disp(num_locals: usize, stack_slot: usize) -> i32 {
    -(((num_locals + stack_slot + 1) * 8) as i32)
}

fn local_disp(local_idx: usize) -> i32 {
    -(((local_idx + 1) * 8) as i32)
}

fn param_disp(param_idx: usize) -> i32 {
    ((param_idx + 2) * 8) as i32
}

/// Emits position-independent x86-64 machine code bytes for an explicit eligible
/// function set without mapping executable memory.
#[allow(clippy::type_complexity)]
pub(crate) fn emit_x86_64_bytes_for_set(
    program: &BytecodeProgram,
    eligible: &HashSet<u32>,
) -> Result<
    Option<(
        Vec<u8>,
        HashMap<u32, usize>,
        HashMap<u32, Vec<Span>>,
        HashMap<u32, Type>,
        HashMap<u32, Vec<Type>>,
    )>,
    &'static str,
> {
    if eligible.is_empty() {
        return Ok(None);
    }
    let sigs = program.signatures().ok_or("missing function signatures")?;

    let mut asm = Asm::new();
    let mut fn_body_offsets: HashMap<u32, usize> = HashMap::new();
    let mut pending_calls: Vec<(usize, u32)> = Vec::new();
    let mut spans: HashMap<u32, Vec<Span>> = HashMap::new();
    let mut return_types: HashMap<u32, Type> = HashMap::new();
    let mut param_types: HashMap<u32, Vec<Type>> = HashMap::new();

    // 1. Emit internal JIT bodies for every eligible function (64-byte aligned!).
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !eligible.contains(&fid) {
            continue;
        }
        let sig = &sigs[idx];
        asm.align64();
        let fn_start = asm.pos();
        fn_body_offsets.insert(fid, fn_start);
        spans.insert(fid, f.instructions.iter().map(Instruction::span).collect());
        return_types.insert(fid, sig.return_type.clone());
        param_types.insert(fid, sig.parameter_types.clone());

        compile_function(program, eligible, fid, f, &mut asm, &mut pending_calls)?;
    }

    // 2. Emit outer C-ABI entry trampolines for every eligible function.
    let mut entries: HashMap<u32, usize> = HashMap::new();
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !eligible.contains(&fid) {
            continue;
        }
        asm.align64();
        let entry_offset = asm.pos();
        entries.insert(fid, entry_offset);
        emit_trampoline(&mut asm, f.arity, fid, &mut pending_calls)?;
    }

    // 3. Link all direct `call rel32` sites inside the contiguous buffer.
    for (patch_pos, target_fid) in pending_calls {
        let target_offset = *fn_body_offsets
            .get(&target_fid)
            .ok_or("missing JIT call target")?;
        asm.patch_rel32(patch_pos, target_offset)?;
    }

    Ok(Some((asm.code, entries, spans, return_types, param_types)))
}

/// Compiles all JIT-eligible scalar and `@repr(c)` POD functions in `program`
/// into a single cache-line-aligned W^X executable buffer. Returns `Ok(None)` if
/// no functions are JIT-eligible.
pub fn compile_program(program: &BytecodeProgram) -> Result<Option<CompiledX86Module>, &'static str> {
    let scalar_eligible = find_eligible_functions(program);
    let pod_eligible = find_pod_eligible_functions(program, &scalar_eligible);
    if scalar_eligible.is_empty() && pod_eligible.is_empty() {
        return Ok(None);
    }
    let sigs = program.signatures().ok_or("missing function signatures")?;
    let schema = program.schema();

    let mut asm = Asm::new();
    let mut fn_body_offsets: HashMap<u32, usize> = HashMap::new();
    let mut pending_calls: Vec<(usize, u32)> = Vec::new();
    let mut spans: HashMap<u32, Vec<Span>> = HashMap::new();
    let mut return_types: HashMap<u32, Type> = HashMap::new();
    let mut param_types: HashMap<u32, Vec<Type>> = HashMap::new();
    let mut compiled_bodies: HashSet<u32> = HashSet::new();

    let mut all_eligible: HashSet<u32> = scalar_eligible.clone();
    all_eligible.extend(pod_eligible.iter().copied());

    // 1. Emit internal JIT bodies for every scalar or POD eligible function (64-byte aligned!).
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        let is_scalar = scalar_eligible.contains(&fid);
        let is_pod = pod_eligible.contains(&fid);
        if !is_scalar && !is_pod {
            continue;
        }
        let sig = &sigs[idx];
        let snapshot_pos = asm.pos();
        let snapshot_calls = pending_calls.len();
        asm.align64();
        let fn_start = asm.pos();
        match compile_function(program, &all_eligible, fid, f, &mut asm, &mut pending_calls) {
            Ok(()) => {
                fn_body_offsets.insert(fid, fn_start);
                spans.insert(fid, f.instructions.iter().map(Instruction::span).collect());
                return_types.insert(fid, sig.return_type.clone());
                param_types.insert(fid, sig.parameter_types.clone());
                compiled_bodies.insert(fid);
            }
            Err(err) => {
                if is_scalar {
                    return Err(err);
                }
                // Roll back POD-only function that exceeded stack arena budget cleanly.
                asm.code.truncate(snapshot_pos);
                pending_calls.truncate(snapshot_calls);
            }
        }
    }

    if compiled_bodies.is_empty() {
        return Ok(None);
    }

    // 2. Emit outer C-ABI entry trampolines for scalar functions.
    let mut entries: HashMap<u32, usize> = HashMap::new();
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !scalar_eligible.contains(&fid) || !compiled_bodies.contains(&fid) {
            continue;
        }
        asm.align64();
        let entry_offset = asm.pos();
        entries.insert(fid, entry_offset);
        emit_trampoline(&mut asm, f.arity, fid, &mut pending_calls)?;
    }

    // 3. Emit outer C-ABI unboxed `@repr(c)` POD trampolines for POD-eligible functions.
    let mut pod_entries: HashMap<u32, PodEntryMeta> = HashMap::new();
    for (idx, _f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !pod_eligible.contains(&fid) || !compiled_bodies.contains(&fid) {
            continue;
        }
        let sig = &sigs[idx];
        let mut param_layouts: Vec<(usize, JitPodType)> = Vec::with_capacity(sig.parameter_types.len());
        let mut offset = 0usize;
        let mut max_align = 1usize;
        let mut float_offsets = Vec::new();
        let mut bool_offsets = Vec::new();
        let mut ok = true;
        for pt in &sig.parameter_types {
            let Some(pl) = resolve_pod_type(schema, pt, 0) else {
                ok = false;
                break;
            };
            let pa = pl.align();
            max_align = max_align.max(pa);
            offset = align_up(offset, pa);
            pl.collect_checks(offset, &mut float_offsets, &mut bool_offsets);
            let psize = pl.size();
            param_layouts.push((offset, pl));
            offset += psize;
        }
        let in_bytes = align_up(offset, max_align);
        let Some(ret_layout) = resolve_pod_type(schema, &sig.return_type, 0) else {
            continue;
        };
        if !ok {
            continue;
        }
        let out_bytes = ret_layout.size();
        let out_has_padding = ret_layout.has_padding();
        let param_count = sig.parameter_types.len();

        asm.align64();
        let entry_offset = asm.pos();
        emit_pod_trampoline(&mut asm, &param_layouts, &ret_layout, fid, &mut pending_calls)?;
        pod_entries.insert(
            fid,
            PodEntryMeta {
                entry_offset,
                in_bytes,
                out_bytes,
                out_has_padding,
                param_count,
                float_offsets,
                bool_offsets,
            },
        );
    }

    // 4. Link all direct `call rel32` sites inside the contiguous buffer.
    for (patch_pos, target_fid) in pending_calls {
        let target_offset = *fn_body_offsets
            .get(&target_fid)
            .ok_or("missing JIT call target")?;
        asm.patch_rel32(patch_pos, target_offset)?;
    }

    let num_fns = program.functions.len();
    let buffer = ExecutableBuffer::from_code(&asm.code)?;
    Ok(Some(CompiledX86Module {
        buffer,
        entries: map_to_dense(entries, num_fns),
        pod_entries: map_to_dense(pod_entries, num_fns),
        spans,
        return_types: map_to_dense(return_types, num_fns),
        param_types: map_to_dense(param_types, num_fns),
    }))
}

fn emit_pod_trampoline(
    asm: &mut Asm,
    params: &[(usize, JitPodType)],
    ret_layout: &JitPodType,
    target_fid: u32,
    pending_calls: &mut Vec<(usize, u32)>,
) -> Result<(), &'static str> {
    // Same callee-saved register prologue as `emit_trampoline` (rsp % 16 == 0 after `sub rsp, 8`).
    asm.push_r(RBX);
    asm.push_r(RBP);
    #[cfg(windows)]
    {
        asm.push_r(RDI);
        asm.push_r(RSI);
    }
    asm.push_r(R12);
    asm.push_r(R13);
    asm.push_r(R14);
    asm.push_r(R15);
    asm.sub_rsp(8);

    // Move C ABI args (ctx, in_ptr, out_ptr) -> (rbx, r11, [rbx+OFF_POD_OUT_PTR])
    #[cfg(windows)]
    {
        asm.mov_rr(RBX, RCX);
        asm.mov_rr(R11, RDX);
        asm.store_rbx(OFF_POD_IN_PTR, R11);
        asm.store_rbx(OFF_POD_OUT_PTR, R8);
    }
    #[cfg(unix)]
    {
        asm.mov_rr(RBX, RDI);
        asm.mov_rr(R11, RSI);
        asm.store_rbx(OFF_POD_IN_PTR, R11);
        asm.store_rbx(OFF_POD_OUT_PTR, RDX);
    }

    asm.store_rbx(OFF_ENTRY_RSP, RSP);
    let trap_lea_patch = asm.lea_rip_placeholder(RAX);
    asm.store_rbx(OFF_TRAP_TARGET, RAX);

    asm.load_rbx(R13, OFF_INSTRUCTIONS);
    asm.load_rbx(R14, OFF_MAX_INSTRUCTIONS);
    asm.load_rbx(R15, OFF_CALL_DEPTH);
    asm.mov_ri64(R12, CANCEL_STRIDE as i64);

    // Push arguments in reverse order matching `param_disp(i)`:
    // - POD Struct -> pointer `in_ptr + param_offset` (zero copy!)
    // - Int / Float -> 64-bit value loaded from `[in_ptr + param_offset]`
    // - Bool -> zero-extended 8-bit value loaded from `[in_ptr + param_offset]`
    // - Unit -> 0
    let argc = params.len();
    let pad_stack = (argc & 1) == 1;
    if pad_stack {
        asm.sub_rsp(8);
    }
    for (off, pl) in params.iter().rev() {
        match pl {
            JitPodType::Unit => asm.mov_ri64(RAX, 0),
            JitPodType::Int | JitPodType::Float => asm.load_mem64(RAX, R11, *off as i32),
            JitPodType::Bool => asm.load_mem8_zx(RAX, R11, *off as i32),
            JitPodType::Struct { .. } => asm.lea_mem(RAX, R11, *off as i32),
        }
        asm.push_r(RAX);
    }

    let call_patch = asm.call_placeholder();
    pending_calls.push((call_patch, target_fid));

    let arg_bytes = ((argc + usize::from(pad_stack)) * 8) as i32;
    asm.add_rsp(arg_bytes);

    // Write return value straight into caller `out_ptr` (unless already written via direct-to-out!)
    match ret_layout {
        JitPodType::Unit => {}
        JitPodType::Int | JitPodType::Float => {
            asm.load_rbx(R11, OFF_POD_OUT_PTR);
            asm.store_mem64(R11, 0, RAX);
        }
        JitPodType::Bool => {
            asm.load_rbx(R11, OFF_POD_OUT_PTR);
            asm.store_mem8(R11, 0, RAX);
        }
        JitPodType::Struct { size, .. } => {
            if *size > 0 {
                asm.load_rbx(R11, OFF_POD_OUT_PTR);
                asm.emit_slice(&[0x4C, 0x39, 0xD8]); // cmp rax, r11
                let skip_copy = asm.jcc_placeholder(CC_E);
                asm.emit_memcpy_const(R11, 0, RAX, 0, *size);
                let after_copy = asm.pos();
                asm.patch_rel32(skip_copy, after_copy)?;
            }
        }
    }

    asm.store_rbx(OFF_INSTRUCTIONS, R13);
    asm.mov_ri64(RAX, FAULT_NONE as i64);
    let epilogue_jmp = asm.jmp_placeholder();

    let trap_exit_pos = asm.pos();
    asm.patch_rel32(trap_lea_patch, trap_exit_pos)?;
    asm.store_rbx(OFF_INSTRUCTIONS, R13);
    asm.load_rbx(RSP, OFF_ENTRY_RSP);
    asm.load_rbx(RAX, OFF_FAULT_CODE);

    let epilogue_pos = asm.pos();
    asm.patch_rel32(epilogue_jmp, epilogue_pos)?;

    asm.add_rsp(8);
    asm.pop_r(R15);
    asm.pop_r(R14);
    asm.pop_r(R13);
    asm.pop_r(R12);
    #[cfg(windows)]
    {
        asm.pop_r(RSI);
        asm.pop_r(RDI);
    }
    asm.pop_r(RBP);
    asm.pop_r(RBX);
    asm.ret();
    Ok(())
}

fn emit_trampoline(
    asm: &mut Asm,
    argc: usize,
    target_fid: u32,
    pending_calls: &mut Vec<(usize, u32)>,
) -> Result<(), &'static str> {
    // Save callee-saved registers.
    // On Windows x64: rbx, rbp, rdi, rsi, r12, r13, r14, r15 (8 regs = 64 bytes).
    // On Unix x64:    rbx, rbp, r12, r13, r14, r15 (6 regs = 48 bytes).
    // On entry after `call`, rsp % 16 == 8.
    // Pushing even number of 8-byte regs keeps rsp % 16 == 8 -> sub rsp, 8 aligns to 16!
    asm.push_r(RBX);
    asm.push_r(RBP);
    #[cfg(windows)]
    {
        asm.push_r(RDI);
        asm.push_r(RSI);
    }
    asm.push_r(R12);
    asm.push_r(R13);
    asm.push_r(R14);
    asm.push_r(R15);
    asm.sub_rsp(8); // rsp is now 16-byte aligned!

    // Move C ABI args (ctx, args_ptr) -> (rbx, r11)
    #[cfg(windows)]
    {
        asm.mov_rr(RBX, RCX);
        asm.mov_rr(R11, RDX);
    }
    #[cfg(unix)]
    {
        asm.mov_rr(RBX, RDI);
        asm.mov_rr(R11, RSI);
    }

    // Store entry_rsp and trap_target into JitContext
    asm.store_rbx(OFF_ENTRY_RSP, RSP);
    let trap_lea_patch = asm.lea_rip_placeholder(RAX);
    asm.store_rbx(OFF_TRAP_TARGET, RAX);

    // Load pinned VM state into hardware registers
    asm.load_rbx(R13, OFF_INSTRUCTIONS);
    asm.load_rbx(R14, OFF_MAX_INSTRUCTIONS);
    asm.load_rbx(R15, OFF_CALL_DEPTH);
    asm.mov_ri64(R12, CANCEL_STRIDE as i64);

    // Push arguments in reverse order so param[0] is at [rbp+16], param[1] at [rbp+24], ...
    // Keep 16-byte alignment before `call`.
    let pad_stack = (argc & 1) == 1;
    if pad_stack {
        asm.sub_rsp(8);
    }
    for i in (0..argc).rev() {
        asm.load_r11(RAX, (i * 8) as i32);
        asm.push_r(RAX);
    }

    // Direct call into the JIT-compiled function!
    let call_patch = asm.call_placeholder();
    pending_calls.push((call_patch, target_fid));

    let arg_bytes = ((argc + usize::from(pad_stack)) * 8) as i32;
    asm.add_rsp(arg_bytes);

    // Normal return: store instructions & return_value, return FAULT_NONE (0)
    asm.store_rbx(OFF_INSTRUCTIONS, R13);
    asm.store_rbx(OFF_RETURN_VALUE, RAX);
    asm.mov_ri64(RAX, FAULT_NONE as i64);
    let epilogue_jmp = asm.jmp_placeholder();

    // Trap exit label: reached via `jmp [rbx + OFF_TRAP_TARGET]` from any depth!
    let trap_exit_pos = asm.pos();
    asm.patch_rel32(trap_lea_patch, trap_exit_pos)?;
    asm.store_rbx(OFF_INSTRUCTIONS, R13);
    asm.load_rbx(RSP, OFF_ENTRY_RSP);
    asm.load_rbx(RAX, OFF_FAULT_CODE);

    let epilogue_pos = asm.pos();
    asm.patch_rel32(epilogue_jmp, epilogue_pos)?;

    asm.add_rsp(8);
    asm.pop_r(R15);
    asm.pop_r(R14);
    asm.pop_r(R13);
    asm.pop_r(R12);
    #[cfg(windows)]
    {
        asm.pop_r(RSI);
        asm.pop_r(RDI);
    }
    asm.pop_r(RBP);
    asm.pop_r(RBX);
    asm.ret();
    Ok(())
}

fn compile_function(
    program: &BytecodeProgram,
    eligible: &HashSet<u32>,
    fid: u32,
    f: &BytecodeFunction,
    asm: &mut Asm,
    pending_calls: &mut Vec<(usize, u32)>,
) -> Result<(), &'static str> {
    let n = f.instructions.len();
    let num_locals = f.local_count;
    let (stack_depths, max_stack) = compute_stack_depths(program, f)?;
    let (is_bb_start, bb_lens) = compute_basic_blocks(f);
    let schema = program.schema();
    let sig = program
        .signatures()
        .and_then(|s| s.get(fid as usize))
        .ok_or("missing function signature")?;

    let total_slots = num_locals + max_stack;
    let ret_pod_struct_size = match resolve_pod_type(schema, &sig.return_type, 0) {
        Some(JitPodType::Struct { size, .. }) if size > 0 => Some(size),
        _ => None,
    };
    // Reserve stack-frame arenas for any POD struct locals, mid-function ConstructStruct sites,
    // and POD-struct-returning Call sites (zero heap allocation, full Qi value-copy semantics!).
    let mut arena_bytes = total_slots * 8;
    let mut local_struct_arenas: Vec<Option<(i32, usize)>> = vec![None; num_locals];
    for (lidx, lty) in sig.local_types.iter().enumerate() {
        if let Some(JitPodType::Struct { size, .. }) = resolve_pod_type(schema, lty, 0) {
            let alloc = align_up(size.max(8), 8);
            arena_bytes = arena_bytes.checked_add(alloc).ok_or("stack frame overflow")?;
            local_struct_arenas[lidx] = Some((-(arena_bytes as i32), size));
        }
    }
    let mut construct_scratches: Vec<Option<(i32, usize)>> = vec![None; n];
    // Fused `ConstructStruct + StoreLocal` direct-to-local sites (eliminates scratch + memcpy
    // for `[T; N]` array writes such as `qi_ext/curriculum`!).
    let mut construct_direct_local: Vec<Option<(i32, usize)>> = vec![None; n];
    // `(scratch_disp, save_out_ptr_disp, struct_size, has_padding)` for POD-struct-returning Calls.
    let mut call_scratches: Vec<Option<(i32, i32, usize, bool)>> = vec![None; n];
    for (pc_idx, inst) in f.instructions.iter().enumerate() {
        match inst {
            Instruction::ConstructStruct { ty, .. } => {
                let Some(st) = schema.and_then(|s| resolve_pod_schema_struct(s, ty, 0)) else {
                    return Err("non-POD struct in ConstructStruct");
                };
                let direct_to_out = pc_idx + 1 < n
                    && !is_bb_start[pc_idx + 1]
                    && matches!(f.instructions[pc_idx + 1], Instruction::ReturnValue { .. })
                    && sig.return_type == Type::Named(ty.clone());
                let direct_to_local = if !direct_to_out
                    && pc_idx + 1 < n
                    && !is_bb_start[pc_idx + 1]
                    && st.all_scalar_fields()
                {
                    if let Instruction::StoreLocal { index: dst_local, .. } =
                        f.instructions[pc_idx + 1]
                    {
                        if sig.local_types.get(dst_local) == Some(&Type::Named(ty.clone())) {
                            local_struct_arenas
                                .get(dst_local)
                                .copied()
                                .flatten()
                                .map(|(disp, _)| (disp, dst_local))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some((dst_disp, dst_local)) = direct_to_local {
                    construct_direct_local[pc_idx] = Some((dst_disp, dst_local));
                } else if !direct_to_out {
                    let size = st.size();
                    let alloc = align_up(size.max(8), 8);
                    arena_bytes = arena_bytes.checked_add(alloc).ok_or("stack frame overflow")?;
                    construct_scratches[pc_idx] = Some((-(arena_bytes as i32), size));
                }
            }
            Instruction::Call { target, .. } => {
                if let Some(callee_sig) = program.signatures().and_then(|s| s.get(target.index())) {
                    if let Some(st) = resolve_pod_type(schema, &callee_sig.return_type, 0) {
                        if let JitPodType::Struct { size, .. } = &st {
                            if *size > 0 {
                                let alloc = align_up((*size).max(8), 8);
                                arena_bytes = arena_bytes
                                    .checked_add(alloc)
                                    .ok_or("stack frame overflow")?;
                                let scratch_disp = -(arena_bytes as i32);
                                arena_bytes =
                                    arena_bytes.checked_add(8).ok_or("stack frame overflow")?;
                                let save_out_disp = -(arena_bytes as i32);
                                call_scratches[pc_idx] =
                                    Some((scratch_disp, save_out_disp, *size, st.has_padding()));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if arena_bytes > MAX_POD_STACK_ARENA_BYTES {
        return Err("POD stack arena exceeds 64 KiB limit");
    }
    // Ensure `frame_bytes` is a multiple of 16 so `rsp` stays 16-byte aligned after `push rbp`!
    let frame_bytes = ((arena_bytes + 15) & !15) as i32;

    // Prologue:
    // On entry after `call`: rsp % 16 == 8.
    // `push rbp` -> rsp % 16 == 0!
    // `sub rsp, frame_bytes` (multiple of 16) -> rsp % 16 == 0!
    asm.push_r(RBP);
    asm.mov_rr(RBP, RSP);
    asm.sub_rsp(frame_bytes);

    let mut cold_traps: Vec<ColdTrap> = Vec::new();
    let mut cold_interrupts: Vec<ColdInterrupt> = Vec::new();

    // Call depth check: `inc r15; cmp r15, [rbx + OFF_MAX_CALL_DEPTH]; ja trap_depth`
    asm.emit_slice(&[0x49, 0xFF, 0xC7]); // inc r15
    asm.emit_slice(&[0x4C, 0x3B, 0x7B, OFF_MAX_CALL_DEPTH as u8]); // cmp r15, [rbx+32]
    let depth_trap = asm.jcc_placeholder(CC_A);
    cold_traps.push(ColdTrap {
        patch_pos: depth_trap,
        fault_code: FAULT_CALL_DEPTH,
        fault_pc: 0,
        fault_fn: fid,
        op_kind: 0,
        bb_rewind: None,
        is_limit_trap: false,
        bb_start_pc: 0,
    });

    // Periodic interrupt check on function entry (catches runaway mutual recursion)
    asm.emit_slice(&[0x49, 0xFF, 0xCC]); // dec r12
    let entry_int_patch = asm.jcc_placeholder(CC_E);
    let entry_int_resume = asm.pos();
    cold_interrupts.push(ColdInterrupt {
        patch_pos: entry_int_patch,
        resume_pos: entry_int_resume,
        fault_pc: 0,
        fault_fn: fid,
        bb_rewind: 0,
    });

    let mut pc_offsets: Vec<usize> = vec![0; n];
    let mut pending_jumps: Vec<(usize, usize)> = Vec::new();
    let mut current_bb_start = 0usize;
    let mut current_bb_len = 0usize;

    let mut pc = 0usize;
    while pc < n {
        pc_offsets[pc] = asm.pos();

        if is_bb_start[pc] {
            current_bb_start = pc;
            current_bb_len = bb_lens[pc];
            let k = current_bb_len as i32;
            // Basic-block batched instruction fuel check:
            //   lea r10, [r13 + k]
            //   cmp r10, r14
            //   ja trap_limit
            //   mov r13, r10
            asm.emit_slice(&[0x4D, 0x8D, 0x95]);
            asm.emit_i32(k);
            asm.emit_slice(&[0x4D, 0x39, 0xF2]); // cmp r10, r14
            let limit_patch = asm.jcc_placeholder(CC_A);
            cold_traps.push(ColdTrap {
                patch_pos: limit_patch,
                fault_code: FAULT_LIMIT_INSTRUCTIONS,
                fault_pc: pc,
                fault_fn: fid,
                op_kind: 0,
                bb_rewind: None,
                is_limit_trap: true,
                bb_start_pc: pc,
            });
            asm.emit_slice(&[0x4D, 0x89, 0xD5]); // mov r13, r10
        }

        let sp = stack_depths[pc];
        // Rewind needed if this instruction at `pc` traps:
        // At BB start we added `current_bb_len`, whereas only `(pc - current_bb_start + 1)`
        // instructions have executed up to and including `pc`!
        let rewind_on_fault = (current_bb_start + current_bb_len - (pc + 1)) as i32;

        // ---------- Peephole 0: LoadLocal/LoadParam + ConstInt(imm32) + IntCmp + JumpIfFalse (4-op fusion!) ----------
        if pc + 3 < n && !is_bb_start[pc + 1] && !is_bb_start[pc + 2] && !is_bb_start[pc + 3] {
            if let (
                Instruction::LoadLocal { .. } | Instruction::LoadParam { .. },
                Instruction::ConstInt { value, .. },
                Instruction::JumpIfFalse { target, .. },
            ) = (
                &f.instructions[pc],
                &f.instructions[pc + 1],
                &f.instructions[pc + 3],
            ) {
                if let Ok(imm32) = i32::try_from(*value) {
                    let fused_cc_false = match &f.instructions[pc + 2] {
                        Instruction::IntLess { .. } => Some(CC_GE),
                        Instruction::IntLessOrEqual { .. } => Some(CC_G),
                        Instruction::IntGreater { .. } => Some(CC_LE),
                        Instruction::IntGreaterOrEqual { .. } => Some(CC_L),
                        Instruction::IntEqual { .. } => Some(CC_NE),
                        Instruction::IntNotEqual { .. } => Some(CC_E),
                        _ => None,
                    };
                    if let Some(cc_false) = fused_cc_false {
                        match &f.instructions[pc] {
                            Instruction::LoadLocal { index, .. } => {
                                asm.load_rbp(RAX, local_disp(*index));
                            }
                            Instruction::LoadParam { index, .. } => {
                                asm.load_rbp(RAX, param_disp(*index));
                            }
                            _ => unreachable!(),
                        }
                        if let Ok(imm8) = i8::try_from(imm32) {
                            asm.emit_slice(&[0x48, 0x83, 0xF8, imm8 as u8]); // cmp rax, imm8
                        } else {
                            asm.emit_slice(&[0x48, 0x3D]); // cmp rax, imm32
                            asm.emit_i32(imm32);
                        }
                        if *target <= pc {
                            let skip = asm.jcc_placeholder(invert_cc(cc_false));
                            asm.emit_slice(&[0x49, 0xFF, 0xCC]); // dec r12
                            let int_p = asm.jcc_placeholder(CC_E);
                            let int_res = asm.pos();
                            cold_interrupts.push(ColdInterrupt {
                                patch_pos: int_p,
                                resume_pos: int_res,
                                fault_pc: *target,
                                fault_fn: fid,
                                bb_rewind: 0,
                            });
                            let jp = asm.jmp_placeholder();
                            pending_jumps.push((jp, *target));
                            let after = asm.pos();
                            asm.patch_rel32(skip, after)?;
                        } else {
                            let jp = asm.jcc_placeholder(cc_false);
                            pending_jumps.push((jp, *target));
                        }
                        for k in 1..4 {
                            pc_offsets[pc + k] = pc_offsets[pc];
                        }
                        pc += 4;
                        continue;
                    }
                }
            }
        }

        // ---------- Peephole 0b: LoadLocal/Param + LoadLocal/Param + IntCmp + JumpIfFalse (4-op fusion!) ----------
        if pc + 3 < n && !is_bb_start[pc + 1] && !is_bb_start[pc + 2] && !is_bb_start[pc + 3] {
            if let (
                Instruction::LoadLocal { .. } | Instruction::LoadParam { .. },
                Instruction::LoadLocal { .. } | Instruction::LoadParam { .. },
                Instruction::JumpIfFalse { target, .. },
            ) = (
                &f.instructions[pc],
                &f.instructions[pc + 1],
                &f.instructions[pc + 3],
            ) {
                let fused_cc_false = match &f.instructions[pc + 2] {
                    Instruction::IntLess { .. } => Some(CC_GE),
                    Instruction::IntLessOrEqual { .. } => Some(CC_G),
                    Instruction::IntGreater { .. } => Some(CC_LE),
                    Instruction::IntGreaterOrEqual { .. } => Some(CC_L),
                    Instruction::IntEqual { .. } => Some(CC_NE),
                    Instruction::IntNotEqual { .. } => Some(CC_E),
                    _ => None,
                };
                if let Some(cc_false) = fused_cc_false {
                    match &f.instructions[pc] {
                        Instruction::LoadLocal { index, .. } => asm.load_rbp(RAX, local_disp(*index)),
                        Instruction::LoadParam { index, .. } => asm.load_rbp(RAX, param_disp(*index)),
                        _ => unreachable!(),
                    }
                    match &f.instructions[pc + 1] {
                        Instruction::LoadLocal { index, .. } => asm.load_rbp(RCX, local_disp(*index)),
                        Instruction::LoadParam { index, .. } => asm.load_rbp(RCX, param_disp(*index)),
                        _ => unreachable!(),
                    }
                    asm.emit_slice(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                    if *target <= pc {
                        let skip = asm.jcc_placeholder(invert_cc(cc_false));
                        asm.emit_slice(&[0x49, 0xFF, 0xCC]); // dec r12
                        let int_p = asm.jcc_placeholder(CC_E);
                        let int_res = asm.pos();
                        cold_interrupts.push(ColdInterrupt {
                            patch_pos: int_p,
                            resume_pos: int_res,
                            fault_pc: *target,
                            fault_fn: fid,
                            bb_rewind: 0,
                        });
                        let jp = asm.jmp_placeholder();
                        pending_jumps.push((jp, *target));
                        let after = asm.pos();
                        asm.patch_rel32(skip, after)?;
                    } else {
                        let jp = asm.jcc_placeholder(cc_false);
                        pending_jumps.push((jp, *target));
                    }
                    for k in 1..4 {
                        pc_offsets[pc + k] = pc_offsets[pc];
                    }
                    pc += 4;
                    continue;
                }
            }
        }

        // ---------- Peephole 0c: LoadLocal(i) + ConstInt(imm32) + IntAdd/Sub + StoreLocal(j) (4-op fusion!) ----------
        if pc + 3 < n && !is_bb_start[pc + 1] && !is_bb_start[pc + 2] && !is_bb_start[pc + 3] {
            if let (
                Instruction::LoadLocal { index: src_idx, .. },
                Instruction::ConstInt { value, .. },
                Instruction::IntAdd { .. } | Instruction::IntSubtract { .. },
                Instruction::StoreLocal { index: dst_idx, .. },
            ) = (
                &f.instructions[pc],
                &f.instructions[pc + 1],
                &f.instructions[pc + 2],
                &f.instructions[pc + 3],
            ) {
                if let Ok(imm32) = i32::try_from(*value) {
                    let is_add = matches!(&f.instructions[pc + 2], Instruction::IntAdd { .. });
                    let arith_rewind = (current_bb_start + current_bb_len - (pc + 3)) as i32;
                    asm.load_rbp(RAX, local_disp(*src_idx));
                    if is_add {
                        if let Ok(imm8) = i8::try_from(imm32) {
                            asm.emit_slice(&[0x48, 0x83, 0xC0, imm8 as u8]);
                        } else {
                            asm.emit_slice(&[0x48, 0x05]);
                            asm.emit_i32(imm32);
                        }
                    } else if let Ok(imm8) = i8::try_from(imm32) {
                        asm.emit_slice(&[0x48, 0x83, 0xE8, imm8 as u8]);
                    } else {
                        asm.emit_slice(&[0x48, 0x2D]);
                        asm.emit_i32(imm32);
                    }
                    let ov = asm.jcc_placeholder(CC_O);
                    cold_traps.push(ColdTrap {
                        patch_pos: ov,
                        fault_code: FAULT_INT_OVERFLOW,
                        fault_pc: pc + 2,
                        fault_fn: fid,
                        op_kind: if is_add { OP_ADD } else { OP_SUB },
                        bb_rewind: Some(arith_rewind),
                        is_limit_trap: false,
                        bb_start_pc: current_bb_start,
                    });
                    asm.store_rbp(local_disp(*dst_idx), RAX);
                    for k in 1..4 {
                        pc_offsets[pc + k] = pc_offsets[pc];
                    }
                    pc += 4;
                    continue;
                }
            }
        }

        // ---------- Peephole 1: Compare + JumpIfFalse fusion (inside same BB!) ----------
        if pc + 1 < n && !is_bb_start[pc + 1] {
            if let Instruction::JumpIfFalse { target, .. } = f.instructions[pc + 1] {
                let fused_cc_false = match &f.instructions[pc] {
                    Instruction::IntLess { .. } => Some(CC_GE),
                    Instruction::IntLessOrEqual { .. } => Some(CC_G),
                    Instruction::IntGreater { .. } => Some(CC_LE),
                    Instruction::IntGreaterOrEqual { .. } => Some(CC_L),
                    Instruction::IntEqual { .. } => Some(CC_NE),
                    Instruction::IntNotEqual { .. } => Some(CC_E),
                    _ => None,
                };
                if let Some(cc_false) = fused_cc_false {
                    asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                    asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                    asm.emit_slice(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                    if target <= pc {
                        // Backward conditional jump: check interrupt stride on taken branch!
                        let skip = asm.jcc_placeholder(invert_cc(cc_false));
                        asm.emit_slice(&[0x49, 0xFF, 0xCC]); // dec r12
                        let int_p = asm.jcc_placeholder(CC_E);
                        let int_res = asm.pos();
                        cold_interrupts.push(ColdInterrupt {
                            patch_pos: int_p,
                            resume_pos: int_res,
                            fault_pc: target,
                            fault_fn: fid,
                            bb_rewind: 0,
                        });
                        let jp = asm.jmp_placeholder();
                        pending_jumps.push((jp, target));
                        let after = asm.pos();
                        asm.patch_rel32(skip, after)?;
                    } else {
                        let jp = asm.jcc_placeholder(cc_false);
                        pending_jumps.push((jp, target));
                    }
                    pc_offsets[pc + 1] = pc_offsets[pc];
                    pc += 2;
                    continue;
                }
            }
        }

        // ---------- Peephole 2: ConstInt + IntAdd/IntSubtract/IntMultiply fusion ----------
        if pc + 1 < n && !is_bb_start[pc + 1] {
            if let Instruction::ConstInt { value, .. } = f.instructions[pc] {
                if let Ok(imm32) = i32::try_from(value) {
                    let next_rewind = (current_bb_start + current_bb_len - (pc + 2)) as i32;
                    match &f.instructions[pc + 1] {
                        Instruction::IntAdd { .. } => {
                            asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                            if let Ok(imm8) = i8::try_from(imm32) {
                                asm.emit_slice(&[0x48, 0x83, 0xC0, imm8 as u8]);
                            } else {
                                asm.emit_slice(&[0x48, 0x05]);
                                asm.emit_i32(imm32);
                            }
                            let ov = asm.jcc_placeholder(CC_O);
                            cold_traps.push(ColdTrap {
                                patch_pos: ov,
                                fault_code: FAULT_INT_OVERFLOW,
                                fault_pc: pc + 1,
                                fault_fn: fid,
                                op_kind: OP_ADD,
                                bb_rewind: Some(next_rewind),
                                is_limit_trap: false,
                                bb_start_pc: current_bb_start,
                            });
                            asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
                            pc_offsets[pc + 1] = pc_offsets[pc];
                            pc += 2;
                            continue;
                        }
                        Instruction::IntSubtract { .. } => {
                            asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                            if let Ok(imm8) = i8::try_from(imm32) {
                                asm.emit_slice(&[0x48, 0x83, 0xE8, imm8 as u8]);
                            } else {
                                asm.emit_slice(&[0x48, 0x2D]);
                                asm.emit_i32(imm32);
                            }
                            let ov = asm.jcc_placeholder(CC_O);
                            cold_traps.push(ColdTrap {
                                patch_pos: ov,
                                fault_code: FAULT_INT_OVERFLOW,
                                fault_pc: pc + 1,
                                fault_fn: fid,
                                op_kind: OP_SUB,
                                bb_rewind: Some(next_rewind),
                                is_limit_trap: false,
                                bb_start_pc: current_bb_start,
                            });
                            asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
                            pc_offsets[pc + 1] = pc_offsets[pc];
                            pc += 2;
                            continue;
                        }
                        Instruction::IntMultiply { .. } => {
                            asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                            asm.emit_slice(&[0x48, 0x69, 0xC0]); // imul rax, rax, imm32
                            asm.emit_i32(imm32);
                            let ov = asm.jcc_placeholder(CC_O);
                            cold_traps.push(ColdTrap {
                                patch_pos: ov,
                                fault_code: FAULT_INT_OVERFLOW,
                                fault_pc: pc + 1,
                                fault_fn: fid,
                                op_kind: OP_MUL,
                                bb_rewind: Some(next_rewind),
                                is_limit_trap: false,
                                bb_start_pc: current_bb_start,
                            });
                            asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
                            pc_offsets[pc + 1] = pc_offsets[pc];
                            pc += 2;
                            continue;
                        }
                        _ => {}
                    }
                }
            }
        }

        // ---------- Standard Single-Instruction Emission ----------
        match &f.instructions[pc] {
            Instruction::ConstInt { value, .. } => {
                asm.mov_ri64(RAX, *value);
                asm.store_rbp(slot_disp(num_locals, sp), RAX);
            }
            Instruction::ConstBool { value, .. } => {
                asm.mov_ri64(RAX, i64::from(*value));
                asm.store_rbp(slot_disp(num_locals, sp), RAX);
            }
            Instruction::ConstFloat { value, .. } => {
                asm.mov_ri64(RAX, value.get().to_bits() as i64);
                asm.store_rbp(slot_disp(num_locals, sp), RAX);
            }
            Instruction::LoadParam { index, .. } => {
                asm.load_rbp(RAX, param_disp(*index));
                asm.store_rbp(slot_disp(num_locals, sp), RAX);
            }
            Instruction::LoadLocal { index, .. } => {
                asm.load_rbp(RAX, local_disp(*index));
                asm.store_rbp(slot_disp(num_locals, sp), RAX);
            }
            Instruction::StoreLocal { index, .. } => {
                if let Some((arena_disp, struct_size)) = local_struct_arenas.get(*index).copied().flatten() {
                    asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                    asm.lea_rbp(R11, arena_disp);
                    asm.emit_memcpy_const(R11, 0, RCX, 0, struct_size);
                    asm.store_rbp(local_disp(*index), R11);
                } else {
                    asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                    asm.store_rbp(local_disp(*index), RAX);
                }
            }
            Instruction::ReadField { ty, index, .. } => {
                let Some(JitPodType::Struct { fields, .. }) =
                    schema.and_then(|s| resolve_pod_schema_struct(s, ty, 0))
                else {
                    return Err("non-POD struct in ReadField");
                };
                let (field_off, field_ty) = fields.get(*index).ok_or("field index out of bounds")?;
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                match field_ty {
                    JitPodType::Unit => asm.mov_ri64(RAX, 0),
                    JitPodType::Int | JitPodType::Float => asm.load_mem64(RAX, RAX, *field_off as i32),
                    JitPodType::Bool => asm.load_mem8_zx(RAX, RAX, *field_off as i32),
                    JitPodType::Struct { .. } => asm.lea_mem(RAX, RAX, *field_off as i32),
                }
                asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
            }
            Instruction::ConstructStruct { ty, .. } => {
                let Some(st) = schema.and_then(|s| resolve_pod_schema_struct(s, ty, 0)) else {
                    return Err("non-POD struct in ConstructStruct");
                };
                let has_padding = st.has_padding();
                let JitPodType::Struct { size, fields, .. } = st else {
                    return Err("non-POD struct in ConstructStruct");
                };
                let k = fields.len();
                let fused_local = construct_direct_local[pc];
                if let Some((dst_arena_disp, _)) = fused_local {
                    asm.lea_rbp(R11, dst_arena_disp);
                    if has_padding {
                        asm.emit_memzero_const(R11, 0, size);
                    }
                } else if let Some((scratch_disp, scratch_size)) = construct_scratches[pc] {
                    asm.lea_rbp(R11, scratch_disp);
                    if has_padding {
                        asm.emit_memzero_const(R11, 0, scratch_size);
                    }
                } else {
                    // Direct-to-output zero-copy fast path (caller already zeroed `out_ptr`!).
                    asm.load_rbx(R11, OFF_POD_OUT_PTR);
                }
                for (fidx, (field_off, field_ty)) in fields.iter().enumerate() {
                    let sdisp = slot_disp(num_locals, sp - k + fidx);
                    match field_ty {
                        JitPodType::Unit => {}
                        JitPodType::Int | JitPodType::Float => {
                            asm.load_rbp(RAX, sdisp);
                            asm.store_mem64(R11, *field_off as i32, RAX);
                        }
                        JitPodType::Bool => {
                            asm.load_rbp(RAX, sdisp);
                            asm.store_mem8(R11, *field_off as i32, RAX);
                        }
                        JitPodType::Struct { size: sub_size, .. } => {
                            asm.load_rbp(RCX, sdisp);
                            asm.emit_memcpy_const(R11, *field_off as i32, RCX, 0, *sub_size);
                        }
                    }
                }
                if let Some((_, dst_local)) = fused_local {
                    asm.store_rbp(local_disp(dst_local), R11);
                    pc += 1; // Skip fused `StoreLocal` (already written directly into local arena!).
                } else {
                    asm.store_rbp(slot_disp(num_locals, sp - k), R11);
                }
            }
            Instruction::Pop { .. } => {
                // Static stack height decreases by 1; zero instructions needed!
            }
            Instruction::IntAdd { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x01, 0xC8]); // add rax, rcx
                let ov = asm.jcc_placeholder(CC_O);
                cold_traps.push(ColdTrap {
                    patch_pos: ov,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_ADD,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntSubtract { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x29, 0xC8]); // sub rax, rcx
                let ov = asm.jcc_placeholder(CC_O);
                cold_traps.push(ColdTrap {
                    patch_pos: ov,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_SUB,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntMultiply { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x0F, 0xAF, 0xC1]); // imul rax, rcx
                let ov = asm.jcc_placeholder(CC_O);
                cold_traps.push(ColdTrap {
                    patch_pos: ov,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_MUL,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntNeg { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0xF7, 0xD8]); // neg rax
                let ov = asm.jcc_placeholder(CC_O);
                cold_traps.push(ColdTrap {
                    patch_pos: ov,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_NEG,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
            }
            Instruction::IntDivide { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                // Div by zero check
                asm.emit_slice(&[0x48, 0x85, 0xC9]); // test rcx, rcx
                let dz = asm.jcc_placeholder(CC_E);
                cold_traps.push(ColdTrap {
                    patch_pos: dz,
                    fault_code: FAULT_DIV_ZERO,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_DIV,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                // i64::MIN / -1 overflow check
                asm.emit_slice(&[0x48, 0x83, 0xF9, 0xFF]); // cmp rcx, -1
                let not_neg1 = asm.jcc_placeholder(CC_NE);
                asm.mov_ri64(RDX, i64::MIN);
                asm.emit_slice(&[0x48, 0x39, 0xD0]); // cmp rax, rdx
                let ov = asm.jcc_placeholder(CC_E);
                cold_traps.push(ColdTrap {
                    patch_pos: ov,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_DIV,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                let ok_div = asm.pos();
                asm.patch_rel32(not_neg1, ok_div)?;
                asm.emit_slice(&[0x48, 0x99]); // cqo
                asm.emit_slice(&[0x48, 0xF7, 0xF9]); // idiv rcx
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntBitAnd { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x21, 0xC8]);
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntBitOr { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x09, 0xC8]);
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntBitXor { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x31, 0xC8]);
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntShiftLeft { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x83, 0xF9, 0x3F]); // cmp rcx, 63
                let bad = asm.jcc_placeholder(CC_A); // unsigned > 63 catches < 0 and >= 64!
                cold_traps.push(ColdTrap {
                    patch_pos: bad,
                    fault_code: FAULT_SHIFT_RANGE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_SHL,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.emit_slice(&[0x48, 0xD3, 0xE0]); // shl rax, cl
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntShiftRight { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x83, 0xF9, 0x3F]); // cmp rcx, 63
                let bad = asm.jcc_placeholder(CC_A);
                cold_traps.push(ColdTrap {
                    patch_pos: bad,
                    fault_code: FAULT_SHIFT_RANGE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_SHR,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.emit_slice(&[0x48, 0xD3, 0xF8]); // sar rax, cl
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntLess { .. }
            | Instruction::IntLessOrEqual { .. }
            | Instruction::IntGreater { .. }
            | Instruction::IntGreaterOrEqual { .. }
            | Instruction::IntEqual { .. }
            | Instruction::IntNotEqual { .. } => {
                let setcc = match &f.instructions[pc] {
                    Instruction::IntLess { .. } => 0x9C,
                    Instruction::IntLessOrEqual { .. } => 0x9E,
                    Instruction::IntGreater { .. } => 0x9F,
                    Instruction::IntGreaterOrEqual { .. } => 0x9D,
                    Instruction::IntEqual { .. } => 0x94,
                    Instruction::IntNotEqual { .. } => 0x95,
                    _ => unreachable!(),
                };
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x39, 0xC8]); // cmp rax, rcx
                asm.emit_slice(&[0x0F, setcc, 0xC0]); // setcc al
                asm.emit_slice(&[0x48, 0x0F, 0xB6, 0xC0]); // movzx rax, al
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::FloatNeg { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                asm.mov_ri64(RDX, i64::MIN); // 0x8000_0000_0000_0000
                asm.emit_slice(&[0x48, 0x31, 0xD0]); // xor rax, rdx
                asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
            }
            Instruction::FloatAdd { .. }
            | Instruction::FloatSubtract { .. }
            | Instruction::FloatMultiply { .. }
            | Instruction::FloatDivide { .. } => {
                let is_div = matches!(&f.instructions[pc], Instruction::FloatDivide { .. });
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                if is_div {
                    // Reject divide by +0.0 or -0.0
                    asm.mov_ri64(RDX, i64::MAX); // 0x7FFF_FFFF_FFFF_FFFF
                    asm.mov_rr(R8, RCX);
                    asm.emit_slice(&[0x49, 0x21, 0xD0]); // and r8, rdx
                    asm.emit_slice(&[0x4D, 0x85, 0xC0]); // test r8, r8
                    let dz = asm.jcc_placeholder(CC_E);
                    cold_traps.push(ColdTrap {
                        patch_pos: dz,
                        fault_code: FAULT_FLOAT_DIV_ZERO,
                        fault_pc: pc,
                        fault_fn: fid,
                        op_kind: 0,
                        bb_rewind: Some(rewind_on_fault),
                        is_limit_trap: false,
                        bb_start_pc: current_bb_start,
                    });
                }
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]); // movq xmm1, rcx
                let sse_op = match &f.instructions[pc] {
                    Instruction::FloatAdd { .. } => 0x58,
                    Instruction::FloatSubtract { .. } => 0x5C,
                    Instruction::FloatMultiply { .. } => 0x59,
                    Instruction::FloatDivide { .. } => 0x5E,
                    _ => unreachable!(),
                };
                asm.emit_slice(&[0xF2, 0x0F, sse_op, 0xC1]); // <op>sd xmm0, xmm1
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
                // Check finite: (rax & 0x7FF0_0000_0000_0000) == 0x7FF0_0000_0000_0000 -> trap!
                asm.mov_ri64(RDX, 0x7FF0_0000_0000_0000_u64 as i64);
                asm.mov_rr(R8, RAX);
                asm.emit_slice(&[0x49, 0x21, 0xD0]); // and r8, rdx
                asm.emit_slice(&[0x49, 0x39, 0xD0]); // cmp r8, rdx
                let nf = asm.jcc_placeholder(CC_E);
                cold_traps.push(ColdTrap {
                    patch_pos: nf,
                    fault_code: FAULT_FLOAT_NON_FINITE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: 0,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::FloatLess { .. }
            | Instruction::FloatLessOrEqual { .. }
            | Instruction::FloatGreater { .. }
            | Instruction::FloatGreaterOrEqual { .. }
            | Instruction::FloatEqual { .. }
            | Instruction::FloatNotEqual { .. } => {
                let setcc = match &f.instructions[pc] {
                    Instruction::FloatLess { .. } => 0x92,         // setb
                    Instruction::FloatLessOrEqual { .. } => 0x96,  // setbe
                    Instruction::FloatGreater { .. } => 0x97,      // seta
                    Instruction::FloatGreaterOrEqual { .. } => 0x93, // setae
                    Instruction::FloatEqual { .. } => 0x94,        // sete
                    Instruction::FloatNotEqual { .. } => 0x95,     // setne
                    _ => unreachable!(),
                };
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 2));
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x6E, 0xC0]); // movq xmm0, rax
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x6E, 0xC9]); // movq xmm1, rcx
                asm.emit_slice(&[0x66, 0x0F, 0x2E, 0xC1]); // ucomisd xmm0, xmm1
                asm.emit_slice(&[0x0F, setcc, 0xC0]); // setcc al
                asm.emit_slice(&[0x48, 0x0F, 0xB6, 0xC0]); // movzx rax, al
                asm.store_rbp(slot_disp(num_locals, sp - 2), RAX);
            }
            Instruction::IntToFloat { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0xF2, 0x48, 0x0F, 0x2A, 0xC0]); // cvtsi2sd xmm0, rax
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x7E, 0xC0]); // movq rax, xmm0
                asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
            }
            Instruction::FloatToInt { .. } => {
                asm.load_rbp(RCX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x66, 0x48, 0x0F, 0x6E, 0xC1]); // movq xmm0, rcx
                asm.emit_slice(&[0xF2, 0x48, 0x0F, 0x2C, 0xC0]); // cvttsd2si rax, xmm0
                asm.mov_ri64(RDX, i64::MIN);
                asm.emit_slice(&[0x48, 0x39, 0xD0]); // cmp rax, rdx
                let ok_f2i = asm.jcc_placeholder(CC_NE);
                asm.mov_ri64(RDX, 0xC3E0_0000_0000_0000_u64 as i64); // exact -2^63 in f64
                asm.emit_slice(&[0x48, 0x39, 0xD1]); // cmp rcx, rdx
                let bad_f2i = asm.jcc_placeholder(CC_NE);
                cold_traps.push(ColdTrap {
                    patch_pos: bad_f2i,
                    fault_code: FAULT_FLOAT_OUT_OF_RANGE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: 0,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                let after = asm.pos();
                asm.patch_rel32(ok_f2i, after)?;
                asm.store_rbp(slot_disp(num_locals, sp - 1), RAX);
            }
            Instruction::Jump { target, .. } => {
                if *target <= pc {
                    // Backward jump: periodic interrupt check!
                    asm.emit_slice(&[0x49, 0xFF, 0xCC]); // dec r12
                    let int_p = asm.jcc_placeholder(CC_E);
                    let int_res = asm.pos();
                    cold_interrupts.push(ColdInterrupt {
                        patch_pos: int_p,
                        resume_pos: int_res,
                        fault_pc: *target,
                        fault_fn: fid,
                        bb_rewind: 0,
                    });
                }
                let jp = asm.jmp_placeholder();
                pending_jumps.push((jp, *target));
            }
            Instruction::JumpIfFalse { target, .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
                if *target <= pc {
                    let skip = asm.jcc_placeholder(CC_NE);
                    asm.emit_slice(&[0x49, 0xFF, 0xCC]); // dec r12
                    let int_p = asm.jcc_placeholder(CC_E);
                    let int_res = asm.pos();
                    cold_interrupts.push(ColdInterrupt {
                        patch_pos: int_p,
                        resume_pos: int_res,
                        fault_pc: *target,
                        fault_fn: fid,
                        bb_rewind: 0,
                    });
                    let jp = asm.jmp_placeholder();
                    pending_jumps.push((jp, *target));
                    let after = asm.pos();
                    asm.patch_rel32(skip, after)?;
                } else {
                    let jp = asm.jcc_placeholder(CC_E);
                    pending_jumps.push((jp, *target));
                }
            }
            Instruction::Call { target, argc, .. } => {
                let callee_sig = program
                    .signatures()
                    .and_then(|s| s.get(target.index()))
                    .ok_or("missing callee signature")?;
                let pad_stack = (*argc & 1) == 1;
                if pad_stack {
                    asm.sub_rsp(8);
                }
                for i in (0..*argc).rev() {
                    asm.load_rbp(RAX, slot_disp(num_locals, sp - *argc + i));
                    asm.push_r(RAX);
                }
                let arg_bytes = ((*argc + usize::from(pad_stack)) * 8) as i32;
                if eligible.contains(&target.raw()) {
                    if let Some((scratch_disp, save_out_disp, ret_sz, has_pad)) =
                        call_scratches[pc]
                    {
                        asm.load_rbx(RAX, OFF_POD_OUT_PTR);
                        asm.store_rbp(save_out_disp, RAX);
                        asm.lea_rbp(R11, scratch_disp);
                        if has_pad {
                            asm.emit_memzero_const(R11, 0, ret_sz);
                        }
                        asm.store_rbx(OFF_POD_OUT_PTR, R11);
                    }
                    let cp = asm.call_placeholder();
                    pending_calls.push((cp, target.raw()));
                    asm.add_rsp(arg_bytes);
                    if let Some((_, save_out_disp, _, _)) = call_scratches[pc] {
                        asm.load_rbp(R11, save_out_disp);
                        asm.store_rbx(OFF_POD_OUT_PTR, R11);
                    }
                    if callee_sig.return_type != Type::Unit {
                        asm.store_rbp(slot_disp(num_locals, sp - *argc), RAX);
                    }
                } else {
                    // Host Call Trampoline: invoke non-JIT scalar-ABI callee via lyi_vm!
                    // Signature: extern "C" fn(ctx: *mut JitContext, target_fid: u32, args: *const i64, argc: usize) -> u64
                    asm.store_rbx(OFF_INSTRUCTIONS, R13);
                    asm.store_rbx(OFF_CALL_DEPTH, R15);
                    #[cfg(windows)]
                    {
                        asm.mov_rr(RCX, RBX);
                        asm.mov_ri64(RDX, target.raw() as i64);
                        asm.mov_rr(R8, RSP);
                        asm.mov_ri64(R9, *argc as i64);
                        asm.sub_rsp(32); // Windows x64 shadow space (rsp stays 16-byte aligned!)
                        asm.call_rbx_indirect(OFF_HOST_CALL_FN);
                        asm.add_rsp(32 + arg_bytes);
                    }
                    #[cfg(unix)]
                    {
                        asm.mov_rr(RDI, RBX);
                        asm.mov_ri64(RSI, target.raw() as i64);
                        asm.mov_rr(RDX, RSP);
                        asm.mov_ri64(RCX, *argc as i64);
                        asm.call_rbx_indirect(OFF_HOST_CALL_FN);
                        asm.add_rsp(arg_bytes);
                    }
                    asm.load_rbx(R13, OFF_INSTRUCTIONS);
                    asm.emit_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
                    let ok = asm.jcc_placeholder(CC_E);
                    asm.jmp_rbx_indirect(OFF_TRAP_TARGET);
                    let resume = asm.pos();
                    asm.patch_rel32(ok, resume)?;
                    if callee_sig.return_type != Type::Unit {
                        asm.load_rbx(RAX, OFF_RETURN_VALUE);
                        asm.store_rbp(slot_disp(num_locals, sp - *argc), RAX);
                    }
                }
            }
            Instruction::Assert { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                asm.emit_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
                let bad = asm.jcc_placeholder(CC_E);
                cold_traps.push(ColdTrap {
                    patch_pos: bad,
                    fault_code: FAULT_ASSERT_FAILED,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: 0,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
            }
            Instruction::ReturnValue { .. } => {
                asm.load_rbp(RAX, slot_disp(num_locals, sp - 1));
                if let Some(ret_size) = ret_pod_struct_size {
                    // Materialize returned struct into `[rbx + OFF_POD_OUT_PTR]` BEFORE
                    // tearing down our stack frame so local/scratch returns stay safe
                    // across both top-level trampolines and nested POD-to-POD calls.
                    asm.load_rbx(R11, OFF_POD_OUT_PTR);
                    asm.emit_slice(&[0x4C, 0x39, 0xD8]); // cmp rax, r11
                    let already = asm.jcc_placeholder(CC_E);
                    asm.emit_memcpy_const(R11, 0, RAX, 0, ret_size);
                    asm.mov_rr(RAX, R11);
                    let done_ret = asm.pos();
                    asm.patch_rel32(already, done_ret)?;
                }
                asm.emit_slice(&[0x49, 0xFF, 0xCF]); // dec r15
                asm.mov_rr(RSP, RBP);
                asm.pop_r(RBP);
                asm.ret();
            }
            Instruction::Return { .. } => {
                asm.mov_ri64(RAX, 0);
                asm.emit_slice(&[0x49, 0xFF, 0xCF]); // dec r15
                asm.mov_rr(RSP, RBP);
                asm.pop_r(RBP);
                asm.ret();
            }
            _ => return Err("unsupported instruction in JIT emitter"),
        }

        pc += 1;
    }

    // Patch all intra-function jumps
    for (patch_pos, target_pc) in pending_jumps {
        let target_offset = *pc_offsets.get(target_pc).ok_or("jump target out of bounds")?;
        asm.patch_rel32(patch_pos, target_offset)?;
    }

    // Emit cold interrupt stubs (placed after function body so hot code stays L1i-dense!)
    for ci in cold_interrupts {
        let stub_pos = asm.pos();
        asm.patch_rel32(ci.patch_pos, stub_pos)?;
        asm.mov_ri64(R12, CANCEL_STRIDE as i64);
        // Check if interrupt_fn != 0; call extern "C" fn(*mut JitContext) -> u64
        asm.load_rbx(RAX, OFF_INTERRUPT_FN);
        asm.emit_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
        let no_cb = asm.jcc_placeholder(CC_E);
        #[cfg(windows)]
        {
            asm.mov_rr(RCX, RBX);
            asm.sub_rsp(32); // Windows x64 shadow space (rsp stays 16-byte aligned!)
            asm.call_rbx_indirect(OFF_INTERRUPT_FN);
            asm.add_rsp(32);
        }
        #[cfg(unix)]
        {
            asm.mov_rr(RDI, RBX);
            asm.call_rbx_indirect(OFF_INTERRUPT_FN);
        }
        asm.emit_slice(&[0x48, 0x85, 0xC0]); // test rax, rax
        let ok_res = asm.jcc_placeholder(CC_E);
        // Interrupted! rax holds FAULT_CANCELLED (2) or FAULT_DEADLINE (9)
        if ci.bb_rewind > 0 {
            asm.emit_slice(&[0x49, 0x81, 0xED]); // sub r13, imm32
            asm.emit_i32(ci.bb_rewind);
        }
        asm.store_rbx(OFF_FAULT_CODE, RAX);
        asm.store_rbx_imm32(OFF_FAULT_PC, ci.fault_pc as i32);
        asm.store_rbx_imm32(OFF_FAULT_FN, ci.fault_fn as i32);
        asm.jmp_rbx_indirect(OFF_TRAP_TARGET);

        let resume_jmp_pos = asm.pos();
        asm.patch_rel32(no_cb, resume_jmp_pos)?;
        asm.patch_rel32(ok_res, resume_jmp_pos)?;
        let back = asm.jmp_placeholder();
        asm.patch_rel32(back, ci.resume_pos)?;
    }

    // Emit cold trap stubs (zero impact on hot L1 instruction cache lines!)
    for ct in cold_traps {
        let stub_pos = asm.pos();
        asm.patch_rel32(ct.patch_pos, stub_pos)?;
        if ct.is_limit_trap {
            // r13 has NOT been incremented yet.
            // Exact faulting PC = bb_start + (max_instructions - r13); exact executed = r14.
            asm.mov_rr(RAX, R14);
            asm.emit_slice(&[0x4C, 0x29, 0xE8]); // sub rax, r13
            if ct.bb_start_pc > 0 {
                asm.emit_slice(&[0x48, 0x05]); // add rax, imm32
                asm.emit_i32(ct.bb_start_pc as i32);
            }
            asm.store_rbx(OFF_FAULT_PC, RAX);
            asm.mov_rr(R13, R14);
        } else {
            if let Some(rewind) = ct.bb_rewind {
                if rewind > 0 {
                    asm.emit_slice(&[0x49, 0x81, 0xED]); // sub r13, imm32
                    asm.emit_i32(rewind);
                }
            }
            asm.store_rbx_imm32(OFF_FAULT_PC, ct.fault_pc as i32);
        }
        asm.store_rbx_imm32(OFF_FAULT_CODE, ct.fault_code as i32);
        asm.store_rbx_imm32(OFF_FAULT_FN, ct.fault_fn as i32);
        asm.store_rbx_imm32(OFF_FAULT_OP_KIND, ct.op_kind as i32);
        asm.jmp_rbx_indirect(OFF_TRAP_TARGET);
    }

    Ok(())
}

fn invert_cc(cc: u8) -> u8 {
    cc ^ 1
}
