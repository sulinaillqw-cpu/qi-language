//! JNI transport for the same inspection core used by Windows.
use std::sync::OnceLock;

use jni::{
    errors::ThrowRuntimeExAndDefault,
    objects::{JByteArray, JObject},
    sys::jlong,
    Env, EnvUnowned,
};
use qi_inspection_core::{
    codec,
    session::{PollResult, SessionConfig, SessionHandle, SessionRegistry},
    OperationLimits,
};
use serde_json::json;

static REGISTRY: OnceLock<SessionRegistry> = OnceLock::new();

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
        failure(error)
    }
}
type NativeResult<T> = Result<T, NativeError>;

fn registry() -> &'static SessionRegistry {
    REGISTRY.get_or_init(SessionRegistry::default)
}

fn failure(error: impl std::fmt::Debug) -> NativeError {
    NativeError(format!("{error:?}"))
}

fn bytes(env: &mut Env<'_>, input: &JByteArray<'_>, maximum: usize) -> NativeResult<Vec<u8>> {
    if input.len(env).map_err(failure)? > maximum {
        return Err(NativeError("native input exceeds byte limit".into()));
    }
    env.convert_byte_array(input).map_err(failure)
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_inspection_NativeBridge_create<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    directory: JByteArray<'caller>,
) -> jlong {
    unowned
        .with_env(|env| -> NativeResult<jlong> {
            let directory = String::from_utf8(bytes(env, &directory, 32_768)?).map_err(failure)?;
            let handle = registry()
                .create(SessionConfig::new(directory))
                .map_err(failure)?;
            Ok(handle.0)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_inspection_NativeBridge_submit<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    envelope: JByteArray<'caller>,
    attachment: JByteArray<'caller>,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let envelope = bytes(env, &envelope, 20 * 1024 * 1024)?;
            let attachment = bytes(env, &attachment, 16 * 1024 * 1024)?;
            if envelope.len().saturating_add(attachment.len()) > 20 * 1024 * 1024 {
                return Err(NativeError(
                    "native request exceeds total byte limit".into(),
                ));
            }
            let request =
                codec::decode_request(&envelope, &attachment, &OperationLimits::default())
                    .map_err(failure)?;
            let request_id = request.request_id;
            registry()
                .session(SessionHandle(handle))
                .map_err(failure)?
                .submit(request)
                .map_err(failure)?;
            let response = serde_json::to_vec(
                &json!({"protocol_version":1,"request_id":request_id,"outcome":"accepted"}),
            )
            .map_err(failure)?;
            env.byte_array_from_slice(&response).map_err(failure)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_inspection_NativeBridge_poll<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    request_id: jlong,
) -> JByteArray<'caller> {
    unowned.with_env(|env| -> NativeResult<JByteArray<'caller>> {
        let session = registry().session(SessionHandle(handle)).map_err(failure)?;
        let response = match session.poll(request_id) {
            PollResult::Completed(response) => codec::encode_response(&response, &OperationLimits::default()).map_err(failure)?,
            PollResult::Pending => serde_json::to_vec(&json!({"protocol_version":1,"request_id":request_id,"outcome":"pending"})).map_err(failure)?,
            PollResult::UnknownRequest => serde_json::to_vec(&json!({"protocol_version":1,"request_id":request_id,"outcome":"unknown_request"})).map_err(failure)?,
        };
        env.byte_array_from_slice(&response).map_err(failure)
    }).resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_inspection_NativeBridge_cancel<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
    request_id: jlong,
) -> JByteArray<'caller> {
    unowned
        .with_env(|env| -> NativeResult<JByteArray<'caller>> {
            let ack = registry()
                .session(SessionHandle(handle))
                .map_err(failure)?
                .cancel(request_id);
            let response = serde_json::to_vec(
                &json!({"protocol_version":1,"request_id":request_id,"outcome":format!("{ack:?}")}),
            )
            .map_err(failure)?;
            env.byte_array_from_slice(&response).map_err(failure)
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}

#[no_mangle]
pub extern "system" fn Java_dev_qi_inspection_NativeBridge_close<'caller>(
    mut unowned: EnvUnowned<'caller>,
    _this: JObject<'caller>,
    handle: jlong,
) {
    unowned
        .with_env(|_env| -> NativeResult<()> {
            registry().close(SessionHandle(handle)).map_err(failure)?;
            Ok(())
        })
        .resolve::<ThrowRuntimeExAndDefault>()
}
