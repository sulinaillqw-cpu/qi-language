//! C ABI transport for Apple (macOS / iOS / iPadOS) hosts sharing the exact
//! same `qi_inspection_core` Qi business rules and SQLite session engine used
//! on Windows and Android.

use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    ptr, slice,
    sync::OnceLock,
};

use qi_inspection_core::{
    codec,
    session::{PollResult, SessionConfig, SessionHandle, SessionRegistry},
    OperationLimits,
};
use serde_json::json;

const ABI_VERSION: u32 = 1;
const MAX_DIRECTORY_BYTES: usize = 32_768;
const MAX_ENVELOPE_BYTES: usize = 20 * 1024 * 1024;
const MAX_ATTACHMENT_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 20 * 1024 * 1024;

static REGISTRY: OnceLock<SessionRegistry> = OnceLock::new();

fn registry() -> &'static SessionRegistry {
    REGISTRY.get_or_init(SessionRegistry::default)
}

/// Owned UTF-8 JSON buffer returned across the C ABI boundary.
#[repr(C)]
#[derive(Debug)]
pub struct QiByteBuffer {
    pub ptr: *mut u8,
    pub len: usize,
    pub cap: usize,
}

impl QiByteBuffer {
    fn empty() -> Self {
        Self {
            ptr: ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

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

    fn error_json(code: &str, message: impl std::fmt::Display) -> Self {
        let payload = serde_json::to_vec(&json!({
            "protocol_version": 1,
            "outcome": "error",
            "code": code,
            "message": message.to_string(),
        }))
        .unwrap_or_else(|_| b"{\"protocol_version\":1,\"outcome\":\"error\"}".to_vec());
        Self::from_vec(payload)
    }
}

unsafe fn read_slice<'a>(ptr: *const u8, len: usize, max: usize) -> Result<&'a [u8], String> {
    if len > max {
        return Err(format!("native input exceeds {max} byte limit"));
    }
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err("null pointer passed with non-zero length".into());
    }
    Ok(slice::from_raw_parts(ptr, len))
}

unsafe fn write_err(err_out: *mut QiByteBuffer, code: &str, message: impl std::fmt::Display) {
    if !err_out.is_null() {
        *err_out = QiByteBuffer::error_json(code, message);
    }
}

#[no_mangle]
pub extern "C" fn qi_inspection_abi_version() -> u32 {
    ABI_VERSION
}

/// # Safety
/// `directory_utf8` must be valid for `directory_len` readable bytes (or null if
/// `directory_len == 0`). If `err_out` is non-null, it must point to writable memory.
#[no_mangle]
pub unsafe extern "C" fn qi_inspection_create(
    directory_utf8: *const u8,
    directory_len: usize,
    err_out: *mut QiByteBuffer,
) -> i64 {
    if !err_out.is_null() {
        *err_out = QiByteBuffer::empty();
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<i64, String> {
        let raw = read_slice(directory_utf8, directory_len, MAX_DIRECTORY_BYTES)?;
        let directory =
            std::str::from_utf8(raw).map_err(|e| format!("invalid UTF-8 directory: {e}"))?;
        if directory.is_empty() {
            return Err("directory must not be empty".into());
        }
        let handle = registry()
            .create(SessionConfig::new(directory))
            .map_err(|e| format!("{e:?}"))?;
        Ok(handle.0)
    }));
    match result {
        Ok(Ok(handle)) => handle,
        Ok(Err(message)) => {
            write_err(err_out, "CreateFailed", message);
            -1
        }
        Err(_) => {
            write_err(err_out, "Panic", "unexpected panic in qi_inspection_create");
            -2
        }
    }
}

/// # Safety
/// `envelope_ptr` / `attachment_ptr` must be valid for their declared lengths.
#[no_mangle]
pub unsafe extern "C" fn qi_inspection_submit(
    handle: i64,
    envelope_ptr: *const u8,
    envelope_len: usize,
    attachment_ptr: *const u8,
    attachment_len: usize,
) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<Vec<u8>, String> {
        let envelope = read_slice(envelope_ptr, envelope_len, MAX_ENVELOPE_BYTES)?;
        let attachment = read_slice(attachment_ptr, attachment_len, MAX_ATTACHMENT_BYTES)?;
        if envelope.len().saturating_add(attachment.len()) > MAX_TOTAL_BYTES {
            return Err("native request exceeds total byte limit".into());
        }
        let request = codec::decode_request(envelope, attachment, &OperationLimits::default())
            .map_err(|e| format!("{e:?}"))?;
        let request_id = request.request_id;
        registry()
            .session(SessionHandle(handle))
            .map_err(|e| format!("{e:?}"))?
            .submit(request)
            .map_err(|e| format!("{e:?}"))?;
        serde_json::to_vec(&json!({
            "protocol_version": 1,
            "request_id": request_id,
            "outcome": "accepted"
        }))
        .map_err(|e| e.to_string())
    }));
    match result {
        Ok(Ok(bytes)) => QiByteBuffer::from_vec(bytes),
        Ok(Err(message)) => QiByteBuffer::error_json("SubmitFailed", message),
        Err(_) => QiByteBuffer::error_json("Panic", "unexpected panic in qi_inspection_submit"),
    }
}

#[no_mangle]
pub extern "C" fn qi_inspection_poll(handle: i64, request_id: i64) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<Vec<u8>, String> {
        let session = registry()
            .session(SessionHandle(handle))
            .map_err(|e| format!("{e:?}"))?;
        match session.poll(request_id) {
            PollResult::Completed(response) => {
                codec::encode_response(&response, &OperationLimits::default())
                    .map_err(|e| format!("{e:?}"))
            }
            PollResult::Pending => serde_json::to_vec(&json!({
                "protocol_version": 1,
                "request_id": request_id,
                "outcome": "pending"
            }))
            .map_err(|e| e.to_string()),
            PollResult::UnknownRequest => serde_json::to_vec(&json!({
                "protocol_version": 1,
                "request_id": request_id,
                "outcome": "unknown_request"
            }))
            .map_err(|e| e.to_string()),
        }
    }));
    match result {
        Ok(Ok(bytes)) => QiByteBuffer::from_vec(bytes),
        Ok(Err(message)) => QiByteBuffer::error_json("PollFailed", message),
        Err(_) => QiByteBuffer::error_json("Panic", "unexpected panic in qi_inspection_poll"),
    }
}

#[no_mangle]
pub extern "C" fn qi_inspection_cancel(handle: i64, request_id: i64) -> QiByteBuffer {
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<Vec<u8>, String> {
        let ack = registry()
            .session(SessionHandle(handle))
            .map_err(|e| format!("{e:?}"))?
            .cancel(request_id);
        serde_json::to_vec(&json!({
            "protocol_version": 1,
            "request_id": request_id,
            "outcome": format!("{ack:?}")
        }))
        .map_err(|e| e.to_string())
    }));
    match result {
        Ok(Ok(bytes)) => QiByteBuffer::from_vec(bytes),
        Ok(Err(message)) => QiByteBuffer::error_json("CancelFailed", message),
        Err(_) => QiByteBuffer::error_json("Panic", "unexpected panic in qi_inspection_cancel"),
    }
}

/// # Safety
/// If `err_out` is non-null, it must point to writable memory.
#[no_mangle]
pub unsafe extern "C" fn qi_inspection_close(handle: i64, err_out: *mut QiByteBuffer) -> i32 {
    if !err_out.is_null() {
        *err_out = QiByteBuffer::empty();
    }
    let result = catch_unwind(AssertUnwindSafe(|| -> Result<(), String> {
        registry()
            .close(SessionHandle(handle))
            .map(|_| ())
            .map_err(|e| format!("{e:?}"))
    }));
    match result {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            write_err(err_out, "CloseFailed", message);
            1
        }
        Err(_) => {
            write_err(err_out, "Panic", "unexpected panic in qi_inspection_close");
            2
        }
    }
}

/// # Safety
/// `buffer` must have been returned by a `qi_inspection_*` function and must
/// not be freed more than once.
#[no_mangle]
pub unsafe extern "C" fn qi_inspection_buffer_free(buffer: QiByteBuffer) {
    if !buffer.ptr.is_null() && buffer.cap > 0 {
        let _ = Vec::from_raw_parts(buffer.ptr, buffer.len, buffer.cap);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::time::{Duration, Instant};

    unsafe fn take_json(buffer: QiByteBuffer) -> Value {
        let slice = if buffer.ptr.is_null() || buffer.len == 0 {
            &[]
        } else {
            slice::from_raw_parts(buffer.ptr, buffer.len)
        };
        let value: Value = serde_json::from_slice(slice).expect("valid JSON response");
        qi_inspection_buffer_free(buffer);
        value
    }

    unsafe fn submit_and_wait(handle: i64, envelope: Value, attachment: &[u8]) -> Value {
        let request_id = envelope["request_id"].as_i64().unwrap();
        let bytes = serde_json::to_vec(&envelope).unwrap();
        let ack = take_json(qi_inspection_submit(
            handle,
            bytes.as_ptr(),
            bytes.len(),
            attachment.as_ptr(),
            attachment.len(),
        ));
        assert_eq!(ack["outcome"], "accepted", "submit ack: {ack}");
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let polled = take_json(qi_inspection_poll(handle, request_id));
            if polled.get("outcome").and_then(Value::as_str) != Some("pending") {
                return polled;
            }
            assert!(Instant::now() < deadline, "timed out waiting for {request_id}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn apple_c_abi_full_session_roundtrip_and_error_guards() {
        assert_eq!(qi_inspection_abi_version(), 1);
        let dir = std::env::temp_dir().join(format!(
            "qi-apple-abi-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let dir_str = dir.to_string_lossy().to_string();

        unsafe {
            // Reject null/empty directory cleanly.
            let mut err = QiByteBuffer::empty();
            assert!(qi_inspection_create(ptr::null(), 0, &mut err) < 0);
            let err_json = take_json(err);
            assert_eq!(err_json["outcome"], "error");

            // Create valid session.
            let mut err = QiByteBuffer::empty();
            let handle = qi_inspection_create(dir_str.as_ptr(), dir_str.len(), &mut err);
            assert!(handle > 0, "create failed: {:?}", take_json(err));
            qi_inspection_buffer_free(err);

            // 1. Reload initial empty state.
            let loaded = submit_and_wait(
                handle,
                json!({"protocol_version": 1, "request_id": 1, "operation": "reload"}),
                &[],
            );
            assert_eq!(loaded["outcome"], "reloaded", "{loaded}");
            assert_eq!(loaded["revision"], 0);

            // 2. Add a record via Qi business rules.
            let added = submit_and_wait(
                handle,
                json!({
                    "protocol_version": 1,
                    "request_id": 2,
                    "operation": "add",
                    "draft": {
                        "title": "macOS 巡检条目",
                        "category": "安全",
                        "notes": "C ABI 桥接测试"
                    }
                }),
                &[],
            );
            assert_eq!(added["outcome"], "committed", "{added}");
            assert_eq!(added["revision"], 1);
            assert_eq!(added["snapshot"]["records"].as_array().unwrap().len(), 1);

            // 3. Edit the record to resolved.
            let edited = submit_and_wait(
                handle,
                json!({
                    "protocol_version": 1,
                    "request_id": 3,
                    "operation": "edit",
                    "id": 1,
                    "draft": {
                        "title": "macOS 巡检条目（已复核）",
                        "category": "安全",
                        "notes": "已闭环",
                        "status": "resolved"
                    }
                }),
                &[],
            );
            assert_eq!(edited["outcome"], "committed", "{edited}");
            assert_eq!(edited["revision"], 2);

            // 4. Query resolved records via Qi filter.
            let queried = submit_and_wait(
                handle,
                json!({
                    "protocol_version": 1,
                    "request_id": 4,
                    "operation": "query",
                    "query": {
                        "title_contains": "复核",
                        "category": "安全",
                        "status": "resolved"
                    }
                }),
                &[],
            );
            assert_eq!(queried["outcome"], "view", "{queried}");
            assert_eq!(queried["records"].as_array().unwrap().len(), 1);

            // 5. Delete record and verify empty list with preserved next_id=2.
            let deleted = submit_and_wait(
                handle,
                json!({"protocol_version": 1, "request_id": 5, "operation": "delete", "id": 1}),
                &[],
            );
            assert_eq!(deleted["outcome"], "committed", "{deleted}");
            assert_eq!(deleted["revision"], 3);
            assert_eq!(deleted["snapshot"]["next_id"], 2);
            assert_eq!(deleted["snapshot"]["records"].as_array().unwrap().len(), 0);

            // 6. Cancel unknown request returns valid JSON.
            let cancel = take_json(qi_inspection_cancel(handle, 9999));
            assert_eq!(cancel["request_id"], 9999);

            // 7. Close session cleanly.
            let mut close_err = QiByteBuffer::empty();
            assert_eq!(qi_inspection_close(handle, &mut close_err), 0);
            qi_inspection_buffer_free(close_err);

            // 8. Closing again returns non-zero with structured error JSON.
            let mut close_err2 = QiByteBuffer::empty();
            assert_ne!(qi_inspection_close(handle, &mut close_err2), 0);
            let err2 = take_json(close_err2);
            assert_eq!(err2["outcome"], "error");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
