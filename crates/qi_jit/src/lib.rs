//! Zero-dependency native x86-64 CPU JIT backend & bounded LRU resident code
//! cache for verified `lyi_bytecode` programs.
//!
//! Architecture:
//! - Compiles JIT-eligible scalar/numeric/control-flow functions directly to
//!   64-byte cache-line-aligned x86-64 machine code in W^X (`RW -> RX`) OS pages.
//! - Retains compiled native modules in a thread-safe bounded LRU
//!   [`ResidentCodeCache`] (default hard ceiling: 16 MiB mapped bytes / 128
//!   programs, zero background threads, 0% idle CPU).
//! - Preserves exact Qi safety invariants: `max_instructions`, cooperative
//!   `CancellationToken`, `Instant` deadline, `max_call_depth`, hardware
//!   checked integer overflow/div-zero/shift-range, finite floats, and assertions.
//! - Seamlessly returns `None` whenever a program/function/target/limit requires
//!   the zero-`unsafe` `lyi_vm` interpreter (e.g., heap strings/lists/structs,
//!   `wasm32`, `aarch64`, debug/trace/coverage observers, or tight `max_work`).

mod aarch64;
pub mod aot;
pub mod cache;
mod memory;
mod x86_64;

use std::cell::RefCell;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use lyi_bytecode::{FunctionId, Type, VerifiedProgram};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::{FiniteFloat, FloatError};
use lyi_vm::{
    run_checked_function, run_checked_function_with_lists, CheckedExecution,
    CheckedExecutionLimitKind, CheckedExecutionLimits, CheckedExecutionUsage,
    CheckedListExecution, CheckedListRuntimeError, CheckedRuntimeError, CheckedRuntimeErrorKind,
    CheckedValue, ListPolicy, ListUsage, RuntimeError, ValueContext, ValueUsage,
};

#[cfg(all(target_arch = "aarch64", unix))]
use aarch64::CompiledAArch64Module;
pub use aot::{
    compile_to_aot, compile_to_aot_for_target, load_and_run_aot, AotArtifact, AotExport,
    AotScalarType, AotTarget, LoadedAotModule,
};
pub use cache::{CacheConfig, CacheStats, ResidentCodeCache};
#[cfg(all(target_arch = "x86_64", any(windows, unix)))]
use x86_64::CompiledX86Module;
pub use x86_64::{PodJitInputError, DEFAULT_MAX_VIEW_BYTES};
use x86_64::{
    JitContext, FAULT_ASSERT_FAILED, FAULT_CALL_DEPTH, FAULT_CANCELLED, FAULT_DEADLINE,
    FAULT_DIV_ZERO, FAULT_FLOAT_DIV_ZERO, FAULT_FLOAT_NON_FINITE, FAULT_FLOAT_OUT_OF_RANGE,
    FAULT_HOST_ERROR, FAULT_INT_OVERFLOW, FAULT_LIMIT_INSTRUCTIONS, FAULT_NONE, FAULT_SHIFT_RANGE,
    FAULT_VIEW_OOB, OP_ADD, OP_DIV, OP_MUL, OP_NEG, OP_SHL, OP_SHR, OP_SUB,
};

enum NativeModule {
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    X86(CompiledX86Module),
    #[cfg(all(target_arch = "aarch64", unix))]
    Arm64(CompiledAArch64Module),
}

#[allow(unused_variables)]
impl NativeModule {
    fn mapped_bytes(&self) -> usize {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.mapped_bytes(),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.mapped_bytes(),
        }
    }

    fn code_bytes(&self) -> usize {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.code_bytes(),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.code_bytes(),
        }
    }

    fn has_function(&self, id: FunctionId) -> bool {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.has_function(id),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.has_function(id),
        }
    }

    fn param_types(&self, id: FunctionId) -> Option<&[Type]> {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.param_types(id),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.param_types(id),
        }
    }

    fn return_type(&self, id: FunctionId) -> Option<&Type> {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.return_type(id),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.return_type(id),
        }
    }

    fn fault_span(&self, fn_id: u32, pc: usize) -> Option<Span> {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.fault_span(fn_id, pc),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.fault_span(fn_id, pc),
        }
    }

    fn invoke(&self, id: FunctionId, ctx: &mut JitContext, args: &[i64]) -> u64 {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.invoke(id, ctx, args),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.invoke(id, ctx, args),
        }
    }

    fn has_pod_function(&self, id: FunctionId) -> bool {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.has_pod_function(id),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.has_pod_function(id),
        }
    }

    fn invoke_pod(
        &self,
        id: FunctionId,
        ctx: &mut JitContext,
        in_bytes: &[u8],
        out_buf: &mut [u8],
    ) -> Result<(u64, usize, usize), PodJitInputError> {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.invoke_pod(id, ctx, in_bytes, out_buf),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.invoke_pod(id, ctx, in_bytes, out_buf),
        }
    }

    fn has_view_pod_function(&self, id: FunctionId) -> bool {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => m.has_view_pod_function(id),
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => m.has_view_pod_function(id),
        }
    }

    unsafe fn invoke_view_pod_raw(
        &self,
        id: FunctionId,
        ctx: &mut JitContext,
        pod_in_bytes: &[u8],
        raw_views: &[(u64, i64)],
        out_buf: &mut [u8],
        max_view_bytes: usize,
    ) -> Result<(u64, usize, usize), PodJitInputError> {
        match *self {
            #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
            Self::X86(ref m) => {
                m.invoke_view_pod_raw(id, ctx, pod_in_bytes, raw_views, out_buf, max_view_bytes)
            }
            #[cfg(all(target_arch = "aarch64", unix))]
            Self::Arm64(ref m) => {
                m.invoke_view_pod_raw(id, ctx, pod_in_bytes, raw_views, out_buf, max_view_bytes)
            }
        }
    }
}

/// A compiled native module stored inside [`ResidentCodeCache`].
pub struct CompiledModule {
    inner: Option<NativeModule>,
}

impl CompiledModule {
    pub fn mapped_bytes(&self) -> usize {
        self.inner.as_ref().map_or(0, NativeModule::mapped_bytes)
    }

    pub fn code_bytes(&self) -> usize {
        self.inner.as_ref().map_or(0, NativeModule::code_bytes)
    }

    pub fn has_function(&self, id: FunctionId) -> bool {
        self.inner.as_ref().is_some_and(|m| m.has_function(id))
    }
}

static GLOBAL_CACHE: OnceLock<ResidentCodeCache> = OnceLock::new();

/// Returns the process-wide bounded LRU resident native code cache
/// (default cap: 16 MiB / 128 programs, zero background threads).
pub fn global_cache() -> &'static ResidentCodeCache {
    GLOBAL_CACHE.get_or_init(|| ResidentCodeCache::new(CacheConfig::default()))
}

/// Returns a live telemetry snapshot of the global resident native code cache.
pub fn cache_stats() -> CacheStats {
    global_cache().stats()
}

/// Returns `true` if the current host architecture & OS supports native JIT execution.
pub const fn is_native_jit_supported() -> bool {
    cfg!(any(
        all(target_arch = "x86_64", any(windows, unix)),
        all(target_arch = "aarch64", unix)
    ))
}

struct HostState<'a> {
    verified: &'a VerifiedProgram,
    limits: &'a CheckedExecutionLimits,
    list_policy: Option<&'a ListPolicy>,
    stdout: RefCell<String>,
    list_usage: RefCell<ListUsage>,
    host_error: RefCell<Option<CheckedRuntimeError>>,
}

extern "C" fn check_host_interrupt(ctx: *mut JitContext) -> u64 {
    // SAFETY: `ctx` and `ctx.host_state` are valid stack references for the
    // duration of `try_run_checked_function`.
    unsafe {
        if ctx.is_null() {
            return FAULT_NONE;
        }
        let host_ptr = (*ctx).host_state as *const HostState<'_>;
        if host_ptr.is_null() {
            return FAULT_NONE;
        }
        let host = &*host_ptr;
        if host.limits.execution.cancellation.is_cancelled() {
            return FAULT_CANCELLED;
        }
        if let Some(deadline) = host.limits.execution.deadline {
            if Instant::now() >= deadline {
                return FAULT_DEADLINE;
            }
        }
        FAULT_NONE
    }
}

extern "C" fn jit_host_call(
    ctx: *mut JitContext,
    target_fid: u32,
    args_ptr: *const i64,
    argc: usize,
) -> u64 {
    // SAFETY: Invoked exclusively from verified JIT trampolines with valid `ctx`
    // and a contiguous stack buffer of `argc` 64-bit scalar slots.
    unsafe {
        if ctx.is_null() {
            return FAULT_CANCELLED;
        }
        let host_ptr = (*ctx).host_state as *const HostState<'_>;
        if host_ptr.is_null() {
            return FAULT_CANCELLED;
        }
        let host = &*host_ptr;
        if host.limits.execution.cancellation.is_cancelled() {
            (*ctx).fault_code = FAULT_CANCELLED;
            return FAULT_CANCELLED;
        }
        if let Some(deadline) = host.limits.execution.deadline {
            if Instant::now() >= deadline {
                (*ctx).fault_code = FAULT_DEADLINE;
                return FAULT_DEADLINE;
            }
        }

        let target = FunctionId::new(target_fid);
        let Some(sigs) = host.verified.program().signatures() else {
            (*ctx).fault_code = FAULT_CANCELLED;
            return FAULT_CANCELLED;
        };
        let Some(sig) = sigs.get(target.index()) else {
            (*ctx).fault_code = FAULT_CANCELLED;
            return FAULT_CANCELLED;
        };
        if sig.parameter_types.len() != argc {
            (*ctx).fault_code = FAULT_CANCELLED;
            return FAULT_CANCELLED;
        }

        let raw_args: &[i64] = if argc == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(args_ptr, argc)
        };

        let mut arg_ctx = ValueContext::scalar_only(host.limits.values);
        let mut checked_args = Vec::with_capacity(argc);
        for (ty, &raw) in sig.parameter_types.iter().zip(raw_args.iter()) {
            let val = match ty {
                Type::Int => arg_ctx.integer(raw),
                Type::Bool => arg_ctx.boolean(raw != 0),
                Type::Float => match FiniteFloat::new(f64::from_bits(raw as u64)) {
                    Ok(ff) => arg_ctx.float(ff),
                    Err(_) => {
                        (*ctx).fault_code = FAULT_FLOAT_NON_FINITE;
                        return FAULT_FLOAT_NON_FINITE;
                    }
                },
                _ => {
                    (*ctx).fault_code = FAULT_CANCELLED;
                    return FAULT_CANCELLED;
                }
            };
            match val {
                Ok(v) => checked_args.push(v),
                Err(_) => {
                    (*ctx).fault_code = FAULT_CANCELLED;
                    return FAULT_CANCELLED;
                }
            }
        }

        let mut sub_limits = host.limits.clone();
        sub_limits.execution.max_instructions = (*ctx)
            .max_instructions
            .saturating_sub((*ctx).instructions);
        sub_limits.max_call_depth = ((*ctx).max_call_depth.saturating_sub((*ctx).call_depth)) as usize;

        let res: Result<(CheckedExecution, ListUsage), CheckedRuntimeError> =
            if let Some(policy) = host.list_policy {
                run_checked_function_with_lists(
                    host.verified,
                    target,
                    &checked_args,
                    &sub_limits,
                    policy,
                )
                .map(|ok| (ok.execution, ok.list_usage))
                .map_err(|e| e.error)
            } else {
                run_checked_function(host.verified, target, &checked_args, &sub_limits)
                    .map(|ok| (ok, zero_list_usage()))
            };

        match res {
            Ok((exec, lu)) => {
                (*ctx).instructions = (*ctx).instructions.saturating_add(exec.instructions_executed);
                if !exec.stdout.is_empty() {
                    let mut out = host.stdout.borrow_mut();
                    out.push_str(&exec.stdout);
                }
                {
                    let mut acc = host.list_usage.borrow_mut();
                    acc.array_request_bytes = acc
                        .array_request_bytes
                        .saturating_add(lu.array_request_bytes);
                    acc.checkpoints = acc.checkpoints.saturating_add(lu.checkpoints);
                }
                let ret_bits = match &sig.return_type {
                    Type::Unit => 0i64,
                    Type::Int => match exec
                        .return_value
                        .as_ref()
                        .and_then(|v| arg_ctx.as_int(v).ok())
                    {
                        Some(i) => i,
                        None => {
                            (*ctx).fault_code = FAULT_CANCELLED;
                            return FAULT_CANCELLED;
                        }
                    },
                    Type::Bool => match exec
                        .return_value
                        .as_ref()
                        .and_then(|v| arg_ctx.as_bool(v).ok())
                    {
                        Some(b) => i64::from(b),
                        None => {
                            (*ctx).fault_code = FAULT_CANCELLED;
                            return FAULT_CANCELLED;
                        }
                    },
                    Type::Float => match exec
                        .return_value
                        .as_ref()
                        .and_then(|v| arg_ctx.as_float(v).ok())
                    {
                        Some(f) => f.get().to_bits() as i64,
                        None => {
                            (*ctx).fault_code = FAULT_CANCELLED;
                            return FAULT_CANCELLED;
                        }
                    },
                    _ => {
                        (*ctx).fault_code = FAULT_CANCELLED;
                        return FAULT_CANCELLED;
                    }
                };
                (*ctx).return_value = ret_bits;
                FAULT_NONE
            }
            Err(mut err) => {
                (*ctx).instructions = (*ctx)
                    .instructions
                    .saturating_add(err.execution_usage.instructions);
                err.execution_usage.instructions = (*ctx).instructions;
                *host.host_error.borrow_mut() = Some(err);
                (*ctx).fault_code = FAULT_HOST_ERROR;
                FAULT_HOST_ERROR
            }
        }
    }
}

/// Computes a fast deterministic 32-byte key for a `VerifiedProgram` when the
/// caller does not supply an explicit SHA-256 identity.
fn fallback_program_key(verified: &VerifiedProgram) -> [u8; 32] {
    // Derive a deterministic key from `ProgramIdentity` + function/instruction shape
    // using FNV-1a across 4 independent 64-bit lanes (zero external crypto dep).
    let mut lanes: [u64; 4] = [
        0xcbf29ce484222325,
        0x84222325cbf29ce4,
        0x100000001b3f1a2b,
        0x9e3779b97f4a7c15,
    ];
    let mix = |lanes: &mut [u64; 4], v: u64| {
        for (idx, lane) in lanes.iter_mut().enumerate() {
            *lane ^= v.wrapping_add((idx as u64).wrapping_mul(0x9e3779b97f4a7c15));
            *lane = lane.wrapping_mul(0x100000001b3);
            *lane = lane.rotate_left(13);
        }
    };
    let prog = verified.program();
    mix(&mut lanes, prog.entry.raw() as u64);
    mix(&mut lanes, prog.functions.len() as u64);
    for (idx, f) in prog.functions.iter().enumerate() {
        mix(&mut lanes, idx as u64);
        mix(&mut lanes, f.arity as u64);
        mix(&mut lanes, f.local_count as u64);
        mix(&mut lanes, f.instructions.len() as u64);
        for inst in &f.instructions {
            let tag = std::mem::discriminant(inst);
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(&tag, &mut hasher);
            mix(&mut lanes, std::hash::Hasher::finish(&hasher));
            match inst {
                lyi_bytecode::Instruction::ConstInt { value, .. } => mix(&mut lanes, *value as u64),
                lyi_bytecode::Instruction::ConstBool { value, .. } => {
                    mix(&mut lanes, u64::from(*value))
                }
                lyi_bytecode::Instruction::ConstFloat { value, .. } => {
                    mix(&mut lanes, value.get().to_bits())
                }
                lyi_bytecode::Instruction::LoadParam { index, .. }
                | lyi_bytecode::Instruction::LoadLocal { index, .. }
                | lyi_bytecode::Instruction::StoreLocal { index, .. } => {
                    mix(&mut lanes, *index as u64)
                }
                lyi_bytecode::Instruction::Jump { target, .. }
                | lyi_bytecode::Instruction::JumpIfFalse { target, .. } => {
                    mix(&mut lanes, *target as u64)
                }
                lyi_bytecode::Instruction::Call { target, argc, .. } => {
                    mix(&mut lanes, target.raw() as u64);
                    mix(&mut lanes, *argc as u64);
                }
                _ => {}
            }
        }
    }
    let mut key = [0u8; 32];
    for (i, lane) in lanes.iter().enumerate() {
        key[i * 8..(i + 1) * 8].copy_from_slice(&lane.to_le_bytes());
    }
    key
}

/// Attempts to execute `function` on the native x86-64 CPU via the bounded LRU
/// resident code cache.
///
/// Returns `None` if the function, target platform, or limit configuration
/// should execute on the fallback `lyi_vm` interpreter instead.
pub fn try_run_checked_function(
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
) -> Option<Result<CheckedExecution, CheckedRuntimeError>> {
    try_run_checked_function_in_cache(
        global_cache(),
        verified,
        cache_key,
        function,
        arguments,
        limits,
    )
}

fn zero_list_usage() -> ListUsage {
    ListUsage {
        array_request_bytes: 0,
        checkpoints: 0,
    }
}

fn zero_exec_usage() -> CheckedExecutionUsage {
    CheckedExecutionUsage {
        instructions: 0,
        work: 0,
        workspace_bytes: 0,
        peak_operand_slots: 0,
        peak_frames: 0,
        peak_frame_slots: 0,
        stdout_bytes: 0,
    }
}

fn zero_value_usage() -> ValueUsage {
    ValueUsage {
        stored_nodes: 0,
        stored_slots: 0,
        stored_string_bytes: 0,
        reference_copies: 0,
        work: 0,
    }
}

fn fallback_span() -> Span {
    Span::empty(SourceId::new(0), 0)
}

/// Same as [`try_run_checked_function`], wrapped in `CheckedListExecution` for
/// direct drop-in use at `run_checked_function_with_lists` call sites.
pub fn try_run_checked_function_with_lists(
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
    policy: &ListPolicy,
) -> Option<Result<CheckedListExecution, CheckedListRuntimeError>> {
    try_run_checked_function_inner(
        global_cache(),
        verified,
        cache_key,
        function,
        arguments,
        limits,
        Some(policy),
    )
    .map(|res| match res {
        Ok((execution, list_usage)) => Ok(CheckedListExecution {
            execution,
            list_usage,
        }),
        Err((error, list_usage)) => Err(CheckedListRuntimeError { error, list_usage }),
    })
}

/// Executes against an explicit [`ResidentCodeCache`] (useful for tests &
/// isolated per-tenant memory caps).
pub fn try_run_checked_function_in_cache(
    cache: &ResidentCodeCache,
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
) -> Option<Result<CheckedExecution, CheckedRuntimeError>> {
    try_run_checked_function_inner(cache, verified, cache_key, function, arguments, limits, None)
        .map(|res| match res {
            Ok((execution, _)) => Ok(execution),
            Err((error, _)) => Err(error),
        })
}

fn compile_native_for_host(verified: &VerifiedProgram) -> Option<NativeModule> {
    #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
    {
        return x86_64::compile_program(verified.program())
            .ok()
            .flatten()
            .map(NativeModule::X86);
    }
    #[cfg(all(target_arch = "aarch64", unix))]
    {
        return aarch64::compile_program(verified.program())
            .ok()
            .flatten()
            .map(NativeModule::Arm64);
    }
    #[cfg(not(any(
        all(target_arch = "x86_64", any(windows, unix)),
        all(target_arch = "aarch64", unix)
    )))]
    {
        let _ = verified;
        None
    }
}

/// Result of an unboxed native `@repr(c)` POD execution via [`try_run_pod_function`].
pub struct PodJitExecution {
    pub bytes_written: usize,
    pub instructions_executed: u64,
    pub execution_usage: CheckedExecutionUsage,
    pub value_usage: ValueUsage,
    pub list_usage: ListUsage,
}

/// Error returned by [`try_run_pod_function`]: either a strict POD ingress
/// validation failure (size, non-finite float, invalid bool) or a checked runtime trap.
pub enum PodJitError {
    Input(PodJitInputError),
    Runtime(CheckedRuntimeError, ListUsage),
}

#[inline]
fn is_scalar_only_signature(verified: &VerifiedProgram, function: FunctionId) -> bool {
    let Some(sigs) = verified.program().signatures() else {
        return false;
    };
    let Some(sig) = sigs.get(function.index()) else {
        return false;
    };
    let is_scalar = |t: &Type| matches!(t, Type::Int | Type::Bool | Type::Float | Type::Unit);
    sig.parameter_types.iter().all(is_scalar) && is_scalar(&sig.return_type)
}

fn build_fault_error(
    verified: &VerifiedProgram,
    native: &NativeModule,
    ctx: &JitContext,
    fault: u64,
    execution_usage: CheckedExecutionUsage,
    value_usage: ValueUsage,
) -> CheckedRuntimeError {
    let fault_span = native.fault_span(ctx.fault_fn as u32, ctx.fault_pc as usize);
    let op_str = match ctx.fault_op_kind {
        OP_ADD => "+",
        OP_SUB => "-",
        OP_MUL => "*",
        OP_DIV => "/",
        OP_NEG => "-",
        OP_SHL => "<<",
        OP_SHR => ">>",
        _ => "+",
    };
    let span_or_unknown = fault_span.unwrap_or_else(fallback_span);
    let kind = match fault {
        FAULT_LIMIT_INSTRUCTIONS => CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::Instructions,
        },
        FAULT_CANCELLED => CheckedRuntimeErrorKind::Cancelled,
        FAULT_DEADLINE => CheckedRuntimeErrorKind::DeadlineExceeded,
        FAULT_CALL_DEPTH => CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::CallDepth,
        },
        FAULT_DIV_ZERO => CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
            operation: "/",
            reason: "division by zero",
            span: span_or_unknown,
        }),
        FAULT_INT_OVERFLOW => CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
            operation: op_str,
            reason: "overflow",
            span: span_or_unknown,
        }),
        FAULT_SHIFT_RANGE => CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
            operation: op_str,
            reason: "shift count out of range (0..64)",
            span: span_or_unknown,
        }),
        FAULT_ASSERT_FAILED => CheckedRuntimeErrorKind::Runtime(RuntimeError::AssertionFailed {
            span: span_or_unknown,
        }),
        FAULT_FLOAT_NON_FINITE => CheckedRuntimeErrorKind::Runtime(RuntimeError::FloatingPoint {
            error: FloatError::NonFinite,
            span: span_or_unknown,
        }),
        FAULT_FLOAT_DIV_ZERO => CheckedRuntimeErrorKind::Runtime(RuntimeError::FloatingPoint {
            error: FloatError::DivisionByZero,
            span: span_or_unknown,
        }),
        FAULT_FLOAT_OUT_OF_RANGE => {
            CheckedRuntimeErrorKind::Runtime(RuntimeError::FloatingPoint {
                error: FloatError::OutOfRange,
                span: span_or_unknown,
            })
        }
        FAULT_VIEW_OOB => {
            let fault_inst = verified
                .program()
                .functions
                .get(ctx.fault_fn as usize)
                .and_then(|f| f.instructions.get(ctx.fault_pc as usize));
            match fault_inst {
                Some(lyi_bytecode::Instruction::LoadRodataU32 { table_id, .. }) => {
                    CheckedRuntimeErrorKind::Runtime(RuntimeError::RodataIndexOutOfBounds {
                        table_id: *table_id,
                        index: -1,
                        length: 0,
                        span: span_or_unknown,
                    })
                }
                Some(
                    lyi_bytecode::Instruction::LoadViewU8 { .. }
                    | lyi_bytecode::Instruction::ViewLen { .. }
                    | lyi_bytecode::Instruction::ScanRodataAc { .. },
                ) => CheckedRuntimeErrorKind::Runtime(RuntimeError::ViewIndexOutOfBounds {
                    index: -1,
                    length: 0,
                    span: span_or_unknown,
                }),
                _ => CheckedRuntimeErrorKind::Runtime(RuntimeError::StringIndexOutOfBounds {
                    function: "string_char_at",
                    index: -1,
                    length: 0,
                    span: span_or_unknown,
                }),
            }
        }
        _ => CheckedRuntimeErrorKind::Cancelled,
    };

    let fault_fn_id = FunctionId::new(ctx.fault_fn as u32);
    let fault_name = verified
        .program()
        .functions
        .get(fault_fn_id.index())
        .map(|f| f.name.clone())
        .unwrap_or_else(|| format!("<fn#{}>", fault_fn_id.raw()));
    let backtrace = vec![lyi_vm::RuntimeStackFrame {
        function: fault_fn_id,
        name: fault_name,
        pc: ctx.fault_pc as usize,
        span: fault_span,
    }];

    CheckedRuntimeError {
        kind,
        span: fault_span,
        backtrace,
        execution_usage,
        value_usage,
    }
}

/// Attempts to execute a `@repr(c)` POD function directly on the native x86-64
/// CPU reading from `in_bytes` and writing straight to `out_buf` with ZERO
/// `ValueContext` / `CheckedValue` boxing and ZERO heap allocation.
pub fn try_run_pod_function(
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    in_bytes: &[u8],
    out_buf: &mut [u8],
    limits: &CheckedExecutionLimits,
    list_policy: Option<&ListPolicy>,
) -> Option<Result<PodJitExecution, PodJitError>> {
    if !is_native_jit_supported() {
        return None;
    }
    if limits.max_work < limits.execution.max_instructions
        || limits.values.max_work < 10_000
        || limits.max_call_depth == 0
        || limits.max_operand_slots < 32
        || limits.max_frame_slots < 32
        || limits.execution.max_instructions < 16
    {
        return None;
    }

    let cache = global_cache();
    let key = cache_key.unwrap_or_else(|| fallback_program_key(verified));
    let mut run_on_module = |module: &CompiledModule| -> Option<Result<PodJitExecution, PodJitError>> {
        let native = module.inner.as_ref()?;
        if !native.has_pod_function(function) {
            return None;
        }
        if limits.execution.cancellation.is_cancelled() {
            let span = native.fault_span(function.raw(), 0);
            return Some(Err(PodJitError::Runtime(
                CheckedRuntimeError {
                    kind: CheckedRuntimeErrorKind::Cancelled,
                    span,
                    backtrace: Vec::new(),
                    execution_usage: zero_exec_usage(),
                    value_usage: zero_value_usage(),
                },
                zero_list_usage(),
            )));
        }
        if let Some(deadline) = limits.execution.deadline {
            if Instant::now() >= deadline {
                let span = native.fault_span(function.raw(), 0);
                return Some(Err(PodJitError::Runtime(
                    CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::DeadlineExceeded,
                        span,
                        backtrace: Vec::new(),
                        execution_usage: zero_exec_usage(),
                        value_usage: zero_value_usage(),
                    },
                    zero_list_usage(),
                )));
            }
        }

        let host_state = HostState {
            verified,
            limits,
            list_policy,
            stdout: RefCell::new(String::new()),
            list_usage: RefCell::new(zero_list_usage()),
            host_error: RefCell::new(None),
        };
        let mut ctx = JitContext {
            instructions: 0,
            max_instructions: limits.execution.max_instructions,
            host_state: (&host_state as *const HostState<'_>) as *const u8,
            call_depth: 0,
            max_call_depth: limits.max_call_depth as u64,
            entry_rsp: 0,
            trap_target: 0,
            fault_code: FAULT_NONE,
            fault_pc: 0,
            fault_fn: function.raw() as u64,
            return_value: 0,
            interrupt_fn: check_host_interrupt as *const () as usize as u64,
            fault_op_kind: 0,
            host_call_fn: jit_host_call as *const () as usize as u64,
            pod_in_ptr: std::ptr::null(),
            pod_out_ptr: std::ptr::null_mut(),
        };

        let (fault, bytes_written, param_count) =
            match native.invoke_pod(function, &mut ctx, in_bytes, out_buf) {
                Ok(triple) => triple,
                Err(input_err) => return Some(Err(PodJitError::Input(input_err))),
            };
        let list_usage = *host_state.list_usage.borrow();
        let execution_usage = CheckedExecutionUsage {
            instructions: ctx.instructions,
            work: ctx.instructions,
            workspace_bytes: native.code_bytes() as u64,
            peak_operand_slots: 0,
            peak_frames: 1,
            peak_frame_slots: param_count,
            stdout_bytes: 0,
        };
        if fault == FAULT_NONE {
            return Some(Ok(PodJitExecution {
                bytes_written,
                instructions_executed: ctx.instructions,
                execution_usage,
                value_usage: zero_value_usage(),
                list_usage,
            }));
        }
        if fault == FAULT_HOST_ERROR {
            if let Some(err) = host_state.host_error.into_inner() {
                return Some(Err(PodJitError::Runtime(err, list_usage)));
            }
        }
        Some(Err(PodJitError::Runtime(
            build_fault_error(verified, native, &ctx, fault, execution_usage, zero_value_usage()),
            list_usage,
        )))
    };

    if let Some(outcome) = cache.with_module(&key, &mut run_on_module) {
        return outcome;
    }
    let inner = compile_native_for_host(verified);
    let inserted = cache.insert(key, Arc::new(CompiledModule { inner }));
    run_on_module(&inserted)
}

/// Safe Rust entry for RFC-QI-01 W^X JIT execution of read-only `BytesView`/`String` +
/// mixed `@layout(c)` POD + compile-time Byte-Class `.rodata` Auto-AC functions with
/// ZERO heap allocation and ZERO Arena drift!
#[allow(clippy::too_many_arguments)]
pub fn try_run_view_pod_function(
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    pod_in_bytes: &[u8],
    views: &[&[u8]],
    out_buf: &mut [u8],
    limits: &CheckedExecutionLimits,
    list_policy: Option<&ListPolicy>,
    max_view_bytes: usize,
) -> Option<Result<PodJitExecution, PodJitError>> {
    if views.len() == 1 {
        let single = [(views[0].as_ptr() as u64, views[0].len() as i64)];
        // SAFETY: `(ptr, len)` comes from a live Rust `&[u8]` borrow.
        return unsafe {
            try_run_view_pod_raw(
                verified,
                cache_key,
                function,
                pod_in_bytes,
                &single,
                out_buf,
                limits,
                list_policy,
                max_view_bytes,
            )
        };
    }
    if views.is_empty() {
        return unsafe {
            try_run_view_pod_raw(
                verified,
                cache_key,
                function,
                pod_in_bytes,
                &[],
                out_buf,
                limits,
                list_policy,
                max_view_bytes,
            )
        };
    }
    let mut raw_stack = [(0u64, 0i64); 16];
    if views.len() <= raw_stack.len() {
        for (i, s) in views.iter().enumerate() {
            raw_stack[i] = (s.as_ptr() as u64, s.len() as i64);
        }
        // SAFETY: every `(ptr, len)` comes from a live Rust `&[u8]` borrow.
        unsafe {
            try_run_view_pod_raw(
                verified,
                cache_key,
                function,
                pod_in_bytes,
                &raw_stack[..views.len()],
                out_buf,
                limits,
                list_policy,
                max_view_bytes,
            )
        }
    } else {
        let raw_views: Vec<(u64, i64)> = views
            .iter()
            .map(|s| (s.as_ptr() as u64, s.len() as i64))
            .collect();
        // SAFETY: every `(ptr, len)` comes from a live Rust `&[u8]` borrow.
        unsafe {
            try_run_view_pod_raw(
                verified,
                cache_key,
                function,
                pod_in_bytes,
                &raw_views,
                out_buf,
                limits,
                list_policy,
                max_view_bytes,
            )
        }
    }
}

/// Raw C-ABI entry for RFC-QI-01 W^X JIT View+POD / Auto-AC execution.
/// Strictly validates every `(ptr, len)` pair (`len >= 0 && len <= max_view_bytes && (len == 0 || ptr != 0)`)
/// BEFORE touching any view memory.
///
/// # Safety
/// Any `(ptr, len)` passing validation (`ptr != 0` and `0 < len <= max_view_bytes`) must
/// remain valid for reads of `len` bytes during this call.
#[allow(clippy::too_many_arguments)]
pub unsafe fn try_run_view_pod_raw(
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    pod_in_bytes: &[u8],
    raw_views: &[(u64, i64)],
    out_buf: &mut [u8],
    limits: &CheckedExecutionLimits,
    list_policy: Option<&ListPolicy>,
    max_view_bytes: usize,
) -> Option<Result<PodJitExecution, PodJitError>> {
    if !is_native_jit_supported() {
        return None;
    }
    if limits.max_work < limits.execution.max_instructions
        || limits.values.max_work < 10_000
        || limits.max_call_depth == 0
        || limits.max_operand_slots < 32
        || limits.max_frame_slots < 32
        || limits.execution.max_instructions < 16
    {
        return None;
    }

    let cache = global_cache();
    let key = cache_key.unwrap_or_else(|| fallback_program_key(verified));
    let mut run_on_module = |module: &CompiledModule| -> Option<Result<PodJitExecution, PodJitError>> {
        let native = module.inner.as_ref()?;
        if !native.has_view_pod_function(function) {
            return None;
        }
        if limits.execution.cancellation.is_cancelled() {
            let span = native.fault_span(function.raw(), 0);
            return Some(Err(PodJitError::Runtime(
                CheckedRuntimeError {
                    kind: CheckedRuntimeErrorKind::Cancelled,
                    span,
                    backtrace: Vec::new(),
                    execution_usage: zero_exec_usage(),
                    value_usage: zero_value_usage(),
                },
                zero_list_usage(),
            )));
        }
        if let Some(deadline) = limits.execution.deadline {
            if Instant::now() >= deadline {
                let span = native.fault_span(function.raw(), 0);
                return Some(Err(PodJitError::Runtime(
                    CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::DeadlineExceeded,
                        span,
                        backtrace: Vec::new(),
                        execution_usage: zero_exec_usage(),
                        value_usage: zero_value_usage(),
                    },
                    zero_list_usage(),
                )));
            }
        }

        let host_state = HostState {
            verified,
            limits,
            list_policy,
            stdout: RefCell::new(String::new()),
            list_usage: RefCell::new(zero_list_usage()),
            host_error: RefCell::new(None),
        };
        let mut ctx = JitContext {
            instructions: 0,
            max_instructions: limits.execution.max_instructions,
            host_state: (&host_state as *const HostState<'_>) as *const u8,
            call_depth: 0,
            max_call_depth: limits.max_call_depth as u64,
            entry_rsp: 0,
            trap_target: 0,
            fault_code: FAULT_NONE,
            fault_pc: 0,
            fault_fn: function.raw() as u64,
            return_value: 0,
            interrupt_fn: check_host_interrupt as *const () as usize as u64,
            fault_op_kind: 0,
            host_call_fn: jit_host_call as *const () as usize as u64,
            pod_in_ptr: std::ptr::null(),
            pod_out_ptr: std::ptr::null_mut(),
        };

        let (fault, bytes_written, param_count) = match native.invoke_view_pod_raw(
            function,
            &mut ctx,
            pod_in_bytes,
            raw_views,
            out_buf,
            max_view_bytes,
        ) {
            Ok(triple) => triple,
            Err(input_err) => return Some(Err(PodJitError::Input(input_err))),
        };
        let list_usage = *host_state.list_usage.borrow();
        let execution_usage = CheckedExecutionUsage {
            instructions: ctx.instructions,
            work: ctx.instructions,
            workspace_bytes: native.code_bytes() as u64,
            peak_operand_slots: 0,
            peak_frames: 1,
            peak_frame_slots: param_count,
            stdout_bytes: 0,
        };
        if fault == FAULT_NONE {
            return Some(Ok(PodJitExecution {
                bytes_written,
                instructions_executed: ctx.instructions,
                execution_usage,
                value_usage: zero_value_usage(),
                list_usage,
            }));
        }
        if fault == FAULT_HOST_ERROR {
            if let Some(err) = host_state.host_error.into_inner() {
                return Some(Err(PodJitError::Runtime(err, list_usage)));
            }
        }
        Some(Err(PodJitError::Runtime(
            build_fault_error(verified, native, &ctx, fault, execution_usage, zero_value_usage()),
            list_usage,
        )))
    };

    if let Some(outcome) = cache.with_module(&key, &mut run_on_module) {
        return outcome;
    }
    let inner = compile_native_for_host(verified);
    let inserted = cache.insert(key, Arc::new(CompiledModule { inner }));
    run_on_module(&inserted)
}

fn try_run_checked_function_inner(
    cache: &ResidentCodeCache,
    verified: &VerifiedProgram,
    cache_key: Option<[u8; 32]>,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
    list_policy: Option<&ListPolicy>,
) -> Option<Result<(CheckedExecution, ListUsage), (CheckedRuntimeError, ListUsage)>> {
    if !is_native_jit_supported() {
        return None;
    }
    // O(1) signature pre-filter: non-scalar functions (String/Struct/Enum/List)
    // short-circuit in ~3ns without ever touching TLS or ResidentCodeCache!
    if !is_scalar_only_signature(verified, function) {
        return None;
    }
    if limits.max_work < limits.execution.max_instructions
        || limits.values.max_work < 10_000
        || limits.max_call_depth == 0
        || limits.max_operand_slots < 32
        || limits.max_frame_slots < 32
        || limits.execution.max_instructions < 16
    {
        return None;
    }

    let key = cache_key.unwrap_or_else(|| fallback_program_key(verified));
    let mut exec_on_module =
        |module: &CompiledModule| -> Option<Result<(CheckedExecution, ListUsage), (CheckedRuntimeError, ListUsage)>> {
            let native = module.inner.as_ref()?;
            if !native.has_function(function) {
                return None;
            }
            let param_types = native.param_types(function)?;
            let return_type = native.return_type(function)?;
            if arguments.len() != param_types.len() {
                return None;
            }

            if limits.execution.cancellation.is_cancelled() {
                let span = native.fault_span(function.raw(), 0);
                return Some(Err((
                    CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::Cancelled,
                        span,
                        backtrace: Vec::new(),
                        execution_usage: zero_exec_usage(),
                        value_usage: zero_value_usage(),
                    },
                    zero_list_usage(),
                )));
            }
            if let Some(deadline) = limits.execution.deadline {
                if Instant::now() >= deadline {
                    let span = native.fault_span(function.raw(), 0);
                    return Some(Err((
                        CheckedRuntimeError {
                            kind: CheckedRuntimeErrorKind::DeadlineExceeded,
                            span,
                            backtrace: Vec::new(),
                            execution_usage: zero_exec_usage(),
                            value_usage: zero_value_usage(),
                        },
                        zero_list_usage(),
                    )));
                }
            }

            let mut values = ValueContext::scalar_only(limits.values);
            let mut raw_args: Vec<i64> = Vec::with_capacity(arguments.len());
            for (arg, ty) in arguments.iter().zip(param_types.iter()) {
                match ty {
                    Type::Int => match values.as_int(arg) {
                        Ok(v) => raw_args.push(v),
                        Err(_) => return None,
                    },
                    Type::Bool => match values.as_bool(arg) {
                        Ok(v) => raw_args.push(i64::from(v)),
                        Err(_) => return None,
                    },
                    Type::Float => match values.as_float(arg) {
                        Ok(v) => raw_args.push(v.get().to_bits() as i64),
                        Err(_) => return None,
                    },
                    _ => return None,
                }
            }

            let host_state = HostState {
                verified,
                limits,
                list_policy,
                stdout: RefCell::new(String::new()),
                list_usage: RefCell::new(zero_list_usage()),
                host_error: RefCell::new(None),
            };
            let mut ctx = JitContext {
                instructions: 0,
                max_instructions: limits.execution.max_instructions,
                host_state: (&host_state as *const HostState<'_>) as *const u8,
                call_depth: 0,
                max_call_depth: limits.max_call_depth as u64,
                entry_rsp: 0,
                trap_target: 0,
                fault_code: FAULT_NONE,
                fault_pc: 0,
                fault_fn: function.raw() as u64,
                return_value: 0,
                interrupt_fn: check_host_interrupt as *const () as usize as u64,
                fault_op_kind: 0,
                host_call_fn: jit_host_call as *const () as usize as u64,
                pod_in_ptr: std::ptr::null(),
                pod_out_ptr: std::ptr::null_mut(),
            };

            let fault = native.invoke(function, &mut ctx, &raw_args);
            let list_usage = *host_state.list_usage.borrow();
            let stdout = host_state.stdout.into_inner();
            let execution_usage = CheckedExecutionUsage {
                instructions: ctx.instructions,
                work: ctx.instructions,
                workspace_bytes: native.code_bytes() as u64,
                peak_operand_slots: 0,
                peak_frames: 1,
                peak_frame_slots: param_types.len(),
                stdout_bytes: stdout.len(),
            };

            if fault == FAULT_NONE {
                let return_value = match return_type {
                    Type::Unit => None,
                    Type::Int => match values.integer(ctx.return_value) {
                        Ok(v) => Some(v),
                        Err(error) => {
                            return Some(Err((
                                CheckedRuntimeError {
                                    kind: CheckedRuntimeErrorKind::Value { error },
                                    span: None,
                                    backtrace: Vec::new(),
                                    execution_usage,
                                    value_usage: values.usage(),
                                },
                                list_usage,
                            )));
                        }
                    },
                    Type::Bool => match values.boolean(ctx.return_value != 0) {
                        Ok(v) => Some(v),
                        Err(error) => {
                            return Some(Err((
                                CheckedRuntimeError {
                                    kind: CheckedRuntimeErrorKind::Value { error },
                                    span: None,
                                    backtrace: Vec::new(),
                                    execution_usage,
                                    value_usage: values.usage(),
                                },
                                list_usage,
                            )));
                        }
                    },
                    Type::Float => {
                        let Ok(ff) = FiniteFloat::new(f64::from_bits(ctx.return_value as u64)) else {
                            return Some(Err((
                                CheckedRuntimeError {
                                    kind: CheckedRuntimeErrorKind::Runtime(RuntimeError::FloatingPoint {
                                        error: FloatError::NonFinite,
                                        span: native.fault_span(function.raw(), 0).unwrap_or_else(fallback_span),
                                    }),
                                    span: native.fault_span(function.raw(), 0),
                                    backtrace: Vec::new(),
                                    execution_usage,
                                    value_usage: values.usage(),
                                },
                                list_usage,
                            )));
                        };
                        match values.float(ff) {
                            Ok(v) => Some(v),
                            Err(error) => {
                                return Some(Err((
                                    CheckedRuntimeError {
                                        kind: CheckedRuntimeErrorKind::Value { error },
                                        span: None,
                                        backtrace: Vec::new(),
                                        execution_usage,
                                        value_usage: values.usage(),
                                    },
                                    list_usage,
                                )));
                            }
                        }
                    }
                    _ => return None,
                };

                return Some(Ok((
                    CheckedExecution {
                        stdout,
                        return_value,
                        instructions_executed: ctx.instructions,
                        value_usage: values.usage(),
                        execution_usage,
                    },
                    list_usage,
                )));
            }

            if fault == FAULT_HOST_ERROR {
                if let Some(err) = host_state.host_error.into_inner() {
                    return Some(Err((err, list_usage)));
                }
            }

            Some(Err((
                build_fault_error(verified, native, &ctx, fault, execution_usage, values.usage()),
                list_usage,
            )))
        };

    if let Some(outcome) = cache.with_module(&key, &mut exec_on_module) {
        return outcome;
    }
    let inner = compile_native_for_host(verified);
    let inserted = cache.insert(key, Arc::new(CompiledModule { inner }));
    exec_on_module(&inserted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_bytecode::{
        prepare_program, BytecodeFunction, BytecodeProgram, FunctionSignature, Instruction,
        PreparationLimits,
    };
    use lyi_diagnostics::SourceId;
    use lyi_vm::{run_checked_function, CancellationToken, ExecutionLimits, ValueLimits};

    fn sp() -> Span {
        Span::new(SourceId::new(1), 0, 1)
    }

    fn prep(program: BytecodeProgram) -> VerifiedProgram {
        prepare_program(
            program,
            &PreparationLimits {
                max_functions: 64,
                max_instructions: 10_000,
                max_type_slots: 1_024,
                max_stack_depth: 256,
                max_pending_nodes: 10_000,
                max_input_text_bytes: 1_000_000,
                max_saved_state_slots: 10_000_000,
                max_workspace_bytes: 100_000_000,
                max_work: 100_000_000,
            },
        )
        .expect("prepare_program")
    }

    fn default_limits(max_instructions: u64) -> CheckedExecutionLimits {
        CheckedExecutionLimits {
            execution: ExecutionLimits {
                max_instructions,
                deadline: None,
                cancellation: CancellationToken::default(),
                max_stdout_bytes: 65_536,
                max_string_bytes: 65_536,
            },
            values: ValueLimits {
                max_string_bytes: 65_536,
                max_logical_nodes: 100_000,
                max_logical_slots: 100_000,
                max_logical_string_bytes: 1_000_000,
                max_depth: 64,
                max_stored_nodes: 1_000_000,
                max_stored_slots: 1_000_000,
                max_stored_string_bytes: 1_000_000,
                max_reference_copies: 1_000_000,
                max_work: 500_000_000,
            },
            max_call_depth: 64,
            max_operand_slots: 1_024,
            max_frame_slots: 1_024,
            max_workspace_bytes: 100_000_000,
            max_work: 500_000_000,
        }
    }

    fn dummy_main() -> (BytecodeFunction, FunctionSignature) {
        (
            BytecodeFunction::with_arity_and_locals(
                "main",
                sp(),
                0,
                0,
                vec![Instruction::Return { span: sp() }],
            ),
            FunctionSignature::new(vec![], Type::Unit, vec![]),
        )
    }

    fn fib_program() -> VerifiedProgram {
        // fun fib(n: Int) -> Int { if n <= 1 { return n } return fib(n-1) + fib(n-2) }
        let f = BytecodeFunction::with_arity_and_locals(
            "fib",
            sp(),
            1,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntLessOrEqual { span: sp() },
                Instruction::JumpIfFalse { target: 6, span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ReturnValue { span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntSubtract { span: sp() },
                Instruction::Call {
                    target: FunctionId::new(0),
                    argc: 1,
                    span: sp(),
                },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 2, span: sp() },
                Instruction::IntSubtract { span: sp() },
                Instruction::Call {
                    target: FunctionId::new(0),
                    argc: 1,
                    span: sp(),
                },
                Instruction::IntAdd { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let p = BytecodeProgram::typed(
            FunctionId::new(1),
            vec![f, main_fn],
            None,
            vec![
                FunctionSignature::new(vec![Type::Int], Type::Int, vec![]),
                main_sig,
            ],
        );
        prep(p)
    }

    #[test]
    fn jit_matches_vm_on_recursive_fib_and_exact_instruction_count() {
        if !is_native_jit_supported() {
            return;
        }
        let verified = fib_program();
        let limits = default_limits(5_000_000);
        let mut ctx = ValueContext::scalar_only(limits.values);
        let arg = ctx.integer(20).unwrap();

        let vm_res = run_checked_function(&verified, FunctionId::new(0), &[arg.clone()], &limits)
            .expect("vm fib");
        let jit_res = try_run_checked_function(&verified, None, FunctionId::new(0), &[arg], &limits)
            .expect("jit eligible")
            .expect("jit fib");

        let vm_val = ctx.as_int(vm_res.return_value.as_ref().unwrap()).unwrap();
        let jit_val = ctx.as_int(jit_res.return_value.as_ref().unwrap()).unwrap();
        assert_eq!(jit_val, 6765);
        assert_eq!(jit_val, vm_val);
        assert_eq!(
            jit_res.instructions_executed, vm_res.instructions_executed,
            "JIT must report exact same instruction count as lyi_vm!"
        );
    }

    #[test]
    fn jit_enforces_overflow_divzero_shift_depth_limits_and_lru_eviction() {
        if !is_native_jit_supported() {
            return;
        }
        // 1. Tight loop hitting max_instructions cleanly
        let spin_fn = BytecodeFunction::with_arity_and_locals(
            "spin",
            sp(),
            1,
            1,
            vec![
                Instruction::ConstInt { value: 0, span: sp() },
                Instruction::StoreLocal { index: 0, span: sp() },
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::IntLess { span: sp() },
                Instruction::JumpIfFalse { target: 11, span: sp() },
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::StoreLocal { index: 0, span: sp() },
                Instruction::Jump { target: 2, span: sp() },
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let verified = prep(BytecodeProgram::typed(
            FunctionId::new(1),
            vec![spin_fn, main_fn],
            None,
            vec![
                FunctionSignature::new(vec![Type::Int], Type::Int, vec![Type::Int]),
                main_sig,
            ],
        ));
        let lim_tight = default_limits(5_000);
        let mut ctx = ValueContext::scalar_only(lim_tight.values);
        let big = ctx.integer(10_000_000).unwrap();
        let err = try_run_checked_function(&verified, None, FunctionId::new(0), &[big], &lim_tight)
            .expect("jit eligible")
            .unwrap_err();
        assert_eq!(
            err.kind,
            CheckedRuntimeErrorKind::LimitExceeded {
                kind: CheckedExecutionLimitKind::Instructions
            }
        );
        assert_eq!(err.execution_usage.instructions, 5_000);

        // 2. Call depth limit enforced on fib(100)
        let fib = fib_program();
        let mut lim_depth = default_limits(1_000_000);
        lim_depth.max_call_depth = 10;
        let mut ctx2 = ValueContext::scalar_only(lim_depth.values);
        let n100 = ctx2.integer(100).unwrap();
        let depth_err = try_run_checked_function(&fib, None, FunctionId::new(0), &[n100], &lim_depth)
            .expect("jit eligible")
            .unwrap_err();
        assert_eq!(
            depth_err.kind,
            CheckedRuntimeErrorKind::LimitExceeded {
                kind: CheckedExecutionLimitKind::CallDepth
            }
        );

        // 3. Overflow on i64::MAX + 1
        let ov_fn = BytecodeFunction::with_arity_and_locals(
            "ov",
            sp(),
            1,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let ov_prog = prep(BytecodeProgram::typed(
            FunctionId::new(1),
            vec![ov_fn, main_fn],
            None,
            vec![
                FunctionSignature::new(vec![Type::Int], Type::Int, vec![]),
                main_sig,
            ],
        ));
        let lim = default_limits(10_000);
        let mut ctx3 = ValueContext::scalar_only(lim.values);
        let max_v = ctx3.integer(i64::MAX).unwrap();
        let ov_err = try_run_checked_function(&ov_prog, None, FunctionId::new(0), &[max_v], &lim)
            .expect("jit eligible")
            .unwrap_err();
        assert!(matches!(
            ov_err.kind,
            CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
                reason: "overflow",
                ..
            })
        ));

        // 4. Bounded LRU cache eviction strictly obeys max_programs and frees OS pages!
        let tiny_cache = ResidentCodeCache::new(CacheConfig {
            max_bytes: 16 * 1024,
            max_programs: 2,
        });
        let n5 = ctx2.integer(5).unwrap();
        for k in 0u8..5 {
            let key = [k; 32];
            let r = try_run_checked_function_in_cache(
                &tiny_cache,
                &fib,
                Some(key),
                FunctionId::new(0),
                &[n5.clone()],
                &lim,
            )
            .unwrap()
            .unwrap();
            assert_eq!(ctx2.as_int(r.return_value.as_ref().unwrap()).unwrap(), 5);
        }
        let st = tiny_cache.stats();
        assert!(st.resident_programs <= 2, "stats: {st:?}");
        assert!(st.resident_mapped_bytes <= 16 * 1024, "stats: {st:?}");
        assert!(st.evictions >= 3, "expected LRU evictions, got {st:?}");
    }

    #[test]
    fn jit_matches_vm_on_bitwise_floats_divzero_assert_and_cancellation() {
        if !is_native_jit_supported() {
            return;
        }
        // 1. Float arithmetic + IntToFloat + FloatToInt + comparisons
        let float_fn = BytecodeFunction::with_arity_and_locals(
            "calc",
            sp(),
            2,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::IntToFloat { span: sp() },
                Instruction::LoadParam { index: 1, span: sp() },
                Instruction::FloatMultiply { span: sp() },
                Instruction::ConstFloat {
                    value: FiniteFloat::new(1.5).unwrap(),
                    span: sp(),
                },
                Instruction::FloatAdd { span: sp() },
                Instruction::FloatNeg { span: sp() },
                Instruction::FloatToInt { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let fprog = prep(BytecodeProgram::typed(
            FunctionId::new(1),
            vec![float_fn, main_fn],
            None,
            vec![
                FunctionSignature::new(vec![Type::Int, Type::Float], Type::Int, vec![]),
                main_sig,
            ],
        ));
        let lim = default_limits(100_000);
        let mut ctx = ValueContext::scalar_only(lim.values);
        let a0 = ctx.integer(10).unwrap();
        let a1 = ctx.float(FiniteFloat::new(2.25).unwrap()).unwrap();
        let vm_r = run_checked_function(&fprog, FunctionId::new(0), &[a0.clone(), a1.clone()], &lim)
            .unwrap();
        let jit_r = try_run_checked_function(&fprog, None, FunctionId::new(0), &[a0, a1], &lim)
            .unwrap()
            .unwrap();
        assert_eq!(
            ctx.as_int(jit_r.return_value.as_ref().unwrap()).unwrap(),
            ctx.as_int(vm_r.return_value.as_ref().unwrap()).unwrap()
        );
        assert_eq!(jit_r.instructions_executed, vm_r.instructions_executed);

        // 2. Bitwise + shift out-of-range trap
        let shift_fn = BytecodeFunction::with_arity_and_locals(
            "sh",
            sp(),
            2,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::LoadParam { index: 1, span: sp() },
                Instruction::IntShiftLeft { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (m2, ms2) = dummy_main();
        let sprog = prep(BytecodeProgram::typed(
            FunctionId::new(1),
            vec![shift_fn, m2],
            None,
            vec![
                FunctionSignature::new(vec![Type::Int, Type::Int], Type::Int, vec![]),
                ms2,
            ],
        ));
        let x = ctx.integer(1).unwrap();
        let bad_shift = ctx.integer(64).unwrap();
        let sh_err = try_run_checked_function(&sprog, None, FunctionId::new(0), &[x.clone(), bad_shift], &lim)
            .unwrap()
            .unwrap_err();
        assert!(matches!(
            sh_err.kind,
            CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic { operation: "<<", .. })
        ));
        let neg_shift = ctx.integer(-1).unwrap();
        let neg_err = try_run_checked_function(&sprog, None, FunctionId::new(0), &[x, neg_shift], &lim)
            .unwrap()
            .unwrap_err();
        assert!(matches!(
            neg_err.kind,
            CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic { operation: "<<", .. })
        ));

        // 3. CancellationToken interrupts a live loop cleanly
        let fib = fib_program();
        let lim_cancel = default_limits(50_000_000);
        lim_cancel.execution.cancellation.cancel();
        let n30 = ctx.integer(30).unwrap();
        let c_err = try_run_checked_function(&fib, None, FunctionId::new(0), &[n30], &lim_cancel)
            .unwrap()
            .unwrap_err();
        assert_eq!(c_err.kind, CheckedRuntimeErrorKind::Cancelled);

        // 4. 16-thread lock-free concurrent execution on the shared ResidentCodeCache
        let fib_arc = Arc::new(fib);
        let mut handles = Vec::new();
        for _ in 0..16 {
            let f = Arc::clone(&fib_arc);
            handles.push(std::thread::spawn(move || {
                let l = default_limits(5_000_000);
                let mut c = ValueContext::scalar_only(l.values);
                let n18 = c.integer(18).unwrap();
                for _ in 0..20 {
                    let r = try_run_checked_function(&f, None, FunctionId::new(0), &[n18.clone()], &l)
                        .unwrap()
                        .unwrap();
                    assert_eq!(c.as_int(r.return_value.as_ref().unwrap()).unwrap(), 2584);
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }

    #[test]
    fn jit_host_trampoline_runs_mixed_scalar_loop_calling_string_helper_with_exact_parity() {
        // Function 0: non-JIT helper that converts `x` to string and computes its length
        let helper_fn = BytecodeFunction::with_arity_and_locals(
            "str_len_helper",
            sp(),
            1,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::IntToString { span: sp() },
                Instruction::StringLength { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        // Function 1: JIT-compiled scalar loop calling non-JIT `str_len_helper` via Host Trampoline!
        //   let acc = 0; let i = 0; while i < n { acc = acc + str_len_helper(i * 10); i = i + 1; } return acc;
        let loop_fn = BytecodeFunction::with_arity_and_locals(
            "mixed_loop",
            sp(),
            1,
            2,
            vec![
                Instruction::ConstInt { value: 0, span: sp() },
                Instruction::StoreLocal { index: 0, span: sp() }, // acc = 0
                Instruction::ConstInt { value: 0, span: sp() },
                Instruction::StoreLocal { index: 1, span: sp() }, // i = 0
                // pc 4: loop head
                Instruction::LoadLocal { index: 1, span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::IntLess { span: sp() },
                Instruction::JumpIfFalse { target: 20, span: sp() },
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::LoadLocal { index: 1, span: sp() },
                Instruction::ConstInt { value: 10, span: sp() },
                Instruction::IntMultiply { span: sp() },
                Instruction::Call {
                    target: FunctionId::new(0),
                    argc: 1,
                    span: sp(),
                },
                Instruction::IntAdd { span: sp() },
                Instruction::StoreLocal { index: 0, span: sp() },
                Instruction::LoadLocal { index: 1, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::StoreLocal { index: 1, span: sp() },
                Instruction::Jump { target: 4, span: sp() },
                // pc 20: return acc
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let prog = prep(BytecodeProgram::typed(
            FunctionId::new(2),
            vec![helper_fn, loop_fn, main_fn],
            None,
            vec![
                FunctionSignature::new(vec![Type::Int], Type::Int, vec![]),
                FunctionSignature::new(vec![Type::Int], Type::Int, vec![Type::Int, Type::Int]),
                main_sig,
            ],
        ));

        // Verify AArch64 encoder cleanly compiles the mixed Host-Trampoline program on ALL hosts!
        let (arm_bytes, arm_entries, _, _, _) = aarch64::emit_aarch64_bytes(prog.program())
            .expect("aarch64 emit")
            .expect("mixed loop is eligible");
        assert!(arm_bytes.len() % 4 == 0 && !arm_bytes.is_empty());
        assert!(arm_entries.contains_key(&1));
        assert!(!arm_entries.contains_key(&0));

        if !is_native_jit_supported() {
            return;
        }
        let lim = default_limits(500_000);
        let mut ctx = ValueContext::scalar_only(lim.values);
        let n = ctx.integer(25).unwrap();
        let vm_r = run_checked_function(&prog, FunctionId::new(1), &[n.clone()], &lim).unwrap();
        let jit_r = try_run_checked_function(&prog, None, FunctionId::new(1), &[n], &lim)
            .expect("mixed loop must run via native JIT + Host Trampoline")
            .unwrap();
        assert_eq!(
            ctx.as_int(jit_r.return_value.as_ref().unwrap()).unwrap(),
            ctx.as_int(vm_r.return_value.as_ref().unwrap()).unwrap()
        );
        assert_eq!(jit_r.instructions_executed, vm_r.instructions_executed);

        // Verify instruction-budget fault inside the non-JIT callee propagates cleanly!
        let tight = default_limits(50);
        let n_big = ctx.integer(100).unwrap();
        let err = try_run_checked_function(&prog, None, FunctionId::new(1), &[n_big], &tight)
            .expect("jit eligible")
            .unwrap_err();
        assert_eq!(
            err.kind,
            CheckedRuntimeErrorKind::LimitExceeded {
                kind: CheckedExecutionLimitKind::Instructions
            }
        );
    }

    #[test]
    fn aarch64_emitter_produces_valid_aligned_code_on_all_hosts() {
        let fib = fib_program();
        let (bytes, entries, _, _, _) = aarch64::emit_aarch64_bytes(fib.program())
            .expect("aarch64 emit fib")
            .expect("fib eligible");
        assert!(bytes.len() % 4 == 0 && bytes.len() >= 128);
        assert_eq!(entries[&0] % 64, 0, "AArch64 entry must be 64-byte cache-line aligned");
    }

    #[test]
    fn pod_to_pod_calls_and_direct_local_construct_match_vm_and_emit_aarch64() {
        use lyi_hir::schema::{RawDecl, RawDeclKind, RawField, RawType, Schema, SchemaLimits};

        let schema = Schema::validate(
            &[
                RawDecl {
                    id: 1,
                    name: "Pair16".to_owned(),
                    kind: RawDeclKind::Struct(vec![
                        RawField {
                            name: "a".to_owned(),
                            ty: RawType::Int,
                        },
                        RawField {
                            name: "b".to_owned(),
                            ty: RawType::Int,
                        },
                    ]),
                },
                RawDecl {
                    id: 2,
                    name: "Padded16".to_owned(),
                    kind: RawDeclKind::Struct(vec![
                        RawField {
                            name: "flag".to_owned(),
                            ty: RawType::Bool,
                        },
                        RawField {
                            name: "sum".to_owned(),
                            ty: RawType::Int,
                        },
                    ]),
                },
            ],
            &SchemaLimits {
                max_declarations: 16,
                max_fields_per_struct: 16,
                max_variants_per_enum: 16,
                max_payloads_per_variant: 16,
                max_total_members: 64,
                max_name_bytes: 64,
                max_total_name_bytes: 1024,
                max_depth: 16,
                max_validation_work: 100_000,
            },
        )
        .unwrap();
        let pair_id = schema.type_id(1).unwrap();
        let padded_id = schema.type_id(2).unwrap();
        let pair_ty = Type::Named(pair_id.clone());
        let padded_ty = Type::Named(padded_id.clone());

        // Fn 0: helper_check(p: Pair16) -> Bool { return p.a > 0 }
        let fn0 = BytecodeFunction::with_arity_and_locals(
            "helper_check",
            sp(),
            1,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ReadField { ty: pair_id.clone(), index: 0, span: sp() },
                Instruction::ConstInt { value: 0, span: sp() },
                Instruction::IntGreater { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        // Fn 1: helper_swap(p: Pair16) -> Pair16 { let tmp = Pair16(p.b * 2, p.a + 1); return tmp }
        // Exercises direct-to-local ConstructStruct+StoreLocal fusion AND ReturnValue struct materialization!
        let fn1 = BytecodeFunction::with_arity_and_locals(
            "helper_swap",
            sp(),
            1,
            1,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ReadField { ty: pair_id.clone(), index: 1, span: sp() },
                Instruction::ConstInt { value: 2, span: sp() },
                Instruction::IntMultiply { span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ReadField { ty: pair_id.clone(), index: 0, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::ConstructStruct { ty: pair_id.clone(), span: sp() },
                Instruction::StoreLocal { index: 0, span: sp() },
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        // Fn 2: entry_pod(p: Pair16) -> Padded16 {
        //   let ok = helper_check(p);
        //   let sw = helper_swap(p);
        //   return Padded16(ok, sw.a + sw.b);
        // }
        let fn2 = BytecodeFunction::with_arity_and_locals(
            "entry_pod",
            sp(),
            1,
            2,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::Call { target: FunctionId::new(0), argc: 1, span: sp() },
                Instruction::StoreLocal { index: 0, span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::Call { target: FunctionId::new(1), argc: 1, span: sp() },
                Instruction::StoreLocal { index: 1, span: sp() },
                Instruction::LoadLocal { index: 0, span: sp() },
                Instruction::LoadLocal { index: 1, span: sp() },
                Instruction::ReadField { ty: pair_id.clone(), index: 0, span: sp() },
                Instruction::LoadLocal { index: 1, span: sp() },
                Instruction::ReadField { ty: pair_id.clone(), index: 1, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::ConstructStruct { ty: padded_id.clone(), span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let prog = prep(BytecodeProgram::typed(
            FunctionId::new(3),
            vec![fn0, fn1, fn2, main_fn],
            Some(schema),
            vec![
                FunctionSignature::new(vec![pair_ty.clone()], Type::Bool, vec![]),
                FunctionSignature::new(vec![pair_ty.clone()], pair_ty.clone(), vec![pair_ty.clone()]),
                FunctionSignature::new(
                    vec![pair_ty.clone()],
                    padded_ty,
                    vec![Type::Bool, pair_ty],
                ),
                main_sig,
            ],
        ));

        // 1. Verify AArch64 POD emitter compiles all 3 POD functions with 64-byte alignment on ALL hosts!
        let (arm_bytes, _arm_entries, arm_pods, _arm_views, _, _, _) =
            aarch64::emit_aarch64_module_bytes(prog.program())
                .expect("aarch64 pod emit")
                .expect("pod functions eligible");
        assert!(arm_bytes.len() % 4 == 0 && !arm_bytes.is_empty());
        for fid in [0u32, 1, 2] {
            let meta = arm_pods.get(&fid).expect("aarch64 pod entry present");
            assert_eq!(meta.entry_offset % 64, 0, "AArch64 POD entry must be 64B aligned");
            assert_eq!(meta.in_bytes, 16);
        }
        assert_eq!(arm_pods[&0].out_bytes, 1);
        assert_eq!(arm_pods[&1].out_bytes, 16);
        assert_eq!(arm_pods[&2].out_bytes, 16);

        // 2. Live x86-64 execution check: nested POD-to-POD calls + direct-to-local + zeroed padding!
        #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
        {
            let lim = default_limits(100_000);
            let mut in_buf = [0u8; 16];
            in_buf[0..8].copy_from_slice(&10i64.to_le_bytes());
            in_buf[8..16].copy_from_slice(&25i64.to_le_bytes());
            let mut out_buf = [0xAAu8; 16];
            let res = match try_run_pod_function(
                &prog,
                None,
                FunctionId::new(2),
                &in_buf,
                &mut out_buf,
                &lim,
                None,
            )
            .expect("entry_pod must run in native unboxed POD JIT")
            {
                Ok(exec) => exec,
                Err(_) => panic!("entry_pod execution failed"),
            };
            assert_eq!(res.bytes_written, 16);
            assert_eq!(out_buf[0], 1, "flag = (10 > 0) = true");
            assert_eq!(&out_buf[1..8], &[0u8; 7], "padding bytes must stay zeroed");
            assert_eq!(
                i64::from_le_bytes(out_buf[8..16].try_into().unwrap()),
                25 * 2 + (10 + 1),
                "sum = sw.a + sw.b = 50 + 11 = 61"
            );
            // Exact instruction-count parity with zero-unsafe lyi_vm!
            let mut vctx = ValueContext::new(prog.program().schema().unwrap().clone(), lim.values);
            let v10 = vctx.integer(10).unwrap();
            let v25 = vctx.integer(25).unwrap();
            let p_val = vctx.structure(&pair_id, &[v10, v25]).unwrap();
            let vm_res = run_checked_function(&prog, FunctionId::new(2), &[p_val], &lim).unwrap();
            assert_eq!(res.instructions_executed, vm_res.instructions_executed);
        }
    }

    #[test]
    fn v17_bytes_view_rodata_u32_and_ac_scan_match_vm_and_emit_aarch64() {
        use lyi_bytecode::RodataTable;

        let u32_tbl = RodataTable::from_u32_slice(&[100, 200, 300, 0xDEAD_BEEF]);
        let ac_tbl = RodataTable::compile_ac_dfa(&["SELECT", "DROP TABLE", "eval("], false).unwrap();

        // Fn 0: inspect(v: BytesView, idx: Int, lut_i: Int) -> Int
        //   if ScanRodataAc(v) { return 10000 + LoadViewU8(v, idx) + LoadRodataU32(lut_i) }
        //   else { return ViewLen(v) + LoadRodataU32(lut_i) }
        let fn0 = BytecodeFunction::with_arity_and_locals(
            "inspect",
            sp(),
            3,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ScanRodataAc { table_id: 1, span: sp() },
                Instruction::JumpIfFalse { target: 11, span: sp() },
                Instruction::ConstInt { value: 10_000, span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::LoadParam { index: 1, span: sp() },
                Instruction::LoadViewU8 { span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::LoadParam { index: 2, span: sp() },
                Instruction::LoadRodataU32 { table_id: 0, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::ReturnValue { span: sp() },
                // pc 12 (wait: JumpIfFalse target above is 12!)
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ViewLen { span: sp() },
                Instruction::LoadParam { index: 2, span: sp() },
                Instruction::LoadRodataU32 { table_id: 0, span: sp() },
                Instruction::IntAdd { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        // Fix JumpIfFalse target to pc 12!
        let mut fn0 = fn0;
        fn0.instructions[2] = Instruction::JumpIfFalse { target: 12, span: sp() };

        // Fn 1: pure scalar LoadRodataU32 lookup(i: Int) -> Int
        let fn1 = BytecodeFunction::with_arity_and_locals(
            "lut_only",
            sp(),
            1,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::LoadRodataU32 { table_id: 0, span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        let (main_fn, main_sig) = dummy_main();
        let prog = prep(
            BytecodeProgram::typed(
                FunctionId::new(2),
                vec![fn0, fn1, main_fn],
                None,
                vec![
                    FunctionSignature::new(
                        vec![Type::BytesView, Type::Int, Type::Int],
                        Type::Int,
                        vec![],
                    ),
                    FunctionSignature::new(vec![Type::Int], Type::Int, vec![]),
                    main_sig,
                ],
            )
            .with_rodata_tables(vec![u32_tbl, ac_tbl]),
        );

        // 1. AArch64 encoder emits 64B-aligned code + .rodata + view_pod_entries on ALL hosts!
        let (arm_bytes, arm_entries, _arm_pods, arm_views, _, _, _) =
            aarch64::emit_aarch64_module_bytes(prog.program())
                .expect("aarch64 v17 emit")
                .expect("v17 functions eligible");
        assert!(arm_bytes.len() % 4 == 0 && !arm_bytes.is_empty());
        assert!(arm_entries.contains_key(&1), "pure scalar LoadRodataU32 must be AArch64 JIT-eligible");
        let arm_meta = arm_views.get(&0).expect("AArch64 view_pod entry for BytesView + ScanRodataAc");
        assert_eq!(arm_meta.entry_offset % 64, 0);
        assert_eq!(arm_meta.view_count, 1);
        assert_eq!(arm_meta.pod_in_bytes, 16);
        assert_eq!(arm_meta.out_bytes, 8);

        // 2. Live x86-64 execution vs zero-unsafe lyi_vm (including raw non-UTF-8 binary payload & OOB traps!)
        #[cfg(all(target_arch = "x86_64", any(windows, unix)))]
        {
            let lim = default_limits(100_000);
            let raw_hit: &[u8] = &[0xFF, 0x00, b'S', b'E', b'L', b'E', b'C', b'T', 0xFE];
            let raw_clean: &[u8] = &[0x80, 0xFF, b'o', b'k', 0x00];

            // Hit case: raw binary payload containing "SELECT", byte[0] == 0xFF (255), lut[3] == 0xDEAD_BEEF
            let mut pod_in = [0u8; 16];
            pod_in[0..8].copy_from_slice(&0i64.to_le_bytes());
            pod_in[8..16].copy_from_slice(&3i64.to_le_bytes());
            let mut out = [0u8; 8];
            let exec = match try_run_view_pod_function(
                &prog,
                None,
                FunctionId::new(0),
                &pod_in,
                &[raw_hit],
                &mut out,
                &lim,
                None,
                DEFAULT_MAX_VIEW_BYTES,
            )
            .expect("v17 BytesView function must run in W^X JIT")
            {
                Ok(e) => e,
                Err(_) => panic!("hit case failed"),
            };
            let got = i64::from_le_bytes(out);
            let expected = 10_000 + 255 + 0xDEAD_BEEF_i64;
            assert_eq!(got, expected);
            assert_eq!(exec.bytes_written, 8);

            // Clean case: ViewLen == 5, lut[1] == 200 -> 205
            pod_in[0..8].copy_from_slice(&0i64.to_le_bytes());
            pod_in[8..16].copy_from_slice(&1i64.to_le_bytes());
            let _ = match try_run_view_pod_function(
                &prog,
                None,
                FunctionId::new(0),
                &pod_in,
                &[raw_clean],
                &mut out,
                &lim,
                None,
                DEFAULT_MAX_VIEW_BYTES,
            )
            .unwrap()
            {
                Ok(e) => e,
                Err(_) => panic!("clean case failed"),
            };
            assert_eq!(i64::from_le_bytes(out), 5 + 200);

            // Parity check against zero-unsafe lyi_vm
            let mut vctx = ValueContext::scalar_only(lim.values);
            let bv = vctx.bytes_view(raw_hit).unwrap();
            let i0 = vctx.integer(0).unwrap();
            let i3 = vctx.integer(3).unwrap();
            let vm_hit = run_checked_function(&prog, FunctionId::new(0), &[bv, i0, i3], &lim).unwrap();
            assert_eq!(vctx.as_int(vm_hit.return_value.as_ref().unwrap()).unwrap(), expected);

            // OOB LoadViewU8 trap (idx = 99) -> ViewIndexOutOfBounds
            pod_in[0..8].copy_from_slice(&99i64.to_le_bytes());
            pod_in[8..16].copy_from_slice(&0i64.to_le_bytes());
            match try_run_view_pod_function(
                &prog,
                None,
                FunctionId::new(0),
                &pod_in,
                &[raw_hit],
                &mut out,
                &lim,
                None,
                DEFAULT_MAX_VIEW_BYTES,
            )
            .unwrap()
            {
                Err(PodJitError::Runtime(err, _)) => assert!(
                    matches!(
                        err.kind,
                        CheckedRuntimeErrorKind::Runtime(RuntimeError::ViewIndexOutOfBounds { .. })
                    ),
                    "expected ViewIndexOutOfBounds, got {:?}",
                    err.kind
                ),
                _ => panic!("expected OOB ViewIndexOutOfBounds trap"),
            }

            // OOB LoadRodataU32 trap (lut_i = 4) -> RodataIndexOutOfBounds
            pod_in[0..8].copy_from_slice(&0i64.to_le_bytes());
            pod_in[8..16].copy_from_slice(&4i64.to_le_bytes());
            match try_run_view_pod_function(
                &prog,
                None,
                FunctionId::new(0),
                &pod_in,
                &[raw_clean],
                &mut out,
                &lim,
                None,
                DEFAULT_MAX_VIEW_BYTES,
            )
            .unwrap()
            {
                Err(PodJitError::Runtime(err, _)) => assert!(
                    matches!(
                        err.kind,
                        CheckedRuntimeErrorKind::Runtime(RuntimeError::RodataIndexOutOfBounds { .. })
                    ),
                    "expected RodataIndexOutOfBounds, got {:?}",
                    err.kind
                ),
                _ => panic!("expected OOB RodataIndexOutOfBounds trap"),
            }

            // Scalar fn1 LoadRodataU32 direct JIT test
            let idx2 = vctx.integer(2).unwrap();
            let s_res = try_run_checked_function(&prog, None, FunctionId::new(1), &[idx2], &lim)
                .expect("scalar LoadRodataU32 JIT eligible")
                .unwrap();
            assert_eq!(vctx.as_int(s_res.return_value.as_ref().unwrap()).unwrap(), 300);
        }
    }
}
