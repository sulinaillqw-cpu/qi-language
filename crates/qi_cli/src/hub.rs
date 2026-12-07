//! Lightweight zero-unsafe multi-tenant signed cartridge control plane (`qi hub serve`).
//!
//! Serves Ed25519-verified `.lybc` / source rule envelopes over HTTP with:
//! - Live `MultiTenantRuleRegistry` (active / previous / shadow slots + auto-rollback)
//! - Shadow dual-run diff inspection and `qi replay`-compatible JSONL export
//! - SHA-256 cartridge revocation enforcement
//! - Prometheus `/metrics` exposition and a zero-dependency web operations console (`GET /`)

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    governance::{
        format_host_error_json, format_invocation_success_json, AutoRollbackPolicy,
        MultiTenantRuleRegistry, ShadowConfig, SignedRuleEnvelope,
    },
    services::ServiceLimits,
    OperationLimits, Program, StdAttachmentMode,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::artifact::fingerprint;
use crate::CliError;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_CONCURRENT_CONNS: usize = 16;
const MAX_AUDIT_WEBHOOK_INFLIGHT: usize = 8;

#[derive(Clone)]
enum HubTrust {
    StaticKey {
        active_key: Vec<u8>,
        key_id: String,
    },
    RootTrust {
        root_pub: Vec<u8>,
        expected_source: String,
        version: u64,
        expires: u64,
        active_key: Vec<u8>,
        active_key_id: String,
        revoked_key_ids: BTreeSet<String>,
    },
}

impl HubTrust {
    fn from_static_key(active_key: Vec<u8>) -> Self {
        let key_id = fingerprint(&active_key);
        Self::StaticKey { active_key, key_id }
    }

    fn from_root_trust(
        root_pub: Vec<u8>,
        expected_source: String,
        keys_data: &[u8],
    ) -> Result<Self, CliError> {
        let verified = crate::release::verify_keys_json(keys_data, &root_pub, &expected_source)?;
        Ok(Self::RootTrust {
            root_pub,
            expected_source,
            version: verified.version,
            expires: verified.expires,
            active_key: verified.active_key,
            active_key_id: verified.active_key_id,
            revoked_key_ids: verified.revoked.into_iter().collect(),
        })
    }

    fn verify_envelope(&self, envelope: &SignedRuleEnvelope) -> Result<String, (u16, String)> {
        match self {
            Self::StaticKey { active_key, key_id } => {
                envelope
                    .verify_ed25519(active_key)
                    .map_err(|e| (403, e.to_string()))?;
                Ok(key_id.clone())
            }
            Self::RootTrust {
                expires,
                active_key,
                active_key_id,
                ..
            } => {
                let now = now_unix_secs();
                if now >= *expires {
                    return Err((
                        403,
                        "trusted keys.json has expired; push refreshed keys.json via POST /api/v1/keys"
                            .into(),
                    ));
                }
                envelope
                    .verify_ed25519(active_key)
                    .map_err(|e| (403, e.to_string()))?;
                Ok(active_key_id.clone())
            }
        }
    }

    fn summary_json(&self) -> Value {
        match self {
            Self::StaticKey { key_id, .. } => json!({
                "mode": "static_key",
                "active_key_id": key_id,
            }),
            Self::RootTrust {
                expected_source,
                version,
                expires,
                active_key_id,
                revoked_key_ids,
                ..
            } => json!({
                "mode": "root_trust",
                "source": expected_source,
                "keys_version": version,
                "expires": expires,
                "active_key_id": active_key_id,
                "revoked_key_count": revoked_key_ids.len(),
                "revoked_key_ids": revoked_key_ids,
            }),
        }
    }
}

const MAX_AUDIT_RING_EVENTS: usize = 256;

struct AuditSink {
    jsonl_path: Option<PathBuf>,
    jsonl_lock: Mutex<()>,
    webhook_url: Option<String>,
    webhook_inflight: Arc<AtomicUsize>,
    recent: Mutex<VecDeque<Value>>,
}

impl AuditSink {
    fn new(jsonl_path: Option<PathBuf>, webhook_url: Option<String>) -> Self {
        Self {
            jsonl_path,
            jsonl_lock: Mutex::new(()),
            webhook_url,
            webhook_inflight: Arc::new(AtomicUsize::new(0)),
            recent: Mutex::new(VecDeque::new()),
        }
    }

    fn recent_events(&self, limit: usize) -> Vec<Value> {
        let guard = self.recent.lock().unwrap_or_else(|e| e.into_inner());
        let cap = limit.min(MAX_AUDIT_RING_EVENTS);
        guard.iter().rev().take(cap).cloned().collect()
    }

    fn emit(&self, event: &str, details: Value) {
        let record = json!({
            "schema": 1,
            "ts_unix_ms": now_unix_ms(),
            "service": "qi-hub",
            "event": event,
            "details": details,
        });
        {
            let mut ring = self.recent.lock().unwrap_or_else(|e| e.into_inner());
            if ring.len() >= MAX_AUDIT_RING_EVENTS {
                ring.pop_front();
            }
            ring.push_back(record.clone());
        }
        if self.jsonl_path.is_none() && self.webhook_url.is_none() {
            return;
        }
        let line = record.to_string();
        if let Some(path) = &self.jsonl_path {
            let _guard = self.jsonl_lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(file, "{line}");
            }
        }
        if let Some(url) = &self.webhook_url {
            let prev = self.webhook_inflight.fetch_add(1, Ordering::SeqCst);
            if prev < MAX_AUDIT_WEBHOOK_INFLIGHT {
                let url_cl = url.clone();
                let payload = line.into_bytes();
                let counter = Arc::clone(&self.webhook_inflight);
                thread::spawn(move || {
                    let config = ureq::Agent::config_builder()
                        .timeout_global(Some(Duration::from_secs(3)))
                        .build();
                    let agent = ureq::Agent::new_with_config(config);
                    let _ = agent
                        .post(&url_cl)
                        .header("Content-Type", "application/json")
                        .send(payload.as_slice());
                    counter.fetch_sub(1, Ordering::SeqCst);
                });
            } else {
                self.webhook_inflight.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

#[derive(Default)]
struct TenantEnvelopes {
    active: Option<SignedRuleEnvelope>,
    previous: Option<SignedRuleEnvelope>,
    shadow: Option<SignedRuleEnvelope>,
}

struct HubState {
    registry: MultiTenantRuleRegistry,
    trust: RwLock<HubTrust>,
    admin_token: Option<String>,
    storage_dir: Option<PathBuf>,
    audit: AuditSink,
    envelopes: RwLock<BTreeMap<String, TenantEnvelopes>>,
    revoked_sha256: RwLock<BTreeSet<String>>,
}

impl HubState {
    fn new(
        trust: HubTrust,
        storage_dir: Option<PathBuf>,
        admin_token: Option<String>,
        audit_jsonl: Option<PathBuf>,
        audit_webhook: Option<String>,
    ) -> Result<Self, CliError> {
        let state = Self {
            registry: MultiTenantRuleRegistry::new(),
            trust: RwLock::new(trust),
            admin_token,
            storage_dir,
            audit: AuditSink::new(audit_jsonl, audit_webhook),
            envelopes: RwLock::new(BTreeMap::new()),
            revoked_sha256: RwLock::new(BTreeSet::new()),
        };
        state.load_from_disk()?;
        Ok(state)
    }

    fn is_admin_authorized(&self, authorization_header: Option<&str>) -> bool {
        let Some(expected) = &self.admin_token else {
            return true;
        };
        let Some(header) = authorization_header else {
            return false;
        };
        let Some(provided) = header.strip_prefix("Bearer ") else {
            return false;
        };
        constant_time_eq(provided.as_bytes(), expected.as_bytes())
    }

    fn rotate_keys_json(&self, raw_keys: &[u8], persist: bool) -> Result<Value, (u16, String)> {
        let mut trust_guard = self.trust.write().unwrap_or_else(|e| e.into_inner());
        let HubTrust::RootTrust {
            root_pub,
            expected_source,
            version,
            expires,
            active_key,
            active_key_id,
            revoked_key_ids,
        } = &mut *trust_guard
        else {
            return Err((
                400,
                "hub is running in static --public-key mode; start with --trust-root to rotate keys.json"
                    .into(),
            ));
        };

        let incoming = crate::release::verify_keys_json(raw_keys, root_pub, expected_source)
            .map_err(|e| (403, e.render()))?;
        let incoming_revoked: BTreeSet<String> = incoming.revoked.into_iter().collect();

        if incoming.version < *version {
            return Err((
                403,
                format!(
                    "keys.json version rollback rejected: incoming v{} < current v{}",
                    incoming.version, *version
                ),
            ));
        }
        if incoming.version == *version && incoming.active_key_id != *active_key_id {
            return Err((
                403,
                "keys.json active_key changed without a version increment".into(),
            ));
        }
        if !revoked_key_ids.is_subset(&incoming_revoked) {
            return Err((
                403,
                "keys.json dropped previously revoked key IDs".into(),
            ));
        }
        if incoming.active_key_id != *active_key_id && !incoming_revoked.contains(active_key_id) {
            return Err((
                403,
                format!(
                    "rotated-out signing key `{active_key_id}` must remain listed in revoked"
                ),
            ));
        }

        if persist {
            if let Some(root) = &self.storage_dir {
                fs::create_dir_all(root).map_err(|e| (500, format!("cannot create hub dir: {e}")))?;
                fs::write(root.join("keys.json"), raw_keys)
                    .map_err(|e| (500, format!("failed to persist keys.json: {e}")))?;
            }
        }

        *version = incoming.version;
        *expires = incoming.expires;
        *active_key = incoming.active_key;
        *active_key_id = incoming.active_key_id;
        *revoked_key_ids = incoming_revoked;

        Ok(json!({
            "ok": true,
            "trust": trust_guard.summary_json(),
        }))
    }

    fn load_from_disk(&self) -> Result<(), CliError> {
        let Some(root) = &self.storage_dir else {
            return Ok(());
        };
        fs::create_dir_all(root.join("tenants")).map_err(|e| {
            CliError::InvalidProject(format!("cannot create hub dir `{}`: {e}", root.display()))
        })?;
        // Reload persisted keys.json if it is a valid newer successor so restarts
        // never roll back live key rotations.
        let persisted_keys = root.join("keys.json");
        if persisted_keys.is_file() {
            if let Ok(data) = fs::read(&persisted_keys) {
                let _ = self.rotate_keys_json(&data, false);
            }
        }
        let revoked_path = root.join("revoked.json");
        if revoked_path.is_file() {
            let text = fs::read_to_string(&revoked_path).map_err(|e| {
                CliError::InvalidProject(format!("cannot read `{}`: {e}", revoked_path.display()))
            })?;
            let list: Vec<String> = serde_json::from_str(&text).map_err(|e| {
                CliError::InvalidProject(format!("invalid `{}`: {e}", revoked_path.display()))
            })?;
            let mut guard = self.revoked_sha256.write().unwrap_or_else(|e| e.into_inner());
            for item in list {
                guard.insert(item.to_ascii_lowercase());
            }
        }
        let tenants_dir = root.join("tenants");
        if let Ok(entries) = fs::read_dir(&tenants_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Some(tenant_name) = path.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if !is_valid_tenant_id(tenant_name) {
                    continue;
                }
                for (file, slot) in [
                    ("previous.envelope.json", "active"),
                    ("active.envelope.json", "active"),
                    ("shadow.envelope.json", "shadow"),
                ] {
                    let env_path = path.join(file);
                    if env_path.is_file() {
                        if let Ok(text) = fs::read_to_string(&env_path) {
                            if let Ok(env) = serde_json::from_str::<SignedRuleEnvelope>(&text) {
                                let _ = self.deploy_envelope_internal(env, slot, false);
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn persist_tenant(&self, tenant_id: &str) -> Result<(), String> {
        let Some(root) = &self.storage_dir else {
            return Ok(());
        };
        let dir = root.join("tenants").join(tenant_id);
        fs::create_dir_all(&dir).map_err(|e| format!("cannot create tenant dir: {e}"))?;
        let guard = self.envelopes.read().unwrap_or_else(|e| e.into_inner());
        let Some(slot) = guard.get(tenant_id) else {
            return Ok(());
        };
        write_or_remove(&dir.join("active.envelope.json"), slot.active.as_ref())?;
        write_or_remove(&dir.join("previous.envelope.json"), slot.previous.as_ref())?;
        write_or_remove(&dir.join("shadow.envelope.json"), slot.shadow.as_ref())?;
        Ok(())
    }

    fn persist_revoked(&self) -> Result<(), String> {
        let Some(root) = &self.storage_dir else {
            return Ok(());
        };
        let guard = self.revoked_sha256.read().unwrap_or_else(|e| e.into_inner());
        let list: Vec<&String> = guard.iter().collect();
        let bytes = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
        fs::write(root.join("revoked.json"), bytes).map_err(|e| e.to_string())
    }

    fn deploy_envelope_internal(
        &self,
        envelope: SignedRuleEnvelope,
        slot: &str,
        persist: bool,
    ) -> Result<Value, (u16, String)> {
        if !is_valid_tenant_id(&envelope.tenant_id) {
            return Err((
                400,
                "invalid tenant_id (use 1..=64 ASCII letters, digits, `.`, `-`, `_`)".into(),
            ));
        }
        if slot != "active" && slot != "shadow" {
            return Err((400, "slot must be `active` or `shadow`".into()));
        }
        let verified_key_id = {
            let trust = self.trust.read().unwrap_or_else(|e| e.into_inner());
            trust.verify_envelope(&envelope)?
        };

        let env_sha = sha256_hex(&envelope.canonical_bytes());
        let payload_sha = sha256_hex(envelope.payload_utf8.as_bytes());
        {
            let revoked = self.revoked_sha256.read().unwrap_or_else(|e| e.into_inner());
            if revoked.contains(&env_sha) || revoked.contains(&payload_sha) {
                return Err((403, "cartridge digest has been revoked".into()));
            }
        }

        let is_shadow = slot == "shadow";
        let program = match envelope.payload_kind.as_str() {
            "artifact_hex" => {
                let bytes = decode_hex_bytes_any(&envelope.payload_utf8)
                    .map_err(|e| (400, format!("invalid artifact hex: {e}")))?;
                Program::from_artifact_bytes(&bytes).map_err(|e| (400, e.describe(None)))?
            }
            "sources" => {
                let files = parse_envelope_source_files(&envelope.payload_utf8)
                    .map_err(|e| (400, e))?;
                Program::compile_with_std(&files, StdAttachmentMode::Auto)
                    .map_err(|e| (400, e.describe(None)))?
            }
            other => {
                return Err((
                    400,
                    format!("unsupported envelope payload_kind `{other}`"),
                ));
            }
        };

        // Check bundle_sha256 revocation BEFORE committing to registry so a
        // first-time tenant deploy of a revoked bundle can NEVER enter memory.
        {
            let revoked = self.revoked_sha256.read().unwrap_or_else(|e| e.into_inner());
            if revoked.contains(program.sha256()) {
                return Err((403, "bundle_sha256 has been revoked".into()));
            }
        }

        let dep = if is_shadow {
            self.registry
                .deploy_shadow_program(&envelope.tenant_id, &envelope.rule_version, program)
        } else {
            self.registry
                .deploy_program(&envelope.tenant_id, &envelope.rule_version, program)
        };

        let tenant_id = envelope.tenant_id.clone();
        {
            let mut guard = self.envelopes.write().unwrap_or_else(|e| e.into_inner());
            let entry = guard.entry(tenant_id.clone()).or_default();
            if is_shadow {
                entry.shadow = Some(envelope);
            } else {
                if let Some(old) = entry.active.take() {
                    entry.previous = Some(old);
                }
                entry.active = Some(envelope);
            }
        }
        if persist {
            self.persist_tenant(&tenant_id)
                .map_err(|e| (500, format!("failed to persist envelope: {e}")))?;
        }
        Ok(json!({
            "ok": true,
            "slot": slot,
            "envelope_sha256": env_sha,
            "signer_key_id": verified_key_id,
            "deployment": dep,
        }))
    }
}

fn write_or_remove(path: &Path, env: Option<&SignedRuleEnvelope>) -> Result<(), String> {
    match env {
        Some(e) => {
            let bytes = serde_json::to_vec_pretty(e).map_err(|err| err.to_string())?;
            fs::write(path, bytes).map_err(|err| err.to_string())
        }
        None => {
            if path.exists() {
                let _ = fs::remove_file(path);
            }
            Ok(())
        }
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn decode_hex_bytes_any(text: &str) -> Result<Vec<u8>, String> {
    let trimmed = text.trim();
    if trimmed.len() % 2 != 0
        || !trimmed.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err("invalid hex encoding".into());
    }
    (0..trimmed.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&trimmed[i..i + 2], 16).map_err(|_| "invalid hex byte".into()))
        .collect()
}

fn parse_envelope_source_files(payload_utf8: &str) -> Result<Vec<QiSourceFile>, String> {
    if let Ok(parsed) = serde_json::from_str::<Vec<Value>>(payload_utf8) {
        parsed
            .into_iter()
            .map(|item| {
                Ok(QiSourceFile {
                    name: item["name"]
                        .as_str()
                        .ok_or_else(|| "missing source name".to_owned())?
                        .to_owned(),
                    text: item["text"]
                        .as_str()
                        .ok_or_else(|| "missing source text".to_owned())?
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

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn is_valid_tenant_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && id != "."
        && id != ".."
}

fn decode_hex_key(spec: &str) -> Result<Vec<u8>, CliError> {
    let raw = if Path::new(spec).is_file() {
        fs::read_to_string(spec).map_err(|e| {
            CliError::InvalidProject(format!("cannot read public key `{spec}`: {e}"))
        })?
    } else {
        spec.to_owned()
    };
    let trimmed = raw.trim();
    if trimmed.len() != 64
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || (b'A'..=b'F').contains(&b))
    {
        return Err(CliError::Usage(
            "`--public-key` must be a 64-char Ed25519 hex string or path to a key file".into(),
        ));
    }
    (0..64)
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&trimmed[i..i + 2], 16)
                .map_err(|_| CliError::Usage("invalid hex in `--public-key`".into()))
        })
        .collect()
}

pub(crate) fn dispatch(action: &str, args: &[String]) -> Result<String, CliError> {
    match action {
        "serve" => cmd_serve(args),
        other => Err(CliError::Usage(format!(
            "unknown `qi hub` subcommand `{other}`; expected `serve`"
        ))),
    }
}

fn cmd_serve(args: &[String]) -> Result<String, CliError> {
    let mut bind = "127.0.0.1:8787".to_owned();
    let mut pub_spec: Option<String> = None;
    let mut trust_root: Option<PathBuf> = None;
    let mut keys_path: Option<PathBuf> = None;
    let mut expected_source: Option<String> = None;
    let mut storage_dir: Option<PathBuf> = None;
    let mut audit_jsonl: Option<PathBuf> = None;
    let mut audit_webhook: Option<String> = None;
    let mut max_requests: Option<usize> = None;
    let mut admin_token: Option<String> = std::env::var("QI_HUB_ADMIN_TOKEN")
        .ok()
        .filter(|s| !s.is_empty());

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                bind = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi hub serve --bind` requires ADDR".into()))?
                    .clone();
            }
            "--public-key" => {
                i += 1;
                pub_spec = Some(
                    args.get(i)
                        .ok_or_else(|| {
                            CliError::Usage("`qi hub serve --public-key` requires FILE|HEX".into())
                        })?
                        .clone(),
                );
            }
            "--trust-root" => {
                i += 1;
                trust_root = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --trust-root` requires FILE".into())
                })?));
            }
            "--keys" => {
                i += 1;
                keys_path = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --keys` requires keys.json FILE".into())
                })?));
            }
            "--source" => {
                i += 1;
                expected_source = Some(
                    args.get(i)
                        .ok_or_else(|| {
                            CliError::Usage("`qi hub serve --source` requires URL".into())
                        })?
                        .clone(),
                );
            }
            "--dir" => {
                i += 1;
                storage_dir = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --dir` requires a directory".into())
                })?));
            }
            "--audit-jsonl" => {
                i += 1;
                audit_jsonl = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --audit-jsonl` requires FILE".into())
                })?));
            }
            "--audit-webhook" => {
                i += 1;
                let url = args
                    .get(i)
                    .ok_or_else(|| {
                        CliError::Usage("`qi hub serve --audit-webhook` requires URL".into())
                    })?
                    .clone();
                if !url.starts_with("https://") && !url.starts_with("http://") {
                    return Err(CliError::Usage(
                        "`--audit-webhook` must start with https:// or http://".into(),
                    ));
                }
                audit_webhook = Some(url);
            }
            "--admin-token" => {
                i += 1;
                let tok = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --admin-token` requires SECRET".into())
                })?;
                if tok.is_empty() {
                    return Err(CliError::Usage("`--admin-token` must not be empty".into()));
                }
                admin_token = Some(tok.clone());
            }
            "--max-requests" => {
                i += 1;
                let text = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --max-requests` requires an integer".into())
                })?;
                max_requests = Some(text.parse::<usize>().map_err(|_| {
                    CliError::Usage("`--max-requests` must be a non-negative integer".into())
                })?);
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown `qi hub serve` flag `{other}`"
                )))
            }
        }
        i += 1;
    }

    let trust = if let Some(root_path) = trust_root {
        if pub_spec.is_some() {
            return Err(CliError::Usage(
                "`--public-key` and `--trust-root` are mutually exclusive".into(),
            ));
        }
        let keys_file = keys_path.ok_or_else(|| {
            CliError::Usage("`qi hub serve --trust-root` also requires `--keys <keys.json>`".into())
        })?;
        let source = expected_source.ok_or_else(|| {
            CliError::Usage("`qi hub serve --trust-root` also requires `--source <URL>`".into())
        })?;
        let root_pub = crate::release::read_root_public_key_bytes(&root_path)?;
        let keys_data = fs::read(&keys_file).map_err(|e| {
            CliError::InvalidProject(format!("cannot read `{}`: {e}", keys_file.display()))
        })?;
        HubTrust::from_root_trust(root_pub, source, &keys_data)?
    } else {
        let pub_spec = pub_spec.ok_or_else(|| {
            CliError::Usage(
                "`qi hub serve` requires `--public-key <FILE|HEX>` or `--trust-root <FILE> --keys <FILE> --source <URL>`"
                    .into(),
            )
        })?;
        HubTrust::from_static_key(decode_hex_key(&pub_spec)?)
    };

    let listener = TcpListener::bind(&bind).map_err(|e| {
        CliError::InvalidProject(format!("cannot bind qi hub on `{bind}`: {e}"))
    })?;
    let actual_addr = listener
        .local_addr()
        .map_err(|e| CliError::InvalidProject(format!("cannot read bound address: {e}")))?;
    if !is_loopback_addr(actual_addr) && admin_token.is_none() {
        return Err(CliError::Usage(
            "binding `qi hub serve` to a non-loopback address requires `--admin-token <SECRET>` (or `QI_HUB_ADMIN_TOKEN`)".into(),
        ));
    }

    let state = Arc::new(HubState::new(
        trust,
        storage_dir,
        admin_token,
        audit_jsonl,
        audit_webhook,
    )?);

    println!("QI_HUB_LISTENING http://{actual_addr}");
    let _ = std::io::stdout().flush();

    let active_conns = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    let mut handled: usize = 0;
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(_) => continue,
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let prev = active_conns.fetch_add(1, Ordering::SeqCst);
        if prev >= MAX_CONCURRENT_CONNS {
            active_conns.fetch_sub(1, Ordering::SeqCst);
            let body = json!({"ok": false, "error": "server busy: too many concurrent connections"}).to_string();
            write_http_response(&mut stream, 503, "application/json; charset=utf-8", body.as_bytes());
            continue;
        }
        let state_cl = Arc::clone(&state);
        let active_cl = Arc::clone(&active_conns);
        let jh = thread::spawn(move || {
            handle_connection(&mut stream, &state_cl);
            active_cl.fetch_sub(1, Ordering::SeqCst);
        });
        handles.push(jh);
        if handles.len() > MAX_CONCURRENT_CONNS * 4 {
            handles.retain(|h| !h.is_finished());
        }
        handled += 1;
        if let Some(limit) = max_requests {
            if handled >= limit {
                break;
            }
        }
    }
    for jh in handles {
        let _ = jh.join();
    }

    Ok(format!("qi hub served {handled} request(s) on http://{actual_addr}"))
}

fn is_loopback_addr(addr: SocketAddr) -> bool {
    addr.ip().is_loopback()
}

#[derive(Debug)]
struct HttpRequest {
    method: String,
    path: String,
    query: String,
    authorization: Option<String>,
    body: Vec<u8>,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_remaining: usize,
) -> Result<Option<String>, (u16, String)> {
    let mut line = String::new();
    let bytes = reader
        .take((max_remaining + 1) as u64)
        .read_line(&mut line)
        .map_err(|e| (400, format!("read failed: {e}")))?;
    if bytes == 0 {
        return Ok(None);
    }
    if bytes > max_remaining {
        return Err((431, "headers exceed 64 KiB limit".into()));
    }
    Ok(Some(line))
}

fn read_http_request<R: Read>(stream: R) -> Result<HttpRequest, (u16, String)> {
    let mut reader = BufReader::new(stream);
    let Some(request_line) = read_bounded_line(&mut reader, MAX_HEADER_BYTES)? else {
        return Err((400, "empty request".into()));
    };
    let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return Err((400, "malformed HTTP request line".into()));
    }
    let method = parts[0].to_ascii_uppercase();
    let raw_target = parts[1];
    let (path, query) = match raw_target.split_once('?') {
        Some((p, q)) => (p.to_owned(), q.to_owned()),
        None => (raw_target.to_owned(), String::new()),
    };

    let mut header_bytes = request_line.len();
    let mut content_length: Option<usize> = None;
    let mut authorization: Option<String> = None;
    loop {
        let remaining = MAX_HEADER_BYTES.saturating_sub(header_bytes);
        let Some(line) = read_bounded_line(&mut reader, remaining)? else {
            break;
        };
        header_bytes += line.len();
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            let trimmed_name = name.trim();
            if trimmed_name.eq_ignore_ascii_case("content-length") {
                if content_length.is_some() {
                    return Err((400, "duplicate Content-Length header".into()));
                }
                let parsed = val
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| (400, "invalid Content-Length".into()))?;
                if parsed > MAX_BODY_BYTES {
                    return Err((413, "request body exceeds 16 MiB limit".into()));
                }
                content_length = Some(parsed);
            } else if trimmed_name.eq_ignore_ascii_case("authorization") {
                authorization = Some(val.trim().to_owned());
            }
        }
    }

    let content_length = content_length.unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|e| (400, format!("incomplete request body: {e}")))?;
    }
    Ok(HttpRequest {
        method,
        path,
        query,
        authorization,
        body,
    })
}

fn write_http_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn parse_query_params(query: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(k.to_owned(), v.to_owned());
        } else {
            map.insert(pair.to_owned(), String::new());
        }
    }
    map
}

fn handle_connection(stream: &mut TcpStream, state: &HubState) {
    let req = match read_http_request(&mut *stream) {
        Ok(r) => r,
        Err((code, msg)) => {
            let body = json!({"ok": false, "error": msg}).to_string();
            write_http_response(stream, code, "application/json; charset=utf-8", body.as_bytes());
            return;
        }
    };

    let (status, content_type, body) = route_request(&req, state);
    write_http_response(stream, status, content_type, &body);
}

fn json_resp(status: u16, val: Value) -> (u16, &'static str, Vec<u8>) {
    (
        status,
        "application/json; charset=utf-8",
        val.to_string().into_bytes(),
    )
}

fn route_request(req: &HttpRequest, state: &HubState) -> (u16, &'static str, Vec<u8>) {
    let segments: Vec<&str> = req
        .path
        .trim_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();

    let needs_admin = matches!(
        (req.method.as_str(), segments.as_slice()),
        ("POST", ["api", "v1", "deploy"])
            | ("POST", ["api", "v1", "revoke"])
            | ("POST", ["api", "v1", "keys"])
            | ("POST", ["api", "v1", "tenants", _, "shadow-config"])
            | ("POST", ["api", "v1", "tenants", _, "promote"])
            | ("POST", ["api", "v1", "tenants", _, "rollback"])
            | ("POST", ["api", "v1", "tenants", _, "clear-shadow"])
            | ("GET", ["api", "v1", "shadow-diffs"])
            | ("GET", ["api", "v1", "audit"])
    );
    if needs_admin && !state.is_admin_authorized(req.authorization.as_deref()) {
        return json_resp(
            401,
            json!({"ok": false, "error": "unauthorized: Bearer admin token required"}),
        );
    }

    match (req.method.as_str(), segments.as_slice()) {
        ("GET", []) => (
            200,
            "text/html; charset=utf-8",
            CONSOLE_HTML.as_bytes().to_vec(),
        ),
        ("GET", ["healthz"]) => json_resp(
            200,
            json!({
                "ok": true,
                "service": "qi-hub",
                "tenants": state.registry.list_tenants().len(),
            }),
        ),
        ("GET", ["metrics"]) => (
            200,
            "text/plain; version=0.0.4; charset=utf-8",
            state.registry.prometheus_metrics().into_bytes(),
        ),
        ("GET", ["api", "v1", "tenants"]) => {
            json_resp(200, json!({"ok": true, "tenants": state.registry.list_tenants()}))
        }
        ("GET", ["api", "v1", "trust"]) => {
            let trust = state.trust.read().unwrap_or_else(|e| e.into_inner());
            json_resp(200, json!({"ok": true, "trust": trust.summary_json()}))
        }
        ("GET", ["api", "v1", "audit"]) => {
            let params = parse_query_params(&req.query);
            let limit = params
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(50)
                .min(MAX_AUDIT_RING_EVENTS);
            json_resp(
                200,
                json!({
                    "ok": true,
                    "events": state.audit.recent_events(limit),
                }),
            )
        }
        ("POST", ["api", "v1", "keys"]) => match state.rotate_keys_json(&req.body, true) {
            Ok(val) => {
                state.audit.emit("keys_rotate", json!({"ok": true, "trust": val["trust"]}));
                json_resp(200, val)
            }
            Err((code, msg)) => {
                state.audit.emit("keys_rotate", json!({"ok": false, "status": code, "error": msg}));
                json_resp(code, json!({"ok": false, "error": msg}))
            }
        },
        ("GET", ["api", "v1", "envelopes", tenant, slot]) => {
            if !is_valid_tenant_id(tenant) {
                return json_resp(400, json!({"ok": false, "error": "invalid tenant_id"}));
            }
            let guard = state.envelopes.read().unwrap_or_else(|e| e.into_inner());
            let env = guard.get(*tenant).and_then(|e| match *slot {
                "active" => e.active.as_ref(),
                "shadow" => e.shadow.as_ref(),
                "previous" => e.previous.as_ref(),
                _ => None,
            });
            match env {
                Some(envelope) => json_resp(200, serde_json::to_value(envelope).unwrap_or(Value::Null)),
                None => json_resp(
                    404,
                    json!({"ok": false, "error": format!("no `{slot}` envelope for tenant `{tenant}`")}),
                ),
            }
        }
        ("GET", ["api", "v1", "shadow-diffs"]) => {
            let params = parse_query_params(&req.query);
            let tenant = params.get("tenant").map(String::as_str);
            let only_mismatches = params
                .get("only_mismatches")
                .is_some_and(|v| v == "1" || v == "true");
            let limit = params
                .get("limit")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(100)
                .min(2048);
            let diffs = state
                .registry
                .recent_shadow_diffs(tenant, only_mismatches, limit);
            if params.get("format").map(String::as_str) == Some("jsonl") {
                let mut lines = String::new();
                for d in &diffs {
                    let record = json!({
                        "id": format!("shadow-{}-{}", d.tenant_id, d.seq),
                        "function": d.function_name,
                        "args": d.args,
                        "expected": d.active_value,
                        "expected_outcome": "ok",
                        "meta": {
                            "tenant_id": d.tenant_id,
                            "active_version": d.active_version,
                            "shadow_version": d.shadow_version,
                            "matched": d.matched,
                            "diff_fields": d.diff_fields,
                        }
                    });
                    lines.push_str(&record.to_string());
                    lines.push('\n');
                }
                return (
                    200,
                    "application/x-ndjson; charset=utf-8",
                    lines.into_bytes(),
                );
            }
            json_resp(200, json!({"ok": true, "shadow_diffs": diffs}))
        }
        ("POST", ["api", "v1", "deploy"]) => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")})),
            };
            let (slot, env_val) = if parsed.get("envelope").is_some() {
                (
                    parsed.get("slot").and_then(Value::as_str).unwrap_or("active"),
                    parsed["envelope"].clone(),
                )
            } else {
                ("active", parsed)
            };
            let envelope: SignedRuleEnvelope = match serde_json::from_value(env_val) {
                Ok(e) => e,
                Err(e) => {
                    return json_resp(
                        400,
                        json!({"ok": false, "error": format!("invalid SignedRuleEnvelope: {e}")}),
                    )
                }
            };
            let audit_tenant = envelope.tenant_id.clone();
            let audit_version = envelope.rule_version.clone();
            match state.deploy_envelope_internal(envelope, slot, true) {
                Ok(val) => {
                    state.audit.emit(
                        "deploy",
                        json!({
                            "ok": true,
                            "tenant_id": audit_tenant,
                            "slot": slot,
                            "rule_version": audit_version,
                            "envelope_sha256": val["envelope_sha256"],
                            "signer_key_id": val["signer_key_id"],
                        }),
                    );
                    json_resp(200, val)
                }
                Err((code, msg)) => {
                    state.audit.emit(
                        "deploy",
                        json!({
                            "ok": false,
                            "status": code,
                            "tenant_id": audit_tenant,
                            "slot": slot,
                            "rule_version": audit_version,
                            "error": msg,
                        }),
                    );
                    json_resp(code, json!({"ok": false, "error": msg}))
                }
            }
        }
        ("POST", ["api", "v1", "revoke"]) => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")})),
            };
            let Some(sha) = parsed
                .get("sha256")
                .and_then(Value::as_str)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            else {
                return json_resp(
                    400,
                    json!({"ok": false, "error": "expected 64-char hex `sha256`"}),
                );
            };
            {
                let mut guard = state.revoked_sha256.write().unwrap_or_else(|e| e.into_inner());
                guard.insert(sha.clone());
            }
            if let Err(err) = state.persist_revoked() {
                return json_resp(500, json!({"ok": false, "error": err}));
            }
            state.audit.emit("revoke", json!({"ok": true, "sha256": sha}));
            json_resp(200, json!({"ok": true, "revoked_sha256": sha}))
        }
        ("POST", ["api", "v1", "tenants", tenant, "shadow-config"]) => {
            if !is_valid_tenant_id(tenant) {
                return json_resp(400, json!({"ok": false, "error": "invalid tenant_id"}));
            }
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")})),
            };
            let sample = parsed
                .get("sample_percent")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .min(100) as u8;
            let cfg = ShadowConfig {
                sample_percent: sample,
                max_instructions: parsed.get("max_instructions").and_then(Value::as_u64),
                timeout_ms: parsed.get("timeout_ms").and_then(Value::as_u64),
            };
            state.registry.set_shadow_config(tenant, cfg);
            if let Some(max_f) = parsed.get("max_consecutive_failures").and_then(Value::as_u64) {
                state.registry.set_auto_rollback(
                    tenant,
                    AutoRollbackPolicy {
                        max_consecutive_failures: max_f,
                        rollback_on_limit_exceeded: parsed
                            .get("rollback_on_limit_exceeded")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                        rollback_on_source_failure: parsed
                            .get("rollback_on_source_failure")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    },
                );
            }
            json_resp(200, json!({"ok": true, "tenant_id": tenant, "shadow": cfg}))
        }
        ("POST", ["api", "v1", "tenants", tenant, "promote"]) => {
            if !is_valid_tenant_id(tenant) {
                return json_resp(400, json!({"ok": false, "error": "invalid tenant_id"}));
            }
            match state.registry.promote_shadow(tenant) {
                Ok(dep) => {
                    {
                        let mut guard = state.envelopes.write().unwrap_or_else(|e| e.into_inner());
                        if let Some(entry) = guard.get_mut(*tenant) {
                            if let Some(sh) = entry.shadow.take() {
                                if let Some(old) = entry.active.replace(sh) {
                                    entry.previous = Some(old);
                                }
                            }
                        }
                    }
                    let _ = state.persist_tenant(tenant);
                    state.audit.emit(
                        "promote",
                        json!({"ok": true, "tenant_id": tenant, "rule_version": dep.rule_version, "bundle_sha256": dep.bundle_sha256}),
                    );
                    json_resp(200, json!({"ok": true, "deployment": dep}))
                }
                Err(e) => json_resp(400, json!({"ok": false, "error": e.to_string()})),
            }
        }
        ("POST", ["api", "v1", "tenants", tenant, "rollback"]) => {
            if !is_valid_tenant_id(tenant) {
                return json_resp(400, json!({"ok": false, "error": "invalid tenant_id"}));
            }
            match state.registry.rollback(tenant) {
                Ok(dep) => {
                    {
                        let mut guard = state.envelopes.write().unwrap_or_else(|e| e.into_inner());
                        if let Some(entry) = guard.get_mut(*tenant) {
                            std::mem::swap(&mut entry.active, &mut entry.previous);
                        }
                    }
                    let _ = state.persist_tenant(tenant);
                    state.audit.emit(
                        "rollback",
                        json!({"ok": true, "tenant_id": tenant, "rule_version": dep.rule_version, "bundle_sha256": dep.bundle_sha256}),
                    );
                    json_resp(200, json!({"ok": true, "deployment": dep}))
                }
                Err(e) => json_resp(400, json!({"ok": false, "error": e.to_string()})),
            }
        }
        ("POST", ["api", "v1", "tenants", tenant, "clear-shadow"]) => {
            if !is_valid_tenant_id(tenant) {
                return json_resp(400, json!({"ok": false, "error": "invalid tenant_id"}));
            }
            let cleared = state.registry.clear_shadow(tenant);
            {
                let mut guard = state.envelopes.write().unwrap_or_else(|e| e.into_inner());
                if let Some(entry) = guard.get_mut(*tenant) {
                    entry.shadow = None;
                }
            }
            let _ = state.persist_tenant(tenant);
            json_resp(200, json!({"ok": true, "tenant_id": tenant, "cleared": cleared}))
        }
        ("POST", ["api", "v1", "tenants", tenant, "invoke"]) => {
            if !is_valid_tenant_id(tenant) {
                return json_resp(400, json!({"ok": false, "error": "invalid tenant_id"}));
            }
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")})),
            };
            let Some(func) = parsed.get("function").and_then(Value::as_str) else {
                return json_resp(400, json!({"ok": false, "error": "missing `function`"}));
            };
            let args_bytes = parsed
                .get("args")
                .map(|v| serde_json::to_vec(v).unwrap_or_default())
                .unwrap_or_else(|| b"[]".to_vec());
            let mut limits = OperationLimits::default();
            if let Some(max_ins) = parsed.get("max_instructions").and_then(Value::as_u64) {
                limits.execution.execution.max_instructions = max_ins;
            }
            let timeout_ms = parsed
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(1_000);
            limits.execution.execution.deadline =
                Some(Instant::now() + Duration::from_millis(timeout_ms));

            match state
                .registry
                .invoke_json(tenant, func, &args_bytes, &limits, &ServiceLimits::default())
            {
                Ok(Ok(success)) => {
                    let mut v = format_invocation_success_json(&success.invocation);
                    let rule_version = success.rule_version;
                    let bundle_sha256 = success.bundle_sha256;
                    let shadow_matched = success.shadow.as_ref().map(|s| s.matched);
                    v["rule_version"] = Value::String(rule_version.clone());
                    v["bundle_sha256"] = Value::String(bundle_sha256.clone());
                    if let Some(shadow) = success.shadow {
                        v["shadow"] = serde_json::to_value(shadow).unwrap_or(Value::Null);
                    }
                    state.audit.emit(
                        "invoke",
                        json!({
                            "ok": true,
                            "tenant_id": tenant,
                            "function": func,
                            "rule_version": rule_version,
                            "bundle_sha256": bundle_sha256,
                            "instructions": success.invocation.usage.execution.map(|e| e.instructions).unwrap_or(0),
                            "total_us": success.invocation.timings.total_us,
                            "shadow_matched": shadow_matched,
                        }),
                    );
                    json_resp(200, v)
                }
                Ok(Err(failure)) => {
                    let mut v = format_host_error_json(&failure.error, None);
                    let rule_version = failure.rule_version;
                    let bundle_sha256 = failure.bundle_sha256;
                    v["rule_version"] = Value::String(rule_version.clone());
                    v["bundle_sha256"] = Value::String(bundle_sha256.clone());
                    state.audit.emit(
                        "invoke",
                        json!({
                            "ok": false,
                            "tenant_id": tenant,
                            "function": func,
                            "rule_version": rule_version,
                            "bundle_sha256": bundle_sha256,
                            "error_code": failure.error.code(),
                        }),
                    );
                    json_resp(200, v)
                }
                Err(e) => json_resp(404, json!({"ok": false, "error": e.to_string()})),
            }
        }
        _ => json_resp(404, json!({"ok": false, "error": "endpoint not found"})),
    }
}

const CONSOLE_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Qi Rule Hub — Control Plane (Qi（鳍）)</title>
<style>
  :root { color-scheme: dark; --bg:#0d1117; --card:#161b22; --card2:#1c2330; --line:#30363d; --fg:#e6edf3; --muted:#8b949e; --accent:#58a6ff; --ok:#3fb950; --warn:#d29922; --bad:#f85149; }
  body { margin:0; font:14px/1.5 ui-monospace,SFMono-Regular,Consolas,monospace; background:var(--bg); color:var(--fg); padding:24px; }
  h1 { margin:0 0 8px; font-size:20px; }
  p.sub { margin:0 0 14px; color:var(--muted); }
  .kpis { display:grid; grid-template-columns:repeat(auto-fit,minmax(170px,1fr)); gap:12px; margin-bottom:16px; }
  .kpi { background:var(--card); border:1px solid var(--line); border-radius:8px; padding:12px 14px; }
  .kpi .label { font-size:12px; color:var(--muted); }
  .kpi .val { font-size:18px; font-weight:700; margin-top:4px; }
  .grid { display:grid; gap:16px; }
  .card { background:var(--card); border:1px solid var(--line); border-radius:8px; padding:16px; }
  .toolbar { display:flex; align-items:center; gap:8px; flex-wrap:wrap; margin-bottom:10px; }
  table { width:100%; border-collapse:collapse; font-size:13px; }
  th,td { text-align:left; padding:8px; border-bottom:1px solid var(--line); vertical-align:top; }
  th { color:var(--muted); font-weight:600; }
  input, select, textarea, button { background:#0d1117; color:var(--fg); border:1px solid var(--line); border-radius:6px; padding:5px 9px; font:inherit; }
  button { background:#21262d; cursor:pointer; }
  button.primary { background:#1f6feb; border-color:#388bfd; font-weight:600; }
  button:hover { border-color:var(--accent); }
  .ok { color:var(--ok); } .warn { color:var(--warn); } .bad { color:var(--bad); } .muted { color:var(--muted); }
  a { color:var(--accent); text-decoration:none; }
  pre.out { background:#0b0f14; border:1px solid var(--line); border-radius:6px; padding:10px; margin:10px 0 0; overflow:auto; max-height:220px; font-size:12px; }
</style>
</head>
<body>
  <h1>Qi（鳍） Rule Hub — Signed Cartridge Control Plane</h1>
  <p class="sub">Ed25519 verified multi-tenant rules · Shadow dual-run diffing · <a href="/api/v1/trust">/api/v1/trust</a> · <a href="/metrics">/metrics</a> · <a href="/api/v1/shadow-diffs?format=jsonl">Export Replay JSONL</a></p>
  <p id="trust-bar" class="sub">Trust: loading...</p>
  <div class="kpis">
    <div class="kpi"><div class="label">Deployed Tenants</div><div id="kpi-tenants" class="val">-</div></div>
    <div class="kpi"><div class="label">Total Calls (OK / Total)</div><div id="kpi-calls" class="val">-</div></div>
    <div class="kpi"><div class="label">Shadow Divergence Rate</div><div id="kpi-div" class="val">-</div></div>
    <div class="kpi"><div class="label">Recent Audit Events</div><div id="kpi-audit" class="val">-</div></div>
  </div>
  <div class="grid">
    <div class="card">
      <div class="toolbar">
        <strong>Tenants</strong>
        <input id="tok" type="password" placeholder="Optional Bearer admin token" style="width:230px;" />
        <button onclick="refresh()">Refresh</button>
        <label class="muted"><input id="auto-ref" type="checkbox" onchange="toggleAuto()" /> Auto-refresh (5s)</label>
      </div>
      <table><thead><tr><th>Tenant</th><th>Active</th><th>Previous</th><th>Shadow</th><th>Calls (OK/Total)</th><th>Shadow (Match/Diff/Err)</th><th>Actions</th></tr></thead><tbody id="tenants"></tbody></table>
    </div>
    <div class="card">
      <div class="toolbar">
        <strong>Live Tenant Invoke Sandbox</strong>
        <select id="inv-tenant"></select>
        <input id="inv-fn" placeholder="function name" value="eval" style="width:160px;" />
        <button class="primary" onclick="invokeTenant()">Invoke</button>
      </div>
      <textarea id="inv-args" style="width:100%;min-height:60px;" spellcheck="false">[10]</textarea>
      <pre id="inv-out" class="out"><span class="muted">Select a deployed tenant and click Invoke to test live Active + Shadow execution.</span></pre>
    </div>
    <div class="card">
      <strong>Recent Shadow Diffs</strong>
      <table><thead><tr><th>Seq</th><th>Tenant</th><th>Fn</th><th>Active -&gt; Shadow</th><th>Status</th><th>Diff Fields</th><th>Delta (ins / us)</th></tr></thead><tbody id="diffs"></tbody></table>
    </div>
    <div class="card">
      <strong>Recent Control-Plane Audit Events</strong>
      <table><thead><tr><th>Timestamp</th><th>Event</th><th>Details</th></tr></thead><tbody id="audit"></tbody></table>
    </div>
  </div>
<script>
let autoTimer = null;
function esc(v) {
  return String(v ?? '').replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;').replace(/'/g,'&#39;');
}
function authHeaders() {
  const t = (document.getElementById('tok')?.value || '').trim();
  return t ? { Authorization: 'Bearer ' + t } : {};
}
function toggleAuto() {
  if (autoTimer) { clearInterval(autoTimer); autoTimer = null; }
  if (document.getElementById('auto-ref')?.checked) {
    autoTimer = setInterval(refresh, 5000);
  }
}
async function act(url) { await fetch(url, { method:'POST', headers: authHeaders() }); await refresh(); }
async function invokeTenant() {
  const tid = document.getElementById('inv-tenant').value;
  const fn = (document.getElementById('inv-fn').value || '').trim();
  const out = document.getElementById('inv-out');
  if (!tid || !fn) { out.textContent = 'Select a tenant and enter a function name.'; return; }
  let args;
  try { args = JSON.parse(document.getElementById('inv-args').value || '[]'); }
  catch (e) { out.textContent = 'Invalid JSON args: ' + e.message; return; }
  const res = await fetch('/api/v1/tenants/' + encodeURIComponent(tid) + '/invoke', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...authHeaders() },
    body: JSON.stringify({ function: fn, args })
  }).then(r => r.json());
  out.textContent = JSON.stringify(res, null, 2);
  await refresh();
}
async function refresh() {
  const headers = authHeaders();
  const [tRes, dRes, trustRes, aRes] = await Promise.all([
    fetch('/api/v1/tenants', { headers }).then(r=>r.json()),
    fetch('/api/v1/shadow-diffs?limit=30', { headers }).then(r=>r.json()).catch(()=>({shadow_diffs:[]})),
    fetch('/api/v1/trust').then(r=>r.json()).catch(()=>({trust:null})),
    fetch('/api/v1/audit?limit=25', { headers }).then(r=>r.json()).catch(()=>({events:[]}))
  ]);
  if (trustRes && trustRes.trust) {
    const tr = trustRes.trust;
    const tb = document.getElementById('trust-bar');
    tb.textContent = tr.mode === 'root_trust'
      ? `Trust: root_trust (keys v${tr.keys_version}, active=${tr.active_key_id}, revoked=${tr.revoked_key_count}, source=${tr.source})`
      : `Trust: static_key (active=${tr.active_key_id})`;
  }
  const tenants = tRes.tenants || [];
  let sumOk = 0, sumTotal = 0, sumMatch = 0, sumDiff = 0, sumErr = 0;
  for (const t of tenants) {
    sumOk += Number(t.calls_ok ?? 0);
    sumTotal += Number(t.calls_total ?? 0);
    sumMatch += Number(t.shadow_matched_total ?? 0);
    sumDiff += Number(t.shadow_diff_total ?? 0);
    sumErr += Number(t.shadow_errors_total ?? 0);
  }
  const shadowTotal = sumMatch + sumDiff + sumErr;
  const divPct = shadowTotal > 0 ? ((sumDiff / shadowTotal) * 100).toFixed(1) + '%' : '0.0%';
  document.getElementById('kpi-tenants').textContent = String(tenants.length);
  document.getElementById('kpi-calls').textContent = `${sumOk} / ${sumTotal}`;
  document.getElementById('kpi-div').textContent = `${divPct} (${sumDiff}/${shadowTotal})`;
  document.getElementById('kpi-audit').textContent = String((aRes.events || []).length);

  const sel = document.getElementById('inv-tenant');
  const prevSel = sel.value;
  sel.innerHTML = tenants.map(t => `<option value="${esc(t.tenant_id)}">${esc(t.tenant_id)}</option>`).join('') || '<option value="">(none)</option>';
  if (prevSel && tenants.some(t => t.tenant_id === prevSel)) sel.value = prevSel;

  document.getElementById('tenants').innerHTML = tenants.map(t => {
    const tid = encodeURIComponent(t.tenant_id);
    return `<tr>
    <td>${esc(t.tenant_id)}</td>
    <td>${esc(t.active_version||'-')}</td>
    <td>${esc(t.previous_version||'-')}</td>
    <td>${esc(t.shadow_version||'-')} (${Number(t.shadow_config?.sample_percent ?? 0)}%)</td>
    <td>${Number(t.calls_ok ?? 0)}/${Number(t.calls_total ?? 0)}</td>
    <td><span class="ok">${Number(t.shadow_matched_total ?? 0)}</span> / <span class="warn">${Number(t.shadow_diff_total ?? 0)}</span> / <span class="bad">${Number(t.shadow_errors_total ?? 0)}</span></td>
    <td>
      ${t.shadow_version ? `<button onclick="act('/api/v1/tenants/${tid}/promote')">Promote Shadow</button><button onclick="act('/api/v1/tenants/${tid}/clear-shadow')">Clear</button>` : ''}
      ${t.previous_version ? `<button onclick="act('/api/v1/tenants/${tid}/rollback')">Rollback</button>` : ''}
    </td>
  </tr>`;
  }).join('') || '<tr><td colspan="7">No tenants deployed yet.</td></tr>';
  document.getElementById('diffs').innerHTML = (dRes.shadow_diffs||[]).reverse().map(d => `<tr>
    <td>#${Number(d.seq ?? 0)}</td><td>${esc(d.tenant_id)}</td><td>${esc(d.function_name)}</td>
    <td>${esc(d.active_version)} → ${esc(d.shadow_version)}</td>
    <td class="${d.matched?'ok':(d.shadow_outcome==='ok'?'warn':'bad')}">${d.matched?'MATCH':esc(d.shadow_outcome)}</td>
    <td>${esc((d.diff_fields||[]).join(', ')||'-')}</td>
    <td>${Number(d.shadow_instructions ?? 0)-Number(d.active_instructions ?? 0)} / ${Number(d.shadow_total_us ?? 0)-Number(d.active_total_us ?? 0)}</td>
  </tr>`).join('') || '<tr><td colspan="7">No shadow runs recorded.</td></tr>';
  document.getElementById('audit').innerHTML = (aRes.events||[]).map(ev => `<tr>
    <td>${esc(new Date(Number(ev.ts_unix_ms||0)).toISOString())}</td>
    <td><strong>${esc(ev.event)}</strong></td>
    <td>${esc(JSON.stringify(ev.details || {}))}</td>
  </tr>`).join('') || '<tr><td colspan="3">No audit events recorded yet.</td></tr>';
}
refresh();
</script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use qi_frontend::QiSourceFile;
    use qi_host_sdk::{governance::sign_artifact_envelope, Program};
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };

    #[test]
    fn hub_control_plane_signed_shadow_promote_rollback_and_revoke() {
        let rng = SystemRandom::new();
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
        let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let pub_key = kp.public_key().as_ref().to_vec();

        let p_v1 = Program::compile_with_std(
            &[QiSourceFile {
                name: "v1.qi".into(),
                text: "struct Out {\n    ok: Bool\n    price: Int\n}\nfun eval(x: Int) -> Out { return Out(ok: true, price: x * 10) }\nfun main() {}".into(),
            }],
            StdAttachmentMode::None,
        )
        .unwrap();
        let p_v2 = Program::compile_with_std(
            &[QiSourceFile {
                name: "v2.qi".into(),
                text: "struct Out {\n    ok: Bool\n    price: Int\n}\nfun eval(x: Int) -> Out { return Out(ok: x < 50, price: x * 8) }\nfun main() {}".into(),
            }],
            StdAttachmentMode::None,
        )
        .unwrap();

        let env_v1 = sign_artifact_envelope(pkcs8.as_ref(), "acme", "v1", &p_v1.to_artifact_bytes().unwrap()).unwrap();
        let env_v2 = sign_artifact_envelope(pkcs8.as_ref(), "acme", "v2", &p_v2.to_artifact_bytes().unwrap()).unwrap();
        let mut env_tampered = env_v1.clone();
        env_tampered.rule_version = "v1-tampered".into();

        let tmp = std::env::temp_dir().join(format!(
            "qi-hub-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let state = HubState::new(
            HubTrust::from_static_key(pub_key.clone()),
            Some(tmp.clone()),
            Some("hub-secret-token".into()),
            None,
            None,
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let auth = Some("Bearer hub-secret-token".to_owned());

        // 0. Unauthenticated admin deploy -> 401
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: None,
                body: serde_json::to_vec(&env_v1).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 401);

        // 0b. Revoke bundle_sha256 BEFORE first-ever deploy for a new tenant -> 403 AND tenant stays absent!
        let p_revoked = Program::compile_with_std(
            &[QiSourceFile {
                name: "rev.qi".into(),
                text: "fun eval(x: Int) -> Int { return x }\nfun main() {}".into(),
            }],
            StdAttachmentMode::None,
        )
        .unwrap();
        let revoked_art_bytes = p_revoked.to_artifact_bytes().unwrap();
        let revoked_bundle_sha = Program::from_artifact_bytes(&revoked_art_bytes)
            .unwrap()
            .sha256()
            .to_owned();
        let env_revoked = sign_artifact_envelope(
            pkcs8.as_ref(),
            "revoked_tenant",
            "v1",
            &revoked_art_bytes,
        )
        .unwrap();
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/revoke".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: serde_json::to_vec(&json!({"sha256": revoked_bundle_sha})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: serde_json::to_vec(&env_revoked).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 403);
        assert!(
            state.registry.active_info("revoked_tenant").is_none(),
            "revoked bundle must NEVER be committed on first-time tenant deploy"
        );

        // 1. Tampered envelope -> 403
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: serde_json::to_vec(&env_tampered).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 403);

        // 2. Deploy active v1 and shadow v2
        let (st, _, body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: serde_json::to_vec(&json!({"slot": "active", "envelope": env_v1})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));

        let (st, _, body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: serde_json::to_vec(&json!({"slot": "shadow", "envelope": env_v2})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));
        let dep_v2_json: Value = serde_json::from_slice(&body).unwrap();
        let env_v2_sha = dep_v2_json["envelope_sha256"].as_str().unwrap().to_owned();

        // 3. Invoke -> active v1 returns 600, shadow v2 detects diff ["ok", "price"]
        let (st, _, body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/tenants/acme/invoke".into(),
                query: String::new(),
                authorization: None,
                body: serde_json::to_vec(&json!({"function": "eval", "args": [60]})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let inv: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(inv["value"]["price"], 600);
        assert_eq!(inv["shadow"]["matched"], false);
        assert_eq!(inv["shadow"]["diff_fields"], json!(["ok", "price"]));

        // 4. Export shadow diffs as qi replay JSONL + Prometheus metrics + Console HTML (XSS-escaped)
        let (st, ct, body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/shadow-diffs".into(),
                query: "tenant=acme&only_mismatches=true&format=jsonl".into(),
                authorization: auth.clone(),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        assert!(ct.contains("ndjson"));
        let line: Value = serde_json::from_str(std::str::from_utf8(&body).unwrap().trim()).unwrap();
        assert_eq!(line["function"], "eval");
        assert_eq!(line["args"], json!([60]));

        let (st, _, metrics_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/metrics".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        assert!(String::from_utf8_lossy(&metrics_body).contains("qi_shadow_diff_total{tenant=\"acme\"} 1"));

        let (st, _, html_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let html_str = String::from_utf8_lossy(&html_body);
        assert!(html_str.contains("Qi Rule Hub") && html_str.contains("function esc("));

        // 5. Promote shadow v2 -> active, verify served envelope & invoke, then rollback to v1
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/tenants/acme/promote".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);

        let (st, _, active_env_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/envelopes/acme/active".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let served: SignedRuleEnvelope = serde_json::from_slice(&active_env_body).unwrap();
        assert_eq!(served.rule_version, "v2");

        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/tenants/acme/rollback".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let (_, _, after_rb) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/tenants/acme/invoke".into(),
                query: String::new(),
                authorization: None,
                body: serde_json::to_vec(&json!({"function": "eval", "args": [60]})).unwrap(),
            },
            &state,
        );
        let rb_inv: Value = serde_json::from_slice(&after_rb).unwrap();
        assert_eq!(rb_inv["value"]["price"], 600);

        // 6. Revoke env_v2 -> re-deploy rejected with 403
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/revoke".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: serde_json::to_vec(&json!({"sha256": env_v2_sha})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth,
                body: serde_json::to_vec(&json!({"slot": "shadow", "envelope": env_v2})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 403);

        // 7. Verify cold restart reloads persisted active/previous envelopes and revocation list
        let reloaded = HubState::new(
            HubTrust::from_static_key(pub_key),
            Some(tmp.clone()),
            None,
            None,
            None,
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        assert_eq!(reloaded.registry.active_info("acme").unwrap().rule_version, "v1");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hub_root_trust_keys_rotation_anti_rollback_and_audit_jsonl() {
        let tmp = std::env::temp_dir().join(format!(
            "qi-hub-root-trust-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pub_dir = tmp.join("publisher");
        let hub_dir = tmp.join("hub_data");
        let audit_path = tmp.join("audit.jsonl");
        let source_url = "https://policies.example.test/enterprise";
        fs::create_dir_all(&tmp).unwrap();

        let s = |vals: &[&str]| vals.iter().map(|v| (*v).to_owned()).collect::<Vec<_>>();

        // 1. Initialize Ed25519 publisher root + initial signer and export keys.json v1
        crate::dependencies::dispatch(
            "publisher",
            &s(&[
                "init",
                "--dir",
                &pub_dir.to_string_lossy(),
                "--source",
                source_url,
            ]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let keys_v1_path = tmp.join("keys-v1.json");
        crate::dependencies::dispatch(
            "publisher",
            &s(&[
                "export",
                "--dir",
                &pub_dir.to_string_lossy(),
                "--out",
                &keys_v1_path.to_string_lossy(),
            ]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));

        // 2. Write rule source and sign cartridge v1 using `--publisher`
        let rule_src = tmp.join("policy.qi");
        fs::write(
            &rule_src,
            "fun eval(x: Int) -> Int { return x + 1 }\nfun main() {}\n",
        )
        .unwrap();
        let env_v1_path = tmp.join("env-v1.json");
        crate::cartridge::dispatch(
            "sign",
            &s(&[
                "--source",
                &rule_src.to_string_lossy(),
                "--include-std",
                "none",
                "--tenant",
                "corp",
                "--version",
                "v1",
                "--publisher",
                &pub_dir.to_string_lossy(),
                "--out",
                &env_v1_path.to_string_lossy(),
                "--json",
            ]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));

        // Verify cartridge v1 via CLI root-trust mode
        let root_pub_path = pub_dir.join("root.pub");
        crate::cartridge::dispatch(
            "verify",
            &s(&[
                "--envelope",
                &env_v1_path.to_string_lossy(),
                "--trust-root",
                &root_pub_path.to_string_lossy(),
                "--keys",
                &keys_v1_path.to_string_lossy(),
                "--source",
                source_url,
                "--json",
            ]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));

        // 3. Boot HubState in RootTrust mode with audit JSONL sink
        let root_pub = crate::release::read_root_public_key_bytes(&root_pub_path)
            .unwrap_or_else(|e| panic!("{}", e.render()));
        let keys_v1_bytes = fs::read(&keys_v1_path).unwrap();
        let trust_v1 =
            HubTrust::from_root_trust(root_pub.clone(), source_url.into(), &keys_v1_bytes)
                .unwrap_or_else(|e| panic!("{}", e.render()));
        let state = HubState::new(
            trust_v1,
            Some(hub_dir.clone()),
            Some("root-admin-secret".into()),
            Some(audit_path.clone()),
            None,
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let auth = Some("Bearer root-admin-secret".to_owned());

        // Inspect GET /api/v1/trust -> version 1
        let (st, _, trust_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/trust".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let trust_json: Value = serde_json::from_slice(&trust_body).unwrap();
        assert_eq!(trust_json["trust"]["mode"], "root_trust");
        assert_eq!(trust_json["trust"]["keys_version"], 1);
        assert_eq!(trust_json["trust"]["revoked_key_count"], 0);

        // Deploy env_v1 -> 200 and invoke -> 42
        let env_v1_bytes = fs::read(&env_v1_path).unwrap();
        let (st, _, body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: env_v1_bytes.clone(),
            },
            &state,
        );
        assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));
        let (st, _, inv_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/tenants/corp/invoke".into(),
                query: String::new(),
                authorization: None,
                body: serde_json::to_vec(&json!({"function": "eval", "args": [41]})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        assert_eq!(
            serde_json::from_slice::<Value>(&inv_body).unwrap()["value"],
            42
        );

        // 4. Rotate publisher key (revokes key v1 automatically) and export keys-v2.json
        crate::dependencies::dispatch(
            "publisher",
            &s(&["rotate", "--dir", &pub_dir.to_string_lossy()]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let keys_v2_path = tmp.join("keys-v2.json");
        crate::dependencies::dispatch(
            "publisher",
            &s(&[
                "export",
                "--dir",
                &pub_dir.to_string_lossy(),
                "--out",
                &keys_v2_path.to_string_lossy(),
            ]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let keys_v2_bytes = fs::read(&keys_v2_path).unwrap();

        // Unauthenticated POST /api/v1/keys -> 401
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/keys".into(),
                query: String::new(),
                authorization: None,
                body: keys_v2_bytes.clone(),
            },
            &state,
        );
        assert_eq!(st, 401);

        // Authenticated POST /api/v1/keys -> 200 (version 2, 1 revoked key)
        let (st, _, rot_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/keys".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: keys_v2_bytes,
            },
            &state,
        );
        assert_eq!(st, 200, "{}", String::from_utf8_lossy(&rot_body));
        let rot_json: Value = serde_json::from_slice(&rot_body).unwrap();
        assert_eq!(rot_json["trust"]["keys_version"], 2);
        assert_eq!(rot_json["trust"]["revoked_key_count"], 1);

        // 5. Anti-rollback: replaying keys-v1.json -> 403!
        let (st, _, rb_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/keys".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: keys_v1_bytes.clone(),
            },
            &state,
        );
        assert_eq!(st, 403, "{}", String::from_utf8_lossy(&rb_body));

        // 6. Cartridge signed by OLD revoked key is now rejected -> 403!
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth.clone(),
                body: env_v1_bytes,
            },
            &state,
        );
        assert_eq!(st, 403);

        // 7. Sign cartridge v2 with rotated publisher key -> deploy succeeds -> 200!
        let env_v2_path = tmp.join("env-v2.json");
        crate::cartridge::dispatch(
            "sign",
            &s(&[
                "--source",
                &rule_src.to_string_lossy(),
                "--include-std",
                "none",
                "--tenant",
                "corp",
                "--version",
                "v2",
                "--publisher",
                &pub_dir.to_string_lossy(),
                "--out",
                &env_v2_path.to_string_lossy(),
                "--json",
            ]),
        )
        .unwrap_or_else(|e| panic!("{}", e.render()));
        let env_v2_bytes = fs::read(&env_v2_path).unwrap();
        let (st, _, body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: auth,
                body: env_v2_bytes,
            },
            &state,
        );
        assert_eq!(st, 200, "{}", String::from_utf8_lossy(&body));

        // 8. Cold restart with stale startup keys-v1.json STILL preserves persisted keys-v2.json!
        let stale_trust =
            HubTrust::from_root_trust(root_pub, source_url.into(), &keys_v1_bytes)
                .unwrap_or_else(|e| panic!("{}", e.render()));
        let restarted = HubState::new(stale_trust, Some(hub_dir), None, None, None)
            .unwrap_or_else(|e| panic!("{}", e.render()));
        let (_, _, restart_trust) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/trust".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &restarted,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&restart_trust).unwrap()["trust"]["keys_version"],
            2
        );
        assert_eq!(
            restarted.registry.active_info("corp").unwrap().rule_version,
            "v2"
        );

        // 9. Verify structured audit JSONL contains deploy, invoke, keys_rotate (accept + reject)
        let audit_text = fs::read_to_string(&audit_path).unwrap();
        let events: Vec<Value> = audit_text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert!(events.iter().any(|e| e["event"] == "deploy" && e["details"]["ok"] == true));
        assert!(events.iter().any(|e| e["event"] == "deploy" && e["details"]["ok"] == false));
        assert!(events.iter().any(|e| e["event"] == "invoke" && e["details"]["ok"] == true));
        assert!(events.iter().any(|e| e["event"] == "keys_rotate" && e["details"]["ok"] == true));
        assert!(events.iter().any(|e| e["event"] == "keys_rotate" && e["details"]["ok"] == false));

        // In-memory audit ring endpoint requires admin token and exposes recent events
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/audit".into(),
                query: "limit=10".into(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 401);
        let (st, _, audit_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/audit".into(),
                query: "limit=10".into(),
                authorization: Some("Bearer root-admin-secret".into()),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let audit_json: Value = serde_json::from_slice(&audit_body).unwrap();
        assert_eq!(audit_json["ok"], true);
        assert!(audit_json["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["event"] == "keys_rotate"));

        // Dashboard HTML serves updated live invoke sandbox and audit panel
        let (st, ct, html_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        assert!(ct.contains("text/html"));
        let html = String::from_utf8_lossy(&html_body);
        assert!(html.contains("Qi Rule Hub"));
        assert!(html.contains("Live Tenant Invoke Sandbox"));
        assert!(html.contains("/api/v1/audit"));

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn hub_rejects_malformed_http_oversized_headers_and_path_traversal() {
        // 1. Wire-level HTTP parser hardening
        assert_eq!(read_http_request(&b""[..]).unwrap_err().0, 400);
        assert_eq!(read_http_request(&b"GARBAGE\r\n\r\n"[..]).unwrap_err().0, 400);
        assert_eq!(
            read_http_request(&b"POST /api/v1/deploy HTTP/1.1\r\nContent-Length: -5\r\n\r\n"[..])
                .unwrap_err()
                .0,
            400
        );
        assert_eq!(
            read_http_request(
                &b"POST /api/v1/deploy HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 4\r\n\r\n{}"[..]
            )
            .unwrap_err()
            .0,
            400
        );
        assert_eq!(
            read_http_request(
                &b"POST /api/v1/deploy HTTP/1.1\r\nContent-Length: 999999999\r\n\r\n"[..]
            )
            .unwrap_err()
            .0,
            413
        );
        // Single-line flood without newline is capped at MAX_HEADER_BYTES -> 431
        let oversized_line = vec![b'A'; MAX_HEADER_BYTES + 128];
        assert_eq!(read_http_request(oversized_line.as_slice()).unwrap_err().0, 431);
        // Truncated body -> 400
        assert_eq!(
            read_http_request(&b"POST /api/v1/deploy HTTP/1.1\r\nContent-Length: 50\r\n\r\n{}"[..])
                .unwrap_err()
                .0,
            400
        );

        // 2. Tenant ID path-traversal and invalid characters rejected
        for bad_tenant in ["", ".", "..", "../etc", "a/b", "a\\b", "a b", "tenant$1"] {
            assert!(
                !is_valid_tenant_id(bad_tenant),
                "expected `{bad_tenant}` to be rejected"
            );
        }
        assert!(!is_valid_tenant_id(&"a".repeat(65)));
        assert!(is_valid_tenant_id("tenant_01.prod-us"));

        // 3. Route-level invalid JSON, missing admin auth, and unknown routes
        let trust = HubTrust::from_static_key(vec![0u8; 32]);
        let state = HubState::new(trust, None, Some("secret-token".into()), None, None)
            .unwrap_or_else(|e| panic!("{}", e.render()));

        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: None,
                body: b"{}".to_vec(),
            },
            &state,
        );
        assert_eq!(st, 401);

        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
                authorization: Some("Bearer secret-token".into()),
                body: b"{not valid json".to_vec(),
            },
            &state,
        );
        assert_eq!(st, 400);

        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/invoke/..%2Fetc/main".into(),
                query: String::new(),
                authorization: None,
                body: b"{}".to_vec(),
            },
            &state,
        );
        assert!(st == 400 || st == 404);

        let (st, _, _) = route_request(
            &HttpRequest {
                method: "DELETE".into(),
                path: "/nonexistent".into(),
                query: String::new(),
                authorization: None,
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 404);
    }
}
