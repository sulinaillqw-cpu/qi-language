//! Lightweight zero-unsafe multi-tenant signed cartridge control plane (`qi hub serve`).
//!
//! Serves Ed25519-verified `.lybc` / source rule envelopes over HTTP with:
//! - Live `MultiTenantRuleRegistry` (active / previous / shadow slots + auto-rollback)
//! - Shadow dual-run diff inspection and `qi replay`-compatible JSONL export
//! - SHA-256 cartridge revocation enforcement
//! - Prometheus `/metrics` exposition and a zero-dependency web operations console (`GET /`)

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use qi_host_sdk::{
    governance::{
        format_host_error_json, format_invocation_success_json, AutoRollbackPolicy,
        MultiTenantRuleRegistry, ShadowConfig, SignedRuleEnvelope,
    },
    services::ServiceLimits,
    OperationLimits, StdAttachmentMode,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::CliError;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
struct TenantEnvelopes {
    active: Option<SignedRuleEnvelope>,
    previous: Option<SignedRuleEnvelope>,
    shadow: Option<SignedRuleEnvelope>,
}

struct HubState {
    registry: MultiTenantRuleRegistry,
    trusted_public_key: Vec<u8>,
    storage_dir: Option<PathBuf>,
    envelopes: RwLock<BTreeMap<String, TenantEnvelopes>>,
    revoked_sha256: RwLock<BTreeSet<String>>,
}

impl HubState {
    fn new(trusted_public_key: Vec<u8>, storage_dir: Option<PathBuf>) -> Result<Self, CliError> {
        let state = Self {
            registry: MultiTenantRuleRegistry::new(),
            trusted_public_key,
            storage_dir,
            envelopes: RwLock::new(BTreeMap::new()),
            revoked_sha256: RwLock::new(BTreeSet::new()),
        };
        state.load_from_disk()?;
        Ok(state)
    }

    fn load_from_disk(&self) -> Result<(), CliError> {
        let Some(root) = &self.storage_dir else {
            return Ok(());
        };
        fs::create_dir_all(root.join("tenants")).map_err(|e| {
            CliError::InvalidProject(format!("cannot create hub dir `{}`: {e}", root.display()))
        })?;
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
        envelope
            .verify_ed25519(&self.trusted_public_key)
            .map_err(|e| (403, e.to_string()))?;

        let env_sha = sha256_hex(&envelope.canonical_bytes());
        let payload_sha = sha256_hex(envelope.payload_utf8.as_bytes());
        {
            let revoked = self.revoked_sha256.read().unwrap_or_else(|e| e.into_inner());
            if revoked.contains(&env_sha) || revoked.contains(&payload_sha) {
                return Err((403, "cartridge digest has been revoked".into()));
            }
        }

        let is_shadow = slot == "shadow";
        let dep = match (envelope.payload_kind.as_str(), is_shadow) {
            ("artifact_hex", false) => self
                .registry
                .deploy_signed_artifact(&envelope, &self.trusted_public_key),
            ("artifact_hex", true) => self
                .registry
                .deploy_shadow_signed_artifact(&envelope, &self.trusted_public_key),
            ("sources", false) => self.registry.deploy_signed_sources(
                &envelope,
                &self.trusted_public_key,
                StdAttachmentMode::Auto,
            ),
            ("sources", true) => self.registry.deploy_shadow_signed_sources(
                &envelope,
                &self.trusted_public_key,
                StdAttachmentMode::Auto,
            ),
            (other, _) => {
                return Err((
                    400,
                    format!("unsupported envelope payload_kind `{other}`"),
                ));
            }
        }
        .map_err(|e| (400, e.to_string()))?;

        {
            let revoked = self.revoked_sha256.read().unwrap_or_else(|e| e.into_inner());
            if revoked.contains(&dep.bundle_sha256) {
                // Undo immediately if bundle digest itself was revoked.
                if is_shadow {
                    let _ = self.registry.clear_shadow(&envelope.tenant_id);
                } else {
                    let _ = self.registry.rollback(&envelope.tenant_id);
                }
                return Err((403, "bundle_sha256 has been revoked".into()));
            }
        }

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
    let mut storage_dir: Option<PathBuf> = None;
    let mut max_requests: Option<usize> = None;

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
            "--dir" => {
                i += 1;
                storage_dir = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi hub serve --dir` requires a directory".into())
                })?));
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

    let pub_spec = pub_spec
        .ok_or_else(|| CliError::Usage("`qi hub serve` requires `--public-key <FILE|HEX>`".into()))?;
    let pub_key = decode_hex_key(&pub_spec)?;
    let state = Arc::new(HubState::new(pub_key, storage_dir)?);

    let listener = TcpListener::bind(&bind).map_err(|e| {
        CliError::InvalidProject(format!("cannot bind qi hub on `{bind}`: {e}"))
    })?;
    let actual_addr = listener
        .local_addr()
        .map_err(|e| CliError::InvalidProject(format!("cannot read bound address: {e}")))?;

    println!("QI_HUB_LISTENING http://{actual_addr}");
    let _ = std::io::stdout().flush();

    let mut handled: usize = 0;
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(_) => continue,
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        handle_connection(&mut stream, &state);
        handled += 1;
        if let Some(limit) = max_requests {
            if handled >= limit {
                break;
            }
        }
    }

    Ok(format!("qi hub served {handled} request(s) on http://{actual_addr}"))
}

struct HttpRequest {
    method: String,
    path: String,
    query: String,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> Result<HttpRequest, (u16, String)> {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    let n = reader
        .read_line(&mut request_line)
        .map_err(|e| (400, format!("read failed: {e}")))?;
    if n == 0 {
        return Err((400, "empty request".into()));
    }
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
    let mut content_length: usize = 0;
    loop {
        let mut line = String::new();
        let bytes = reader
            .read_line(&mut line)
            .map_err(|e| (400, format!("header read failed: {e}")))?;
        header_bytes += bytes;
        if header_bytes > MAX_HEADER_BYTES {
            return Err((431, "headers exceed 64 KiB limit".into()));
        }
        if bytes == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                content_length = val
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| (400, "invalid Content-Length".into()))?;
                if content_length > MAX_BODY_BYTES {
                    return Err((413, "request body exceeds 16 MiB limit".into()));
                }
            }
        }
    }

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
        body,
    })
}

fn write_http_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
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
    let req = match read_http_request(stream) {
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
            match state.deploy_envelope_internal(envelope, slot, true) {
                Ok(val) => json_resp(200, val),
                Err((code, msg)) => json_resp(code, json!({"ok": false, "error": msg})),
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
                    v["rule_version"] = Value::String(success.rule_version);
                    v["bundle_sha256"] = Value::String(success.bundle_sha256);
                    if let Some(shadow) = success.shadow {
                        v["shadow"] = serde_json::to_value(shadow).unwrap_or(Value::Null);
                    }
                    json_resp(200, v)
                }
                Ok(Err(failure)) => {
                    let mut v = format_host_error_json(&failure.error, None);
                    v["rule_version"] = Value::String(failure.rule_version);
                    v["bundle_sha256"] = Value::String(failure.bundle_sha256);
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
<title>Qi Rule Hub — Control Plane</title>
<style>
  :root { color-scheme: dark; --bg:#0d1117; --card:#161b22; --line:#30363d; --fg:#e6edf3; --muted:#8b949e; --accent:#58a6ff; --ok:#3fb950; --warn:#d29922; --bad:#f85149; }
  body { margin:0; font:14px/1.5 ui-monospace,SFMono-Regular,Consolas,monospace; background:var(--bg); color:var(--fg); padding:24px; }
  h1 { margin:0 0 8px; font-size:20px; }
  p.sub { margin:0 0 20px; color:var(--muted); }
  .grid { display:grid; gap:16px; }
  .card { background:var(--card); border:1px solid var(--line); border-radius:8px; padding:16px; }
  table { width:100%; border-collapse:collapse; font-size:13px; }
  th,td { text-align:left; padding:8px; border-bottom:1px solid var(--line); vertical-align:top; }
  th { color:var(--muted); font-weight:600; }
  button { background:#21262d; color:var(--fg); border:1px solid var(--line); border-radius:6px; padding:4px 10px; cursor:pointer; margin-right:6px; font:inherit; }
  button:hover { border-color:var(--accent); }
  .ok { color:var(--ok); } .warn { color:var(--warn); } .bad { color:var(--bad); }
  a { color:var(--accent); text-decoration:none; }
</style>
</head>
<body>
  <h1>Qi Rule Hub — Signed Cartridge Control Plane</h1>
  <p class="sub">Ed25519 verified multi-tenant rules · Shadow dual-run diffing · <a href="/metrics">/metrics</a> · <a href="/api/v1/shadow-diffs?format=jsonl">Export Replay JSONL</a></p>
  <div class="grid">
    <div class="card">
      <strong>Tenants</strong> <button onclick="refresh()">Refresh</button>
      <table><thead><tr><th>Tenant</th><th>Active</th><th>Previous</th><th>Shadow</th><th>Calls (OK/Total)</th><th>Shadow (Match/Diff/Err)</th><th>Actions</th></tr></thead><tbody id="tenants"></tbody></table>
    </div>
    <div class="card">
      <strong>Recent Shadow Diffs</strong>
      <table><thead><tr><th>Seq</th><th>Tenant</th><th>Fn</th><th>Active -> Shadow</th><th>Status</th><th>Diff Fields</th><th>Delta (ins / us)</th></tr></thead><tbody id="diffs"></tbody></table>
    </div>
  </div>
<script>
async function act(url) { await fetch(url, { method:'POST' }); await refresh(); }
async function refresh() {
  const [tRes, dRes] = await Promise.all([fetch('/api/v1/tenants').then(r=>r.json()), fetch('/api/v1/shadow-diffs?limit=30').then(r=>r.json())]);
  document.getElementById('tenants').innerHTML = (tRes.tenants||[]).map(t => `<tr>
    <td>${t.tenant_id}</td>
    <td>${t.active_version||'-'}</td>
    <td>${t.previous_version||'-'}</td>
    <td>${t.shadow_version||'-'} (${t.shadow_config.sample_percent}%)</td>
    <td>${t.calls_ok}/${t.calls_total}</td>
    <td><span class="ok">${t.shadow_matched_total}</span> / <span class="warn">${t.shadow_diff_total}</span> / <span class="bad">${t.shadow_errors_total}</span></td>
    <td>
      ${t.shadow_version ? `<button onclick="act('/api/v1/tenants/${t.tenant_id}/promote')">Promote Shadow</button><button onclick="act('/api/v1/tenants/${t.tenant_id}/clear-shadow')">Clear</button>` : ''}
      ${t.previous_version ? `<button onclick="act('/api/v1/tenants/${t.tenant_id}/rollback')">Rollback</button>` : ''}
    </td>
  </tr>`).join('') || '<tr><td colspan="7">No tenants deployed yet.</td></tr>';
  document.getElementById('diffs').innerHTML = (dRes.shadow_diffs||[]).reverse().map(d => `<tr>
    <td>#${d.seq}</td><td>${d.tenant_id}</td><td>${d.function_name}</td>
    <td>${d.active_version} → ${d.shadow_version}</td>
    <td class="${d.matched?'ok':(d.shadow_outcome==='ok'?'warn':'bad')}">${d.matched?'MATCH':d.shadow_outcome}</td>
    <td>${(d.diff_fields||[]).join(', ')||'-'}</td>
    <td>${d.shadow_instructions-d.active_instructions} / ${d.shadow_total_us-d.active_total_us}</td>
  </tr>`).join('') || '<tr><td colspan="7">No shadow runs recorded.</td></tr>';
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
        let state = HubState::new(pub_key.clone(), Some(tmp.clone()))
            .unwrap_or_else(|e| panic!("{}", e.render()));

        // 1. Tampered envelope -> 403
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/deploy".into(),
                query: String::new(),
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
                body: serde_json::to_vec(&json!({"function": "eval", "args": [60]})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let inv: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(inv["value"]["price"], 600);
        assert_eq!(inv["shadow"]["matched"], false);
        assert_eq!(inv["shadow"]["diff_fields"], json!(["ok", "price"]));

        // 4. Export shadow diffs as qi replay JSONL + Prometheus metrics + Console HTML
        let (st, ct, body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/v1/shadow-diffs".into(),
                query: "tenant=acme&only_mismatches=true&format=jsonl".into(),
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
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        assert!(String::from_utf8_lossy(&html_body).contains("Qi Rule Hub"));

        // 5. Promote shadow v2 -> active, verify served envelope & invoke, then rollback to v1
        let (st, _, _) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/v1/tenants/acme/promote".into(),
                query: String::new(),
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
                body: serde_json::to_vec(&json!({"slot": "shadow", "envelope": env_v2})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 403);

        // 7. Verify cold restart reloads persisted active/previous envelopes and revocation list
        let reloaded = HubState::new(pub_key, Some(tmp.clone()))
            .unwrap_or_else(|e| panic!("{}", e.render()));
        assert_eq!(reloaded.registry.active_info("acme").unwrap().rule_version, "v1");
        let _ = fs::remove_dir_all(&tmp);
    }
}
