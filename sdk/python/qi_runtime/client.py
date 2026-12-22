"""Qi ctypes SDK for native Jin and explicitly selected legacy C ABI libraries."""

from __future__ import annotations

import ctypes
from functools import lru_cache
import json
import os
import struct
import sys
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple

from .wire import decode_bin_response, encode_bin_args


class QiByteBuffer(ctypes.Structure):
    _fields_ = [
        ("ptr", ctypes.POINTER(ctypes.c_uint8)),
        ("len", ctypes.c_size_t),
        ("cap", ctypes.c_size_t),
    ]


class QiRuntimeError(RuntimeError):
    """Raised when loading, compiling, binding, or managing Qi handles fails."""

    def __init__(self, payload: Dict[str, Any]):
        self.payload = payload
        code = payload.get("code", "QiError")
        stage = payload.get("stage", "unknown")
        msg = payload.get("message", "unknown error")
        super().__init__(f"[{stage}:{code}] {msg}")


class QiInvocationError(QiRuntimeError):
    """Raised on rule execution failure (`limit_exceeded`, `cancelled`, `invalid_input`, etc.)."""

    @property
    def outcome(self) -> str:
        return str(self.payload.get("outcome", "source_failure"))

    @property
    def usage(self) -> Dict[str, Any]:
        return dict(self.payload.get("usage") or {})


def _default_lib_name() -> str:
    if sys.platform == "win32":
        return "qi_runtime_jin.dll"
    if sys.platform == "darwin":
        return "libqi_runtime_jin.dylib"
    return "libqi_runtime_jin.so"


def _find_library(explicit_path: Optional[str] = None) -> str:
    if explicit_path:
        return explicit_path
    env_path = os.environ.get("QI_RUNTIME_JIN_LIB") or os.environ.get("QI_RUNTIME_CAPI_LIB")
    if env_path:
        return env_path
    name = _default_lib_name()
    pkg_native = Path(__file__).resolve().parent / "_native" / name
    if pkg_native.exists():
        return str(pkg_native)
    resolved = Path(__file__).resolve()
    if len(resolved.parents) > 3:
        repo_root = resolved.parents[3]
        for directory in (repo_root / "bin", repo_root / "native_bootstrap" / "out"):
            candidate = directory / name
            if candidate.is_file():
                return str(candidate)
    return name


def _load_capi(lib_path: Optional[str] = None) -> ctypes.CDLL:
    return _load_path(_find_library(lib_path))


@lru_cache(maxsize=16)
def _load_path(path: str) -> ctypes.CDLL:
    lib = ctypes.CDLL(path)

    lib.qi_runtime_abi_version.argtypes = []
    lib.qi_runtime_abi_version.restype = ctypes.c_uint32
    if lib.qi_runtime_abi_version() != 1:
        raise QiRuntimeError({"code": "UnsupportedABI", "stage": "init", "message": str(lib._name)})
    lib._native_jin = hasattr(lib, "qi_runtime_compile_source")
    if lib._native_jin:
        lib.qi_runtime_compile_source.argtypes = [ctypes.c_char_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_int64)]
        lib.qi_runtime_compile_source.restype = QiByteBuffer
        lib.qi_runtime_set_compiler_path.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
        lib.qi_runtime_set_compiler_path.restype = ctypes.c_int64
        compiler = Path(lib._name).resolve().with_name("qic_v2.lybc")
        if compiler.is_file():
            path = str(compiler).encode("utf-8")
            if lib.qi_runtime_set_compiler_path(path, len(path)):
                raise QiRuntimeError({"code": "CompilerPath", "stage": "init", "message": str(compiler)})


    lib.qi_runtime_compile.argtypes = [
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_int64),
    ]
    lib.qi_runtime_compile.restype = QiByteBuffer

    lib.qi_runtime_compile_to_artifact.argtypes = [
        ctypes.c_char_p,
        ctypes.c_size_t,
    ]
    lib.qi_runtime_compile_to_artifact.restype = QiByteBuffer

    lib.qi_runtime_load_artifact.argtypes = [
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_int64),
    ]
    lib.qi_runtime_load_artifact.restype = QiByteBuffer

    lib.qi_runtime_bind_function.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_int64),
    ]
    lib.qi_runtime_bind_function.restype = QiByteBuffer

    lib.qi_runtime_cancel_token_create.argtypes = []
    lib.qi_runtime_cancel_token_create.restype = ctypes.c_int64

    lib.qi_runtime_cancel_token_cancel.argtypes = [ctypes.c_int64]
    lib.qi_runtime_cancel_token_cancel.restype = ctypes.c_int32

    lib.qi_runtime_cancel_token_is_cancelled.argtypes = [ctypes.c_int64]
    lib.qi_runtime_cancel_token_is_cancelled.restype = ctypes.c_int32

    lib.qi_runtime_cancel_token_free.argtypes = [ctypes.c_int64]
    lib.qi_runtime_cancel_token_free.restype = ctypes.c_int32

    if not lib._native_jin:
        lib.qi_runtime_invoke.argtypes = [
            ctypes.c_int64,
            ctypes.c_int64,
            ctypes.c_char_p,
            ctypes.c_size_t,
            ctypes.c_char_p,
            ctypes.c_size_t,
            ctypes.c_int64,
        ]
        lib.qi_runtime_invoke.restype = QiByteBuffer

    lib.qi_runtime_program_free.argtypes = [ctypes.c_int64]
    lib.qi_runtime_program_free.restype = ctypes.c_int32

    lib.qi_runtime_function_free.argtypes = [ctypes.c_int64]
    lib.qi_runtime_function_free.restype = ctypes.c_int32

    lib.qi_runtime_registry_create.argtypes = []
    lib.qi_runtime_registry_create.restype = ctypes.c_int64

    lib.qi_runtime_registry_deploy.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
    ]
    lib.qi_runtime_registry_deploy.restype = QiByteBuffer

    lib.qi_runtime_registry_set_policy.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
    ]
    lib.qi_runtime_registry_set_policy.restype = QiByteBuffer

    lib.qi_runtime_registry_rollback.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
    ]
    lib.qi_runtime_registry_rollback.restype = QiByteBuffer

    if not lib._native_jin:
        lib.qi_runtime_registry_invoke.argtypes = [
            ctypes.c_int64,
            ctypes.c_char_p,
            ctypes.c_size_t,
            ctypes.c_int64,
        ]
        lib.qi_runtime_registry_invoke.restype = QiByteBuffer

    lib.qi_runtime_registry_metrics.argtypes = [ctypes.c_int64]
    lib.qi_runtime_registry_metrics.restype = QiByteBuffer

    lib.qi_runtime_registry_audits.argtypes = [ctypes.c_int64, ctypes.c_size_t]
    lib.qi_runtime_registry_audits.restype = QiByteBuffer

    lib.qi_runtime_registry_free.argtypes = [ctypes.c_int64]
    lib.qi_runtime_registry_free.restype = ctypes.c_int32

    lib.qi_runtime_keygen.argtypes = []
    lib.qi_runtime_keygen.restype = QiByteBuffer

    if not lib._native_jin:
        lib.qi_runtime_sign_rule.argtypes = [ctypes.c_char_p, ctypes.c_size_t]
        lib.qi_runtime_sign_rule.restype = QiByteBuffer

    lib.qi_runtime_live_handle_count.argtypes = []
    lib.qi_runtime_live_handle_count.restype = ctypes.c_uint64

    lib.qi_runtime_buffer_free.argtypes = [QiByteBuffer]
    lib.qi_runtime_buffer_free.restype = None

    lib.qi_runtime_function_pod_layout.argtypes = [
        ctypes.c_int64,
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.POINTER(ctypes.c_size_t),
    ]
    lib.qi_runtime_function_pod_layout.restype = ctypes.c_int32

    lib.qi_runtime_invoke_pod.argtypes = [
        ctypes.c_int64,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.c_uint64,
        ctypes.c_uint64,
        ctypes.c_int64,
    ]
    lib.qi_runtime_invoke_pod.restype = ctypes.c_int32

    lib.qi_runtime_invoke_frame_batch.argtypes = [
        ctypes.c_int64,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.c_uint64,
        ctypes.c_uint64,
        ctypes.c_int64,
    ]
    lib.qi_runtime_invoke_frame_batch.restype = ctypes.c_int32

    lib.qi_runtime_registry_invoke_pod.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.c_void_p,
        ctypes.c_size_t,
        ctypes.POINTER(ctypes.c_size_t),
        ctypes.c_uint64,
        ctypes.c_uint64,
        ctypes.c_int64,
    ]
    lib.qi_runtime_registry_invoke_pod.restype = ctypes.c_int32

    lib.qi_runtime_invoke_bin.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_uint64,
        ctypes.c_uint64,
        ctypes.c_int64,
    ]
    lib.qi_runtime_invoke_bin.restype = QiByteBuffer

    lib.qi_runtime_registry_invoke_bin.argtypes = [
        ctypes.c_int64,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_char_p,
        ctypes.c_size_t,
        ctypes.c_uint64,
        ctypes.c_uint64,
        ctypes.c_int64,
    ]
    lib.qi_runtime_registry_invoke_bin.restype = QiByteBuffer

    if not lib._native_jin:
        lib.qi_runtime_math_route_frame.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        lib.qi_runtime_math_route_frame.restype = ctypes.c_int32

        lib.qi_runtime_jin_load_library.argtypes = [
            ctypes.c_char_p,
            ctypes.c_size_t,
            ctypes.c_char_p,
            ctypes.c_size_t,
        ]
        lib.qi_runtime_jin_load_library.restype = ctypes.c_int64

        lib.qi_runtime_jin_contract_sha256.argtypes = [ctypes.c_int64, ctypes.c_void_p]
        lib.qi_runtime_jin_contract_sha256.restype = ctypes.c_int32

        lib.qi_runtime_jin_free_library.argtypes = [ctypes.c_int64]
        lib.qi_runtime_jin_free_library.restype = ctypes.c_int32

        lib.qi_runtime_jin_bind_pod_v1.argtypes = [ctypes.c_int64, ctypes.c_char_p, ctypes.c_size_t]
        lib.qi_runtime_jin_bind_pod_v1.restype = ctypes.c_int64

        lib.qi_runtime_jin_invoke_bound_pod_v1.argtypes = [
            ctypes.c_int64,
            ctypes.c_void_p,
            ctypes.c_size_t,
            ctypes.c_void_p,
            ctypes.c_size_t,
            ctypes.POINTER(ctypes.c_size_t),
            ctypes.c_int64,
            ctypes.c_uint64,
        ]
        lib.qi_runtime_jin_invoke_bound_pod_v1.restype = ctypes.c_int32

        lib.qi_runtime_jin_free_symbol.argtypes = [ctypes.c_int64]
        lib.qi_runtime_jin_free_symbol.restype = ctypes.c_int32

    return lib


def _take_bytes(lib: ctypes.CDLL, buf: QiByteBuffer) -> bytes:
    try:
        if not buf.ptr or buf.len == 0:
            return b""
        return ctypes.string_at(buf.ptr, buf.len)
    finally:
        lib.qi_runtime_buffer_free(buf)


def _take_json(lib: ctypes.CDLL, buf: QiByteBuffer) -> Dict[str, Any]:
    try:
        if not buf.ptr or buf.len == 0:
            return {}
        raw = ctypes.string_at(buf.ptr, buf.len)
        return json.loads(raw.decode("utf-8"))
    finally:
        lib.qi_runtime_buffer_free(buf)


def live_handle_count(lib_path: Optional[str] = None) -> int:
    return int(_load_capi(lib_path).qi_runtime_live_handle_count())


class CancelToken:
    def __init__(self, lib: ctypes.CDLL):
        self._lib = lib
        self._handle = int(lib.qi_runtime_cancel_token_create())
        if self._handle <= 0:
            raise QiRuntimeError({"code": "CancelCreateFailed", "stage": "init", "message": "failed to create cancel token"})

    @property
    def handle(self) -> int:
        return self._handle

    def cancel(self) -> None:
        if self._handle > 0:
            self._lib.qi_runtime_cancel_token_cancel(self._handle)

    def is_cancelled(self) -> bool:
        return self._handle > 0 and self._lib.qi_runtime_cancel_token_is_cancelled(self._handle) == 1

    def close(self) -> None:
        if self._handle > 0:
            self._lib.qi_runtime_cancel_token_free(self._handle)
            self._handle = 0

    def __enter__(self) -> "CancelToken":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


def _check_native_limits(limits: Dict[str, Any]) -> None:
    for key, value in limits.items():
        if key not in ("timeout_ms", "max_instructions") or type(value) is not int or not 0 <= value < 2**63:
            raise QiInvocationError({"code": "UnsupportedLimit", "stage": "invoke", "message": key})


class BoundFunction:
    def __init__(self, lib: ctypes.CDLL, program_handle: int, fn_handle: int, signature: Dict[str, Any]):
        self._lib = lib
        self._program_handle = program_handle
        self._fn_handle = fn_handle
        self.signature = signature

    def invoke(
        self,
        args: Any = None,
        *,
        timeout_ms: Optional[int] = None,
        max_instructions: Optional[int] = None,
        max_execution_work: Optional[int] = None,
        max_value_work: Optional[int] = None,
        limits: Optional[Dict[str, Any]] = None,
        cancel_token: Optional[CancelToken] = None,
    ) -> Dict[str, Any]:
        if self._fn_handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "invoke", "message": "function handle is closed"})
        args_bytes = json.dumps([] if args is None else args).encode("utf-8")
        lim = dict(limits or {})
        if timeout_ms is not None:
            lim["timeout_ms"] = timeout_ms
        if max_instructions is not None:
            lim["max_instructions"] = max_instructions
        if max_execution_work is not None:
            lim["max_execution_work"] = max_execution_work
        if max_value_work is not None:
            lim["max_value_work"] = max_value_work
        if self._lib._native_jin:
            _check_native_limits(lim)
            value = self.invoke_bin(args, cancel_token=cancel_token, **lim)
            return {"ok": True, "value": value, "outcome": "ok"}
        limits_bytes = json.dumps(lim).encode("utf-8") if lim else b""
        cancel_h = cancel_token.handle if cancel_token else 0
        payload = _take_json(
            self._lib,
            self._lib.qi_runtime_invoke(
                self._program_handle,
                self._fn_handle,
                args_bytes,
                len(args_bytes),
                limits_bytes if limits_bytes else None,
                len(limits_bytes),
                cancel_h,
            ),
        )
        if not payload.get("ok"):
            raise QiInvocationError(payload)
        return payload

    def pod_layout(self) -> Tuple[int, int]:
        """Returns `(in_bytes, out_bytes)` for a `@repr(c)` POD-compatible Qi function."""
        if self._fn_handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "pod", "message": "function handle is closed"})
        in_sz = ctypes.c_size_t(0)
        out_sz = ctypes.c_size_t(0)
        rc = int(self._lib.qi_runtime_function_pod_layout(self._fn_handle, ctypes.byref(in_sz), ctypes.byref(out_sz)))
        if rc != 0:
            raise QiInvocationError({"ok": False, "status": rc, "stage": "pod", "code": f"QI_POD_{rc}", "message": f"pod layout query failed with status {rc}"})
        return int(in_sz.value), int(out_sz.value)

    def invoke_pod(
        self,
        in_bytes: bytes | bytearray | memoryview,
        out_cap: Optional[int] = None,
        *,
        max_instructions: int = 0,
        timeout_ms: int = 0,
        cancel_token: Optional[CancelToken] = None,
    ) -> bytes:
        """Zero-JSON fixed-layout POD invocation (`QI_JIN_POD_ABI_V1`)."""
        if self._fn_handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "pod", "message": "function handle is closed"})
        if out_cap is None:
            _, out_cap = self.pod_layout()
        in_buf = (ctypes.c_ubyte * len(in_bytes)).from_buffer_copy(in_bytes) if len(in_bytes) else None
        out_buf = (ctypes.c_ubyte * out_cap)() if out_cap else None
        written = ctypes.c_size_t(0)
        cancel_h = cancel_token.handle if cancel_token else 0
        rc = int(
            self._lib.qi_runtime_invoke_pod(
                self._fn_handle,
                in_buf,
                len(in_bytes),
                out_buf,
                out_cap,
                ctypes.byref(written),
                max_instructions,
                timeout_ms,
                cancel_h,
            )
        )
        if rc != 0:
            raise QiInvocationError({"ok": False, "status": rc, "stage": "pod", "code": f"QI_POD_{rc}", "message": f"qi_runtime_invoke_pod failed with status {rc}"})
        return bytes(out_buf[: written.value]) if out_buf is not None else b""

    def frame_layout(self) -> Tuple[int, int]:
        """Alias for `pod_layout()` returning `(in_frame_bytes, out_frame_bytes)`."""
        return self.pod_layout()

    def invoke_frame_batch(
        self,
        count: int,
        in_bytes: bytes | bytearray | memoryview,
        out_cap: Optional[int] = None,
        *,
        max_instructions: int = 0,
        timeout_ms: int = 0,
        cancel_token: Optional[CancelToken] = None,
    ) -> bytes:
        """Zero-JSON batch fixed-layout Frame invocation (`qi_runtime_invoke_frame_batch`).

        Executes `count` contiguous packed input frames in one ctypes crossing,
        eliminating per-call FFI overhead (>10x faster than single-call loops).
        """
        if self._fn_handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "pod", "message": "function handle is closed"})
        if out_cap is None:
            _, out_frame = self.pod_layout()
            out_cap = count * out_frame
        in_buf: Any = None
        if len(in_bytes) == 0:
            in_ptr = None
        elif isinstance(in_bytes, bytes):
            in_buf = ctypes.c_char_p(in_bytes)
            in_ptr = ctypes.cast(in_buf, ctypes.c_void_p)
        elif isinstance(in_bytes, bytearray):
            in_buf = (ctypes.c_ubyte * len(in_bytes)).from_buffer(in_bytes)
            in_ptr = ctypes.addressof(in_buf)
        else:
            in_buf = (ctypes.c_ubyte * len(in_bytes)).from_buffer_copy(in_bytes)
            in_ptr = ctypes.addressof(in_buf)
        out_buf = ctypes.create_string_buffer(out_cap) if out_cap else None
        executed = ctypes.c_size_t(0)
        written = ctypes.c_size_t(0)
        cancel_h = cancel_token.handle if cancel_token else 0
        rc = int(
            self._lib.qi_runtime_invoke_frame_batch(
                self._fn_handle,
                count,
                in_ptr,
                len(in_bytes),
                out_buf,
                out_cap,
                ctypes.byref(executed),
                ctypes.byref(written),
                max_instructions,
                timeout_ms,
                cancel_h,
            )
        )
        if rc != 0:
            raise QiInvocationError(
                {
                    "ok": False,
                    "status": rc,
                    "frames_executed": int(executed.value),
                    "stage": "pod",
                    "code": f"QI_POD_{rc}",
                    "message": f"qi_runtime_invoke_frame_batch failed at frame {executed.value} with status {rc}",
                }
            )
        return out_buf.raw[: written.value] if out_buf is not None else b""

    def invoke_pod_batch(
        self,
        count: int,
        in_bytes: bytes | bytearray | memoryview,
        out_cap: Optional[int] = None,
        *,
        max_instructions: int = 0,
        timeout_ms: int = 0,
        cancel_token: Optional[CancelToken] = None,
    ) -> bytes:
        """Backward-compatible alias for `invoke_frame_batch`."""
        return self.invoke_frame_batch(
            count,
            in_bytes,
            out_cap,
            max_instructions=max_instructions,
            timeout_ms=timeout_ms,
            cancel_token=cancel_token,
        )

    def invoke_bin(
        self,
        args: Any = None,
        *,
        max_instructions: int = 0,
        timeout_ms: int = 0,
        cancel_token: Optional[CancelToken] = None,
    ) -> Any:
        """Zero-JSON full-type binary wire invocation (`QI_BIN_ABI_V1`), returning the decoded value directly."""
        if self._fn_handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "invoke", "message": "function handle is closed"})
        frame = encode_bin_args(args)
        cancel_h = cancel_token.handle if cancel_token else 0
        raw = _take_bytes(
            self._lib,
            self._lib.qi_runtime_invoke_bin(
                self._fn_handle,
                frame,
                len(frame),
                max_instructions,
                timeout_ms,
                cancel_h,
            ),
        )
        status, value = decode_bin_response(raw)
        if status != 0:
            raise QiInvocationError(value)
        return value

    def close(self) -> None:
        if self._fn_handle > 0:
            self._lib.qi_runtime_function_free(self._fn_handle)
            self._fn_handle = 0

    def __enter__(self) -> "BoundFunction":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class Program:
    def __init__(self, lib: ctypes.CDLL, handle: int, metadata: Dict[str, Any]):
        self._lib = lib
        self._handle = handle
        self.sha256: str = metadata.get("program_sha256", "")
        self.functions: List[Dict[str, Any]] = list(metadata.get("functions") or [])
        self._owned_functions: List[BoundFunction] = []

    def bind(self, name: str, signature: Optional[Dict[str, Any]] = None) -> BoundFunction:
        if self._handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "bind", "message": "program handle is closed"})
        name_bytes = name.encode("utf-8")
        sig_bytes = json.dumps(signature).encode("utf-8") if signature is not None else b""
        fn_handle = ctypes.c_int64(0)
        res = _take_json(
            self._lib,
            self._lib.qi_runtime_bind_function(
                self._handle,
                name_bytes,
                len(name_bytes),
                sig_bytes if sig_bytes else None,
                len(sig_bytes),
                ctypes.byref(fn_handle),
            ),
        )
        if not res.get("ok") or fn_handle.value <= 0:
            raise QiRuntimeError(res)
        bound = BoundFunction(self._lib, self._handle, int(fn_handle.value), res.get("signature", {}))
        self._owned_functions.append(bound)
        return bound

    def close(self) -> None:
        for fn in self._owned_functions:
            fn.close()
        self._owned_functions.clear()
        if self._handle > 0:
            self._lib.qi_runtime_program_free(self._handle)
            self._handle = 0

    def __enter__(self) -> "Program":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class RuleRegistry:
    def __init__(self, lib: ctypes.CDLL):
        self._lib = lib
        self._handle = int(lib.qi_runtime_registry_create())
        if self._handle <= 0:
            raise QiRuntimeError({"code": "RegistryCreateFailed", "stage": "init", "message": "failed to create registry"})

    def deploy(
        self,
        tenant_id: str,
        rule_version: str,
        source: str,
        *,
        name: str = "src/main.qi",
        include_std: str = "auto",
        slot: str = "active",
    ) -> Dict[str, Any]:
        req = json.dumps({
            "mode": "sources",
            "slot": slot,
            "tenant_id": tenant_id,
            "rule_version": rule_version,
            "name": name,
            "source": source,
            "include_std": include_std,
        }).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_deploy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["deployment"]

    def deploy_signed(
        self,
        envelope: Dict[str, Any],
        trusted_public_key_hex: str,
        *,
        include_std: str = "auto",
        slot: str = "active",
    ) -> Dict[str, Any]:
        req = json.dumps({
            "mode": "signed_sources",
            "slot": slot,
            "envelope": envelope,
            "trusted_public_key_hex": trusted_public_key_hex,
            "include_std": include_std,
        }).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_deploy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["deployment"]

    def deploy_artifact(
        self,
        tenant_id: str,
        rule_version: str,
        artifact_bytes: bytes,
        *,
        slot: str = "active",
    ) -> Dict[str, Any]:
        req = json.dumps({
            "mode": "artifact_hex",
            "slot": slot,
            "tenant_id": tenant_id,
            "rule_version": rule_version,
            "artifact_hex": artifact_bytes.hex(),
        }).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_deploy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["deployment"]

    def deploy_signed_artifact(
        self,
        envelope: Dict[str, Any],
        trusted_public_key_hex: str,
        *,
        slot: str = "active",
    ) -> Dict[str, Any]:
        req = json.dumps({
            "mode": "signed_artifact",
            "slot": slot,
            "envelope": envelope,
            "trusted_public_key_hex": trusted_public_key_hex,
        }).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_deploy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["deployment"]

    def deploy_shadow(
        self,
        tenant_id: str,
        rule_version: str,
        source: str,
        *,
        name: str = "src/main.qi",
        include_std: str = "auto",
    ) -> Dict[str, Any]:
        return self.deploy(tenant_id, rule_version, source, name=name, include_std=include_std, slot="shadow")

    def deploy_shadow_signed_artifact(
        self,
        envelope: Dict[str, Any],
        trusted_public_key_hex: str,
    ) -> Dict[str, Any]:
        return self.deploy_signed_artifact(envelope, trusted_public_key_hex, slot="shadow")

    def set_shadow_config(
        self,
        tenant_id: str,
        *,
        sample_percent: int = 100,
        max_instructions: Optional[int] = None,
        timeout_ms: Optional[int] = None,
    ) -> Dict[str, Any]:
        shadow_cfg: Dict[str, Any] = {"sample_percent": sample_percent}
        if max_instructions is not None:
            shadow_cfg["max_instructions"] = max_instructions
        if timeout_ms is not None:
            shadow_cfg["timeout_ms"] = timeout_ms
        req = json.dumps({"tenant_id": tenant_id, "shadow": shadow_cfg}).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_set_policy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res

    def promote_shadow(self, tenant_id: str) -> Dict[str, Any]:
        req = json.dumps({"mode": "promote_shadow", "tenant_id": tenant_id}).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_deploy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["deployment"]

    def clear_shadow(self, tenant_id: str) -> bool:
        req = json.dumps({"mode": "clear_shadow", "tenant_id": tenant_id}).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_deploy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return bool(res.get("cleared", False))

    def set_auto_rollback(
        self,
        tenant_id: str,
        *,
        max_consecutive_failures: int = 2,
        rollback_on_limit_exceeded: bool = True,
        rollback_on_source_failure: bool = True,
    ) -> Dict[str, Any]:
        req = json.dumps({
            "tenant_id": tenant_id,
            "max_consecutive_failures": max_consecutive_failures,
            "rollback_on_limit_exceeded": rollback_on_limit_exceeded,
            "rollback_on_source_failure": rollback_on_source_failure,
        }).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_set_policy(self._handle, req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res

    def rollback(self, tenant_id: str) -> Dict[str, Any]:
        t = tenant_id.encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_registry_rollback(self._handle, t, len(t)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["deployment"]

    def invoke(
        self,
        tenant_id: str,
        function: str,
        args: Any = None,
        *,
        timeout_ms: Optional[int] = None,
        max_instructions: Optional[int] = None,
        limits: Optional[Dict[str, Any]] = None,
        cancel_token: Optional[CancelToken] = None,
    ) -> Dict[str, Any]:
        lim = dict(limits or {})
        if timeout_ms is not None:
            lim["timeout_ms"] = timeout_ms
        if max_instructions is not None:
            lim["max_instructions"] = max_instructions
        if self._lib._native_jin:
            _check_native_limits(lim)
            value = self.invoke_bin(tenant_id, function, args, cancel_token=cancel_token, **lim)
            return {"ok": True, "value": value, "outcome": "ok"}
        req = json.dumps({
            "tenant_id": tenant_id,
            "function": function,
            "args": [] if args is None else args,
            "limits": lim,
        }).encode("utf-8")
        cancel_h = cancel_token.handle if cancel_token else 0
        res = _take_json(self._lib, self._lib.qi_runtime_registry_invoke(self._handle, req, len(req), cancel_h))
        if not res.get("ok"):
            raise QiInvocationError(res)
        return res

    def invoke_pod(
        self,
        tenant_id: str,
        function: str,
        in_bytes: bytes | bytearray | memoryview,
        out_cap: int,
        *,
        max_instructions: int = 0,
        timeout_ms: int = 0,
        cancel_token: Optional[CancelToken] = None,
    ) -> bytes:
        """Zero-JSON multi-tenant binary POD invocation (`QI_JIN_POD_ABI_V1`)."""
        t_b = tenant_id.encode("utf-8")
        f_b = function.encode("utf-8")
        in_buf = (ctypes.c_ubyte * len(in_bytes)).from_buffer_copy(in_bytes) if len(in_bytes) else None
        out_buf = (ctypes.c_ubyte * out_cap)() if out_cap else None
        written = ctypes.c_size_t(0)
        cancel_h = cancel_token.handle if cancel_token else 0
        rc = int(
            self._lib.qi_runtime_registry_invoke_pod(
                self._handle,
                t_b,
                len(t_b),
                f_b,
                len(f_b),
                in_buf,
                len(in_bytes),
                out_buf,
                out_cap,
                ctypes.byref(written),
                max_instructions,
                timeout_ms,
                cancel_h,
            )
        )
        if rc != 0:
            raise QiInvocationError({"ok": False, "status": rc, "stage": "pod", "code": f"QI_POD_{rc}", "message": f"qi_runtime_registry_invoke_pod failed with status {rc}"})
        return bytes(out_buf[: written.value]) if out_buf is not None else b""

    def invoke_bin(
        self,
        tenant_id: str,
        function: str,
        args: Any = None,
        *,
        max_instructions: int = 0,
        timeout_ms: int = 0,
        cancel_token: Optional[CancelToken] = None,
    ) -> Any:
        """Zero-JSON multi-tenant binary wire invocation (`QI_BIN_ABI_V1`), returning the decoded value directly."""
        t_b = tenant_id.encode("utf-8")
        f_b = function.encode("utf-8")
        frame = encode_bin_args(args)
        cancel_h = cancel_token.handle if cancel_token else 0
        raw = _take_bytes(
            self._lib,
            self._lib.qi_runtime_registry_invoke_bin(
                self._handle,
                t_b,
                len(t_b),
                f_b,
                len(f_b),
                frame,
                len(frame),
                max_instructions,
                timeout_ms,
                cancel_h,
            ),
        )
        status, value = decode_bin_response(raw)
        if status != 0:
            raise QiInvocationError(value)
        return value

    def prometheus_metrics(self) -> str:
        res = _take_json(self._lib, self._lib.qi_runtime_registry_metrics(self._handle))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return str(res["prometheus"])

    def recent_audits(self, limit: int = 50) -> List[Dict[str, Any]]:
        res = _take_json(self._lib, self._lib.qi_runtime_registry_audits(self._handle, limit))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return list(res["audits"])

    def recent_shadow_diffs(self, limit: int = 50) -> List[Dict[str, Any]]:
        res = _take_json(self._lib, self._lib.qi_runtime_registry_audits(self._handle, limit))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return list(res.get("shadow_diffs", []))

    def close(self) -> None:
        if self._handle > 0:
            self._lib.qi_runtime_registry_free(self._handle)
            self._handle = 0

    def __enter__(self) -> "RuleRegistry":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        self.close()


class QiRuntime:
    """Entry point for compiling/loading Qi rule cartridges in Python hosts."""

    def __init__(self, lib_path: Optional[str] = None):
        self._lib = _load_capi(lib_path)
        self.abi_version = int(self._lib.qi_runtime_abi_version())

    def compile(
        self,
        source: str,
        *,
        name: str = "src/main.qi",
        include_std: str = "auto",
    ) -> Program:
        handle = ctypes.c_int64(0)
        if self._lib._native_jin:
            raw = source.encode("utf-8")
            res = _take_json(self._lib, self._lib.qi_runtime_compile_source(raw, len(raw), ctypes.byref(handle)))
        else:
            req = json.dumps({"name": name, "source": source, "include_std": include_std}).encode("utf-8")
            res = _take_json(self._lib, self._lib.qi_runtime_compile(req, len(req), ctypes.byref(handle)))
        if not res.get("ok") or handle.value <= 0:
            raise QiRuntimeError(res)
        return Program(self._lib, int(handle.value), res)

    def compile_files(
        self,
        files: List[Dict[str, str]],
        *,
        include_std: str = "auto",
    ) -> Program:
        if self._lib._native_jin:
            raise QiRuntimeError({"code": "LegacyOnly", "stage": "compile_files", "message": "Requires the legacy C ABI"})
        req = json.dumps({"files": files, "include_std": include_std}).encode("utf-8")
        handle = ctypes.c_int64(0)
        res = _take_json(self._lib, self._lib.qi_runtime_compile(req, len(req), ctypes.byref(handle)))
        if not res.get("ok") or handle.value <= 0:
            raise QiRuntimeError(res)
        return Program(self._lib, int(handle.value), res)

    def compile_to_artifact(
        self,
        source: str,
        *,
        name: str = "src/main.qi",
        include_std: str = "auto",
    ) -> bytes:
        req = json.dumps({"name": name, "source": source, "include_std": include_std}).encode("utf-8")
        if self._lib._native_jin:
            req = json.dumps({"source": source}, ensure_ascii=False).encode("utf-8")
            raw = _take_bytes(self._lib, self._lib.qi_runtime_compile_to_artifact(req, len(req)))
            if raw.startswith(b"LYIBC\0"):
                return raw
            raise QiRuntimeError(json.loads(raw))
        res = _take_json(self._lib, self._lib.qi_runtime_compile_to_artifact(req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return bytes.fromhex(res["artifact_hex"])

    def sign_artifact(
        self,
        private_pkcs8_hex: str,
        tenant_id: str,
        rule_version: str,
        artifact_bytes: bytes,
    ) -> Dict[str, Any]:
        return self.sign_rule(
            private_pkcs8_hex,
            tenant_id,
            rule_version,
            artifact_bytes.hex(),
            payload_kind="artifact_hex",
        )

    def load_artifact(self, artifact_bytes: bytes) -> Program:
        handle = ctypes.c_int64(0)
        res = _take_json(
            self._lib,
            self._lib.qi_runtime_load_artifact(artifact_bytes, len(artifact_bytes), ctypes.byref(handle)),
        )
        if not res.get("ok") or handle.value <= 0:
            raise QiRuntimeError(res)
        return Program(self._lib, int(handle.value), res)

    def cancel_token(self) -> CancelToken:
        return CancelToken(self._lib)

    def registry(self) -> RuleRegistry:
        return RuleRegistry(self._lib)

    def keygen(self) -> Dict[str, str]:
        res = _take_json(self._lib, self._lib.qi_runtime_keygen())
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return {"private_pkcs8_hex": res["private_pkcs8_hex"], "public_key_hex": res["public_key_hex"]}

    def sign_rule(
        self,
        private_pkcs8_hex: str,
        tenant_id: str,
        rule_version: str,
        payload_utf8: str,
        *,
        payload_kind: str = "sources",
    ) -> Dict[str, Any]:
        if self._lib._native_jin:
            raise QiRuntimeError({"code": "LegacyOnly", "stage": "sign_rule", "message": "Requires the legacy C ABI"})
        req = json.dumps({
            "private_pkcs8_hex": private_pkcs8_hex,
            "tenant_id": tenant_id,
            "rule_version": rule_version,
            "payload_kind": payload_kind,
            "payload_utf8": payload_utf8,
        }).encode("utf-8")
        res = _take_json(self._lib, self._lib.qi_runtime_sign_rule(req, len(req)))
        if not res.get("ok"):
            raise QiRuntimeError(res)
        return res["envelope"]

    def live_handle_count(self) -> int:
        return int(self._lib.qi_runtime_live_handle_count())

    def math_route_frame(self, in_64: bytes) -> bytes:
        if self._lib._native_jin:
            raise QiRuntimeError({"code": "LegacyOnly", "stage": "math_route_frame", "message": "Requires the legacy C ABI"})
        """Evaluates Qi's unified 64B -> 32B `qi_std.math` router zero-JSON."""
        if len(in_64) != 64:
            raise ValueError("math_route_frame requires exactly 64 input bytes")
        in_buf = ctypes.create_string_buffer(in_64, 64)
        out_buf = ctypes.create_string_buffer(32)
        rc = int(self._lib.qi_runtime_math_route_frame(in_buf, out_buf))
        if rc != 0:
            raise QiInvocationError({"ok": False, "status": rc, "stage": "math", "code": f"QI_POD_{rc}", "message": f"math_route_frame failed ({rc})"})
        return out_buf.raw

    def route_math_op(
        self,
        workload_kind: int,
        payload_bytes: int,
        dim: int,
        *,
        rank: int = 0,
        density_permille: int = 0,
        device: int = 0,
        precision: int = 0,
        flags: int = 0,
    ) -> Dict[str, int]:
        if self._lib._native_jin:
            raise QiRuntimeError({"code": "LegacyOnly", "stage": "route_math_op", "message": "Requires the legacy C ABI"})
        """Packs a 64B `MathWorkloadFrame` and unpacks the 32B `MathRouteFrame`."""
        in_64 = struct.pack("<8q", workload_kind, payload_bytes, dim, rank, density_permille, device, precision, flags)
        backend, engine_id, status, reason_code = struct.unpack("<4q", self.math_route_frame(in_64))
        return {
            "backend": backend,
            "engine_id": engine_id,
            "status": status,
            "reason_code": reason_code,
        }

    def load_jin_library(self, path: str, *, expected_sha256_hex: Optional[str] = None) -> "JinLibrary":
        if self._lib._native_jin:
            raise QiRuntimeError({"code": "LegacyOnly", "stage": "load_jin_library", "message": "Requires the legacy C ABI"})
        """Loads a native Jin v30.1 `lyi-cabi/1.0` shared library with mandatory contract handshake."""
        return JinLibrary(self._lib, path, expected_sha256_hex=expected_sha256_hex)

    def __enter__(self) -> "QiRuntime":
        return self

    def __exit__(self, *_: Any) -> None:
        pass


class JinBoundSymbol:
    """Pre-bound zero-alloc TLS-cached `jin_pod_v1_*` export from a verified Jin library."""

    def __init__(self, lib: ctypes.CDLL, handle: int, symbol: str):
        self._lib = lib
        self._handle = handle
        self.symbol = symbol

    def invoke(
        self,
        in_bytes: bytes,
        out_size: int,
        *,
        cancel_token: Optional[CancelToken] = None,
        timeout_ms: int = 0,
    ) -> bytes:
        if self._handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "jin", "message": "Jin symbol handle is closed"})
        in_buf = ctypes.create_string_buffer(in_bytes, len(in_bytes))
        out_buf = ctypes.create_string_buffer(out_size)
        written = ctypes.c_size_t(0)
        cancel_h = cancel_token.handle if cancel_token is not None else 0
        rc = int(
            self._lib.qi_runtime_jin_invoke_bound_pod_v1(
                self._handle,
                in_buf,
                len(in_bytes),
                out_buf,
                out_size,
                ctypes.byref(written),
                cancel_h,
                int(timeout_ms),
            )
        )
        if rc != 0:
            raise QiInvocationError({"ok": False, "status": rc, "stage": "jin", "code": f"QI_POD_{rc}", "message": f"jin_invoke_bound_pod_v1 failed ({rc})"})
        return out_buf.raw[: written.value]

    def close(self) -> None:
        if self._handle > 0:
            self._lib.qi_runtime_jin_free_symbol(self._handle)
            self._handle = 0

    def __enter__(self) -> "JinBoundSymbol":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass


class JinLibrary:
    """Verified Jin v30.1 `lyi-cabi/1.0` native shared library handle."""

    def __init__(self, lib: ctypes.CDLL, path: str, *, expected_sha256_hex: Optional[str] = None):
        self._lib = lib
        path_b = path.encode("utf-8")
        sha_b = expected_sha256_hex.encode("utf-8") if expected_sha256_hex else b""
        h = int(lib.qi_runtime_jin_load_library(path_b, len(path_b), sha_b if sha_b else None, len(sha_b)))
        if h <= 0:
            raise QiRuntimeError({"code": "JinLoadFailed", "stage": "jin", "message": f"failed to load Jin library `{path}`"})
        self._handle = h

    @property
    def contract_sha256_hex(self) -> str:
        if self._handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "jin", "message": "Jin library handle is closed"})
        out = ctypes.create_string_buffer(32)
        rc = int(self._lib.qi_runtime_jin_contract_sha256(self._handle, out))
        if rc != 0:
            raise QiRuntimeError({"code": f"QI_POD_{rc}", "stage": "jin", "message": "failed to read Jin contract sha256"})
        return out.raw.hex()

    def bind_pod_v1(self, symbol: str) -> JinBoundSymbol:
        if self._handle <= 0:
            raise QiRuntimeError({"code": "ClosedHandle", "stage": "jin", "message": "Jin library handle is closed"})
        sym_b = symbol.encode("utf-8")
        h = int(self._lib.qi_runtime_jin_bind_pod_v1(self._handle, sym_b, len(sym_b)))
        if h <= 0:
            raise QiRuntimeError({"code": "JinBindFailed", "stage": "jin", "message": f"failed to bind Jin symbol `{symbol}`"})
        return JinBoundSymbol(self._lib, h, symbol)

    def close(self) -> None:
        if self._handle > 0:
            self._lib.qi_runtime_jin_free_library(self._handle)
            self._handle = 0

    def __enter__(self) -> "JinLibrary":
        return self

    def __exit__(self, *_: Any) -> None:
        self.close()

    def __del__(self) -> None:
        try:
            self.close()
        except Exception:
            pass
