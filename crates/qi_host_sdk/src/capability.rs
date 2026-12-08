//! Explicit, metered, default-deny Capability Gateway with deterministic
//! record/replay transcripts for Qi host applications.
//!
//! Preserves Qi's `#![forbid(unsafe_code)]` pure core while enabling full
//! software, tool, network, storage, LLM, and native-kernel capabilities:
//! - Every external call shares the exact same `CancellationToken` and absolute
//!   `deadline` as the Qi VM (`OperationLimits`).
//! - Strict `CapabilityBudget` caps calls, request bytes, and response bytes
//!   before and after handler execution.
//! - `CapabilityRecorder` + `CapabilityReplayer` capture SHA-256-verified
//!   request/response transcripts so I/O-capable Qi applications retain 100%
//!   deterministic offline replay and regression testing.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::limits::{checkpoint, OperationLimits};

/// Explicit per-invocation resource caps enforced across all capability calls.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityBudget {
    pub max_calls: u64,
    pub max_request_bytes: usize,
    pub max_total_request_bytes: usize,
    pub max_response_bytes: usize,
    pub max_total_response_bytes: usize,
}

impl Default for CapabilityBudget {
    fn default() -> Self {
        Self {
            max_calls: 64,
            max_request_bytes: 1_048_576,        // 1 MiB
            max_total_request_bytes: 8_388_608,  // 8 MiB
            max_response_bytes: 2_097_152,       // 2 MiB
            max_total_response_bytes: 16_777_216, // 16 MiB
        }
    }
}

/// Cumulative resource usage recorded across capability invocations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityUsage {
    pub calls: u64,
    pub request_bytes: usize,
    pub response_bytes: usize,
    pub denied_calls: u64,
    pub replayed_calls: u64,
}

/// Typed, serializable failure returned by `CapabilityGateway`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CapabilityError {
    Cancelled,
    DeadlineExceeded,
    NotAuthorized {
        capability: String,
    },
    BudgetExceeded {
        resource: String,
        limit: usize,
        attempted: usize,
    },
    InvalidPayload {
        message: String,
    },
    ReplayMismatch {
        seq: u64,
        expected_capability: String,
        actual_capability: String,
        expected_request_sha256: String,
        actual_request_sha256: String,
    },
    ReplayExhausted {
        seq: u64,
        capability: String,
    },
    HandlerFailed {
        code: String,
        message: String,
    },
}

impl CapabilityError {
    pub fn code(&self) -> &str {
        match self {
            CapabilityError::Cancelled => "CAP_CANCELLED",
            CapabilityError::DeadlineExceeded => "CAP_DEADLINE_EXCEEDED",
            CapabilityError::NotAuthorized { .. } => "CAP_NOT_AUTHORIZED",
            CapabilityError::BudgetExceeded { .. } => "CAP_BUDGET_EXCEEDED",
            CapabilityError::InvalidPayload { .. } => "CAP_INVALID_PAYLOAD",
            CapabilityError::ReplayMismatch { .. } => "CAP_REPLAY_MISMATCH",
            CapabilityError::ReplayExhausted { .. } => "CAP_REPLAY_EXHAUSTED",
            CapabilityError::HandlerFailed { code, .. } => code.as_str(),
        }
    }
}

impl fmt::Display for CapabilityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CapabilityError::Cancelled => write!(f, "CAP_CANCELLED: capability call cancelled"),
            CapabilityError::DeadlineExceeded => {
                write!(f, "CAP_DEADLINE_EXCEEDED: capability call deadline exceeded")
            }
            CapabilityError::NotAuthorized { capability } => {
                write!(f, "CAP_NOT_AUTHORIZED: capability `{capability}` is not allowed")
            }
            CapabilityError::BudgetExceeded {
                resource,
                limit,
                attempted,
            } => write!(
                f,
                "CAP_BUDGET_EXCEEDED: `{resource}` exceeded limit {limit} (attempted {attempted})"
            ),
            CapabilityError::InvalidPayload { message } => {
                write!(f, "CAP_INVALID_PAYLOAD: {message}")
            }
            CapabilityError::ReplayMismatch {
                seq,
                expected_capability,
                actual_capability,
                ..
            } => write!(
                f,
                "CAP_REPLAY_MISMATCH: step {seq} expected `{expected_capability}`, got `{actual_capability}`"
            ),
            CapabilityError::ReplayExhausted { seq, capability } => write!(
                f,
                "CAP_REPLAY_EXHAUSTED: no recorded entry at step {seq} for `{capability}`"
            ),
            CapabilityError::HandlerFailed { code, message } => {
                write!(f, "{code}: {message}")
            }
        }
    }
}

impl std::error::Error for CapabilityError {}

/// Single recorded capability exchange for deterministic offline replay.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityTranscriptEntry {
    pub seq: u64,
    pub capability: String,
    pub request_sha256: String,
    pub request: Value,
    pub response: Option<Value>,
    pub error: Option<CapabilityError>,
}

/// Complete serializable transcript of all capability calls made during a run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityTranscript {
    pub format_version: u32,
    pub entries: Vec<CapabilityTranscriptEntry>,
}

impl CapabilityTranscript {
    pub const FORMAT_VERSION: u32 = 1;

    pub fn new(entries: Vec<CapabilityTranscriptEntry>) -> Self {
        Self {
            format_version: Self::FORMAT_VERSION,
            entries,
        }
    }

    pub fn to_json_pretty(&self) -> Result<String, CapabilityError> {
        serde_json::to_string_pretty(self).map_err(|e| CapabilityError::InvalidPayload {
            message: format!("failed to serialize capability transcript: {e}"),
        })
    }

    pub fn from_json(text: &str) -> Result<Self, CapabilityError> {
        let parsed: Self =
            serde_json::from_str(text).map_err(|e| CapabilityError::InvalidPayload {
                message: format!("failed to parse capability transcript: {e}"),
            })?;
        if parsed.format_version != Self::FORMAT_VERSION {
            return Err(CapabilityError::InvalidPayload {
                message: format!(
                    "unsupported capability transcript format_version {}",
                    parsed.format_version
                ),
            });
        }
        Ok(parsed)
    }
}

/// Trait implemented by explicit host capabilities (HTTP, SQL, KV, LLM, Jin kernel, etc.).
pub trait CapabilityHandler: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn invoke(
        &self,
        request: &Value,
        limits: &OperationLimits,
    ) -> Result<Value, CapabilityError>;
}

/// Metadata summary returned by `CapabilityGateway::describe_capabilities`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CapabilityDescriptor {
    pub name: String,
    pub description: String,
}

#[derive(Debug)]
struct ReplayState {
    entries: Vec<CapabilityTranscriptEntry>,
    cursor: usize,
}

enum GatewayMode {
    Live,
    Record(Arc<Mutex<Vec<CapabilityTranscriptEntry>>>),
    Replay(Arc<Mutex<ReplayState>>),
}

/// Default-deny, metered capability router supporting live execution,
/// deterministic recording, and 100% offline deterministic replay.
pub struct CapabilityGateway {
    handlers: BTreeMap<String, Arc<dyn CapabilityHandler>>,
    allowlist: Option<BTreeSet<String>>,
    mode: GatewayMode,
}

impl Default for CapabilityGateway {
    fn default() -> Self {
        Self::new()
    }
}

impl CapabilityGateway {
    /// Creates an empty, live, default-deny gateway.
    pub fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
            allowlist: None,
            mode: GatewayMode::Live,
        }
    }

    /// Creates a gateway that executes live handlers and records every call
    /// into a deterministic transcript.
    pub fn new_recording() -> Self {
        Self {
            handlers: BTreeMap::new(),
            allowlist: None,
            mode: GatewayMode::Record(Arc::new(Mutex::new(Vec::new()))),
        }
    }

    /// Creates a 100% offline replay gateway backed exclusively by `transcript`.
    /// Live handlers are never invoked in replay mode.
    pub fn from_transcript(transcript: CapabilityTranscript) -> Self {
        Self {
            handlers: BTreeMap::new(),
            allowlist: None,
            mode: GatewayMode::Replay(Arc::new(Mutex::new(ReplayState {
                entries: transcript.entries,
                cursor: 0,
            }))),
        }
    }

    /// Registers a named capability handler.
    pub fn register<H>(&mut self, handler: H) -> &mut Self
    where
        H: CapabilityHandler + 'static,
    {
        self.handlers
            .insert(handler.name().to_owned(), Arc::new(handler));
        self
    }

    /// Registers a shared capability handler handle.
    pub fn register_arc(&mut self, handler: Arc<dyn CapabilityHandler>) -> &mut Self {
        self.handlers.insert(handler.name().to_owned(), handler);
        self
    }

    /// Restricts execution to an explicit allowlist of capability names.
    pub fn set_allowlist<I, S>(&mut self, allowed: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.allowlist = Some(allowed.into_iter().map(Into::into).collect());
        self
    }

    /// Lists registered capability descriptors in deterministic lexical order.
    pub fn describe_capabilities(&self) -> Vec<CapabilityDescriptor> {
        self.handlers
            .values()
            .filter(|h| self.is_allowed(h.name()))
            .map(|h| CapabilityDescriptor {
                name: h.name().to_owned(),
                description: h.description().to_owned(),
            })
            .collect()
    }

    /// Exports the recorded transcript (returns empty transcript if not recording).
    pub fn snapshot_transcript(&self) -> CapabilityTranscript {
        match &self.mode {
            GatewayMode::Record(buf) => {
                let guard = buf.lock().expect("capability recorder lock poisoned");
                CapabilityTranscript::new(guard.clone())
            }
            GatewayMode::Replay(state) => {
                let guard = state.lock().expect("capability replay lock poisoned");
                CapabilityTranscript::new(guard.entries.clone())
            }
            GatewayMode::Live => CapabilityTranscript::new(Vec::new()),
        }
    }

    /// Returns remaining unconsumed entries when running in replay mode.
    pub fn replay_remaining(&self) -> usize {
        match &self.mode {
            GatewayMode::Replay(state) => {
                let guard = state.lock().expect("capability replay lock poisoned");
                guard.entries.len().saturating_sub(guard.cursor)
            }
            _ => 0,
        }
    }

    fn is_allowed(&self, capability: &str) -> bool {
        match &self.allowlist {
            Some(set) => set.contains(capability),
            None => true,
        }
    }

    /// Invokes a named capability with cooperative cancellation, deadline,
    /// request/response byte limits, and optional record/replay verification.
    pub fn invoke(
        &self,
        capability: &str,
        request: &Value,
        limits: &OperationLimits,
        budget: &CapabilityBudget,
        usage: &mut CapabilityUsage,
    ) -> Result<Value, CapabilityError> {
        // 1. Cooperative cancellation & absolute deadline check BEFORE any work.
        check_limits(limits)?;

        // 2. Authorization / allowlist check.
        if !self.is_allowed(capability) {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::NotAuthorized {
                capability: capability.to_owned(),
            });
        }

        // 3. Call-count budget check.
        let next_calls = usage.calls.saturating_add(1);
        if next_calls > budget.max_calls {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_calls".to_owned(),
                limit: budget.max_calls as usize,
                attempted: next_calls as usize,
            });
        }

        // 4. Canonical request byte metering + SHA-256 digest.
        let req_bytes =
            serde_json::to_vec(request).map_err(|e| CapabilityError::InvalidPayload {
                message: format!("invalid JSON request payload: {e}"),
            })?;
        if req_bytes.len() > budget.max_request_bytes {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_request_bytes".to_owned(),
                limit: budget.max_request_bytes,
                attempted: req_bytes.len(),
            });
        }
        let next_total_req = usage.request_bytes.saturating_add(req_bytes.len());
        if next_total_req > budget.max_total_request_bytes {
            usage.denied_calls = usage.denied_calls.saturating_add(1);
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_total_request_bytes".to_owned(),
                limit: budget.max_total_request_bytes,
                attempted: next_total_req,
            });
        }
        let req_sha256 = sha256_hex(&req_bytes);

        // 5. Dispatch according to gateway mode (Replay never calls live handlers!).
        let outcome: Result<Value, CapabilityError> = match &self.mode {
            GatewayMode::Replay(state) => {
                let mut guard = state.lock().expect("capability replay lock poisoned");
                let seq = guard.cursor as u64;
                let Some(entry) = guard.entries.get(guard.cursor).cloned() else {
                    return Err(CapabilityError::ReplayExhausted {
                        seq,
                        capability: capability.to_owned(),
                    });
                };
                if entry.capability != capability || entry.request_sha256 != req_sha256 {
                    return Err(CapabilityError::ReplayMismatch {
                        seq,
                        expected_capability: entry.capability,
                        actual_capability: capability.to_owned(),
                        expected_request_sha256: entry.request_sha256,
                        actual_request_sha256: req_sha256,
                    });
                }
                guard.cursor += 1;
                usage.replayed_calls = usage.replayed_calls.saturating_add(1);
                match (entry.response, entry.error) {
                    (Some(val), None) => Ok(val),
                    (None, Some(err)) => Err(err),
                    _ => Err(CapabilityError::InvalidPayload {
                        message: format!("malformed transcript entry at seq {seq}"),
                    }),
                }
            }
            GatewayMode::Live | GatewayMode::Record(_) => {
                let Some(handler) = self.handlers.get(capability) else {
                    usage.denied_calls = usage.denied_calls.saturating_add(1);
                    return Err(CapabilityError::NotAuthorized {
                        capability: capability.to_owned(),
                    });
                };
                let res = handler.invoke(request, limits);
                if let GatewayMode::Record(buf) = &self.mode {
                    let mut guard = buf.lock().expect("capability recorder lock poisoned");
                    let seq = guard.len() as u64;
                    let (response, error) = match &res {
                        Ok(val) => (Some(val.clone()), None),
                        Err(err) => (None, Some(err.clone())),
                    };
                    guard.push(CapabilityTranscriptEntry {
                        seq,
                        capability: capability.to_owned(),
                        request_sha256: req_sha256,
                        request: request.clone(),
                        response,
                        error,
                    });
                }
                res
            }
        };

        // 6. Post-call cooperative cancellation & deadline check BEFORE committing output.
        check_limits(limits)?;

        // Commit call & request byte usage now that dispatch ran.
        usage.calls = next_calls;
        usage.request_bytes = next_total_req;

        let value = outcome?;

        // 7. Response byte metering BEFORE returning output to Qi.
        let resp_bytes =
            serde_json::to_vec(&value).map_err(|e| CapabilityError::InvalidPayload {
                message: format!("invalid JSON response payload: {e}"),
            })?;
        if resp_bytes.len() > budget.max_response_bytes {
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_response_bytes".to_owned(),
                limit: budget.max_response_bytes,
                attempted: resp_bytes.len(),
            });
        }
        let next_total_resp = usage.response_bytes.saturating_add(resp_bytes.len());
        if next_total_resp > budget.max_total_response_bytes {
            return Err(CapabilityError::BudgetExceeded {
                resource: "max_total_response_bytes".to_owned(),
                limit: budget.max_total_response_bytes,
                attempted: next_total_resp,
            });
        }
        usage.response_bytes = next_total_resp;
        Ok(value)
    }
}

pub(crate) fn check_limits(limits: &OperationLimits) -> Result<(), CapabilityError> {
    checkpoint(limits).map_err(|err| match err {
        lyi_vm::ValueError::Cancelled => CapabilityError::Cancelled,
        _ => CapabilityError::DeadlineExceeded,
    })
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
