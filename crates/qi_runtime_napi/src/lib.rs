//! Zero-dependency Node-API (N-API v6+) native bridge over `qi_runtime_capi::api`.
//!
//! Dynamically resolves `napi_*` symbols from the host `node` process at module
//! registration time (`GetModuleHandleA(NULL)` on Windows, `dlsym(RTLD_DEFAULT)`
//! on Unix), requiring no `node.lib`, `node-gyp`, or npm build toolchain.

use std::{
    ffi::{c_char, c_void, CStr},
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
    sync::OnceLock,
};

use qi_runtime_capi::api;
use serde_json::{json, Value};

type NapiEnv = *mut c_void;
type NapiValue = *mut c_void;
type NapiCallbackInfo = *mut c_void;
type NapiStatus = i32;
type NapiCallback = unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue;

const NAPI_OK: NapiStatus = 0;
const MAX_NAPI_BUFFER_BYTES: usize = 32 * 1024 * 1024;

#[cfg(windows)]
extern "system" {
    fn GetModuleHandleA(lp_module_name: *const c_char) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const c_char) -> *const c_void;
}

#[cfg(unix)]
extern "C" {
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *const c_void;
}

unsafe fn lookup_symbol(name: &'static CStr) -> *const c_void {
    #[cfg(windows)]
    {
        let module = GetModuleHandleA(ptr::null());
        if module.is_null() {
            return ptr::null();
        }
        GetProcAddress(module, name.as_ptr())
    }
    #[cfg(unix)]
    {
        // RTLD_DEFAULT is NULL on Linux/glibc and -2 on macOS
        #[cfg(target_os = "macos")]
        let default_handle = (-2isize) as *mut c_void;
        #[cfg(not(target_os = "macos"))]
        let default_handle = ptr::null_mut();
        dlsym(default_handle, name.as_ptr())
    }
}

struct NapiTable {
    create_function: unsafe extern "C" fn(NapiEnv, *const c_char, usize, NapiCallback, *mut c_void, *mut NapiValue) -> NapiStatus,
    set_named_property: unsafe extern "C" fn(NapiEnv, NapiValue, *const c_char, NapiValue) -> NapiStatus,
    get_cb_info: unsafe extern "C" fn(NapiEnv, NapiCallbackInfo, *mut usize, *mut NapiValue, *mut NapiValue, *mut *mut c_void) -> NapiStatus,
    is_buffer: unsafe extern "C" fn(NapiEnv, NapiValue, *mut bool) -> NapiStatus,
    get_buffer_info: unsafe extern "C" fn(NapiEnv, NapiValue, *mut *mut c_void, *mut usize) -> NapiStatus,
    create_buffer_copy: unsafe extern "C" fn(NapiEnv, usize, *const c_void, *mut *mut c_void, *mut NapiValue) -> NapiStatus,
    create_uint32: unsafe extern "C" fn(NapiEnv, u32, *mut NapiValue) -> NapiStatus,
    create_int32: unsafe extern "C" fn(NapiEnv, i32, *mut NapiValue) -> NapiStatus,
    get_value_uint32: unsafe extern "C" fn(NapiEnv, NapiValue, *mut u32) -> NapiStatus,
    create_bigint_int64: unsafe extern "C" fn(NapiEnv, i64, *mut NapiValue) -> NapiStatus,
    create_bigint_uint64: unsafe extern "C" fn(NapiEnv, u64, *mut NapiValue) -> NapiStatus,
    get_value_bigint_int64: unsafe extern "C" fn(NapiEnv, NapiValue, *mut i64, *mut bool) -> NapiStatus,
    throw_error: unsafe extern "C" fn(NapiEnv, *const c_char, *const c_char) -> NapiStatus,
    get_undefined: unsafe extern "C" fn(NapiEnv, *mut NapiValue) -> NapiStatus,
}

unsafe impl Send for NapiTable {}
unsafe impl Sync for NapiTable {}

static NAPI: OnceLock<Result<NapiTable, &'static str>> = OnceLock::new();

macro_rules! load_fn {
    ($sym:literal) => {{
        let ptr = lookup_symbol(CStr::from_bytes_with_nul_unchecked(concat!($sym, "\0").as_bytes()));
        if ptr.is_null() {
            return Err(concat!("missing Node-API symbol ", $sym));
        }
        std::mem::transmute(ptr)
    }};
}

unsafe fn napi() -> Result<&'static NapiTable, &'static str> {
    let entry = NAPI.get_or_init(|| -> Result<NapiTable, &'static str> {
        Ok(NapiTable {
            create_function: load_fn!("napi_create_function"),
            set_named_property: load_fn!("napi_set_named_property"),
            get_cb_info: load_fn!("napi_get_cb_info"),
            is_buffer: load_fn!("napi_is_buffer"),
            get_buffer_info: load_fn!("napi_get_buffer_info"),
            create_buffer_copy: load_fn!("napi_create_buffer_copy"),
            create_uint32: load_fn!("napi_create_uint32"),
            create_int32: load_fn!("napi_create_int32"),
            get_value_uint32: load_fn!("napi_get_value_uint32"),
            create_bigint_int64: load_fn!("napi_create_bigint_int64"),
            create_bigint_uint64: load_fn!("napi_create_bigint_uint64"),
            get_value_bigint_int64: load_fn!("napi_get_value_bigint_int64"),
            throw_error: load_fn!("napi_throw_error"),
            get_undefined: load_fn!("napi_get_undefined"),
        })
    });
    match entry {
        Ok(table) => Ok(table),
        Err(msg) => Err(*msg),
    }
}

unsafe fn undefined(env: NapiEnv, t: &NapiTable) -> NapiValue {
    let mut out = ptr::null_mut();
    let _ = (t.get_undefined)(env, &mut out);
    out
}

unsafe fn throw_msg(env: NapiEnv, t: &NapiTable, msg: &str) -> NapiValue {
    let mut bytes = msg.as_bytes().to_vec();
    bytes.retain(|&b| b != 0);
    bytes.push(0);
    let _ = (t.throw_error)(env, ptr::null(), bytes.as_ptr() as *const c_char);
    ptr::null_mut()
}

unsafe fn get_args<const N: usize>(
    env: NapiEnv,
    info: NapiCallbackInfo,
    t: &NapiTable,
) -> Result<[NapiValue; N], &'static str> {
    let mut argc = N;
    let mut argv = [ptr::null_mut(); N];
    if (t.get_cb_info)(env, info, &mut argc, argv.as_mut_ptr(), ptr::null_mut(), ptr::null_mut()) != NAPI_OK {
        return Err("napi_get_cb_info failed");
    }
    if argc < N {
        return Err("missing required arguments");
    }
    Ok(argv)
}

unsafe fn read_buf(env: NapiEnv, val: NapiValue, t: &NapiTable) -> Result<Vec<u8>, &'static str> {
    let mut is_buf = false;
    if (t.is_buffer)(env, val, &mut is_buf) != NAPI_OK || !is_buf {
        return Err("expected Node Buffer argument");
    }
    let mut ptr_data = ptr::null_mut();
    let mut len = 0usize;
    if (t.get_buffer_info)(env, val, &mut ptr_data, &mut len) != NAPI_OK {
        return Err("napi_get_buffer_info failed");
    }
    if len > MAX_NAPI_BUFFER_BYTES {
        return Err("buffer exceeds 32 MiB limit");
    }
    if len == 0 || ptr_data.is_null() {
        return Ok(Vec::new());
    }
    Ok(slice::from_raw_parts(ptr_data as *const u8, len).to_vec())
}

unsafe fn read_i64(env: NapiEnv, val: NapiValue, t: &NapiTable) -> Result<i64, &'static str> {
    let mut out = 0i64;
    let mut lossless = false;
    if (t.get_value_bigint_int64)(env, val, &mut out, &mut lossless) != NAPI_OK || !lossless {
        return Err("expected lossless BigInt handle");
    }
    Ok(out)
}

unsafe fn read_u32(env: NapiEnv, val: NapiValue, t: &NapiTable) -> Result<u32, &'static str> {
    let mut out = 0u32;
    if (t.get_value_uint32)(env, val, &mut out) != NAPI_OK {
        return Err("expected uint32 argument");
    }
    Ok(out)
}

unsafe fn raw_buf(env: NapiEnv, t: &NapiTable, bytes: &[u8]) -> NapiValue {
    let mut out = ptr::null_mut();
    let mut ignored = ptr::null_mut();
    let ptr_in = if bytes.is_empty() { ptr::null() } else { bytes.as_ptr() as *const c_void };
    if (t.create_buffer_copy)(env, bytes.len(), ptr_in, &mut ignored, &mut out) != NAPI_OK {
        return throw_msg(env, t, "failed to allocate return Buffer");
    }
    out
}

unsafe fn read_buf_mut_slice<'a>(
    env: NapiEnv,
    val: NapiValue,
    t: &NapiTable,
) -> Result<&'a mut [u8], &'static str> {
    let mut is_buf = false;
    if (t.is_buffer)(env, val, &mut is_buf) != NAPI_OK || !is_buf {
        return Err("expected Node Buffer argument");
    }
    let mut ptr_data = ptr::null_mut();
    let mut len = 0usize;
    if (t.get_buffer_info)(env, val, &mut ptr_data, &mut len) != NAPI_OK {
        return Err("napi_get_buffer_info failed");
    }
    if len > MAX_NAPI_BUFFER_BYTES {
        return Err("buffer exceeds 32 MiB limit");
    }
    if len == 0 || ptr_data.is_null() {
        return Ok(&mut []);
    }
    Ok(slice::from_raw_parts_mut(ptr_data as *mut u8, len))
}

unsafe fn json_buf(env: NapiEnv, t: &NapiTable, value: &Value) -> NapiValue {
    let bytes = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    raw_buf(env, t, &bytes)
}

unsafe fn wrap_cb<F>(env: NapiEnv, info: NapiCallbackInfo, f: F) -> NapiValue
where
    F: FnOnce(NapiEnv, NapiCallbackInfo, &NapiTable) -> Result<NapiValue, String>,
{
    let Ok(t) = napi() else {
        return ptr::null_mut();
    };
    let res = catch_unwind(AssertUnwindSafe(|| f(env, info, t)));
    match res {
        Ok(Ok(val)) => val,
        Ok(Err(msg)) => throw_msg(env, t, &msg),
        Err(_) => throw_msg(env, t, "panic inside qi_runtime_napi"),
    }
}

unsafe extern "C" fn cb_abi_version(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, _, t| {
        let mut out = ptr::null_mut();
        (t.create_uint32)(env, 1, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_live_handle_count(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, _, t| {
        let mut out = ptr::null_mut();
        (t.create_bigint_uint64)(env, api::live_handle_count(), &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_compile(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [arg0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let req = read_buf(env, arg0, t).map_err(str::to_owned)?;
        let val = match api::compile_json(&req) {
            Ok((_, v)) | Err(v) => v,
        };
        Ok(json_buf(env, t, &val))
    })
}

unsafe extern "C" fn cb_compile_to_artifact(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [arg0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let req = read_buf(env, arg0, t).map_err(str::to_owned)?;
        Ok(json_buf(env, t, &api::compile_to_artifact_json(&req)))
    })
}

unsafe extern "C" fn cb_load_artifact(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [arg0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let art = read_buf(env, arg0, t).map_err(str::to_owned)?;
        let val = match api::load_artifact_bytes(&art) {
            Ok((_, v)) | Err(v) => v,
        };
        Ok(json_buf(env, t, &val))
    })
}

unsafe extern "C" fn cb_bind_function(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2] = get_args::<3>(env, info, t).map_err(str::to_owned)?;
        let prog = read_i64(env, a0, t).map_err(str::to_owned)?;
        let name_bytes = read_buf(env, a1, t).map_err(str::to_owned)?;
        let sig_bytes = read_buf(env, a2, t).map_err(str::to_owned)?;
        let fn_name = String::from_utf8(name_bytes).map_err(|_| "fn_name must be UTF-8".to_owned())?;
        let val = match api::bind_function(prog, &fn_name, &sig_bytes) {
            Ok((_, v)) | Err(v) => v,
        };
        Ok(json_buf(env, t, &val))
    })
}

unsafe extern "C" fn cb_create_cancel_token(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, _, t| {
        let h = api::cancel_token_create().unwrap_or(-1);
        let mut out = ptr::null_mut();
        (t.create_bigint_int64)(env, h, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_cancel_token(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = if api::cancel_token_cancel(h).is_ok() { 0 } else { 1 };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_is_cancelled(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = match api::cancel_token_is_cancelled(h) {
            Ok(true) => 1,
            Ok(false) => 0,
            Err(_) => -1,
        };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_free_cancel_token(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = if api::cancel_token_free(h).is_ok() { 0 } else { 1 };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_invoke(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4] = get_args::<5>(env, info, t).map_err(str::to_owned)?;
        let prog = read_i64(env, a0, t).map_err(str::to_owned)?;
        let func = read_i64(env, a1, t).map_err(str::to_owned)?;
        let args = read_buf(env, a2, t).map_err(str::to_owned)?;
        let limits = read_buf(env, a3, t).map_err(str::to_owned)?;
        let cancel = read_i64(env, a4, t).map_err(str::to_owned)?;
        let val = api::invoke(prog, func, &args, &limits, cancel);
        Ok(json_buf(env, t, &val))
    })
}

unsafe extern "C" fn cb_free_program(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = if api::program_free(h).is_ok() { 0 } else { 1 };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_free_function(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = if api::function_free(h).is_ok() { 0 } else { 1 };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_registry_create(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, _, t| {
        let h = api::registry_create().unwrap_or(-1);
        let mut out = ptr::null_mut();
        (t.create_bigint_int64)(env, h, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_registry_deploy(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        let req = read_buf(env, a1, t).map_err(str::to_owned)?;
        Ok(json_buf(env, t, &api::registry_deploy(reg, &req)))
    })
}

unsafe extern "C" fn cb_registry_set_policy(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        let req = read_buf(env, a1, t).map_err(str::to_owned)?;
        Ok(json_buf(env, t, &api::registry_set_policy(reg, &req)))
    })
}

unsafe extern "C" fn cb_registry_rollback(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        let tenant_bytes = read_buf(env, a1, t).map_err(str::to_owned)?;
        let tenant = String::from_utf8(tenant_bytes).map_err(|_| "tenant must be UTF-8".to_owned())?;
        Ok(json_buf(env, t, &api::registry_rollback(reg, &tenant)))
    })
}

unsafe extern "C" fn cb_registry_invoke(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2] = get_args::<3>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        let req = read_buf(env, a1, t).map_err(str::to_owned)?;
        let cancel = read_i64(env, a2, t).map_err(str::to_owned)?;
        Ok(json_buf(env, t, &api::registry_invoke(reg, &req, cancel)))
    })
}

unsafe extern "C" fn cb_registry_metrics(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        Ok(json_buf(env, t, &api::registry_metrics(reg)))
    })
}

unsafe extern "C" fn cb_registry_audits(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        let limit = read_u32(env, a1, t).map_err(str::to_owned)? as usize;
        Ok(json_buf(env, t, &api::registry_audits(reg, limit)))
    })
}

unsafe extern "C" fn cb_registry_free(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let reg = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = if api::registry_free(reg).is_ok() { 0 } else { 1 };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_keygen(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, _, t| Ok(json_buf(env, t, &api::keygen())))
}

unsafe extern "C" fn cb_sign_rule(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let req = read_buf(env, a0, t).map_err(str::to_owned)?;
        let val = api::sign_rule(&req);
        if val.is_null() {
            return Ok(json_buf(env, t, &json!({"ok": false, "code": "SignFailed"})));
        }
        Ok(json_buf(env, t, &val))
    })
}

unsafe extern "C" fn cb_function_pod_layout(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let fn_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let mut out = [0u8; 12];
        match api::function_pod_layout(fn_h) {
            Ok((in_b, out_b)) => {
                out[0..4].copy_from_slice(&0i32.to_le_bytes());
                out[4..8].copy_from_slice(&(in_b as u32).to_le_bytes());
                out[8..12].copy_from_slice(&(out_b as u32).to_le_bytes());
            }
            Err(code) => {
                out[0..4].copy_from_slice(&code.to_le_bytes());
            }
        }
        Ok(raw_buf(env, t, &out))
    })
}

unsafe extern "C" fn cb_invoke_pod(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4, a5] = get_args::<6>(env, info, t).map_err(str::to_owned)?;
        let fn_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let in_buf = read_buf(env, a1, t).map_err(str::to_owned)?;
        let out_slice = read_buf_mut_slice(env, a2, t).map_err(str::to_owned)?;
        let max_ins = read_i64(env, a3, t).map_err(str::to_owned)?.max(0) as u64;
        let timeout_ms = read_i64(env, a4, t).map_err(str::to_owned)?.max(0) as u64;
        let cancel_h = read_i64(env, a5, t).map_err(str::to_owned)?;
        let rc = match api::invoke_pod(fn_h, &in_buf, out_slice, max_ins, timeout_ms, cancel_h) {
            Ok(_) => 0i32,
            Err(code) => code,
        };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_invoke_frame_batch(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4, a5, a6] = get_args::<7>(env, info, t).map_err(str::to_owned)?;
        let fn_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let count = read_u32(env, a1, t).map_err(str::to_owned)? as usize;

        let mut in_is_buf = false;
        if (t.is_buffer)(env, a2, &mut in_is_buf) != NAPI_OK || !in_is_buf {
            return Err("expected Node Buffer argument".to_owned());
        }
        let mut in_ptr = ptr::null_mut();
        let mut in_len = 0usize;
        if (t.get_buffer_info)(env, a2, &mut in_ptr, &mut in_len) != NAPI_OK {
            return Err("napi_get_buffer_info failed".to_owned());
        }
        if in_len > MAX_NAPI_BUFFER_BYTES {
            return Err("buffer exceeds 32 MiB limit".to_owned());
        }

        let out_slice = read_buf_mut_slice(env, a3, t).map_err(str::to_owned)?;
        let max_ins = read_i64(env, a4, t).map_err(str::to_owned)?.max(0) as u64;
        let timeout_ms = read_i64(env, a5, t).map_err(str::to_owned)?.max(0) as u64;
        let cancel_h = read_i64(env, a6, t).map_err(str::to_owned)?;

        // Check aliasing between `in_ptr` and `out_slice` before zero-copy borrow.
        let in_start = in_ptr as usize;
        let in_end = in_start.saturating_add(in_len);
        let out_start = out_slice.as_ptr() as usize;
        let out_end = out_start.saturating_add(out_slice.len());
        let overlaps = in_len > 0 && !out_slice.is_empty() && in_start < out_end && out_start < in_end;

        let owned_in;
        let in_slice: &[u8] = if in_len == 0 || in_ptr.is_null() {
            &[]
        } else if overlaps {
            owned_in = slice::from_raw_parts(in_ptr as *const u8, in_len).to_vec();
            &owned_in
        } else {
            slice::from_raw_parts(in_ptr as *const u8, in_len)
        };

        let rc = match api::invoke_frame_batch(
            fn_h, count, in_slice, out_slice, max_ins, timeout_ms, cancel_h,
        ) {
            Ok(_) => 0i32,
            Err((_, code)) => code,
        };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_registry_invoke_pod(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4, a5, a6, a7] = get_args::<8>(env, info, t).map_err(str::to_owned)?;
        let reg_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let tenant_b = read_buf(env, a1, t).map_err(str::to_owned)?;
        let fn_b = read_buf(env, a2, t).map_err(str::to_owned)?;
        let tenant = std::str::from_utf8(&tenant_b).map_err(|_| "tenant must be UTF-8".to_owned())?;
        let fn_name = std::str::from_utf8(&fn_b).map_err(|_| "fn_name must be UTF-8".to_owned())?;
        let in_buf = read_buf(env, a3, t).map_err(str::to_owned)?;
        let out_slice = read_buf_mut_slice(env, a4, t).map_err(str::to_owned)?;
        let max_ins = read_i64(env, a5, t).map_err(str::to_owned)?.max(0) as u64;
        let timeout_ms = read_i64(env, a6, t).map_err(str::to_owned)?.max(0) as u64;
        let cancel_h = read_i64(env, a7, t).map_err(str::to_owned)?;
        let rc = match api::registry_invoke_pod(
            reg_h, tenant, fn_name, &in_buf, out_slice, max_ins, timeout_ms, cancel_h,
        ) {
            Ok(_) => 0i32,
            Err(code) => code,
        };
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_invoke_bin(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4] = get_args::<5>(env, info, t).map_err(str::to_owned)?;
        let fn_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let args_bin = read_buf(env, a1, t).map_err(str::to_owned)?;
        let max_ins = read_i64(env, a2, t).map_err(str::to_owned)?.max(0) as u64;
        let timeout_ms = read_i64(env, a3, t).map_err(str::to_owned)?.max(0) as u64;
        let cancel_h = read_i64(env, a4, t).map_err(str::to_owned)?;
        let resp = api::invoke_bin(fn_h, &args_bin, max_ins, timeout_ms, cancel_h);
        Ok(raw_buf(env, t, &resp))
    })
}

unsafe extern "C" fn cb_registry_invoke_bin(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4, a5, a6] = get_args::<7>(env, info, t).map_err(str::to_owned)?;
        let reg_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let tenant_b = read_buf(env, a1, t).map_err(str::to_owned)?;
        let fn_b = read_buf(env, a2, t).map_err(str::to_owned)?;
        let tenant = std::str::from_utf8(&tenant_b).map_err(|_| "tenant must be UTF-8".to_owned())?;
        let fn_name = std::str::from_utf8(&fn_b).map_err(|_| "fn_name must be UTF-8".to_owned())?;
        let args_bin = read_buf(env, a3, t).map_err(str::to_owned)?;
        let max_ins = read_i64(env, a4, t).map_err(str::to_owned)?.max(0) as u64;
        let timeout_ms = read_i64(env, a5, t).map_err(str::to_owned)?.max(0) as u64;
        let cancel_h = read_i64(env, a6, t).map_err(str::to_owned)?;
        let resp = api::registry_invoke_bin(
            reg_h, tenant, fn_name, &args_bin, max_ins, timeout_ms, cancel_h,
        );
        Ok(raw_buf(env, t, &resp))
    })
}

unsafe extern "C" fn cb_math_route_frame(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let in_buf = read_buf(env, a0, t).map_err(str::to_owned)?;
        let out_slice = read_buf_mut_slice(env, a1, t).map_err(str::to_owned)?;
        let rc = api::math_route_frame(&in_buf, out_slice);
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_jin_load_library(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let path_b = read_buf(env, a0, t).map_err(str::to_owned)?;
        let sha_b = read_buf(env, a1, t).map_err(str::to_owned)?;
        let path_str = std::str::from_utf8(&path_b).map_err(|_| "path must be UTF-8".to_owned())?;
        let sha_opt = if sha_b.is_empty() {
            None
        } else {
            Some(std::str::from_utf8(&sha_b).map_err(|_| "sha256 must be UTF-8".to_owned())?)
        };
        let handle = api::jin_load_library(path_str, sha_opt);
        let mut out = ptr::null_mut();
        (t.create_bigint_int64)(env, handle, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_jin_contract_sha256(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let lib_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        match api::jin_contract_sha256(lib_h) {
            Ok(bytes) => Ok(raw_buf(env, t, &bytes)),
            Err(_) => Ok(raw_buf(env, t, &[])),
        }
    })
}

unsafe extern "C" fn cb_jin_free_library(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let lib_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = api::jin_free_library(lib_h);
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_jin_bind_pod_v1(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1] = get_args::<2>(env, info, t).map_err(str::to_owned)?;
        let lib_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let sym_b = read_buf(env, a1, t).map_err(str::to_owned)?;
        let sym_str = std::str::from_utf8(&sym_b).map_err(|_| "symbol must be UTF-8".to_owned())?;
        let handle = api::jin_bind_pod_v1(lib_h, sym_str);
        let mut out = ptr::null_mut();
        (t.create_bigint_int64)(env, handle, &mut out);
        Ok(out)
    })
}

unsafe extern "C" fn cb_jin_invoke_bound_pod_v1(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0, a1, a2, a3, a4] = get_args::<5>(env, info, t).map_err(str::to_owned)?;
        let sym_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let in_buf = read_buf(env, a1, t).map_err(str::to_owned)?;
        let out_slice = read_buf_mut_slice(env, a2, t).map_err(str::to_owned)?;
        let cancel_h = read_i64(env, a3, t).map_err(str::to_owned)?;
        let timeout_ms = read_i64(env, a4, t).map_err(str::to_owned)?.max(0) as u64;
        let mut resp = [0u8; 8];
        match api::jin_invoke_bound_pod_v1(sym_h, &in_buf, out_slice, cancel_h, timeout_ms) {
            Ok(written) => {
                resp[0..4].copy_from_slice(&0i32.to_le_bytes());
                resp[4..8].copy_from_slice(&(written as u32).to_le_bytes());
            }
            Err(code) => {
                resp[0..4].copy_from_slice(&code.to_le_bytes());
            }
        }
        Ok(raw_buf(env, t, &resp))
    })
}

unsafe extern "C" fn cb_jin_free_symbol(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
    wrap_cb(env, info, |env, info, t| {
        let [a0] = get_args::<1>(env, info, t).map_err(str::to_owned)?;
        let sym_h = read_i64(env, a0, t).map_err(str::to_owned)?;
        let rc = api::jin_free_symbol(sym_h);
        let mut out = ptr::null_mut();
        (t.create_int32)(env, rc, &mut out);
        Ok(out)
    })
}

unsafe fn export_fn(env: NapiEnv, exports: NapiValue, t: &NapiTable, name: &CStr, cb: NapiCallback) {
    let mut fn_val = ptr::null_mut();
    if (t.create_function)(env, name.as_ptr(), usize::MAX, cb, ptr::null_mut(), &mut fn_val) == NAPI_OK {
        let _ = (t.set_named_property)(env, exports, name.as_ptr(), fn_val);
    }
}

/// Official Node-API module registration symbol invoked by `process.dlopen`.
///
/// # Safety
/// Called directly by Node.js with a valid `napi_env` and `exports` object.
#[no_mangle]
pub unsafe extern "C" fn napi_register_module_v1(env: NapiEnv, exports: NapiValue) -> NapiValue {
    let Ok(t) = napi() else {
        return exports;
    };
    let entries: &[(&[u8], NapiCallback)] = &[
        (b"abiVersion\0", cb_abi_version),
        (b"liveHandleCount\0", cb_live_handle_count),
        (b"compile\0", cb_compile),
        (b"compileToArtifact\0", cb_compile_to_artifact),
        (b"loadArtifact\0", cb_load_artifact),
        (b"bindFunction\0", cb_bind_function),
        (b"createCancelToken\0", cb_create_cancel_token),
        (b"cancelToken\0", cb_cancel_token),
        (b"isCancelled\0", cb_is_cancelled),
        (b"freeCancelToken\0", cb_free_cancel_token),
        (b"invoke\0", cb_invoke),
        (b"freeProgram\0", cb_free_program),
        (b"freeFunction\0", cb_free_function),
        (b"registryCreate\0", cb_registry_create),
        (b"registryDeploy\0", cb_registry_deploy),
        (b"registrySetPolicy\0", cb_registry_set_policy),
        (b"registryRollback\0", cb_registry_rollback),
        (b"registryInvoke\0", cb_registry_invoke),
        (b"registryMetrics\0", cb_registry_metrics),
        (b"registryAudits\0", cb_registry_audits),
        (b"registryFree\0", cb_registry_free),
        (b"keygen\0", cb_keygen),
        (b"signRule\0", cb_sign_rule),
        (b"functionPodLayout\0", cb_function_pod_layout),
        (b"invokePod\0", cb_invoke_pod),
        (b"invokeFrameBatch\0", cb_invoke_frame_batch),
        (b"invokePodBatch\0", cb_invoke_frame_batch),
        (b"registryInvokePod\0", cb_registry_invoke_pod),
        (b"invokeBin\0", cb_invoke_bin),
        (b"registryInvokeBin\0", cb_registry_invoke_bin),
        (b"mathRouteFrame\0", cb_math_route_frame),
        (b"jinLoadLibrary\0", cb_jin_load_library),
        (b"jinContractSha256\0", cb_jin_contract_sha256),
        (b"jinFreeLibrary\0", cb_jin_free_library),
        (b"jinBindPodV1\0", cb_jin_bind_pod_v1),
        (b"jinInvokeBoundPodV1\0", cb_jin_invoke_bound_pod_v1),
        (b"jinFreeSymbol\0", cb_jin_free_symbol),
    ];
    for &(name_bytes, cb) in entries {
        let cname = CStr::from_bytes_with_nul_unchecked(name_bytes);
        export_fn(env, exports, t, cname, cb);
    }
    let _ = undefined;
    exports
}
