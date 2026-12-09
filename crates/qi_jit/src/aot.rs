//! Native Ahead-of-Time (AOT) `.qiaot` binary artifact export and zero-compile-latency loader.
//!
//! Compiles verified scalar-closed Qi functions into a deterministic, position-independent
//! machine-code artifact sealed with a FIPS 180-4 SHA-256 digest and optional C99 header.
//!
//! Safety invariants preserved at runtime (`LoadedAotModule::invoke`):
//! - Integrity verification (magic, format version, target ABI, alignment, SHA-256) before mapping W^X RX pages.
//! - Zero cold JIT compile overhead: maps pre-emitted PIC bytes directly into `ExecutableBuffer`.
//! - Exact cooperative `max_instructions`, `CancellationToken`, `Instant` deadline, `max_call_depth`,
//!   checked integer arithmetic, finite floats, assertions, and structured fault backtraces.

use std::time::Instant;

use lyi_bytecode::{FunctionId, Type, VerifiedProgram};
use lyi_diagnostics::{SourceId, Span};
use lyi_hir::{FiniteFloat, FloatError};
use lyi_vm::{
    CheckedExecution, CheckedExecutionLimitKind, CheckedExecutionLimits, CheckedExecutionUsage,
    CheckedRuntimeError, CheckedRuntimeErrorKind, CheckedValue, RuntimeError, RuntimeStackFrame,
    ValueContext, ValueUsage,
};

use crate::aarch64::emit_aarch64_bytes_for_set;
use crate::memory::ExecutableBuffer;
#[cfg(any(windows, unix))]
use crate::x86_64::emit_x86_64_bytes_for_set;
use crate::x86_64::{
    find_standalone_aot_functions, JitContext, FAULT_ASSERT_FAILED, FAULT_CALL_DEPTH,
    FAULT_CANCELLED, FAULT_DEADLINE, FAULT_DIV_ZERO, FAULT_FLOAT_DIV_ZERO, FAULT_FLOAT_NON_FINITE,
    FAULT_FLOAT_OUT_OF_RANGE, FAULT_INT_OVERFLOW, FAULT_LIMIT_INSTRUCTIONS, FAULT_NONE,
    FAULT_SHIFT_RANGE, OP_ADD, OP_DIV, OP_MUL, OP_NEG, OP_SHL, OP_SHR, OP_SUB,
};

pub const AOT_MAGIC: &[u8; 8] = b"QIAOT01\0";
pub const AOT_FORMAT_VERSION: u16 = 1;
pub const MAX_AOT_CODE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_AOT_EXPORTS: usize = 4096;

/// Target CPU architecture and calling convention encoded in a `.qiaot` artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum AotTarget {
    X86_64Windows = 1,
    X86_64Unix = 2,
    AArch64Unix = 3,
}

impl AotTarget {
    pub fn host() -> Option<Self> {
        #[cfg(all(target_arch = "x86_64", windows))]
        {
            Some(Self::X86_64Windows)
        }
        #[cfg(all(target_arch = "x86_64", unix))]
        {
            Some(Self::X86_64Unix)
        }
        #[cfg(all(target_arch = "aarch64", unix))]
        {
            Some(Self::AArch64Unix)
        }
        #[cfg(not(any(
            all(target_arch = "x86_64", any(windows, unix)),
            all(target_arch = "aarch64", unix)
        )))]
        {
            None
        }
    }

    pub fn from_u16(tag: u16) -> Option<Self> {
        match tag {
            1 => Some(Self::X86_64Windows),
            2 => Some(Self::X86_64Unix),
            3 => Some(Self::AArch64Unix),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::X86_64Windows => "x86_64-windows-win64",
            Self::X86_64Unix => "x86_64-unix-sysv64",
            Self::AArch64Unix => "aarch64-unix-aapcs64",
        }
    }
}

/// Scalar type tag serialized inside `.qiaot` export tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum AotScalarType {
    Unit = 0,
    Int = 1,
    Bool = 2,
    Float = 3,
}

impl AotScalarType {
    fn from_lyi(ty: &Type) -> Result<Self, String> {
        match ty {
            Type::Unit => Ok(Self::Unit),
            Type::Int => Ok(Self::Int),
            Type::Bool => Ok(Self::Bool),
            Type::Float => Ok(Self::Float),
            other => Err(format!("non-scalar type `{other:?}` is not AOT-exportable")),
        }
    }

    fn from_u8(tag: u8) -> Result<Self, String> {
        match tag {
            0 => Ok(Self::Unit),
            1 => Ok(Self::Int),
            2 => Ok(Self::Bool),
            3 => Ok(Self::Float),
            _ => Err(format!("invalid AOT scalar type tag {tag}")),
        }
    }

    pub fn c_type(self) -> &'static str {
        match self {
            Self::Unit => "void",
            Self::Int => "int64_t",
            Self::Bool => "bool",
            Self::Float => "double",
        }
    }

    pub fn qi_name(self) -> &'static str {
        match self {
            Self::Unit => "Unit",
            Self::Int => "Int",
            Self::Bool => "Bool",
            Self::Float => "Float",
        }
    }
}

/// One exported native function entry in a `.qiaot` artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AotExport {
    pub fn_id: u32,
    pub name: String,
    pub entry_offset: u32,
    pub param_types: Vec<AotScalarType>,
    pub return_type: AotScalarType,
}

/// Verified in-memory representation of a `.qiaot` Native AOT artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AotArtifact {
    pub target: AotTarget,
    pub exports: Vec<AotExport>,
    pub code: Vec<u8>,
    pub sha256_hex: String,
}

impl AotArtifact {
    /// Encodes the artifact into a deterministic binary `.qiaot` image sealed with SHA-256.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(64 + self.exports.len() * 32 + self.code.len() + 32);
        out.extend_from_slice(AOT_MAGIC);
        out.extend_from_slice(&AOT_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&(self.target as u16).to_le_bytes());
        out.extend_from_slice(&(self.exports.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.code.len() as u32).to_le_bytes());

        for exp in &self.exports {
            out.extend_from_slice(&exp.fn_id.to_le_bytes());
            out.extend_from_slice(&exp.entry_offset.to_le_bytes());
            let name_bytes = exp.name.as_bytes();
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(name_bytes);
            out.push(exp.return_type as u8);
            out.extend_from_slice(&(exp.param_types.len() as u16).to_le_bytes());
            for &pt in &exp.param_types {
                out.push(pt as u8);
            }
        }

        out.extend_from_slice(&self.code);
        let digest = sha256_bytes(&out);
        out.extend_from_slice(&digest);
        out
    }

    /// Decodes and strictly validates magic, version, target, alignment, and SHA-256 digest.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 20 + 32 {
            return Err("truncated .qiaot artifact".to_owned());
        }
        if &bytes[0..8] != AOT_MAGIC {
            return Err("invalid .qiaot magic header".to_owned());
        }
        let body_len = bytes.len() - 32;
        let expected_digest = &bytes[body_len..];
        let computed_digest = sha256_bytes(&bytes[..body_len]);
        if computed_digest.as_slice() != expected_digest {
            return Err("corrupted .qiaot artifact: SHA-256 integrity verification failed".to_owned());
        }

        let version = u16::from_le_bytes([bytes[8], bytes[9]]);
        if version != AOT_FORMAT_VERSION {
            return Err(format!("unsupported .qiaot format version {version}"));
        }
        let target_tag = u16::from_le_bytes([bytes[10], bytes[11]]);
        let target = AotTarget::from_u16(target_tag)
            .ok_or_else(|| format!("unknown .qiaot target tag {target_tag}"))?;
        let export_count = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]) as usize;
        let code_len = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]) as usize;

        if export_count == 0 || export_count > MAX_AOT_EXPORTS {
            return Err(format!("invalid .qiaot export count {export_count}"));
        }
        if code_len == 0 || code_len > MAX_AOT_CODE_BYTES {
            return Err(format!("invalid .qiaot code length {code_len}"));
        }

        let mut pos = 20usize;
        let mut exports = Vec::with_capacity(export_count);
        for _ in 0..export_count {
            if pos + 10 > body_len {
                return Err("truncated .qiaot export entry".to_owned());
            }
            let fn_id = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap());
            let entry_offset = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap());
            let name_len = u16::from_le_bytes(bytes[pos + 8..pos + 10].try_into().unwrap()) as usize;
            pos += 10;

            if pos + name_len + 3 > body_len {
                return Err("truncated .qiaot export signature".to_owned());
            }
            let name = std::str::from_utf8(&bytes[pos..pos + name_len])
                .map_err(|_| "invalid UTF-8 function name in .qiaot".to_owned())?
                .to_owned();
            pos += name_len;
            let return_type = AotScalarType::from_u8(bytes[pos])?;
            pos += 1;
            let param_count = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
            pos += 2;
            if pos + param_count > body_len {
                return Err("truncated .qiaot parameter list".to_owned());
            }
            let mut param_types = Vec::with_capacity(param_count);
            for &tag in &bytes[pos..pos + param_count] {
                param_types.push(AotScalarType::from_u8(tag)?);
            }
            pos += param_count;

            if (entry_offset as usize) >= code_len || (entry_offset & 63) != 0 {
                return Err(format!(
                    "invalid or unaligned entry offset {entry_offset} for `{name}`"
                ));
            }
            exports.push(AotExport {
                fn_id,
                name,
                entry_offset,
                param_types,
                return_type,
            });
        }

        if pos + code_len != body_len {
            return Err(format!(
                "invalid .qiaot layout: expected {code_len} code bytes, found {}",
                body_len.saturating_sub(pos)
            ));
        }

        let code = bytes[pos..pos + code_len].to_vec();
        Ok(Self {
            target,
            exports,
            code,
            sha256_hex: to_hex(&computed_digest),
        })
    }

    pub fn find_export(&self, name: &str) -> Option<&AotExport> {
        self.exports.iter().find(|e| e.name == name)
    }

    /// Generates a C99 header describing the `.qiaot` binary layout, C ABI context,
    /// fault codes, and exported native entry offsets.
    pub fn emit_c_header(&self, module_name: &str) -> String {
        let guard: String = module_name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_uppercase()
                } else {
                    '_'
                }
            })
            .collect();
        let mut out = String::new();
        out.push_str(&format!(
            "/* Auto-generated by Qi Native AOT (`qi build --native`) */\n\
             /* Target: {} | Code bytes: {} | SHA-256: {} */\n\
             #ifndef QI_AOT_{guard}_H\n\
             #define QI_AOT_{guard}_H\n\n\
             #include <stdbool.h>\n\
             #include <stddef.h>\n\
             #include <stdint.h>\n\n\
             #ifdef __cplusplus\nextern \"C\" {{\n#endif\n\n\
             #define QI_AOT_FAULT_NONE 0u\n\
             #define QI_AOT_FAULT_LIMIT_INSTRUCTIONS 1u\n\
             #define QI_AOT_FAULT_CANCELLED 2u\n\
             #define QI_AOT_FAULT_DIV_ZERO 3u\n\
             #define QI_AOT_FAULT_INT_OVERFLOW 4u\n\
             #define QI_AOT_FAULT_SHIFT_RANGE 5u\n\
             #define QI_AOT_FAULT_ASSERT_FAILED 6u\n\
             #define QI_AOT_FAULT_CALL_DEPTH 7u\n\
             #define QI_AOT_FAULT_FLOAT_NON_FINITE 8u\n\
             #define QI_AOT_FAULT_DEADLINE 9u\n\n\
             typedef struct QiAotContext {{\n\
                 uint64_t instructions;\n\
                 uint64_t max_instructions;\n\
                 const uint8_t* host_state;\n\
                 uint64_t call_depth;\n\
                 uint64_t max_call_depth;\n\
                 uint64_t entry_rsp;\n\
                 uint64_t trap_target;\n\
                 uint64_t fault_code;\n\
                 uint64_t fault_pc;\n\
                 uint64_t fault_fn;\n\
                 int64_t return_value;\n\
                 uint64_t interrupt_fn;\n\
                 uint64_t fault_op_kind;\n\
                 uint64_t host_call_fn;\n\
             }} QiAotContext;\n\n\
             typedef uint64_t (*QiAotEntryFn)(QiAotContext* ctx, const int64_t* args);\n\n",
            self.target.as_str(),
            self.code.len(),
            self.sha256_hex
        ));

        for exp in &self.exports {
            let sym: String = exp
                .name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() {
                        c.to_ascii_uppercase()
                    } else {
                        '_'
                    }
                })
                .collect();
            let params = if exp.param_types.is_empty() {
                "void".to_owned()
            } else {
                exp.param_types
                    .iter()
                    .enumerate()
                    .map(|(i, p)| format!("{} arg{i}", p.c_type()))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            out.push_str(&format!(
                "/* Qi signature: fun {}({}) -> {} */\n\
                 #define QI_AOT_OFFSET_{sym} {}u\n\
                 #define QI_AOT_ARITY_{sym} {}u\n\n",
                exp.name,
                params,
                exp.return_type.c_type(),
                exp.entry_offset,
                exp.param_types.len()
            ));
        }

        out.push_str(&format!(
            "#ifdef __cplusplus\n}}\n#endif\n\
             #endif /* QI_AOT_{guard}_H */\n"
        ));
        out
    }
}

/// Compiles all standalone native-eligible functions in `verified` into a `.qiaot`
/// artifact for the current host CPU/ABI.
pub fn compile_to_aot(verified: &VerifiedProgram) -> Result<AotArtifact, String> {
    let target = AotTarget::host()
        .ok_or_else(|| "native AOT compilation is not supported on this host target".to_owned())?;
    compile_to_aot_for_target(verified, target)
}

/// Compiles all standalone native-eligible functions in `verified` for an explicit target.
pub fn compile_to_aot_for_target(
    verified: &VerifiedProgram,
    target: AotTarget,
) -> Result<AotArtifact, String> {
    let program = verified.program();
    let eligible = find_standalone_aot_functions(program);
    if eligible.is_empty() {
        return Err(
            "no standalone AOT-eligible scalar functions found (functions using heap strings/lists/structs run on the checked VM)".to_owned(),
        );
    }

    let emitted = match target {
        AotTarget::X86_64Windows => {
            #[cfg(windows)]
            {
                emit_x86_64_bytes_for_set(program, &eligible)
                    .map_err(|e| format!("x86-64 AOT codegen failed: {e}"))?
            }
            #[cfg(not(windows))]
            {
                return Err(
                    "x86_64-windows-win64 AOT emission must be built on a Windows host".to_owned(),
                );
            }
        }
        AotTarget::X86_64Unix => {
            #[cfg(unix)]
            {
                emit_x86_64_bytes_for_set(program, &eligible)
                    .map_err(|e| format!("x86-64 AOT codegen failed: {e}"))?
            }
            #[cfg(not(unix))]
            {
                return Err(
                    "x86_64-unix-sysv64 AOT emission must be built on a Unix host".to_owned(),
                );
            }
        }
        AotTarget::AArch64Unix => emit_aarch64_bytes_for_set(program, &eligible)
            .map_err(|e| format!("AArch64 AOT codegen failed: {e}"))?,
    };

    let Some((code, entries, _spans, return_types, param_types)) = emitted else {
        return Err("no functions emitted into AOT artifact".to_owned());
    };

    let mut exports = Vec::with_capacity(entries.len());
    for (idx, f) in program.functions.iter().enumerate() {
        let fid = idx as u32;
        if let Some(&entry_offset) = entries.get(&fid) {
            let ret = AotScalarType::from_lyi(&return_types[&fid])?;
            let mut params = Vec::with_capacity(param_types[&fid].len());
            for pt in &param_types[&fid] {
                params.push(AotScalarType::from_lyi(pt)?);
            }
            exports.push(AotExport {
                fn_id: fid,
                name: f.name.clone(),
                entry_offset: u32::try_from(entry_offset)
                    .map_err(|_| "AOT entry offset exceeds u32".to_owned())?,
                param_types: params,
                return_type: ret,
            });
        }
    }

    let mut artifact = AotArtifact {
        target,
        exports,
        code,
        sha256_hex: String::new(),
    };
    let encoded = artifact.to_bytes();
    artifact.sha256_hex = to_hex(&encoded[encoded.len() - 32..]);
    Ok(artifact)
}

/// Ready-to-run native AOT module mapped into W^X `RX` memory with zero JIT compile cost.
pub struct LoadedAotModule {
    artifact: AotArtifact,
    #[allow(dead_code)]
    buffer: ExecutableBuffer,
}

struct AotInterruptState<'a> {
    limits: &'a CheckedExecutionLimits,
}

extern "C" fn check_aot_interrupt(ctx: *mut JitContext) -> u64 {
    if ctx.is_null() {
        return FAULT_CANCELLED;
    }
    // SAFETY: `host_state` points to a stack-pinned `AotInterruptState` alive for the call.
    let state = unsafe {
        let ptr = (*ctx).host_state as *const AotInterruptState<'_>;
        if ptr.is_null() {
            return FAULT_NONE;
        }
        &*ptr
    };
    if state.limits.execution.cancellation.is_cancelled() {
        return FAULT_CANCELLED;
    }
    if let Some(deadline) = state.limits.execution.deadline {
        if Instant::now() >= deadline {
            return FAULT_DEADLINE;
        }
    }
    FAULT_NONE
}

impl LoadedAotModule {
    /// Verifies SHA-256 + target ABI and maps the pre-compiled machine code into W^X RX pages.
    pub fn load(bytes: &[u8]) -> Result<Self, String> {
        let artifact = AotArtifact::from_bytes(bytes)?;
        let host = AotTarget::host()
            .ok_or_else(|| "native AOT execution is not supported on this host".to_owned())?;
        if artifact.target != host {
            return Err(format!(
                "AOT target mismatch: artifact targets `{}`, host is `{}`",
                artifact.target.as_str(),
                host.as_str()
            ));
        }
        let buffer = ExecutableBuffer::from_code(&artifact.code)
            .map_err(|e| format!("failed to map AOT executable memory: {e}"))?;
        Ok(Self { artifact, buffer })
    }

    pub fn artifact(&self) -> &AotArtifact {
        &self.artifact
    }

    pub fn exports(&self) -> &[AotExport] {
        &self.artifact.exports
    }

    /// Executes an exported native AOT function directly on the host CPU with exact
    /// instruction limit, cooperative cancellation, deadline, and trap enforcement.
    pub fn invoke(
        &self,
        function_name: &str,
        arguments: &[CheckedValue],
        limits: &CheckedExecutionLimits,
    ) -> Result<CheckedExecution, CheckedRuntimeError> {
        let export = self.artifact.find_export(function_name).ok_or_else(|| {
            CheckedRuntimeError {
                kind: CheckedRuntimeErrorKind::Cancelled,
                span: None,
                backtrace: Vec::new(),
                execution_usage: zero_exec_usage(),
                value_usage: zero_value_usage(),
            }
        })?;
        self.invoke_export(export, arguments, limits)
    }

    pub fn invoke_export(
        &self,
        export: &AotExport,
        arguments: &[CheckedValue],
        limits: &CheckedExecutionLimits,
    ) -> Result<CheckedExecution, CheckedRuntimeError> {
        if limits.execution.cancellation.is_cancelled() {
            return Err(CheckedRuntimeError {
                kind: CheckedRuntimeErrorKind::Cancelled,
                span: None,
                backtrace: Vec::new(),
                execution_usage: zero_exec_usage(),
                value_usage: zero_value_usage(),
            });
        }
        if let Some(deadline) = limits.execution.deadline {
            if Instant::now() >= deadline {
                return Err(CheckedRuntimeError {
                    kind: CheckedRuntimeErrorKind::DeadlineExceeded,
                    span: None,
                    backtrace: Vec::new(),
                    execution_usage: zero_exec_usage(),
                    value_usage: zero_value_usage(),
                });
            }
        }
        if arguments.len() != export.param_types.len() {
            return Err(CheckedRuntimeError {
                kind: CheckedRuntimeErrorKind::Value {
                    error: lyi_vm::ValueError::TypeMismatch { index: 0 },
                },
                span: None,
                backtrace: Vec::new(),
                execution_usage: zero_exec_usage(),
                value_usage: zero_value_usage(),
            });
        }

        let mut values = ValueContext::scalar_only(limits.values);
        let mut raw_args = Vec::with_capacity(arguments.len());
        for (arg, ty) in arguments.iter().zip(export.param_types.iter()) {
            match ty {
                AotScalarType::Int => raw_args.push(values.as_int(arg).map_err(|error| {
                    CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::Value { error },
                        span: None,
                        backtrace: Vec::new(),
                        execution_usage: zero_exec_usage(),
                        value_usage: values.usage(),
                    }
                })?),
                AotScalarType::Bool => {
                    raw_args.push(i64::from(values.as_bool(arg).map_err(|error| {
                        CheckedRuntimeError {
                            kind: CheckedRuntimeErrorKind::Value { error },
                            span: None,
                            backtrace: Vec::new(),
                            execution_usage: zero_exec_usage(),
                            value_usage: values.usage(),
                        }
                    })?))
                }
                AotScalarType::Float => {
                    let ff = values.as_float(arg).map_err(|error| CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::Value { error },
                        span: None,
                        backtrace: Vec::new(),
                        execution_usage: zero_exec_usage(),
                        value_usage: values.usage(),
                    })?;
                    raw_args.push(ff.get().to_bits() as i64);
                }
                AotScalarType::Unit => raw_args.push(0),
            }
        }

        let interrupt_state = AotInterruptState { limits };
        let mut ctx = JitContext {
            instructions: 0,
            max_instructions: limits.execution.max_instructions,
            host_state: (&interrupt_state as *const AotInterruptState<'_>) as *const u8,
            call_depth: 0,
            max_call_depth: limits.max_call_depth as u64,
            entry_rsp: 0,
            trap_target: 0,
            fault_code: FAULT_NONE,
            fault_pc: 0,
            fault_fn: export.fn_id as u64,
            return_value: 0,
            interrupt_fn: check_aot_interrupt as *const () as usize as u64,
            fault_op_kind: 0,
            host_call_fn: 0,
            pod_in_ptr: std::ptr::null(),
            pod_out_ptr: std::ptr::null_mut(),
        };

        let fault = self.invoke_raw(export.entry_offset as usize, &mut ctx, &raw_args);
        let execution_usage = CheckedExecutionUsage {
            instructions: ctx.instructions,
            work: ctx.instructions,
            workspace_bytes: self.artifact.code.len() as u64,
            peak_operand_slots: 0,
            peak_frames: 1,
            peak_frame_slots: export.param_types.len(),
            stdout_bytes: 0,
        };

        if fault == FAULT_NONE {
            let return_value = match export.return_type {
                AotScalarType::Unit => None,
                AotScalarType::Int => Some(values.integer(ctx.return_value).map_err(|error| {
                    CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::Value { error },
                        span: None,
                        backtrace: Vec::new(),
                        execution_usage,
                        value_usage: values.usage(),
                    }
                })?),
                AotScalarType::Bool => {
                    Some(values.boolean(ctx.return_value != 0).map_err(|error| {
                        CheckedRuntimeError {
                            kind: CheckedRuntimeErrorKind::Value { error },
                            span: None,
                            backtrace: Vec::new(),
                            execution_usage,
                            value_usage: values.usage(),
                        }
                    })?)
                }
                AotScalarType::Float => {
                    let ff = FiniteFloat::new(f64::from_bits(ctx.return_value as u64)).map_err(
                        |_| CheckedRuntimeError {
                            kind: CheckedRuntimeErrorKind::Runtime(RuntimeError::FloatingPoint {
                                error: FloatError::NonFinite,
                                span: fallback_span(),
                            }),
                            span: None,
                            backtrace: Vec::new(),
                            execution_usage,
                            value_usage: values.usage(),
                        },
                    )?;
                    Some(values.float(ff).map_err(|error| CheckedRuntimeError {
                        kind: CheckedRuntimeErrorKind::Value { error },
                        span: None,
                        backtrace: Vec::new(),
                        execution_usage,
                        value_usage: values.usage(),
                    })?)
                }
            };
            return Ok(CheckedExecution {
                stdout: String::new(),
                return_value,
                instructions_executed: ctx.instructions,
                value_usage: values.usage(),
                execution_usage,
            });
        }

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
        let span_or_unknown = fallback_span();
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
            FAULT_INT_OVERFLOW => {
                CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
                    operation: op_str,
                    reason: "overflow",
                    span: span_or_unknown,
                })
            }
            FAULT_SHIFT_RANGE => CheckedRuntimeErrorKind::Runtime(RuntimeError::IntegerArithmetic {
                operation: op_str,
                reason: "shift count out of range (0..64)",
                span: span_or_unknown,
            }),
            FAULT_ASSERT_FAILED => CheckedRuntimeErrorKind::Runtime(RuntimeError::AssertionFailed {
                span: span_or_unknown,
            }),
            FAULT_FLOAT_NON_FINITE => {
                CheckedRuntimeErrorKind::Runtime(RuntimeError::FloatingPoint {
                    error: FloatError::NonFinite,
                    span: span_or_unknown,
                })
            }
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
            _ => CheckedRuntimeErrorKind::Cancelled,
        };

        let fault_fid = FunctionId::new(ctx.fault_fn as u32);
        let fault_name = self
            .artifact
            .exports
            .iter()
            .find(|e| e.fn_id == ctx.fault_fn as u32)
            .map(|e| e.name.clone())
            .unwrap_or_else(|| format!("<fn#{}>", ctx.fault_fn));
        Err(CheckedRuntimeError {
            kind,
            span: None,
            backtrace: vec![RuntimeStackFrame {
                function: fault_fid,
                name: fault_name,
                pc: ctx.fault_pc as usize,
                span: None,
            }],
            execution_usage,
            value_usage: values.usage(),
        })
    }

    #[cfg(any(
        all(target_arch = "x86_64", any(windows, unix)),
        all(target_arch = "aarch64", unix)
    ))]
    fn invoke_raw(&self, offset: usize, ctx: &mut JitContext, args: &[i64]) -> u64 {
        // SAFETY: `offset` was verified in `AotArtifact::from_bytes` to be 64-byte aligned
        // and inside `self.buffer`, which holds immutable W^X RX machine code pages.
        unsafe {
            let entry_ptr = self.buffer.as_ptr().add(offset);
            let func: extern "C" fn(*mut JitContext, *const i64) -> u64 =
                std::mem::transmute(entry_ptr);
            func(ctx as *mut JitContext, args.as_ptr())
        }
    }

    #[cfg(not(any(
        all(target_arch = "x86_64", any(windows, unix)),
        all(target_arch = "aarch64", unix)
    )))]
    fn invoke_raw(&self, _offset: usize, _ctx: &mut JitContext, _args: &[i64]) -> u64 {
        FAULT_CANCELLED
    }
}

/// Convenience helper: verifies, loads, and invokes a `.qiaot` binary in one call.
pub fn load_and_run_aot(
    bytes: &[u8],
    function_name: &str,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
) -> Result<CheckedExecution, String> {
    let module = LoadedAotModule::load(bytes)?;
    module
        .invoke(function_name, arguments, limits)
        .map_err(|err| format!("{:?}", err.kind))
}

fn fallback_span() -> Span {
    Span::new(SourceId::new(0), 0, 0)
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

/// Pure zero-dependency FIPS 180-4 SHA-256 for `.qiaot` integrity verification.
pub(crate) fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 64];
    for block in padded.chunks_exact(64) {
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

fn to_hex(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        s.push(LUT[(b >> 4) as usize] as char);
        s.push(LUT[(b & 0x0f) as usize] as char);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_bytecode::{
        prepare_program, BytecodeFunction, BytecodeProgram, FunctionSignature, Instruction,
        PreparationLimits,
    };
    use lyi_vm::{run_checked_function, CancellationToken, ExecutionLimits, ValueLimits};

    fn sp() -> Span {
        Span::new(SourceId::new(1), 0, 1)
    }

    fn default_limits() -> CheckedExecutionLimits {
        CheckedExecutionLimits {
            execution: ExecutionLimits {
                max_instructions: 100_000,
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
                max_stored_nodes: 100_000,
                max_stored_slots: 100_000,
                max_stored_string_bytes: 1_000_000,
                max_reference_copies: 100_000,
                max_work: 10_000_000,
            },
            max_operand_slots: 4096,
            max_call_depth: 64,
            max_frame_slots: 4096,
            max_workspace_bytes: 4 * 1024 * 1024,
            max_work: 10_000_000,
        }
    }

    fn fib_program() -> VerifiedProgram {
        // fun main() {} + fun fib(n: Int) -> Int
        let main_sig = FunctionSignature::new(vec![], Type::Unit, vec![]);
        let main_fn = BytecodeFunction::new("main", sp(), vec![Instruction::Return { span: sp() }]);
        let fib_sig = FunctionSignature::new(vec![Type::Int], Type::Int, vec![]);
        let fib_fn = BytecodeFunction::with_arity_and_locals(
            "fib",
            sp(),
            1,
            0,
            vec![
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 2, span: sp() },
                Instruction::IntLess { span: sp() },
                Instruction::JumpIfFalse { target: 6, span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ReturnValue { span: sp() },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 1, span: sp() },
                Instruction::IntSubtract { span: sp() },
                Instruction::Call {
                    target: FunctionId::new(1),
                    argc: 1,
                    span: sp(),
                },
                Instruction::LoadParam { index: 0, span: sp() },
                Instruction::ConstInt { value: 2, span: sp() },
                Instruction::IntSubtract { span: sp() },
                Instruction::Call {
                    target: FunctionId::new(1),
                    argc: 1,
                    span: sp(),
                },
                Instruction::IntAdd { span: sp() },
                Instruction::ReturnValue { span: sp() },
            ],
        );
        prepare_program(
            BytecodeProgram::typed(
                FunctionId::new(0),
                vec![main_fn, fib_fn],
                None,
                vec![main_sig, fib_sig],
            ),
            &PreparationLimits {
                max_functions: 64,
                max_instructions: 4096,
                max_type_slots: 4096,
                max_stack_depth: 256,
                max_pending_nodes: 4096,
                max_input_text_bytes: 65536,
                max_saved_state_slots: 65536,
                max_workspace_bytes: 4 * 1024 * 1024,
                max_work: 1_000_000,
            },
        )
        .unwrap()
    }

    #[test]
    fn sha256_matches_nist_test_vectors() {
        assert_eq!(
            to_hex(&sha256_bytes(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            to_hex(&sha256_bytes(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn aot_roundtrip_tamper_rejection_c_header_and_exact_vm_parity() {
        let verified = fib_program();
        // Always test AArch64 cross-emission bytes + header generation even on x86-64 hosts!
        let arm_artifact =
            compile_to_aot_for_target(&verified, AotTarget::AArch64Unix).unwrap();
        let arm_bytes = arm_artifact.to_bytes();
        let arm_decoded = AotArtifact::from_bytes(&arm_bytes).unwrap();
        assert_eq!(arm_decoded, arm_artifact);
        let c_hdr = arm_artifact.emit_c_header("fib_kernel");
        assert!(c_hdr.contains("QI_AOT_OFFSET_FIB"));
        assert!(c_hdr.contains("QiAotContext"));

        // Tampering any single byte must fail SHA-256 verification.
        let mut tampered = arm_bytes.clone();
        tampered[25] ^= 0x01;
        assert!(AotArtifact::from_bytes(&tampered).is_err());

        // On native hosts (x86-64 Windows/Unix or AArch64 Unix), run loaded .qiaot and verify exact VM parity!
        if AotTarget::host().is_some() {
            let host_artifact = compile_to_aot(&verified).unwrap();
            let raw = host_artifact.to_bytes();
            let loaded = LoadedAotModule::load(&raw).unwrap();
            let lim = default_limits();
            let mut vc = ValueContext::scalar_only(lim.values);
            let arg15 = vc.integer(15).unwrap();

            let aot_res = loaded.invoke("fib", &[arg15.clone()], &lim).unwrap();
            let vm_res =
                run_checked_function(&verified, FunctionId::new(1), &[arg15], &lim).unwrap();
            assert_eq!(
                vc.as_int(aot_res.return_value.as_ref().unwrap()).unwrap(),
                610
            );
            assert_eq!(
                vc.as_int(vm_res.return_value.as_ref().unwrap()).unwrap(),
                610
            );
            assert_eq!(aot_res.instructions_executed, vm_res.instructions_executed);

            // Instruction limit must trap identically.
            let mut tiny = default_limits();
            tiny.execution.max_instructions = 25;
            let arg20 = vc.integer(20).unwrap();
            let err = loaded.invoke("fib", &[arg20], &tiny).unwrap_err();
            assert_eq!(
                err.kind,
                CheckedRuntimeErrorKind::LimitExceeded {
                    kind: CheckedExecutionLimitKind::Instructions
                }
            );
            assert_eq!(err.execution_usage.instructions, 25);
        }
    }
}
