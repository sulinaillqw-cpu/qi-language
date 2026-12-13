//! Typed, budget-checked, cancellation-aware Qi ↔ Jin Native Kernel Bridge.
//!
//! Architectural division of labor:
//! - **Qi (`qi_host_sdk`, `#![forbid(unsafe_code)]`)** owns human/user intent,
//!   business policy, orchestration, input/output validation, and deterministic
//!   replay transcripts.
//! - **Jin (`F:\lianyi编程语言`)** owns low-level hardware kernels (SIMD, region
//!   memory/VRAM, GPU/CUDA, codecs, OS primitives).
//!
//! `JinBridge` connects the two layers across an explicit, metered capability
//! boundary: every Jin kernel call shares Qi's `CancellationToken` & absolute
//! `deadline`, enforces input/output byte caps, verifies ABI version and
//! payload integrity (SHA-256), and records/replays deterministically offline
//! through `CapabilityGateway` without introducing any `unsafe` into Qi's core.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::capability::{
    check_limits, sha256_hex, CapabilityBudget, CapabilityError, CapabilityGateway,
    CapabilityHandler, CapabilityUsage,
};
use crate::limits::OperationLimits;
use crate::non_matrix_math::{route_hetero_op, HeteroRouteDecision, MathWorkloadKind};
use crate::pod::TensorView128;

/// Jin v30.1 `lyi-cabi/1.0` runtime ABI version (`0x0001_0000`).
pub const JIN_CABI_API_VERSION_V1: i32 = 65_536;
pub const JIN_STATUS_OK: i32 = 0;
pub const JIN_STATUS_CAPACITY: i32 = 1;
pub const JIN_STATUS_OVERFLOW: i32 = 2;
pub const JIN_STATUS_ENCODING: i32 = 3;
pub const JIN_STATUS_ARGUMENT: i32 = 4;
pub const JIN_STATUS_PROVIDER: i32 = 5;
pub const JIN_STATUS_LENGTH: i32 = 6;
/// Non-blocking Warm Arena re-entrancy lock status from Jin v30.1 exported DLL/SO libraries.
pub const JIN_STATUS_BUSY: i32 = 7;
/// Maximum payload length accepted under `lyi-cabi/1.0` (64 MiB).
pub const JIN_CABI_MAX_PAYLOAD_BYTES: usize = 67_108_864;

/// Versioned contract identifier for Qi ↔ Jin native kernel exchanges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JinKernelAbiVersion {
    V1 = 1,
    LyiCabiV1 = 65536,
}

/// Verified bidirectional library contract descriptor for Jin v30.1 `lyi-cabi/1.0`.
///
/// Mirrors `lyi_cabi_api_version_v1() -> 65536` and
/// `jin_library_contract_v1(out32, 32) -> 0` (32-byte SHA-256 contract digest).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JinCabiContractV1 {
    pub api_version: i32,
    pub contract_sha256: [u8; 32],
    pub expected_sha256: Option<[u8; 32]>,
}

impl JinCabiContractV1 {
    pub fn new(
        api_version: i32,
        contract_sha256: [u8; 32],
        expected_sha256: Option<[u8; 32]>,
    ) -> Self {
        Self {
            api_version,
            contract_sha256,
            expected_sha256,
        }
    }

    /// Strict handshake gate enforced before invoking any exported Jin symbol.
    pub fn verify(&self) -> Result<(), CapabilityError> {
        if self.api_version != JIN_CABI_API_VERSION_V1 {
            return Err(CapabilityError::InvalidPayload {
                message: format!(
                    "lyi-cabi/1.0 version mismatch: expected {}, got {}",
                    JIN_CABI_API_VERSION_V1, self.api_version
                ),
            });
        }
        if self.contract_sha256.iter().all(|&b| b == 0) {
            return Err(CapabilityError::InvalidPayload {
                message: "jin_library_contract_v1 returned all-zero SHA-256 digest".to_owned(),
            });
        }
        if let Some(expected) = self.expected_sha256 {
            if self.contract_sha256 != expected {
                return Err(CapabilityError::InvalidPayload {
                    message: format!(
                        "jin_library_contract_v1 digest mismatch: expected {}, got {}",
                        encode_hex(&expected),
                        encode_hex(&self.contract_sha256)
                    ),
                });
            }
        }
        Ok(())
    }

    pub fn contract_sha256_hex(&self) -> String {
        encode_hex(&self.contract_sha256)
    }
}

/// Bounded cooperative backoff policy for Jin v30.1 `JIN_STATUS_BUSY (7)`.
///
/// Never silently drops status `7` and always respects Qi's shared
/// `CancellationToken` and absolute `deadline` between retry attempts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JinBusyRetryPolicy {
    pub max_retries: u32,
    pub initial_backoff_us: u64,
    pub max_backoff_us: u64,
}

impl Default for JinBusyRetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 64,
            initial_backoff_us: 25,
            max_backoff_us: 2_000,
        }
    }
}

impl JinBusyRetryPolicy {
    /// Executes a `lyi-cabi/1.0` closure returning `Result<T, i32>` with bounded
    /// backoff retries strictly for `JIN_STATUS_BUSY (7)`. All other non-zero
    /// status codes are preserved verbatim in the returned `CapabilityError`.
    pub fn execute_with_busy_retry<F, T>(
        &self,
        limits: &OperationLimits,
        mut op: F,
    ) -> Result<(T, u32), CapabilityError>
    where
        F: FnMut() -> Result<T, i32>,
    {
        let mut attempts: u32 = 0;
        let mut backoff_us = self.initial_backoff_us.max(1);
        loop {
            check_limits(limits)?;
            match op() {
                Ok(val) => return Ok((val, attempts)),
                Err(JIN_STATUS_BUSY) => {
                    if attempts >= self.max_retries {
                        return Err(CapabilityError::BudgetExceeded {
                            resource: "jin.busy_retries".to_owned(),
                            limit: self.max_retries as usize,
                            attempted: attempts as usize + 1,
                        });
                    }
                    attempts += 1;
                    let mut sleep_dur = Duration::from_micros(backoff_us);
                    if let Some(deadline) = limits.execution.execution.deadline {
                        let now = Instant::now();
                        if now >= deadline {
                            return Err(CapabilityError::DeadlineExceeded);
                        }
                        let rem = deadline.saturating_duration_since(now);
                        if sleep_dur > rem {
                            sleep_dur = rem;
                        }
                    }
                    if sleep_dur.is_zero() {
                        std::thread::yield_now();
                    } else {
                        std::thread::sleep(sleep_dur);
                    }
                    backoff_us = (backoff_us.saturating_mul(2)).min(self.max_backoff_us.max(1));
                }
                Err(status) => {
                    return Err(map_jin_cabi_status(status));
                }
            }
        }
    }
}

/// Maps a non-zero `lyi-cabi/1.0` `i32` status code without losing audit fidelity.
pub fn map_jin_cabi_status(status: i32) -> CapabilityError {
    let (code, desc) = match status {
        JIN_STATUS_CAPACITY => ("CABI_CAPACITY", "output buffer capacity insufficient"),
        JIN_STATUS_OVERFLOW => ("CABI_OVERFLOW", "checked integer overflow in Jin provider"),
        JIN_STATUS_ENCODING => ("CABI_ENCODING", "invalid UTF-8 encoding rejected by Jin provider"),
        JIN_STATUS_ARGUMENT => ("CABI_ARGUMENT", "invalid pointer/length/overlap contract argument"),
        JIN_STATUS_PROVIDER => ("CABI_PROVIDER", "controlled provider error inside Jin boundary"),
        JIN_STATUS_LENGTH => ("CABI_LENGTH", "payload length exceeded lyi-cabi/1.0 64 MiB cap"),
        JIN_STATUS_BUSY => ("JIN_STATUS_BUSY", "Jin Warm Arena busy after retry budget exhausted"),
        _ => ("B_PROVIDER_PROTOCOL", "unregistered or negative lyi-cabi/1.0 status code"),
    };
    CapabilityError::HandlerFailed {
        code: format!("{code}({status})"),
        message: format!("Jin lyi-cabi/1.0 returned status {status}: {desc}"),
    }
}

/// Declarative safety and resource contract for a registered Jin native kernel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JinKernelSpec {
    pub name: String,
    pub description: String,
    pub abi_version: JinKernelAbiVersion,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
    pub deterministic: bool,
    pub supports_cancellation: bool,
}

impl JinKernelSpec {
    pub fn capability_name(&self) -> String {
        format!("jin:{}", self.name)
    }
}

/// Host-supplied Jin kernel implementation invoked across the metered bridge.
///
/// The host embeds or dynamically loads compiled Jin kernels behind this trait;
/// `qi_host_sdk` itself remains 100% `#![forbid(unsafe_code)]`.
pub trait JinKernelInvoker: Send + Sync {
    fn spec(&self) -> &JinKernelSpec;
    fn execute(
        &self,
        input: &[u8],
        limits: &OperationLimits,
    ) -> Result<Vec<u8>, CapabilityError>;
}

/// Structured result of a metered Jin kernel invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JinKernelResult {
    pub kernel: String,
    pub abi_version: JinKernelAbiVersion,
    pub input_sha256: String,
    pub output_sha256: String,
    pub output_bytes: Vec<u8>,
}

/// Internal `CapabilityHandler` adapter binding a `JinKernelInvoker` into
/// `CapabilityGateway` so it inherits allowlisting, budgets, and record/replay.
struct JinCapabilityAdapter {
    capability_name: String,
    kernel: Arc<dyn JinKernelInvoker>,
}

impl CapabilityHandler for JinCapabilityAdapter {
    fn name(&self) -> &str {
        &self.capability_name
    }

    fn description(&self) -> &str {
        &self.kernel.spec().description
    }

    fn invoke(
        &self,
        request: &Value,
        limits: &OperationLimits,
    ) -> Result<Value, CapabilityError> {
        check_limits(limits)?;
        let spec = self.kernel.spec();
        let abi = request
            .get("abi_version")
            .and_then(Value::as_u64)
            .ok_or_else(|| CapabilityError::InvalidPayload {
                message: "missing `abi_version` in Jin kernel request".to_owned(),
            })?;
        if abi != spec.abi_version as u64 {
            return Err(CapabilityError::InvalidPayload {
                message: format!(
                    "Jin kernel `{}` ABI mismatch: expected {}, got {}",
                    spec.name, spec.abi_version as u64, abi
                ),
            });
        }
        let hex_input = request
            .get("input_hex")
            .and_then(Value::as_str)
            .ok_or_else(|| CapabilityError::InvalidPayload {
                message: "missing `input_hex` in Jin kernel request".to_owned(),
            })?;
        let input = decode_hex(hex_input)?;
        if input.len() > spec.max_input_bytes {
            return Err(CapabilityError::BudgetExceeded {
                resource: "jin.max_input_bytes".to_owned(),
                limit: spec.max_input_bytes,
                attempted: input.len(),
            });
        }
        let expected_sha = sha256_hex(&input);
        if let Some(claimed_sha) = request.get("input_sha256").and_then(Value::as_str) {
            if claimed_sha != expected_sha {
                return Err(CapabilityError::InvalidPayload {
                    message: "Jin kernel request `input_sha256` digest mismatch".to_owned(),
                });
            }
        }

        let output = self.kernel.execute(&input, limits)?;
        check_limits(limits)?;
        if output.len() > spec.max_output_bytes {
            return Err(CapabilityError::BudgetExceeded {
                resource: "jin.max_output_bytes".to_owned(),
                limit: spec.max_output_bytes,
                attempted: output.len(),
            });
        }
        let output_sha = sha256_hex(&output);
        Ok(json!({
            "kernel": spec.name,
            "abi_version": spec.abi_version as u64,
            "input_sha256": expected_sha,
            "output_sha256": output_sha,
            "output_hex": encode_hex(&output),
            "output_len": output.len(),
        }))
    }
}

/// High-level Qi ↔ Jin bridge helper that registers Jin native kernels onto a
/// `CapabilityGateway` and invokes them with full byte/budget/replay safety.
pub struct JinBridge;

impl JinBridge {
    /// Registers `kernel` onto `gateway` under `jin:<kernel.spec().name>`.
    pub fn register<K>(gateway: &mut CapabilityGateway, kernel: K)
    where
        K: JinKernelInvoker + 'static,
    {
        let capability_name = kernel.spec().capability_name();
        gateway.register(JinCapabilityAdapter {
            capability_name,
            kernel: Arc::new(kernel),
        });
    }

    /// Invokes a Jin kernel through `gateway` (supporting live, record, and
    /// 100% offline deterministic replay seamlessly).
    pub fn invoke_kernel(
        gateway: &CapabilityGateway,
        kernel_name: &str,
        abi_version: JinKernelAbiVersion,
        input: &[u8],
        limits: &OperationLimits,
        budget: &CapabilityBudget,
        usage: &mut CapabilityUsage,
    ) -> Result<JinKernelResult, CapabilityError> {
        let cap_name = format!("jin:{kernel_name}");
        let input_sha256 = sha256_hex(input);
        let request = json!({
            "abi_version": abi_version as u64,
            "input_sha256": input_sha256,
            "input_len": input.len(),
            "input_hex": encode_hex(input),
        });
        let response = gateway.invoke(&cap_name, &request, limits, budget, usage)?;
        let out_hex = response
            .get("output_hex")
            .and_then(Value::as_str)
            .ok_or_else(|| CapabilityError::InvalidPayload {
                message: "Jin kernel response missing `output_hex`".to_owned(),
            })?;
        let output_bytes = decode_hex(out_hex)?;
        let computed_out_sha = sha256_hex(&output_bytes);
        let claimed_out_sha = response
            .get("output_sha256")
            .and_then(Value::as_str)
            .unwrap_or("");
        if claimed_out_sha != computed_out_sha {
            return Err(CapabilityError::InvalidPayload {
                message: "Jin kernel response `output_sha256` verification failed".to_owned(),
            });
        }
        Ok(JinKernelResult {
            kernel: kernel_name.to_owned(),
            abi_version,
            input_sha256,
            output_sha256: computed_out_sha,
            output_bytes,
        })
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const LUT: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(LUT[(b >> 4) as usize] as char);
        out.push(LUT[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(hex: &str) -> Result<Vec<u8>, CapabilityError> {
    let bytes = hex.as_bytes();
    if bytes.len() % 2 != 0 {
        return Err(CapabilityError::InvalidPayload {
            message: "odd-length hex payload".to_owned(),
        });
    }
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let hi = hex_nibble(pair[0])?;
        let lo = hex_nibble(pair[1])?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Result<u8, CapabilityError> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(CapabilityError::InvalidPayload {
            message: format!("invalid hex character byte 0x{b:02x}"),
        }),
    }
}

/// One raw-binary recorded Jin kernel invocation (zero JSON/hex on hot path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryTranscriptEntry {
    pub seq: u64,
    pub kernel: String,
    pub input_sha256: String,
    pub output_sha256: Option<String>,
    pub output_bytes: Option<Vec<u8>>,
    pub error: Option<CapabilityError>,
}

/// Complete binary transcript enabling 100% offline deterministic replay of
/// raw binary Qi ⇄ Jin kernel calls.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryTranscript {
    pub format_version: u32,
    pub entries: Vec<BinaryTranscriptEntry>,
}

impl BinaryTranscript {
    pub const FORMAT_VERSION: u32 = 1;

    pub fn new(entries: Vec<BinaryTranscriptEntry>) -> Self {
        Self {
            format_version: Self::FORMAT_VERSION,
            entries,
        }
    }
}

enum BinaryBridgeMode {
    Live,
    Record(std::sync::Mutex<Vec<BinaryTranscriptEntry>>),
    Replay(std::sync::Mutex<(Vec<BinaryTranscriptEntry>, usize)>),
}

/// High-frequency, zero-JSON, zero-hex binary Jin kernel router (`QI_JIN_POD_ABI_V1`).
///
/// Preserves Qi's `#![forbid(unsafe_code)]` pure core, default-deny allowlisting,
/// shared `CancellationToken` & absolute `deadline`, byte/call budgets, and
/// SHA-256-verified 100% offline deterministic replay without hex or JSON overhead.
pub struct JinBinaryBridge {
    kernels: std::collections::BTreeMap<String, Arc<dyn JinKernelInvoker>>,
    mode: BinaryBridgeMode,
}

impl Default for JinBinaryBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl JinBinaryBridge {
    pub fn new() -> Self {
        Self {
            kernels: std::collections::BTreeMap::new(),
            mode: BinaryBridgeMode::Live,
        }
    }

    pub fn new_recording() -> Self {
        Self {
            kernels: std::collections::BTreeMap::new(),
            mode: BinaryBridgeMode::Record(std::sync::Mutex::new(Vec::new())),
        }
    }

    pub fn from_transcript(transcript: BinaryTranscript) -> Self {
        Self {
            kernels: std::collections::BTreeMap::new(),
            mode: BinaryBridgeMode::Replay(std::sync::Mutex::new((transcript.entries, 0))),
        }
    }

    pub fn register<K>(&mut self, kernel: K) -> &mut Self
    where
        K: JinKernelInvoker + 'static,
    {
        self.kernels
            .insert(kernel.spec().name.clone(), Arc::new(kernel));
        self
    }

    pub fn snapshot_transcript(&self) -> BinaryTranscript {
        match &self.mode {
            BinaryBridgeMode::Record(buf) => {
                let g = buf.lock().unwrap_or_else(|e| e.into_inner());
                BinaryTranscript::new(g.clone())
            }
            BinaryBridgeMode::Replay(state) => {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                BinaryTranscript::new(g.0.clone())
            }
            BinaryBridgeMode::Live => BinaryTranscript::new(Vec::new()),
        }
    }

    pub fn replay_remaining(&self) -> usize {
        match &self.mode {
            BinaryBridgeMode::Replay(state) => {
                let g = state.lock().unwrap_or_else(|e| e.into_inner());
                g.0.len().saturating_sub(g.1)
            }
            _ => 0,
        }
    }

    /// Invokes a Jin native kernel directly with raw binary POD bytes (zero JSON, zero hex).
    pub fn invoke_pod_kernel(
        &self,
        kernel_name: &str,
        input: &[u8],
        limits: &OperationLimits,
        budget: &CapabilityBudget,
        usage: &mut CapabilityUsage,
    ) -> Result<Vec<u8>, CapabilityError> {
        check_limits(limits)?;
        let next_calls = usage.calls.saturating_add(1);
        if next_calls > budget.max_calls {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_calls".to_owned(),
                limit: budget.max_calls as usize,
                attempted: next_calls as usize,
            });
        }
        if input.len() > budget.max_request_bytes {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_request_bytes".to_owned(),
                limit: budget.max_request_bytes,
                attempted: input.len(),
            });
        }
        let next_req = usage.request_bytes.saturating_add(input.len());
        if next_req > budget.max_total_request_bytes {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_total_request_bytes".to_owned(),
                limit: budget.max_total_request_bytes,
                attempted: next_req,
            });
        }

        let outcome: Result<Vec<u8>, CapabilityError> = match &self.mode {
            BinaryBridgeMode::Live => {
                let Some(kernel) = self.kernels.get(kernel_name) else {
                    usage.denied_calls = usage.denied_calls.saturating_add(1);
                    return Err(CapabilityError::NotAuthorized {
                        capability: format!("jin:{kernel_name}"),
                    });
                };
                if input.len() > kernel.spec().max_input_bytes {
                    usage.denied_calls = usage.denied_calls.saturating_add(1);
                    return Err(CapabilityError::BudgetExceeded {
                        resource: "jin.max_input_bytes".to_owned(),
                        limit: kernel.spec().max_input_bytes,
                        attempted: input.len(),
                    });
                }
                let out = kernel.execute(input, limits)?;
                if out.len() > kernel.spec().max_output_bytes {
                    return Err(CapabilityError::BudgetExceeded {
                        resource: "jin.max_output_bytes".to_owned(),
                        limit: kernel.spec().max_output_bytes,
                        attempted: out.len(),
                    });
                }
                Ok(out)
            }
            BinaryBridgeMode::Record(buf) => {
                let Some(kernel) = self.kernels.get(kernel_name) else {
                    usage.denied_calls = usage.denied_calls.saturating_add(1);
                    return Err(CapabilityError::NotAuthorized {
                        capability: format!("jin:{kernel_name}"),
                    });
                };
                if input.len() > kernel.spec().max_input_bytes {
                    usage.denied_calls = usage.denied_calls.saturating_add(1);
                    return Err(CapabilityError::BudgetExceeded {
                        resource: "jin.max_input_bytes".to_owned(),
                        limit: kernel.spec().max_input_bytes,
                        attempted: input.len(),
                    });
                }
                let in_sha = sha256_hex(input);
                let res = kernel.execute(input, limits).and_then(|out| {
                    if out.len() > kernel.spec().max_output_bytes {
                        Err(CapabilityError::BudgetExceeded {
                            resource: "jin.max_output_bytes".to_owned(),
                            limit: kernel.spec().max_output_bytes,
                            attempted: out.len(),
                        })
                    } else {
                        Ok(out)
                    }
                });
                let mut g = buf.lock().unwrap_or_else(|e| e.into_inner());
                let seq = g.len() as u64;
                match &res {
                    Ok(out) => g.push(BinaryTranscriptEntry {
                        seq,
                        kernel: kernel_name.to_owned(),
                        input_sha256: in_sha,
                        output_sha256: Some(sha256_hex(out)),
                        output_bytes: Some(out.clone()),
                        error: None,
                    }),
                    Err(err) => g.push(BinaryTranscriptEntry {
                        seq,
                        kernel: kernel_name.to_owned(),
                        input_sha256: in_sha,
                        output_sha256: None,
                        output_bytes: None,
                        error: Some(err.clone()),
                    }),
                }
                res
            }
            BinaryBridgeMode::Replay(state) => {
                let in_sha = sha256_hex(input);
                let mut g = state.lock().unwrap_or_else(|e| e.into_inner());
                let seq = g.1 as u64;
                let Some(entry) = g.0.get(g.1).cloned() else {
                    return Err(CapabilityError::ReplayExhausted {
                        seq,
                        capability: format!("jin:{kernel_name}"),
                    });
                };
                if entry.kernel != kernel_name || entry.input_sha256 != in_sha {
                    return Err(CapabilityError::ReplayMismatch {
                        seq,
                        expected_capability: format!("jin:{}", entry.kernel),
                        actual_capability: format!("jin:{kernel_name}"),
                        expected_request_sha256: entry.input_sha256,
                        actual_request_sha256: in_sha,
                    });
                }
                g.1 += 1;
                usage.replayed_calls = usage.replayed_calls.saturating_add(1);
                match (entry.output_bytes, entry.error) {
                    (Some(bytes), None) => Ok(bytes),
                    (None, Some(err)) => Err(err),
                    _ => Err(CapabilityError::InvalidPayload {
                        message: format!("malformed binary transcript entry at seq {seq}"),
                    }),
                }
            }
        };

        check_limits(limits)?;
        usage.calls = next_calls;
        usage.request_bytes = next_req;
        let out = outcome?;
        if out.len() > budget.max_response_bytes {
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_response_bytes".to_owned(),
                limit: budget.max_response_bytes,
                attempted: out.len(),
            });
        }
        let next_resp = usage.response_bytes.saturating_add(out.len());
        if next_resp > budget.max_total_response_bytes {
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_total_response_bytes".to_owned(),
                limit: budget.max_total_response_bytes,
                attempted: next_resp,
            });
        }
        usage.response_bytes = next_resp;
        Ok(out)
    }

    /// Invokes a Jin v30.1 `JTP-1` zero-JSON tensor kernel by validating the
    /// 128-byte `TensorView128` descriptor first and framing `[128B View || payload]`
    /// through the metered SHA-256 record/replay binary bridge.
    pub fn invoke_jtp1_kernel(
        &self,
        kernel_name: &str,
        view: &TensorView128,
        payload: &[u8],
        limits: &OperationLimits,
        budget: &CapabilityBudget,
        usage: &mut CapabilityUsage,
    ) -> Result<Vec<u8>, CapabilityError> {
        let rc = view.validate(payload.len());
        if rc != 0 {
            return Err(CapabilityError::InvalidPayload {
                message: format!("invalid JTP-1 TensorView128 header (validate code {rc})"),
            });
        }
        if payload.len() > JIN_CABI_MAX_PAYLOAD_BYTES {
            return Err(CapabilityError::BudgetExceeded {
                resource: "jin.cabi_max_payload_bytes".to_owned(),
                limit: JIN_CABI_MAX_PAYLOAD_BYTES,
                attempted: payload.len(),
            });
        }
        let mut frame = Vec::with_capacity(128 + payload.len());
        frame.extend_from_slice(&view.to_pod_bytes());
        frame.extend_from_slice(payload);
        self.invoke_pod_kernel(kernel_name, &frame, limits, budget, usage)
    }

    /// Evaluates `route_hetero_op` alongside a `JTP-1` tensor kernel dispatch so
    /// callers obtain both the verified hardware/math routing decision and the
    /// metered, replayable Jin kernel output.
    pub fn invoke_jtp1_routed(
        &self,
        kernel_name: &str,
        workload: MathWorkloadKind,
        dim: usize,
        view: &TensorView128,
        payload: &[u8],
        limits: &OperationLimits,
        budget: &CapabilityBudget,
        usage: &mut CapabilityUsage,
    ) -> Result<(HeteroRouteDecision, Vec<u8>), CapabilityError> {
        let route = route_hetero_op(workload, payload.len(), dim);
        let out = self.invoke_jtp1_kernel(kernel_name, view, payload, limits, budget, usage)?;
        Ok((route, out))
    }
}

#[cfg(test)]
mod lyi_cabi_v1_tests {
    use super::*;
    use crate::pod::{
        JTP1_DEV_CPU_FLAT, JTP1_DTYPE_PGA3D_MOTOR, JTP1_FLAG_CONTIGUOUS, JTP1_VERSION,
    };
    use lyi_vm::CancellationToken;
    use std::sync::atomic::{AtomicU32, Ordering};

    struct EchoJtpKernel {
        spec: JinKernelSpec,
    }

    impl JinKernelInvoker for EchoJtpKernel {
        fn spec(&self) -> &JinKernelSpec {
            &self.spec
        }

        fn execute(
            &self,
            input: &[u8],
            _limits: &OperationLimits,
        ) -> Result<Vec<u8>, CapabilityError> {
            // Return the 128-byte header + byte count summary
            let view = TensorView128::from_pod_bytes(&input[..128]).map_err(|e| {
                CapabilityError::InvalidPayload {
                    message: e.to_string(),
                }
            })?;
            Ok(view.to_pod_bytes().to_vec())
        }
    }

    #[test]
    fn jin_cabi_contract_v1_verifies_version_and_sha256_digest() {
        let digest = [0xAB; 32];
        let ok = JinCabiContractV1::new(JIN_CABI_API_VERSION_V1, digest, Some(digest));
        assert!(ok.verify().is_ok());

        let bad_ver = JinCabiContractV1::new(1, digest, Some(digest));
        assert!(matches!(
            bad_ver.verify(),
            Err(CapabilityError::InvalidPayload { .. })
        ));

        let tampered = JinCabiContractV1::new(JIN_CABI_API_VERSION_V1, [0xCD; 32], Some(digest));
        assert!(matches!(
            tampered.verify(),
            Err(CapabilityError::InvalidPayload { .. })
        ));

        let zero_digest = JinCabiContractV1::new(JIN_CABI_API_VERSION_V1, [0u8; 32], None);
        assert!(matches!(
            zero_digest.verify(),
            Err(CapabilityError::InvalidPayload { .. })
        ));
    }

    #[test]
    fn jin_status_busy_retries_cooperatively_and_honors_cancellation() {
        let policy = JinBusyRetryPolicy {
            max_retries: 8,
            initial_backoff_us: 1,
            max_backoff_us: 5,
        };
        let limits = OperationLimits::default();
        let hits = AtomicU32::new(0);
        let (val, retries) = policy
            .execute_with_busy_retry(&limits, || {
                let n = hits.fetch_add(1, Ordering::Relaxed);
                if n < 3 {
                    Err(JIN_STATUS_BUSY)
                } else {
                    Ok(42i64)
                }
            })
            .expect("should succeed after 3 BUSY retries");
        assert_eq!(val, 42);
        assert_eq!(retries, 3);

        // Hard protocol failure (status 4) must NOT retry
        let calls = AtomicU32::new(0);
        let err = policy.execute_with_busy_retry(&limits, || -> Result<(), i32> {
            calls.fetch_add(1, Ordering::Relaxed);
            Err(JIN_STATUS_ARGUMENT)
        });
        assert_eq!(calls.load(Ordering::Relaxed), 1);
        assert!(matches!(err, Err(CapabilityError::HandlerFailed { .. })));

        // Cancellation aborts retry loop immediately
        let token = CancellationToken::default();
        token.cancel();
        let mut cancelled_limits = OperationLimits::default();
        cancelled_limits.execution.execution.cancellation = token;
        let cancelled = policy.execute_with_busy_retry(&cancelled_limits, || -> Result<(), i32> {
            Err(JIN_STATUS_BUSY)
        });
        assert!(matches!(cancelled, Err(CapabilityError::Cancelled)));
    }

    #[test]
    fn jtp1_binary_bridge_validates_records_and_replays_offline() {
        let mut rec = JinBinaryBridge::new_recording();
        rec.register(EchoJtpKernel {
            spec: JinKernelSpec {
                name: "pga3d_step".to_owned(),
                description: "Jin v30.1 PGA3D Motor step".to_owned(),
                abi_version: JinKernelAbiVersion::LyiCabiV1,
                max_input_bytes: 4096,
                max_output_bytes: 256,
                deterministic: true,
                supports_cancellation: true,
            },
        });
        let view = TensorView128 {
            magic_ver_flags: TensorView128::pack_magic_ver_flags(
                JTP1_VERSION,
                JTP1_FLAG_CONTIGUOUS,
            ),
            dtype_ndim_dev: TensorView128::pack_dtype_ndim_dev(
                JTP1_DTYPE_PGA3D_MOTOR,
                1,
                JTP1_DEV_CPU_FLAT,
                6,
                0,
            ),
            data_ref: 0,
            byte_len: 64,
            shape_0: 1,
            shape_1: 1,
            shape_2: 1,
            shape_3: 1,
            stride_0: 64,
            stride_1: 0,
            stride_2: 0,
            stride_3: 0,
            scale_ref: 0,
            aux_ref: 0,
            epoch_gen: 1,
            meta_hash: 1,
        };
        let payload = [0u8; 64];
        let limits = OperationLimits::default();
        let budget = CapabilityBudget::default();
        let mut usage = CapabilityUsage::default();
        let (route, out) = rec
            .invoke_jtp1_routed(
                "pga3d_step",
                MathWorkloadKind::LowD3DSpatialSearch,
                3,
                &view,
                &payload,
                &limits,
                &budget,
                &mut usage,
            )
            .expect("live JTP-1 dispatch");
        assert_eq!(out, view.to_pod_bytes().to_vec());
        assert_eq!(route, HeteroRouteDecision::CpuSpatialMultipole3D);

        // Offline deterministic replay (zero registered kernels needed)
        let replay = JinBinaryBridge::from_transcript(rec.snapshot_transcript());
        let mut replay_usage = CapabilityUsage::default();
        let replayed = replay
            .invoke_jtp1_kernel("pga3d_step", &view, &payload, &limits, &budget, &mut replay_usage)
            .expect("offline JTP-1 replay");
        assert_eq!(replayed, out);
        assert_eq!(replay_usage.replayed_calls, 1);

        // Corrupt JTP-1 magic rejected before kernel call
        let mut bad_view = view;
        bad_view.magic_ver_flags = 0;
        let bad = rec.invoke_jtp1_kernel("pga3d_step", &bad_view, &payload, &limits, &budget, &mut usage);
        assert!(matches!(bad, Err(CapabilityError::InvalidPayload { .. })));
    }
}
