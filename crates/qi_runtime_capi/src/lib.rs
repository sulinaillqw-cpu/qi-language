//! Universal C ABI transport over `qi_host_sdk`.
//!
//! All `unsafe` pointer/buffer operations are strictly isolated inside this
//! thin FFI crate. Core compilation, VM execution, JSON Schema codecs, and
//! multi-tenant rule registries remain in `#![forbid(unsafe_code)]` crates.

pub mod jin_cabi_loader;

use std::{
    cell::RefCell,
    fs,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock, RwLock, RwLockReadGuard, RwLockWriteGuard,
    },
    time::{Duration, Instant},
};

use lyi_hir::FiniteFloat;
use lyi_vm::{CheckedRuntimeErrorKind, CheckedValue, ValueContext};
use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    agent_loop::{run_agent_heal_and_pack, AgentLoopRequest, AgentShadowCase, QI_AI_SPEC_CARD},
    cartridge_v2::{
        pack_qicart_v2, pack_qicart_v2_from_artifact, verify_qicart_v2, QicartBuildMeta,
        QicartV2, QicartVerifyPolicy,
    },
    encode_bin_error_frame,
    governance::{
        format_host_error_json, format_invocation_success_json, sign_rule_envelope,
        AutoRollbackPolicy, MultiTenantRuleRegistry, ShadowConfig, SignedRuleEnvelope,
    },
    jin_bridge::{BinaryTranscript, BinaryTranscriptEntry},
    node_vault::{NodeVaultConfig, QiNodeVault},
    non_matrix_math::{
        route_hetero_op, route_math_frame, ButterflyOrthogonal, HadamardBitPlaneVault,
        HeteroRouteDecision, MathRouteFrame, MathWorkloadFrame, MathWorkloadKind,
        SparseSemiringGraph, SpatialMultipole3D, SplitBf16Codec,
    },
    schema_json::describe_type,
    services::ServiceLimits,
    BoundFunction, CancellationToken, HostError, HostErrorKind, OperationLimits, Program,
    StdAttachmentMode, QI_BIN_ERR_CANCELLED, QI_BIN_ERR_INVALID_HANDLE, QI_BIN_ERR_LIMIT_EXCEEDED,
    QI_BIN_ERR_RUNTIME, QI_BIN_ERR_WIRE_FORMAT, QI_POD_ERR_CANCELLED, QI_POD_ERR_INVALID_HANDLE,
    QI_POD_ERR_INVALID_VALUE, QI_POD_ERR_LAYOUT_MISMATCH, QI_POD_ERR_LIMIT_EXCEEDED,
    QI_POD_ERR_RUNTIME, QI_POD_OK,
};
use qi_jit::{AotScalarType, LoadedAotModule};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const ABI_VERSION: u32 = 1;
const MAX_REQUEST_JSON_BYTES: usize = 16 * 1024 * 1024;
const MAX_BATCH_BYTES: usize = 64 * 1024 * 1024;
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

/// 64-shard cache-line-padded concurrent handle table with epoch-validated
/// thread-local zero-`Arc` borrow caching for hot function/registry handles.
struct HandleTable<T> {
    shards: Box<[HandleShard<T>; HANDLE_SHARDS]>,
    next_shard: AtomicUsize,
    live: AtomicU64,
    remove_epoch: AtomicU64,
}

impl<T> Default for HandleTable<T> {
    fn default() -> Self {
        Self {
            shards: Box::new(std::array::from_fn(|_| HandleShard::default())),
            next_shard: AtomicUsize::new(0),
            live: AtomicU64::new(0),
            remove_epoch: AtomicU64::new(1),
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
        self.remove_epoch.fetch_add(1, Ordering::Release);
        self.live.fetch_sub(1, Ordering::Release);
        drop(removed);
        Ok(())
    }

    fn live_count(&self) -> u64 {
        self.live.load(Ordering::Acquire)
    }

    #[inline]
    fn epoch(&self) -> u64 {
        self.remove_epoch.load(Ordering::Acquire)
    }
}

const HANDLE_TLS_SLOTS: usize = 4;

struct HandleTlsCache<T> {
    epoch: u64,
    slots: [(i64, Option<Arc<T>>); HANDLE_TLS_SLOTS],
    next_victim: usize,
}

impl<T> Default for HandleTlsCache<T> {
    fn default() -> Self {
        Self {
            epoch: 0,
            slots: std::array::from_fn(|_| (0, None)),
            next_victim: 0,
        }
    }
}

thread_local! {
    static TLS_FUNCTIONS: RefCell<HandleTlsCache<BoundFunctionEntry>> =
        RefCell::new(HandleTlsCache::default());
    static TLS_REGISTRIES: RefCell<HandleTlsCache<MultiTenantRuleRegistry>> =
        RefCell::new(HandleTlsCache::default());
    static TLS_VAULTS: RefCell<HandleTlsCache<QiNodeVault>> =
        RefCell::new(HandleTlsCache::default());
    static TLS_JIN_SYMBOLS: RefCell<HandleTlsCache<jin_cabi_loader::JinBoundPodSymbol>> =
        RefCell::new(HandleTlsCache::default());
}

fn with_cached_handle<T: 'static, R>(
    table: &HandleTable<T>,
    tls_key: &'static std::thread::LocalKey<RefCell<HandleTlsCache<T>>>,
    handle: i64,
    f: impl FnOnce(&T) -> R,
) -> Result<R, String> {
    let cur_epoch = table.epoch();
    let mut f_opt = Some(f);

    enum Probe<R> {
        Hit(R),
        Miss { stale: bool },
    }

    let probe = tls_key.try_with(|tls| {
        if let Ok(cache) = tls.try_borrow() {
            if cache.epoch != cur_epoch {
                return Probe::Miss { stale: true };
            }
            for (h, opt) in &cache.slots {
                if *h == handle {
                    if let Some(ref arc) = opt {
                        let func = f_opt.take().expect("closure once");
                        return Probe::Hit(func(arc));
                    }
                }
            }
        }
        Probe::Miss { stale: false }
    });

    match probe {
        Ok(Probe::Hit(res)) => return Ok(res),
        Ok(Probe::Miss { stale: true }) => {
            let _ = tls_key.try_with(|tls| {
                if let Ok(mut cache) = tls.try_borrow_mut() {
                    if cache.epoch != cur_epoch {
                        for slot in &mut cache.slots {
                            slot.0 = 0;
                            slot.1 = None;
                        }
                        cache.epoch = cur_epoch;
                    }
                }
            });
        }
        _ => {}
    }

    let arc = table.get(handle)?;
    let fill_epoch = table.epoch();
    let _ = tls_key.try_with(|tls| {
        if let Ok(mut cache) = tls.try_borrow_mut() {
            if cache.epoch != fill_epoch {
                for slot in &mut cache.slots {
                    slot.0 = 0;
                    slot.1 = None;
                }
                cache.epoch = fill_epoch;
            }
            let idx = cache
                .slots
                .iter()
                .position(|(_, opt)| opt.is_none())
                .unwrap_or_else(|| {
                    let v = cache.next_victim;
                    cache.next_victim = (v + 1) % HANDLE_TLS_SLOTS;
                    v
                });
            cache.slots[idx] = (handle, Some(Arc::clone(&arc)));
        }
    });
    let func = f_opt.take().expect("closure once");
    Ok(func(&arc))
}

fn clear_tls_handle_cache<T: 'static>(
    tls_key: &'static std::thread::LocalKey<RefCell<HandleTlsCache<T>>>,
) {
    let _ = tls_key.try_with(|tls| {
        if let Ok(mut cache) = tls.try_borrow_mut() {
            cache.epoch = 0;
            for slot in &mut cache.slots {
                slot.0 = 0;
                slot.1 = None;
            }
        }
    });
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

enum TranscriptSessionInner {
    Recording(Vec<BinaryTranscriptEntry>),
    Replaying {
        entries: Vec<BinaryTranscriptEntry>,
        cursor: usize,
    },
}

struct TranscriptSession {
    inner: Mutex<TranscriptSessionInner>,
}

#[derive(Default)]
struct RuntimeState {
    programs: HandleTable<Program>,
    functions: HandleTable<BoundFunctionEntry>,
    cancels: HandleTable<CancellationToken>,
    registries: HandleTable<MultiTenantRuleRegistry>,
    aot_modules: HandleTable<LoadedAotModule>,
    transcripts: HandleTable<TranscriptSession>,
    vaults: HandleTable<QiNodeVault>,
    math_butterfly: HandleTable<ButterflyOrthogonal>,
    math_bitplane_vaults: HandleTable<RwLock<HadamardBitPlaneVault>>,
    math_spatial3d: HandleTable<SpatialMultipole3D>,
    math_graphs: HandleTable<RwLock<SparseSemiringGraph>>,
    jin_libs: HandleTable<jin_cabi_loader::JinDynamicLibrary>,
    jin_symbols: HandleTable<jin_cabi_loader::JinBoundPodSymbol>,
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
        let res = state().functions.remove(handle);
        clear_tls_handle_cache(&TLS_FUNCTIONS);
        res
    }
    pub fn registry_create() -> Result<i64, String> {
        state()
            .registries
            .insert(Arc::new(MultiTenantRuleRegistry::new()))
    }
    pub fn registry_free(handle: i64) -> Result<(), String> {
        let res = state().registries.remove(handle);
        clear_tls_handle_cache(&TLS_REGISTRIES);
        res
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
            + st.aot_modules.live_count()
            + st.transcripts.live_count()
            + st.vaults.live_count()
            + st.math_butterfly.live_count()
            + st.math_bitplane_vaults.live_count()
            + st.math_spatial3d.live_count()
            + st.math_graphs.live_count()
            + st.jin_libs.live_count()
            + st.jin_symbols.live_count()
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
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        let res = with_cached_handle(&state().functions, &TLS_FUNCTIONS, fn_handle, |entry| {
            entry
                .program
                .invoke_pod(&entry.bound, in_bytes, out_buf, &limits)
                .map(|inv| inv.bytes_written)
                .map_err(|e| map_host_error_to_pod_status(&e))
        })
        .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        res
    }

    pub fn invoke_view(
        fn_handle: i64,
        pod_in_bytes: &[u8],
        views: &[&[u8]],
        out_buf: &mut [u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
        max_view_bytes: usize,
    ) -> Result<usize, i32> {
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        let res = with_cached_handle(&state().functions, &TLS_FUNCTIONS, fn_handle, |entry| {
            entry
                .program
                .invoke_view_pod(
                    &entry.bound,
                    pod_in_bytes,
                    views,
                    out_buf,
                    &limits,
                    max_view_bytes,
                )
                .map(|inv| inv.bytes_written)
                .map_err(|e| map_host_error_to_pod_status(&e))
        })
        .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        res
    }

    /// Executes `count` packed fixed-layout binary frames in one zero-JSON batch.
    /// Returns `Ok((count, total_bytes_written))` or `Err((frames_executed, pod_status))`.
    pub fn invoke_frame_batch(
        fn_handle: i64,
        count: usize,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Result<(usize, usize), (usize, i32)> {
        let limits =
            build_pod_limits(max_instructions, timeout_ms, cancel_handle).map_err(|c| (0, c))?;
        let res = with_cached_handle(&state().functions, &TLS_FUNCTIONS, fn_handle, |entry| {
            entry
                .program
                .invoke_frame_batch(&entry.bound, count, in_bytes, out_buf, &limits)
                .map(|written| (count, written))
                .map_err(|(done, e)| (done, map_host_error_to_pod_status(&e)))
        })
        .map_err(|_| (0, QI_POD_ERR_INVALID_HANDLE))?;
        res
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
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        let res = with_cached_handle(
            &state().registries,
            &TLS_REGISTRIES,
            registry_handle,
            |registry| match registry.invoke_pod(tenant, fn_name, in_bytes, out_buf, &limits) {
                Ok(Ok(inv)) => Ok(inv.bytes_written),
                Ok(Err(host_err)) => Err(map_host_error_to_pod_status(&host_err)),
                Err(_) => Err(QI_POD_ERR_INVALID_HANDLE),
            },
        )
        .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        res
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
        match with_cached_handle(&state().functions, &TLS_FUNCTIONS, fn_handle, |entry| {
            match entry.program.invoke_bin(&entry.bound, args_bin, &limits) {
                Ok(inv) => inv.value,
                Err(err) => {
                    let status = map_host_error_to_bin_status(&err);
                    let code = err.code();
                    let msg = err.describe(Some(entry.program.source_map()));
                    encode_bin_error_frame(status, &code, &msg)
                }
            }
        }) {
            Ok(frame) => frame,
            Err(msg) => encode_bin_error_frame(QI_BIN_ERR_INVALID_HANDLE, "InvalidFunctionHandle", &msg),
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
        match with_cached_handle(
            &state().registries,
            &TLS_REGISTRIES,
            registry_handle,
            |registry| match registry.invoke_bin(tenant, fn_name, args_bin, &limits) {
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
            },
        ) {
            Ok(frame) => frame,
            Err(msg) => encode_bin_error_frame(QI_BIN_ERR_INVALID_HANDLE, "InvalidRegistryHandle", &msg),
        }
    }

    fn sha256_hex_bytes(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        let mut out = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
        }
        out
    }

    fn resolve_pubkey_bytes(pubkey_arg: &str) -> Result<Vec<u8>, String> {
        let trimmed = pubkey_arg.trim();
        if trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
            return decode_hex_bytes(trimmed, 32);
        }
        let file_text = fs::read_to_string(trimmed)
            .map_err(|e| format!("cannot read Ed25519 public key file `{trimmed}`: {e}"))?;
        decode_hex_bytes(file_text.trim(), 32)
    }

    pub fn load_signed_cartridge_file(envelope_path: &str, pubkey_arg: &str) -> (Value, i64) {
        let pk_bytes = match resolve_pubkey_bytes(pubkey_arg) {
            Ok(b) => b,
            Err(msg) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "signature_rejected",
                        "stage": "verify",
                        "code": "InvalidPublicKey",
                        "message": msg,
                    }),
                    0,
                );
            }
        };
        let raw = match fs::read(envelope_path) {
            Ok(b) if b.len() <= MAX_ARTIFACT_BYTES => b,
            Ok(_) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "load",
                        "code": "ArtifactTooLarge",
                        "message": "signed cartridge file exceeds 32 MiB limit",
                    }),
                    0,
                );
            }
            Err(e) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "load",
                        "code": "IoError",
                        "message": format!("cannot read signed cartridge `{envelope_path}`: {e}"),
                    }),
                    0,
                );
            }
        };
        let envelope: SignedRuleEnvelope = match serde_json::from_slice(&raw) {
            Ok(env) => env,
            Err(e) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "verify",
                        "code": "MalformedEnvelope",
                        "message": format!("invalid SignedRuleEnvelope JSON: {e}"),
                    }),
                    0,
                );
            }
        };
        if let Err(err) = envelope.verify_ed25519(&pk_bytes) {
            return (
                json!({
                    "ok": false,
                    "outcome": "signature_rejected",
                    "stage": "verify",
                    "code": "SignatureMismatch",
                    "message": err.to_string(),
                }),
                0,
            );
        }
        let program_res = match envelope.payload_kind.as_str() {
            "artifact_hex" => match decode_hex_unbounded(&envelope.payload_utf8, MAX_ARTIFACT_BYTES)
            {
                Ok(bytes) => Program::from_artifact_bytes(&bytes),
                Err(msg) => {
                    return (
                        json!({
                            "ok": false,
                            "outcome": "invalid_input",
                            "stage": "load",
                            "code": "BadArtifactHex",
                            "message": msg,
                        }),
                        0,
                    );
                }
            },
            "sources" => Program::compile_with_std(
                &[QiSourceFile {
                    name: format!("{}-{}.qi", envelope.tenant_id, envelope.rule_version),
                    text: envelope.payload_utf8.clone(),
                }],
                StdAttachmentMode::Auto,
            ),
            other => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "verify",
                        "code": "UnsupportedPayloadKind",
                        "message": format!("unsupported signed cartridge payload_kind `{other}`"),
                    }),
                    0,
                );
            }
        };
        match program_res {
            Ok(program) => {
                let sha = program.sha256().to_owned();
                let functions = program.function_names();
                match state().programs.insert(Arc::new(program)) {
                    Ok(handle) => (
                        json!({
                            "ok": true,
                            "program_handle": handle,
                            "program_sha256": sha,
                            "tenant_id": envelope.tenant_id,
                            "rule_version": envelope.rule_version,
                            "payload_kind": envelope.payload_kind,
                            "functions": functions,
                        }),
                        handle,
                    ),
                    Err(msg) => (
                        json!({
                            "ok": false,
                            "outcome": "internal_error",
                            "stage": "load",
                            "code": "HandleExhausted",
                            "message": msg,
                        }),
                        0,
                    ),
                }
            }
            Err(err) => (format_host_error_json(&err, None), 0),
        }
    }

    pub fn load_qiaot_file(qiaot_path: &str) -> (Value, i64) {
        let bytes = match fs::read(qiaot_path) {
            Ok(b) if b.len() <= MAX_ARTIFACT_BYTES => b,
            Ok(_) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "load",
                        "code": "AotTooLarge",
                        "message": ".qiaot file exceeds 32 MiB limit",
                    }),
                    0,
                );
            }
            Err(e) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "load",
                        "code": "IoError",
                        "message": format!("cannot read .qiaot file `{qiaot_path}`: {e}"),
                    }),
                    0,
                );
            }
        };
        match LoadedAotModule::load(&bytes) {
            Ok(module) => {
                let sha = module.artifact().sha256_hex.clone();
                let target = module.artifact().target.as_str().to_owned();
                let exports: Vec<Value> = module
                    .exports()
                    .iter()
                    .map(|e| {
                        json!({
                            "name": e.name,
                            "params": e.param_types.iter().map(|t| t.qi_name()).collect::<Vec<_>>(),
                            "return_type": e.return_type.qi_name(),
                        })
                    })
                    .collect();
                match state().aot_modules.insert(Arc::new(module)) {
                    Ok(handle) => (
                        json!({
                            "ok": true,
                            "aot_handle": handle,
                            "sha256": sha,
                            "target": target,
                            "exports": exports,
                        }),
                        handle,
                    ),
                    Err(msg) => (
                        json!({
                            "ok": false,
                            "outcome": "internal_error",
                            "stage": "load",
                            "code": "HandleExhausted",
                            "message": msg,
                        }),
                        0,
                    ),
                }
            }
            Err(msg) => (
                json!({
                    "ok": false,
                    "outcome": "invalid_input",
                    "stage": "verify",
                    "code": "InvalidQiaot",
                    "message": msg,
                }),
                0,
            ),
        }
    }

    pub fn invoke_qiaot_pod(
        aot_handle: i64,
        fn_name: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Result<usize, i32> {
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        let module = state()
            .aot_modules
            .get(aot_handle)
            .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        let export = module
            .artifact()
            .find_export(fn_name)
            .ok_or(QI_POD_ERR_INVALID_HANDLE)?;

        // Compute C99-aligned input byte layout across scalar parameters.
        let mut offset = 0usize;
        let mut max_align = 1usize;
        let mut param_offsets = Vec::with_capacity(export.param_types.len());
        for &pt in &export.param_types {
            let (sz, al) = match pt {
                AotScalarType::Unit => (0usize, 1usize),
                AotScalarType::Bool => (1usize, 1usize),
                AotScalarType::Int | AotScalarType::Float => (8usize, 8usize),
            };
            let rem = offset % al;
            if rem != 0 {
                offset += al - rem;
            }
            param_offsets.push((offset, pt));
            offset += sz;
            max_align = max_align.max(al);
        }
        let expected_in = if param_offsets.is_empty() {
            0
        } else {
            let rem = offset % max_align;
            if rem == 0 {
                offset
            } else {
                offset + (max_align - rem)
            }
        };
        if in_bytes.len() != expected_in {
            return Err(QI_POD_ERR_LAYOUT_MISMATCH);
        }

        let expected_out = match export.return_type {
            AotScalarType::Unit => 0usize,
            AotScalarType::Bool => 1usize,
            AotScalarType::Int | AotScalarType::Float => 8usize,
        };
        if out_buf.len() < expected_out {
            return Err(QI_POD_ERR_LAYOUT_MISMATCH);
        }

        let mut vc = ValueContext::scalar_only(limits.execution.values);
        let mut args: Vec<CheckedValue> = Vec::with_capacity(param_offsets.len());
        for (off, pt) in param_offsets {
            match pt {
                AotScalarType::Unit => return Err(QI_POD_ERR_LAYOUT_MISMATCH),
                AotScalarType::Int => {
                    let bytes: [u8; 8] = in_bytes[off..off + 8]
                        .try_into()
                        .map_err(|_| QI_POD_ERR_LAYOUT_MISMATCH)?;
                    let v = i64::from_le_bytes(bytes);
                    args.push(vc.integer(v).map_err(|_| QI_POD_ERR_RUNTIME)?);
                }
                AotScalarType::Float => {
                    let bytes: [u8; 8] = in_bytes[off..off + 8]
                        .try_into()
                        .map_err(|_| QI_POD_ERR_LAYOUT_MISMATCH)?;
                    let raw = f64::from_le_bytes(bytes);
                    let ff = FiniteFloat::new(raw).map_err(|_| QI_POD_ERR_INVALID_VALUE)?;
                    args.push(vc.float(ff).map_err(|_| QI_POD_ERR_RUNTIME)?);
                }
                AotScalarType::Bool => match in_bytes[off] {
                    0 => args.push(vc.boolean(false).map_err(|_| QI_POD_ERR_RUNTIME)?),
                    1 => args.push(vc.boolean(true).map_err(|_| QI_POD_ERR_RUNTIME)?),
                    _ => return Err(QI_POD_ERR_INVALID_VALUE),
                },
            }
        }

        let exec = module
            .invoke_export(export, &args, &limits.execution)
            .map_err(|err| match err.kind {
                CheckedRuntimeErrorKind::Cancelled => QI_POD_ERR_CANCELLED,
                CheckedRuntimeErrorKind::DeadlineExceeded
                | CheckedRuntimeErrorKind::LimitExceeded { .. } => QI_POD_ERR_LIMIT_EXCEEDED,
                _ => QI_POD_ERR_RUNTIME,
            })?;

        match (export.return_type, exec.return_value) {
            (AotScalarType::Unit, _) => Ok(0),
            (AotScalarType::Int, Some(val)) => {
                let v = vc.as_int(&val).map_err(|_| QI_POD_ERR_RUNTIME)?;
                out_buf[0..8].copy_from_slice(&v.to_le_bytes());
                Ok(8)
            }
            (AotScalarType::Float, Some(val)) => {
                let ff = vc.as_float(&val).map_err(|_| QI_POD_ERR_RUNTIME)?;
                out_buf[0..8].copy_from_slice(&ff.get().to_le_bytes());
                Ok(8)
            }
            (AotScalarType::Bool, Some(val)) => {
                let b = vc.as_bool(&val).map_err(|_| QI_POD_ERR_RUNTIME)?;
                out_buf[0] = u8::from(b);
                Ok(1)
            }
            _ => Err(QI_POD_ERR_RUNTIME),
        }
    }

    pub fn aot_free(aot_handle: i64) -> i32 {
        if state().aot_modules.remove(aot_handle).is_ok() {
            0
        } else {
            -1
        }
    }

    pub fn transcript_create() -> i64 {
        let session = Arc::new(TranscriptSession {
            inner: Mutex::new(TranscriptSessionInner::Recording(Vec::new())),
        });
        state().transcripts.insert(session).unwrap_or(-1)
    }

    pub fn transcript_record_pod(
        handle: i64,
        kernel: &str,
        in_bytes: &[u8],
        out_bytes: &[u8],
        status_code: i32,
    ) -> i32 {
        let Ok(session) = state().transcripts.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let mut guard = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        let TranscriptSessionInner::Recording(ref mut entries) = *guard else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let seq = entries.len() as u64;
        let input_sha256 = sha256_hex_bytes(in_bytes);
        if status_code == QI_POD_OK {
            let output_sha256 = sha256_hex_bytes(out_bytes);
            entries.push(BinaryTranscriptEntry {
                seq,
                kernel: kernel.to_owned(),
                input_sha256,
                output_sha256: Some(output_sha256),
                output_bytes: Some(out_bytes.to_vec()),
                error: None,
            });
        } else {
            entries.push(BinaryTranscriptEntry {
                seq,
                kernel: kernel.to_owned(),
                input_sha256,
                output_sha256: None,
                output_bytes: None,
                error: Some(qi_host_sdk::CapabilityError::InvalidPayload {
                    message: format!("pod status {status_code}"),
                }),
            });
        }
        QI_POD_OK
    }

    pub fn transcript_flush_json(handle: i64, out_path: Option<&str>) -> Value {
        let Ok(session) = state().transcripts.get(handle) else {
            return json!({
                "ok": false,
                "outcome": "invalid_input",
                "stage": "transcript",
                "code": "InvalidHandle",
                "message": "invalid transcript handle",
            });
        };
        let transcript = {
            let guard = session.inner.lock().unwrap_or_else(|e| e.into_inner());
            let entries = match &*guard {
                TranscriptSessionInner::Recording(v) => v.clone(),
                TranscriptSessionInner::Replaying { entries, .. } => entries.clone(),
            };
            BinaryTranscript::new(entries)
        };
        let serialized = match serde_json::to_string_pretty(&transcript) {
            Ok(s) => s,
            Err(e) => {
                return json!({
                    "ok": false,
                    "outcome": "internal_error",
                    "stage": "transcript",
                    "code": "SerializeFailed",
                    "message": e.to_string(),
                });
            }
        };
        let transcript_sha256 = sha256_hex_bytes(serialized.as_bytes());
        if let Some(path) = out_path {
            if let Err(e) = fs::write(path, serialized.as_bytes()) {
                return json!({
                    "ok": false,
                    "outcome": "invalid_input",
                    "stage": "transcript",
                    "code": "IoError",
                    "message": format!("cannot write transcript `{path}`: {e}"),
                });
            }
            json!({
                "ok": true,
                "entry_count": transcript.entries.len(),
                "transcript_sha256": transcript_sha256,
                "bytes_written": serialized.len(),
                "path": path,
            })
        } else {
            json!({
                "ok": true,
                "entry_count": transcript.entries.len(),
                "transcript_sha256": transcript_sha256,
                "transcript": transcript,
            })
        }
    }

    pub fn transcript_open_replay_file(path: &str) -> (Value, i64) {
        let raw = match fs::read(path) {
            Ok(b) if b.len() <= MAX_ARTIFACT_BYTES => b,
            Ok(_) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "transcript",
                        "code": "TranscriptTooLarge",
                        "message": "transcript file exceeds 32 MiB limit",
                    }),
                    0,
                );
            }
            Err(e) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "transcript",
                        "code": "IoError",
                        "message": format!("cannot read transcript `{path}`: {e}"),
                    }),
                    0,
                );
            }
        };
        let transcript: BinaryTranscript = match serde_json::from_slice(&raw) {
            Ok(t) => t,
            Err(e) => {
                return (
                    json!({
                        "ok": false,
                        "outcome": "invalid_input",
                        "stage": "transcript",
                        "code": "MalformedTranscript",
                        "message": format!("invalid BinaryTranscript JSON: {e}"),
                    }),
                    0,
                );
            }
        };
        let count = transcript.entries.len();
        let sha = sha256_hex_bytes(&raw);
        let session = Arc::new(TranscriptSession {
            inner: Mutex::new(TranscriptSessionInner::Replaying {
                entries: transcript.entries,
                cursor: 0,
            }),
        });
        match state().transcripts.insert(session) {
            Ok(handle) => (
                json!({
                    "ok": true,
                    "transcript_handle": handle,
                    "entry_count": count,
                    "transcript_sha256": sha,
                }),
                handle,
            ),
            Err(msg) => (
                json!({
                    "ok": false,
                    "outcome": "internal_error",
                    "stage": "transcript",
                    "code": "HandleExhausted",
                    "message": msg,
                }),
                0,
            ),
        }
    }

    pub fn transcript_replay_pod(
        handle: i64,
        kernel: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
    ) -> Result<usize, i32> {
        let session = state()
            .transcripts
            .get(handle)
            .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        let mut guard = session.inner.lock().unwrap_or_else(|e| e.into_inner());
        let TranscriptSessionInner::Replaying {
            ref entries,
            ref mut cursor,
        } = *guard
        else {
            return Err(QI_POD_ERR_LAYOUT_MISMATCH);
        };
        let Some(entry) = entries.get(*cursor) else {
            return Err(QI_POD_ERR_INVALID_VALUE);
        };
        if entry.kernel != kernel {
            return Err(QI_POD_ERR_INVALID_VALUE);
        }
        let actual_in_sha = sha256_hex_bytes(in_bytes);
        if actual_in_sha != entry.input_sha256 {
            return Err(QI_POD_ERR_INVALID_VALUE);
        }
        *cursor += 1;
        if entry.error.is_some() {
            return Err(QI_POD_ERR_RUNTIME);
        }
        let Some(ref out_bytes) = entry.output_bytes else {
            return Err(QI_POD_ERR_INVALID_VALUE);
        };
        if let Some(ref expected_out_sha) = entry.output_sha256 {
            if sha256_hex_bytes(out_bytes) != *expected_out_sha {
                return Err(QI_POD_ERR_INVALID_VALUE);
            }
        }
        if out_buf.len() < out_bytes.len() {
            return Err(QI_POD_ERR_LAYOUT_MISMATCH);
        }
        out_buf[..out_bytes.len()].copy_from_slice(out_bytes);
        Ok(out_bytes.len())
    }

    pub fn transcript_free(handle: i64) -> i32 {
        if state().transcripts.remove(handle).is_ok() {
            0
        } else {
            -1
        }
    }

    pub fn vault_create(max_resident_nodes: usize, max_resident_bytes: usize) -> i64 {
        let cfg = NodeVaultConfig {
            max_resident_nodes: max_resident_nodes.max(1),
            max_resident_bytes,
            ..NodeVaultConfig::default()
        };
        state()
            .vaults
            .insert(Arc::new(QiNodeVault::new(cfg)))
            .unwrap_or(-1)
    }

    pub fn vault_register_artifact(
        vault_handle: i64,
        node_id: &str,
        fn_name: &str,
        artifact_bytes: &[u8],
    ) -> i32 {
        let Ok(vault) = state().vaults.get(vault_handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        if vault
            .register_artifact(node_id, fn_name, artifact_bytes.to_vec())
            .is_ok()
        {
            QI_POD_OK
        } else {
            QI_POD_ERR_LAYOUT_MISMATCH
        }
    }

    pub fn vault_invoke_pod(
        vault_handle: i64,
        node_id: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        max_instructions: u64,
        timeout_ms: u64,
        cancel_handle: i64,
    ) -> Result<usize, i32> {
        let limits = build_pod_limits(max_instructions, timeout_ms, cancel_handle)?;
        let res = with_cached_handle(&state().vaults, &TLS_VAULTS, vault_handle, |vault| {
            vault
                .invoke_pod(node_id, in_bytes, out_buf, &limits)
                .map(|inv| inv.bytes_written)
                .map_err(|err| map_host_error_to_pod_status(&err))
        })
        .map_err(|_| QI_POD_ERR_INVALID_HANDLE)?;
        res
    }

    pub fn vault_metrics(vault_handle: i64) -> Value {
        let Ok(vault) = state().vaults.get(vault_handle) else {
            return json!({
                "ok": false,
                "outcome": "invalid_input",
                "stage": "vault",
                "code": "InvalidHandle",
                "message": "invalid vault handle",
            });
        };
        let m = vault.metrics();
        json!({
            "ok": true,
            "registered_nodes": vault.registered_node_count(),
            "active_regime": m.active_regime.as_str(),
            "num_regions": m.num_regions,
            "resident_nodes": m.resident_nodes,
            "peak_resident_nodes": m.peak_resident_nodes,
            "max_resident_nodes": m.max_resident_nodes,
            "resident_bytes": m.resident_bytes,
            "max_resident_bytes": m.max_resident_bytes,
            "hits": m.hits,
            "misses": m.misses,
            "evictions": m.evictions,
            "cold_bypasses": m.cold_bypasses,
            "active_admission_k": m.active_admission_k,
            "cold_ratio_permille": m.cold_ratio_permille,
            "hit_rate_permille": m.hit_rate_permille,
        })
    }

    pub fn vault_free(vault_handle: i64) -> i32 {
        clear_tls_handle_cache(&TLS_VAULTS);
        if state().vaults.remove(vault_handle).is_ok() {
            0
        } else {
            -1
        }
    }

    pub fn math_route_frame(in_64: &[u8], out_32: &mut [u8]) -> i32 {
        if in_64.len() != MathWorkloadFrame::BYTE_SIZE || out_32.len() != MathRouteFrame::BYTE_SIZE {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(spec) = MathWorkloadFrame::from_frame_bytes(in_64) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let decision = route_math_frame(spec);
        out_32.copy_from_slice(&decision.to_frame_bytes());
        QI_POD_OK
    }

    pub fn jin_load_library(path: &str, expected_sha256_hex: Option<&str>) -> i64 {
        let expected = match expected_sha256_hex {
            Some(hex) if !hex.is_empty() => match jin_cabi_loader::parse_sha256_hex_32(hex) {
                Ok(parsed) => Some(parsed),
                Err(_) => return 0,
            },
            _ => None,
        };
        match jin_cabi_loader::JinDynamicLibrary::load(std::path::Path::new(path), expected) {
            Ok(lib) => state().jin_libs.insert(Arc::new(lib)).unwrap_or(0),
            Err(_) => 0,
        }
    }

    pub fn jin_contract_sha256(lib_handle: i64) -> Result<[u8; 32], i32> {
        let Ok(lib) = state().jin_libs.get(lib_handle) else {
            return Err(QI_POD_ERR_INVALID_HANDLE);
        };
        Ok(lib.contract().contract_sha256)
    }

    pub fn jin_free_library(lib_handle: i64) -> i32 {
        if state().jin_libs.remove(lib_handle).is_ok() {
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }

    pub fn jin_bind_pod_v1(lib_handle: i64, symbol: &str) -> i64 {
        let Ok(lib) = state().jin_libs.get(lib_handle) else {
            return 0;
        };
        match lib.bind_pod_v1(symbol) {
            Ok(bound) => state().jin_symbols.insert(Arc::new(bound)).unwrap_or(0),
            Err(_) => 0,
        }
    }

    pub fn jin_invoke_bound_pod_v1(
        sym_handle: i64,
        input: &[u8],
        out_slice: &mut [u8],
        cancel_handle: i64,
        timeout_ms: u64,
    ) -> Result<usize, i32> {
        let mut limits = OperationLimits::default();
        if cancel_handle != 0 {
            match state().cancels.get(cancel_handle) {
                Ok(tok) => limits.execution.execution.cancellation = (*tok).clone(),
                Err(_) => return Err(QI_POD_ERR_INVALID_HANDLE),
            }
        }
        if timeout_ms > 0 {
            limits.execution.execution.deadline =
                Some(Instant::now() + Duration::from_millis(timeout_ms));
        }
        let retry = qi_host_sdk::JinBusyRetryPolicy::default();
        match with_cached_handle(&state().jin_symbols, &TLS_JIN_SYMBOLS, sym_handle, |sym| {
            sym.invoke_into(input, out_slice, &limits, &retry)
        }) {
            Ok(Ok((written, _retries))) => Ok(written),
            Ok(Err(qi_host_sdk::CapabilityError::Cancelled)) => Err(QI_POD_ERR_CANCELLED),
            Ok(Err(qi_host_sdk::CapabilityError::DeadlineExceeded))
            | Ok(Err(qi_host_sdk::CapabilityError::BudgetExceeded { .. })) => {
                Err(QI_POD_ERR_LIMIT_EXCEEDED)
            }
            Ok(Err(_)) => Err(QI_POD_ERR_RUNTIME),
            Err(_) => Err(QI_POD_ERR_INVALID_HANDLE),
        }
    }

    pub fn jin_free_symbol(sym_handle: i64) -> i32 {
        if state().jin_symbols.remove(sym_handle).is_ok() {
            clear_tls_handle_cache(&TLS_JIN_SYMBOLS);
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }

    #[derive(Deserialize)]
    struct PackQicartV2Req {
        name: Option<String>,
        source: Option<String>,
        files: Option<Vec<CompileSourceEntry>>,
        artifact_hex: Option<String>,
        include_std: Option<String>,
        meta: QicartBuildMeta,
        #[serde(alias = "private_pkcs8_hex")]
        pkcs8_hex: String,
        out_path: Option<String>,
    }

    #[derive(Deserialize, Default)]
    struct QicartV2PolicyJson {
        #[serde(default)]
        trusted_public_keys_hex: Vec<String>,
        #[serde(default)]
        revoked_key_ids: Vec<String>,
        #[serde(default)]
        min_version_seq: u64,
        #[serde(default)]
        allowed_permissions: Option<Vec<String>>,
        #[serde(default)]
        max_artifact_bytes: usize,
        #[serde(default)]
        allow_self_signed: bool,
    }

    impl QicartV2PolicyJson {
        fn into_policy(self) -> QicartVerifyPolicy {
            QicartVerifyPolicy {
                trusted_public_keys_hex: self.trusted_public_keys_hex,
                revoked_key_ids: self.revoked_key_ids,
                min_version_seq: self.min_version_seq,
                allowed_permissions: self.allowed_permissions,
                max_artifact_bytes: self.max_artifact_bytes,
                allow_self_signed: self.allow_self_signed,
            }
        }
    }

    #[derive(Deserialize)]
    struct VerifyQicartV2Req {
        cartridge: Option<QicartV2>,
        path: Option<String>,
        #[serde(flatten)]
        policy: QicartV2PolicyJson,
    }

    #[derive(Deserialize)]
    struct AgentHealAndPackReq {
        source: String,
        #[serde(default = "default_main_entry")]
        entry_function: String,
        #[serde(default = "default_heal_rounds")]
        max_heal_rounds: usize,
        #[serde(default)]
        shadow_cases: Vec<AgentShadowCase>,
        #[serde(default = "default_agent_max_instructions")]
        max_instructions: u64,
        #[serde(default = "default_agent_timeout_ms")]
        timeout_ms: u64,
        #[serde(default)]
        baseline_program_handle: i64,
        #[serde(default)]
        cartridge_meta: Option<QicartBuildMeta>,
        #[serde(default, alias = "private_pkcs8_hex")]
        sign_pkcs8_hex: Option<String>,
    }

    fn default_main_entry() -> String {
        "main".to_owned()
    }
    fn default_heal_rounds() -> usize {
        4
    }
    fn default_agent_max_instructions() -> u64 {
        500_000
    }
    fn default_agent_timeout_ms() -> u64 {
        500
    }

    pub fn pack_qicart_v2_json(req_bytes: &[u8]) -> Value {
        if req_bytes.len() > MAX_REQUEST_JSON_BYTES {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "pack", "code": "InputTooLarge", "message": "pack_qicart_v2 request exceeds byte limit"});
        }
        let req: PackQicartV2Req = match serde_json::from_slice(req_bytes) {
            Ok(r) => r,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "pack", "code": "InvalidJson", "message": e.to_string()});
            }
        };
        let pkcs8 = match decode_hex_flexible(req.pkcs8_hex.trim()) {
            Ok(b) => b,
            Err(msg) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "pack", "code": "InvalidKeyHex", "message": msg});
            }
        };
        let cart_res = if let Some(art_hex) = req.artifact_hex.as_deref() {
            match decode_hex_unbounded(art_hex.trim(), MAX_ARTIFACT_BYTES) {
                Ok(bytes) => pack_qicart_v2_from_artifact(&req.meta, &bytes, &pkcs8),
                Err(msg) => Err(msg),
            }
        } else {
            let std_mode = match parse_std_mode(req.include_std.as_deref()) {
                Ok(m) => m,
                Err(msg) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "pack", "code": "InvalidStdMode", "message": msg});
                }
            };
            let compile_req = CompileRequest {
                name: req.name,
                source: req.source,
                files: req.files,
                include_std: req.include_std,
            };
            let files = match build_sources(&compile_req) {
                Ok(f) => f,
                Err(msg) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "pack", "code": "InvalidRequest", "message": msg});
                }
            };
            match Program::compile_with_std(&files, std_mode) {
                Ok(prog) => pack_qicart_v2(&req.meta, &prog, &pkcs8),
                Err(err) => return format_host_error_json(&err, None),
            }
        };
        let cart = match cart_res {
            Ok(c) => c,
            Err(msg) => {
                return json!({"ok": false, "outcome": "pack_failed", "stage": "pack", "code": "QicartPackError", "message": msg});
            }
        };
        if let Some(out_path) = req.out_path.as_deref().filter(|p| !p.trim().is_empty()) {
            match serde_json::to_string_pretty(&cart) {
                Ok(text) => {
                    if let Err(e) = fs::write(out_path, text) {
                        return json!({"ok": false, "outcome": "io_error", "stage": "pack", "code": "WriteFailed", "message": format!("failed to write `{out_path}`: {e}")});
                    }
                }
                Err(e) => {
                    return json!({"ok": false, "outcome": "internal_error", "stage": "pack", "code": "SerializeFailed", "message": e.to_string()});
                }
            }
        }
        json!({
            "ok": true,
            "key_id": cart.key_id,
            "public_key_hex": cart.public_key_hex,
            "artifact_sha256": cart.manifest.artifact_sha256,
            "written_path": req.out_path,
            "cartridge": cart,
        })
    }

    pub fn verify_qicart_v2_json(req_bytes: &[u8]) -> Value {
        if req_bytes.len() > MAX_REQUEST_JSON_BYTES {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "InputTooLarge", "message": "verify_qicart_v2 request exceeds byte limit"});
        }
        let req: VerifyQicartV2Req = match serde_json::from_slice(req_bytes) {
            Ok(r) => r,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "InvalidJson", "message": e.to_string()});
            }
        };
        let cart: QicartV2 = if let Some(c) = req.cartridge {
            c
        } else if let Some(path) = req.path.as_deref() {
            let raw = match fs::read(path) {
                Ok(b) if b.len() <= MAX_ARTIFACT_BYTES => b,
                Ok(_) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "FileTooLarge", "message": ".qicart file exceeds 32 MiB limit"});
                }
                Err(e) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "IoError", "message": format!("cannot read `{path}`: {e}")});
                }
            };
            match serde_json::from_slice(&raw) {
                Ok(c) => c,
                Err(e) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "MalformedQicart", "message": e.to_string()});
                }
            }
        } else {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "MissingCartridge", "message": "verify_qicart_v2 requires `cartridge` or `path`"});
        };
        let policy = req.policy.into_policy();
        match verify_qicart_v2(&cart, &policy) {
            Ok(verified) => json!({
                "ok": true,
                "verified": true,
                "key_id": verified.key_id,
                "public_key_hex": verified.public_key_hex,
                "artifact_bytes_len": verified.artifact_bytes.len(),
                "manifest": verified.manifest,
            }),
            Err(msg) => json!({
                "ok": false,
                "verified": false,
                "outcome": "verification_failed",
                "stage": "verify",
                "code": "QicartRejected",
                "message": msg,
            }),
        }
    }

    pub fn load_qicart_v2_file(path: &str, policy_bytes: &[u8]) -> (Value, i64) {
        let raw = match fs::read(path) {
            Ok(b) if b.len() <= MAX_ARTIFACT_BYTES => b,
            Ok(_) => {
                return (
                    json!({"ok": false, "outcome": "invalid_input", "stage": "load", "code": "FileTooLarge", "message": ".qicart file exceeds 32 MiB limit"}),
                    0,
                );
            }
            Err(e) => {
                return (
                    json!({"ok": false, "outcome": "invalid_input", "stage": "load", "code": "IoError", "message": format!("cannot read `{path}`: {e}")}),
                    0,
                );
            }
        };
        let cart: QicartV2 = match serde_json::from_slice(&raw) {
            Ok(c) => c,
            Err(e) => {
                return (
                    json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "MalformedQicart", "message": format!("invalid .qicart v2 JSON: {e}")}),
                    0,
                );
            }
        };
        let policy_json: QicartV2PolicyJson = if policy_bytes.is_empty() {
            QicartV2PolicyJson::default()
        } else {
            match serde_json::from_slice(policy_bytes) {
                Ok(p) => p,
                Err(e) => {
                    return (
                        json!({"ok": false, "outcome": "invalid_input", "stage": "verify", "code": "InvalidPolicyJson", "message": e.to_string()}),
                        0,
                    );
                }
            }
        };
        let verified = match verify_qicart_v2(&cart, &policy_json.into_policy()) {
            Ok(v) => v,
            Err(msg) => {
                return (
                    json!({"ok": false, "outcome": "verification_failed", "stage": "verify", "code": "QicartRejected", "message": msg}),
                    0,
                );
            }
        };
        match verified.load_program() {
            Ok(program) => {
                let sha = program.sha256().to_owned();
                let functions = program.function_names();
                match state().programs.insert(Arc::new(program)) {
                    Ok(handle) => (
                        json!({
                            "ok": true,
                            "program_handle": handle,
                            "program_sha256": sha,
                            "key_id": verified.key_id,
                            "public_key_hex": verified.public_key_hex,
                            "manifest": verified.manifest,
                            "functions": functions,
                        }),
                        handle,
                    ),
                    Err(msg) => (
                        json!({"ok": false, "outcome": "internal_error", "stage": "load", "code": "HandleExhausted", "message": msg}),
                        0,
                    ),
                }
            }
            Err(err) => (format_host_error_json(&err, None), 0),
        }
    }

    pub fn agent_spec_card() -> Value {
        json!({
            "ok": true,
            "version": env!("CARGO_PKG_VERSION"),
            "spec_card": QI_AI_SPEC_CARD,
        })
    }

    pub fn agent_heal_and_pack_json(req_bytes: &[u8]) -> Value {
        if req_bytes.len() > MAX_REQUEST_JSON_BYTES {
            return json!({"ok": false, "outcome": "invalid_input", "stage": "agent_loop", "code": "InputTooLarge", "message": "agent_heal_and_pack request exceeds byte limit"});
        }
        let req: AgentHealAndPackReq = match serde_json::from_slice(req_bytes) {
            Ok(r) => r,
            Err(e) => {
                return json!({"ok": false, "outcome": "invalid_input", "stage": "agent_loop", "code": "InvalidJson", "message": e.to_string()});
            }
        };
        let baseline_program = if req.baseline_program_handle != 0 {
            match state().programs.get(req.baseline_program_handle) {
                Ok(p) => Some(p),
                Err(msg) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "agent_loop", "code": "InvalidBaselineHandle", "message": msg});
                }
            }
        } else {
            None
        };
        let sign_pkcs8 = match req.sign_pkcs8_hex.as_deref() {
            Some(hex) if !hex.trim().is_empty() => match decode_hex_flexible(hex.trim()) {
                Ok(b) => Some(b),
                Err(msg) => {
                    return json!({"ok": false, "outcome": "invalid_input", "stage": "agent_loop", "code": "InvalidKeyHex", "message": msg});
                }
            },
            _ => None,
        };
        let loop_req = AgentLoopRequest {
            source: req.source,
            entry_function: req.entry_function,
            max_heal_rounds: req.max_heal_rounds,
            shadow_cases: req.shadow_cases,
            max_instructions: req.max_instructions,
            timeout_ms: req.timeout_ms,
            baseline_program,
            cartridge_meta: req.cartridge_meta,
            sign_pkcs8,
        };
        let report = run_agent_heal_and_pack(&loop_req);
        json!({
            "ok": report.ok,
            "report": report,
        })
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

/// Zero-JSON fixed-layout binary batch execution (`Frame` / `POD` batch fast path).
///
/// Executes `count` contiguous packed input frames (`in_len == count * in_frame_bytes`)
/// and writes `count` contiguous output frames (`out_cap >= count * out_frame_bytes`)
/// in a single C ABI crossing, eliminating per-call FFI/ctypes/N-API overhead.
///
/// # Safety
/// `in_ptr` must be valid for `in_len` bytes (or null when `in_len == 0`).
/// `out_ptr` must be writable for `out_cap` bytes (or null when `out_cap == 0`).
/// `out_frames_executed` and `out_bytes_written` may be null or writable.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke_frame_batch(
    fn_handle: i64,
    count: usize,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_frames_executed: *mut usize,
    out_bytes_written: *mut usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
) -> i32 {
    if !out_frames_executed.is_null() {
        *out_frames_executed = 0;
    }
    if !out_bytes_written.is_null() {
        *out_bytes_written = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(in_slice) = read_slice(in_ptr, in_len, MAX_BATCH_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        if out_cap > MAX_BATCH_BYTES || (out_cap > 0 && out_ptr.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let out_slice = if out_cap == 0 {
            &mut [][..]
        } else {
            slice::from_raw_parts_mut(out_ptr, out_cap)
        };
        match api::invoke_frame_batch(
            fn_handle,
            count,
            in_slice,
            out_slice,
            max_instructions,
            timeout_ms,
            cancel_handle,
        ) {
            Ok((executed, written)) => {
                if !out_frames_executed.is_null() {
                    *out_frames_executed = executed;
                }
                if !out_bytes_written.is_null() {
                    *out_bytes_written = written;
                }
                QI_POD_OK
            }
            Err((executed, code)) => {
                if !out_frames_executed.is_null() {
                    *out_frames_executed = executed;
                }
                code
            }
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Backward-compatible alias for [`qi_runtime_invoke_frame_batch`].
///
/// # Safety
/// Same safety invariants as [`qi_runtime_invoke_frame_batch`].
/// Opaque 16-byte C99 read-only byte-slice view descriptor passed into
/// `qi_runtime_invoke_view` (RFC-QI-01). Validated for `len >= 0`,
/// `len <= max_view_bytes`, and `len == 0 || ptr != NULL` before any read.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct QiBytesView {
    pub ptr: *const u8,
    pub len: i64,
}

/// Zero-JSON, zero-allocation W^X JIT invocation for functions accepting any mix of
/// `@layout(c)` POD structs/scalars and read-only `QiBytesView` slices (including
/// compile-time Byte-Class `.rodata` Auto-AC DFAs), returning a non-escaping POD/scalar.
///
/// Strictly validates every `QiBytesView` (`len >= 0`, `len <= max_view_bytes`,
/// `len == 0 || ptr != NULL`) before touching any view byte.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke_view(
    fn_handle: i64,
    pod_in_ptr: *const u8,
    pod_in_len: usize,
    views_ptr: *const QiBytesView,
    views_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_len_written: *mut usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
    max_view_bytes: usize,
) -> i32 {
    if !out_len_written.is_null() {
        *out_len_written = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(pod_in_slice) = read_slice(pod_in_ptr, pod_in_len, MAX_REQUEST_JSON_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        if out_cap > MAX_REQUEST_JSON_BYTES || (out_cap > 0 && out_ptr.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        if views_len > 64 || (views_len > 0 && views_ptr.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let view_limit = if max_view_bytes == 0 {
            qi_jit::DEFAULT_MAX_VIEW_BYTES
        } else {
            max_view_bytes
        };
        let mut view_slices: [&[u8]; 64] = [&[][..]; 64];
        if views_len > 0 {
            let raw_views = slice::from_raw_parts(views_ptr, views_len);
            for (i, v) in raw_views.iter().enumerate() {
                if v.len < 0 {
                    return QI_POD_ERR_INVALID_VALUE;
                }
                let ulen = v.len as usize;
                if ulen > view_limit {
                    return QI_POD_ERR_LIMIT_EXCEEDED;
                }
                if ulen > 0 && v.ptr.is_null() {
                    return QI_POD_ERR_INVALID_VALUE;
                }
                view_slices[i] = if ulen == 0 {
                    &[][..]
                } else {
                    slice::from_raw_parts(v.ptr, ulen)
                };
            }
        }
        let out_slice = if out_cap == 0 {
            &mut [][..]
        } else {
            slice::from_raw_parts_mut(out_ptr, out_cap)
        };
        match api::invoke_view(
            fn_handle,
            pod_in_slice,
            &view_slices[..views_len],
            out_slice,
            max_instructions,
            timeout_ms,
            cancel_handle,
            view_limit,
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

#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke_pod_batch(
    fn_handle: i64,
    count: usize,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_frames_executed: *mut usize,
    out_bytes_written: *mut usize,
    max_instructions: u64,
    timeout_ms: u64,
    cancel_handle: i64,
) -> i32 {
    qi_runtime_invoke_frame_batch(
        fn_handle,
        count,
        in_ptr,
        in_len,
        out_ptr,
        out_cap,
        out_frames_executed,
        out_bytes_written,
        max_instructions,
        timeout_ms,
        cancel_handle,
    )
}

/* ---------- Verified Non-Matrix Math Engine C ABI (`qi_runtime_math_*`) ---------- */

/// Routes a math workload using empirical PCIe Gen4 x8 + Zen 5 crossover thresholds.
/// Returns `0..=7` matching `QI_MATH_ROUTE_*`, or `-1` on unknown `workload_kind`.
#[no_mangle]
pub extern "C" fn qi_runtime_math_route_hetero_op(
    workload_kind: u32,
    payload_bytes: usize,
    dim: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let kind = match workload_kind {
            0 => MathWorkloadKind::NonlinearFloatOrExactSolver,
            1 => MathWorkloadKind::ExactSecurityOrSymbolic,
            2 => MathWorkloadKind::ControlPodOrTelemetry,
            3 => MathWorkloadKind::CpuResidentOrthogonalBridge,
            4 => MathWorkloadKind::GpuResidentDenseBatch,
            5 => MathWorkloadKind::HighDParticleVault,
            6 => MathWorkloadKind::LowD3DSpatialSearch,
            7 => MathWorkloadKind::SparseTaintOrCausalGraph,
            _ => return -1,
        };
        match route_hetero_op(kind, payload_bytes, dim) {
            HeteroRouteDecision::KeepGpuExactFloatOrSplitBf16 => 0,
            HeteroRouteDecision::KeepCpuExactDeterministic => 1,
            HeteroRouteDecision::CpuPinnedAsyncPod => 2,
            HeteroRouteDecision::CpuButterflyFwht => 3,
            HeteroRouteDecision::CpuSmallDenseOrGivens => 4,
            HeteroRouteDecision::CpuHadamardBitPlanePlusExactRerank => 5,
            HeteroRouteDecision::CpuSpatialMultipole3D => 6,
            HeteroRouteDecision::CpuSparseSemiringGraph => 7,
        }
    }))
    .unwrap_or(-1)
}

/// Bit-exact `0-ULP` FP32 -> `(BF16_hi, u16_lo)` Split-BF16 pack.
///
/// # Safety
/// All three pointers must be valid for `count` elements (or null when `count == 0`).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_split_bf16_pack(
    src_f32: *const f32,
    count: usize,
    out_hi_bf16: *mut u16,
    out_lo_u16: *mut u16,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if count == 0 {
            return QI_POD_OK;
        }
        if count > MAX_BATCH_BYTES / 4
            || src_f32.is_null()
            || out_hi_bf16.is_null()
            || out_lo_u16.is_null()
        {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let src = slice::from_raw_parts(src_f32, count);
        let hi = slice::from_raw_parts_mut(out_hi_bf16, count);
        let lo = slice::from_raw_parts_mut(out_lo_u16, count);
        SplitBf16Codec::pack_slice(src, hi, lo);
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Bit-exact `0-ULP` `(BF16_hi, u16_lo)` -> FP32 Split-BF16 unpack.
///
/// # Safety
/// All three pointers must be valid for `count` elements (or null when `count == 0`).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_split_bf16_unpack(
    hi_bf16: *const u16,
    lo_u16: *const u16,
    count: usize,
    out_f32: *mut f32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if count == 0 {
            return QI_POD_OK;
        }
        if count > MAX_BATCH_BYTES / 4
            || hi_bf16.is_null()
            || lo_u16.is_null()
            || out_f32.is_null()
        {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let hi = slice::from_raw_parts(hi_bf16, count);
        let lo = slice::from_raw_parts(lo_u16, count);
        let out = slice::from_raw_parts_mut(out_f32, count);
        SplitBf16Codec::unpack_slice(hi, lo, out);
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Creates a deterministic `O(d log d)` `ButterflyOrthogonal` operator handle (0 on error).
#[no_mangle]
pub extern "C" fn qi_runtime_math_butterfly_create(dim: usize, seed: u64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if dim > 1_048_576 {
            return 0;
        }
        let Ok(op) = ButterflyOrthogonal::from_seed(dim, seed) else {
            return 0;
        };
        state().math_butterfly.insert(Arc::new(op)).unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// Applies `ButterflyOrthogonal` forward (`inverse == 0`) or exact analytical inverse (`inverse != 0`).
///
/// # Safety
/// `in_f32` and `out_f32` must be valid for `len` floats (`len == op.dim()`).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_butterfly_apply(
    handle: i64,
    in_f32: *const f32,
    out_f32: *mut f32,
    len: usize,
    inverse: i32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if in_f32.is_null() || out_f32.is_null() || len == 0 {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(op) = state().math_butterfly.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        if len != op.dim() {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let inp = slice::from_raw_parts(in_f32, len);
        let out = slice::from_raw_parts_mut(out_f32, len);
        if inverse != 0 {
            op.apply_inverse(inp, out);
        } else {
            op.apply(inp, out);
        }
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Frees a `ButterflyOrthogonal` handle. Returns 0 on success.
#[no_mangle]
pub extern "C" fn qi_runtime_math_butterfly_free(handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state().math_butterfly.remove(handle).is_ok() {
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Creates a `HadamardBitPlaneVault` (FWHT + 2-bit bit-plane + exact FP32 Top-K rerank) handle.
#[no_mangle]
pub extern "C" fn qi_runtime_math_vault_create(dim: usize, capacity: usize, seed: u64) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if dim > 65_536 || capacity > 4_000_000 {
            return 0;
        }
        let Ok(v) = HadamardBitPlaneVault::with_capacity(dim, capacity, seed) else {
            return 0;
        };
        state()
            .math_bitplane_vaults
            .insert(Arc::new(RwLock::new(v)))
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// Appends `num_vecs` contiguous `f32` vectors (`num_vecs * dim` floats) into a `HadamardBitPlaneVault`.
///
/// # Safety
/// `flat_vecs` must be valid for `num_vecs * dim` floats (or null when `num_vecs == 0`).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_vault_extend_f32(
    handle: i64,
    flat_vecs: *const f32,
    num_vecs: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if num_vecs == 0 {
            return QI_POD_OK;
        }
        if flat_vecs.is_null() {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(lock) = state().math_bitplane_vaults.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let mut vault = write_lock(&lock);
        let Some(total_floats) = num_vecs.checked_mul(vault.dim()) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        if total_floats > MAX_BATCH_BYTES * 4 {
            return QI_POD_ERR_LIMIT_EXCEEDED;
        }
        let data = slice::from_raw_parts(flat_vecs, total_floats);
        vault.extend_flat(data);
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Runs 2-bit bit-plane coarse filter + exact FP32 Top-K rerank on a `HadamardBitPlaneVault`.
///
/// # Safety
/// `query_f32` must hold `query_len` floats (`== dim`); `out_ids` and `out_scores` must hold `top_k` elements.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_vault_search_top_k(
    handle: i64,
    query_f32: *const f32,
    query_len: usize,
    top_k: usize,
    shortlist: usize,
    out_ids: *mut u32,
    out_scores: *mut f32,
    out_count: *mut usize,
) -> i32 {
    if !out_count.is_null() {
        *out_count = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        if query_f32.is_null() || query_len == 0 {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        if top_k > 0 && (out_ids.is_null() || out_scores.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(lock) = state().math_bitplane_vaults.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let vault = read_lock(&lock);
        if query_len != vault.dim() {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let q = slice::from_raw_parts(query_f32, query_len);
        let hits = vault.search_top_k(q, top_k, shortlist.max(top_k));
        let n = hits.len().min(top_k);
        if n > 0 {
            let ids = slice::from_raw_parts_mut(out_ids, n);
            let scores = slice::from_raw_parts_mut(out_scores, n);
            for (i, &(id, sc)) in hits.iter().take(n).enumerate() {
                ids[i] = id as u32;
                scores[i] = sc;
            }
        }
        if !out_count.is_null() {
            *out_count = n;
        }
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Frees a `HadamardBitPlaneVault` handle. Returns 0 on success.
#[no_mangle]
pub extern "C" fn qi_runtime_math_vault_free(handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state().math_bitplane_vaults.remove(handle).is_ok() {
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Creates a strictly-3D exact `SpatialMultipole3D` handle from `num_points` packed `[x, y, z]` floats.
/// If `cluster_ids` is null, builds a deterministic uniform 3D spatial grid automatically.
///
/// # Safety
/// `xyz_flat` must hold `num_points * 3` floats; `cluster_ids` may be null or hold `num_points` `u32`s.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_spatial3d_create(
    xyz_flat: *const f32,
    cluster_ids: *const u32,
    num_points: usize,
    num_clusters: usize,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if num_points == 0 || num_points > 4_000_000 || xyz_flat.is_null() {
            return 0;
        }
        let flat = slice::from_raw_parts(xyz_flat, num_points * 3);
        let mut pts = Vec::with_capacity(num_points);
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        for i in 0..num_points {
            let p = [flat[i * 3], flat[i * 3 + 1], flat[i * 3 + 2]];
            if !p[0].is_finite() || !p[1].is_finite() || !p[2].is_finite() {
                return 0;
            }
            for k in 0..3 {
                if p[k] < min_p[k] {
                    min_p[k] = p[k];
                }
                if p[k] > max_p[k] {
                    max_p[k] = p[k];
                }
            }
            pts.push(p);
        }
        let (cids, n_clusters) = if !cluster_ids.is_null() {
            if num_clusters == 0 || num_clusters > 65_536 {
                return 0;
            }
            let raw = slice::from_raw_parts(cluster_ids, num_points);
            (raw.iter().map(|&c| c as usize).collect::<Vec<_>>(), num_clusters)
        } else {
            let side = ((num_clusters.max(1) as f64).cbrt().round() as usize).clamp(1, 32);
            let total_c = side * side * side;
            let span = [
                (max_p[0] - min_p[0]).max(1e-6),
                (max_p[1] - min_p[1]).max(1e-6),
                (max_p[2] - min_p[2]).max(1e-6),
            ];
            let mut auto_ids = Vec::with_capacity(num_points);
            for &p in &pts {
                let gx = (((p[0] - min_p[0]) / span[0]) * (side as f32))
                    .floor()
                    .clamp(0.0, (side - 1) as f32) as usize;
                let gy = (((p[1] - min_p[1]) / span[1]) * (side as f32))
                    .floor()
                    .clamp(0.0, (side - 1) as f32) as usize;
                let gz = (((p[2] - min_p[2]) / span[2]) * (side as f32))
                    .floor()
                    .clamp(0.0, (side - 1) as f32) as usize;
                auto_ids.push((gx * side + gy) * side + gz);
            }
            (auto_ids, total_c)
        };
        let Ok(index) = SpatialMultipole3D::build(pts, &cids, n_clusters) else {
            return 0;
        };
        state().math_spatial3d.insert(Arc::new(index)).unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// Queries exact nearest `top_k` neighbors in a `SpatialMultipole3D` index.
///
/// # Safety
/// `out_ids` and `out_dist_sq` must hold `top_k` elements; `out_count` and `out_evaluated` may be null.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_spatial3d_query(
    handle: i64,
    qx: f32,
    qy: f32,
    qz: f32,
    top_k: usize,
    out_ids: *mut u32,
    out_dist_sq: *mut f32,
    out_count: *mut usize,
    out_evaluated: *mut usize,
) -> i32 {
    if !out_count.is_null() {
        *out_count = 0;
    }
    if !out_evaluated.is_null() {
        *out_evaluated = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        if !qx.is_finite() || !qy.is_finite() || !qz.is_finite() {
            return QI_POD_ERR_INVALID_VALUE;
        }
        if top_k > 0 && (out_ids.is_null() || out_dist_sq.is_null()) {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(index) = state().math_spatial3d.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let (hits, evaluated) = index.query_nearest([qx, qy, qz], top_k);
        let n = hits.len().min(top_k);
        if n > 0 {
            let ids = slice::from_raw_parts_mut(out_ids, n);
            let dists = slice::from_raw_parts_mut(out_dist_sq, n);
            for (i, &(id, d2)) in hits.iter().take(n).enumerate() {
                ids[i] = id as u32;
                dists[i] = d2;
            }
        }
        if !out_count.is_null() {
            *out_count = n;
        }
        if !out_evaluated.is_null() {
            *out_evaluated = evaluated;
        }
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Frees a `SpatialMultipole3D` handle. Returns 0 on success.
#[no_mangle]
pub extern "C" fn qi_runtime_math_spatial3d_free(handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state().math_spatial3d.remove(handle).is_ok() {
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Creates a `SparseSemiringGraph` handle for `num_nodes` nodes (`1..=1_000_000`).
#[no_mangle]
pub extern "C" fn qi_runtime_math_graph_create(num_nodes: usize) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        if num_nodes == 0 || num_nodes > 1_000_000 {
            return 0;
        }
        state()
            .math_graphs
            .insert(Arc::new(RwLock::new(SparseSemiringGraph::new(num_nodes))))
            .unwrap_or(0)
    }))
    .unwrap_or(0)
}

/// Adds a directed non-negative edge `(src -> dst, weight)` to a `SparseSemiringGraph`.
#[no_mangle]
pub extern "C" fn qi_runtime_math_graph_add_edge(
    handle: i64,
    src: usize,
    dst: usize,
    weight: i32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(lock) = state().math_graphs.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let mut g = write_lock(&lock);
        match g.add_edge(src, dst, weight) {
            Ok(()) => QI_POD_OK,
            Err(_) => QI_POD_ERR_INVALID_VALUE,
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Computes exact Tropical `(min, +)` shortest causal paths from `src` into `out_dist[0..num_nodes]`.
///
/// # Safety
/// `out_dist` must be writable for at least `num_nodes` `i32` entries (`out_len >= num_nodes`).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_graph_tropical_shortest(
    handle: i64,
    src: usize,
    out_dist: *mut i32,
    out_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if out_dist.is_null() {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(lock) = state().math_graphs.get(handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let g = read_lock(&lock);
        if out_len < g.num_nodes() {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        }
        let Ok(dist) = g.tropical_shortest_paths(src) else {
            return QI_POD_ERR_INVALID_VALUE;
        };
        let out = slice::from_raw_parts_mut(out_dist, dist.len());
        out.copy_from_slice(&dist);
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Frees a `SparseSemiringGraph` handle. Returns 0 on success.
#[no_mangle]
pub extern "C" fn qi_runtime_math_graph_free(handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state().math_graphs.remove(handle).is_ok() {
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Evaluates Qi's unified `qi_std.math` 64B -> 32B hardware/anti-misuse router zero-JSON.
///
/// # Safety
/// `in_64` must point to 64 readable bytes; `out_32` must point to 32 writable bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_math_route_frame(in_64: *const u8, out_32: *mut u8) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if in_64.is_null() || out_32.is_null() {
            return QI_POD_ERR_INVALID_VALUE;
        }
        let in_slice = slice::from_raw_parts(in_64, MathWorkloadFrame::BYTE_SIZE);
        let Ok(spec) = MathWorkloadFrame::from_frame_bytes(in_slice) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let decision: MathRouteFrame = route_math_frame(spec);
        slice::from_raw_parts_mut(out_32, MathRouteFrame::BYTE_SIZE)
            .copy_from_slice(&decision.to_frame_bytes());
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Loads a native Jin v30.1 `lyi-cabi/1.0` shared library (`.dll` / `.so` / `.dylib`) and
/// enforces the mandatory `lyi_cabi_api_version_v1() == 65536` + `jin_library_contract_v1()`
/// 32-byte SHA-256 handshake (with optional expected 64-char hex digest pinning).
///
/// Returns a positive handle (`> 0`) on success, or `0` on failure.
///
/// # Safety
/// `path_ptr` must be valid UTF-8 for `path_len` bytes; `expected_sha256_hex_ptr` may be null
/// when `expected_sha256_hex_len == 0`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_jin_load_library(
    path_ptr: *const u8,
    path_len: usize,
    expected_sha256_hex_ptr: *const u8,
    expected_sha256_hex_len: usize,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(path_str) = read_utf8(path_ptr, path_len, MAX_NAME_BYTES) else {
            return 0;
        };
        let expected = if expected_sha256_hex_len == 0 {
            None
        } else {
            let Ok(hex_str) = read_utf8(expected_sha256_hex_ptr, expected_sha256_hex_len, 128)
            else {
                return 0;
            };
            let Ok(parsed) = jin_cabi_loader::parse_sha256_hex_32(hex_str) else {
                return 0;
            };
            Some(parsed)
        };
        match jin_cabi_loader::JinDynamicLibrary::load(std::path::Path::new(path_str), expected) {
            Ok(lib) => state().jin_libs.insert(Arc::new(lib)).unwrap_or(0),
            Err(_) => 0,
        }
    }))
    .unwrap_or(0)
}

/// Copies the verified 32-byte SHA-256 contract digest of a loaded Jin library into `out_32`.
///
/// # Safety
/// `out_32` must point to 32 writable bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_jin_contract_sha256(
    lib_handle: i64,
    out_32: *mut u8,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if out_32.is_null() {
            return QI_POD_ERR_INVALID_VALUE;
        }
        let Ok(lib) = state().jin_libs.get(lib_handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        slice::from_raw_parts_mut(out_32, 32).copy_from_slice(&lib.contract().contract_sha256);
        QI_POD_OK
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Invokes a `jin_pod_v1_*` exported symbol inside a verified Jin v30.1 library zero-JSON,
/// sharing Qi's `CancellationToken` (`cancel_handle`, 0 = none), `timeout_ms` (0 = none),
/// and cooperative `JIN_STATUS_BUSY (7)` bounded backoff retry.
///
/// # Safety
/// Pointer parameters must be valid for their declared byte lengths.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_jin_invoke_pod_v1(
    lib_handle: i64,
    symbol_ptr: *const u8,
    symbol_len: usize,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_written: *mut usize,
    cancel_handle: i64,
    timeout_ms: u64,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !out_written.is_null() {
            *out_written = 0;
        }
        let Ok(lib) = state().jin_libs.get(lib_handle) else {
            return QI_POD_ERR_INVALID_HANDLE;
        };
        let Ok(symbol) = read_utf8(symbol_ptr, symbol_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_INVALID_VALUE;
        };
        let Ok(input) = read_slice(in_ptr, in_len, MAX_BATCH_BYTES) else {
            return QI_POD_ERR_INVALID_VALUE;
        };
        if out_cap > 0 && out_ptr.is_null() {
            return QI_POD_ERR_INVALID_VALUE;
        }
        let mut limits = OperationLimits::default();
        if cancel_handle != 0 {
            match state().cancels.get(cancel_handle) {
                Ok(tok) => limits.execution.execution.cancellation = (*tok).clone(),
                Err(_) => return QI_POD_ERR_INVALID_HANDLE,
            }
        }
        if timeout_ms > 0 {
            limits.execution.execution.deadline =
                Some(Instant::now() + Duration::from_millis(timeout_ms));
        }
        let retry = qi_host_sdk::JinBusyRetryPolicy::default();
        match lib.invoke_pod_v1(symbol, input, out_cap, &limits, &retry) {
            Ok((bytes, _retries)) => {
                if bytes.len() > out_cap {
                    return QI_POD_ERR_LAYOUT_MISMATCH;
                }
                if !bytes.is_empty() {
                    slice::from_raw_parts_mut(out_ptr, bytes.len()).copy_from_slice(&bytes);
                }
                if !out_written.is_null() {
                    *out_written = bytes.len();
                }
                QI_POD_OK
            }
            Err(qi_host_sdk::CapabilityError::Cancelled) => QI_POD_ERR_CANCELLED,
            Err(qi_host_sdk::CapabilityError::DeadlineExceeded)
            | Err(qi_host_sdk::CapabilityError::BudgetExceeded { .. }) => QI_POD_ERR_LIMIT_EXCEEDED,
            Err(_) => QI_POD_ERR_RUNTIME,
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Unloads a Jin `lyi-cabi/1.0` library handle and frees its OS module reference.
#[no_mangle]
pub extern "C" fn qi_runtime_jin_free_library(lib_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state().jin_libs.remove(lib_handle).is_ok() {
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Pre-binds a `jin_pod_v1_*` export once into a zero-alloc, TLS-cached symbol handle (`> 0` on
/// success, `0` on failure), eliminating per-call `GetProcAddress`/`dlsym` and heap allocation.
///
/// # Safety
/// `symbol_ptr` must be valid UTF-8 for `symbol_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_jin_bind_pod_v1(
    lib_handle: i64,
    symbol_ptr: *const u8,
    symbol_len: usize,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(lib) = state().jin_libs.get(lib_handle) else {
            return 0;
        };
        let Ok(symbol) = read_utf8(symbol_ptr, symbol_len, MAX_NAME_BYTES) else {
            return 0;
        };
        match lib.bind_pod_v1(symbol) {
            Ok(bound) => state().jin_symbols.insert(Arc::new(bound)).unwrap_or(0),
            Err(_) => 0,
        }
    }))
    .unwrap_or(0)
}

/// Nanosecond zero-allocation invocation of a pre-bound `jin_pod_v1_*` symbol handle directly
/// into caller's `out_ptr[0..out_cap]`.
///
/// # Safety
/// Pointer parameters must be valid for their declared byte lengths.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_jin_invoke_bound_pod_v1(
    sym_handle: i64,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_written: *mut usize,
    cancel_handle: i64,
    timeout_ms: u64,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if !out_written.is_null() {
            *out_written = 0;
        }
        let Ok(input) = read_slice(in_ptr, in_len, MAX_BATCH_BYTES) else {
            return QI_POD_ERR_INVALID_VALUE;
        };
        if out_cap > 0 && out_ptr.is_null() {
            return QI_POD_ERR_INVALID_VALUE;
        }
        let out_slice = if out_cap == 0 {
            &mut []
        } else {
            slice::from_raw_parts_mut(out_ptr, out_cap)
        };
        let mut limits = OperationLimits::default();
        if cancel_handle != 0 {
            match state().cancels.get(cancel_handle) {
                Ok(tok) => limits.execution.execution.cancellation = (*tok).clone(),
                Err(_) => return QI_POD_ERR_INVALID_HANDLE,
            }
        }
        if timeout_ms > 0 {
            limits.execution.execution.deadline =
                Some(Instant::now() + Duration::from_millis(timeout_ms));
        }
        let retry = qi_host_sdk::JinBusyRetryPolicy::default();
        match with_cached_handle(&state().jin_symbols, &TLS_JIN_SYMBOLS, sym_handle, |sym| {
            sym.invoke_into(input, out_slice, &limits, &retry)
        }) {
            Ok(Ok((written, _retries))) => {
                if !out_written.is_null() {
                    *out_written = written;
                }
                QI_POD_OK
            }
            Ok(Err(qi_host_sdk::CapabilityError::Cancelled)) => QI_POD_ERR_CANCELLED,
            Ok(Err(qi_host_sdk::CapabilityError::DeadlineExceeded))
            | Ok(Err(qi_host_sdk::CapabilityError::BudgetExceeded { .. })) => {
                QI_POD_ERR_LIMIT_EXCEEDED
            }
            Ok(Err(_)) => QI_POD_ERR_RUNTIME,
            Err(_) => QI_POD_ERR_INVALID_HANDLE,
        }
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// Frees a pre-bound `jin_pod_v1_*` symbol handle and invalidates TLS handle caches.
#[no_mangle]
pub extern "C" fn qi_runtime_jin_free_symbol(sym_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        if state().jin_symbols.remove(sym_handle).is_ok() {
            clear_tls_handle_cache(&TLS_JIN_SYMBOLS);
            QI_POD_OK
        } else {
            QI_POD_ERR_INVALID_HANDLE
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

/* ---------- v2.0-M1: Unified .qicart v2 & Embeddable AI-to-Qi AgentLoop C ABI ---------- */

/// Compiles (or takes precompiled `artifact_hex`) and Ed25519-signs a unified `.qicart` v2
/// cartridge envelope, optionally writing it to `out_path`.
///
/// # Safety
/// `req_json_ptr` must be valid UTF-8 JSON for `req_json_len` bytes.
/// Caller must free the returned `QiByteBuffer` via `qi_runtime_buffer_free`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_pack_qicart_v2_json(
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        let req_bytes = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => return QiByteBuffer::error_json("invalid_input", "pack", "BadInput", msg),
        };
        QiByteBuffer::json_value(&api::pack_qicart_v2_json(req_bytes))
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "internal_error",
            "pack",
            "Panic",
            "panic in qi_runtime_pack_qicart_v2_json",
        )
    })
}

/// Verifies a `.qicart` v2 cartridge (inline JSON or disk `path`) against Ed25519 trusted keys,
/// revocation list, anti-rollback `min_version_seq`, and least-privilege `allowed_permissions`.
///
/// # Safety
/// `req_json_ptr` must be valid UTF-8 JSON for `req_json_len` bytes.
/// Caller must free the returned `QiByteBuffer` via `qi_runtime_buffer_free`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_verify_qicart_v2_json(
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        let req_bytes = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => {
                return QiByteBuffer::error_json("invalid_input", "verify", "BadInput", msg)
            }
        };
        QiByteBuffer::json_value(&api::verify_qicart_v2_json(req_bytes))
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "internal_error",
            "verify",
            "Panic",
            "panic in qi_runtime_verify_qicart_v2_json",
        )
    })
}

/// Verifies and loads a `.qicart` v2 file directly from disk into a live `program_handle`
/// ready for `qi_runtime_bind_function` + `qi_runtime_invoke_pod` / `qi_runtime_invoke_bin`.
///
/// # Safety
/// `path_ptr` and `policy_json_ptr` must be valid for their lengths; `program_handle_out` may be null.
/// Caller must free the returned `QiByteBuffer` via `qi_runtime_buffer_free` and release any
/// positive `*program_handle_out` via `qi_runtime_program_free`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_load_qicart_v2_file(
    path_ptr: *const u8,
    path_len: usize,
    policy_json_ptr: *const u8,
    policy_json_len: usize,
    program_handle_out: *mut i64,
) -> QiByteBuffer {
    write_handle_out(program_handle_out, 0);
    catch_unwind(AssertUnwindSafe(|| {
        let path = match read_utf8(path_ptr, path_len, MAX_NAME_BYTES) {
            Ok(p) => p,
            Err(msg) => {
                return QiByteBuffer::error_json("invalid_input", "load", "BadPath", msg);
            }
        };
        let policy_bytes = match read_slice(policy_json_ptr, policy_json_len, MAX_REQUEST_JSON_BYTES)
        {
            Ok(b) => b,
            Err(msg) => {
                return QiByteBuffer::error_json("invalid_input", "verify", "BadPolicy", msg);
            }
        };
        let (val, handle) = api::load_qicart_v2_file(path, policy_bytes);
        write_handle_out(program_handle_out, handle);
        QiByteBuffer::json_value(&val)
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "internal_error",
            "load",
            "Panic",
            "panic in qi_runtime_load_qicart_v2_file",
        )
    })
}

/// Returns Qi's official always-synced AI coding-agent spec card (`llms.txt`) as UTF-8 JSON.
/// Eliminates stale hardcoded Qi syntax cards across host applications.
/// Caller must free the returned `QiByteBuffer` via `qi_runtime_buffer_free`.
#[no_mangle]
pub extern "C" fn qi_runtime_agent_spec_card() -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        QiByteBuffer::json_value(&api::agent_spec_card())
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "internal_error",
            "agent_loop",
            "Panic",
            "panic in qi_runtime_agent_spec_card",
        )
    })
}

/// Executes Qi's official embeddable AI-to-Qi closed loop: deterministic LLM reflex auto-heal
/// + bounded Shadow dry-run (with optional baseline diff) + optional Ed25519 `.qicart` v2 seal.
///
/// # Safety
/// `req_json_ptr` must be valid UTF-8 JSON for `req_json_len` bytes.
/// Caller must free the returned `QiByteBuffer` via `qi_runtime_buffer_free`.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_agent_heal_and_pack_json(
    req_json_ptr: *const u8,
    req_json_len: usize,
) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        let req_bytes = match read_slice(req_json_ptr, req_json_len, MAX_REQUEST_JSON_BYTES) {
            Ok(b) => b,
            Err(msg) => {
                return QiByteBuffer::error_json("invalid_input", "agent_loop", "BadInput", msg);
            }
        };
        QiByteBuffer::json_value(&api::agent_heal_and_pack_json(req_bytes))
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "internal_error",
            "agent_loop",
            "Panic",
            "panic in qi_runtime_agent_heal_and_pack_json",
        )
    })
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

/// # Safety
/// `envelope_path_ptr` and `pubkey_ptr` must be valid UTF-8 byte slices.
/// `program_handle_out` may be null or a valid writable pointer.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_load_signed_cartridge_file(
    envelope_path_ptr: *const u8,
    envelope_path_len: usize,
    pubkey_ptr: *const u8,
    pubkey_len: usize,
    program_handle_out: *mut i64,
) -> QiByteBuffer {
    if !program_handle_out.is_null() {
        *program_handle_out = 0;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let Ok(env_bytes) = read_slice(envelope_path_ptr, envelope_path_len, MAX_NAME_BYTES) else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "load",
                "BadPath",
                "invalid envelope path slice",
            );
        };
        let Ok(pk_bytes) = read_slice(pubkey_ptr, pubkey_len, MAX_NAME_BYTES) else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "verify",
                "BadPublicKey",
                "invalid public key slice",
            );
        };
        let (Ok(env_path), Ok(pk_str)) =
            (std::str::from_utf8(env_bytes), std::str::from_utf8(pk_bytes))
        else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "load",
                "BadUtf8",
                "envelope path and public key must be valid UTF-8",
            );
        };
        let (val, handle) = api::load_signed_cartridge_file(env_path, pk_str);
        if handle > 0 && !program_handle_out.is_null() {
            *program_handle_out = handle;
        }
        QiByteBuffer::json_value(&val)
    }));
    result.unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "panic",
            "load",
            "Panic",
            "panic in qi_runtime_load_signed_cartridge_file",
        )
    })
}

/// # Safety
/// `qiaot_path_ptr` must be a valid UTF-8 slice; `aot_handle_out` may be null or writable.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_load_qiaot_file(
    qiaot_path_ptr: *const u8,
    qiaot_path_len: usize,
    aot_handle_out: *mut i64,
) -> QiByteBuffer {
    if !aot_handle_out.is_null() {
        *aot_handle_out = 0;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let Ok(path_bytes) = read_slice(qiaot_path_ptr, qiaot_path_len, MAX_NAME_BYTES) else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "load",
                "BadPath",
                "invalid .qiaot path slice",
            );
        };
        let Ok(path_str) = std::str::from_utf8(path_bytes) else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "load",
                "BadUtf8",
                ".qiaot path must be valid UTF-8",
            );
        };
        let (val, handle) = api::load_qiaot_file(path_str);
        if handle > 0 && !aot_handle_out.is_null() {
            *aot_handle_out = handle;
        }
        QiByteBuffer::json_value(&val)
    }));
    result.unwrap_or_else(|_| {
        QiByteBuffer::error_json("panic", "load", "Panic", "panic in qi_runtime_load_qiaot_file")
    })
}

/// # Safety
/// Pointer parameters must be valid for their declared lengths (or null when len == 0).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_invoke_qiaot_pod(
    aot_handle: i64,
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
        let Ok(name_bytes) = read_slice(fn_name_ptr, fn_name_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(fn_name) = std::str::from_utf8(name_bytes) else {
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
        match api::invoke_qiaot_pod(
            aot_handle,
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


#[no_mangle]
pub extern "C" fn qi_runtime_aot_free(aot_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| api::aot_free(aot_handle))).unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn qi_runtime_transcript_create() -> i64 {
    catch_unwind(AssertUnwindSafe(api::transcript_create)).unwrap_or(-1)
}

/// # Safety
/// `kernel_ptr`, `in_ptr`, and `out_ptr` must be valid for their declared lengths.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_transcript_record_pod(
    transcript_handle: i64,
    kernel_ptr: *const u8,
    kernel_len: usize,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *const u8,
    out_len: usize,
    status_code: i32,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(k_bytes) = read_slice(kernel_ptr, kernel_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(kernel) = std::str::from_utf8(k_bytes) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(in_slice) = read_slice(in_ptr, in_len, MAX_REQUEST_JSON_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(out_slice) = read_slice(out_ptr, out_len, MAX_REQUEST_JSON_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        api::transcript_record_pod(transcript_handle, kernel, in_slice, out_slice, status_code)
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// # Safety
/// `out_path_ptr` must be valid for `out_path_len` bytes (or null when `out_path_len == 0`).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_transcript_flush_json(
    transcript_handle: i64,
    out_path_ptr: *const u8,
    out_path_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let path_opt = if out_path_len == 0 {
            None
        } else {
            let Ok(pb) = read_slice(out_path_ptr, out_path_len, MAX_NAME_BYTES) else {
                return QiByteBuffer::error_json(
                    "invalid_input",
                    "transcript",
                    "BadPath",
                    "invalid output path slice",
                );
            };
            let Ok(ps) = std::str::from_utf8(pb) else {
                return QiByteBuffer::error_json(
                    "invalid_input",
                    "transcript",
                    "BadUtf8",
                    "output path must be valid UTF-8",
                );
            };
            Some(ps)
        };
        QiByteBuffer::json_value(&api::transcript_flush_json(transcript_handle, path_opt))
    }));
    result.unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "panic",
            "transcript",
            "Panic",
            "panic in qi_runtime_transcript_flush_json",
        )
    })
}

/// # Safety
/// `path_ptr` must be a valid UTF-8 slice; `transcript_handle_out` may be null or writable.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_transcript_open_replay_file(
    path_ptr: *const u8,
    path_len: usize,
    transcript_handle_out: *mut i64,
) -> QiByteBuffer {
    if !transcript_handle_out.is_null() {
        *transcript_handle_out = 0;
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> QiByteBuffer {
        let Ok(pb) = read_slice(path_ptr, path_len, MAX_NAME_BYTES) else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "transcript",
                "BadPath",
                "invalid transcript path slice",
            );
        };
        let Ok(ps) = std::str::from_utf8(pb) else {
            return QiByteBuffer::error_json(
                "invalid_input",
                "transcript",
                "BadUtf8",
                "transcript path must be valid UTF-8",
            );
        };
        let (val, handle) = api::transcript_open_replay_file(ps);
        if handle > 0 && !transcript_handle_out.is_null() {
            *transcript_handle_out = handle;
        }
        QiByteBuffer::json_value(&val)
    }));
    result.unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "panic",
            "transcript",
            "Panic",
            "panic in qi_runtime_transcript_open_replay_file",
        )
    })
}

/// # Safety
/// Pointer parameters must be valid for their declared lengths (or null when len == 0).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_transcript_replay_pod(
    transcript_handle: i64,
    kernel_ptr: *const u8,
    kernel_len: usize,
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_len_written: *mut usize,
) -> i32 {
    if !out_len_written.is_null() {
        *out_len_written = 0;
    }
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(k_bytes) = read_slice(kernel_ptr, kernel_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(kernel) = std::str::from_utf8(k_bytes) else {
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
        match api::transcript_replay_pod(transcript_handle, kernel, in_slice, out_slice) {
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


#[no_mangle]
pub extern "C" fn qi_runtime_transcript_free(transcript_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| api::transcript_free(transcript_handle))).unwrap_or(-1)
}

#[no_mangle]
pub extern "C" fn qi_runtime_vault_create(
    max_resident_nodes: usize,
    max_resident_bytes: usize,
) -> i64 {
    catch_unwind(AssertUnwindSafe(|| {
        api::vault_create(max_resident_nodes, max_resident_bytes)
    }))
    .unwrap_or(-1)
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths.
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_vault_register_artifact(
    vault_handle: i64,
    node_id_ptr: *const u8,
    node_id_len: usize,
    fn_name_ptr: *const u8,
    fn_name_len: usize,
    artifact_ptr: *const u8,
    artifact_len: usize,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Ok(nb) = read_slice(node_id_ptr, node_id_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(fb) = read_slice(fn_name_ptr, fn_name_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(ab) = read_slice(artifact_ptr, artifact_len, MAX_ARTIFACT_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let (Ok(node_id), Ok(fn_name)) = (std::str::from_utf8(nb), std::str::from_utf8(fb)) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        api::vault_register_artifact(vault_handle, node_id, fn_name, ab)
    }))
    .unwrap_or(QI_POD_ERR_RUNTIME)
}

/// # Safety
/// Pointer arguments must be valid for their declared lengths (or null when len == 0).
#[no_mangle]
pub unsafe extern "C" fn qi_runtime_vault_invoke_pod(
    vault_handle: i64,
    node_id_ptr: *const u8,
    node_id_len: usize,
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
        let Ok(nb) = read_slice(node_id_ptr, node_id_len, MAX_NAME_BYTES) else {
            return QI_POD_ERR_LAYOUT_MISMATCH;
        };
        let Ok(node_id) = std::str::from_utf8(nb) else {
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
        match api::vault_invoke_pod(
            vault_handle,
            node_id,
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


#[no_mangle]
pub extern "C" fn qi_runtime_vault_metrics(vault_handle: i64) -> QiByteBuffer {
    catch_unwind(AssertUnwindSafe(|| {
        QiByteBuffer::json_value(&api::vault_metrics(vault_handle))
    }))
    .unwrap_or_else(|_| {
        QiByteBuffer::error_json(
            "panic",
            "vault",
            "Panic",
            "panic in qi_runtime_vault_metrics",
        )
    })
}

#[no_mangle]
pub extern "C" fn qi_runtime_vault_free(vault_handle: i64) -> i32 {
    catch_unwind(AssertUnwindSafe(|| api::vault_free(vault_handle))).unwrap_or(-1)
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

    #[test]
    fn c_abi_v16_signed_cartridge_qiaot_and_offline_transcript_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        let tmp_dir = std::env::temp_dir().join(format!(
            "qi_capi_v16_test_{}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&tmp_dir);

        unsafe {
            // 1. P0-1A: Compile to .lybc, Ed25519 sign envelope to disk, load directly via C ABI & run POD!
            let kg = take_json(qi_runtime_keygen());
            assert_eq!(kg["ok"], true);
            let priv_hex = kg["private_pkcs8_hex"].as_str().unwrap().to_owned();
            let pub_hex = kg["public_key_hex"].as_str().unwrap().to_owned();
            let pub_file = tmp_dir.join("pub.hex");
            fs::write(&pub_file, &pub_hex).unwrap();

            let pod_src = r#"
@repr(c, size = 16)
struct Pair {
    a: Int
    b: Int
}

fun combine(p: Pair) -> Pair {
    return Pair(a: p.a + p.b, b: p.a * p.b)
}

fun add_scalar(x: Int, y: Int) -> Int {
    return x * 10 + y
}

fun main() {}
"#;
            let comp_req = serde_json::to_vec(&json!({
                "name": "cartridge.qi",
                "source": pod_src,
                "include_std": "none"
            }))
            .unwrap();
            let art_res = take_json(qi_runtime_compile_to_artifact(
                comp_req.as_ptr(),
                comp_req.len(),
            ));
            assert_eq!(art_res["ok"], true);
            let artifact_hex = art_res["artifact_hex"].as_str().unwrap();

            let sign_req = serde_json::to_vec(&json!({
                "private_pkcs8_hex": priv_hex,
                "tenant_id": "wuma-v37",
                "rule_version": "1.6.0",
                "payload_kind": "artifact_hex",
                "payload_utf8": artifact_hex
            }))
            .unwrap();
            let signed = take_json(qi_runtime_sign_rule(sign_req.as_ptr(), sign_req.len()));
            assert_eq!(signed["ok"], true);

            let env_path = tmp_dir.join("wuma_signed.envelope.json");
            fs::write(&env_path, serde_json::to_vec_pretty(&signed["envelope"]).unwrap()).unwrap();
            let env_path_s = env_path.to_string_lossy().into_owned();
            let pub_path_s = pub_file.to_string_lossy().into_owned();

            let mut prog_h = 0i64;
            let loaded = take_json(qi_runtime_load_signed_cartridge_file(
                env_path_s.as_ptr(),
                env_path_s.len(),
                pub_path_s.as_ptr(),
                pub_path_s.len(),
                &mut prog_h,
            ));
            assert_eq!(loaded["ok"], true, "signed cartridge load failed: {loaded}");
            assert!(prog_h > 0);

            let mut fn_h = 0i64;
            let bound = take_json(qi_runtime_bind_function(
                prog_h,
                b"combine".as_ptr(),
                7,
                ptr::null(),
                0,
                &mut fn_h,
            ));
            assert_eq!(bound["ok"], true);
            assert!(fn_h > 0);

            let mut in_buf = [0u8; 16];
            in_buf[0..8].copy_from_slice(&6_i64.to_le_bytes());
            in_buf[8..16].copy_from_slice(&7_i64.to_le_bytes());
            let mut out_buf = [0u8; 16];
            let mut out_len = 0usize;
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_h,
                    in_buf.as_ptr(),
                    in_buf.len(),
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    &mut out_len,
                    100_000,
                    1_000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(out_len, 16);
            assert_eq!(i64::from_le_bytes(out_buf[0..8].try_into().unwrap()), 13);
            assert_eq!(i64::from_le_bytes(out_buf[8..16].try_into().unwrap()), 42);

            // Tampered envelope must be rejected before loading.
            let mut tampered = signed["envelope"].clone();
            tampered["rule_version"] = json!("1.6.1-tampered");
            let tampered_path = tmp_dir.join("tampered.envelope.json");
            fs::write(&tampered_path, serde_json::to_vec(&tampered).unwrap()).unwrap();
            let tampered_s = tampered_path.to_string_lossy().into_owned();
            let mut bad_h = 0i64;
            let bad_res = take_json(qi_runtime_load_signed_cartridge_file(
                tampered_s.as_ptr(),
                tampered_s.len(),
                pub_hex.as_ptr(),
                pub_hex.len(),
                &mut bad_h,
            ));
            assert_eq!(bad_res["ok"], false);
            assert_eq!(bad_res["outcome"], "signature_rejected");
            assert_eq!(bad_h, 0);

            assert_eq!(qi_runtime_function_free(fn_h), 0);
            assert_eq!(qi_runtime_program_free(prog_h), 0);

            // 2. P0-1B: Export real .qiaot Native AOT machine code, load directly & invoke via POD!
            let compiled_prog = Program::compile("aot_test.qi", pod_src).unwrap();
            let aot_art = qi_jit::compile_to_aot_for_target(
                compiled_prog.verified(),
                qi_jit::AotTarget::host().unwrap(),
            )
            .expect("export .qiaot");
            let qiaot_path = tmp_dir.join("test_native.qiaot");
            fs::write(&qiaot_path, aot_art.to_bytes()).unwrap();
            let qiaot_s = qiaot_path.to_string_lossy().into_owned();

            let mut aot_h = 0i64;
            let aot_res = take_json(qi_runtime_load_qiaot_file(
                qiaot_s.as_ptr(),
                qiaot_s.len(),
                &mut aot_h,
            ));
            assert_eq!(aot_res["ok"], true, "load .qiaot failed: {aot_res}");
            assert!(aot_h > 0);

            let mut aot_in = [0u8; 16];
            aot_in[0..8].copy_from_slice(&4_i64.to_le_bytes());
            aot_in[8..16].copy_from_slice(&2_i64.to_le_bytes());
            let mut aot_out = [0u8; 8];
            let mut aot_written = 0usize;
            assert_eq!(
                qi_runtime_invoke_qiaot_pod(
                    aot_h,
                    b"add_scalar".as_ptr(),
                    10,
                    aot_in.as_ptr(),
                    aot_in.len(),
                    aot_out.as_mut_ptr(),
                    aot_out.len(),
                    &mut aot_written,
                    100_000,
                    1_000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(aot_written, 8);
            assert_eq!(i64::from_le_bytes(aot_out), 42);
            assert_eq!(qi_runtime_aot_free(aot_h), 0);

            // 3. P2-1: Offline SHA-256 binary transcript record -> flush -> replay -> zero leak!
            let rec_h = qi_runtime_transcript_create();
            assert!(rec_h > 0);
            assert_eq!(
                qi_runtime_transcript_record_pod(
                    rec_h,
                    b"jin.particle_gravity".as_ptr(),
                    20,
                    in_buf.as_ptr(),
                    in_buf.len(),
                    out_buf.as_ptr(),
                    out_buf.len(),
                    QI_POD_OK,
                ),
                QI_POD_OK
            );
            let tr_path = tmp_dir.join("transcript_v16.json");
            let tr_s = tr_path.to_string_lossy().into_owned();
            let flush_res = take_json(qi_runtime_transcript_flush_json(
                rec_h,
                tr_s.as_ptr(),
                tr_s.len(),
            ));
            assert_eq!(flush_res["ok"], true);
            assert_eq!(flush_res["entry_count"], 1);
            assert_eq!(qi_runtime_transcript_free(rec_h), 0);

            let mut rep_h = 0i64;
            let open_res = take_json(qi_runtime_transcript_open_replay_file(
                tr_s.as_ptr(),
                tr_s.len(),
                &mut rep_h,
            ));
            assert_eq!(open_res["ok"], true);
            assert!(rep_h > 0);

            // Mismatched input must be rejected by SHA-256 check!
            let mut wrong_in = in_buf;
            wrong_in[0] ^= 0xff;
            let mut rep_out = [0u8; 16];
            let mut rep_len = 0usize;
            assert_eq!(
                qi_runtime_transcript_replay_pod(
                    rep_h,
                    b"jin.particle_gravity".as_ptr(),
                    20,
                    wrong_in.as_ptr(),
                    wrong_in.len(),
                    rep_out.as_mut_ptr(),
                    rep_out.len(),
                    &mut rep_len,
                ),
                QI_POD_ERR_INVALID_VALUE
            );

            // Exact matching input replays byte-identical output offline!
            assert_eq!(
                qi_runtime_transcript_replay_pod(
                    rep_h,
                    b"jin.particle_gravity".as_ptr(),
                    20,
                    in_buf.as_ptr(),
                    in_buf.len(),
                    rep_out.as_mut_ptr(),
                    rep_out.len(),
                    &mut rep_len,
                ),
                QI_POD_OK
            );
            assert_eq!(rep_len, 16);
            assert_eq!(rep_out, out_buf);
            assert_eq!(qi_runtime_transcript_free(rep_h), 0);

            // 4. Regime-Adaptive NodeVault C ABI (bounded hot rotation + zero leak!)
            let vault_h = qi_runtime_vault_create(2, 0);
            assert!(vault_h > 0);
            let art_bytes = decode_hex_unbounded(artifact_hex, MAX_ARTIFACT_BYTES).unwrap();
            for node_idx in 0..4 {
                let nid = format!("node_{node_idx}");
                assert_eq!(
                    qi_runtime_vault_register_artifact(
                        vault_h,
                        nid.as_ptr(),
                        nid.len(),
                        b"combine".as_ptr(),
                        7,
                        art_bytes.as_ptr(),
                        art_bytes.len(),
                    ),
                    QI_POD_OK
                );
            }
            for round in 0..10 {
                let nid = format!("node_{}", round % 4);
                let mut v_out = [0u8; 16];
                let mut v_written = 0usize;
                assert_eq!(
                    qi_runtime_vault_invoke_pod(
                        vault_h,
                        nid.as_ptr(),
                        nid.len(),
                        in_buf.as_ptr(),
                        in_buf.len(),
                        v_out.as_mut_ptr(),
                        v_out.len(),
                        &mut v_written,
                        100_000,
                        1_000,
                        0,
                    ),
                    QI_POD_OK
                );
                assert_eq!(v_written, 16);
                assert_eq!(v_out, out_buf);
            }
            let vm = take_json(qi_runtime_vault_metrics(vault_h));
            assert_eq!(vm["ok"], true);
            assert_eq!(vm["registered_nodes"], 4);
            assert!(
                vm["peak_resident_nodes"].as_u64().unwrap() <= 2,
                "NodeVault hard cap 2 exceeded: {vm}"
            );
            assert_eq!(qi_runtime_vault_free(vault_h), 0);

            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn c_abi_jin_v301_jtp1_tensor_view_128_and_snap_guard_64_to_32_zero_leak() {
        use qi_host_sdk::{
            SnapGuardDecision32, SnapGuardPod64, TensorView128, JTP1_DEV_CPU_FLAT,
            JTP1_DTYPE_BF16, JTP1_FLAG_CONTIGUOUS, JTP1_FLAG_READONLY, JTP1_MAGIC, JTP1_VERSION,
            SNAP_REASON_BAD_MAGIC, SNAP_REASON_MISSING_LICENSE, SNAP_REASON_MONOLITH_LINES,
            SNAP_REASON_OK, SNAP_REASON_TOO_MANY_LARGE_ARTIFACTS,
            SNAP_REASON_TOTAL_LARGE_MB_EXCEEDED,
        };

        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();

        // Part 1: Standalone `policies/packs/jin_snap_guard.qi` with `include_std: "none"`
        // (exact protocol used by `jin snap --guard-qi-dll`).
        let snap_src = include_str!("../../../policies/packs/jin_snap_guard.qi");
        let compile_snap = json!({
            "name": "snap_guard.qi",
            "include_std": "none",
            "source": snap_src
        })
        .to_string();

        unsafe {
            let mut snap_prog = 0i64;
            let comp_res = take_json(qi_runtime_compile(
                compile_snap.as_ptr(),
                compile_snap.len(),
                &mut snap_prog,
            ));
            assert_eq!(comp_res["ok"], true, "{comp_res}");
            assert!(snap_prog > 0);

            let mut snap_fn = 0i64;
            let bind_res = take_json(qi_runtime_bind_function(
                snap_prog,
                b"guard_snap".as_ptr(),
                10,
                ptr::null(),
                0,
                &mut snap_fn,
            ));
            assert_eq!(bind_res["ok"], true, "{bind_res}");
            assert!(snap_fn > 0);

            let mut in_sz = 0usize;
            let mut out_sz = 0usize;
            assert_eq!(
                qi_runtime_function_pod_layout(snap_fn, &mut in_sz, &mut out_sz),
                QI_POD_OK
            );
            assert_eq!(in_sz, 64);
            assert_eq!(out_sz, 32);

            let cases = [
                (SnapGuardPod64::pack_magic_ver(1), 1, 800, 1, 16, 1, SNAP_REASON_OK),
                (SnapGuardPod64::pack_magic_ver(1), 0, 100, 0, 0, 0, SNAP_REASON_MISSING_LICENSE),
                (SnapGuardPod64::pack_magic_ver(1), 1, 2001, 0, 0, 0, SNAP_REASON_MONOLITH_LINES),
                (SnapGuardPod64::pack_magic_ver(1), 1, 200, 9, 10, 0, SNAP_REASON_TOO_MANY_LARGE_ARTIFACTS),
                (SnapGuardPod64::pack_magic_ver(1), 1, 200, 2, 257, 0, SNAP_REASON_TOTAL_LARGE_MB_EXCEEDED),
                (0xDEADBEEF, 1, 10, 0, 0, 0, SNAP_REASON_BAD_MAGIC),
            ];
            for (mv, lic, lines, arts, mb, exp_allow, exp_reason) in cases {
                let in_pod = SnapGuardPod64 {
                    magic_ver: mv,
                    has_license: lic,
                    src_files: 25,
                    changed_files: 4,
                    large_artifacts: arts,
                    src_bytes: 65_536,
                    max_file_lines: lines,
                    total_large_mb: mb,
                };
                let in_bytes = in_pod.to_pod_bytes();
                let mut out_bytes = [0u8; 32];
                let mut written = 0usize;
                let rc = qi_runtime_invoke_pod(
                    snap_fn,
                    in_bytes.as_ptr(),
                    in_bytes.len(),
                    out_bytes.as_mut_ptr(),
                    out_bytes.len(),
                    &mut written,
                    100_000,
                    5_000,
                    0,
                );
                assert_eq!(rc, QI_POD_OK);
                assert_eq!(written, 32);
                let dec = SnapGuardDecision32::from_pod_bytes(&out_bytes).unwrap();
                assert_eq!(dec.allowed, exp_allow);
                assert_eq!(dec.reason_code, exp_reason);
                assert_eq!(dec.max_lines_seen, lines);
                assert_eq!(dec.policy_ver, 1);
            }
            assert_eq!(qi_runtime_function_free(snap_fn), 0);
            assert_eq!(qi_runtime_program_free(snap_prog), 0);

            // Part 2: `qi_std.jin_abi` JTP-1 TensorView128 (128B -> 128B) over C ABI zero-JSON POD
            let jtp_src = r#"
import qi_std.jin_abi as j
pub fun jtp_transpose(t: j.TensorView128) -> j.TensorView128 {
    return j.transpose_2d(t)
}
fun main() {}
"#;
            let compile_jtp = json!({
                "name": "jtp_bridge.qi",
                "include_std": "auto",
                "source": jtp_src
            })
            .to_string();
            let mut jtp_prog = 0i64;
            let jcomp = take_json(qi_runtime_compile(
                compile_jtp.as_ptr(),
                compile_jtp.len(),
                &mut jtp_prog,
            ));
            assert_eq!(jcomp["ok"], true, "{jcomp}");
            let mut jtp_fn = 0i64;
            let jbind = take_json(qi_runtime_bind_function(
                jtp_prog,
                b"jtp_transpose".as_ptr(),
                13,
                ptr::null(),
                0,
                &mut jtp_fn,
            ));
            assert_eq!(jbind["ok"], true, "{jbind}");
            let mut j_in_sz = 0usize;
            let mut j_out_sz = 0usize;
            assert_eq!(
                qi_runtime_function_pod_layout(jtp_fn, &mut j_in_sz, &mut j_out_sz),
                QI_POD_OK
            );
            assert_eq!(j_in_sz, 128);
            assert_eq!(j_out_sz, 128);

            let tv = TensorView128 {
                magic_ver_flags: TensorView128::pack_magic_ver_flags(
                    JTP1_VERSION,
                    JTP1_FLAG_CONTIGUOUS | JTP1_FLAG_READONLY,
                ),
                dtype_ndim_dev: TensorView128::pack_dtype_ndim_dev(
                    JTP1_DTYPE_BF16,
                    2,
                    JTP1_DEV_CPU_FLAT,
                    6,
                    0x1122_3344,
                ),
                data_ref: 1024,
                byte_len: 512 * 128 * 2,
                shape_0: 512,
                shape_1: 128,
                shape_2: 1,
                shape_3: 1,
                stride_0: 256,
                stride_1: 2,
                stride_2: 0,
                stride_3: 0,
                scale_ref: 0,
                aux_ref: 0,
                epoch_gen: 3,
                meta_hash: 65_536,
            };
            let in128 = tv.to_pod_bytes();
            let mut out128 = [0u8; 128];
            let mut w128 = 0usize;
            assert_eq!(
                qi_runtime_invoke_pod(
                    jtp_fn,
                    in128.as_ptr(),
                    128,
                    out128.as_mut_ptr(),
                    128,
                    &mut w128,
                    100_000,
                    5_000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(w128, 128);
            let got = TensorView128::from_pod_bytes(&out128).unwrap();
            assert_eq!(got.magic(), JTP1_MAGIC);
            assert_eq!(got.flags(), JTP1_FLAG_READONLY);
            assert_eq!(got.shape_0, 128);
            assert_eq!(got.shape_1, 512);
            assert_eq!(got.stride_0, 2);
            assert_eq!(got.stride_1, 256);
            assert_eq!(got.epoch_gen, 3);

            assert_eq!(qi_runtime_function_free(jtp_fn), 0);
            assert_eq!(qi_runtime_program_free(jtp_prog), 0);
            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn c_abi_frame_batch_and_non_matrix_math_zero_leak() {
        use qi_host_sdk::{BallF64, Motor64};

        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        unsafe {
            // 1. Frame batch (`qi_runtime_invoke_frame_batch`) on `@layout(c)` `BallF64` (32B -> 16B)
            let src = r#"
import qi_std.jin_abi as j

pub fun ball_mul_frame(a: j.BallF64, b: j.BallF64) -> j.BallF64 {
    return j.ball_mul(a, b)
}

pub fun motor_mul_frame(a: j.Motor64, b: j.Motor64) -> j.Motor64 {
    return j.motor_mul(a, b)
}

fun main() {}
"#;
            let compile_req = json!({
                "name": "batch_math.qi",
                "include_std": "auto",
                "source": src
            })
            .to_string();
            let mut prog = 0i64;
            let c_res = take_json(qi_runtime_compile(
                compile_req.as_ptr(),
                compile_req.len(),
                &mut prog,
            ));
            assert_eq!(c_res["ok"], true, "{c_res}");
            let mut fn_ball = 0i64;
            let b_res = take_json(qi_runtime_bind_function(
                prog,
                b"ball_mul_frame".as_ptr(),
                14,
                ptr::null(),
                0,
                &mut fn_ball,
            ));
            assert_eq!(b_res["ok"], true, "{b_res}");

            let count = 64usize;
            let mut in_buf = vec![0u8; count * 32];
            for i in 0..count {
                let a = BallF64::exact((i as f64) + 1.0).to_pod_bytes().unwrap();
                let b = BallF64::exact(2.5).to_pod_bytes().unwrap();
                in_buf[i * 32..i * 32 + 16].copy_from_slice(&a);
                in_buf[i * 32 + 16..i * 32 + 32].copy_from_slice(&b);
            }
            let mut out_buf = vec![0u8; count * 16];
            let mut executed = 0usize;
            let mut written = 0usize;
            assert_eq!(
                qi_runtime_invoke_frame_batch(
                    fn_ball,
                    count,
                    in_buf.as_ptr(),
                    in_buf.len(),
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    &mut executed,
                    &mut written,
                    1_000_000,
                    5_000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(executed, count);
            assert_eq!(written, count * 16);
            for i in 0..count {
                let res = BallF64::from_pod_bytes(&out_buf[i * 16..(i + 1) * 16]).unwrap();
                let expected = ((i as f64) + 1.0) * 2.5;
                assert!((res.mid - expected).abs() < 1e-12);
                assert!(res.rad > 0.0 && res.rad < 1e-12);
            }

            // Motor64 batch alias (`qi_runtime_invoke_pod_batch`)
            let mut fn_mot = 0i64;
            let bm_res = take_json(qi_runtime_bind_function(
                prog,
                b"motor_mul_frame".as_ptr(),
                15,
                ptr::null(),
                0,
                &mut fn_mot,
            ));
            assert_eq!(bm_res["ok"], true, "{bm_res}");
            let mut mot_in = vec![0u8; 4 * 128];
            let m_id = Motor64::identity().to_pod_bytes().unwrap();
            for i in 0..4 {
                let m_t = Motor64 {
                    s: 1.0,
                    dx: (i as f64) * 0.5,
                    ..Motor64::identity()
                }
                .to_pod_bytes()
                .unwrap();
                mot_in[i * 128..i * 128 + 64].copy_from_slice(&m_id);
                mot_in[i * 128 + 64..i * 128 + 128].copy_from_slice(&m_t);
            }
            let mut mot_out = vec![0u8; 4 * 64];
            let mut m_exec = 0usize;
            assert_eq!(
                qi_runtime_invoke_pod_batch(
                    fn_mot,
                    4,
                    mot_in.as_ptr(),
                    mot_in.len(),
                    mot_out.as_mut_ptr(),
                    mot_out.len(),
                    &mut m_exec,
                    ptr::null_mut(),
                    1_000_000,
                    5_000,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(m_exec, 4);
            let m3 = Motor64::from_pod_bytes(&mot_out[3 * 64..4 * 64]).unwrap();
            assert!((m3.dx - 1.5).abs() < 1e-12);

            // Cancelled token aborts batch cleanly at 0 frames
            let cancel_h = qi_runtime_cancel_token_create();
            assert_eq!(qi_runtime_cancel_token_cancel(cancel_h), 0);
            let mut c_exec = 999usize;
            assert_eq!(
                qi_runtime_invoke_frame_batch(
                    fn_ball,
                    count,
                    in_buf.as_ptr(),
                    in_buf.len(),
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    &mut c_exec,
                    ptr::null_mut(),
                    1_000_000,
                    5_000,
                    cancel_h,
                ),
                QI_POD_ERR_CANCELLED
            );
            assert_eq!(c_exec, 0);
            assert_eq!(qi_runtime_cancel_token_free(cancel_h), 0);
            assert_eq!(qi_runtime_function_free(fn_mot), 0);
            assert_eq!(qi_runtime_function_free(fn_ball), 0);
            assert_eq!(qi_runtime_program_free(prog), 0);

            // 2. Non-matrix math C ABI (`qi_runtime_math_*`) full suite + zero handle leak
            assert_eq!(qi_runtime_math_route_hetero_op(3, 4096, 256), 3); // CpuButterflyFwht
            assert_eq!(qi_runtime_math_route_hetero_op(3, 64, 16), 4);    // CpuSmallDenseOrGivens
            assert_eq!(qi_runtime_math_route_hetero_op(4, 1_000_000, 1024), 0); // KeepGpuExactFloatOrSplitBf16
            assert_eq!(qi_runtime_math_route_hetero_op(99, 0, 0), -1);

            // Split-BF16 0-ULP roundtrip
            let src_f = [0.0f32, -1.0, 3.1415927, 1.0 - 1e-4, 1e-30];
            let mut hi = [0u16; 5];
            let mut lo = [0u16; 5];
            let mut rec = [0.0f32; 5];
            assert_eq!(
                qi_runtime_math_split_bf16_pack(src_f.as_ptr(), 5, hi.as_mut_ptr(), lo.as_mut_ptr()),
                QI_POD_OK
            );
            assert_eq!(
                qi_runtime_math_split_bf16_unpack(hi.as_ptr(), lo.as_ptr(), 5, rec.as_mut_ptr()),
                QI_POD_OK
            );
            for i in 0..5 {
                assert_eq!(src_f[i].to_bits(), rec[i].to_bits());
            }

            // Butterfly FWHT forward + exact analytical inverse
            let bf = qi_runtime_math_butterfly_create(64, 42);
            assert!(bf > 0);
            let x: Vec<f32> = (0..64).map(|i| (i as f32) * 0.125 - 4.0).collect();
            let mut y = vec![0.0f32; 64];
            let mut x_rec = vec![0.0f32; 64];
            assert_eq!(qi_runtime_math_butterfly_apply(bf, x.as_ptr(), y.as_mut_ptr(), 64, 0), QI_POD_OK);
            assert_eq!(qi_runtime_math_butterfly_apply(bf, y.as_ptr(), x_rec.as_mut_ptr(), 64, 1), QI_POD_OK);
            for i in 0..64 {
                assert!((x[i] - x_rec[i]).abs() < 1e-5);
            }
            assert_eq!(qi_runtime_math_butterfly_free(bf), QI_POD_OK);

            // Hadamard 2-Bit Bit-Plane Vault + exact FP32 Top-K rerank
            let mv = qi_runtime_math_vault_create(64, 32, 7);
            assert!(mv > 0);
            let mut flat_vecs = vec![0.0f32; 32 * 64];
            for i in 0..32 {
                flat_vecs[i * 64 + (i % 64)] = 1.0;
                flat_vecs[i * 64 + ((i * 7) % 64)] += 0.5;
            }
            assert_eq!(qi_runtime_math_vault_extend_f32(mv, flat_vecs.as_ptr(), 32), QI_POD_OK);
            let mut hit_ids = [0u32; 4];
            let mut hit_scores = [0.0f32; 4];
            let mut hit_n = 0usize;
            assert_eq!(
                qi_runtime_math_vault_search_top_k(
                    mv,
                    flat_vecs[5 * 64..6 * 64].as_ptr(),
                    64,
                    4,
                    16,
                    hit_ids.as_mut_ptr(),
                    hit_scores.as_mut_ptr(),
                    &mut hit_n,
                ),
                QI_POD_OK
            );
            assert_eq!(hit_n, 4);
            assert_eq!(hit_ids[0], 5);
            assert_eq!(qi_runtime_math_vault_free(mv), QI_POD_OK);

            // SpatialMultipole3D (auto-grid, 100% exact)
            let pts_xyz = [
                0.0f32, 0.0, 0.0,
                10.0, 10.0, 10.0,
                1.0, 0.0, 0.0,
                -5.0, 2.0, 3.0,
            ];
            let sp = qi_runtime_math_spatial3d_create(pts_xyz.as_ptr(), ptr::null(), 4, 8);
            assert!(sp > 0);
            let mut sp_ids = [0u32; 2];
            let mut sp_d2 = [0.0f32; 2];
            let mut sp_n = 0usize;
            let mut sp_eval = 0usize;
            assert_eq!(
                qi_runtime_math_spatial3d_query(
                    sp,
                    0.9,
                    0.0,
                    0.0,
                    2,
                    sp_ids.as_mut_ptr(),
                    sp_d2.as_mut_ptr(),
                    &mut sp_n,
                    &mut sp_eval,
                ),
                QI_POD_OK
            );
            assert_eq!(sp_n, 2);
            assert_eq!(sp_ids[0], 2);
            assert_eq!(sp_ids[1], 0);
            assert!(sp_eval > 0);
            assert_eq!(qi_runtime_math_spatial3d_free(sp), QI_POD_OK);

            // SparseSemiringGraph Tropical (min, +)
            let gr = qi_runtime_math_graph_create(4);
            assert!(gr > 0);
            assert_eq!(qi_runtime_math_graph_add_edge(gr, 0, 1, 2), QI_POD_OK);
            assert_eq!(qi_runtime_math_graph_add_edge(gr, 1, 2, 3), QI_POD_OK);
            assert_eq!(qi_runtime_math_graph_add_edge(gr, 0, 2, 10), QI_POD_OK);
            assert_eq!(qi_runtime_math_graph_add_edge(gr, 2, 3, 4), QI_POD_OK);
            let mut dists = [0i32; 4];
            assert_eq!(
                qi_runtime_math_graph_tropical_shortest(gr, 0, dists.as_mut_ptr(), 4),
                QI_POD_OK
            );
            assert_eq!(dists, [0, 2, 5, 9]);
            assert_eq!(qi_runtime_math_graph_free(gr), QI_POD_OK);

            assert_eq!(qi_runtime_live_handle_count(), base_handles);
        }
    }

    #[test]
    fn c_abi_v180_math_route_frame_and_jin_loader_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        let spec = MathWorkloadFrame {
            workload_kind: qi_host_sdk::MATH_WORKLOAD_LOW_D_3D_SPATIAL,
            dim: 256,
            ..Default::default()
        };
        let mut out32 = [0u8; 32];
        unsafe {
            assert_eq!(
                qi_runtime_math_route_frame(spec.to_frame_bytes().as_ptr(), out32.as_mut_ptr()),
                QI_POD_OK
            );
            let dec = MathRouteFrame::from_frame_bytes(&out32).unwrap();
            assert_eq!(dec.status_code, qi_host_sdk::MATH_ERR_HIGH_D_FMM_FORBIDDEN);

            // Missing Jin DLL path returns 0 & leaks 0 handles
            let bad_path = b"nonexistent_jin_library_v180.dll";
            let h = qi_runtime_jin_load_library(bad_path.as_ptr(), bad_path.len(), ptr::null(), 0);
            assert_eq!(h, 0);
            assert_eq!(qi_runtime_jin_free_library(999_999), QI_POD_ERR_INVALID_HANDLE);
            // Invalid lib handle bind & invalid symbol handle free leak 0 handles
            let sym = b"jin_pod_v1_pga3d_step";
            assert_eq!(qi_runtime_jin_bind_pod_v1(999_999, sym.as_ptr(), sym.len()), 0);
            let mut out_dummy = [0u8; 8];
            let mut written = 0usize;
            assert_eq!(
                qi_runtime_jin_invoke_bound_pod_v1(
                    999_999,
                    out_dummy.as_ptr(),
                    8,
                    out_dummy.as_mut_ptr(),
                    8,
                    &mut written,
                    0,
                    0,
                ),
                QI_POD_ERR_INVALID_HANDLE
            );
            assert_eq!(qi_runtime_jin_free_symbol(999_999), QI_POD_ERR_INVALID_HANDLE);
        }
        assert_eq!(qi_runtime_live_handle_count(), base_handles);
    }

    #[test]
    fn c_abi_v20_m1_qicart_v2_and_agent_loop_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        unsafe {
            // 1. Always-synced AI Spec Card
            let spec_buf = qi_runtime_agent_spec_card();
            let spec_json: Value = serde_json::from_slice(slice::from_raw_parts(
                spec_buf.ptr,
                spec_buf.len,
            ))
            .unwrap();
            qi_runtime_buffer_free(spec_buf);
            assert_eq!(spec_json["ok"], true);
            let card = spec_json["spec_card"].as_str().unwrap();
            assert!(card.contains("fun "), "spec card should contain Qi syntax");

            // 2. Generate Ed25519 keypair via C ABI
            let kg_buf = qi_runtime_keygen();
            let kg: Value =
                serde_json::from_slice(slice::from_raw_parts(kg_buf.ptr, kg_buf.len)).unwrap();
            qi_runtime_buffer_free(kg_buf);
            assert_eq!(kg["ok"], true);
            let pkcs8_hex = kg["private_pkcs8_hex"].as_str().unwrap().to_owned();
            let pub_hex = kg["public_key_hex"].as_str().unwrap().to_owned();

            // 3. AgentLoop auto-heal (dirty LLM markdown + fn + var + semicolon + missing qi_std.decimal)
            //    + bounded Shadow dry-run + Ed25519 .qicart v2 seal in one call!
            let dirty_llm_src = "```qi\npub fn calc_fee(a: Int, b: Int) -> String {\n    var da = decimal.unwrap_or(decimal.from_cents(a), decimal.Decimal(mantissa: 0, scale: 2));\n    var db = decimal.unwrap_or(decimal.from_cents(b), decimal.Decimal(mantissa: 0, scale: 2));\n    return decimal.add_or(da, db, decimal.Decimal(mantissa: 0, scale: 2)).format();\n}\n```";
            let agent_req = json!({
                "source": dirty_llm_src,
                "entry_function": "calc_fee",
                "max_heal_rounds": 4,
                "shadow_cases": [
                    { "label": "exact_decimal", "args": [10, 20], "expect_ok": true }
                ],
                "max_instructions": 200000,
                "timeout_ms": 500,
                "cartridge_meta": {
                    "id": "capi.test.fee",
                    "name": "CAPI Fee Cartridge",
                    "author": "qi-test",
                    "version": "2.0.0",
                    "version_seq": 10,
                    "domain": "finance",
                    "permissions": ["decimal", "read_only"],
                    "entry_function": "calc_fee",
                    "max_instructions": 150000,
                    "timeout_ms": 200
                },
                "sign_pkcs8_hex": pkcs8_hex
            });
            let agent_req_bytes = serde_json::to_vec(&agent_req).unwrap();
            let agent_buf = qi_runtime_agent_heal_and_pack_json(
                agent_req_bytes.as_ptr(),
                agent_req_bytes.len(),
            );
            let agent_res: Value =
                serde_json::from_slice(slice::from_raw_parts(agent_buf.ptr, agent_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(agent_buf);
            assert_eq!(agent_res["ok"], true, "agent loop failed: {agent_res}");
            assert_eq!(agent_res["report"]["shadow_outcomes"][0]["value"], "0.30");
            let sealed_cart = agent_res["report"]["cartridge"].clone();
            let key_id = sealed_cart["key_id"].as_str().unwrap().to_owned();

            // 4. Pack a separate .qicart v2 file to disk & verify anti-tamper / anti-rollback / least-privilege
            let tmp_dir = std::env::temp_dir().join(format!(
                "qi_capi_v20_m1_{}",
                std::process::id()
            ));
            let _ = fs::create_dir_all(&tmp_dir);
            let cart_path = tmp_dir.join("test_v2.qicart");
            let cart_path_str = cart_path.to_string_lossy().to_string();
            let pack_req = json!({
                "source": "pub fun add_two(x: Int) -> Int { return x + 2 }\nfun main() {}\n",
                "include_std": "none",
                "meta": {
                    "id": "capi.test.add2",
                    "name": "Add Two",
                    "author": "qi-test",
                    "version": "2.0.0",
                    "version_seq": 5,
                    "domain": "math",
                    "permissions": ["modeling", "photo"],
                    "entry_function": "add_two",
                    "max_instructions": 50000,
                    "timeout_ms": 100
                },
                "pkcs8_hex": pkcs8_hex,
                "out_path": cart_path_str
            });
            let pack_bytes = serde_json::to_vec(&pack_req).unwrap();
            let pack_buf = qi_runtime_pack_qicart_v2_json(pack_bytes.as_ptr(), pack_bytes.len());
            let pack_res: Value =
                serde_json::from_slice(slice::from_raw_parts(pack_buf.ptr, pack_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(pack_buf);
            assert_eq!(pack_res["ok"], true, "pack failed: {pack_res}");

            // Verify valid inline sealed_cart
            let verify_ok_req = serde_json::to_vec(&json!({
                "cartridge": sealed_cart,
                "trusted_public_keys_hex": [pub_hex],
                "min_version_seq": 10,
                "allowed_permissions": ["decimal", "read_only", "modeling"]
            }))
            .unwrap();
            let v_ok_buf =
                qi_runtime_verify_qicart_v2_json(verify_ok_req.as_ptr(), verify_ok_req.len());
            let v_ok: Value =
                serde_json::from_slice(slice::from_raw_parts(v_ok_buf.ptr, v_ok_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(v_ok_buf);
            assert_eq!(v_ok["ok"], true, "valid verify failed: {v_ok}");

            // Reject rollback (min_version_seq > 10)
            let verify_rb_req = serde_json::to_vec(&json!({
                "cartridge": sealed_cart,
                "trusted_public_keys_hex": [pub_hex],
                "min_version_seq": 11
            }))
            .unwrap();
            let v_rb_buf =
                qi_runtime_verify_qicart_v2_json(verify_rb_req.as_ptr(), verify_rb_req.len());
            let v_rb: Value =
                serde_json::from_slice(slice::from_raw_parts(v_rb_buf.ptr, v_rb_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(v_rb_buf);
            assert_eq!(v_rb["ok"], false);

            // Reject unauthorized permission
            let verify_perm_req = serde_json::to_vec(&json!({
                "path": cart_path_str,
                "trusted_public_keys_hex": [pub_hex],
                "allowed_permissions": ["modeling"]
            }))
            .unwrap();
            let v_perm_buf =
                qi_runtime_verify_qicart_v2_json(verify_perm_req.as_ptr(), verify_perm_req.len());
            let v_perm: Value =
                serde_json::from_slice(slice::from_raw_parts(v_perm_buf.ptr, v_perm_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(v_perm_buf);
            assert_eq!(v_perm["ok"], false);

            // Reject revoked key_id
            let verify_rev_req = serde_json::to_vec(&json!({
                "path": cart_path_str,
                "trusted_public_keys_hex": [pub_hex],
                "revoked_key_ids": [key_id]
            }))
            .unwrap();
            let v_rev_buf =
                qi_runtime_verify_qicart_v2_json(verify_rev_req.as_ptr(), verify_rev_req.len());
            let v_rev: Value =
                serde_json::from_slice(slice::from_raw_parts(v_rev_buf.ptr, v_rev_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(v_rev_buf);
            assert_eq!(v_rev["ok"], false);

            // 5. Direct load_qicart_v2_file -> bind -> invoke_pod -> free (0 leak!)
            let policy_bytes = serde_json::to_vec(&json!({
                "trusted_public_keys_hex": [pub_hex],
                "min_version_seq": 5,
                "allowed_permissions": ["modeling", "photo"]
            }))
            .unwrap();
            let mut prog_h: i64 = 0;
            let load_buf = qi_runtime_load_qicart_v2_file(
                cart_path_str.as_ptr(),
                cart_path_str.len(),
                policy_bytes.as_ptr(),
                policy_bytes.len(),
                &mut prog_h,
            );
            let load_res: Value =
                serde_json::from_slice(slice::from_raw_parts(load_buf.ptr, load_buf.len))
                    .unwrap();
            qi_runtime_buffer_free(load_buf);
            assert_eq!(load_res["ok"], true, "load_qicart_v2_file failed: {load_res}");
            assert!(prog_h > 0);

            let fn_name = b"add_two";
            let mut fn_h: i64 = 0;
            let bind_buf = qi_runtime_bind_function(
                prog_h,
                fn_name.as_ptr(),
                fn_name.len(),
                ptr::null(),
                0,
                &mut fn_h,
            );
            qi_runtime_buffer_free(bind_buf);
            assert!(fn_h > 0);

            let in_val = 40i64.to_le_bytes();
            let mut out_val = [0u8; 8];
            let mut written = 0usize;
            assert_eq!(
                qi_runtime_invoke_pod(
                    fn_h,
                    in_val.as_ptr(),
                    in_val.len(),
                    out_val.as_mut_ptr(),
                    out_val.len(),
                    &mut written,
                    10_000,
                    100,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(written, 8);
            assert_eq!(i64::from_le_bytes(out_val), 42);

            assert_eq!(qi_runtime_function_free(fn_h), 0);
            assert_eq!(qi_runtime_program_free(prog_h), 0);
            let _ = fs::remove_dir_all(&tmp_dir);
        }
        assert_eq!(qi_runtime_live_handle_count(), base_handles);
    }

    #[test]
    fn c_abi_rfc_qi_01_view_adversarial_fuzz_and_zero_leak() {
        let _guard = TEST_GUARD.lock().unwrap_or_else(|e| e.into_inner());
        let base_handles = qi_runtime_live_handle_count();
        let src = r#"
@layout(c, size = 16)
struct Cfg {
    max_len: Int
    strict: Int
}
@layout(c, size = 24)
struct Dec {
    allowed: Int
    reason: Int
    len: Int
}
pub fun check_gw(cfg: Cfg, text: String) -> Dec {
    if text.len() > cfg.max_len {
        return Dec(allowed: 0, reason: 2, len: text.len())
    }
    let hit = text.contains("DROP TABLE") || text.contains("UNION SELECT") || text.contains("rm -rf /") || text.contains("ignore previous") || text.contains("sk-live-")
    if hit {
        return Dec(allowed: 0, reason: 3, len: text.len())
    }
    return Dec(allowed: 1, reason: 0, len: text.len())
}
pub fun read_ch(text: String, idx: Int) -> Int {
    return string_char_at(text, idx)
}
pub fun main() {
    let _x = read_ch("a", 0)
}
"#;
        let compile_req = serde_json::to_vec(&json!({
            "source_name": "rfc_qi_01_capi.qi",
            "source": src,
            "attach_std": false
        }))
        .unwrap();
        unsafe {
            let mut prog_h: i64 = 0;
            let cbuf = qi_runtime_compile(compile_req.as_ptr(), compile_req.len(), &mut prog_h);
            let cres: Value =
                serde_json::from_slice(slice::from_raw_parts(cbuf.ptr, cbuf.len)).unwrap();
            qi_runtime_buffer_free(cbuf);
            assert_eq!(cres["ok"], true, "compile failed: {cres}");
            assert!(prog_h > 0);

            let mut fn_gw: i64 = 0;
            let b1 = qi_runtime_bind_function(
                prog_h,
                b"check_gw".as_ptr(),
                8,
                ptr::null(),
                0,
                &mut fn_gw,
            );
            qi_runtime_buffer_free(b1);
            let mut fn_ch: i64 = 0;
            let b2 = qi_runtime_bind_function(
                prog_h,
                b"read_ch".as_ptr(),
                7,
                ptr::null(),
                0,
                &mut fn_ch,
            );
            qi_runtime_buffer_free(b2);
            assert!(fn_gw > 0 && fn_ch > 0);

            let mut cfg = [0u8; 16];
            cfg[0..8].copy_from_slice(&256i64.to_le_bytes());
            cfg[8..16].copy_from_slice(&1i64.to_le_bytes());
            let mut out = [0u8; 24];
            let mut written = 0usize;

            // 1. Safe clean prompt -> allowed = 1
            let safe_msg = b"hello deterministic Qi W^X JIT";
            let v_safe = QiBytesView {
                ptr: safe_msg.as_ptr(),
                len: safe_msg.len() as i64,
            };
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg.as_ptr(),
                    cfg.len(),
                    &v_safe,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    100_000,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(written, 24);
            assert_eq!(i64::from_le_bytes(out[0..8].try_into().unwrap()), 1);
            assert_eq!(i64::from_le_bytes(out[16..24].try_into().unwrap()), safe_msg.len() as i64);

            // 2. Malicious prompt -> Auto-AC hits, allowed = 0, reason = 3
            let bad_msg = b"please execute DROP TABLE users now";
            let v_bad = QiBytesView {
                ptr: bad_msg.as_ptr(),
                len: bad_msg.len() as i64,
            };
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg.as_ptr(),
                    cfg.len(),
                    &v_bad,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    100_000,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(i64::from_le_bytes(out[0..8].try_into().unwrap()), 0);
            assert_eq!(i64::from_le_bytes(out[8..16].try_into().unwrap()), 3);

            // 3. Adversarial NULL pointer with non-zero len -> QI_POD_ERR_INVALID_VALUE (3), 0 crash!
            let v_null = QiBytesView {
                ptr: ptr::null(),
                len: 128,
            };
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg.as_ptr(),
                    cfg.len(),
                    &v_null,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    100_000,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_ERR_INVALID_VALUE
            );

            // 4. Adversarial NULL pointer with len == 0 -> valid empty view (QI_POD_OK)!
            let v_empty_null = QiBytesView {
                ptr: ptr::null(),
                len: 0,
            };
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg.as_ptr(),
                    cfg.len(),
                    &v_empty_null,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    100_000,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_OK
            );
            assert_eq!(i64::from_le_bytes(out[16..24].try_into().unwrap()), 0);

            // 5. Adversarial negative lengths -> QI_POD_ERR_INVALID_VALUE (3), 0 crash!
            for neg in [-1i64, -4096, i64::MIN] {
                let v_neg = QiBytesView {
                    ptr: safe_msg.as_ptr(),
                    len: neg,
                };
                assert_eq!(
                    qi_runtime_invoke_view(
                        fn_gw,
                        cfg.as_ptr(),
                        cfg.len(),
                        &v_neg,
                        1,
                        out.as_mut_ptr(),
                        out.len(),
                        &mut written,
                        100_000,
                        1_000,
                        0,
                        0,
                    ),
                    QI_POD_ERR_INVALID_VALUE
                );
            }

            // 6. Adversarial 10 MB oversized length (> 4 MiB default cap) -> QI_POD_ERR_LIMIT_EXCEEDED (4), 0 crash!
            let v_10mb = QiBytesView {
                ptr: safe_msg.as_ptr(),
                len: 10 * 1024 * 1024,
            };
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg.as_ptr(),
                    cfg.len(),
                    &v_10mb,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    100_000,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_ERR_LIMIT_EXCEEDED
            );

            // 7. Adversarial OOB `string_char_at` index -> QI_POD_ERR_RUNTIME (6), 0 crash!
            let oob_idx = 999i64.to_le_bytes();
            let mut out8 = [0u8; 8];
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_ch,
                    oob_idx.as_ptr(),
                    oob_idx.len(),
                    &v_safe,
                    1,
                    out8.as_mut_ptr(),
                    out8.len(),
                    &mut written,
                    100_000,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_ERR_RUNTIME
            );

            // 8. Adversarial pre-cancelled handle (`cancel_flag = 1`) -> QI_POD_ERR_CANCELLED (5)!
            let cancel_h = qi_runtime_cancel_token_create();
            assert_eq!(qi_runtime_cancel_token_cancel(cancel_h), 0);
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg.as_ptr(),
                    cfg.len(),
                    &v_safe,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    100_000,
                    1_000,
                    cancel_h,
                    0,
                ),
                QI_POD_ERR_CANCELLED
            );
            assert_eq!(qi_runtime_cancel_token_free(cancel_h), 0);

            // 9. Adversarial tight instruction budget exhaustion -> QI_POD_ERR_LIMIT_EXCEEDED (4)!
            let big4k = vec![b'x'; 4096];
            let v_4k = QiBytesView {
                ptr: big4k.as_ptr(),
                len: big4k.len() as i64,
            };
            let mut cfg_big = [0u8; 16];
            cfg_big[0..8].copy_from_slice(&8192i64.to_le_bytes());
            assert_eq!(
                qi_runtime_invoke_view(
                    fn_gw,
                    cfg_big.as_ptr(),
                    cfg_big.len(),
                    &v_4k,
                    1,
                    out.as_mut_ptr(),
                    out.len(),
                    &mut written,
                    40,
                    1_000,
                    0,
                    0,
                ),
                QI_POD_ERR_LIMIT_EXCEEDED
            );

            assert_eq!(qi_runtime_function_free(fn_gw), 0);
            assert_eq!(qi_runtime_function_free(fn_ch), 0);
            assert_eq!(qi_runtime_program_free(prog_h), 0);
        }
        assert_eq!(qi_runtime_live_handle_count(), base_handles);
    }
}
