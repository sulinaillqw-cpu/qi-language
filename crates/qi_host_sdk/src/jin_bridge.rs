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

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::capability::{
    check_limits, sha256_hex, CapabilityBudget, CapabilityError, CapabilityGateway,
    CapabilityHandler, CapabilityUsage,
};
use crate::limits::OperationLimits;

/// Versioned contract identifier for Qi ↔ Jin native kernel exchanges.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JinKernelAbiVersion {
    V1 = 1,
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
}
