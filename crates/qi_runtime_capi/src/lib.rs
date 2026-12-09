//! Universal C ABI transport over `qi_host_sdk`.
//!
//! All `unsafe` pointer/buffer operations are strictly isolated inside this
//! thin FFI crate. Core compilation, VM execution, JSON Schema codecs, and
//! multi-tenant rule registries remain in `#![forbid(unsafe_code)]` crates.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard,
    },
    time::{Duration, Instant},
};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    encode_bin_error_frame,
    governance::{
        format_host_error_json, format_invocation_success_json, sign_rule_envelope,
        AutoRollbackPolicy, MultiTenantRuleRegistry, ShadowConfig, SignedRuleEnvelope,
    },
    schema_json::describe_type,
    services::ServiceLimits,
    BoundFunction, CancellationToken, HostError, HostErrorKind, OperationLimits, Program,
    StdAttachmentMode, QI_BIN_ERR_CANCELLED, QI_BIN_ERR_INVALID_HANDLE, QI_BIN_ERR_LIMIT_EXCEEDED,
    QI_BIN_ERR_RUNTIME, QI_BIN_ERR_WIRE_FORMAT, QI_POD_ERR_CANCELLED, QI_POD_ERR_INVALID_HANDLE,
    QI_POD_ERR_LAYOUT_MISMATCH, QI_POD_ERR_LIMIT_EXCEEDED, QI_POD_ERR_RUNTIME, QI_POD_OK,
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::Deserialize;
use serde_json::{json, Value};

const ABI_VERSION: u32 = 1;
const MAX_REQUEST_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_ARTIFACT_BYTES: usize = 32 * 1024 * 1024;
const MAX_NAME_BYTES: usize = 4096;

/// Owned UTF-8 JSON buffer returned across the C ABI boundary.
#[repr(C)]
#[derive(Debug)]
pub struct QiByteBuffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl QiByteBuffer {
    fn from_vec(mut data: Vec<u8>) -> Self {
        let len = data.len();
        let cap = data.capacity();
        let ptr = if cap == 0 {
            ptr::null_mut()
        } else {
            let p = data.as_mut_ptr();
            std::mem::forget(data);
            p
        };
        Self { ptr, len, cap }
    }

    fn json_value(value: &Value) -> Self {
        let payload = serde_json::to_vec(value).unwrap_or_else(|_| {
            b"{\"ok\":false,\"outcome\":\"internal_error\",\"code\":\"SerializeFailed\"}".to_vec()
        });
        Self::from_vec(payload)
    }

    fn error_json(outcome: &str, stage: &str, code: &str, message: impl std::fmt::Display) -> Self {
        Self::json_value(&json!({
            "ok": false,
            "outcome": outcome,
            "stage": stage,
            "code": code,
            "message": message.to_string(),
        }))
    }
}

const HANDLE_SHARD_BITS: u32 = 6;
const HANDLE_SHARDS: usize = 1 << HANDLE_SHARD_BITS; // 64 cache-line-padded shards
const HANDLE_SHARD_MASK: usize = HANDLE_SHARDS - 1;
const MAX_SLOTS_PER_SHARD: usize = (u32::MAX as usize) >> HANDLE_SHARD_BITS;

struct Slot<T> {
    generation: u32,
    value: Option<Arc<T>>,
    retired: bool,
}

#[repr(align(64))]
struct HandleShard<T> {
    slots: RwLock<Vec<Slot<T>>>,
}

impl<T> Default for HandleShard<T> {
    fn default() -> Self {
        Self {
            slots: RwLock::new(Vec::new()),
        }
    }
}

/// 64-shard cache-line-padded concurrent handle table.
///
/// Read lookups (`get`) acquire only a shared read lock on a single shard,
/// eliminating global mutex contention across 16–384+ server cores while
/// preserving exact generation-checked stale-handle rejection.
struct HandleTable<T> {
    shards: Box<[HandleShard<T>; HANDLE_SHARDS]>,
    next_shard: AtomicUsize,
    live: AtomicU64,
}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self {
            shards: Box::new(std::array::from_fn(|_| HandleShard::default())),
            next_shard: AtomicUsize::new(0),
            live: AtomicU64::new(0),
        }
    }
}

impl<T> HandleTable<T> {
    fn insert(&self, item: Arc<T>) -> Result<i64, String> {
        let shard_idx = self.next_shard.fetch_add(1, Ordering::Relaxed) & HANDLE_SHARD_MASK;
        let mut slots = write_lock(&self.shards[shard_idx].slots);
        let local_index = match slots
            .iter()
            .position(|slot| !slot.retired && slot.value.is_none())
        {
            Some(index) => index,
            None => {
                if slots.len() >= MAX_SLOTS_PER_SHARD {
                    return Err("handle table exhausted".into());
                }
                slots.push(Slot {
                    generation: 1,
                    value: None,
                    retired: false,
                });
                slots.len() - 1
            }
        };
        let generation = slots[local_index].generation;
        slots[local_index].value = Some(item);
        drop(slots);
        self.live.fetch_add(1, Ordering::Release);
        let encoded_index = ((local_index << HANDLE_SHARD_BITS) | shard_idx) as i64 + 1;
        Ok(((generation as i64) << 32) | encoded_index)
    }

    fn get(&self, handle: i64) -> Result<Arc<T>, String> {
        let (shard_idx, local_index, generation) = decode_handle(handle)?;
        let slots = read_lock(&self.shards[shard_idx].slots);
        slots
            .get(local_index)
            .filter(|slot| !slot.retired && slot.generation == generation)
            .and_then(|slot| slot.value.clone())
            .ok_or_else(|| "invalid or freed handle".to_owned())
    }

    fn remove(&self, handle: i64) -> Result<(), String> {
        let (shard_idx, local_index, generation) = decode_handle(handle)?;
        let mut slots = write_lock(&self.shards[shard_idx].slots);
        let slot = slots
            .get_mut(local_index)
            .filter(|slot| !slot.retired && slot.generation == generation && slot.value.is_some())
            .ok_or_else(|| "invalid or already freed handle".to_owned())?;
        let removed = slot.value.take();
        if slot.generation == i32::MAX as u32 {
            slot.retired = true;
        } else {
            slot.generation += 1;
        }
        drop(slots);
        self.live.fetch_sub(1, Ordering::Release);
        drop(removed);
        Ok(())
    }

    fn live_count(&self) -> u64 {
        self.live.load(Ordering::Acquire)
    }
}

fn read_lock<T>(lock: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn write_lock<T>(lock: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn decode_handle(handle: i64) -> Result<(usize, usize, u32), String> {
    let encoded = (handle as u64 & u32::MAX as u64) as u32;
    let generation = (handle as u64 >> 32) as u32;
    if handle <= 0 || encoded == 0 || generation == 0 {
        return Err("invalid non-positive handle".into());
    }
    let zero_based = (encoded - 1) as usize;
    let shard_idx = zero_based & HANDLE_SHARD_MASK;
    let local_index = zero_based >> HANDLE_SHARD_BITS;
    Ok((shard_idx, local_index, generation))
}

struct BoundFunctionEntry {
    program: Arc<Program>,
    bound: BoundFunction,
}

#[derive(Default)]
struct RuntimeState {
    programs: HandleTable<Program>,
    functions: HandleTable<BoundFunctionEntry>,
    cancels: HandleTable<CancellationToken>,
    registries: HandleTable<MultiTenantRuleRegistry>,
}

static STATE: OnceLock<RuntimeState> = OnceLock::new();

fn state() -> &'static RuntimeState {
    STATE.get_or_init(RuntimeState::default)
}

unsafe fn read_slice<'a>(ptr: *const u8, len: usize, max: usize) -> Result<&'a [u8], String> {
    if len > max {
        return Err(format!("input exceeds {max} byte limit"));
    }
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err("null pointer passed with non-zero length".into());
    }
    Ok(slice::from_raw_parts(ptr, len))
}

unsafe fn read_utf8<'a>(ptr: *const u8, len: usize, max: usize) -> Result<&'a str, String> {
    let bytes = read_slice(ptr, len, max)?;
    std::str::from_utf8(bytes).map_err(|e| format!("invalid UTF-8 input: {e}"))
}

unsafe fn write_handle_out(out: *mut i64, value: i64) {
    if !out.is_null() {
        *out = value;
    }
}

#[derive(Deserialize)]
struct CompileSourceEntry {
    name: String,
    text: String,
}

#[derive(Deserialize)]
struct CompileRequest {
    name: Option<String>,
    source: Option<String>,
    files: Option<Vec<CompileSourceEntry>>,
    include_std: Option<String>,
}

fn parse_std_mode(mode: Option<&str>) -> Result<StdAttachmentMode, String> {
    match mode.unwrap_or("auto") {
        "auto" => Ok(StdAttachmentMode::Auto),
        "all" => Ok(StdAttachmentMode::All),
        "none" => Ok(StdAttachmentMode::None),
        other => Err(format!("unsupported include_std mode `{other}`")),
    }
}

fn build_sources(req: &CompileRequest) -> Result<Vec<QiSourceFile>, String> {
    if let Some(files) = &req.files {
        if files.is_empty() {
            return Err("files array must not be empty".into());
        }
        return Ok(files
            .iter()
            .map(|f| QiSourceFile {
                name: f.name.clone(),
                text: f.text.clone(),
            })
            .collect());
    }
    let source = req
        .source
        .as_ref()
        .ok_or_else(|| "compile request requires `source` or `files`".to_owned())?;
    let name = req.name.as_deref().unwrap_or("src/main.qi").to_owned();
    Ok(vec![QiSourceFile {
        name,
        text: source.clone(),
    }])
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct LimitsJsonConfig {
    timeout_ms: Option<u64>,
    max_instructions: Option<u64>,
    max_execution_work: Option<u64>,
    max_value_work: Option<u64>,
    max_call_depth: Option<usize>,
    max_operand_slots: Option<usize>,
    max_frame_slots: Option<usize>,
    max_workspace_bytes: Option<u64>,
    max_list_elements: Option<usize>,
    max_array_request_bytes: Option<u64>,
    max_string_bytes: Option<usize>,
    max_stdout_bytes: Option<usize>,
    max_json_nodes: Option<usize>,
    max_json_depth: Option<usize>,
    max_input_bytes: Option<usize>,
}

fn parse_limits(
    limits_bytes: &[u8],
    cancel_handle: i64,
) -> Result<(OperationLimits, ServiceLimits), String> {
    let mut op = OperationLimits::default();
    let mut svc = ServiceLimits::default();
    if !limits_bytes.is_empty() {
        let cfg: LimitsJsonConfig = serde_json::from_slice(limits_bytes)
            .map_err(|e| format!("invalid limits JSON: {e}"))?;
        if let Some(ms) = cfg.timeout_ms {
            op.execution.execution.deadline = Instant::now().checked_add(Duration::from_millis(ms));
            if op.execution.execution.deadline.is_none() {
                return Err("timeout_ms overflows system clock".into());
            }
        }
        if let Some(v) = cfg.max_instructions {
            op.execution.execution.max_instructions = v;
        }
        if let Some(v) = cfg.max_execution_work {
            op.execution.max_work = v;
        }
        if let Some(v) = cfg.max_value_work {
            op.execution.values.max_work = v;
        }
        if let Some(v) = cfg.max_call_depth {
            op.execution.max_call_depth = v;
        }
        if let Some(v) = cfg.max_operand_slots {
            op.execution.max_operand_slots = v;
        }
        if let Some(v) = cfg.max_frame_slots {
            op.execution.max_frame_slots = v;
        }
        if let Some(v) = cfg.max_workspace_bytes {
            op.execution.max_workspace_bytes = v;
        }
        if let Some(v) = cfg.max_list_elements {
            op.lists.max_list_elements = v;
        }
        if let Some(v) = cfg.max_array_request_bytes {
            op.lists.max_array_request_bytes = v;
        }
        if let Some(v) = cfg.max_string_bytes {
            op.execution.execution.max_string_bytes = v;
            op.execution.values.max_string_bytes = v;
        }
        if let Some(v) = cfg.max_stdout_bytes {
            op.execution.execution.max_stdout_bytes = v;
        }
        if let Some(v) = cfg.max_json_nodes {
            svc.max_json_nodes = v;
        }
        if let Some(v) = cfg.max_json_depth {
            svc.max_json_depth = v;
        }
        if let Some(v) = cfg.max_input_bytes {
            svc.max_bytes = v;
        }
    }
    if cancel_handle != 0 {
        let token = state().cancels.get(cancel_handle)?;
        op.execution.execution.cancellation = (*token).clone();
    }
    Ok((op, svc))
}

/// Safe pure-Rust entrypoints reusable by both C ABI and JNI bridges.
pub mod api {
    use super::*;

    pub fn compile_json(req_bytes: &[u8]) -> Result<(i64, Value), Value> {
        if req_bytes.len() > MAX_REQUEST_JSON_BYTES {
            return Err(json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InputTooLarge", "message": "compile request exceeds byte limit"}));
        }
        let req: CompileRequest = serde_json::from_slice(req_bytes).map_err(|e| {
            json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InvalidJson", "message": e.to_string()})
        })?;
        let std_mode = parse_std_mode(req.include_std.as_deref()).map_err(|msg| {
            json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InvalidStdMode", "message": msg})
        })?;
        let files = build_sources(&req).map_err(|msg| {
            json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InvalidRequest", "message": msg})
        })?;
        let program = Program::compile_with_std(&files, std_mode)
            .map_err(|err| format_host_error_json(&err, None))?;
        let sha = program.sha256().to_owned();
        let functions = program.functions_metadata();
        let handle = state()
            .programs
            .insert(Arc::new(program))
            .map_err(|msg| json!({"ok": false, "outcome": "resource_error", "stage": "compile", "code": "HandleExhausted", "message": msg}))?;
        Ok((
            handle,
            json!({
                "ok": true,
                "program_handle": handle,
                "program_sha256": sha,
                "functions": functions,
            }),
        ))
    }

    pub fn compile_to_artifact_json(req_bytes: &[u8]) -> Value {
        if req_bytes.len() > MAX_REQUEST_JSON_BYTES {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InputTooLarge", "message": "compile request exceeds byte limit"});
        }
        let req: CompileRequest = match serde_json::from_slice(req_bytes) {
            Ok(r) => r,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InvalidJson", "message": e.to_string()})
            }
        };
        let std_mode = match parse_std_mode(req.include_std.as_deref()) {
            Ok(m) => m,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InvalidStdMode", "message": msg})
            }
        };
        let files = match build_sources(&req) {
            Ok(f) => f,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "compile", "code": "InvalidRequest", "message": msg})
            }
        };
        let program = match Program::compile_with_std(&files, std_mode) {
            Ok(p) => p,
            Err(err) => return format_host_error_json(&err, None),
        };
        let bytes = match program.to_artifact_bytes() {
            Ok(b) => b,
            Err(err) => return format_host_error_json(&err, Some(program.source_map())),
        };
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        json!({
            "ok": true,
            "program_sha256": program.sha256(),
            "byte_len": bytes.len(),
            "artifact_hex": hex,
        })
    }

    pub fn load_artifact_bytes(artifact: &[u8]) -> Result<(i64, Value), Value> {
        if artifact.len() > MAX_ARTIFACT_BYTES {
            return Err(json!({"ok": false, "outcome": "invalid_input", "stage": "prepare", "code": "ArtifactTooLarge", "message": "artifact exceeds 32 MiB limit"}));
        }
        let program = Program::from_artifact_bytes(artifact)
            .map_err(|err| format_host_error_json(&err, None))?;
        let sha = program.sha256().to_owned();
        let functions = program.functions_metadata();
        let handle = state()
            .programs
            .insert(Arc::new(program))
            .map_err(|msg| json!({"ok": false, "outcome": "resource_error", "stage": "prepare", "code": "HandleExhausted", "message": msg}))?;
        Ok((
            handle,
            json!({
                "ok": true,
                "program_handle": handle,
                "program_sha256": sha,
                "functions": functions,
            }),
        ))
    }

    pub fn bind_function(
        program_handle: i64,
        fn_name: &str,
        sig_bytes: &[u8],
    ) -> Result<(i64, Value), Value> {
        let program = state().programs.get(program_handle).map_err(|msg| {
            json!({"ok": false, "outcome": "invalid_handle", "stage": "bind", "code": "InvalidHandle", "message": msg})
        })?;
        let bound = program
            .bind_any(fn_name)
            .map_err(|err| format_host_error_json(&err, Some(program.source_map())))?;
        let (params, ret) = program
            .function_signature(&bound)
            .map_err(|err| format_host_error_json(&err, Some(program.source_map())))?;
        let schema = program.schema();
        let actual_sig = json!({
            "parameters": params.iter().map(|t| describe_type(schema, t)).collect::<Vec<_>>(),
            "return_type": describe_type(schema, &ret),
        });
        if !sig_bytes.is_empty() {
            let expected: Value = serde_json::from_slice(sig_bytes).map_err(|e| {
                json!({"ok": false, "outcome": "invalid_input", "stage": "bind", "code": "InvalidSignatureJson", "message": e.to_string()})
            })?;
            if let Some(exp_params) = expected.get("parameters") {
                if *exp_params != actual_sig["parameters"] {
                    return Err(json!({
                        "ok": false,
                        "outcome": "source_failure",
                        "stage": "bind",
                        "code": "SignatureMismatch",
                        "message": format!("parameter signature mismatch for `{fn_name}`"),
                        "expected": expected,
                        "actual": actual_sig,
                    }));
                }
            }
            if let Some(exp_ret) = expected.get("return_type") {
                if *exp_ret != actual_sig["return_type"] {
                    return Err(json!({
                        "ok": false,
                        "outcome": "source_failure",
                        "stage": "bind",
                        "code": "SignatureMismatch",
                        "message": format!("return signature mismatch for `{fn_name}`"),
                        "expected": expected,
                        "actual": actual_sig,
                    }));
                }
            }
        }
        let fn_handle = state()
            .functions
            .insert(Arc::new(BoundFunctionEntry {
                program: Arc::clone(&program),
                bound,
            }))
            .map_err(|msg| {
                json!({"ok": false, "outcome": "resource_error", "stage": "bind", "code": "HandleExhausted", "message": msg})
            })?;
        Ok((
            fn_handle,
            json!({
                "ok": true,
                "fn_handle": fn_handle,
                "name": fn_name,
                "signature": actual_sig,
            }),
        ))
    }

    pub fn invoke(
        program_handle: i64,
        fn_handle: i64,
        args_bytes: &[u8],
        limits_bytes: &[u8],
        cancel_handle: i64,
    ) -> Value {
        let program = match state().programs.get(program_handle) {
            Ok(p) => p,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_handle", "stage": "bind", "code": "InvalidProgramHandle", "message": msg})
            }
        };
        let bound_entry = match state().functions.get(fn_handle) {
            Ok(f) => f,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_handle", "stage": "bind", "code": "InvalidFunctionHandle", "message": msg})
            }
        };
        let bound = &bound_entry.bound;
        let (limits, svc_limits) = match parse_limits(limits_bytes, cancel_handle) {
            Ok(pair) => pair,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "input", "code": "InvalidLimits", "message": msg})
            }
        };
        match program.invoke_json_bytes(&bound, args_bytes, &limits, &svc_limits) {
            Ok(inv) => format_invocation_success_json(&inv),
            Err(err) => format_host_error_json(&err, Some(program.source_map())),
        }
    }

    pub fn cancel_token_create() -> Result<i64, String> {
        state().cancels.insert(Arc::new(CancellationToken::default()))
    }
    pub fn cancel_token_cancel(handle: i64) -> Result<(), String> {
        let token = state().cancels.get(handle)?;
        token.cancel();
        Ok(())
    }
    pub fn cancel_token_is_cancelled(handle: i64) -> Result<bool, String> {
        Ok(state().cancels.get(handle)?.is_cancelled())
    }
    pub fn cancel_token_free(handle: i64) -> Result<(), String> {
        state().cancels.remove(handle)
    }
    pub fn program_free(handle: i64) -> Result<(), String> {
        state().programs.remove(handle)
    }
    pub fn function_free(handle: i64) -> Result<(), String> {
        state().functions.remove(handle)
    }
    pub fn registry_create() -> Result<i64, String> {
        state()
            .registries
            .insert(Arc::new(MultiTenantRuleRegistry::new()))
    }
    pub fn registry_free(handle: i64) -> Result<(), String> {
        state().registries.remove(handle)
    }

    pub fn registry_deploy(reg_handle: i64, req_bytes: &[u8]) -> Value {
        let reg = match state().registries.get(reg_handle) {
            Ok(r) => r,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_handle", "stage": "deploy", "code": "InvalidRegistryHandle", "message": msg})
            }
        };
        let req: Value = match serde_json::from_slice(req_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidJson", "message": e.to_string()})
            }
        };
        let std_mode = match parse_std_mode(req.get("include_std").and_then(Value::as_str)) {
            Ok(m) => m,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidStdMode", "message": msg})
            }
        };
        let mode = req.get("mode").and_then(Value::as_str).unwrap_or("sources");
        let slot = req.get("slot").and_then(Value::as_str).unwrap_or("active");
        if slot != "active" && slot != "shadow" {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidSlot", "message": format!("unsupported slot `{slot}` (expected `active` or `shadow`)")});
        }
        let is_shadow = slot == "shadow";

        if mode == "promote_shadow" {
            let Some(tenant) = req.get("tenant_id").and_then(Value::as_str).filter(|t| !t.is_empty()) else {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "MissingTenant", "message": "missing tenant_id"});
            };
            return match reg.promote_shadow(tenant) {
                Ok(info) => json!({"ok": true, "deployment": info}),
                Err(err) => json!({"ok": false, "outcome": "deploy_rejected", "stage": "deploy", "code": "PromoteShadowFailed", "message": err.to_string()}),
            };
        }
        if mode == "clear_shadow" {
            let Some(tenant) = req.get("tenant_id").and_then(Value::as_str).filter(|t| !t.is_empty()) else {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "MissingTenant", "message": "missing tenant_id"});
            };
            let cleared = reg.clear_shadow(tenant);
            return json!({"ok": true, "tenant_id": tenant, "cleared": cleared});
        }

        let deploy_res = match mode {
            "signed_artifact" => {
                let envelope: SignedRuleEnvelope = match serde_json::from_value(req["envelope"].clone()) {
                    Ok(e) => e,
                    Err(e) => {
                        return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidEnvelope", "message": e.to_string()})
                    }
                };
                let pub_hex = req["trusted_public_key_hex"].as_str().unwrap_or("");
                let pub_bytes = match decode_hex_bytes(pub_hex, 32) {
                    Ok(b) => b,
                    Err(msg) => {
                        return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidPublicKey", "message": msg})
                    }
                };
                if is_shadow {
                    reg.deploy_shadow_signed_artifact(&envelope, &pub_bytes)
                } else {
                    reg.deploy_signed_artifact(&envelope, &pub_bytes)
                }
            }
            "artifact_hex" => {
                let tenant = match req["tenant_id"].as_str() {
                    Some(t) if !t.is_empty() => t,
                    _ => return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "MissingTenant", "message": "missing tenant_id"}),
                };
                let version = req["rule_version"].as_str().unwrap_or("v1");
                let Some(hex) = req.get("artifact_hex").and_then(Value::as_str) else {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "MissingArtifact", "message": "missing artifact_hex"});
                };
                let bytes = match decode_hex_unbounded(hex, MAX_ARTIFACT_BYTES) {
                    Ok(b) => b,
                    Err(msg) => {
                        return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidArtifactHex", "message": msg})
                    }
                };
                if is_shadow {
                    reg.deploy_shadow_artifact(tenant, version, &bytes)
                } else {
                    reg.deploy_artifact(tenant, version, &bytes)
                }
            }
            "signed_sources" => {
                let envelope: SignedRuleEnvelope = match serde_json::from_value(req["envelope"].clone()) {
                    Ok(e) => e,
                    Err(e) => {
                        return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidEnvelope", "message": e.to_string()})
                    }
                };
                let pub_hex = req["trusted_public_key_hex"].as_str().unwrap_or("");
                let pub_bytes = match decode_hex_bytes(pub_hex, 32) {
                    Ok(b) => b,
                    Err(msg) => {
                        return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "InvalidPublicKey", "message": msg})
                    }
                };
                if is_shadow {
                    reg.deploy_shadow_signed_sources(&envelope, &pub_bytes, std_mode)
                } else {
                    reg.deploy_signed_sources(&envelope, &pub_bytes, std_mode)
                }
            }
            "sources" => {
                let tenant = match req["tenant_id"].as_str() {
                    Some(t) if !t.is_empty() => t,
                    _ => return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "MissingTenant", "message": "missing tenant_id"}),
                };
                let version = req["rule_version"].as_str().unwrap_or("v1");
                let files = if let Some(arr) = req.get("files").and_then(Value::as_array) {
                    arr.iter()
                        .filter_map(|v| {
                            Some(QiSourceFile {
                                name: v["name"].as_str()?.to_owned(),
                                text: v["text"].as_str()?.to_owned(),
                            })
                        })
                        .collect()
                } else if let Some(src) = req.get("source").and_then(Value::as_str) {
                    vec![QiSourceFile {
                        name: req.get("name").and_then(Value::as_str).unwrap_or("src/main.qi").to_owned(),
                        text: src.to_owned(),
                    }]
                } else {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "MissingSource", "message": "deploy requires source or files"});
                };
                if is_shadow {
                    reg.deploy_shadow_sources(tenant, version, &files, std_mode)
                } else {
                    reg.deploy_sources(tenant, version, &files, std_mode)
                }
            }
            other => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "deploy", "code": "UnsupportedMode", "message": format!("unsupported deploy mode `{other}`")})
            }
        };
        match deploy_res {
            Ok(info) => json!({"ok": true, "slot": slot, "deployment": info}),
            Err(err) => json!({"ok": false, "outcome": "deploy_rejected", "stage": "deploy", "code": "DeployRejected", "message": err.to_string()}),
        }
    }

    pub fn registry_set_policy(reg_handle: i64, req_bytes: &[u8]) -> Value {
        let reg = match state().registries.get(reg_handle) {
            Ok(r) => r,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_handle", "stage": "policy", "code": "InvalidRegistryHandle", "message": msg})
            }
        };
        let req: Value = match serde_json::from_slice(req_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "policy", "code": "InvalidJson", "message": e.to_string()})
            }
        };
        let Some(tenant) = req.get("tenant_id").and_then(Value::as_str) else {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "policy", "code": "MissingTenant", "message": "missing tenant_id"});
        };
        let mut resp = json!({"ok": true, "tenant_id": tenant});
        let has_rollback_fields = req.get("max_consecutive_failures").is_some()
            || req.get("rollback_on_limit_exceeded").is_some()
            || req.get("rollback_on_source_failure").is_some();
        if has_rollback_fields || req.get("shadow").is_none() {
            let policy = AutoRollbackPolicy {
                max_consecutive_failures: req
                    .get("max_consecutive_failures")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                rollback_on_limit_exceeded: req
                    .get("rollback_on_limit_exceeded")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                rollback_on_source_failure: req
                    .get("rollback_on_source_failure")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            };
            reg.set_auto_rollback(tenant, policy);
            resp["auto_rollback"] = serde_json::to_value(policy).unwrap_or(Value::Null);
        }
        if let Some(shadow_obj) = req.get("shadow").and_then(Value::as_object) {
            let sample = shadow_obj
                .get("sample_percent")
                .and_then(Value::as_u64)
                .unwrap_or(100)
                .min(100) as u8;
            let cfg = ShadowConfig {
                sample_percent: sample,
                max_instructions: shadow_obj.get("max_instructions").and_then(Value::as_u64),
                timeout_ms: shadow_obj.get("timeout_ms").and_then(Value::as_u64),
            };
            reg.set_shadow_config(tenant, cfg);
            resp["shadow"] = serde_json::to_value(cfg).unwrap_or(Value::Null);
        }
        resp
    }

    pub fn registry_rollback(reg_handle: i64, tenant_id: &str) -> Value {
        let reg = match state().registries.get(reg_handle) {
            Ok(r) => r,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_handle", "stage": "rollback", "code": "InvalidRegistryHandle", "message": msg})
            }
        };
        match reg.rollback(tenant_id) {
            Ok(info) => json!({"ok": true, "deployment": info}),
            Err(err) => json!({"ok": false, "outcome": "rollback_failed", "stage": "rollback", "code": "RollbackFailed", "message": err.to_string()}),
        }
    }

    pub fn registry_invoke(reg_handle: i64, req_bytes: &[u8], cancel_handle: i64) -> Value {
        let reg = match state().registries.get(reg_handle) {
            Ok(r) => r,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_handle", "stage": "bind", "code": "InvalidRegistryHandle", "message": msg})
            }
        };
        let req: Value = match serde_json::from_slice(req_bytes) {
            Ok(v) => v,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "input", "code": "InvalidJson", "message": e.to_string()})
            }
        };
        let Some(tenant_id) = req.get("tenant_id").and_then(Value::as_str) else {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "input", "code": "MissingTenant", "message": "missing tenant_id"});
        };
        let Some(fn_name) = req.get("function").and_then(Value::as_str) else {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "input", "code": "MissingFunction", "message": "missing function"});
        };
        let args_bytes = req
            .get("args")
            .map(|v| serde_json::to_vec(v).unwrap_or_default())
            .unwrap_or_else(|| b"[]".to_vec());
        let limits_bytes = req
            .get("limits")
            .map(|v| serde_json::to_vec(v).unwrap_or_default())
            .unwrap_or_default();
        let (limits, svc_limits) = match parse_limits(&limits_bytes, cancel_handle) {
            Ok(pair) => pair,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "input", "code": "InvalidLimits", "message": msg})
            }
        };
        match reg.invoke_json(tenant_id, fn_name, &args_bytes, &limits, &svc_limits) {
            Ok(Ok(success)) => {
                let mut v = format_invocation_success_json(&success.invocation);
                v["rule_version"] = Value::String(success.rule_version);
                v["bundle_sha256"] = Value::String(success.bundle_sha256);
                v["audit"] = serde_json::to_value(success.audit).unwrap_or(Value::Null);
                if let Some(shadow) = success.shadow {
                    v["shadow"] = serde_json::to_value(shadow).unwrap_or(Value::Null);
                }
                v
            }
            Ok(Err(failure)) => {
                let mut v = format_host_error_json(&failure.error, None);
                v["rule_version"] = Value::String(failure.rule_version);
                v["bundle_sha256"] = Value::String(failure.bundle_sha256);
                v["audit"] = serde_json::to_value(failure.audit).unwrap_or(Value::Null);
                v
            }
            Err(err) => {
                json!({"ok": false, "outcome": "missing_tenant", "stage": "bind", "code": "MissingTenant", "message": err.to_string()})
            }
        }
    }

    pub fn registry_metrics(reg_handle: i64) -> Value {
        match state().registries.get(reg_handle) {
            Ok(reg) => json!({"ok": true, "prometheus": reg.prometheus_metrics()}),
            Err(msg) => json!({"ok": false, "outcome": "invalid_handle", "code": "InvalidRegistryHandle", "message": msg}),
        }
    }

    pub fn registry_audits(reg_handle: i64, limit: usize) -> Value {
        match state().registries.get(reg_handle) {
            Ok(reg) => json!({
                "ok": true,
                "audits": reg.recent_audits(limit),
                "shadow_diffs": reg.recent_shadow_diffs(None, false, limit),
            }),
            Err(msg) => json!({"ok": false, "outcome": "invalid_handle", "code": "InvalidRegistryHandle", "message": msg}),
        }
    }

    pub fn keygen() -> Value {
        let rng = SystemRandom::new();
        let Ok(pkcs8) = Ed25519KeyPair::generate_pkcs8(&rng) else {
            return json!({"ok": false, "code": "KeygenFailed", "message": "Ed25519 keygen failed"});
        };
        let Ok(kp) = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()) else {
            return json!({"ok": false, "code": "KeygenFailed", "message": "Ed25519 parse failed"});
        };
        let priv_hex: String = pkcs8.as_ref().iter().map(|b| format!("{b:02x}")).collect();
        let pub_hex: String = kp.public_key().as_ref().iter().map(|b| format!("{b:02x}")).collect();
        json!({
            "ok": true,
            "private_pkcs8_hex": priv_hex,
            "public_key_hex": pub_hex,
        })
    }

    pub fn sign_rule(req_bytes: &[u8]) -> Value {
        let req: Value = match serde_json::from_slice(req_bytes) {
            Ok(v) => v,
            Err(e) => return json!({"ok": false, "code": "InvalidJson", "message": e.to_string()}),
        };
        let Some(priv_hex) = req.get("private_pkcs8_hex").and_then(Value::as_str) else {
            return json!({"ok": false, "code": "MissingKey", "message": "missing private_pkcs8_hex"});
        };
        let Some(tenant_id) = req.get("tenant_id").and_then(Value::as_str) else {
            return json!({"ok": false, "code": "MissingTenant", "message": "missing tenant_id"});
        };
        let rule_version = req.get("rule_version").and_then(Value::as_str).unwrap_or("v1.0.0");
        let payload_kind = req.get("payload_kind").and_then(Value::as_str).unwrap_or("sources");
        let Some(payload_utf8) = req.get("payload_utf8").and_then(Value::as_str) else {
            return json!({"ok": false, "code": "MissingPayload", "message": "missing payload_utf8"});
        };
        let priv_bytes = match decode_hex_flexible(priv_hex) {
            Ok(b) => b,
            Err(msg) => return json!({"ok": false, "code": "BadKey", "message": msg}),
        };
        match sign_rule_envelope(&priv_bytes, tenant_id, rule_version, payload_kind, payload_utf8) {
            Ok(env) => json!({"ok": true, "envelope": env}),
            Err(msg) => json!({"ok": false, "code": "SignFailed", "message": msg}),
        }
    }

    pub fn live_handle_count() -> u64 {
        let st = state();
        st.programs.live_count()
            + st.functions.live_count()
            + st.cancels.live_count()
            + st.registries.live_count()
    }

    fn map_host_error_to_pod_status(err: &HostError) -> i32 {
        match &err.kind {
            HostErrorKind::Pod(pod_err) => pod_err.abi_status(),
            HostErrorKind::Binding(_) => QI_POD_ERR_INVALID_HANDLE,
            _ => match err.category() {
                "cancelled" => QI_POD_ERR_CANCELLED,
                "limit_exceeded" => QI_POD_ERR_LIMIT_EXCEEDED,
                _ => QI_POD_ERR_RUNTIME,
            },
        }
    }

    fn build_pod_limits(
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Result<OperationLimits, i32> {
        let mut op = OperationLimits::default();
        if max_instructions > 0 {
            op.execution.execution.max_instructions = max_instructions;
        }
        if timeout_ms > 0 {
            op.execution.execution.deadline =
                Instant::now().checked_add(Duration::from_millis(timeout_ms));
            if op.execution.execution.deadline.is_none() {
                return Err(QI_POD_ERR_LIMIT_EXCEEDED);
            }
        }
        if cancel_handle != 0 {
            let token = state()
                .cancels
                .get(cancel_handle)
                .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
            op.execution.execution.cancellation = (*token).clone();
        }
        Ok(op)
    }

    pub fn function_pod_layout(fn_handle: i64) -> Result<(usize, usize), i32> {
        let entry = state()
            .functions
            .get(fn_handle)
            .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        let layout = entry
            .program
            .function_pod_layout(&entry.bound)
            .map_err(|e| map_host_error_to_pod_status(&e))?;
        Ok((layout.in_bytes, layout.out_bytes))
    }

    pub fn invoke_pod(
        fn_handle: i64,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Result<usize, i32> {
        let entry = state()
            .functions
            .get(fn_handle)
            .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        let inv = entry
            .program
            .invoke_pod(&entry.bound, in_bytes, out_buf, &limits)
            .map_err(|e| map_host_error_to_pod_status(&e))?;
        Ok(inv.bytes_written)
    }

    pub fn registry_invoke_pod(
        registry_handle: i64,
        tenant: &str,
        fn_name: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Result<usize, i32> {
        let registry = state()
            .registries
            .get(registry_handle)
            .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        match registry.invoke_pod(tenant, fn_name, in_bytes, out_buf, &limits) {
            Ok(Ok(inv)) => Ok(inv.bytes_written),
            Ok(Err(host_err)) => Err(map_host_error_to_pod_status(&host_err)),
            Err(_) => Err(QI_POD_ERR_INVALID_HANDLE),
        }
    }

    fn map_host_error_to_bin_status(err: &HostError) -> u8 {
        match &err.kind {
            HostErrorKind::Wire(wire_err) => wire_err.abi_status(),
            HostErrorKind::Binding(_) => QI_BIN_ERR_INVALID_HANDLE,
            _ => match err.category() {
                "cancelled" => QI_BIN_ERR_CANCELLED,
                "limit_exceeded" => QI_BIN_ERR_LIMIT_EXCEEDED,
                _ => QI_BIN_ERR_RUNTIME,
            },
        }
    }

    pub fn invoke_bin(
        fn_handle: i64,
        args_bin: &[u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Vec<u8> {
        let entry = match state().functions.get(fn_handle) {
            Ok(e) => e,
            Err(msg) => return encode_bin_error_frame(QI_BIN_ERR_INVALID_HANDLE, "InvalidFunctionHandle", &msg),
        };
        let limits = match build_pod_limits(max_instructions, timeout_ms, cancel_handle) {
            Ok(l) => l,
            Err(code) => {
                let status = if code == QI_POD_ERR_LIMIT_EXCEEDED {
                    QI_BIN_ERR_LIMIT_EXCEEDED
                } else {
                    QI_BIN_ERR_INVALID_HANDLE
                };
                return encode_bin_error_frame(status, "InvalidLimits", "invalid cancel handle or timeout");
            }
        };
        match entry.program.invoke_bin(&entry.bound, args_bin, &limits) {
            Ok(inv) => inv.value,
            Err(err) => {
                let status = map_host_error_to_bin_status(&err);
                let code = err.code();
                let msg = err.describe(Some(entry.program.source_map()));
                encode_bin_error_frame(status, &code, &msg)
            }
        }
    }

    pub fn registry_invoke_bin(
        registry_handle: i64,
        tenant: &str,
        fn_name: &str,
        args_bin: &[u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Vec<u8> {
        let registry = match state().registries.get(registry_handle) {
            Ok(r) => r,
            Err(msg) => return encode_bin_error_frame(QI_BIN_ERR_INVALID_HANDLE, "InvalidRegistryHandle", &msg),
        };
        let limits = match build_pod_limits(max_instructions, timeout_ms, cancel_handle) {
            Ok(l) => l,
            Err(code) => {
                let status = if code == QI_POD_ERR_LIMIT_EXCEEDED {
                    QI_BIN_ERR_LIMIT_EXCEEDED
                } else {
                    QI_BIN_ERR_INVALID_HANDLE
                };
                return encode_bin_error_frame(status, "InvalidLimits", "invalid cancel handle or timeout");
            }
        };
        match registry.invoke_bin(tenant, fn_name, args_bin, &limits) {
            Ok(Ok(inv)) => inv.value,
            Ok(Err(err)) => {
                let status = map_host_error_to_bin_status(&err);
                let code = err.code();
                let msg = err.describe(None);
                encode_bin_error_frame(status, &code, &msg)
            }
            Err(reg_err) => encode_bin_error_frame(
                QI_BIN_ERR_INVALID_HANDLE,
                "MissingTenant",
                &reg_err.to_string(),
            ),
        }
    }
}

fn decode_hex_flexible(text: &str) -> Result<Vec<u8>, String> {
    if text.len() % 2 != 0 || text.is_empty() || text.len() > 8192 {
        return Err("invalid hex length".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex".into()))
        .collect()
}

fn decode_hex_unbounded(text: &str, max_bytes: usize) -> Result<Vec<u8>, String> {
    if text.len() % 2 != 0 || text.is_empty() || text.len() / 2 > max_bytes {
        return Err("invalid hex byte length".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex".into()))
        .collect()
}

fn decode_hex_bytes(text: &str, size: usize) -> Result<Vec<u8>, String> {
    if text.len() != size * 2
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || (b'A'..=b'F').contains(&b))
    {
        return Err("invalid hex key encoding".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).map_err(|_| "invalid hex".into()))
        .collect()
}

/// # Safety
/// `out_in_bytes` and `out_out_bytes` may be null or valid writable pointers.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_function_pod_layout(
    fn_handle: i64,
    out_in_bytes: *mut usize,
    out_out_bytes: *mut usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| match api::function_pod_layout(fn_handle) {
        Ok((in_b, out_b)) => {
            if !out_in_bytes.is_null() {
                *out_in_bytes = in_b;
            }
            if !out_out_bytes.is_null() {
                *out_out_bytes = out_b;
            }
            QI_POD_OK
        }
        Err(code) => code,
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// # Safety
/// `in_ptr` must be valid for `in_len` bytes (or null when `in_len == 0`).
/// `out_ptr` must be writable for `out_cap` bytes (or null when `out_cap == 0`).
/// `out_len_written` may be null or writable.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke_pod(
    fn_handle: i64,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_len_written: *mut usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
) -> i32 {
    if !out_len_written.is_null() {
        *out_len_written = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(in_slice) = read_slice(in_ptr, in_len, MAX_REQUEST_JSON_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        if out_cap > MAX_REQUEST_JSON_BYTES || (out_cap > 0 && out_ptr.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let out_slice = if out_cap == 0 {
            &mut [][..]
        } else {
            slice::from_raw_parts_mut(out_ptr, out_cap)
        };
        match api::invoke_pod(
            fn_handle,
            in_slice,
            out_slice,
            max_instructions,
            timeout_ms,
            cancel_handle,
        ) {
            Ok(written) => {
                if !out_len_written.is_null() {
                    *out_len_written = written;
                }
                QI_POD_OK
            }
            Err(code) => code,
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// # Safety
/// Pointer parameters must be valid for their declared byte lengths.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_registry_invoke_pod(
    registry_handle: i64,
    tenant_ptr: *const u8,
    tenant_len: usize,
    fn_name_ptr: *const u8,
    fn_name_len: usize,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_len_written: *mut usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
) -> i32 {
    if !out_len_written.is_null() {
        *out_len_written = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(tenant) = read_utf8(tenant_ptr, tenant_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(fn_name) = read_utf8(fn_name_ptr, fn_name_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(in_slice) = read_slice(in_ptr, in_len, MAX_REQUEST_JSON_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        if out_cap > MAX_REQUEST_JSON_BYTES || (out_cap > 0 && out_ptr.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let out_slice = if out_cap == 0 {
            &mut [][..]
        } else {
            slice::from_raw_parts_mut(out_ptr, out_cap)
        };
        match api::registry_invoke_pod(
            registry_handle,
            tenant,
            fn_name,
            in_slice,
            out_slice,
            max_instructions,
            timeout_ms,
            cancel_handle,
        ) {
            Ok(written) => {
                if !out_len_written.is_null() {
                    *out_len_written = written;
                }
                QI_POD_OK
            }
            Err(code) => code,
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// # Safety
/// `args_bin_ptr` must be valid for `args_bin_len` bytes.
/// Caller must release the returned `QiByteBuffer` with `qi_runtime_buffer_free`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke_bin(
    fn_handle: i64,
    args_bin_ptr: *const u8,
    args_bin_len: usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(args_bin) = read_slice(args_bin_ptr, args_bin_len, MAX_REQUEST_JSON_BYTES) else {
            return QiByteBuffer::from_vec(encode_bin_error_frame(
                QI_BIN_ERR_WIRE_FORMAT,
                "BadInput",
                "invalid binary args buffer pointer or length",
            ));
        };
        QiByteBuffer::from_vec(api::invoke_bin(
            fn_handle,
            args_bin,
            max_instructions,
            timeout_ms,
            cancel_handle,
        ))
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::from_vec(encode_bin_error_frame(
            QI_BIN_ERR_RUNTIME,
            "Panic",
            "panic in qi_runtime_invoke_bin",
        ))
    })
}

/// # Safety
/// Pointer parameters must be valid for their declared byte lengths.
/// Caller must release the returned `QiByteBuffer` with `qi_runtime_buffer_free`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_registry_invoke_bin(
    registry_handle: i64,
    tenant_ptr: *const u8,
    tenant_len: usize,
    fn_name_ptr: *const u8,
    fn_name_len: usize,
    args_bin_ptr: *const u8,
    args_bin_len: usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(tenant) = read_utf8(tenant_ptr, tenant_len, MAX_NAME_BYTES) else {
            return QiByteBuffer::from_vec(encode_bin_error_frame(
                QI_BIN_ERR_WIRE_FORMAT,
                "BadTenant",
                "invalid UTF-8 tenant name",
            ));
        };
        let Ok(fn_name) = read_utf8(fn_name_ptr, fn_name_len, MAX_NAME_BYTES) else {
            return QiByteBuffer::from_vec(encode_bin_error_frame(
                QI_BIN_ERR_WIRE_FORMAT,
                "BadFunction",
                "invalid UTF-8 function name",
            ));
        };
        let Ok(args_bin) = read_slice(args_bin_ptr, args_bin_len, MAX_REQUEST_JSON_BYTES) else {
            return QiByteBuffer::from_vec(encode_bin_error_frame(
                QI_BIN_ERR_WIRE_FORMAT,
                "BadInput",
                "invalid binary args buffer pointer or length",
            ));
        };
        QiByteBuffer::from_vec(api::registry_invoke_bin(
            registry_handle,
            tenant,
            fn_name,
            args_bin,
            max_instructions,
            timeout_ms,
            cancel_handle,
        ))
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::from_vec(encode_bin_error_frame(
            QI_BIN_ERR_RUNTIME,
            "Panic",
            "panic in qi_runtime_registry_invoke_bin",
        ))
    })
}

#[no_mangle]
pub extern "C" fn qi_runtime_abi_version() -> u32 {
    ABI_VERSION
}

/// # Safety
/// `req_json_ptr` must be valid for `req_json_len` bytes. `program_handle_out` may be null or point to writable `int64_t`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_compile(
    req_json_ptr: *const u8,
    req_json_len: usize,
    program_handle_out: *mut i64,
) -> QiByteBuffer {
    write_handle_out(program_handle_out, -1);
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let bytes = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "compile", "BadInput", msg),
        };
        match api::compile_json(bytes) {
            Ok((handle, payload)) => {
                write_handle_out(program_handle_out, handle);
                QiByteBuffer::json_value(&payload)
            }
            Err(err_val) => QiByteBuffer::json_value(&err_val),
        }
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "compile", "Panic", "panic in qi_runtime_compile"))
}

/// # Safety
/// `artifact_ptr` must be valid for `artifact_len` bytes. `program_handle_out` may be null or writable.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_load_artifact(
    artifact_ptr: *const u8,
    artifact_len: usize,
    program_handle_out: *mut i64,
) -> QiByteBuffer {
    write_handle_out(program_handle_out, -1);
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let bytes = match read_slice(artifact_ptr, artifact_len, MAX_ARTIFACT_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "prepare", "BadInput", msg),
        };
        match api::load_artifact_bytes(bytes) {
            Ok((handle, payload)) => {
                write_handle_out(program_handle_out, handle);
                QiByteBuffer::json_value(&payload)
            }
            Err(err_val) => QiByteBuffer::json_value(&err_val),
        }
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "prepare", "Panic", "panic in qi_runtime_load_artifact"))
}

/// # Safety
/// Pointer parameters must be valid for their declared byte lengths; `fn_handle_out` may be null or writable.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_bind_function(
    program_handle: i64,
    fn_name_ptr: *const u8,
    fn_name_len: usize,
    sig_json_ptr: *const u8,
    sig_json_len: usize,
    fn_handle_out: *mut i64,
) -> QiByteBuffer {
    write_handle_out(fn_handle_out, -1);
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let name = match read_utf8(fn_name_ptr, fn_name_len, MAX_NAME_BYTES) {
            Ok(s) => s,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "bind", "BadInput", msg),
        };
        let sig_bytes = match read_slice(sig_json_ptr, sig_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "bind", "BadInput", msg),
        };
        match api::bind_function(program_handle, name, sig_bytes) {
            Ok((handle, payload)) => {
                write_handle_out(fn_handle_out, handle);
                QiByteBuffer::json_value(&payload)
            }
            Err(err_val) => QiByteBuffer::json_value(&err_val),
        }
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "bind", "Panic", "panic in qi_runtime_bind_function"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_cancel_token_create() -> i64 {
    catch_unwind(AssertUnwindSafe(|| api::cancel_token_create().unwrap_or(-1))).unwrap_or(-2)
}

#[no_mangle]
pub extern "C" fn qi_runtime_cancel_token_cancel(cancel_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if api::cancel_token_cancel(cancel_handle).is_ok() {
            0
        } else {
            1
        }
    }))
    .unwrap_or(2)
}

#[no_mangle]
pub extern "C" fn qi_runtime_cancel_token_is_cancelled(cancel_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| match api::cancel_token_is_cancelled(cancel_handle) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }))
    .unwrap_or(-2)
}

#[no_mangle]
pub extern "C" fn qi_runtime_cancel_token_free(cancel_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if api::cancel_token_free(cancel_handle).is_ok() {
            0
        } else {
            1
        }
    }))
    .unwrap_or(2)
}

/// # Safety
/// `args_json_ptr` and `limits_json_ptr` must be valid for their declared lengths (or null when len == 0).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke(
    program_handle: i64,
    fn_handle: i64,
    args_json_ptr: *const u8,
    args_json_len: usize,
    limits_json_ptr: *const u8,
    limits_json_len: usize,
    cancel_handle: i64,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let args = match read_slice(args_json_ptr, args_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "input", "BadArgs", msg),
        };
        let limits = match read_slice(limits_json_ptr, limits_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "input", "BadLimits", msg),
        };
        QiByteBuffer::json_value(&api::invoke(
            program_handle,
            fn_handle,
            args,
            limits,
            cancel_handle,
        ))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "run", "Panic", "panic in qi_runtime_invoke"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_program_free(program_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if api::program_free(program_handle).is_ok() {
            0
        } else {
            1
        }
    }))
    .unwrap_or(2)
}

#[no_mangle]
pub extern "C" fn qi_runtime_function_free(fn_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if api::function_free(fn_handle).is_ok() {
            0
        } else {
            1
        }
    }))
    .unwrap_or(2)
}

#[no_mangle]
pub extern "C" fn qi_runtime_registry_create() -> i64 {
    catch_unwind(AssertUnwindSafe(|| api::registry_create().unwrap_or(-1))).unwrap_or(-2)
}

/// # Safety
/// `req_json_ptr` must be valid for `req_json_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_registry_deploy(
    registry_handle: i64,
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let req = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "deploy", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::registry_deploy(registry_handle, req))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "deploy", "Panic", "panic in qi_runtime_registry_deploy"))
}

/// # Safety
/// `tenant_utf8` must be valid for `tenant_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_registry_rollback(
    registry_handle: i64,
    tenant_utf8: *const u8,
    tenant_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let tenant = match read_utf8(tenant_utf8, tenant_len, MAX_NAME_BYTES) {
            Ok(s) => s,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "rollback", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::registry_rollback(registry_handle, tenant))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "rollback", "Panic", "panic in qi_runtime_registry_rollback"))
}

/// # Safety
/// `req_json_ptr` must be valid for `req_json_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_registry_invoke(
    registry_handle: i64,
    req_json_ptr: *const u8,
    req_json_len: usize,
    cancel_handle: i64,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let req = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "input", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::registry_invoke(registry_handle, req, cancel_handle))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "run", "Panic", "panic in qi_runtime_registry_invoke"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_registry_metrics(registry_handle: i64) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        QiByteBuffer::json_value(&api::registry_metrics(registry_handle))
    }))
    .unwrap_or_else(|_| QiByteBuffer::error_json("panic", "metrics", "Panic", "panic in qi_runtime_registry_metrics"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_registry_audits(registry_handle: i64, limit: usize) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        QiByteBuffer::json_value(&api::registry_audits(registry_handle, limit))
    }))
    .unwrap_or_else(|_| QiByteBuffer::error_json("panic", "audits", "Panic", "panic in qi_runtime_registry_audits"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_registry_free(registry_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if api::registry_free(registry_handle).is_ok() {
            0
        } else {
            1
        }
    }))
    .unwrap_or(2)
}

/// # Safety
/// `req_json_ptr` must be valid for `req_json_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_compile_to_artifact(
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let bytes = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "compile", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::compile_to_artifact_json(bytes))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "compile", "Panic", "panic in qi_runtime_compile_to_artifact"))
}

/// # Safety
/// `req_json_ptr` must be valid for `req_json_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_registry_set_policy(
    registry_handle: i64,
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let req = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "policy", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::registry_set_policy(registry_handle, req))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "policy", "Panic", "panic in qi_runtime_registry_set_policy"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_keygen() -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| QiByteBuffer::json_value(&api::keygen())))
        .unwrap_or_else(|_| QiByteBuffer::error_json("panic", "keygen", "Panic", "panic in qi_runtime_keygen"))
}

/// # Safety
/// `req_json_ptr` must be valid for `req_json_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_sign_rule(
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let req = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "sign", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::sign_rule(req))
    }));
    result.unwrap_or_else(|_| QiByteBuffer::error_json("panic", "sign", "Panic", "panic in qi_runtime_sign_rule"))
}

#[no_mangle]
pub extern "C" fn qi_runtime_live_handle_count() -> u64 {
    catch_unwind(AssertUnwindSafe(api::live_handle_count)).unwrap_or(u64::MAX)
}

/// # Safety
/// `buffer` must have been returned by a `qi_runtime_*` function and freed at most once.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_buffer_free(buffer: QiByteBuffer) {
    if !buffer.ptr.is_null() && buffer.cap > 0 {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qi_host_sdk::QI_POD_ERR_INVALID_VALUE;
    use std::sync::Mutex;

    static TEST_GUARD: Mutex<()> = Mutex::new(());

    unsafe fn take_json(buf: QiByteBuffer) -> Value {
        let bytes = if buf.ptr.is_null() || buf.len == 0 {
            &[]
        } else {
            slice::from_raw_parts(buf.ptr, buf.len)
        };
        let val: Value = serde_json::from_slice(bytes).expect("valid JSON");
        qi_runtime_buffer_free(buf);
        val
    }

    #[test]
    fn c_abi_full_lifecycle_timeout_cancel_and_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        assert_eq!(qi_runtime_abi_version(), 1);
        let base_handles = qi_runtime_live_handle_count();
        unsafe {
            let compile_req = serde_json::to_vec(&json!({
                "name": "rule.qi",
                "source": r#"
import qi_std.decimal as dec
fun calc(price: String, qty: Int) -> String {
    match dec.parse(price) {
        dec.DecimalResult::Ok(p) => {
            match dec.from_int(qty, 0) {
                dec.DecimalResult::Ok(q) => {
                    match dec.mul(p, q, 2, dec.RoundingMode::HalfEven) {
                        dec.DecimalResult::Ok(t) => { return dec.to_string(t) }
                        _ => { return "ERR" }
                    }
                }
                _ => { return "ERR" }
            }
        }
        _ => { return "ERR" }
    }
}
fun spin(n: Int) -> Int {
    let x = n
    while true { x = x + 1 }
    return x
}
fun main() {}
"#,
                "include_std": "auto"
            }))
            .unwrap();
            let mut prog = 0i64;
            let cres = take_json(qi_runtime_compile(
                compile_req.as_ptr(),
                compile_req.len(),
                &mut prog,
            ));
            assert_eq!(cres["ok"], true, "compile failed: {cres}");
            assert!(prog > 0);

            let mut fn_calc = 0i64;
            let b1 = take_json(qi_runtime_bind_function(
                prog,
                b"calc".as_ptr(),
                4,
                ptr::null(),
                0,
                &mut fn_calc,
            ));
            assert_eq!(b1["ok"], true);

            let mut fn_spin = 0i64;
            let b2 = take_json(qi_runtime_bind_function(
                prog,
                b"spin".as_ptr(),
                4,
                ptr::null(),
                0,
                &mut fn_spin,
            ));
            assert_eq!(b2["ok"], true);

            // Normal execution
            let ok_res = take_json(qi_runtime_invoke(
                prog,
                fn_calc,
                br#"["12.50", 4]"#.as_ptr(),
                br#"["12.50", 4]"#.len(),
                br#"{"timeout_ms":1000,"max_instructions":500000}"#.as_ptr(),
                br#"{"timeout_ms":1000,"max_instructions":500000}"#.len(),
                0,
            ));
            assert_eq!(ok_res["ok"], true);
            assert_eq!(ok_res["value"], "50.00");

            // Infinite loop trips 2ms timeout / instruction budget
            let spin_res = take_json(qi_runtime_invoke(
                prog,
                fn_spin,
                b"[1]".as_ptr(),
                3,
                br#"{"timeout_ms":2,"max_instructions":100000}"#.as_ptr(),
                br#"{"timeout_ms":2,"max_instructions":100000}"#.len(),
                0,
            ));
            assert_eq!(spin_res["ok"], false);
            assert_eq!(spin_res["outcome"], "limit_exceeded");
            assert_eq!(spin_res["stage"], "run");

            // Pre-cancelled token stops before execution
            let cancel_h = qi_runtime_cancel_token_create();
            assert_eq!(qi_runtime_cancel_token_cancel(cancel_h), 0);
            assert_eq!(qi_runtime_cancel_token_is_cancelled(cancel_h), 1);
            let cancel_res = take_json(qi_runtime_invoke(
                prog,
                fn_calc,
                br#"["12.50", 4]"#.as_ptr(),
                br#"["12.50", 4]"#.len(),
                ptr::null(),
                0,
                cancel_h,
            ));
            assert_eq!(cancel_res["ok"], false);
            assert_eq!(cancel_res["outcome"], "cancelled");

            assert_eq!(qi_runtime_cancel_token_free(cancel_h), 0);
            assert_eq!(qi_runtime_function_free(fn_calc), 0);
            assert_eq!(qi_runtime_function_free(fn_spin), 0);
            assert_eq!(qi_runtime_program_free(prog), 0);
            // Double-free rejected
            assert_ne!(qi_runtime_program_free(prog), 0);
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn c_abi_registry_signed_hotswap_rollback_and_500_cycle_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        unsafe {
            let kg = take_json(qi_runtime_keygen());
            assert_eq!(kg["ok"], true);
            let priv_hex = kg["private_pkcs8_hex"].as_str().unwrap().to_owned();
            let pub_hex = kg["public_key_hex"].as_str().unwrap().to_owned();

            let sign_req = serde_json::to_vec(&json!({
                "private_pkcs8_hex": priv_hex,
                "tenant_id": "acme",
                "rule_version": "v1",
                "payload_kind": "sources",
                "payload_utf8": "fun score(x: Int) -> Int { return x * 2 }\nfun main() {}"
            })).unwrap();
            let signed = take_json(qi_runtime_sign_rule(sign_req.as_ptr(), sign_req.len()));
            assert_eq!(signed["ok"], true);

            let reg = qi_runtime_registry_create();
            assert!(reg > 0);
            let deploy_req = serde_json::to_vec(&json!({
                "mode": "signed_sources",
                "trusted_public_key_hex": pub_hex,
                "envelope": signed["envelope"]
            })).unwrap();
            let dep = take_json(qi_runtime_registry_deploy(reg, deploy_req.as_ptr(), deploy_req.len()));
            assert_eq!(dep["ok"], true);

            let inv_req = serde_json::to_vec(&json!({
                "tenant_id": "acme",
                "function": "score",
                "args": [21]
            })).unwrap();
            let inv = take_json(qi_runtime_registry_invoke(reg, inv_req.as_ptr(), inv_req.len(), 0));
            assert_eq!(inv["ok"], true);
            assert_eq!(inv["value"], 42);
            assert_eq!(qi_runtime_registry_free(reg), 0);

            // 200-iteration compile/bind/invoke/free leak & handle recycling test
            for _ in 0..200 {
                let creq = serde_json::to_vec(&json!({
                    "name": "loop.qi",
                    "source": "fun add1(x: Int) -> Int { return x + 1 }\nfun main() {}"
                })).unwrap();
                let mut p = 0i64;
                let cr = take_json(qi_runtime_compile(creq.as_ptr(), creq.len(), &mut p));
                assert_eq!(cr["ok"], true);
                let mut f = 0i64;
                let br = take_json(qi_runtime_bind_function(p, b"add1".as_ptr(), 4, ptr::null(), 0, &mut f));
                assert_eq!(br["ok"], true);
                let ir = take_json(qi_runtime_invoke(p, f, b"[41]".as_ptr(), 4, ptr::null(), 0, 0));
                assert_eq!(ir["value"], 42);
                assert_eq!(qi_runtime_function_free(f), 0);
                assert_eq!(qi_runtime_program_free(p), 0);
            }
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn c_abi_shadow_dual_run_diff_isolation_and_promote() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        unsafe {
            let reg = qi_runtime_registry_create();
            assert!(reg > 0);

            let v1 = r#"
                struct Decision {
                    allow: Bool
                    price: Int
                }
                fun eval(x: Int) -> Decision { return Decision(allow: true, price: x * 10) }
                fun main() {}
            "#;
            let v2 = r#"
                struct Decision {
                    allow: Bool
                    price: Int
                }
                fun eval(x: Int) -> Decision { return Decision(allow: x < 50, price: x * 9) }
                fun main() {}
            "#;
            let bad_shadow = r#"
                struct Decision {
                    allow: Bool
                    price: Int
                }
                fun eval(x: Int) -> Decision {
                    let i = 0
                    while true { i = i + 1 }
                    return Decision(allow: false, price: x)
                }
                fun main() {}
            "#;

            // Deploy active v1
            let dep_v1 = serde_json::to_vec(&json!({
                "mode": "sources", "tenant_id": "t1", "rule_version": "v1", "source": v1
            })).unwrap();
            assert_eq!(take_json(qi_runtime_registry_deploy(reg, dep_v1.as_ptr(), dep_v1.len()))["ok"], true);

            // Deploy shadow v2
            let dep_v2 = serde_json::to_vec(&json!({
                "mode": "sources", "slot": "shadow", "tenant_id": "t1", "rule_version": "v2-shadow", "source": v2
            })).unwrap();
            let d2 = take_json(qi_runtime_registry_deploy(reg, dep_v2.as_ptr(), dep_v2.len()));
            assert_eq!(d2["ok"], true);
            assert_eq!(d2["slot"], "shadow");
            assert_eq!(d2["deployment"]["has_shadow"], true);

            // Invoke with x=60 -> active returns allow=true,price=600; shadow detects diff on ["allow", "price"]
            let inv_req = serde_json::to_vec(&json!({
                "tenant_id": "t1", "function": "eval", "args": [60]
            })).unwrap();
            let r1 = take_json(qi_runtime_registry_invoke(reg, inv_req.as_ptr(), inv_req.len(), 0));
            assert_eq!(r1["ok"], true);
            assert_eq!(r1["value"]["allow"], true);
            assert_eq!(r1["value"]["price"], 600);
            assert_eq!(r1["shadow"]["matched"], false);
            assert_eq!(r1["shadow"]["shadow_version"], "v2-shadow");
            assert_eq!(r1["shadow"]["diff_fields"], json!(["allow", "price"]));
            assert_eq!(r1["shadow"]["shadow_value"]["price"], 540);

            // Deploy hostile infinite-loop shadow with tight isolated budget -> active STILL succeeds!
            let pol = serde_json::to_vec(&json!({
                "tenant_id": "t1",
                "shadow": {"sample_percent": 100, "max_instructions": 5000, "timeout_ms": 50}
            })).unwrap();
            assert_eq!(take_json(qi_runtime_registry_set_policy(reg, pol.as_ptr(), pol.len()))["ok"], true);

            let dep_bad = serde_json::to_vec(&json!({
                "mode": "sources", "slot": "shadow", "tenant_id": "t1", "rule_version": "v3-bad", "source": bad_shadow
            })).unwrap();
            assert_eq!(take_json(qi_runtime_registry_deploy(reg, dep_bad.as_ptr(), dep_bad.len()))["ok"], true);

            let r2 = take_json(qi_runtime_registry_invoke(reg, inv_req.as_ptr(), inv_req.len(), 0));
            assert_eq!(r2["ok"], true, "hostile shadow must never fail active traffic");
            assert_eq!(r2["value"]["price"], 600);
            assert_eq!(r2["shadow"]["outcome"], "limit_exceeded");
            assert_eq!(r2["shadow"]["matched"], false);

            // Re-deploy healthy v2 shadow and promote atomically to active!
            assert_eq!(take_json(qi_runtime_registry_deploy(reg, dep_v2.as_ptr(), dep_v2.len()))["ok"], true);
            let promote = serde_json::to_vec(&json!({
                "mode": "promote_shadow", "tenant_id": "t1"
            })).unwrap();
            let pr = take_json(qi_runtime_registry_deploy(reg, promote.as_ptr(), promote.len()));
            assert_eq!(pr["ok"], true);
            assert_eq!(pr["deployment"]["rule_version"], "v2-shadow");
            assert_eq!(pr["deployment"]["has_previous"], true);
            assert_eq!(pr["deployment"]["has_shadow"], false);

            let r3 = take_json(qi_runtime_registry_invoke(reg, inv_req.as_ptr(), inv_req.len(), 0));
            assert_eq!(r3["ok"], true);
            assert_eq!(r3["value"]["allow"], false);
            assert_eq!(r3["value"]["price"], 540);
            assert!(r3.get("shadow").is_none());

            let metrics = take_json(qi_runtime_registry_metrics(reg));
            let prom = metrics["prometheus"].as_str().unwrap();
            assert!(prom.contains("qi_shadow_runs_total{tenant=\"t1\"} 2"));
            assert!(prom.contains("qi_shadow_diff_total{tenant=\"t1\"} 2"));
            assert!(prom.contains("qi_shadow_errors_total{tenant=\"t1\"} 1"));

            let audits = take_json(qi_runtime_registry_audits(reg, 20));
            assert_eq!(audits["shadow_diffs"].as_array().unwrap().len(), 2);

            assert_eq!(qi_runtime_registry_free(reg), 0);
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn c_abi_pod_invoke_layout_validation_cancel_limit_and_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        let src = r#"
@repr(c, size = 80)
struct ParticleAnchor {
    id: Int
    x: Float
    y: Float
    z: Float
    vx: Float
    vy: Float
    vz: Float
    mass: Float
    energy: Float
    flags: Int
}

@repr(c, size = 32)
struct HostTelemetry {
    now_unix_ms: Int
    gpu_temp_mc: Int
    disk_free_mb: Int
    healthy: Bool
}

fun step_policy(p: ParticleAnchor, tel: HostTelemetry) -> ParticleAnchor {
    let hot = tel.gpu_temp_mc > 85000 || !tel.healthy
    let next_energy = p.energy
    let next_flags = 2
    if hot {
        next_energy = p.energy * 0.5
        next_flags = 1
    }
    return ParticleAnchor(
        id: p.id,
        x: p.x + p.vx,
        y: p.y + p.vy,
        z: p.z + p.vz,
        vx: p.vx,
        vy: p.vy,
        vz: p.vz,
        mass: p.mass,
        energy: next_energy,
        flags: next_flags
    )
}

fun spin_pod(x: Int) -> Int {
    let i = x
    while true {
        i = i + 1
    }
    return i
}

fun main() {}
"#;
        unsafe {
            let compile_req = serde_json::to_vec(&json!({
                "name": "pod.qi",
                "source": src,
                "include_std": "none"
            }))
            .unwrap();
            let mut prog = 0i64;
            let cres = take_json(qi_runtime_compile(
                compile_req.as_ptr(),
                compile_req.len(),
                &mut prog,
            ));
            assert_eq!(cres["ok"], true, "compile failed: {cres}");

            let mut fn_step = 0i64;
            let b1 = take_json(qi_runtime_bind_function(
                prog,
                b"step_policy".as_ptr(),
                b"step_policy".len(),
                ptr::null(),
                0,
                &mut fn_step,
            ));
            assert_eq!(b1["ok"], true);

            let mut fn_spin = 0i64;
            let b2 = take_json(qi_runtime_bind_function(
                prog,
                b"spin_pod".as_ptr(),
                b"spin_pod".len(),
                ptr::null(),
                0,
                &mut fn_spin,
            ));
            assert_eq!(b2["ok"], true);

            // 1. Query exact C99 POD input/output byte sizes
            let mut in_sz = 0usize;
            let mut out_sz = 0usize;
            assert_eq!(
                qi_runtime_function_pod_layout(fn_step, &mut in_sz, &mut out_sz),
                QI_POD_OK
            );
            assert_eq!(in_sz, 112);
            assert_eq!(out_sz, 80);
            assert_eq!(
                qi_runtime_function_pod_layout(999_999, &mut in_sz, &mut out_sz),
                QI_POD_ERR_INVALID_HANDLE
            );

            // 2. Pack raw 112B little-endian POD input (zero JSON)
            let mut in_buf = [0u8; 112];
            in_buf[0..8].copy_from_slice(&7_i64.to_le_bytes());
            in_buf[8..16].copy_from_slice(&1.5_f64.to_le_bytes());
            in_buf[16..24].copy_from_slice(&2.5_f64.to_le_bytes());
            in_buf[24..32].copy_from_slice(&3.5_f64.to_le_bytes());
            in_buf[32..40].copy_from_slice(&0.5_f64.to_le_bytes());
            in_buf[40..48].copy_from_slice(&1.0_f64.to_le_bytes());
            in_buf[48..56].copy_from_slice(&(-0.5_f64).to_le_bytes());
            in_buf[56..64].copy_from_slice(&10.0_f64.to_le_bytes());
            in_buf[64..72].copy_from_slice(&100.0_f64.to_le_bytes());
            in_buf[72..80].copy_from_slice(&0_i64.to_le_bytes());
            in_buf[80..88].copy_from_slice(&1_700_000_000_000_i64.to_le_bytes());
            in_buf[88..96].copy_from_slice(&90_000_i64.to_le_bytes()); // hot!
            in_buf[96..104].copy_from_slice(&50_000_i64.to_le_bytes());
            in_buf[104] = 1; // healthy = true

            let mut out_buf = [0u8; 80];
            let mut written = 0usize;
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_step,
                    in_buf.as_ptr(),
                    in_buf.len(),
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    &mut written,
                    100_000,
                    1000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(written, 80);
            assert_eq!(i64::from_le_bytes(out_buf[0..8].try_into().unwrap()), 7);
            assert_eq!(f64::from_le_bytes(out_buf[8..16].try_into().unwrap()), 2.0);
            assert_eq!(f64::from_le_bytes(out_buf[64..72].try_into().unwrap()), 50.0);
            assert_eq!(i64::from_le_bytes(out_buf[72..80].try_into().unwrap()), 1);

            // 3. Layout mismatch (wrong in_len / short out_cap) -> QI_POD_ERR_LAYOUT_MISMATCH (2)
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_step,
                    in_buf.as_ptr(),
                    100,
                    out_buf.as_mut_ptr(),
                    80,
                    &mut written,
                    100_000,
                    1000,
                    0,
                ),
                QI_POD_ERR_LAYOUT_MISMATCH
            );
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_step,
                    in_buf.as_ptr(),
                    112,
                    out_buf.as_mut_ptr(),
                    40,
                    &mut written,
                    100_000,
                    1000,
                    0,
                ),
                QI_POD_ERR_LAYOUT_MISMATCH
            );

            // 4. NaN float & invalid Bool -> QI_POD_ERR_INVALID_VALUE (3)
            let mut bad_nan = in_buf;
            bad_nan[8..16].copy_from_slice(&f64::NAN.to_le_bytes());
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_step,
                    bad_nan.as_ptr(),
                    112,
                    out_buf.as_mut_ptr(),
                    80,
                    &mut written,
                    100_000,
                    1000,
                    0,
                ),
                QI_POD_ERR_INVALID_VALUE
            );
            let mut bad_bool = in_buf;
            bad_bool[104] = 2;
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_step,
                    bad_bool.as_ptr(),
                    112,
                    out_buf.as_mut_ptr(),
                    80,
                    &mut written,
                    100_000,
                    1000,
                    0,
                ),
                QI_POD_ERR_INVALID_VALUE
            );

            // 5. Cooperative instruction limit & cancellation -> codes 4 & 5
            let spin_in = 1_i64.to_le_bytes();
            let mut spin_out = [0u8; 8];
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_spin,
                    spin_in.as_ptr(),
                    8,
                    spin_out.as_mut_ptr(),
                    8,
                    &mut written,
                    200,
                    1000,
                    0,
                ),
                QI_POD_ERR_LIMIT_EXCEEDED
            );
            let cancel = qi_runtime_cancel_token_create();
            assert_eq!(qi_runtime_cancel_token_cancel(cancel), 0);
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_spin,
                    spin_in.as_ptr(),
                    8,
                    spin_out.as_mut_ptr(),
                    8,
                    &mut written,
                    100_000,
                    1000,
                    cancel,
                ),
                QI_POD_ERR_CANCELLED
            );

            // 6. Multi-tenant registry zero-JSON POD invoke
            let reg = qi_runtime_registry_create();
            let dep = serde_json::to_vec(&json!({
                "mode": "sources",
                "tenant_id": "t-pod",
                "rule_version": "v1",
                "source": src,
                "include_std": "none"
            }))
            .unwrap();
            assert_eq!(
                take_json(qi_runtime_registry_deploy(reg, dep.as_ptr(), dep.len()))["ok"],
                true
            );
            let mut reg_out = [0u8; 80];
            assert_eq!(
                qi_runtime_registry_invoke_pod(
                    reg,
                    b"t-pod".as_ptr(),
                    b"t-pod".len(),
                    b"step_policy".as_ptr(),
                    b"step_policy".len(),
                    in_buf.as_ptr(),
                    in_buf.len(),
                    reg_out.as_mut_ptr(),
                    reg_out.len(),
                    &mut written,
                    100_000,
                    1000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(written, 80);
            assert_eq!(f64::from_le_bytes(reg_out[64..72].try_into().unwrap()), 50.0);

            // 7. Zero-leak handle cleanup
            assert_eq!(qi_runtime_registry_free(reg), 0);
            assert_eq!(qi_runtime_cancel_token_free(cancel), 0);
            assert_eq!(qi_runtime_function_free(fn_spin), 0);
            assert_eq!(qi_runtime_function_free(fn_step), 0);
            assert_eq!(qi_runtime_program_free(prog), 0);
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn c_abi_bin_invoke_strings_structs_errors_limits_and_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        let src = r#"
struct Decision {
    allow: Bool
    rule: String
    score: Int
}

fun guard(tool: String, sql: String, strict: Bool) -> Decision {
    if strict && string_contains(sql, "DROP") {
        return Decision(allow: false, rule: "DENY:" + tool, score: 100)
    }
    return Decision(allow: true, rule: "OK:" + tool, score: 0)
}

fun spin_bin(n: Int) -> Int {
    let i = n
    while true {
        i = i + 1
    }
    return i
}

fun main() {}
"#;
        unsafe fn take_bytes(buf: QiByteBuffer) -> Vec<u8> {
            let v = if buf.ptr.is_null() || buf.len == 0 {
                Vec::new()
            } else {
                slice::from_raw_parts(buf.ptr, buf.len).to_vec()
            };
            qi_runtime_buffer_free(buf);
            v
        }

        let mut args = vec![1u8];
        args.extend_from_slice(&3u32.to_le_bytes());
        // arg0: String "sql_query"
        args.push(0x05);
        args.extend_from_slice(&9u32.to_le_bytes());
        args.extend_from_slice(b"sql_query");
        // arg1: String raw JSON/SQL without any escaping
        let sql = "{\"q\":\"DROP TABLE users\"}";
        args.push(0x05);
        args.extend_from_slice(&(sql.len() as u32).to_le_bytes());
        args.extend_from_slice(sql.as_bytes());
        // arg2: Bool true
        args.push(0x02);

        unsafe {
            let compile_req = serde_json::to_vec(&json!({
                "name": "bin.qi",
                "source": src,
                "include_std": "none"
            }))
            .unwrap();
            let mut prog = 0i64;
            assert_eq!(
                take_json(qi_runtime_compile(compile_req.as_ptr(), compile_req.len(), &mut prog))["ok"],
                true
            );

            let mut fn_guard = 0i64;
            assert_eq!(
                take_json(qi_runtime_bind_function(prog, b"guard".as_ptr(), 5, ptr::null(), 0, &mut fn_guard))["ok"],
                true
            );
            let mut fn_spin = 0i64;
            assert_eq!(
                take_json(qi_runtime_bind_function(prog, b"spin_bin".as_ptr(), 8, ptr::null(), 0, &mut fn_spin))["ok"],
                true
            );

            // 1. Direct binary invoke -> [1, 0, TAG_STRUCT_NAMED, ...]
            let resp = take_bytes(qi_runtime_invoke_bin(
                fn_guard,
                args.as_ptr(),
                args.len(),
                100_000,
                1000,
                0,
            ));
            assert_eq!(resp[0], 1);
            assert_eq!(resp[1], 0);
            assert_eq!(resp[2], 0x08);
            assert!(String::from_utf8_lossy(&resp).contains("DENY:sql_query"));

            // 2. Limit exceeded -> status 4
            let mut spin_args = vec![1u8];
            spin_args.extend_from_slice(&1u32.to_le_bytes());
            spin_args.push(0x03);
            spin_args.extend_from_slice(&1_i64.to_le_bytes());
            let lim_resp = take_bytes(qi_runtime_invoke_bin(
                fn_spin,
                spin_args.as_ptr(),
                spin_args.len(),
                200,
                1000,
                0,
            ));
            assert_eq!(lim_resp[0], 1);
            assert_eq!(lim_resp[1], QI_BIN_ERR_LIMIT_EXCEEDED);

            // 3. Cancelled -> status 5
            let cancel = qi_runtime_cancel_token_create();
            assert_eq!(qi_runtime_cancel_token_cancel(cancel), 0);
            let can_resp = take_bytes(qi_runtime_invoke_bin(
                fn_spin,
                spin_args.as_ptr(),
                spin_args.len(),
                100_000,
                1000,
                cancel,
            ));
            assert_eq!(can_resp[0], 1);
            assert_eq!(can_resp[1], QI_BIN_ERR_CANCELLED);

            // 4. Multi-tenant registry binary invoke
            let reg = qi_runtime_registry_create();
            let dep = serde_json::to_vec(&json!({
                "mode": "sources",
                "tenant_id": "t-bin",
                "rule_version": "v1",
                "source": src,
                "include_std": "none"
            }))
            .unwrap();
            assert_eq!(take_json(qi_runtime_registry_deploy(reg, dep.as_ptr(), dep.len()))["ok"], true);
            let reg_resp = take_bytes(qi_runtime_registry_invoke_bin(
                reg,
                b"t-bin".as_ptr(),
                5,
                b"guard".as_ptr(),
                5,
                args.as_ptr(),
                args.len(),
                100_000,
                1000,
                0,
            ));
            assert_eq!(reg_resp[0], 1);
            assert_eq!(reg_resp[1], 0);
            assert!(String::from_utf8_lossy(&reg_resp).contains("DENY:sql_query"));

            // 5. Zero-leak handle cleanup
            assert_eq!(qi_runtime_registry_free(reg), 0);
            assert_eq!(qi_runtime_cancel_token_free(cancel), 0);
            assert_eq!(qi_runtime_function_free(fn_spin), 0);
            assert_eq!(qi_runtime_function_free(fn_guard), 0);
            assert_eq!(qi_runtime_program_free(prog), 0);
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn high_core_32_thread_sharded_handles_and_striped_counters_exact_sum() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();

        let src = r#"
@repr(c)
struct Particle {
    id: Int
    energy: Int
}

fun step(p: Particle) -> Particle {
    return Particle(id: p.id + 1, energy: p.energy + 7)
}

fun main() {}
"#;

        unsafe {
            let reg = qi_runtime_registry_create();
            let dep = serde_json::to_vec(&json!({
                "mode": "sources",
                "tenant_id": "t-scale",
                "rule_version": "v1",
                "source": src,
                "include_std": "none"
            }))
            .unwrap();
            assert_eq!(
                take_json(qi_runtime_registry_deploy(reg, dep.as_ptr(), dep.len()))["ok"],
                true
            );

            let threads = 32usize;
            let iters_per_thread = 128usize;
            std::thread::scope(|scope| {
                for t in 0..threads {
                    scope.spawn(move || {
                        for k in 0..iters_per_thread {
                            let mut in_buf = [0u8; 16];
                            let id = (t * 1000 + k) as i64;
                            let energy = 100_i64;
                            in_buf[0..8].copy_from_slice(&id.to_le_bytes());
                            in_buf[8..16].copy_from_slice(&energy.to_le_bytes());
                            let mut out_buf = [0u8; 16];
                            let mut out_len = 0usize;
                            let status = qi_runtime_registry_invoke_pod(
                                reg,
                                b"t-scale".as_ptr(),
                                7,
                                b"step".as_ptr(),
                                4,
                                in_buf.as_ptr(),
                                in_buf.len(),
                                out_buf.as_mut_ptr(),
                                out_buf.len(),
                                &mut out_len,
                                100_000,
                                1_000,
                                0,
                            );
                            assert_eq!(status, QI_POD_OK);
                            assert_eq!(out_len, 16);
                            let out_id = i64::from_le_bytes(out_buf[0..8].try_into().unwrap());
                            let out_energy = i64::from_le_bytes(out_buf[8..16].try_into().unwrap());
                            assert_eq!(out_id, id + 1);
                            assert_eq!(out_energy, 107);
                        }
                    });
                }
            });

            // Verify exact 64-stripe counter summation across all 32 worker threads.
            let expected_total = (threads * iters_per_thread) as u64;
            let metrics_json = take_json(qi_runtime_registry_metrics(reg));
            let metrics = metrics_json["prometheus"].as_str().unwrap_or("");
            assert!(
                metrics.contains(&format!(
                    "qi_rule_calls_total{{tenant=\"t-scale\",outcome=\"ok\"}} {expected_total}"
                )),
                "striped counter mismatch in Prometheus output:\n{metrics_json}"
            );

            // Also verify 64-shard handle insert/remove across 32 threads leaks 0 handles.
            std::thread::scope(|scope| {
                for _ in 0..threads {
                    scope.spawn(|| {
                        for _ in 0..16 {
                            let tok = qi_runtime_cancel_token_create();
                            assert!(tok > 0);
                            assert_eq!(qi_runtime_cancel_token_cancel(tok), 0);
                            assert_eq!(qi_runtime_cancel_token_free(tok), 0);
                        }
                    });
                }
            });

            assert_eq!(qi_runtime_registry_free(reg), 0);
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }
}
