//! Multi-tenant rule routing, atomic hot-swap, Ed25519 signature verification,
//! structured audit events, and Prometheus metrics export.
use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, VecDeque},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, RwLock,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use qi_frontend::QiSourceFile;
use ring::signature;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    limits::{OperationLimits, OperationUsage},
    program::{
        usage_to_json, BoundFunction, HostError, MeasuredInvocation, MeasuredPodInvocation,
        Program, SourceLocation, StageTimingsUs,
    },
    services::ServiceLimits,
    stdlib::StdAttachmentMode,
};

const MAX_RETAINED_AUDITS: usize = 4096;
const MAX_RETAINED_SHADOW_DIFFS: usize = 2048;
const RULE_CARTRIDGE_DOMAIN: &[u8] = b"Qi signed rule cartridge\0v1\0Ed25519\0";

#[derive(Debug, Clone, Serialize)]
pub struct DeploymentInfo {
    pub tenant_id: String,
    pub rule_version: String,
    pub bundle_sha256: String,
    pub deployed_at_ms: u64,
    pub has_previous: bool,
    pub has_shadow: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_version: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct ShadowConfig {
    /// Percentage (`0..=100`) of live invocations mirrored to the shadow rule.
    /// Uses a deterministic per-tenant counter (`call_index % 100 < sample_percent`).
    pub sample_percent: u8,
    /// Optional isolated instruction budget cap for shadow executions.
    pub max_instructions: Option<u64>,
    /// Optional isolated timeout cap (ms) for shadow executions.
    pub timeout_ms: Option<u64>,
}

impl Default for ShadowConfig {
    fn default() -> Self {
        Self {
            sample_percent: 100,
            max_instructions: None,
            timeout_ms: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShadowComparison {
    pub shadow_version: String,
    pub shadow_sha256: String,
    pub outcome: String,
    pub matched: bool,
    pub diff_fields: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow_error_code: Option<String>,
    pub shadow_instructions: u64,
    pub instruction_delta: i64,
    pub shadow_total_us: u64,
    pub duration_us_delta: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShadowDiffEvent {
    pub seq: u64,
    pub timestamp_unix_ms: u64,
    pub tenant_id: String,
    pub function_name: String,
    pub active_version: String,
    pub active_sha256: String,
    pub shadow_version: String,
    pub shadow_sha256: String,
    pub matched: bool,
    pub diff_fields: Vec<String>,
    pub args: Value,
    pub active_value: Option<Value>,
    pub shadow_value: Option<Value>,
    pub shadow_outcome: String,
    pub shadow_error_code: Option<String>,
    pub active_instructions: u64,
    pub shadow_instructions: u64,
    pub active_total_us: u64,
    pub shadow_total_us: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TenantSummary {
    pub tenant_id: String,
    pub active_version: Option<String>,
    pub active_sha256: Option<String>,
    pub previous_version: Option<String>,
    pub shadow_version: Option<String>,
    pub shadow_sha256: Option<String>,
    pub shadow_config: ShadowConfig,
    pub auto_rollback_policy: AutoRollbackPolicy,
    pub hot_swaps: u64,
    pub rollbacks: u64,
    pub auto_rollbacks: u64,
    pub calls_total: u64,
    pub calls_ok: u64,
    pub shadow_runs_total: u64,
    pub shadow_matched_total: u64,
    pub shadow_diff_total: u64,
    pub shadow_errors_total: u64,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct AutoRollbackPolicy {
    /// Number of consecutive qualifying failures before automatically restoring
    /// the previous rule version (`0` disables auto-rollback).
    pub max_consecutive_failures: u64,
    /// Whether `limit_exceeded` (timeout / instruction / memory cap) triggers rollback.
    pub rollback_on_limit_exceeded: bool,
    /// Whether `source_failure` (runtime trap / missing function) triggers rollback.
    pub rollback_on_source_failure: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuditEvent {
    pub seq: u64,
    pub timestamp_unix_ms: u64,
    pub tenant_id: String,
    pub rule_version: String,
    pub bundle_sha256: String,
    pub function_name: String,
    pub outcome: String,
    pub failure_stage: Option<String>,
    pub failure_code: Option<String>,
    pub auto_rollback_triggered: Option<String>,
    pub instructions: u64,
    pub execution_work: u64,
    pub value_work: u64,
    pub input_us: u64,
    pub run_us: u64,
    pub output_us: u64,
    pub total_us: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<ShadowComparison>,
}

#[derive(Debug)]
pub enum RegistryError {
    MissingTenant(String),
    NoPreviousVersion(String),
    NoShadowVersion(String),
    SignatureRejected(String),
    CompileFailed(HostError),
    InvalidInvocation(String),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingTenant(t) => write!(formatter, "no active rule deployed for tenant `{t}`"),
            Self::NoPreviousVersion(t) => {
                write!(formatter, "no previous rule version available to rollback for `{t}`")
            }
            Self::NoShadowVersion(t) => {
                write!(formatter, "no shadow rule version deployed for `{t}`")
            }
            Self::SignatureRejected(msg) => write!(formatter, "Ed25519 verification failed: {msg}"),
            Self::CompileFailed(err) => write!(formatter, "{}", err.describe(None)),
            Self::InvalidInvocation(msg) => formatter.write_str(msg),
        }
    }
}

impl std::error::Error for RegistryError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedRuleEnvelope {
    pub tenant_id: String,
    pub rule_version: String,
    pub payload_kind: String, // "sources" | "artifact_base64"
    pub payload_utf8: String,
    pub signature_hex: String,
}

impl SignedRuleEnvelope {
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let mut out = RULE_CARTRIDGE_DOMAIN.to_vec();
        for part in [
            self.tenant_id.as_str(),
            self.rule_version.as_str(),
            self.payload_kind.as_str(),
            self.payload_utf8.as_str(),
        ] {
            out.extend_from_slice(&(part.len() as u32).to_le_bytes());
            out.extend_from_slice(part.as_bytes());
        }
        out
    }

    pub fn verify_ed25519(&self, trusted_public_key: &[u8]) -> Result<(), RegistryError> {
        if trusted_public_key.len() != 32 {
            return Err(RegistryError::SignatureRejected(
                "trusted Ed25519 public key must be 32 raw bytes".into(),
            ));
        }
        let sig = decode_hex(&self.signature_hex, 64)
            .map_err(RegistryError::SignatureRejected)?;
        signature::UnparsedPublicKey::new(&signature::ED25519, trusted_public_key)
            .verify(&self.canonical_bytes(), &sig)
            .map_err(|_| RegistryError::SignatureRejected("Ed25519 signature mismatch".into()))
    }
}

fn decode_hex(text: &str, expected_bytes: usize) -> Result<Vec<u8>, String> {
    if text.len() != expected_bytes * 2
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || (b'A'..=b'F').contains(&b))
    {
        return Err("invalid hex encoding".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex byte".into()))
        .collect()
}

fn decode_hex_any(text: &str) -> Result<Vec<u8>, String> {
    if text.len() % 2 != 0
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || (b'A'..=b'F').contains(&b))
    {
        return Err("invalid hex encoding".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex byte".into()))
        .collect()
}

fn encode_hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

pub fn sign_rule_envelope(
    pkcs8_private_key: &[u8],
    tenant_id: &str,
    rule_version: &str,
    payload_kind: &str,
    payload_utf8: &str,
) -> Result<SignedRuleEnvelope, String> {
    use ring::signature;
    let key = signature::Ed25519KeyPair::from_pkcs8(pkcs8_private_key)
        .map_err(|_| "invalid Ed25519 PKCS8 private key".to_owned())?;
    let mut env = SignedRuleEnvelope {
        tenant_id: tenant_id.to_owned(),
        rule_version: rule_version.to_owned(),
        payload_kind: payload_kind.to_owned(),
        payload_utf8: payload_utf8.to_owned(),
        signature_hex: String::new(),
    };
    let sig = key.sign(&env.canonical_bytes());
    env.signature_hex = encode_hex_lower(sig.as_ref());
    Ok(env)
}

pub fn sign_artifact_envelope(
    pkcs8_private_key: &[u8],
    tenant_id: &str,
    rule_version: &str,
    artifact_bytes: &[u8],
) -> Result<SignedRuleEnvelope, String> {
    let payload_hex = encode_hex_lower(artifact_bytes);
    sign_rule_envelope(
        pkcs8_private_key,
        tenant_id,
        rule_version,
        "artifact_hex",
        &payload_hex,
    )
}

#[derive(Debug)]
struct ActiveSlot {
    tenant_id: String,
    rule_version: String,
    program: Arc<Program>,
    prebound: HashMap<String, BoundFunction>,
    deployed_at_ms: u64,
    consecutive_failures: AtomicU64,
}

impl ActiveSlot {
    fn new(tenant_id: String, rule_version: String, program: Arc<Program>, deployed_at_ms: u64) -> Self {
        let mut prebound = HashMap::new();
        for f in &program.verified().program().functions {
            if !f.name.starts_with("$qi$") {
                if let Ok(bound) = program.bind_any(&f.name) {
                    prebound.insert(f.name.clone(), bound);
                }
            }
        }
        Self {
            tenant_id,
            rule_version,
            program,
            prebound,
            deployed_at_ms,
            consecutive_failures: AtomicU64::new(0),
        }
    }
}

#[derive(Debug, Clone)]
struct HotTenantRoute {
    slot: Arc<ActiveSlot>,
    counters: Arc<TenantCounters>,
}

type RouteMap = HashMap<String, HotTenantRoute>;

static NEXT_REGISTRY_ID: AtomicU64 = AtomicU64::new(1);

const REG_TLS_SLOTS: usize = 4;

struct RegTlsEntry {
    registry_id: u64,
    epoch: u64,
    snapshot: Option<Arc<RouteMap>>,
}

impl Default for RegTlsEntry {
    fn default() -> Self {
        Self {
            registry_id: 0,
            epoch: 0,
            snapshot: None,
        }
    }
}

struct RegTlsCache {
    slots: [RegTlsEntry; REG_TLS_SLOTS],
    next_victim: usize,
}

impl Default for RegTlsCache {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| RegTlsEntry::default()),
            next_victim: 0,
        }
    }
}

thread_local! {
    static TLS_REGISTRY_ROUTES: RefCell<RegTlsCache> = RefCell::new(RegTlsCache::default());
}

fn clear_registry_tls(registry_id: u64) {
    let _ = TLS_REGISTRY_ROUTES.try_with(|tls| {
        if let Ok(mut cache) = tls.try_borrow_mut() {
            for slot in &mut cache.slots {
                if slot.registry_id == registry_id {
                    slot.registry_id = 0;
                    slot.epoch = 0;
                    slot.snapshot = None;
                }
            }
        }
    });
}

const COUNTER_STRIPES: usize = 64;
const COUNTER_STRIPE_MASK: usize = COUNTER_STRIPES - 1;

static NEXT_COUNTER_STRIPE: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static THREAD_COUNTER_STRIPE: Cell<usize> = const { Cell::new(usize::MAX) };
}

#[inline]
fn thread_counter_stripe() -> usize {
    THREAD_COUNTER_STRIPE.with(|cell| {
        let existing = cell.get();
        if existing != usize::MAX {
            existing
        } else {
            let assigned = NEXT_COUNTER_STRIPE.fetch_add(1, Ordering::Relaxed) & COUNTER_STRIPE_MASK;
            cell.set(assigned);
            assigned
        }
    })
}

#[derive(Debug, Default)]
#[repr(align(64))]
struct CounterStripe {
    calls_total: AtomicU64,
    calls_ok: AtomicU64,
    calls_limit_exceeded: AtomicU64,
    calls_cancelled: AtomicU64,
    calls_invalid_input: AtomicU64,
    calls_source_failure: AtomicU64,
    instructions_total: AtomicU64,
    duration_us_total: AtomicU64,
    shadow_runs_total: AtomicU64,
    shadow_matched_total: AtomicU64,
    shadow_diff_total: AtomicU64,
    shadow_errors_total: AtomicU64,
}

#[derive(Debug, Default)]
struct TenantEntry {
    active: Option<Arc<ActiveSlot>>,
    previous: Option<Arc<ActiveSlot>>,
    shadow: Option<Arc<ActiveSlot>>,
    counters: Arc<TenantCounters>,
    shadow_config: ShadowConfig,
    hot_swaps: u64,
    rollbacks: u64,
    auto_rollbacks: u64,
    auto_rollback_policy: AutoRollbackPolicy,
}

/// Cache-line-padded 64-stripe telemetry counters so 16–384+ core servers
/// experience zero cross-core atomic false sharing on hot rule invocations.
#[derive(Debug)]
struct TenantCounters {
    stripes: Box<[CounterStripe; COUNTER_STRIPES]>,
    shadow_sample_seq: AtomicU64,
}

impl Default for TenantCounters {
    fn default() -> Self {
        Self {
            stripes: Box::new(std::array::from_fn(|_| CounterStripe::default())),
            shadow_sample_seq: AtomicU64::new(0),
        }
    }
}

impl TenantCounters {
    #[inline]
    fn local(&self) -> &CounterStripe {
        &self.stripes[thread_counter_stripe()]
    }

    #[inline]
    fn record_ok(&self, instructions: u64, duration_us: u64) {
        let s = self.local();
        s.calls_total.fetch_add(1, Ordering::Relaxed);
        s.calls_ok.fetch_add(1, Ordering::Relaxed);
        if instructions != 0 {
            s.instructions_total.fetch_add(instructions, Ordering::Relaxed);
        }
        if duration_us != 0 {
            s.duration_us_total.fetch_add(duration_us, Ordering::Relaxed);
        }
    }

    #[inline]
    fn record_failure(&self, category: &str, instructions: u64) {
        let s = self.local();
        s.calls_total.fetch_add(1, Ordering::Relaxed);
        match category {
            "limit_exceeded" => {
                s.calls_limit_exceeded.fetch_add(1, Ordering::Relaxed);
            }
            "cancelled" => {
                s.calls_cancelled.fetch_add(1, Ordering::Relaxed);
            }
            "invalid_input" => {
                s.calls_invalid_input.fetch_add(1, Ordering::Relaxed);
            }
            _ => {
                s.calls_source_failure.fetch_add(1, Ordering::Relaxed);
            }
        }
        if instructions != 0 {
            s.instructions_total.fetch_add(instructions, Ordering::Relaxed);
        }
    }

    fn sum(&self, f: impl Fn(&CounterStripe) -> &AtomicU64) -> u64 {
        self.stripes
            .iter()
            .map(|stripe| f(stripe).load(Ordering::Relaxed))
            .sum()
    }
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug)]
pub struct MultiTenantInvokeSuccess {
    pub rule_version: String,
    pub bundle_sha256: String,
    pub invocation: MeasuredInvocation<Value>,
    pub audit: AuditEvent,
    pub shadow: Option<ShadowComparison>,
}

#[derive(Debug)]
pub struct MultiTenantInvokeFailure {
    pub rule_version: String,
    pub bundle_sha256: String,
    pub error: HostError,
    pub audit: AuditEvent,
}

/// Thread-safe multi-tenant rule router supporting atomic hot-swap, graceful
/// drain of in-flight invocations via `Arc<Program>`, instant rollback,
/// shadow dual-run evaluation, Ed25519 signature verification, audit trail,
/// and Prometheus metrics export.
///
/// Hot read-only dispatch (`invoke_pod` / `invoke_bin`) uses an immutable
/// RCU route snapshot cached per-thread with epoch validation and pre-bound
/// `BoundFunction` + `PodFunctionLayout` entries (0 locks, 0 `Arc::clone`,
/// 0 per-call re-binding across 16–384+ cores).
#[derive(Debug)]
pub struct MultiTenantRuleRegistry {
    registry_id: u64,
    route_epoch: AtomicU64,
    route_snapshot: RwLock<Arc<RouteMap>>,
    tenants: RwLock<BTreeMap<String, TenantEntry>>,
    counters: RwLock<BTreeMap<String, Arc<TenantCounters>>>,
    audits: RwLock<VecDeque<AuditEvent>>,
    shadow_diffs: RwLock<VecDeque<ShadowDiffEvent>>,
    next_seq: AtomicU64,
    next_shadow_seq: AtomicU64,
    max_audits: usize,
    max_shadow_diffs: usize,
}

impl Default for MultiTenantRuleRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MultiTenantRuleRegistry {
    fn drop(&mut self) {
        self.route_epoch.fetch_add(1, Ordering::Release);
        clear_registry_tls(self.registry_id);
    }
}

impl MultiTenantRuleRegistry {
    pub fn new() -> Self {
        Self {
            registry_id: NEXT_REGISTRY_ID.fetch_add(1, Ordering::Relaxed),
            route_epoch: AtomicU64::new(1),
            route_snapshot: RwLock::new(Arc::new(HashMap::new())),
            tenants: RwLock::new(BTreeMap::new()),
            counters: RwLock::new(BTreeMap::new()),
            audits: RwLock::new(VecDeque::with_capacity(256)),
            shadow_diffs: RwLock::new(VecDeque::with_capacity(256)),
            next_seq: AtomicU64::new(1),
            next_shadow_seq: AtomicU64::new(1),
            max_audits: MAX_RETAINED_AUDITS,
            max_shadow_diffs: MAX_RETAINED_SHADOW_DIFFS,
        }
    }

    fn publish_route_snapshot(&self, tenants: &BTreeMap<String, TenantEntry>) {
        let mut next = HashMap::with_capacity(tenants.len());
        for (tid, entry) in tenants {
            if let Some(ref active) = entry.active {
                next.insert(
                    tid.clone(),
                    HotTenantRoute {
                        slot: Arc::clone(active),
                        counters: Arc::clone(&entry.counters),
                    },
                );
            }
        }
        *self.route_snapshot.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(next);
        self.route_epoch.fetch_add(1, Ordering::Release);
    }

    /// Borrows the current active `HotTenantRoute` from the per-thread
    /// epoch-validated RCU snapshot with zero locks and zero `Arc::clone`.
    fn with_hot_route<R>(
        &self,
        tenant_id: &str,
        f: impl FnOnce(&HotTenantRoute) -> R,
    ) -> Result<R, RegistryError> {
        let cur_epoch = self.route_epoch.load(Ordering::Acquire);
        let reg_id = self.registry_id;
        let mut f_opt = Some(f);

        enum Probe<R> {
            Hit(R),
            MissingTenant,
            RefreshNeeded,
        }

        let probe = TLS_REGISTRY_ROUTES.try_with(|tls| {
            if let Ok(cache) = tls.try_borrow() {
                for slot in &cache.slots {
                    if slot.registry_id == reg_id && slot.epoch == cur_epoch {
                        if let Some(ref map) = slot.snapshot {
                            return match map.get(tenant_id) {
                                Some(route) => {
                                    let func = f_opt.take().expect("closure once");
                                    Probe::Hit(func(route))
                                }
                                None => Probe::MissingTenant,
                            };
                        }
                    }
                }
            }
            Probe::RefreshNeeded
        });

        match probe {
            Ok(Probe::Hit(res)) => return Ok(res),
            Ok(Probe::MissingTenant) => {
                return Err(RegistryError::MissingTenant(tenant_id.to_owned()));
            }
            _ => {}
        }

        // Cold TLS miss or post-hotswap epoch refresh: clone immutable Arc once per thread per deploy!
        let snap = Arc::clone(&*self.route_snapshot.read().unwrap_or_else(|e| e.into_inner()));
        let fill_epoch = self.route_epoch.load(Ordering::Acquire);
        let _ = TLS_REGISTRY_ROUTES.try_with(|tls| {
            if let Ok(mut cache) = tls.try_borrow_mut() {
                let idx = cache
                    .slots
                    .iter()
                    .position(|s| s.registry_id == reg_id || s.snapshot.is_none())
                    .unwrap_or_else(|| {
                        let v = cache.next_victim;
                        cache.next_victim = (v + 1) % REG_TLS_SLOTS;
                        v
                    });
                cache.slots[idx] = RegTlsEntry {
                    registry_id: reg_id,
                    epoch: fill_epoch,
                    snapshot: Some(Arc::clone(&snap)),
                };
            }
        });
        match snap.get(tenant_id) {
            Some(route) => {
                let func = f_opt.take().expect("closure once");
                Ok(func(route))
            }
            None => Err(RegistryError::MissingTenant(tenant_id.to_owned())),
        }
    }

    pub fn deploy_program(
        &self,
        tenant_id: &str,
        rule_version: &str,
        program: Program,
    ) -> DeploymentInfo {
        self.commit_program(tenant_id, rule_version, Arc::new(program))
    }

    pub fn deploy_shadow_program(
        &self,
        tenant_id: &str,
        rule_version: &str,
        program: Program,
    ) -> DeploymentInfo {
        self.commit_shadow_program(tenant_id, rule_version, Arc::new(program))
    }

    pub fn deploy_sources(
        &self,
        tenant_id: &str,
        rule_version: &str,
        files: &[QiSourceFile],
        std_mode: StdAttachmentMode,
    ) -> Result<DeploymentInfo, RegistryError> {
        let program = Program::compile_with_std(files, std_mode)
            .map_err(RegistryError::CompileFailed)?;
        Ok(self.commit_program(tenant_id, rule_version, Arc::new(program)))
    }

    pub fn deploy_artifact(
        &self,
        tenant_id: &str,
        rule_version: &str,
        artifact_bytes: &[u8],
    ) -> Result<DeploymentInfo, RegistryError> {
        let program = Program::from_artifact_bytes(artifact_bytes)
            .map_err(RegistryError::CompileFailed)?;
        Ok(self.commit_program(tenant_id, rule_version, Arc::new(program)))
    }

    pub fn deploy_signed_sources(
        &self,
        envelope: &SignedRuleEnvelope,
        trusted_public_key: &[u8],
        std_mode: StdAttachmentMode,
    ) -> Result<DeploymentInfo, RegistryError> {
        envelope.verify_ed25519(trusted_public_key)?;
        if envelope.payload_kind != "sources" {
            return Err(RegistryError::SignatureRejected(format!(
                "expected payload_kind `sources`, got `{}`",
                envelope.payload_kind
            )));
        }
        let files: Vec<QiSourceFile> =
            if let Ok(parsed) = serde_json::from_str::<Vec<serde_json::Value>>(&envelope.payload_utf8) {
                parsed
                    .into_iter()
                    .map(|item| {
                        Ok(QiSourceFile {
                            name: item["name"]
                                .as_str()
                                .ok_or_else(|| RegistryError::SignatureRejected("missing source name".into()))?
                                .to_owned(),
                            text: item["text"]
                                .as_str()
                                .ok_or_else(|| RegistryError::SignatureRejected("missing source text".into()))?
                                .to_owned(),
                        })
                    })
                    .collect::<Result<Vec<_>, RegistryError>>()?
            } else {
                vec![QiSourceFile {
                    name: "src/main.qi".into(),
                    text: envelope.payload_utf8.clone(),
                }]
            };
        self.deploy_sources(&envelope.tenant_id, &envelope.rule_version, &files, std_mode)
    }

    pub fn deploy_signed_artifact(
        &self,
        envelope: &SignedRuleEnvelope,
        trusted_public_key: &[u8],
    ) -> Result<DeploymentInfo, RegistryError> {
        envelope.verify_ed25519(trusted_public_key)?;
        if envelope.payload_kind != "artifact_hex" {
            return Err(RegistryError::SignatureRejected(format!(
                "expected payload_kind `artifact_hex`, got `{}`",
                envelope.payload_kind
            )));
        }
        let bytes = decode_hex_any(&envelope.payload_utf8)
            .map_err(RegistryError::SignatureRejected)?;
        self.deploy_artifact(&envelope.tenant_id, &envelope.rule_version, &bytes)
    }

    pub fn deploy_shadow_sources(
        &self,
        tenant_id: &str,
        rule_version: &str,
        files: &[QiSourceFile],
        std_mode: StdAttachmentMode,
    ) -> Result<DeploymentInfo, RegistryError> {
        let program = Program::compile_with_std(files, std_mode)
            .map_err(RegistryError::CompileFailed)?;
        Ok(self.commit_shadow_program(tenant_id, rule_version, Arc::new(program)))
    }

    pub fn deploy_shadow_artifact(
        &self,
        tenant_id: &str,
        rule_version: &str,
        artifact_bytes: &[u8],
    ) -> Result<DeploymentInfo, RegistryError> {
        let program = Program::from_artifact_bytes(artifact_bytes)
            .map_err(RegistryError::CompileFailed)?;
        Ok(self.commit_shadow_program(tenant_id, rule_version, Arc::new(program)))
    }

    pub fn deploy_shadow_signed_sources(
        &self,
        envelope: &SignedRuleEnvelope,
        trusted_public_key: &[u8],
        std_mode: StdAttachmentMode,
    ) -> Result<DeploymentInfo, RegistryError> {
        envelope.verify_ed25519(trusted_public_key)?;
        if envelope.payload_kind != "sources" {
            return Err(RegistryError::SignatureRejected(format!(
                "expected payload_kind `sources`, got `{}`",
                envelope.payload_kind
            )));
        }
        let files = parse_envelope_sources(&envelope.payload_utf8)?;
        self.deploy_shadow_sources(&envelope.tenant_id, &envelope.rule_version, &files, std_mode)
    }

    pub fn deploy_shadow_signed_artifact(
        &self,
        envelope: &SignedRuleEnvelope,
        trusted_public_key: &[u8],
    ) -> Result<DeploymentInfo, RegistryError> {
        envelope.verify_ed25519(trusted_public_key)?;
        if envelope.payload_kind != "artifact_hex" {
            return Err(RegistryError::SignatureRejected(format!(
                "expected payload_kind `artifact_hex`, got `{}`",
                envelope.payload_kind
            )));
        }
        let bytes = decode_hex_any(&envelope.payload_utf8)
            .map_err(RegistryError::SignatureRejected)?;
        self.deploy_shadow_artifact(&envelope.tenant_id, &envelope.rule_version, &bytes)
    }

    pub fn set_shadow_config(&self, tenant_id: &str, mut config: ShadowConfig) {
        config.sample_percent = config.sample_percent.min(100);
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants.entry(tenant_id.to_owned()).or_default();
        entry.shadow_config = config;
    }

    pub fn promote_shadow(&self, tenant_id: &str) -> Result<DeploymentInfo, RegistryError> {
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants
            .get_mut(tenant_id)
            .ok_or_else(|| RegistryError::MissingTenant(tenant_id.to_owned()))?;
        let shadow = entry
            .shadow
            .take()
            .ok_or_else(|| RegistryError::NoShadowVersion(tenant_id.to_owned()))?;
        shadow.consecutive_failures.store(0, Ordering::SeqCst);
        if let Some(old_active) = entry.active.replace(shadow.clone()) {
            entry.previous = Some(old_active);
            entry.hot_swaps += 1;
        }
        let info = DeploymentInfo {
            tenant_id: shadow.tenant_id.clone(),
            rule_version: shadow.rule_version.clone(),
            bundle_sha256: shadow.program.sha256().to_owned(),
            deployed_at_ms: shadow.deployed_at_ms,
            has_previous: entry.previous.is_some(),
            has_shadow: false,
            shadow_version: None,
        };
        self.publish_route_snapshot(&tenants);
        Ok(info)
    }

    pub fn clear_shadow(&self, tenant_id: &str) -> bool {
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        tenants
            .get_mut(tenant_id)
            .and_then(|e| e.shadow.take())
            .is_some()
    }

    pub fn set_auto_rollback(&self, tenant_id: &str, policy: AutoRollbackPolicy) {
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants.entry(tenant_id.to_owned()).or_default();
        entry.auto_rollback_policy = policy;
    }

    fn commit_shadow_program(
        &self,
        tenant_id: &str,
        rule_version: &str,
        program: Arc<Program>,
    ) -> DeploymentInfo {
        let sha = program.sha256().to_owned();
        let now = now_unix_ms();
        let slot = Arc::new(ActiveSlot::new(
            tenant_id.to_owned(),
            rule_version.to_owned(),
            program,
            now,
        ));
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants.entry(tenant_id.to_owned()).or_default();
        entry.shadow = Some(slot);
        {
            let mut counters = self.counters.write().unwrap_or_else(|e| e.into_inner());
            counters
                .entry(tenant_id.to_owned())
                .or_insert_with(|| Arc::clone(&entry.counters));
        }
        DeploymentInfo {
            tenant_id: tenant_id.to_owned(),
            rule_version: rule_version.to_owned(),
            bundle_sha256: sha,
            deployed_at_ms: now,
            has_previous: entry.previous.is_some(),
            has_shadow: true,
            shadow_version: Some(rule_version.to_owned()),
        }
    }

    fn commit_program(
        &self,
        tenant_id: &str,
        rule_version: &str,
        program: Arc<Program>,
    ) -> DeploymentInfo {
        let sha = program.sha256().to_owned();
        let now = now_unix_ms();
        let slot = Arc::new(ActiveSlot::new(
            tenant_id.to_owned(),
            rule_version.to_owned(),
            program,
            now,
        ));
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants.entry(tenant_id.to_owned()).or_default();
        {
            let mut counters = self.counters.write().unwrap_or_else(|e| e.into_inner());
            counters
                .entry(tenant_id.to_owned())
                .or_insert_with(|| Arc::clone(&entry.counters));
        }
        if let Some(old) = entry.active.take() {
            entry.previous = Some(old);
            entry.hot_swaps += 1;
        }
        let has_previous = entry.previous.is_some();
        let shadow_version = entry.shadow.as_ref().map(|s| s.rule_version.clone());
        let has_shadow = shadow_version.is_some();
        entry.active = Some(slot);
        self.publish_route_snapshot(&tenants);
        DeploymentInfo {
            tenant_id: tenant_id.to_owned(),
            rule_version: rule_version.to_owned(),
            bundle_sha256: sha,
            deployed_at_ms: now,
            has_previous,
            has_shadow,
            shadow_version,
        }
    }

    pub fn rollback(&self, tenant_id: &str) -> Result<DeploymentInfo, RegistryError> {
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants
            .get_mut(tenant_id)
            .ok_or_else(|| RegistryError::MissingTenant(tenant_id.to_owned()))?;
        let previous = entry
            .previous
            .take()
            .ok_or_else(|| RegistryError::NoPreviousVersion(tenant_id.to_owned()))?;
        let old_active = entry.active.replace(previous.clone());
        if let Some(old) = old_active {
            entry.previous = Some(old);
        }
        entry.rollbacks += 1;
        let shadow_version = entry.shadow.as_ref().map(|s| s.rule_version.clone());
        let info = DeploymentInfo {
            tenant_id: previous.tenant_id.clone(),
            rule_version: previous.rule_version.clone(),
            bundle_sha256: previous.program.sha256().to_owned(),
            deployed_at_ms: previous.deployed_at_ms,
            has_previous: entry.previous.is_some(),
            has_shadow: shadow_version.is_some(),
            shadow_version,
        };
        self.publish_route_snapshot(&tenants);
        Ok(info)
    }

    pub fn active_info(&self, tenant_id: &str) -> Option<DeploymentInfo> {
        let tenants = self.tenants.read().unwrap_or_else(|e| e.into_inner());
        let entry = tenants.get(tenant_id)?;
        let active = entry.active.as_ref()?;
        let shadow_version = entry.shadow.as_ref().map(|s| s.rule_version.clone());
        Some(DeploymentInfo {
            tenant_id: active.tenant_id.clone(),
            rule_version: active.rule_version.clone(),
            bundle_sha256: active.program.sha256().to_owned(),
            deployed_at_ms: active.deployed_at_ms,
            has_previous: entry.previous.is_some(),
            has_shadow: shadow_version.is_some(),
            shadow_version,
        })
    }

    pub fn list_tenants(&self) -> Vec<TenantSummary> {
        let tenants = self.tenants.read().unwrap_or_else(|e| e.into_inner());
        let counters = self.counters.read().unwrap_or_else(|e| e.into_inner());
        tenants
            .iter()
            .map(|(tenant_id, entry)| {
                let c = counters.get(tenant_id);
                TenantSummary {
                    tenant_id: tenant_id.clone(),
                    active_version: entry.active.as_ref().map(|s| s.rule_version.clone()),
                    active_sha256: entry.active.as_ref().map(|s| s.program.sha256().to_owned()),
                    previous_version: entry.previous.as_ref().map(|s| s.rule_version.clone()),
                    shadow_version: entry.shadow.as_ref().map(|s| s.rule_version.clone()),
                    shadow_sha256: entry.shadow.as_ref().map(|s| s.program.sha256().to_owned()),
                    shadow_config: entry.shadow_config,
                    auto_rollback_policy: entry.auto_rollback_policy,
                    hot_swaps: entry.hot_swaps,
                    rollbacks: entry.rollbacks,
                    auto_rollbacks: entry.auto_rollbacks,
                    calls_total: c.map(|x| x.sum(|s| &s.calls_total)).unwrap_or(0),
                    calls_ok: c.map(|x| x.sum(|s| &s.calls_ok)).unwrap_or(0),
                    shadow_runs_total: c
                        .map(|x| x.sum(|s| &s.shadow_runs_total))
                        .unwrap_or(0),
                    shadow_matched_total: c
                        .map(|x| x.sum(|s| &s.shadow_matched_total))
                        .unwrap_or(0),
                    shadow_diff_total: c
                        .map(|x| x.sum(|s| &s.shadow_diff_total))
                        .unwrap_or(0),
                    shadow_errors_total: c
                        .map(|x| x.sum(|s| &s.shadow_errors_total))
                        .unwrap_or(0),
                }
            })
            .collect()
    }

    fn tenant_slots_and_counters(
        &self,
        tenant_id: &str,
    ) -> Result<(Arc<ActiveSlot>, Option<(Arc<ActiveSlot>, ShadowConfig)>, Arc<TenantCounters>), RegistryError>
    {
        let tenants = self.tenants.read().unwrap_or_else(|e| e.into_inner());
        let entry = tenants
            .get(tenant_id)
            .ok_or_else(|| RegistryError::MissingTenant(tenant_id.to_owned()))?;
        let active = entry
            .active
            .clone()
            .ok_or_else(|| RegistryError::MissingTenant(tenant_id.to_owned()))?;
        let shadow = entry.shadow.clone().map(|s| (s, entry.shadow_config));
        let counters = Arc::clone(&entry.counters);
        Ok((active, shadow, counters))
    }

    pub fn invoke_json(
        &self,
        tenant_id: &str,
        function_name: &str,
        args_json: &[u8],
        limits: &OperationLimits,
        service_limits: &ServiceLimits,
    ) -> Result<Result<MultiTenantInvokeSuccess, MultiTenantInvokeFailure>, RegistryError> {
        let (slot, shadow_pair, counters) = self.tenant_slots_and_counters(tenant_id)?;
        // Note: `slot` holds an `Arc<Program>`. Even if another thread hot-swaps
        // or rolls back this tenant mid-flight, this invocation drains safely
        // on the snapshot it acquired at entry.
        let bound = match slot.program.bind_any(function_name) {
            Ok(bound) => bound,
            Err(error) => {
                let audit = self.record_failure(&slot, &counters, function_name, &error);
                return Ok(Err(MultiTenantInvokeFailure {
                    rule_version: slot.rule_version.clone(),
                    bundle_sha256: slot.program.sha256().to_owned(),
                    error,
                    audit,
                }));
            }
        };

        match slot
            .program
            .invoke_json_bytes(&bound, args_json, limits, service_limits)
        {
            Ok(invocation) => {
                let shadow = if let Some((shadow_slot, shadow_cfg)) = shadow_pair {
                    let sample_idx = counters.shadow_sample_seq.fetch_add(1, Ordering::Relaxed);
                    if shadow_cfg.sample_percent > 0
                        && (sample_idx % 100) < u64::from(shadow_cfg.sample_percent)
                    {
                        Some(self.execute_shadow(
                            &slot,
                            &shadow_slot,
                            shadow_cfg,
                            &counters,
                            function_name,
                            args_json,
                            &invocation,
                            limits,
                            service_limits,
                        ))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let audit =
                    self.record_success(&slot, &counters, function_name, &invocation, shadow.clone());
                Ok(Ok(MultiTenantInvokeSuccess {
                    rule_version: slot.rule_version.clone(),
                    bundle_sha256: slot.program.sha256().to_owned(),
                    invocation,
                    audit,
                    shadow,
                }))
            }
            Err(error) => {
                let audit = self.record_failure(&slot, &counters, function_name, &error);
                Ok(Err(MultiTenantInvokeFailure {
                    rule_version: slot.rule_version.clone(),
                    bundle_sha256: slot.program.sha256().to_owned(),
                    error,
                    audit,
                }))
            }
        }
    }

    /// Zero-JSON multi-tenant binary POD invocation (`QI_JIN_POD_ABI_V1`).
    ///
    /// Executes against the tenant's per-thread RCU route snapshot with pre-bound
    /// function & `PodFunctionLayout` entries (0 `RwLock`, 0 `Arc::clone`, 0 per-call
    /// `bind_any`), full cooperative limits, striped counters, and health auto-rollback.
    pub fn invoke_pod(
        &self,
        tenant_id: &str,
        function_name: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<Result<MeasuredPodInvocation, HostError>, RegistryError> {
        self.with_hot_route(tenant_id, |route| {
            let slot = &route.slot;
            let counters = &route.counters;
            let bound_owned;
            let bound: &BoundFunction = if let Some(b) = slot.prebound.get(function_name) {
                b
            } else {
                match slot.program.bind_any(function_name) {
                    Ok(b) => {
                        bound_owned = b;
                        &bound_owned
                    }
                    Err(error) => {
                        let _ = self.record_failure(slot, counters, function_name, &error);
                        return Err(error);
                    }
                }
            };
            match slot.program.invoke_pod(bound, in_bytes, out_buf, limits) {
                Ok(inv) => {
                    if slot.consecutive_failures.load(Ordering::Relaxed) != 0 {
                        slot.consecutive_failures.store(0, Ordering::Relaxed);
                    }
                    let instructions = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
                    counters.record_ok(instructions, inv.timings.total_us);
                    Ok(inv)
                }
                Err(error) => {
                    let _ = self.record_failure(slot, counters, function_name, &error);
                    Err(error)
                }
            }
        })
    }

    /// Zero-JSON multi-tenant binary wire invocation (`QI_BIN_ABI_V1`).
    pub fn invoke_bin(
        &self,
        tenant_id: &str,
        function_name: &str,
        args_bin: &[u8],
        limits: &OperationLimits,
    ) -> Result<Result<MeasuredInvocation<Vec<u8>>, HostError>, RegistryError> {
        self.with_hot_route(tenant_id, |route| {
            let slot = &route.slot;
            let counters = &route.counters;
            let bound_owned;
            let bound: &BoundFunction = if let Some(b) = slot.prebound.get(function_name) {
                b
            } else {
                match slot.program.bind_any(function_name) {
                    Ok(b) => {
                        bound_owned = b;
                        &bound_owned
                    }
                    Err(error) => {
                        let _ = self.record_failure(slot, counters, function_name, &error);
                        return Err(error);
                    }
                }
            };
            match slot.program.invoke_bin(bound, args_bin, limits) {
                Ok(inv) => {
                    if slot.consecutive_failures.load(Ordering::Relaxed) != 0 {
                        slot.consecutive_failures.store(0, Ordering::Relaxed);
                    }
                    let instructions = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
                    counters.record_ok(instructions, inv.timings.total_us);
                    Ok(inv)
                }
                Err(error) => {
                    let _ = self.record_failure(slot, counters, function_name, &error);
                    Err(error)
                }
            }
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_shadow(
        &self,
        active_slot: &Arc<ActiveSlot>,
        shadow_slot: &Arc<ActiveSlot>,
        shadow_cfg: ShadowConfig,
        counters: &TenantCounters,
        function_name: &str,
        args_json: &[u8],
        active_inv: &MeasuredInvocation<Value>,
        base_limits: &OperationLimits,
        service_limits: &ServiceLimits,
    ) -> ShadowComparison {
        counters.local().shadow_runs_total.fetch_add(1, Ordering::Relaxed);
        let active_instructions = active_inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
        let active_total_us = active_inv.timings.total_us;
        let shadow_limits = build_shadow_limits(base_limits, shadow_cfg);

        let shadow_outcome_res = match shadow_slot.program.bind_any(function_name) {
            Ok(bound) => shadow_slot
                .program
                .invoke_json_bytes(&bound, args_json, &shadow_limits, service_limits),
            Err(err) => Err(err),
        };

        let comparison = match shadow_outcome_res {
            Ok(shadow_inv) => {
                let shadow_instructions = shadow_inv
                    .usage
                    .execution
                    .map(|e| e.instructions)
                    .unwrap_or(0);
                let shadow_total_us = shadow_inv.timings.total_us;
                let diff_fields = diff_json_fields(&active_inv.value, &shadow_inv.value);
                let matched = diff_fields.is_empty();
                if matched {
                    counters.local().shadow_matched_total.fetch_add(1, Ordering::Relaxed);
                } else {
                    counters.local().shadow_diff_total.fetch_add(1, Ordering::Relaxed);
                }
                ShadowComparison {
                    shadow_version: shadow_slot.rule_version.clone(),
                    shadow_sha256: shadow_slot.program.sha256().to_owned(),
                    outcome: "ok".into(),
                    matched,
                    diff_fields,
                    shadow_value: Some(shadow_inv.value),
                    shadow_error_code: None,
                    shadow_instructions,
                    instruction_delta: shadow_instructions as i64 - active_instructions as i64,
                    shadow_total_us,
                    duration_us_delta: shadow_total_us as i64 - active_total_us as i64,
                }
            }
            Err(err) => {
                counters.local().shadow_errors_total.fetch_add(1, Ordering::Relaxed);
                counters.local().shadow_diff_total.fetch_add(1, Ordering::Relaxed);
                let shadow_instructions = err.usage.execution.map(|e| e.instructions).unwrap_or(0);
                ShadowComparison {
                    shadow_version: shadow_slot.rule_version.clone(),
                    shadow_sha256: shadow_slot.program.sha256().to_owned(),
                    outcome: err.category().to_owned(),
                    matched: false,
                    diff_fields: vec!["$error".into()],
                    shadow_value: None,
                    shadow_error_code: Some(err.code()),
                    shadow_instructions,
                    instruction_delta: shadow_instructions as i64 - active_instructions as i64,
                    shadow_total_us: 0,
                    duration_us_delta: -(active_total_us as i64),
                }
            }
        };

        let parsed_args = serde_json::from_slice::<Value>(args_json).unwrap_or(Value::Null);
        let diff_event = ShadowDiffEvent {
            seq: self.next_shadow_seq.fetch_add(1, Ordering::Relaxed),
            timestamp_unix_ms: now_unix_ms(),
            tenant_id: active_slot.tenant_id.clone(),
            function_name: function_name.to_owned(),
            active_version: active_slot.rule_version.clone(),
            active_sha256: active_slot.program.sha256().to_owned(),
            shadow_version: comparison.shadow_version.clone(),
            shadow_sha256: comparison.shadow_sha256.clone(),
            matched: comparison.matched,
            diff_fields: comparison.diff_fields.clone(),
            args: parsed_args,
            active_value: Some(active_inv.value.clone()),
            shadow_value: comparison.shadow_value.clone(),
            shadow_outcome: comparison.outcome.clone(),
            shadow_error_code: comparison.shadow_error_code.clone(),
            active_instructions,
            shadow_instructions: comparison.shadow_instructions,
            active_total_us,
            shadow_total_us: comparison.shadow_total_us,
        };
        self.push_shadow_diff(diff_event);
        comparison
    }

    fn maybe_auto_rollback(&self, failing_slot: &Arc<ActiveSlot>, category: &str) -> Option<String> {
        let policy = {
            let tenants = self.tenants.read().unwrap_or_else(|e| e.into_inner());
            tenants.get(&failing_slot.tenant_id)?.auto_rollback_policy
        };
        if policy.max_consecutive_failures == 0 {
            return None;
        }
        let qualifies = (category == "limit_exceeded" && policy.rollback_on_limit_exceeded)
            || (category == "source_failure" && policy.rollback_on_source_failure);
        if !qualifies {
            return None;
        }
        let streak = failing_slot.consecutive_failures.fetch_add(1, Ordering::SeqCst) + 1;
        if streak < policy.max_consecutive_failures {
            return None;
        }
        let mut tenants = self.tenants.write().unwrap_or_else(|e| e.into_inner());
        let entry = tenants.get_mut(&failing_slot.tenant_id)?;
        let active_matches = entry
            .active
            .as_ref()
            .is_some_and(|cur| Arc::ptr_eq(cur, failing_slot));
        if !active_matches {
            return None;
        }
        let previous = entry.previous.take()?;
        previous.consecutive_failures.store(0, Ordering::SeqCst);
        let restored_version = previous.rule_version.clone();
        let old = entry.active.replace(previous);
        if let Some(old_slot) = old {
            entry.previous = Some(old_slot);
        }
        entry.rollbacks += 1;
        entry.auto_rollbacks += 1;
        self.publish_route_snapshot(&tenants);
        Some(restored_version)
    }

    fn record_success(
        &self,
        slot: &Arc<ActiveSlot>,
        counters: &TenantCounters,
        function_name: &str,
        inv: &MeasuredInvocation<Value>,
        shadow: Option<ShadowComparison>,
    ) -> AuditEvent {
        if slot.consecutive_failures.load(Ordering::Relaxed) != 0 {
            slot.consecutive_failures.store(0, Ordering::Relaxed);
        }
        let instructions = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
        let execution_work = inv.usage.execution.map(|e| e.work).unwrap_or(0);
        let value_work = inv.usage.runtime_values.map(|v| v.work).unwrap_or(0);
        counters.record_ok(instructions, inv.timings.total_us);
        let event = AuditEvent {
            seq: self.next_seq.fetch_add(1, Ordering::Relaxed),
            timestamp_unix_ms: now_unix_ms(),
            tenant_id: slot.tenant_id.clone(),
            rule_version: slot.rule_version.clone(),
            bundle_sha256: slot.program.sha256().to_owned(),
            function_name: function_name.to_owned(),
            outcome: "ok".into(),
            failure_stage: None,
            failure_code: None,
            auto_rollback_triggered: None,
            instructions,
            execution_work,
            value_work,
            input_us: inv.timings.input_us,
            run_us: inv.timings.run_us,
            output_us: inv.timings.output_us,
            total_us: inv.timings.total_us,
            shadow,
        };
        self.push_audit(event.clone());
        event
    }

    fn record_failure(
        &self,
        slot: &Arc<ActiveSlot>,
        counters: &TenantCounters,
        function_name: &str,
        error: &HostError,
    ) -> AuditEvent {
        let instructions = error.usage.execution.map(|e| e.instructions).unwrap_or(0);
        let execution_work = error.usage.execution.map(|e| e.work).unwrap_or(0);
        let value_work = error.usage.runtime_values.map(|v| v.work).unwrap_or(0);
        let cat = error.category();
        counters.record_failure(cat, instructions);
        let auto_rollback_triggered = self.maybe_auto_rollback(slot, cat);
        let event = AuditEvent {
            seq: self.next_seq.fetch_add(1, Ordering::Relaxed),
            timestamp_unix_ms: now_unix_ms(),
            tenant_id: slot.tenant_id.clone(),
            rule_version: slot.rule_version.clone(),
            bundle_sha256: slot.program.sha256().to_owned(),
            function_name: function_name.to_owned(),
            outcome: cat.to_owned(),
            failure_stage: Some(format!("{:?}", error.stage).to_lowercase()),
            failure_code: Some(error.code()),
            auto_rollback_triggered,
            instructions,
            execution_work,
            value_work,
            input_us: 0,
            run_us: 0,
            output_us: 0,
            total_us: 0,
            shadow: None,
        };
        self.push_audit(event.clone());
        event
    }

    fn push_shadow_diff(&self, event: ShadowDiffEvent) {
        let mut diffs = self.shadow_diffs.write().unwrap_or_else(|e| e.into_inner());
        while diffs.len() >= self.max_shadow_diffs {
            diffs.pop_front();
        }
        diffs.push_back(event);
    }

    pub fn recent_shadow_diffs(
        &self,
        tenant_id: Option<&str>,
        only_mismatches: bool,
        limit: usize,
    ) -> Vec<ShadowDiffEvent> {
        let diffs = self.shadow_diffs.read().unwrap_or_else(|e| e.into_inner());
        let filtered: Vec<ShadowDiffEvent> = diffs
            .iter()
            .filter(|e| tenant_id.is_none_or(|t| e.tenant_id == t))
            .filter(|e| !only_mismatches || !e.matched)
            .cloned()
            .collect();
        let len = filtered.len();
        let take = limit.min(len);
        filtered.into_iter().skip(len - take).collect()
    }

    fn push_audit(&self, event: AuditEvent) {
        let mut audits = self.audits.write().unwrap_or_else(|e| e.into_inner());
        while audits.len() >= self.max_audits {
            audits.pop_front();
        }
        audits.push_back(event);
    }

    pub fn recent_audits(&self, limit: usize) -> Vec<AuditEvent> {
        let audits = self.audits.read().unwrap_or_else(|e| e.into_inner());
        let len = audits.len();
        let take = limit.min(len);
        audits.iter().skip(len - take).cloned().collect()
    }

    pub fn prometheus_metrics(&self) -> String {
        let tenants = self.tenants.read().unwrap_or_else(|e| e.into_inner());
        let counters = self.counters.read().unwrap_or_else(|e| e.into_inner());
        let mut out = String::new();
        out.push_str("# HELP qi_rule_calls_total Total Qi rule invocations by tenant and outcome\n");
        out.push_str("# TYPE qi_rule_calls_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            for (outcome, val) in [
                ("ok", c.sum(|s| &s.calls_ok)),
                ("limit_exceeded", c.sum(|s| &s.calls_limit_exceeded)),
                ("cancelled", c.sum(|s| &s.calls_cancelled)),
                ("invalid_input", c.sum(|s| &s.calls_invalid_input)),
                ("source_failure", c.sum(|s| &s.calls_source_failure)),
            ] {
                out.push_str(&format!(
                    "qi_rule_calls_total{{tenant=\"{t}\",outcome=\"{outcome}\"}} {val}\n"
                ));
            }
        }
        out.push_str("# HELP qi_rule_instructions_total Cumulative VM instructions executed per tenant\n");
        out.push_str("# TYPE qi_rule_instructions_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_rule_instructions_total{{tenant=\"{t}\"}} {}\n",
                c.sum(|s| &s.instructions_total)
            ));
        }
        out.push_str("# HELP qi_rule_duration_microseconds_total Cumulative rule execution microseconds per tenant\n");
        out.push_str("# TYPE qi_rule_duration_microseconds_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_rule_duration_microseconds_total{{tenant=\"{t}\"}} {}\n",
                c.sum(|s| &s.duration_us_total)
            ));
        }
        out.push_str("# HELP qi_rule_hot_swaps_total Successful atomic hot-swaps per tenant\n");
        out.push_str("# TYPE qi_rule_hot_swaps_total counter\n");
        for (tenant, entry) in tenants.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_rule_hot_swaps_total{{tenant=\"{t}\"}} {}\n",
                entry.hot_swaps
            ));
        }
        out.push_str("# HELP qi_rule_rollbacks_total Rollbacks per tenant\n");
        out.push_str("# TYPE qi_rule_rollbacks_total counter\n");
        for (tenant, entry) in tenants.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_rule_rollbacks_total{{tenant=\"{t}\"}} {}\n",
                entry.rollbacks
            ));
        }
        out.push_str("# HELP qi_rule_auto_rollbacks_total Health-triggered automatic rollbacks per tenant\n");
        out.push_str("# TYPE qi_rule_auto_rollbacks_total counter\n");
        for (tenant, entry) in tenants.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_rule_auto_rollbacks_total{{tenant=\"{t}\"}} {}\n",
                entry.auto_rollbacks
            ));
        }
        out.push_str("# HELP qi_shadow_runs_total Total shadow dual-run evaluations per tenant\n");
        out.push_str("# TYPE qi_shadow_runs_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_shadow_runs_total{{tenant=\"{t}\"}} {}\n",
                c.sum(|s| &s.shadow_runs_total)
            ));
        }
        out.push_str("# HELP qi_shadow_matched_total Shadow evaluations matching active output per tenant\n");
        out.push_str("# TYPE qi_shadow_matched_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_shadow_matched_total{{tenant=\"{t}\"}} {}\n",
                c.sum(|s| &s.shadow_matched_total)
            ));
        }
        out.push_str("# HELP qi_shadow_diff_total Shadow evaluations differing from active output (including shadow errors) per tenant\n");
        out.push_str("# TYPE qi_shadow_diff_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_shadow_diff_total{{tenant=\"{t}\"}} {}\n",
                c.sum(|s| &s.shadow_diff_total)
            ));
        }
        out.push_str("# HELP qi_shadow_errors_total Shadow evaluations aborted by limit/error without affecting active traffic\n");
        out.push_str("# TYPE qi_shadow_errors_total counter\n");
        for (tenant, c) in counters.iter() {
            let t = escape_prom_label(tenant);
            out.push_str(&format!(
                "qi_shadow_errors_total{{tenant=\"{t}\"}} {}\n",
                c.sum(|s| &s.shadow_errors_total)
            ));
        }
        out
    }
}

fn parse_envelope_sources(payload_utf8: &str) -> Result<Vec<QiSourceFile>, RegistryError> {
    if let Ok(parsed) = serde_json::from_str::<Vec<serde_json::Value>>(payload_utf8) {
        parsed
            .into_iter()
            .map(|item| {
                Ok(QiSourceFile {
                    name: item["name"]
                        .as_str()
                        .ok_or_else(|| RegistryError::SignatureRejected("missing source name".into()))?
                        .to_owned(),
                    text: item["text"]
                        .as_str()
                        .ok_or_else(|| RegistryError::SignatureRejected("missing source text".into()))?
                        .to_owned(),
                })
            })
            .collect()
    } else {
        Ok(vec![QiSourceFile {
            name: "src/main.qi".into(),
            text: payload_utf8.to_owned(),
        }])
    }
}

fn build_shadow_limits(base: &OperationLimits, cfg: ShadowConfig) -> OperationLimits {
    let mut shadow = base.clone();
    shadow.execution.execution.cancellation = lyi_vm::CancellationToken::default();
    if let Some(max_ins) = cfg.max_instructions {
        shadow.execution.execution.max_instructions =
            shadow.execution.execution.max_instructions.min(max_ins);
    }
    if let Some(ms) = cfg.timeout_ms {
        shadow.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(ms));
    }
    shadow
}

fn diff_json_fields(active: &Value, shadow: &Value) -> Vec<String> {
    if active == shadow {
        return Vec::new();
    }
    match (active, shadow) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys = BTreeSet::new();
            for k in a.keys() {
                keys.insert(k.as_str());
            }
            for k in b.keys() {
                keys.insert(k.as_str());
            }
            keys.into_iter()
                .filter(|k| a.get(*k) != b.get(*k))
                .map(str::to_owned)
                .collect()
        }
        _ => vec!["$".to_owned()],
    }
}

fn escape_prom_label(input: &str) -> String {
    input
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

pub fn format_invocation_success_json(inv: &MeasuredInvocation<Value>) -> Value {
    serde_json::json!({
        "ok": true,
        "outcome": "ok",
        "value": inv.value,
        "stdout": inv.stdout,
        "usage": usage_to_json(&inv.usage, Some(&inv.timings)),
    })
}

pub fn format_host_error_json(error: &HostError, sources: Option<&lyi_diagnostics::SourceMap>) -> Value {
    serde_json::json!({
        "ok": false,
        "outcome": error.category(),
        "stage": format!("{:?}", error.stage).to_lowercase(),
        "code": error.code(),
        "message": error.describe(sources),
        "location": error.location.as_ref().map(|loc: &SourceLocation| serde_json::json!({
            "source_name": loc.source_name,
            "line": loc.line,
            "column": loc.column,
        })),
        "usage": usage_to_json(&error.usage, None),
    })
}

pub fn format_usage_only(usage: &OperationUsage, timings: Option<&StageTimingsUs>) -> Value {
    usage_to_json(usage, timings)
}
