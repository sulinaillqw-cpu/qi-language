#![allow(dead_code)]

//! Native AArch64 (ARM64) machine-code compiler for verified `lyi_bytecode` programs.
//!
//! Targets Apple Silicon (macOS arm64) and Linux/Unix AArch64 with zero external
//! dependencies, 64-byte cache-line function alignment, basic-block batched exact
//! instruction fuel metering, hardware overflow/div-zero/shift/float traps, O(1)
//! trap unwinding, periodic cooperative cancellation/deadline checks, and a
//! Host Call Trampoline so mixed functions calling non-JIT helpers stay native.

use std::collections::{HashMap, HashSet};

use lyi_bytecode::{BytecodeFunction, BytecodeProgram, FunctionId, Instruction, Type};
use lyi_diagnostics::Span;

use crate::memory::ExecutableBuffer;
use crate::x86_64::{
    align_up, compute_basic_blocks, compute_stack_depths, find_eligible_functions,
    find_pod_eligible_functions, map_to_dense, resolve_pod_schema_struct, resolve_pod_type,
    JitContext, JitPodType, PodEntryMeta, PodJitInputError, CANCEL_STRIDE, FAULT_ASSERT_FAILED,
    FAULT_CALL_DEPTH, FAULT_DIV_ZERO, FAULT_FLOAT_DIV_ZERO, FAULT_FLOAT_NON_FINITE,
    FAULT_FLOAT_OUT_OF_RANGE, FAULT_INT_OVERFLOW, FAULT_LIMIT_INSTRUCTIONS, FAULT_NONE,
    FAULT_SHIFT_RANGE, MAX_POD_STACK_ARENA_BYTES, OFF_CALL_DEPTH, OFF_ENTRY_RSP, OFF_FAULT_CODE,
    OFF_FAULT_FN, OFF_FAULT_OP_KIND, OFF_FAULT_PC, OFF_HOST_CALL_FN, OFF_INSTRUCTIONS,
    OFF_INTERRUPT_FN, OFF_MAX_CALL_DEPTH, OFF_MAX_INSTRUCTIONS, OFF_POD_IN_PTR, OFF_POD_OUT_PTR,
    OFF_RETURN_VALUE, OFF_TRAP_TARGET, OP_ADD, OP_DIV, OP_MUL, OP_NEG, OP_SHL, OP_SHR, OP_SUB,
};

/// A compiled native AArch64 module containing all JIT-eligible scalar and
/// `@repr(c)` / `@layout(c)` Frame functions in a single 64-byte-aligned W^X
/// executable memory region.
pub struct CompiledAArch64Module {
    buffer: ExecutableBuffer,
    entries: Box<[Option<usize>]>,
    pod_entries: Box<[Option<PodEntryMeta>]>,
    spans: HashMap<u32, Vec<Span>>,
    return_types: Box<[Option<Type>]>,
    param_types: Box<[Option<Vec<Type>>]>,
}

impl CompiledAArch64Module {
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

    #[cfg(all(target_arch = "aarch64", unix))]
    #[inline]
    pub fn invoke(&self, id: FunctionId, ctx: &mut JitContext, args: &[i64]) -> u64 {
        let offset = self.entries[id.raw() as usize].expect("verified AArch64 JIT entry");
        // SAFETY: `offset` points to a valid AAPCS64 trampoline inside W^X RX buffer.
        unsafe {
            let entry_ptr = self.buffer.as_ptr().add(offset);
            let func: extern "C" fn(*mut JitContext, *const i64) -> u64 =
                std::mem::transmute(entry_ptr);
            func(ctx as *mut JitContext, args.as_ptr())
        }
    }

    #[cfg(all(target_arch = "aarch64", unix))]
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
            .expect("verified AArch64 POD JIT entry");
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
        // SAFETY: `meta.entry_offset` points to a verified AAPCS64 POD trampoline inside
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

    #[cfg(not(all(target_arch = "aarch64", unix)))]
    pub fn invoke(&self, _id: FunctionId, _ctx: &mut JitContext, _args: &[i64]) -> u64 {
        crate::x86_64::FAULT_CANCELLED
    }

    #[cfg(not(all(target_arch = "aarch64", unix)))]
    pub fn invoke_pod(
        &self,
        _id: FunctionId,
        _ctx: &mut JitContext,
        _in_bytes: &[u8],
        _out_buf: &mut [u8],
    ) -> Result<(u64, usize, usize), PodJitInputError> {
        Ok((crate::x86_64::FAULT_CANCELLED, 0, 0))
    }
}

// ---------- Low-level AArch64 Assembler ----------

const X0: u32 = 0;
const X1: u32 = 1;
const X2: u32 = 2;
const X3: u32 = 3;
const X9: u32 = 9;
const X10: u32 = 10;
const X11: u32 = 11;
const X12: u32 = 12;
const X13: u32 = 13;
const X14: u32 = 14;
const X15: u32 = 15;
const X19: u32 = 19; // pinned: *mut JitContext
const X20: u32 = 20; // pinned: instructions
const X21: u32 = 21; // pinned: max_instructions
const X22: u32 = 22; // pinned: call_depth
const X23: u32 = 23; // pinned: cancel_counter
const X24: u32 = 24; // saved args_ptr in trampoline
const X29: u32 = 29; // FP
const X30: u32 = 30; // LR
const SP: u32 = 31;
const XZR: u32 = 31;

// AArch64 condition codes
const COND_EQ: u32 = 0x0;
const COND_NE: u32 = 0x1;
const COND_HS: u32 = 0x2; // unsigned >=
const COND_MI: u32 = 0x4; // float < (N==1)
const COND_VS: u32 = 0x6; // overflow / unordered
const COND_HI: u32 = 0x8; // unsigned >
const COND_LS: u32 = 0x9; // float <= (C==0 || Z==1)
const COND_GE: u32 = 0xA; // signed >=
const COND_LT: u32 = 0xB; // signed <
const COND_GT: u32 = 0xC; // signed >
const COND_LE: u32 = 0xD; // signed <=

struct ArmAsm {
    words: Vec<u32>,
}

impl ArmAsm {
    fn new() -> Self {
        Self {
            words: Vec::with_capacity(1024),
        }
    }

    #[inline]
    fn word_pos(&self) -> usize {
        self.words.len()
    }

    #[inline]
    fn byte_pos(&self) -> usize {
        self.words.len() * 4
    }

    #[inline]
    fn emit(&mut self, insn: u32) {
        self.words.push(insn);
    }

    fn align64(&mut self) {
        while (self.words.len() * 4) & 63 != 0 {
            self.emit(0xD503_201F); // nop
        }
    }

    fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.words.len() * 4);
        for &w in &self.words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    }

    // `mov xd, xn` (when neither is SP): `orr xd, xzr, xn`
    fn mov_rr(&mut self, rd: u32, rm: u32) {
        if rd == SP || rm == SP {
            // `add rd, rm, #0` (handles SP!)
            self.emit(0x9100_0000 | ((rm & 31) << 5) | (rd & 31));
        } else {
            self.emit(0xAA00_03E0 | ((rm & 31) << 16) | (rd & 31));
        }
    }

    // `movz / movk` 64-bit immediate loader
    fn mov_ri64(&mut self, rd: u32, val: u64) {
        if val == 0 {
            self.emit(0xD280_0000 | (rd & 31)); // movz rd, #0
            return;
        }
        if val == u64::MAX {
            self.emit(0x9280_0000 | (rd & 31)); // movn rd, #0
            return;
        }
        let mut emitted = false;
        for shift in 0..4u32 {
            let chunk = ((val >> (shift * 16)) & 0xFFFF) as u32;
            if chunk != 0 {
                if !emitted {
                    self.emit(0xD280_0000 | (shift << 21) | (chunk << 5) | (rd & 31));
                    emitted = true;
                } else {
                    self.emit(0xF280_0000 | (shift << 21) | (chunk << 5) | (rd & 31));
                }
            }
        }
        if !emitted {
            self.emit(0xD280_0000 | (rd & 31));
        }
    }

    // `add rd, rn, #imm12` (supports SP; loops or temp if > 4095)
    fn add_imm(&mut self, rd: u32, rn: u32, imm: u64) {
        if imm == 0 {
            if rd != rn {
                self.mov_rr(rd, rn);
            }
            return;
        }
        if imm <= 4095 {
            self.emit(0x9100_0000 | ((imm as u32) << 10) | ((rn & 31) << 5) | (rd & 31));
        } else if (imm & 0xFFF) == 0 && (imm >> 12) <= 4095 {
            let hi = (imm >> 12) as u32;
            self.emit(0x9140_0000 | (hi << 10) | ((rn & 31) << 5) | (rd & 31));
        } else {
            self.mov_ri64(X15, imm);
            if rd == SP || rn == SP {
                // `add rd, rn, x15, uxtx #0`
                self.emit(0x8B20_6000 | (X15 << 16) | ((rn & 31) << 5) | (rd & 31));
            } else {
                self.emit(0x8B00_0000 | (X15 << 16) | ((rn & 31) << 5) | (rd & 31));
            }
        }
    }

    fn sub_imm(&mut self, rd: u32, rn: u32, imm: u64) {
        if imm == 0 {
            if rd != rn {
                self.mov_rr(rd, rn);
            }
            return;
        }
        if imm <= 4095 {
            self.emit(0xD100_0000 | ((imm as u32) << 10) | ((rn & 31) << 5) | (rd & 31));
        } else if (imm & 0xFFF) == 0 && (imm >> 12) <= 4095 {
            let hi = (imm >> 12) as u32;
            self.emit(0xD140_0000 | (hi << 10) | ((rn & 31) << 5) | (rd & 31));
        } else {
            self.mov_ri64(X15, imm);
            if rd == SP || rn == SP {
                self.emit(0xCB20_6000 | (X15 << 16) | ((rn & 31) << 5) | (rd & 31));
            } else {
                self.emit(0xCB00_0000 | (X15 << 16) | ((rn & 31) << 5) | (rd & 31));
            }
        }
    }

    // `stp rt1, rt2, [sp, #-16]!`
    fn stp_pre(&mut self, rt1: u32, rt2: u32, base: u32, imm7_signed_bytes: i32) {
        let imm7 = ((imm7_signed_bytes / 8) as u32) & 0x7F;
        self.emit(0xA980_0000 | (imm7 << 15) | ((rt2 & 31) << 10) | ((base & 31) << 5) | (rt1 & 31));
    }

    // `ldp rt1, rt2, [sp], #16`
    fn ldp_post(&mut self, rt1: u32, rt2: u32, base: u32, imm7_signed_bytes: i32) {
        let imm7 = ((imm7_signed_bytes / 8) as u32) & 0x7F;
        self.emit(0xA8C0_0000 | (imm7 << 15) | ((rt2 & 31) << 10) | ((base & 31) << 5) | (rt1 & 31));
    }

    // Unsigned-offset 64-bit load: `ldr rt, [base, #uoff]` (uoff multiple of 8, <= 32760)
    fn ldr_uoff(&mut self, rt: u32, base: u32, uoff: u32) {
        debug_assert!(uoff % 8 == 0);
        let imm12 = uoff / 8;
        if imm12 <= 4095 {
            self.emit(0xF940_0000 | (imm12 << 10) | ((base & 31) << 5) | (rt & 31));
        } else {
            self.add_imm(X15, base, uoff as u64);
            self.emit(0xF940_0000 | (X15 << 5) | (rt & 31));
        }
    }

    fn str_uoff(&mut self, rt: u32, base: u32, uoff: u32) {
        debug_assert!(uoff % 8 == 0);
        let imm12 = uoff / 8;
        if imm12 <= 4095 {
            self.emit(0xF900_0000 | (imm12 << 10) | ((base & 31) << 5) | (rt & 31));
        } else {
            self.add_imm(X15, base, uoff as u64);
            self.emit(0xF900_0000 | (X15 << 5) | (rt & 31));
        }
    }

    // General unsigned-offset 64-bit load/store (handles non-8B-aligned offsets safely).
    fn ldr_mem64(&mut self, rt: u32, base: u32, uoff: u32) {
        if uoff % 8 == 0 && (uoff / 8) <= 4095 {
            self.ldr_uoff(rt, base, uoff);
        } else if uoff <= 255 {
            self.emit(0xF840_0000 | ((uoff & 0x1FF) << 12) | ((base & 31) << 5) | (rt & 31));
        } else {
            self.add_imm(X15, base, uoff as u64);
            self.emit(0xF940_0000 | (X15 << 5) | (rt & 31));
        }
    }

    fn str_mem64(&mut self, rt: u32, base: u32, uoff: u32) {
        if uoff % 8 == 0 && (uoff / 8) <= 4095 {
            self.str_uoff(rt, base, uoff);
        } else if uoff <= 255 {
            self.emit(0xF800_0000 | ((uoff & 0x1FF) << 12) | ((base & 31) << 5) | (rt & 31));
        } else {
            self.add_imm(X15, base, uoff as u64);
            self.emit(0xF900_0000 | (X15 << 5) | (rt & 31));
        }
    }

    // Unsigned-offset zero-extending 8-bit load: `ldrb wt, [base, #uoff]` (zeroes upper 56 bits of xt).
    fn ldrb_uoff(&mut self, rt: u32, base: u32, uoff: u32) {
        if uoff <= 4095 {
            self.emit(0x3940_0000 | (uoff << 10) | ((base & 31) << 5) | (rt & 31));
        } else {
            self.add_imm(X15, base, uoff as u64);
            self.emit(0x3940_0000 | (X15 << 5) | (rt & 31));
        }
    }

    // Unsigned-offset 8-bit store: `strb wt, [base, #uoff]`.
    fn strb_uoff(&mut self, rt: u32, base: u32, uoff: u32) {
        if uoff <= 4095 {
            self.emit(0x3900_0000 | (uoff << 10) | ((base & 31) << 5) | (rt & 31));
        } else {
            self.add_imm(X15, base, uoff as u64);
            self.emit(0x3900_0000 | (X15 << 5) | (rt & 31));
        }
    }

    fn lea_fp(&mut self, rd: u32, disp: i32) {
        if disp < 0 {
            self.sub_imm(rd, X29, (-disp) as u64);
        } else {
            self.add_imm(rd, X29, disp as u64);
        }
    }

    /// Copies `bytes` from `[src_reg + src_off]` to `[dst_reg + dst_off]`.
    /// Clobbers `X14` and `X15` only.
    fn emit_memcpy_const(
        &mut self,
        dst_reg: u32,
        dst_off: u32,
        src_reg: u32,
        src_off: u32,
        bytes: usize,
    ) {
        let mut off = 0usize;
        while off + 8 <= bytes {
            self.ldr_mem64(X14, src_reg, src_off + off as u32);
            self.str_mem64(X14, dst_reg, dst_off + off as u32);
            off += 8;
        }
        while off < bytes {
            self.ldrb_uoff(X14, src_reg, src_off + off as u32);
            self.strb_uoff(X14, dst_reg, dst_off + off as u32);
            off += 1;
        }
    }

    /// Zero-fills `bytes` at `[dst_reg + dst_off]`. Clobbers `X15` only.
    fn emit_memzero_const(&mut self, dst_reg: u32, dst_off: u32, bytes: usize) {
        let mut off = 0usize;
        while off + 8 <= bytes {
            self.str_mem64(XZR, dst_reg, dst_off + off as u32);
            off += 8;
        }
        while off < bytes {
            self.strb_uoff(XZR, dst_reg, dst_off + off as u32);
            off += 1;
        }
    }

    // Signed offset from X29 (FP): uses `ldur`/`stur` for -256..=255 or computes into X15!
    fn load_fp(&mut self, rt: u32, disp: i32) {
        if (-256..=255).contains(&disp) {
            let imm9 = (disp as u32) & 0x1FF;
            self.emit(0xF840_0000 | (imm9 << 12) | (X29 << 5) | (rt & 31));
        } else if disp > 0 && disp % 8 == 0 {
            self.ldr_uoff(rt, X29, disp as u32);
        } else if disp < 0 {
            self.sub_imm(X15, X29, (-disp) as u64);
            self.emit(0xF940_0000 | (X15 << 5) | (rt & 31));
        } else {
            self.add_imm(X15, X29, disp as u64);
            self.emit(0xF940_0000 | (X15 << 5) | (rt & 31));
        }
    }

    fn store_fp(&mut self, disp: i32, rt: u32) {
        if (-256..=255).contains(&disp) {
            let imm9 = (disp as u32) & 0x1FF;
            self.emit(0xF800_0000 | (imm9 << 12) | (X29 << 5) | (rt & 31));
        } else if disp > 0 && disp % 8 == 0 {
            self.str_uoff(rt, X29, disp as u32);
        } else if disp < 0 {
            self.sub_imm(X15, X29, (-disp) as u64);
            self.emit(0xF900_0000 | (X15 << 5) | (rt & 31));
        } else {
            self.add_imm(X15, X29, disp as u64);
            self.emit(0xF900_0000 | (X15 << 5) | (rt & 31));
        }
    }

    fn load_ctx(&mut self, rt: u32, off: i32) {
        self.ldr_uoff(rt, X19, off as u32);
    }

    fn store_ctx(&mut self, off: i32, rt: u32) {
        self.str_uoff(rt, X19, off as u32);
    }

    fn store_ctx_imm(&mut self, off: i32, val: u64) {
        self.mov_ri64(X14, val);
        self.store_ctx(off, X14);
    }

    // Arithmetic / bitwise / compare
    fn add_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x8B00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn adds_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xAB00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn sub_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xCB00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn subs_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xEB00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn cmp_rr(&mut self, rn: u32, rm: u32) {
        self.subs_rr(XZR, rn, rm);
    }
    fn cmp_imm(&mut self, rn: u32, imm12: u32) {
        self.emit(0xF100_0000 | ((imm12 & 0xFFF) << 10) | ((rn & 31) << 5) | XZR);
    }
    fn mul_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        // `madd rd, rn, rm, xzr`
        self.emit(0x9B00_7C00 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn smulh_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9B40_7C00 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn asr_imm(&mut self, rd: u32, rn: u32, shift: u32) {
        // `sbfm rd, rn, #shift, #63`
        self.emit(0x9340_FC00 | ((shift & 63) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn sdiv_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9AC0_0C00 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn and_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x8A00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn orr_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xAA00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn eor_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0xCA00_0000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn lslv_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9AC0_2000 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn asrv_rr(&mut self, rd: u32, rn: u32, rm: u32) {
        self.emit(0x9AC0_2800 | ((rm & 31) << 16) | ((rn & 31) << 5) | (rd & 31));
    }
    fn cset(&mut self, rd: u32, cond: u32) {
        // `csinc rd, xzr, xzr, invert(cond)`
        let inv = cond ^ 1;
        self.emit(0x9A9F_07E0 | ((inv & 15) << 12) | (rd & 31));
    }

    // Floating point (double-precision `d0`, `d1`)
    fn fmov_to_d(&mut self, dd: u32, xn: u32) {
        self.emit(0x9E67_0000 | ((xn & 31) << 5) | (dd & 31));
    }
    fn fmov_from_d(&mut self, xd: u32, dn: u32) {
        self.emit(0x9E66_0000 | ((dn & 31) << 5) | (xd & 31));
    }
    fn fadd_d(&mut self, dd: u32, dn: u32, dm: u32) {
        self.emit(0x1E60_2800 | ((dm & 31) << 16) | ((dn & 31) << 5) | (dd & 31));
    }
    fn fsub_d(&mut self, dd: u32, dn: u32, dm: u32) {
        self.emit(0x1E60_3800 | ((dm & 31) << 16) | ((dn & 31) << 5) | (dd & 31));
    }
    fn fmul_d(&mut self, dd: u32, dn: u32, dm: u32) {
        self.emit(0x1E60_0800 | ((dm & 31) << 16) | ((dn & 31) << 5) | (dd & 31));
    }
    fn fdiv_d(&mut self, dd: u32, dn: u32, dm: u32) {
        self.emit(0x1E60_1800 | ((dm & 31) << 16) | ((dn & 31) << 5) | (dd & 31));
    }
    fn fneg_d(&mut self, dd: u32, dn: u32) {
        self.emit(0x1E61_4000 | ((dn & 31) << 5) | (dd & 31));
    }
    fn fcmp_d(&mut self, dn: u32, dm: u32) {
        self.emit(0x1E60_2000 | ((dm & 31) << 16) | ((dn & 31) << 5));
    }
    fn scvtf_d_x(&mut self, dd: u32, xn: u32) {
        self.emit(0x9E62_0000 | ((xn & 31) << 5) | (dd & 31));
    }
    fn fcvtzs_x_d(&mut self, xd: u32, dn: u32) {
        self.emit(0x9E78_0000 | ((dn & 31) << 5) | (xd & 31));
    }

    // Branches & calls (returns word index to patch)
    fn b_placeholder(&mut self) -> usize {
        let p = self.word_pos();
        self.emit(0x1400_0000);
        p
    }
    fn bl_placeholder(&mut self) -> usize {
        let p = self.word_pos();
        self.emit(0x9400_0000);
        p
    }
    fn b_cond_placeholder(&mut self, cond: u32) -> usize {
        let p = self.word_pos();
        self.emit(0x5400_0000 | (cond & 15));
        p
    }
    fn cbz_placeholder(&mut self, rt: u32) -> usize {
        let p = self.word_pos();
        self.emit(0xB400_0000 | (rt & 31));
        p
    }
    fn cbnz_placeholder(&mut self, rt: u32) -> usize {
        let p = self.word_pos();
        self.emit(0xB500_0000 | (rt & 31));
        p
    }
    fn adr_placeholder(&mut self, rd: u32) -> usize {
        let p = self.word_pos();
        self.emit(0x1000_0000 | (rd & 31));
        p
    }
    fn br(&mut self, rn: u32) {
        self.emit(0xD61F_0000 | ((rn & 31) << 5));
    }
    fn blr(&mut self, rn: u32) {
        self.emit(0xD63F_0000 | ((rn & 31) << 5));
    }
    fn ret(&mut self) {
        self.emit(0xD65F_03C0);
    }

    fn patch_b26(&mut self, patch_word: usize, target_word: usize) -> Result<(), &'static str> {
        let diff = (target_word as isize) - (patch_word as isize);
        if !(-(1 << 25)..(1 << 25)).contains(&diff) {
            return Err("AArch64 b/bl target out of range");
        }
        let imm26 = (diff as u32) & 0x03FF_FFFF;
        self.words[patch_word] = (self.words[patch_word] & 0xFC00_0000) | imm26;
        Ok(())
    }

    fn patch_b19(&mut self, patch_word: usize, target_word: usize) -> Result<(), &'static str> {
        let diff = (target_word as isize) - (patch_word as isize);
        if !(-(1 << 18)..(1 << 18)).contains(&diff) {
            return Err("AArch64 conditional branch target out of range");
        }
        let imm19 = (diff as u32) & 0x7_FFFF;
        self.words[patch_word] = (self.words[patch_word] & 0xFF00_001F) | (imm19 << 5);
        Ok(())
    }

    fn patch_adr(&mut self, patch_word: usize, target_word: usize) -> Result<(), &'static str> {
        let byte_diff = ((target_word as isize) - (patch_word as isize)) * 4;
        if !(-(1 << 20)..(1 << 20)).contains(&byte_diff) {
            return Err("AArch64 adr target out of range");
        }
        let imm = (byte_diff as u32) & 0x1F_FFFF;
        let immlo = imm & 0x3;
        let immhi = (imm >> 2) & 0x7_FFFF;
        self.words[patch_word] = (self.words[patch_word] & 0x9F00_001F) | (immlo << 29) | (immhi << 5);
        Ok(())
    }
}

struct ColdTrap {
    patch_word: usize,
    is_b26: bool,
    fault_code: u64,
    fault_pc: usize,
    fault_fn: u32,
    op_kind: u64,
    bb_rewind: Option<i32>,
    is_limit_trap: bool,
    bb_start_pc: usize,
}

struct ColdInterrupt {
    patch_word: usize,
    resume_word: usize,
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

/// Emits pure AArch64 machine code bytes for an explicit eligible function set
/// without mapping executable memory.
#[allow(clippy::type_complexity)]
pub(crate) fn emit_aarch64_bytes_for_set(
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

    let mut asm = ArmAsm::new();
    let mut fn_body_words: HashMap<u32, usize> = HashMap::new();
    let mut pending_calls: Vec<(usize, u32)> = Vec::new();
    let mut spans: HashMap<u32, Vec<Span>> = HashMap::new();
    let mut return_types: HashMap<u32, Type> = HashMap::new();
    let mut param_types: HashMap<u32, Vec<Type>> = HashMap::new();

    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !eligible.contains(&fid) {
            continue;
        }
        let sig = &sigs[idx];
        asm.align64();
        fn_body_words.insert(fid, asm.word_pos());
        spans.insert(fid, f.instructions.iter().map(Instruction::span).collect());
        return_types.insert(fid, sig.return_type.clone());
        param_types.insert(fid, sig.parameter_types.clone());

        compile_function(program, eligible, fid, f, &mut asm, &mut pending_calls)?;
    }

    let mut entries: HashMap<u32, usize> = HashMap::new();
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !eligible.contains(&fid) {
            continue;
        }
        asm.align64();
        entries.insert(fid, asm.byte_pos());
        emit_trampoline(&mut asm, f.arity, fid, &mut pending_calls)?;
    }

    for (patch_word, target_fid) in pending_calls {
        let target_word = *fn_body_words
            .get(&target_fid)
            .ok_or("missing AArch64 JIT call target")?;
        asm.patch_b26(patch_word, target_word)?;
    }

    Ok(Some((asm.to_bytes(), entries, spans, return_types, param_types)))
}

/// Emits pure AArch64 machine code bytes without mapping executable memory
/// (also testable on x86-64 hosts to verify encoding & layout cleanly).
#[allow(clippy::type_complexity)]
pub fn emit_aarch64_bytes(
    program: &BytecodeProgram,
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
    let eligible = find_eligible_functions(program);
    emit_aarch64_bytes_for_set(program, &eligible)
}

/// Emits pure AArch64 machine code bytes for both scalar and unboxed `@repr(c)` /
/// `@layout(c)` Frame functions without mapping executable memory (directly testable
/// on x86-64 hosts to verify instruction encoding, alignment, and POD layout metadata).
#[allow(clippy::type_complexity)]
pub(crate) fn emit_aarch64_module_bytes(
    program: &BytecodeProgram,
) -> Result<
    Option<(
        Vec<u8>,
        HashMap<u32, usize>,
        HashMap<u32, PodEntryMeta>,
        HashMap<u32, Vec<Span>>,
        HashMap<u32, Type>,
        HashMap<u32, Vec<Type>>,
    )>,
    &'static str,
> {
    let scalar_eligible = find_eligible_functions(program);
    let pod_eligible = find_pod_eligible_functions(program, &scalar_eligible);
    if scalar_eligible.is_empty() && pod_eligible.is_empty() {
        return Ok(None);
    }
    let sigs = program.signatures().ok_or("missing function signatures")?;
    let schema = program.schema();

    let mut all_eligible: HashSet<u32> = scalar_eligible.clone();
    all_eligible.extend(pod_eligible.iter().copied());

    let mut asm = ArmAsm::new();
    let mut fn_body_words: HashMap<u32, usize> = HashMap::new();
    let mut pending_calls: Vec<(usize, u32)> = Vec::new();
    let mut spans: HashMap<u32, Vec<Span>> = HashMap::new();
    let mut return_types: HashMap<u32, Type> = HashMap::new();
    let mut param_types: HashMap<u32, Vec<Type>> = HashMap::new();
    let mut compiled_bodies: HashSet<u32> = HashSet::new();

    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        let is_scalar = scalar_eligible.contains(&fid);
        let is_pod = pod_eligible.contains(&fid);
        if !is_scalar && !is_pod {
            continue;
        }
        let sig = &sigs[idx];
        let snap_words = asm.words.len();
        let snap_calls = pending_calls.len();
        asm.align64();
        let fn_start = asm.word_pos();
        match compile_function(program, &all_eligible, fid, f, &mut asm, &mut pending_calls) {
            Ok(()) => {
                fn_body_words.insert(fid, fn_start);
                spans.insert(fid, f.instructions.iter().map(Instruction::span).collect());
                return_types.insert(fid, sig.return_type.clone());
                param_types.insert(fid, sig.parameter_types.clone());
                compiled_bodies.insert(fid);
            }
            Err(err) => {
                if is_scalar {
                    return Err(err);
                }
                asm.words.truncate(snap_words);
                pending_calls.truncate(snap_calls);
            }
        }
    }

    if compiled_bodies.is_empty() {
        return Ok(None);
    }

    let mut entries: HashMap<u32, usize> = HashMap::new();
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !scalar_eligible.contains(&fid) || !compiled_bodies.contains(&fid) {
            continue;
        }
        asm.align64();
        entries.insert(fid, asm.byte_pos());
        emit_trampoline(&mut asm, f.arity, fid, &mut pending_calls)?;
    }

    let mut pod_entries: HashMap<u32, PodEntryMeta> = HashMap::new();
    for (idx, _f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if !pod_eligible.contains(&fid) || !compiled_bodies.contains(&fid) {
            continue;
        }
        let sig = &sigs[idx];
        let mut param_layouts: Vec<(usize, JitPodType)> =
            Vec::with_capacity(sig.parameter_types.len());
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
        let entry_offset = asm.byte_pos();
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

    for (patch_word, target_fid) in pending_calls {
        let target_word = *fn_body_words
            .get(&target_fid)
            .ok_or("missing AArch64 JIT call target")?;
        asm.patch_b26(patch_word, target_word)?;
    }

    Ok(Some((
        asm.to_bytes(),
        entries,
        pod_entries,
        spans,
        return_types,
        param_types,
    )))
}

/// Compiles all JIT-eligible scalar and `@repr(c)` / `@layout(c)` Frame functions
/// in `program` into an AArch64 W^X executable buffer.
pub fn compile_program(
    program: &BytecodeProgram,
) -> Result<Option<CompiledAArch64Module>, &'static str> {
    let Some((bytes, entries, pod_entries, spans, return_types, param_types)) =
        emit_aarch64_module_bytes(program)?
    else {
        return Ok(None);
    };
    let num_fns = program.functions.len();
    let buffer = ExecutableBuffer::from_code(&bytes)?;
    Ok(Some(CompiledAArch64Module {
        buffer,
        entries: map_to_dense(entries, num_fns),
        pod_entries: map_to_dense(pod_entries, num_fns),
        spans,
        return_types: map_to_dense(return_types, num_fns),
        param_types: map_to_dense(param_types, num_fns),
    }))
}

fn emit_pod_trampoline(
    asm: &mut ArmAsm,
    params: &[(usize, JitPodType)],
    ret_layout: &JitPodType,
    target_fid: u32,
    pending_calls: &mut Vec<(usize, u32)>,
) -> Result<(), &'static str> {
    // Save callee-saved registers (8 regs = 64 bytes, keeps SP 16-byte aligned).
    asm.stp_pre(X29, X30, SP, -16);
    asm.stp_pre(X19, X20, SP, -16);
    asm.stp_pre(X21, X22, SP, -16);
    asm.stp_pre(X23, X24, SP, -16);

    // AAPCS64 args: x0 = ctx, x1 = in_ptr, x2 = out_ptr
    asm.mov_rr(X19, X0);
    asm.mov_rr(X24, X1);
    asm.store_ctx(OFF_POD_IN_PTR, X1);
    asm.store_ctx(OFF_POD_OUT_PTR, X2);

    // Save entry_rsp and trap_target
    asm.mov_rr(X9, SP);
    asm.store_ctx(OFF_ENTRY_RSP, X9);
    let trap_adr = asm.adr_placeholder(X9);
    asm.store_ctx(OFF_TRAP_TARGET, X9);

    // Load pinned VM state
    asm.load_ctx(X20, OFF_INSTRUCTIONS);
    asm.load_ctx(X21, OFF_MAX_INSTRUCTIONS);
    asm.load_ctx(X22, OFF_CALL_DEPTH);
    asm.mov_ri64(X23, CANCEL_STRIDE as u64);

    let argc = params.len();
    let arg_bytes = (((argc * 8) + 15) & !15) as u64;
    if arg_bytes > 0 {
        asm.sub_imm(SP, SP, arg_bytes);
        for (i, (off, pl)) in params.iter().enumerate() {
            match pl {
                JitPodType::Unit => asm.mov_ri64(X9, 0),
                JitPodType::Int | JitPodType::Float => asm.ldr_mem64(X9, X24, *off as u32),
                JitPodType::Bool => asm.ldrb_uoff(X9, X24, *off as u32),
                JitPodType::Struct { .. } => asm.add_imm(X9, X24, *off as u64),
            }
            asm.str_uoff(X9, SP, (i * 8) as u32);
        }
    }

    let call_p = asm.bl_placeholder();
    pending_calls.push((call_p, target_fid));

    if arg_bytes > 0 {
        asm.add_imm(SP, SP, arg_bytes);
    }

    // Materialize return value into caller's `out_ptr` (structs already materialized on ReturnValue!).
    match ret_layout {
        JitPodType::Unit => {}
        JitPodType::Int | JitPodType::Float => {
            asm.load_ctx(X11, OFF_POD_OUT_PTR);
            asm.str_mem64(X0, X11, 0);
        }
        JitPodType::Bool => {
            asm.load_ctx(X11, OFF_POD_OUT_PTR);
            asm.strb_uoff(X0, X11, 0);
        }
        JitPodType::Struct { size, .. } => {
            if *size > 0 {
                asm.load_ctx(X11, OFF_POD_OUT_PTR);
                asm.cmp_rr(X0, X11);
                let skip = asm.b_cond_placeholder(COND_EQ);
                asm.emit_memcpy_const(X11, 0, X0, 0, *size);
                let after = asm.word_pos();
                asm.patch_b19(skip, after)?;
            }
        }
    }

    asm.store_ctx(OFF_INSTRUCTIONS, X20);
    asm.mov_ri64(X0, FAULT_NONE);
    let epi_jmp = asm.b_placeholder();

    let trap_exit = asm.word_pos();
    asm.patch_adr(trap_adr, trap_exit)?;
    asm.store_ctx(OFF_INSTRUCTIONS, X20);
    asm.load_ctx(X9, OFF_ENTRY_RSP);
    asm.mov_rr(SP, X9);
    asm.load_ctx(X0, OFF_FAULT_CODE);

    let epi_pos = asm.word_pos();
    asm.patch_b26(epi_jmp, epi_pos)?;

    asm.ldp_post(X23, X24, SP, 16);
    asm.ldp_post(X21, X22, SP, 16);
    asm.ldp_post(X19, X20, SP, 16);
    asm.ldp_post(X29, X30, SP, 16);
    asm.ret();
    Ok(())
}

fn emit_trampoline(
    asm: &mut ArmAsm,
    argc: usize,
    target_fid: u32,
    pending_calls: &mut Vec<(usize, u32)>,
) -> Result<(), &'static str> {
    // Save callee-saved registers (8 regs = 64 bytes, keeps sp 16-byte aligned!)
    asm.stp_pre(X29, X30, SP, -16);
    asm.stp_pre(X19, X20, SP, -16);
    asm.stp_pre(X21, X22, SP, -16);
    asm.stp_pre(X23, X24, SP, -16);

    // AAPCS64 args: x0 = ctx, x1 = args_ptr
    asm.mov_rr(X19, X0);
    asm.mov_rr(X24, X1);

    // Save entry_rsp and trap_target
    asm.mov_rr(X9, SP);
    asm.store_ctx(OFF_ENTRY_RSP, X9);
    let trap_adr = asm.adr_placeholder(X9);
    asm.store_ctx(OFF_TRAP_TARGET, X9);

    // Load pinned VM state
    asm.load_ctx(X20, OFF_INSTRUCTIONS);
    asm.load_ctx(X21, OFF_MAX_INSTRUCTIONS);
    asm.load_ctx(X22, OFF_CALL_DEPTH);
    asm.mov_ri64(X23, CANCEL_STRIDE as u64);

    // Reserve 16-byte-aligned outgoing argument area: param[i] at [sp + i*8]
    // After callee `stp x29, x30, [sp, #-16]!; mov x29, sp`, param[i] is at [x29 + 16 + i*8]!
    let arg_bytes = (((argc * 8) + 15) & !15) as u64;
    if arg_bytes > 0 {
        asm.sub_imm(SP, SP, arg_bytes);
        for i in 0..argc {
            asm.ldr_uoff(X9, X24, (i * 8) as u32);
            asm.str_uoff(X9, SP, (i * 8) as u32);
        }
    }

    let call_p = asm.bl_placeholder();
    pending_calls.push((call_p, target_fid));

    if arg_bytes > 0 {
        asm.add_imm(SP, SP, arg_bytes);
    }

    // Normal return: store instructions & return value, return FAULT_NONE (0)
    asm.store_ctx(OFF_INSTRUCTIONS, X20);
    asm.store_ctx(OFF_RETURN_VALUE, X0);
    asm.mov_ri64(X0, FAULT_NONE);
    let epi_jmp = asm.b_placeholder();

    // Trap exit label
    let trap_exit = asm.word_pos();
    asm.patch_adr(trap_adr, trap_exit)?;
    asm.store_ctx(OFF_INSTRUCTIONS, X20);
    asm.load_ctx(X9, OFF_ENTRY_RSP);
    asm.mov_rr(SP, X9);
    asm.load_ctx(X0, OFF_FAULT_CODE);

    let epi_pos = asm.word_pos();
    asm.patch_b26(epi_jmp, epi_pos)?;

    asm.ldp_post(X23, X24, SP, 16);
    asm.ldp_post(X21, X22, SP, 16);
    asm.ldp_post(X19, X20, SP, 16);
    asm.ldp_post(X29, X30, SP, 16);
    asm.ret();
    Ok(())
}

fn compile_function(
    program: &BytecodeProgram,
    eligible: &HashSet<u32>,
    fid: u32,
    f: &BytecodeFunction,
    asm: &mut ArmAsm,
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
    let ret_pod_struct_size = match resolve_pod_type(schema, &sig.return_type, 0) {
        Some(JitPodType::Struct { size, .. }) if size > 0 => Some(size),
        _ => None,
    };

    let total_slots = num_locals + max_stack;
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
    let mut construct_direct_local: Vec<Option<(i32, usize)>> = vec![None; n];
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
        return Err("AArch64 POD stack arena exceeds 64 KiB limit");
    }
    let frame_bytes = ((arena_bytes + 15) & !15) as u64;

    // Prologue: save fp/lr, set fp = sp, allocate 16-byte-aligned frame
    asm.stp_pre(X29, X30, SP, -16);
    asm.mov_rr(X29, SP);
    if frame_bytes > 0 {
        asm.sub_imm(SP, SP, frame_bytes);
    }

    let mut cold_traps: Vec<ColdTrap> = Vec::new();
    let mut cold_interrupts: Vec<ColdInterrupt> = Vec::new();

    // Call depth check: x22 += 1; cmp x22, [x19 + OFF_MAX_CALL_DEPTH]; b.hi trap_depth
    asm.add_imm(X22, X22, 1);
    asm.load_ctx(X9, OFF_MAX_CALL_DEPTH);
    asm.cmp_rr(X22, X9);
    let depth_trap = asm.b_cond_placeholder(COND_HI);
    cold_traps.push(ColdTrap {
        patch_word: depth_trap,
        is_b26: false,
        fault_code: FAULT_CALL_DEPTH,
        fault_pc: 0,
        fault_fn: fid,
        op_kind: 0,
        bb_rewind: None,
        is_limit_trap: false,
        bb_start_pc: 0,
    });

    // Periodic interrupt check on function entry
    asm.sub_imm(X23, X23, 1);
    let entry_int_p = asm.cbz_placeholder(X23);
    let entry_int_res = asm.word_pos();
    cold_interrupts.push(ColdInterrupt {
        patch_word: entry_int_p,
        resume_word: entry_int_res,
        fault_pc: 0,
        fault_fn: fid,
        bb_rewind: 0,
    });

    let mut pc_words: Vec<usize> = vec![0; n];
    let mut pending_jumps: Vec<(usize, usize, bool)> = Vec::new(); // (patch_word, target_pc, is_b26)
    let mut current_bb_start = 0usize;
    let mut current_bb_len = 0usize;

    let mut pc = 0usize;
    while pc < n {
        pc_words[pc] = asm.word_pos();

        if is_bb_start[pc] {
            current_bb_start = pc;
            current_bb_len = bb_lens[pc];
            let k = current_bb_len as u64;
            asm.add_imm(X9, X20, k);
            asm.cmp_rr(X9, X21);
            let lim_p = asm.b_cond_placeholder(COND_HI);
            cold_traps.push(ColdTrap {
                patch_word: lim_p,
                is_b26: false,
                fault_code: FAULT_LIMIT_INSTRUCTIONS,
                fault_pc: pc,
                fault_fn: fid,
                op_kind: 0,
                bb_rewind: None,
                is_limit_trap: true,
                bb_start_pc: pc,
            });
            asm.mov_rr(X20, X9);
        }

        let sp = stack_depths[pc];
        let executed_in_bb = (pc - current_bb_start) + 1;
        let rewind_on_fault = (current_bb_len - executed_in_bb) as i32;

        match &f.instructions[pc] {
            Instruction::ConstInt { value, .. } => {
                asm.mov_ri64(X9, *value as u64);
                asm.store_fp(slot_disp(num_locals, sp), X9);
            }
            Instruction::ConstBool { value, .. } => {
                asm.mov_ri64(X9, u64::from(*value));
                asm.store_fp(slot_disp(num_locals, sp), X9);
            }
            Instruction::ConstFloat { value, .. } => {
                asm.mov_ri64(X9, value.get().to_bits());
                asm.store_fp(slot_disp(num_locals, sp), X9);
            }
            Instruction::LoadParam { index, .. } => {
                asm.load_fp(X9, param_disp(*index));
                asm.store_fp(slot_disp(num_locals, sp), X9);
            }
            Instruction::LoadLocal { index, .. } => {
                asm.load_fp(X9, local_disp(*index));
                asm.store_fp(slot_disp(num_locals, sp), X9);
            }
            Instruction::StoreLocal { index, .. } => {
                if let Some((arena_disp, struct_size)) =
                    local_struct_arenas.get(*index).copied().flatten()
                {
                    asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                    asm.lea_fp(X11, arena_disp);
                    asm.emit_memcpy_const(X11, 0, X10, 0, struct_size);
                    asm.store_fp(local_disp(*index), X11);
                } else {
                    asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                    asm.store_fp(local_disp(*index), X9);
                }
            }
            Instruction::ReadField { ty, index, .. } => {
                let Some(JitPodType::Struct { fields, .. }) =
                    schema.and_then(|s| resolve_pod_schema_struct(s, ty, 0))
                else {
                    return Err("non-POD struct in ReadField");
                };
                let (field_off, field_ty) = fields.get(*index).ok_or("field index out of bounds")?;
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                match field_ty {
                    JitPodType::Unit => asm.mov_ri64(X9, 0),
                    JitPodType::Int | JitPodType::Float => {
                        asm.ldr_mem64(X9, X9, *field_off as u32)
                    }
                    JitPodType::Bool => asm.ldrb_uoff(X9, X9, *field_off as u32),
                    JitPodType::Struct { .. } => asm.add_imm(X9, X9, *field_off as u64),
                }
                asm.store_fp(slot_disp(num_locals, sp - 1), X9);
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
                    asm.lea_fp(X11, dst_arena_disp);
                    if has_padding {
                        asm.emit_memzero_const(X11, 0, size);
                    }
                } else if let Some((scratch_disp, scratch_size)) = construct_scratches[pc] {
                    asm.lea_fp(X11, scratch_disp);
                    if has_padding {
                        asm.emit_memzero_const(X11, 0, scratch_size);
                    }
                } else {
                    asm.load_ctx(X11, OFF_POD_OUT_PTR);
                }
                for (fidx, (field_off, field_ty)) in fields.iter().enumerate() {
                    let sdisp = slot_disp(num_locals, sp - k + fidx);
                    match field_ty {
                        JitPodType::Unit => {}
                        JitPodType::Int | JitPodType::Float => {
                            asm.load_fp(X9, sdisp);
                            asm.str_mem64(X9, X11, *field_off as u32);
                        }
                        JitPodType::Bool => {
                            asm.load_fp(X9, sdisp);
                            asm.strb_uoff(X9, X11, *field_off as u32);
                        }
                        JitPodType::Struct { size: sub_size, .. } => {
                            asm.load_fp(X10, sdisp);
                            asm.emit_memcpy_const(X11, *field_off as u32, X10, 0, *sub_size);
                        }
                    }
                }
                if let Some((_, dst_local)) = fused_local {
                    asm.store_fp(local_disp(dst_local), X11);
                    pc += 1;
                } else {
                    asm.store_fp(slot_disp(num_locals, sp - k), X11);
                }
            }
            Instruction::Pop { .. } => {}
            Instruction::IntAdd { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.adds_rr(X9, X9, X10);
                let ov = asm.b_cond_placeholder(COND_VS);
                cold_traps.push(ColdTrap {
                    patch_word: ov,
                    is_b26: false,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_ADD,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntSubtract { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.subs_rr(X9, X9, X10);
                let ov = asm.b_cond_placeholder(COND_VS);
                cold_traps.push(ColdTrap {
                    patch_word: ov,
                    is_b26: false,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_SUB,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntMultiply { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.mul_rr(X11, X9, X10);
                asm.smulh_rr(X12, X9, X10);
                asm.asr_imm(X13, X11, 63);
                asm.cmp_rr(X12, X13);
                let ov = asm.b_cond_placeholder(COND_NE);
                cold_traps.push(ColdTrap {
                    patch_word: ov,
                    is_b26: false,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_MUL,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_fp(slot_disp(num_locals, sp - 2), X11);
            }
            Instruction::IntDivide { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                let dz = asm.cbz_placeholder(X10);
                cold_traps.push(ColdTrap {
                    patch_word: dz,
                    is_b26: false,
                    fault_code: FAULT_DIV_ZERO,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_DIV,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                // Check i64::MIN / -1
                asm.mov_ri64(X11, u64::MAX); // -1
                asm.cmp_rr(X10, X11);
                let not_m1 = asm.b_cond_placeholder(COND_NE);
                asm.mov_ri64(X12, i64::MIN as u64);
                asm.cmp_rr(X9, X12);
                let ov = asm.b_cond_placeholder(COND_EQ);
                cold_traps.push(ColdTrap {
                    patch_word: ov,
                    is_b26: false,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_DIV,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                let ok_div = asm.word_pos();
                asm.patch_b19(not_m1, ok_div)?;
                asm.sdiv_rr(X9, X9, X10);
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntNeg { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                asm.subs_rr(X9, XZR, X9);
                let ov = asm.b_cond_placeholder(COND_VS);
                cold_traps.push(ColdTrap {
                    patch_word: ov,
                    is_b26: false,
                    fault_code: FAULT_INT_OVERFLOW,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: OP_NEG,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_fp(slot_disp(num_locals, sp - 1), X9);
            }
            Instruction::IntBitAnd { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.and_rr(X9, X9, X10);
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntBitOr { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.orr_rr(X9, X9, X10);
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntBitXor { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.eor_rr(X9, X9, X10);
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntShiftLeft { .. } | Instruction::IntShiftRight { .. } => {
                let is_shl = matches!(f.instructions[pc], Instruction::IntShiftLeft { .. });
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.cmp_imm(X10, 64);
                let bad = asm.b_cond_placeholder(COND_HS); // unsigned >= 64 catches negative & >= 64!
                cold_traps.push(ColdTrap {
                    patch_word: bad,
                    is_b26: false,
                    fault_code: FAULT_SHIFT_RANGE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: if is_shl { OP_SHL } else { OP_SHR },
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                if is_shl {
                    asm.lslv_rr(X9, X9, X10);
                } else {
                    asm.asrv_rr(X9, X9, X10);
                }
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntLess { .. }
            | Instruction::IntLessOrEqual { .. }
            | Instruction::IntGreater { .. }
            | Instruction::IntGreaterOrEqual { .. }
            | Instruction::IntEqual { .. }
            | Instruction::IntNotEqual { .. } => {
                let cond = match f.instructions[pc] {
                    Instruction::IntLess { .. } => COND_LT,
                    Instruction::IntLessOrEqual { .. } => COND_LE,
                    Instruction::IntGreater { .. } => COND_GT,
                    Instruction::IntGreaterOrEqual { .. } => COND_GE,
                    Instruction::IntEqual { .. } => COND_EQ,
                    _ => COND_NE,
                };
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.cmp_rr(X9, X10);
                asm.cset(X9, cond);
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::FloatAdd { .. }
            | Instruction::FloatSubtract { .. }
            | Instruction::FloatMultiply { .. }
            | Instruction::FloatDivide { .. } => {
                let is_div = matches!(f.instructions[pc], Instruction::FloatDivide { .. });
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                if is_div {
                    // Check +0.0 / -0.0: (bits & 0x7FFF_FFFF_FFFF_FFFF) == 0
                    asm.mov_ri64(X11, 0x7FFF_FFFF_FFFF_FFFF);
                    asm.and_rr(X12, X10, X11);
                    let dz = asm.cbz_placeholder(X12);
                    cold_traps.push(ColdTrap {
                        patch_word: dz,
                        is_b26: false,
                        fault_code: FAULT_FLOAT_DIV_ZERO,
                        fault_pc: pc,
                        fault_fn: fid,
                        op_kind: OP_DIV,
                        bb_rewind: Some(rewind_on_fault),
                        is_limit_trap: false,
                        bb_start_pc: current_bb_start,
                    });
                }
                asm.fmov_to_d(0, X9);
                asm.fmov_to_d(1, X10);
                match f.instructions[pc] {
                    Instruction::FloatAdd { .. } => asm.fadd_d(0, 0, 1),
                    Instruction::FloatSubtract { .. } => asm.fsub_d(0, 0, 1),
                    Instruction::FloatMultiply { .. } => asm.fmul_d(0, 0, 1),
                    _ => asm.fdiv_d(0, 0, 1),
                }
                asm.fmov_from_d(X9, 0);
                // Reject Inf / NaN: `(bits & exp_mask) == exp_mask`
                asm.mov_ri64(X11, 0x7FF0_0000_0000_0000);
                asm.and_rr(X12, X9, X11);
                asm.cmp_rr(X12, X11);
                let nf = asm.b_cond_placeholder(COND_EQ);
                cold_traps.push(ColdTrap {
                    patch_word: nf,
                    is_b26: false,
                    fault_code: FAULT_FLOAT_NON_FINITE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: 0,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::FloatNeg { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                asm.fmov_to_d(0, X9);
                asm.fneg_d(0, 0);
                asm.fmov_from_d(X9, 0);
                asm.store_fp(slot_disp(num_locals, sp - 1), X9);
            }
            Instruction::FloatLess { .. }
            | Instruction::FloatLessOrEqual { .. }
            | Instruction::FloatGreater { .. }
            | Instruction::FloatGreaterOrEqual { .. }
            | Instruction::FloatEqual { .. }
            | Instruction::FloatNotEqual { .. } => {
                let cond = match f.instructions[pc] {
                    Instruction::FloatLess { .. } => COND_MI,
                    Instruction::FloatLessOrEqual { .. } => COND_LS,
                    Instruction::FloatGreater { .. } => COND_GT,
                    Instruction::FloatGreaterOrEqual { .. } => COND_GE,
                    Instruction::FloatEqual { .. } => COND_EQ,
                    _ => COND_NE,
                };
                asm.load_fp(X9, slot_disp(num_locals, sp - 2));
                asm.load_fp(X10, slot_disp(num_locals, sp - 1));
                asm.fmov_to_d(0, X9);
                asm.fmov_to_d(1, X10);
                asm.fcmp_d(0, 1);
                asm.cset(X9, cond);
                asm.store_fp(slot_disp(num_locals, sp - 2), X9);
            }
            Instruction::IntToFloat { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                asm.scvtf_d_x(0, X9);
                asm.fmov_from_d(X9, 0);
                asm.store_fp(slot_disp(num_locals, sp - 1), X9);
            }
            Instruction::FloatToInt { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                asm.fmov_to_d(0, X9);
                // Match lyi_stdlib::float_to_int finite i64 range check:
                // [-9223372036854775808.0, +9223372036854775808.0)
                asm.mov_ri64(X10, (-9223372036854775808.0_f64).to_bits());
                asm.fmov_to_d(1, X10);
                asm.fcmp_d(0, 1);
                let lo_bad = asm.b_cond_placeholder(COND_LT); // < min or NaN (N != V)
                cold_traps.push(ColdTrap {
                    patch_word: lo_bad,
                    is_b26: false,
                    fault_code: FAULT_FLOAT_OUT_OF_RANGE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: 0,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.mov_ri64(X10, (9223372036854775808.0_f64).to_bits());
                asm.fmov_to_d(1, X10);
                asm.fcmp_d(0, 1);
                let hi_bad = asm.b_cond_placeholder(COND_GE); // >= 2^63
                cold_traps.push(ColdTrap {
                    patch_word: hi_bad,
                    is_b26: false,
                    fault_code: FAULT_FLOAT_OUT_OF_RANGE,
                    fault_pc: pc,
                    fault_fn: fid,
                    op_kind: 0,
                    bb_rewind: Some(rewind_on_fault),
                    is_limit_trap: false,
                    bb_start_pc: current_bb_start,
                });
                asm.fcvtzs_x_d(X9, 0);
                asm.store_fp(slot_disp(num_locals, sp - 1), X9);
            }
            Instruction::Jump { target, .. } => {
                if *target <= pc {
                    asm.sub_imm(X23, X23, 1);
                    let int_p = asm.cbz_placeholder(X23);
                    let int_res = asm.word_pos();
                    cold_interrupts.push(ColdInterrupt {
                        patch_word: int_p,
                        resume_word: int_res,
                        fault_pc: *target,
                        fault_fn: fid,
                        bb_rewind: 0,
                    });
                }
                let jp = asm.b_placeholder();
                pending_jumps.push((jp, *target, true));
            }
            Instruction::JumpIfFalse { target, .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                if *target <= pc {
                    let skip = asm.cbnz_placeholder(X9);
                    asm.sub_imm(X23, X23, 1);
                    let int_p = asm.cbz_placeholder(X23);
                    let int_res = asm.word_pos();
                    cold_interrupts.push(ColdInterrupt {
                        patch_word: int_p,
                        resume_word: int_res,
                        fault_pc: *target,
                        fault_fn: fid,
                        bb_rewind: 0,
                    });
                    let jp = asm.b_placeholder();
                    pending_jumps.push((jp, *target, true));
                    let after = asm.word_pos();
                    asm.patch_b19(skip, after)?;
                } else {
                    let jp = asm.cbz_placeholder(X9);
                    pending_jumps.push((jp, *target, false));
                }
            }
            Instruction::Call { target, argc, .. } => {
                let callee_sig = program
                    .signatures()
                    .and_then(|s| s.get(target.index()))
                    .ok_or("missing callee signature")?;
                let arg_bytes = (((*argc * 8) + 15) & !15) as u64;
                if arg_bytes > 0 {
                    asm.sub_imm(SP, SP, arg_bytes);
                    for i in 0..*argc {
                        asm.load_fp(X9, slot_disp(num_locals, sp - *argc + i));
                        asm.str_uoff(X9, SP, (i * 8) as u32);
                    }
                }
                if eligible.contains(&target.raw()) {
                    if let Some((scratch_disp, save_out_disp, ret_sz, has_pad)) =
                        call_scratches[pc]
                    {
                        asm.load_ctx(X9, OFF_POD_OUT_PTR);
                        asm.store_fp(save_out_disp, X9);
                        asm.lea_fp(X11, scratch_disp);
                        if has_pad {
                            asm.emit_memzero_const(X11, 0, ret_sz);
                        }
                        asm.store_ctx(OFF_POD_OUT_PTR, X11);
                    }
                    let cp = asm.bl_placeholder();
                    pending_calls.push((cp, target.raw()));
                    if arg_bytes > 0 {
                        asm.add_imm(SP, SP, arg_bytes);
                    }
                    if let Some((_, save_out_disp, _, _)) = call_scratches[pc] {
                        asm.load_fp(X11, save_out_disp);
                        asm.store_ctx(OFF_POD_OUT_PTR, X11);
                    }
                    if callee_sig.return_type != Type::Unit {
                        asm.store_fp(slot_disp(num_locals, sp - *argc), X0);
                    }
                } else {
                    // Host Call Trampoline: invoke non-JIT scalar-signature callee via lyi_vm!
                    // Signature: extern "C" fn(ctx: *mut JitContext, target_fid: u32, args: *const i64, argc: usize) -> u64
                    asm.store_ctx(OFF_INSTRUCTIONS, X20);
                    asm.store_ctx(OFF_CALL_DEPTH, X22);
                    asm.mov_rr(X0, X19);
                    asm.mov_ri64(X1, target.raw() as u64);
                    asm.mov_rr(X2, SP);
                    asm.mov_ri64(X3, *argc as u64);
                    asm.load_ctx(X9, OFF_HOST_CALL_FN);
                    asm.blr(X9);
                    if arg_bytes > 0 {
                        asm.add_imm(SP, SP, arg_bytes);
                    }
                    asm.load_ctx(X20, OFF_INSTRUCTIONS);
                    let ok = asm.cbz_placeholder(X0);
                    // Fault already recorded in JitContext / HostInterruptState by host_call_fn
                    asm.load_ctx(X9, OFF_TRAP_TARGET);
                    asm.br(X9);
                    let resume = asm.word_pos();
                    asm.patch_b19(ok, resume)?;
                    if callee_sig.return_type != Type::Unit {
                        asm.load_ctx(X9, OFF_RETURN_VALUE);
                        asm.store_fp(slot_disp(num_locals, sp - *argc), X9);
                    }
                }
            }
            Instruction::Assert { .. } => {
                asm.load_fp(X9, slot_disp(num_locals, sp - 1));
                let bad = asm.cbz_placeholder(X9);
                cold_traps.push(ColdTrap {
                    patch_word: bad,
                    is_b26: false,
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
                asm.load_fp(X0, slot_disp(num_locals, sp - 1));
                if let Some(ret_size) = ret_pod_struct_size {
                    asm.load_ctx(X11, OFF_POD_OUT_PTR);
                    asm.cmp_rr(X0, X11);
                    let already = asm.b_cond_placeholder(COND_EQ);
                    asm.emit_memcpy_const(X11, 0, X0, 0, ret_size);
                    asm.mov_rr(X0, X11);
                    let done_ret = asm.word_pos();
                    asm.patch_b19(already, done_ret)?;
                }
                asm.sub_imm(X22, X22, 1);
                asm.mov_rr(SP, X29);
                asm.ldp_post(X29, X30, SP, 16);
                asm.ret();
            }
            Instruction::Return { .. } => {
                asm.mov_ri64(X0, 0);
                asm.sub_imm(X22, X22, 1);
                asm.mov_rr(SP, X29);
                asm.ldp_post(X29, X30, SP, 16);
                asm.ret();
            }
            _ => return Err("unsupported instruction in AArch64 JIT emitter"),
        }
        pc += 1;
    }

    // Patch intra-function jumps
    for (patch_word, target_pc, is_b26) in pending_jumps {
        let target_word = *pc_words.get(target_pc).ok_or("jump target out of bounds")?;
        if is_b26 {
            asm.patch_b26(patch_word, target_word)?;
        } else {
            asm.patch_b19(patch_word, target_word)?;
        }
    }

    // Emit cold interrupt stubs
    for ci in cold_interrupts {
        let stub = asm.word_pos();
        asm.patch_b19(ci.patch_word, stub)?;
        asm.mov_ri64(X23, CANCEL_STRIDE as u64);
        asm.load_ctx(X9, OFF_INTERRUPT_FN);
        let no_cb = asm.cbz_placeholder(X9);
        asm.mov_rr(X0, X19);
        asm.blr(X9);
        let ok_res = asm.cbz_placeholder(X0);
        if ci.bb_rewind > 0 {
            asm.sub_imm(X20, X20, ci.bb_rewind as u64);
        }
        asm.store_ctx(OFF_FAULT_CODE, X0);
        asm.store_ctx_imm(OFF_FAULT_PC, ci.fault_pc as u64);
        asm.store_ctx_imm(OFF_FAULT_FN, ci.fault_fn as u64);
        asm.load_ctx(X9, OFF_TRAP_TARGET);
        asm.br(X9);
        let resume_here = asm.word_pos();
        asm.patch_b19(no_cb, resume_here)?;
        asm.patch_b19(ok_res, resume_here)?;
        let back = asm.b_placeholder();
        asm.patch_b26(back, ci.resume_word)?;
    }

    // Emit cold trap stubs
    for ct in cold_traps {
        let stub = asm.word_pos();
        if ct.is_b26 {
            asm.patch_b26(ct.patch_word, stub)?;
        } else {
            asm.patch_b19(ct.patch_word, stub)?;
        }
        if ct.is_limit_trap {
            asm.sub_rr(X9, X21, X20);
            if ct.bb_start_pc > 0 {
                asm.add_imm(X9, X9, ct.bb_start_pc as u64);
            }
            asm.store_ctx(OFF_FAULT_PC, X9);
            asm.mov_rr(X20, X21);
        } else {
            if let Some(rewind) = ct.bb_rewind {
                if rewind > 0 {
                    asm.sub_imm(X20, X20, rewind as u64);
                }
            }
            asm.store_ctx_imm(OFF_FAULT_PC, ct.fault_pc as u64);
        }
        asm.store_ctx_imm(OFF_FAULT_CODE, ct.fault_code);
        asm.store_ctx_imm(OFF_FAULT_FN, ct.fault_fn as u64);
        asm.store_ctx_imm(OFF_FAULT_OP_KIND, ct.op_kind);
        asm.load_ctx(X9, OFF_TRAP_TARGET);
        asm.br(X9);
    }

    Ok(())
}
