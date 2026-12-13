//! Native `lyi-cabi/1.0` & `jin_pod_v1_*` Dynamic Shared-Library Loader for Jin v30.1+.
//!
//! Confines raw OS shared-library FFI (`LoadLibraryW` / `GetProcAddress` / `FreeLibrary`
//! on Windows, `dlopen` / `dlsym` / `dlclose` on Unix) strictly inside `qi_runtime_capi`
//! so `qi_host_sdk` remains 100% `#![forbid(unsafe_code)]`.
//!
//! Security & non-regression guarantees:
//! - Mandatory bidirectional contract handshake on load (`lyi_cabi_api_version_v1() == 65536`
//!   and `jin_library_contract_v1(out32, 32) == 0`, with optional expected SHA-256 pinning).
//! - Shared Qi `CancellationToken` & absolute `deadline` propagated directly into Jin's
//!   `jin_pod_v1_*` `cancel_flag` and `deadline_unix_ms` slots.
//! - Cooperative bounded backoff retry on `JIN_STATUS_BUSY (7)`.
//! - Plugs directly into `qi_host_sdk::JinBinaryBridge` for 100% offline SHA-256 replay.

use std::ffi::{c_void, CString};
use std::path::Path;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use qi_host_sdk::{
    CapabilityError, JinBusyRetryPolicy, JinCabiContractV1, JinKernelInvoker, JinKernelSpec,
    OperationLimits, JIN_CABI_MAX_PAYLOAD_BYTES, JIN_STATUS_OK,
};

type LyiCabiVersionFn = unsafe extern "C" fn() -> i32;
type JinLibraryContractFn = unsafe extern "C" fn(*mut u8, u64) -> i32;
type JinPodV1Fn = unsafe extern "C" fn(
    in_ptr: *const u8,
    in_len: usize,
    out_ptr: *mut u8,
    out_cap: usize,
    out_len_written: *mut usize,
    cancel_flag: *const u8,
    deadline_unix_ms: u64,
) -> i32;

#[cfg(windows)]
mod os_dl {
    use std::ffi::{c_void, CString, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryW(lpLibFileName: *const u16) -> *mut c_void;
        fn GetProcAddress(hModule: *mut c_void, lpProcName: *const u8) -> *mut c_void;
        fn FreeLibrary(hLibModule: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }

    pub unsafe fn open(path: &Path) -> Result<*mut c_void, String> {
        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let handle = LoadLibraryW(wide.as_ptr());
        if handle.is_null() {
            return Err(format!(
                "LoadLibraryW({}) failed with Win32 error {}",
                path.display(),
                GetLastError()
            ));
        }
        Ok(handle)
    }

    pub unsafe fn symbol(handle: *mut c_void, name: &str) -> Result<*mut c_void, String> {
        let cname = CString::new(name).map_err(|_| format!("symbol `{name}` contains NUL byte"))?;
        let ptr = GetProcAddress(handle, cname.as_ptr() as *const u8);
        if ptr.is_null() {
            return Err(format!(
                "GetProcAddress(`{name}`) failed with Win32 error {}",
                GetLastError()
            ));
        }
        Ok(ptr)
    }

    pub unsafe fn close(handle: *mut c_void) {
        if !handle.is_null() {
            let _ = FreeLibrary(handle);
        }
    }
}

#[cfg(unix)]
mod os_dl {
    use std::ffi::{c_char, c_int, c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    const RTLD_NOW: c_int = 2;

    extern "C" {
        fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
    }

    pub unsafe fn open(path: &Path) -> Result<*mut c_void, String> {
        let cpath = CString::new(path.as_os_str().as_bytes())
            .map_err(|_| format!("library path `{}` contains NUL byte", path.display()))?;
        let handle = dlopen(cpath.as_ptr(), RTLD_NOW);
        if handle.is_null() {
            return Err(format!("dlopen({}) failed", path.display()));
        }
        Ok(handle)
    }

    pub unsafe fn symbol(handle: *mut c_void, name: &str) -> Result<*mut c_void, String> {
        let cname = CString::new(name).map_err(|_| format!("symbol `{name}` contains NUL byte"))?;
        let ptr = dlsym(handle, cname.as_ptr());
        if ptr.is_null() {
            return Err(format!("dlsym(`{name}`) returned NULL"));
        }
        Ok(ptr)
    }

    pub unsafe fn close(handle: *mut c_void) {
        if !handle.is_null() {
            let _ = dlclose(handle);
        }
    }
}

#[cfg(not(any(windows, unix)))]
mod os_dl {
    use std::ffi::c_void;
    use std::path::Path;

    pub unsafe fn open(_path: &Path) -> Result<*mut c_void, String> {
        Err("dynamic Jin library loading is unsupported on this target".to_owned())
    }
    pub unsafe fn symbol(_handle: *mut c_void, _name: &str) -> Result<*mut c_void, String> {
        Err("dynamic Jin library loading is unsupported on this target".to_owned())
    }
    pub unsafe fn close(_handle: *mut c_void) {}
}

/// Handle to a loaded, `lyi-cabi/1.0`-verified native Jin shared library (`.dll` / `.so` / `.dylib`).
pub struct JinDynamicLibrary {
    raw_handle: *mut c_void,
    contract: JinCabiContractV1,
    path_display: String,
}

// OS module handles are process-global immutable descriptors after LoadLibrary/dlopen.
unsafe impl Send for JinDynamicLibrary {}
unsafe impl Sync for JinDynamicLibrary {}

impl Drop for JinDynamicLibrary {
    fn drop(&mut self) {
        unsafe {
            os_dl::close(self.raw_handle);
        }
        self.raw_handle = std::ptr::null_mut();
    }
}

impl JinDynamicLibrary {
    /// Loads a native Jin `lyi-cabi/1.0` library and enforces the mandatory
    /// `lyi_cabi_api_version_v1()` + `jin_library_contract_v1()` SHA-256 handshake.
    pub fn load(path: &Path, expected_sha256: Option<[u8; 32]>) -> Result<Self, CapabilityError> {
        let raw_handle = unsafe { os_dl::open(path) }.map_err(|msg| CapabilityError::HandlerFailed {
            code: "JinLoadLibraryFailed".to_owned(),
            message: msg,
        })?;

        let verify_res = (|| -> Result<JinCabiContractV1, CapabilityError> {
            let ver_ptr = unsafe { os_dl::symbol(raw_handle, "lyi_cabi_api_version_v1") }.map_err(
                |msg| CapabilityError::InvalidPayload {
                    message: format!("missing lyi-cabi/1.0 version symbol: {msg}"),
                },
            )?;
            let contract_ptr = unsafe { os_dl::symbol(raw_handle, "jin_library_contract_v1") }
                .map_err(|msg| CapabilityError::InvalidPayload {
                    message: format!("missing lyi-cabi/1.0 contract symbol: {msg}"),
                })?;

            let ver_fn: LyiCabiVersionFn = unsafe { std::mem::transmute(ver_ptr) };
            let contract_fn: JinLibraryContractFn = unsafe { std::mem::transmute(contract_ptr) };

            let api_ver = unsafe { ver_fn() };
            let mut digest = [0u8; 32];
            let rc = unsafe { contract_fn(digest.as_mut_ptr(), digest.len() as u64) };
            if rc != JIN_STATUS_OK {
                return Err(CapabilityError::HandlerFailed {
                    code: "JinContractStatus".to_owned(),
                    message: format!("jin_library_contract_v1 returned status {rc}"),
                });
            }
            let contract = JinCabiContractV1::new(api_ver, digest, expected_sha256);
            contract.verify()?;
            Ok(contract)
        })();

        match verify_res {
            Ok(contract) => Ok(Self {
                raw_handle,
                contract,
                path_display: path.display().to_string(),
            }),
            Err(err) => {
                unsafe { os_dl::close(raw_handle) };
                Err(err)
            }
        }
    }

    pub fn contract(&self) -> &JinCabiContractV1 {
        &self.contract
    }

    pub fn path_display(&self) -> &str {
        &self.path_display
    }

    /// Resolves and invokes a `jin_pod_v1_*` exported symbol with zero-JSON binary bytes,
    /// propagating Qi's `CancellationToken` & absolute `deadline` and retrying `JIN_STATUS_BUSY`.
    pub fn invoke_pod_v1(
        &self,
        symbol: &str,
        input: &[u8],
        max_output_bytes: usize,
        limits: &OperationLimits,
        retry: &JinBusyRetryPolicy,
    ) -> Result<(Vec<u8>, u32), CapabilityError> {
        if !symbol.starts_with("jin_pod_v1_") {
            return Err(CapabilityError::InvalidPayload {
                message: format!("Jin POD v1 symbol must start with `jin_pod_v1_`, got `{symbol}`"),
            });
        }
        if input.len() > JIN_CABI_MAX_PAYLOAD_BYTES {
            return Err(CapabilityError::BudgetExceeded {
                resource: "jin.cabi_max_payload_bytes".to_owned(),
                limit: JIN_CABI_MAX_PAYLOAD_BYTES,
                attempted: input.len(),
            });
        }
        if max_output_bytes > JIN_CABI_MAX_PAYLOAD_BYTES {
            return Err(CapabilityError::BudgetExceeded {
                resource: "jin.max_output_bytes".to_owned(),
                limit: JIN_CABI_MAX_PAYLOAD_BYTES,
                attempted: max_output_bytes,
            });
        }
        let _check_nul = CString::new(symbol).map_err(|_| CapabilityError::InvalidPayload {
            message: format!("symbol `{symbol}` contains NUL byte"),
        })?;
        let sym_ptr = unsafe { os_dl::symbol(self.raw_handle, symbol) }.map_err(|msg| {
            CapabilityError::HandlerFailed {
                code: "JinSymbolNotFound".to_owned(),
                message: msg,
            }
        })?;
        let pod_fn: JinPodV1Fn = unsafe { std::mem::transmute(sym_ptr) };

        let deadline_unix_ms = compute_deadline_unix_ms(limits.execution.execution.deadline);
        let mut out_buf = vec![0u8; max_output_bytes];

        let call_res = retry.execute_with_busy_retry(limits, || {
            let cancel_byte: u8 = u8::from(limits.execution.execution.cancellation.is_cancelled());
            let mut out_written: usize = 0;
            let rc = unsafe {
                pod_fn(
                    input.as_ptr(),
                    input.len(),
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    &mut out_written,
                    &cancel_byte,
                    deadline_unix_ms,
                )
            };
            if rc == JIN_STATUS_OK {
                Ok(out_written)
            } else {
                Err(rc)
            }
        });
        let (written, retries) = match call_res {
            Ok(pair) => pair,
            Err(err) => {
                if limits.execution.execution.cancellation.is_cancelled() {
                    return Err(CapabilityError::Cancelled);
                }
                return Err(err);
            }
        };

        if written > out_buf.len() {
            return Err(CapabilityError::InvalidPayload {
                message: format!(
                    "jin symbol `{symbol}` reported out_len_written={written} > out_cap={}",
                    out_buf.len()
                ),
            });
        }
        out_buf.truncate(written);
        Ok((out_buf, retries))
    }

    /// Creates a [`JinKernelInvoker`] adapter for one `jin_pod_v1_*` symbol so it plugs
    /// directly into `qi_host_sdk::JinBinaryBridge` (with SHA-256 record & offline replay).
    pub fn kernel_invoker(
        self: &Arc<Self>,
        spec: JinKernelSpec,
        symbol: impl Into<String>,
        retry: JinBusyRetryPolicy,
    ) -> JinDynamicPodKernel {
        JinDynamicPodKernel {
            lib: Arc::clone(self),
            spec,
            symbol: symbol.into(),
            retry,
        }
    }
}

/// [`JinKernelInvoker`] backed by a live `jin_pod_v1_*` export in a verified Jin DLL.
pub struct JinDynamicPodKernel {
    lib: Arc<JinDynamicLibrary>,
    spec: JinKernelSpec,
    symbol: String,
    retry: JinBusyRetryPolicy,
}

impl JinKernelInvoker for JinDynamicPodKernel {
    fn spec(&self) -> &JinKernelSpec {
        &self.spec
    }

    fn execute(&self, input: &[u8], limits: &OperationLimits) -> Result<Vec<u8>, CapabilityError> {
        let (out, _retries) = self.lib.invoke_pod_v1(
            &self.symbol,
            input,
            self.spec.max_output_bytes,
            limits,
            &self.retry,
        )?;
        Ok(out)
    }
}

fn compute_deadline_unix_ms(deadline: Option<Instant>) -> u64 {
    let Some(dl) = deadline else {
        return 0;
    };
    let now_inst = Instant::now();
    let now_unix_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if dl <= now_inst {
        return now_unix_ms;
    }
    let rem_ms = dl.saturating_duration_since(now_inst).as_millis() as u64;
    now_unix_ms.saturating_add(rem_ms)
}

pub fn parse_sha256_hex_32(hex: &str) -> Result<[u8; 32], String> {
    let clean = hex.trim();
    if clean.len() != 64 {
        return Err(format!("expected 64-char SHA-256 hex digest, got {} chars", clean.len()));
    }
    let mut out = [0u8; 32];
    let bytes = clean.as_bytes();
    for i in 0..32 {
        let hi = hex_val(bytes[i * 2])?;
        let lo = hex_val(bytes[i * 2 + 1])?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_val(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(format!("invalid hex byte 0x{b:02x}")),
    }
}
