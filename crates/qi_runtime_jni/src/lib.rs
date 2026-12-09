//! Thin audited JNI transport delegating directly to `qi_runtime_capi::api`
//! (zero unsafe blocks; `#[no_mangle]` ABI symbols only).

use jni::{
    errors::ThrowRuntimeExAndDefault,
    objects::{JByteArray, JObject},
    sys::{jint, jlong},
    Env, EnvUnowned,
};
use qi_runtime_capi::api;

const MAX_JNI_INPUT_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug)]
struct NativeError(String);

impl std::fmt::Display for NativeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for NativeError {}

impl From<jni::errors::Error> for NativeError {
    fn from(error: jni::errors::Error) -> Self {
        NativeError(format!("{error:?}"))
    }
}

type NativeResult<T> = Result<T, NativeError>;

fn read_bytes(env: &mut Env<'_>, input: &JByteArray<'_>) -> NativeResult<Vec<u8>> {
    if input.is_null() {
        return Ok(Vec::new());
    }
    if input.len(env)? > MAX_JNI_INPUT_BYTES {
        return Err(NativeError("JNI input exceeds 32 MiB limit".into()));
    }
    Ok(env.convert_byte_array(input)?)
}

fn json_bytes<'caller>(
    env: &mut Env<'caller>,
    value: &serde_json::Value,
) -> NativeResult<JByteArray<'caller>> {
    let encoded = serde_json::to_vec(value).map_err(|e| NativeError(e.to_string()))?;
    Ok(env.byte_array_from_slice(&encoded)?)
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_abiVersion<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
) -> jint {
    qi_runtime_capi::qi_runtime_abi_version() as jint
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_compile<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    req_json: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &req_json)?;
            let payload = match api::compile_json(&bytes) {
                Ok((_, v)) | Err(v) => v,
            };
            json_bytes(env, &payload)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_loadArtifact<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    artifact: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &artifact)?;
            let payload = match api::load_artifact_bytes(&bytes) {
                Ok((_, v)) | Err(v) => v,
            };
            json_bytes(env, &payload)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_bindFunction<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    program_handle: jlong,
    fn_name: JByteArray<'caller>,
    sig_json: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let name_bytes = read_bytes(env, &fn_name)?;
            let name = String::from_utf8(name_bytes)
                .map_err(|e| NativeError(format!("invalid UTF-8 function name: {e}")))?;
            let sig_bytes = read_bytes(env, &sig_json)?;
            let payload = match api::bind_function(program_handle, &name, &sig_bytes) {
                Ok((_, v)) | Err(v) => v,
            };
            json_bytes(env, &payload)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_createCancelToken<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
) -> jlong {
    api::cancel_token_create().unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_cancelToken<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    cancel_handle: jlong,
) -> jint {
    if api::cancel_token_cancel(cancel_handle).is_ok() {
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_isCancelled<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    cancel_handle: jlong,
) -> jint {
    match api::cancel_token_is_cancelled(cancel_handle) {
        Ok(true) => 1,
        Ok(false) => 0,
        Err(_) => -1,
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_freeCancelToken<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    cancel_handle: jlong,
) -> jint {
    if api::cancel_token_free(cancel_handle).is_ok() {
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_invoke<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    program_handle: jlong,
    fn_handle: jlong,
    args_json: JByteArray<'caller>,
    limits_json: JByteArray<'caller>,
    cancel_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let args = read_bytes(env, &args_json)?;
            let limits = read_bytes(env, &limits_json)?;
            let result = api::invoke(program_handle, fn_handle, &args, &limits, cancel_handle);
            json_bytes(env, &result)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_freeProgram<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    program_handle: jlong,
) -> jint {
    if api::program_free(program_handle).is_ok() {
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_freeFunction<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    fn_handle: jlong,
) -> jint {
    if api::function_free(fn_handle).is_ok() {
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_liveHandleCount<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
) -> jlong {
    api::live_handle_count() as jlong
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryCreate<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
) -> jlong {
    api::registry_create().unwrap_or(-1)
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryDeploy<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    req_json: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &req_json)?;
            json_bytes(env, &api::registry_deploy(registry_handle, &bytes))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryRollback<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    tenant_utf8: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &tenant_utf8)?;
            let tenant = String::from_utf8(bytes)
                .map_err(|e| NativeError(format!("invalid UTF-8 tenant: {e}")))?;
            json_bytes(env, &api::registry_rollback(registry_handle, &tenant))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryInvoke<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    req_json: JByteArray<'caller>,
    cancel_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &req_json)?;
            json_bytes(env, &api::registry_invoke(registry_handle, &bytes, cancel_handle))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryMetrics<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            json_bytes(env, &api::registry_metrics(registry_handle))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryAudits<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    limit: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let cap = usize::try_from(limit.max(0)).unwrap_or(100);
            json_bytes(env, &api::registry_audits(registry_handle, cap))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_compileToArtifact<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    req_json: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &req_json)?;
            json_bytes(env, &api::compile_to_artifact_json(&bytes))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registrySetPolicy<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    req_json: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &req_json)?;
            json_bytes(env, &api::registry_set_policy(registry_handle, &bytes))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_keygen<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            json_bytes(env, &api::keygen())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_signRule<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    req_json: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let bytes = read_bytes(env, &req_json)?;
            json_bytes(env, &api::sign_rule(&bytes))
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryFree<'caller>(
    _unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
) -> jint {
    if api::registry_free(registry_handle).is_ok() {
        0
    } else {
        1
    }
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_functionPodLayout<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    fn_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let mut out = [0u8; 12];
            match api::function_pod_layout(fn_handle) {
                Ok((in_b, out_b)) => {
                    out[0..4].copy_from_slice(&0i32.to_le_bytes());
                    out[4..8].copy_from_slice(&(in_b as u32).to_le_bytes());
                    out[8..12].copy_from_slice(&(out_b as u32).to_le_bytes());
                }
                Err(code) => {
                    out[0..4].copy_from_slice(&code.to_le_bytes());
                }
            }
            Ok(env.byte_array_from_slice(&out)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_invokePod<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    fn_handle: jlong,
    in_bytes: JByteArray<'caller>,
    out_cap: jint,
    max_instructions: jlong,
    timeout_ms: jlong,
    cancel_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let in_data = read_bytes(env, &in_bytes)?;
            let cap = usize::try_from(out_cap.max(0)).unwrap_or(0).min(MAX_JNI_INPUT_BYTES);
            let mut framed = vec![0u8; 1 + cap];
            match api::invoke_pod(
                fn_handle,
                &in_data,
                &mut framed[1..],
                max_instructions.max(0) as u64,
                timeout_ms.max(0) as u64,
                cancel_handle,
            ) {
                Ok(written) => {
                    framed[0] = 0;
                    framed.truncate(1 + written);
                }
                Err(code) => {
                    framed[0] = code as u8;
                    framed.truncate(1);
                }
            }
            Ok(env.byte_array_from_slice(&framed)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryInvokePod<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    tenant_bytes: JByteArray<'caller>,
    fn_name_bytes: JByteArray<'caller>,
    in_bytes: JByteArray<'caller>,
    out_cap: jint,
    max_instructions: jlong,
    timeout_ms: jlong,
    cancel_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let tenant_raw = read_bytes(env, &tenant_bytes)?;
            let fn_raw = read_bytes(env, &fn_name_bytes)?;
            let tenant = std::str::from_utf8(&tenant_raw)
                .map_err(|e| NativeError(format!("invalid UTF-8 tenant: {e}")))?;
            let fn_name = std::str::from_utf8(&fn_raw)
                .map_err(|e| NativeError(format!("invalid UTF-8 function name: {e}")))?;
            let in_data = read_bytes(env, &in_bytes)?;
            let cap = usize::try_from(out_cap.max(0)).unwrap_or(0).min(MAX_JNI_INPUT_BYTES);
            let mut framed = vec![0u8; 1 + cap];
            match api::registry_invoke_pod(
                registry_handle,
                tenant,
                fn_name,
                &in_data,
                &mut framed[1..],
                max_instructions.max(0) as u64,
                timeout_ms.max(0) as u64,
                cancel_handle,
            ) {
                Ok(written) => {
                    framed[0] = 0;
                    framed.truncate(1 + written);
                }
                Err(code) => {
                    framed[0] = code as u8;
                    framed.truncate(1);
                }
            }
            Ok(env.byte_array_from_slice(&framed)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_invokeBin<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    fn_handle: jlong,
    args_bin: JByteArray<'caller>,
    max_instructions: jlong,
    timeout_ms: jlong,
    cancel_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let args = read_bytes(env, &args_bin)?;
            let resp = api::invoke_bin(
                fn_handle,
                &args,
                max_instructions.max(0) as u64,
                timeout_ms.max(0) as u64,
                cancel_handle,
            );
            Ok(env.byte_array_from_slice(&resp)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_runtime_NativeBridge_registryInvokeBin<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    registry_handle: jlong,
    tenant_bytes: JByteArray<'caller>,
    fn_name_bytes: JByteArray<'caller>,
    args_bin: JByteArray<'caller>,
    max_instructions: jlong,
    timeout_ms: jlong,
    cancel_handle: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let tenant_raw = read_bytes(env, &tenant_bytes)?;
            let fn_raw = read_bytes(env, &fn_name_bytes)?;
            let tenant = std::str::from_utf8(&tenant_raw)
                .map_err(|e| NativeError(format!("invalid UTF-8 tenant: {e}")))?;
            let fn_name = std::str::from_utf8(&fn_raw)
                .map_err(|e| NativeError(format!("invalid UTF-8 function name: {e}")))?;
            let args = read_bytes(env, &args_bin)?;
            let resp = api::registry_invoke_bin(
                registry_handle,
                tenant,
                fn_name,
                &args,
                max_instructions.max(0) as u64,
                timeout_ms.max(0) as u64,
                cancel_handle,
            );
            Ok(env.byte_array_from_slice(&resp)?)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}
