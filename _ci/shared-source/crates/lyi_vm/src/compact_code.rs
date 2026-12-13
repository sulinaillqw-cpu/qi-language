//! Compact 8-byte instruction stream and cold side-tables for `CheckedVm` (VM-2).
//!
//! Translates a statically verified `BytecodeProgram` (whose `Instruction` enum is
//! ~48-56 bytes per element because of inline `Span`, `String`, and `Type` payloads)
//! into a dense `8`-byte-per-instruction stream (8 instructions per 64-byte L1 cache
//! line) with pre-resolved fast type tags and arity/local/member counts.
//!
//! `Span` values and cold/heavy opcodes remain in the original immutable
//! `BytecodeProgram` and are only read on cold instructions or error paths.
//! Compiled `CompactProgram` snapshots are cached per `ProgramIdentity` in a
//! bounded global LRU cache fronted by a zero-lock 4-slot thread-local micro-cache.

use std::{
    cell::RefCell,
    mem::size_of,
    sync::{Arc, Mutex, OnceLock},
};

use lyi_bytecode::{BytecodeProgram, Instruction, ProgramIdentity, VerifiedProgram};
use lyi_diagnostics::Span;
use lyi_hir::schema::{ListTypeId, RawDeclKind, SchemaTypeId};

use crate::checked_value::{type_to_fast_tag, FAST_TY_COMPLEX};

// Hot compact opcodes (0..=38), kept contiguous for a tight L1i jump table.
pub(crate) const OP_CONST_INT32: u8 = 0;
pub(crate) const OP_CONST_INT64: u8 = 1;
pub(crate) const OP_CONST_BOOL: u8 = 2;
pub(crate) const OP_CONST_STRING: u8 = 3;
pub(crate) const OP_LOAD_PARAM: u8 = 4;
pub(crate) const OP_LOAD_LOCAL: u8 = 5;
pub(crate) const OP_STORE_LOCAL: u8 = 6;
pub(crate) const OP_POP: u8 = 7;
pub(crate) const OP_INT_ADD: u8 = 8;
pub(crate) const OP_INT_SUB: u8 = 9;
pub(crate) const OP_INT_MUL: u8 = 10;
pub(crate) const OP_INT_DIV: u8 = 11;
pub(crate) const OP_INT_NEG: u8 = 12;
pub(crate) const OP_INT_BIT_AND: u8 = 13;
pub(crate) const OP_INT_BIT_OR: u8 = 14;
pub(crate) const OP_INT_BIT_XOR: u8 = 15;
pub(crate) const OP_INT_SHL: u8 = 16;
pub(crate) const OP_INT_SHR: u8 = 17;
pub(crate) const OP_INT_LT: u8 = 18;
pub(crate) const OP_INT_LE: u8 = 19;
pub(crate) const OP_INT_GT: u8 = 20;
pub(crate) const OP_INT_GE: u8 = 21;
pub(crate) const OP_INT_EQ: u8 = 22;
pub(crate) const OP_INT_NE: u8 = 23;
pub(crate) const OP_JUMP: u8 = 24;
pub(crate) const OP_JUMP_IF_FALSE: u8 = 25;
pub(crate) const OP_CALL: u8 = 26;
pub(crate) const OP_RETURN: u8 = 27;
pub(crate) const OP_RETURN_VALUE: u8 = 28;
pub(crate) const OP_STRING_EQUALS: u8 = 29;
pub(crate) const OP_STRING_LENGTH: u8 = 30;
pub(crate) const OP_STRING_CHAR_AT: u8 = 31;
pub(crate) const OP_CONSTRUCT_STRUCT: u8 = 32;
pub(crate) const OP_CONSTRUCT_ENUM: u8 = 33;
pub(crate) const OP_READ_FIELD: u8 = 34;
pub(crate) const OP_TEST_VARIANT: u8 = 35;
pub(crate) const OP_DECOMPOSE_VARIANT: u8 = 36;
pub(crate) const OP_LIST_LENGTH: u8 = 37;
pub(crate) const OP_LIST_GET: u8 = 38;
pub(crate) const OP_LIST_APPEND: u8 = 39;
/// Any opcode not specialized in the hot loop falls back to `exec_cold_op`,
/// which reads the original `Instruction` directly from `BytecodeProgram`.
pub(crate) const OP_COLD: u8 = 40;
/// Exact-accounting superinstructions (`pc` stays 1:1 with original `BytecodeProgram`;
/// fused op skips `k - 1` untouched follower ops on the fast path and falls back to
/// `exec_cold_op(instr_pc)` near resource limits or on any trap/overflow).
/// `LoadLocal(a) + ConstInt32(b) + IntAdd + StoreLocal(a)` (4 ins)
pub(crate) const OP_INC_LOCAL: u8 = 41;
/// `LoadLocal(a) + ConstInt32(b) + IntAdd` (3 ins)
pub(crate) const OP_LOAD_LOCAL_CONST_ADD: u8 = 42;
/// `LoadLocal(a) + LoadParam(aux) + IntLt + JumpIfFalse(b)` (4 ins)
pub(crate) const OP_CMP_LT_LOCAL_PARAM_JIF: u8 = 43;
/// `ConstInt32(b) + {aux: 0=Add, 1=Sub, 2=Mul, 3=BitAnd}` (2 ins)
pub(crate) const OP_CONST_INT32_OP: u8 = 44;
/// `LoadLocal(aux) + ReadField(a=field_idx, b=schema_idx)` (2 ins, 0 struct Arc clone/drop)
pub(crate) const OP_LOAD_LOCAL_READ_FIELD: u8 = 45;
/// `LoadParam(aux) + ReadField(a=field_idx, b=schema_idx)` (2 ins, 0 struct Arc clone/drop)
pub(crate) const OP_LOAD_PARAM_READ_FIELD: u8 = 46;

/// Fixed 8-byte instruction word (8 ops per 64-byte L1 cache line).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct CompactOp {
    pub(crate) op: u8,
    pub(crate) aux: u8,
    pub(crate) a: u16,
    pub(crate) b: u32,
}

const _: [(); 8] = [(); size_of::<CompactOp>()];

impl CompactOp {
    #[inline(always)]
    const fn simple(op: u8) -> Self {
        Self {
            op,
            aux: 0,
            a: 0,
            b: 0,
        }
    }

    #[inline(always)]
    const fn with_b(op: u8, b: u32) -> Self {
        Self {
            op,
            aux: 0,
            a: 0,
            b,
        }
    }

    #[inline(always)]
    const fn with_ab(op: u8, a: u16, b: u32) -> Self {
        Self { op, aux: 0, a, b }
    }

    #[inline(always)]
    const fn full(op: u8, aux: u8, a: u16, b: u32) -> Self {
        Self { op, aux, a, b }
    }

    #[inline(always)]
    const fn cold() -> Self {
        Self::simple(OP_COLD)
    }
}

pub(crate) struct EnumOpMeta {
    pub(crate) schema_idx: u32,
    pub(crate) variant: usize,
    pub(crate) payload_count: usize,
}

pub(crate) struct CompactFunction {
    pub(crate) ops: Box<[CompactOp]>,
    pub(crate) arity: usize,
    pub(crate) local_count: usize,
    pub(crate) span: Span,
    pub(crate) param_fast_types: Box<[u8]>,
    pub(crate) return_fast_type: u8,
    pub(crate) all_fast_params: bool,
}

pub(crate) struct CompactProgram {
    pub(crate) functions: Box<[CompactFunction]>,
    pub(crate) const_ints: Box<[i64]>,
    pub(crate) const_strings: Box<[Box<str>]>,
    pub(crate) schema_types: Box<[SchemaTypeId]>,
    pub(crate) list_types: Box<[ListTypeId]>,
    pub(crate) enum_meta: Box<[EnumOpMeta]>,
}

fn compile_compact(program: &BytecodeProgram) -> CompactProgram {
    let mut const_ints: Vec<i64> = Vec::new();
    let mut const_strings: Vec<Box<str>> = Vec::new();
    let mut schema_types: Vec<SchemaTypeId> = Vec::new();
    let mut list_types: Vec<ListTypeId> = Vec::new();
    let mut enum_meta: Vec<EnumOpMeta> = Vec::new();

    let push_schema = |schema_types: &mut Vec<SchemaTypeId>, ty: &SchemaTypeId| -> Option<u32> {
        if let Some(pos) = schema_types.iter().position(|existing| existing == ty) {
            return u32::try_from(pos).ok();
        }
        let idx = u32::try_from(schema_types.len()).ok()?;
        schema_types.push(ty.clone());
        Some(idx)
    };

    let push_list = |list_types: &mut Vec<ListTypeId>, ty: &ListTypeId| -> Option<u32> {
        if let Some(pos) = list_types.iter().position(|existing| existing == ty) {
            return u32::try_from(pos).ok();
        }
        let idx = u32::try_from(list_types.len()).ok()?;
        list_types.push(ty.clone());
        Some(idx)
    };

    let schema = program.schema();
    let signatures = program.signatures();

    let mut functions = Vec::with_capacity(program.functions.len());
    for (fn_idx, func) in program.functions.iter().enumerate() {
        let sig = signatures.and_then(|sigs| sigs.get(fn_idx));
        let param_fast_types: Box<[u8]> = match sig {
            Some(s) => s.parameter_types.iter().map(type_to_fast_tag).collect(),
            None => vec![FAST_TY_COMPLEX; func.arity].into_boxed_slice(),
        };
        let all_fast_params = param_fast_types.iter().all(|&t| t != FAST_TY_COMPLEX);
        let return_fast_type = sig
            .map(|s| type_to_fast_tag(&s.return_type))
            .unwrap_or(FAST_TY_COMPLEX);
        let local_fast_types: Vec<u8> = match sig {
            Some(s) => s.local_types.iter().map(type_to_fast_tag).collect(),
            None => Vec::new(),
        };

        let mut ops = Vec::with_capacity(func.instructions.len());
        for (pc, instr) in func.instructions.iter().enumerate() {
            let compact = match instr {
                Instruction::ConstInt { value, .. } => {
                    if let Ok(v32) = i32::try_from(*value) {
                        CompactOp::with_b(OP_CONST_INT32, v32 as u32)
                    } else if let Ok(idx) = u32::try_from(const_ints.len()) {
                        const_ints.push(*value);
                        CompactOp::with_b(OP_CONST_INT64, idx)
                    } else {
                        CompactOp::cold()
                    }
                }
                Instruction::ConstBool { value, .. } => {
                    CompactOp::full(OP_CONST_BOOL, u8::from(*value), 0, 0)
                }
                Instruction::ConstString { value, .. } => {
                    if let Ok(idx) = u32::try_from(const_strings.len()) {
                        const_strings.push(value.as_str().into());
                        CompactOp::with_b(OP_CONST_STRING, idx)
                    } else {
                        CompactOp::cold()
                    }
                }
                Instruction::LoadParam { index, .. } => match u32::try_from(*index) {
                    Ok(idx) => CompactOp::with_b(OP_LOAD_PARAM, idx),
                    Err(_) => CompactOp::cold(),
                },
                Instruction::LoadLocal { index, .. } => match u32::try_from(*index) {
                    Ok(idx) => CompactOp::with_b(OP_LOAD_LOCAL, idx),
                    Err(_) => CompactOp::cold(),
                },
                Instruction::StoreLocal { index, .. } => match u32::try_from(*index) {
                    Ok(idx) => {
                        let ft = local_fast_types
                            .get(*index)
                            .copied()
                            .unwrap_or(FAST_TY_COMPLEX);
                        CompactOp::full(OP_STORE_LOCAL, ft, 0, idx)
                    }
                    Err(_) => CompactOp::cold(),
                },
                Instruction::Pop { .. } => CompactOp::simple(OP_POP),
                Instruction::IntAdd { .. } => CompactOp::simple(OP_INT_ADD),
                Instruction::IntSubtract { .. } => CompactOp::simple(OP_INT_SUB),
                Instruction::IntMultiply { .. } => CompactOp::simple(OP_INT_MUL),
                Instruction::IntDivide { .. } => CompactOp::simple(OP_INT_DIV),
                Instruction::IntNeg { .. } => CompactOp::simple(OP_INT_NEG),
                Instruction::IntBitAnd { .. } => CompactOp::simple(OP_INT_BIT_AND),
                Instruction::IntBitOr { .. } => CompactOp::simple(OP_INT_BIT_OR),
                Instruction::IntBitXor { .. } => CompactOp::simple(OP_INT_BIT_XOR),
                Instruction::IntShiftLeft { .. } => CompactOp::simple(OP_INT_SHL),
                Instruction::IntShiftRight { .. } => CompactOp::simple(OP_INT_SHR),
                Instruction::IntLess { .. } => CompactOp::simple(OP_INT_LT),
                Instruction::IntLessOrEqual { .. } => CompactOp::simple(OP_INT_LE),
                Instruction::IntGreater { .. } => CompactOp::simple(OP_INT_GT),
                Instruction::IntGreaterOrEqual { .. } => CompactOp::simple(OP_INT_GE),
                Instruction::IntEqual { .. } => CompactOp::simple(OP_INT_EQ),
                Instruction::IntNotEqual { .. } => CompactOp::simple(OP_INT_NE),
                Instruction::Jump { target, .. } => match u32::try_from(*target) {
                    Ok(t) => CompactOp::full(OP_JUMP, u8::from(*target <= pc), 0, t),
                    Err(_) => CompactOp::cold(),
                },
                Instruction::JumpIfFalse { target, .. } => match u32::try_from(*target) {
                    Ok(t) => CompactOp::full(OP_JUMP_IF_FALSE, u8::from(*target <= pc), 0, t),
                    Err(_) => CompactOp::cold(),
                },
                Instruction::Call { target, argc, .. } => match u16::try_from(*argc) {
                    Ok(argc16) => CompactOp::with_ab(OP_CALL, argc16, target.raw()),
                    Err(_) => CompactOp::cold(),
                },
                Instruction::Return { .. } => CompactOp::simple(OP_RETURN),
                Instruction::ReturnValue { .. } => CompactOp::simple(OP_RETURN_VALUE),
                Instruction::StringEquals { .. } => CompactOp::simple(OP_STRING_EQUALS),
                Instruction::StringLength { .. } => CompactOp::simple(OP_STRING_LENGTH),
                Instruction::StringCharAt { .. } => CompactOp::simple(OP_STRING_CHAR_AT),
                Instruction::ConstructStruct { ty, .. } => {
                    let count = schema
                        .and_then(|s| s.declaration(ty).ok())
                        .and_then(|decl| match &decl.kind {
                            RawDeclKind::Struct(fields) => u16::try_from(fields.len()).ok(),
                            _ => None,
                        });
                    match (count, push_schema(&mut schema_types, ty)) {
                        (Some(c), Some(sidx)) => CompactOp::with_ab(OP_CONSTRUCT_STRUCT, c, sidx),
                        _ => CompactOp::cold(),
                    }
                }
                Instruction::ConstructEnum { ty, variant, .. } => {
                    let count = schema
                        .and_then(|s| s.declaration(ty).ok())
                        .and_then(|decl| match &decl.kind {
                            RawDeclKind::Enum(variants) => {
                                variants.get(*variant).map(|v| v.payloads.len())
                            }
                            _ => None,
                        });
                    match (
                        count,
                        push_schema(&mut schema_types, ty),
                        u32::try_from(enum_meta.len()).ok(),
                    ) {
                        (Some(payload_count), Some(schema_idx), Some(meta_idx)) => {
                            enum_meta.push(EnumOpMeta {
                                schema_idx,
                                variant: *variant,
                                payload_count,
                            });
                            CompactOp::with_b(OP_CONSTRUCT_ENUM, meta_idx)
                        }
                        _ => CompactOp::cold(),
                    }
                }
                Instruction::ReadField { ty, index, .. } => {
                    match (u16::try_from(*index).ok(), push_schema(&mut schema_types, ty)) {
                        (Some(fidx), Some(sidx)) => CompactOp::with_ab(OP_READ_FIELD, fidx, sidx),
                        _ => CompactOp::cold(),
                    }
                }
                Instruction::TestVariant { ty, variant, .. } => {
                    match (
                        u16::try_from(*variant).ok(),
                        push_schema(&mut schema_types, ty),
                    ) {
                        (Some(vidx), Some(sidx)) => CompactOp::with_ab(OP_TEST_VARIANT, vidx, sidx),
                        _ => CompactOp::cold(),
                    }
                }
                Instruction::DecomposeVariant { ty, variant, .. } => {
                    let count = schema
                        .and_then(|s| s.declaration(ty).ok())
                        .and_then(|decl| match &decl.kind {
                            RawDeclKind::Enum(variants) => {
                                variants.get(*variant).map(|v| v.payloads.len())
                            }
                            _ => None,
                        });
                    match (
                        count,
                        push_schema(&mut schema_types, ty),
                        u32::try_from(enum_meta.len()).ok(),
                    ) {
                        (Some(payload_count), Some(schema_idx), Some(meta_idx)) => {
                            enum_meta.push(EnumOpMeta {
                                schema_idx,
                                variant: *variant,
                                payload_count,
                            });
                            CompactOp::with_b(OP_DECOMPOSE_VARIANT, meta_idx)
                        }
                        _ => CompactOp::cold(),
                    }
                }
                Instruction::ListLength { ty, .. } => match push_list(&mut list_types, ty) {
                    Some(lidx) => CompactOp::with_b(OP_LIST_LENGTH, lidx),
                    None => CompactOp::cold(),
                },
                Instruction::ListGet { ty, .. } => match push_list(&mut list_types, ty) {
                    Some(lidx) => CompactOp::with_b(OP_LIST_GET, lidx),
                    None => CompactOp::cold(),
                },
                Instruction::ListAppend { ty, .. } => match push_list(&mut list_types, ty) {
                    Some(lidx) => CompactOp::with_b(OP_LIST_APPEND, lidx),
                    None => CompactOp::cold(),
                },
                _ => CompactOp::cold(),
            };
            ops.push(compact);
        }

        // Jump-target-safe peephole superinstruction pass:
        // Only fuses `ops[i..i+k]` into `ops[i]` if NO Jump / JumpIfFalse lands inside `(i+1)..(i+k)`,
        // keeping `ops[i+1..i+k]` untouched so slow-path fallbacks stay 100% exact.
        let n_ops = ops.len();
        let mut is_jump_target = vec![false; n_ops];
        for instr in &func.instructions {
            match instr {
                Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
                    if *target < n_ops {
                        is_jump_target[*target] = true;
                    }
                }
                _ => {}
            }
        }
        let mut i = 0usize;
        while i < n_ops {
            // 1. 4-op: LoadLocal(l) + ConstInt32(imm) + IntAdd + StoreLocal(l, FAST_TY_INT)
            if i + 3 < n_ops
                && !is_jump_target[i + 1]
                && !is_jump_target[i + 2]
                && !is_jump_target[i + 3]
                && ops[i].op == OP_LOAD_LOCAL
                && ops[i + 1].op == OP_CONST_INT32
                && ops[i + 2].op == OP_INT_ADD
                && ops[i + 3].op == OP_STORE_LOCAL
                && ops[i + 3].b == ops[i].b
                && ops[i + 3].aux == crate::checked_value::FAST_TY_INT
                && ops[i].b <= u16::MAX as u32
            {
                ops[i] = CompactOp::with_ab(OP_INC_LOCAL, ops[i].b as u16, ops[i + 1].b);
                i += 4;
                continue;
            }
            // 2. 4-op: LoadLocal(l) + LoadParam(p) + IntLt + JumpIfFalse(target)
            if i + 3 < n_ops
                && !is_jump_target[i + 1]
                && !is_jump_target[i + 2]
                && !is_jump_target[i + 3]
                && ops[i].op == OP_LOAD_LOCAL
                && ops[i + 1].op == OP_LOAD_PARAM
                && ops[i + 2].op == OP_INT_LT
                && ops[i + 3].op == OP_JUMP_IF_FALSE
                && ops[i].b <= u16::MAX as u32
                && ops[i + 1].b <= u8::MAX as u32
            {
                ops[i] = CompactOp::full(
                    OP_CMP_LT_LOCAL_PARAM_JIF,
                    ops[i + 1].b as u8,
                    ops[i].b as u16,
                    ops[i + 3].b,
                );
                i += 4;
                continue;
            }
            // 3. 3-op: LoadLocal(l) + ConstInt32(imm) + IntAdd
            if i + 2 < n_ops
                && !is_jump_target[i + 1]
                && !is_jump_target[i + 2]
                && ops[i].op == OP_LOAD_LOCAL
                && ops[i + 1].op == OP_CONST_INT32
                && ops[i + 2].op == OP_INT_ADD
                && ops[i].b <= u16::MAX as u32
            {
                ops[i] = CompactOp::with_ab(OP_LOAD_LOCAL_CONST_ADD, ops[i].b as u16, ops[i + 1].b);
                i += 3;
                continue;
            }
            // 4. 2-op: LoadLocal(l) + ReadField(fidx, sidx)
            if i + 1 < n_ops
                && !is_jump_target[i + 1]
                && ops[i].op == OP_LOAD_LOCAL
                && ops[i + 1].op == OP_READ_FIELD
                && ops[i].b <= u8::MAX as u32
            {
                ops[i] = CompactOp::full(
                    OP_LOAD_LOCAL_READ_FIELD,
                    ops[i].b as u8,
                    ops[i + 1].a,
                    ops[i + 1].b,
                );
                i += 2;
                continue;
            }
            // 5. 2-op: LoadParam(p) + ReadField(fidx, sidx)
            if i + 1 < n_ops
                && !is_jump_target[i + 1]
                && ops[i].op == OP_LOAD_PARAM
                && ops[i + 1].op == OP_READ_FIELD
                && ops[i].b <= u8::MAX as u32
            {
                ops[i] = CompactOp::full(
                    OP_LOAD_PARAM_READ_FIELD,
                    ops[i].b as u8,
                    ops[i + 1].a,
                    ops[i + 1].b,
                );
                i += 2;
                continue;
            }
            // 6. 2-op: ConstInt32(imm) + {IntAdd | IntSub | IntMul | IntBitAnd}
            if i + 1 < n_ops && !is_jump_target[i + 1] && ops[i].op == OP_CONST_INT32 {
                let kind = match ops[i + 1].op {
                    OP_INT_ADD => Some(0u8),
                    OP_INT_SUB => Some(1u8),
                    OP_INT_MUL => Some(2u8),
                    OP_INT_BIT_AND => Some(3u8),
                    _ => None,
                };
                if let Some(k) = kind {
                    ops[i] = CompactOp::full(OP_CONST_INT32_OP, k, 0, ops[i].b);
                    i += 2;
                    continue;
                }
            }
            i += 1;
        }

        functions.push(CompactFunction {
            ops: ops.into_boxed_slice(),
            arity: func.arity,
            local_count: func.local_count,
            span: func.span,
            param_fast_types,
            return_fast_type,
            all_fast_params,
        });
    }

    CompactProgram {
        functions: functions.into_boxed_slice(),
        const_ints: const_ints.into_boxed_slice(),
        const_strings: const_strings.into_boxed_slice(),
        schema_types: schema_types.into_boxed_slice(),
        list_types: list_types.into_boxed_slice(),
        enum_meta: enum_meta.into_boxed_slice(),
    }
}

const GLOBAL_CACHE_CAPACITY: usize = 64;
const LOCAL_CACHE_CAPACITY: usize = 4;

static GLOBAL_COMPACT_CACHE: OnceLock<Mutex<Vec<(ProgramIdentity, Arc<CompactProgram>)>>> =
    OnceLock::new();

thread_local! {
    static LOCAL_COMPACT_CACHE: RefCell<Vec<(ProgramIdentity, Arc<CompactProgram>)>> =
        const { RefCell::new(Vec::new()) };
}

/// Returns the cached `CompactProgram` for `verified`, compiling it at most once
/// per `ProgramIdentity` (fronted by a lock-free thread-local 4-slot micro-cache).
pub(crate) fn get_or_compile(verified: &VerifiedProgram) -> Arc<CompactProgram> {
    let id = verified.identity();

    // 1. Lock-free thread-local micro-cache (hot path for repeated host/SDK calls).
    let local_hit = LOCAL_COMPACT_CACHE.with(|cell| {
        let mut entries = cell.borrow_mut();
        if let Some(pos) = entries.iter().position(|(k, _)| k == id) {
            if pos != 0 {
                let item = entries.remove(pos);
                entries.insert(0, item);
            }
            return Some(Arc::clone(&entries[0].1));
        }
        None
    });
    if let Some(cached) = local_hit {
        return cached;
    }

    // 2. Global bounded LRU cache shared across threads.
    let global = GLOBAL_COMPACT_CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(GLOBAL_CACHE_CAPACITY)));
    let from_global = {
        let mut guard = global.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard.iter().position(|(k, _)| k == id) {
            if pos != 0 {
                let item = guard.remove(pos);
                guard.insert(0, item);
            }
            Some(Arc::clone(&guard[0].1))
        } else {
            None
        }
    };

    let compiled = match from_global {
        Some(hit) => hit,
        None => {
            let built = Arc::new(compile_compact(verified.program()));
            let mut guard = global.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(pos) = guard.iter().position(|(k, _)| k == id) {
                Arc::clone(&guard[pos].1)
            } else {
                if guard.len() >= GLOBAL_CACHE_CAPACITY {
                    guard.pop();
                }
                guard.insert(0, (id.clone(), Arc::clone(&built)));
                built
            }
        }
    };

    // Promote into thread-local micro-cache.
    LOCAL_COMPACT_CACHE.with(|cell| {
        let mut entries = cell.borrow_mut();
        if entries.len() >= LOCAL_CACHE_CAPACITY {
            entries.pop();
        }
        entries.insert(0, (id.clone(), Arc::clone(&compiled)));
    });

    compiled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_op_is_exactly_eight_bytes() {
        assert_eq!(size_of::<CompactOp>(), 8);
    }
}
