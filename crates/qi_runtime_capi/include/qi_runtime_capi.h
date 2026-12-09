#ifndef QI_RUNTIME_CAPI_H
#define QI_RUNTIME_CAPI_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Owned UTF-8 JSON buffer returned across the Qi C ABI boundary.
 * Callers must release every returned buffer exactly once via `qi_runtime_buffer_free`.
 */
typedef struct QiByteBuffer {
    uint8_t *ptr;
    size_t len;
    size_t cap;
} QiByteBuffer;

/** Returns the universal C ABI protocol version (currently 1). */
uint32_t qi_runtime_abi_version(void);

/**
 * Compiles one or more Qi sources into a verified in-memory rule program.
 * Input UTF-8 JSON:
 *   {"name": "rule.qi", "source": "...", "include_std": "auto|all|none"}
 * or
 *   {"files": [{"name": "src/main.qi", "text": "..."}], "include_std": "auto"}
 * On success, writes a positive handle into `*program_handle_out` (if non-null)
 * and returns `{"ok": true, "program_handle": ..., "program_sha256": "...", "functions": [...]}`.
 */
QiByteBuffer qi_runtime_compile(
    const uint8_t *req_json_ptr,
    size_t req_json_len,
    int64_t *program_handle_out
);

/**
 * Compiles one or more Qi sources directly to portable `.lybc` bytes (returned hex-encoded in JSON).
 * Enables zero-compile signing and deployment into production multi-tenant registries.
 */
QiByteBuffer qi_runtime_compile_to_artifact(
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

/**
 * Loads and verifies a precompiled `.lybc` (v11-v13 typed) rule cartridge.
 * Writes a positive handle into `*program_handle_out` (if non-null) on success.
 */
QiByteBuffer qi_runtime_load_artifact(
    const uint8_t *artifact_ptr,
    size_t artifact_len,
    int64_t *program_handle_out
);

/**
 * Binds a function by name, optionally validating against `sig_json_ptr`
 * (e.g. `{"parameters":[{"kind":"Int"}],"return_type":{"kind":"Int"}}` or empty).
 * Writes a positive handle into `*fn_handle_out` (if non-null) on success.
 */
QiByteBuffer qi_runtime_bind_function(
    int64_t program_handle,
    const uint8_t *fn_name_ptr,
    size_t fn_name_len,
    const uint8_t *sig_json_ptr,
    size_t sig_json_len,
    int64_t *fn_handle_out
);

/** Creates an external cooperative cancellation token handle (>0 on success). */
int64_t qi_runtime_cancel_token_create(void);

/** Triggers cooperative cancellation on an active token handle. Returns 0 on success. */
int32_t qi_runtime_cancel_token_cancel(int64_t cancel_handle);

/** Returns 1 if cancelled, 0 if active, negative if invalid handle. */
int32_t qi_runtime_cancel_token_is_cancelled(int64_t cancel_handle);

/** Releases a cancellation token handle. Returns 0 on success. */
int32_t qi_runtime_cancel_token_free(int64_t cancel_handle);

/**
 * Invokes a bound Qi function with JSON arguments and optional 3-stage limits JSON.
 * `cancel_handle` may be 0 when no external cancellation token is needed.
 * Returns UTF-8 JSON:
 *   Success: {"ok": true, "outcome": "ok", "value": ..., "stdout": "...", "usage": {...}}
 *   Failure: {"ok": false, "outcome": "limit_exceeded|cancelled|invalid_input|source_failure", ...}
 */
QiByteBuffer qi_runtime_invoke(
    int64_t program_handle,
    int64_t fn_handle,
    const uint8_t *args_json_ptr,
    size_t args_json_len,
    const uint8_t *limits_json_ptr,
    size_t limits_json_len,
    int64_t cancel_handle
);

/** Releases a compiled/loaded program handle. Returns 0 on success. */
int32_t qi_runtime_program_free(int64_t program_handle);

/** Releases a bound function handle. Returns 0 on success. */
int32_t qi_runtime_function_free(int64_t fn_handle);

/** Creates a thread-safe multi-tenant rule registry handle (>0 on success). */
int64_t qi_runtime_registry_create(void);

/**
 * Atomically deploys or hot-swaps a tenant rule package into the registry.
 * Request JSON supports `"mode": "sources" | "signed_sources" | "artifact_hex" | "signed_artifact" | "promote_shadow" | "clear_shadow"`
 * and optional `"slot": "active" | "shadow"` (defaults to `"active"`).
 */
QiByteBuffer qi_runtime_registry_deploy(
    int64_t registry_handle,
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

/**
 * Configures per-tenant automatic rollback and/or shadow dual-run policy.
 * Request JSON supports:
 *   `{"tenant_id":"...","max_consecutive_failures":2,"rollback_on_limit_exceeded":true,"rollback_on_source_failure":true,"shadow":{"sample_percent":100,"max_instructions":50000,"timeout_ms":20}}`.
 */
QiByteBuffer qi_runtime_registry_set_policy(
    int64_t registry_handle,
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

/** Atomically rolls back a tenant to its previous deployed rule version. */
QiByteBuffer qi_runtime_registry_rollback(
    int64_t registry_handle,
    const uint8_t *tenant_utf8,
    size_t tenant_len
);

/** Routes and executes an invocation for `tenant_id` with full audit & metrics recording. */
QiByteBuffer qi_runtime_registry_invoke(
    int64_t registry_handle,
    const uint8_t *req_json_ptr,
    size_t req_json_len,
    int64_t cancel_handle
);

/** Exports Prometheus text metrics for the multi-tenant registry (`{"ok": true, "prometheus": "..."}`). */
QiByteBuffer qi_runtime_registry_metrics(int64_t registry_handle);

/** Returns the most recent structured audit events (`{"ok": true, "audits": [...]}`). */
QiByteBuffer qi_runtime_registry_audits(int64_t registry_handle, size_t limit);

/** Releases a multi-tenant registry handle. Returns 0 on success. */
int32_t qi_runtime_registry_free(int64_t registry_handle);

/** Returns total live handles across programs, functions, cancel tokens, and registries. */
uint64_t qi_runtime_live_handle_count(void);

/** Generates a fresh Ed25519 PKCS8 private key + raw 32-byte public key (both hex-encoded in JSON). */
QiByteBuffer qi_runtime_keygen(void);

/**
 * Signs a rule cartridge payload with an Ed25519 PKCS8 private key (hex-encoded)
 * and returns a `SignedRuleEnvelope` JSON ready for `qi_runtime_registry_deploy`.
 */
QiByteBuffer qi_runtime_sign_rule(
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

/** Releases a `QiByteBuffer` returned by this library. Safe on empty buffers. */
void qi_runtime_buffer_free(QiByteBuffer buffer);

/* ---------- Zero-JSON Binary POD C ABI (`QI_JIN_POD_ABI_V1`) ---------- */

#define QI_POD_OK 0
#define QI_POD_ERR_INVALID_HANDLE 1
#define QI_POD_ERR_LAYOUT_MISMATCH 2
#define QI_POD_ERR_INVALID_VALUE 3
#define QI_POD_ERR_LIMIT_EXCEEDED 4
#define QI_POD_ERR_CANCELLED 5
#define QI_POD_ERR_RUNTIME 6

/**
 * Queries the exact little-endian C99 `#[repr(C)]` input and output byte sizes
 * for a bound POD-compatible Qi function. Returns `QI_POD_OK` (0) on success.
 */
int32_t qi_runtime_function_pod_layout(
    int64_t fn_handle,
    size_t *out_in_bytes,
    size_t *out_out_bytes
);

/**
 * Zero-JSON, zero-hex binary POD invocation.
 * Reads fixed-layout C99 bytes from `in_ptr[0..in_len]`, runs under cooperative
 * limits (`max_instructions`, `timeout_ms`, `cancel_handle`), and writes the
 * return POD bytes directly into caller-provided `out_ptr[0..out_cap]`.
 * Zero heap allocation on output. Returns `QI_POD_OK` (0) on success.
 */
int32_t qi_runtime_invoke_pod(
    int64_t fn_handle,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/**
 * Multi-tenant registry variant of `qi_runtime_invoke_pod` with atomic hot-swap
 * draining, Prometheus metrics, and health auto-rollback without JSON overhead.
 */
int32_t qi_runtime_registry_invoke_pod(
    int64_t registry_handle,
    const uint8_t *tenant_ptr,
    size_t tenant_len,
    const uint8_t *fn_name_ptr,
    size_t fn_name_len,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/**
 * Standard C ABI signature for Jin-exported native operator kernels invoked
 * across Qi's `JinBinaryBridge`.
 */
typedef int32_t (*JinKernelExecV1)(
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written,
    const volatile uint8_t *cancel_flag,
    uint64_t deadline_unix_ms
);

/* ---------- Zero-JSON Full-Type Binary Value Wire ABI (`QI_BIN_ABI_V1`) ---------- */

#define QI_BIN_VERSION 1
#define QI_BIN_OK 0
#define QI_BIN_ERR_INVALID_HANDLE 1
#define QI_BIN_ERR_WIRE_FORMAT 2
#define QI_BIN_ERR_INVALID_VALUE 3
#define QI_BIN_ERR_LIMIT_EXCEEDED 4
#define QI_BIN_ERR_CANCELLED 5
#define QI_BIN_ERR_RUNTIME 6

#define QI_BIN_TAG_UNIT 0x00
#define QI_BIN_TAG_FALSE 0x01
#define QI_BIN_TAG_TRUE 0x02
#define QI_BIN_TAG_INT 0x03
#define QI_BIN_TAG_FLOAT 0x04
#define QI_BIN_TAG_STRING 0x05
#define QI_BIN_TAG_LIST 0x06
#define QI_BIN_TAG_STRUCT_POS 0x07
#define QI_BIN_TAG_STRUCT_NAMED 0x08
#define QI_BIN_TAG_ENUM 0x09
#define QI_BIN_TAG_MAP 0x0A
#define QI_BIN_TAG_NONE 0x0B
#define QI_BIN_TAG_SOME 0x0C

/**
 * Zero-JSON full-type binary wire invocation (`QI_BIN_ABI_V1`).
 * Input frame: `[u8 version=1][u32 arg_count_le][tagged_arg_0...]`
 * Return buffer (release via `qi_runtime_buffer_free`):
 *   OK:    `[u8 version=1][u8 0][tagged_return_value]`
 *   Error: `[u8 version=1][u8 1..=6][u32 code_len][code_utf8][u32 msg_len][msg_utf8]`
 */
QiByteBuffer qi_runtime_invoke_bin(
    int64_t fn_handle,
    const uint8_t *args_bin_ptr,
    size_t args_bin_len,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/**
 * Multi-tenant registry variant of `qi_runtime_invoke_bin` (`QI_BIN_ABI_V1`).
 * Release returned `QiByteBuffer` via `qi_runtime_buffer_free`.
 */
QiByteBuffer qi_runtime_registry_invoke_bin(
    int64_t registry_handle,
    const uint8_t *tenant_ptr,
    size_t tenant_len,
    const uint8_t *fn_name_ptr,
    size_t fn_name_len,
    const uint8_t *args_bin_ptr,
    size_t args_bin_len,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/* ---------- Direct File Loaders for Signed Cartridges & .qiaot Native AOT (v1.6.0 P0-1) ---------- */

/**
 * Loads an Ed25519-signed rule cartridge envelope JSON file directly from disk,
 * verifies its Ed25519 signature against `pubkey` (either 64-char hex or a file path
 * containing the 64-char hex public key), and returns a verified `program_handle`
 * ready immediately for `qi_runtime_bind_function` + `qi_runtime_invoke_pod`.
 * Eliminates inline JSON escaping and cold compilation in Jin/C/C++ hosts.
 */
QiByteBuffer qi_runtime_load_signed_cartridge_file(
    const uint8_t *envelope_path_ptr,
    size_t envelope_path_len,
    const uint8_t *pubkey_ptr,
    size_t pubkey_len,
    int64_t *program_handle_out
);

/**
 * Loads a SHA-256-sealed `.qiaot` Native AOT machine-code artifact directly from disk,
 * verifying magic, format version, target ABI, alignment, and FIPS 180-4 SHA-256 digest
 * before mapping W^X RX pages (zero compile latency).
 * Release the handle via `qi_runtime_aot_free`.
 */
QiByteBuffer qi_runtime_load_qiaot_file(
    const uint8_t *qiaot_path_ptr,
    size_t qiaot_path_len,
    int64_t *aot_handle_out
);

/**
 * Zero-JSON scalar POD invocation directly on a loaded `.qiaot` AOT handle.
 * Parameters are read in C99 natural alignment from `in_ptr[0..in_len]`;
 * return scalar is written to `out_ptr[0..out_cap]`. Enforces cooperative limits.
 * Returns `QI_POD_OK` (0) on success.
 */
int32_t qi_runtime_invoke_qiaot_pod(
    int64_t aot_handle,
    const uint8_t *fn_name_ptr,
    size_t fn_name_len,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/** Releases a loaded `.qiaot` AOT module handle. Returns 0 on success. */
int32_t qi_runtime_aot_free(int64_t aot_handle);

/* ---------- Offline SHA-256 Deterministic Binary Transcript C ABI (v1.6.0 P2-1) ---------- */

/** Creates a recording binary transcript handle (>0 on success). Tracked in `live_handle_count`. */
int64_t qi_runtime_transcript_create(void);

/**
 * Records one binary POD invocation (input bytes + output bytes + status code)
 * together with SHA-256 digests of input and output. Returns `QI_POD_OK` (0) on success.
 */
int32_t qi_runtime_transcript_record_pod(
    int64_t transcript_handle,
    const uint8_t *kernel_ptr,
    size_t kernel_len,
    const uint8_t *in_ptr,
    size_t in_len,
    const uint8_t *out_ptr,
    size_t out_len,
    int32_t status_code
);

/**
 * Serializes a recorded transcript to deterministic SHA-256 JSON.
 * If `out_path_len > 0`, writes atomically to `out_path` and returns summary JSON;
 * otherwise returns the full transcript JSON in `QiByteBuffer`.
 */
QiByteBuffer qi_runtime_transcript_flush_json(
    int64_t transcript_handle,
    const uint8_t *out_path_ptr,
    size_t out_path_len
);

/**
 * Opens a recorded transcript JSON file in 100% offline deterministic replay mode.
 * Writes the replay handle into `*transcript_handle_out`.
 */
QiByteBuffer qi_runtime_transcript_open_replay_file(
    const uint8_t *path_ptr,
    size_t path_len,
    int64_t *transcript_handle_out
);

/**
 * Replays the next recorded POD entry offline: strictly verifies `kernel_name`,
 * `input_sha256`, and `output_sha256`, writing byte-identical output bytes to
 * `out_ptr[0..out_cap]` with ZERO live kernel execution.
 */
int32_t qi_runtime_transcript_replay_pod(
    int64_t transcript_handle,
    const uint8_t *kernel_ptr,
    size_t kernel_len,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written
);

/** Releases a recording or replay transcript handle. Returns 0 on success. */
int32_t qi_runtime_transcript_free(int64_t transcript_handle);

/* ---------- Regime-Adaptive Bounded NodeVault C ABI (v1.6.0) ---------- */

/**
 * Creates a Regime-Adaptive bounded NodeVault pool (`max_resident_nodes` hard cap,
 * `max_resident_bytes` byte cap or 0 for unlimited bytes). Tracked in `live_handle_count`.
 */
int64_t qi_runtime_vault_create(size_t max_resident_nodes, size_t max_resident_bytes);

/**
 * Registers a precompiled `.lybc` cold node artifact under `node_id` with default entry `fn_name`.
 * Returns `QI_POD_OK` (0) on success.
 */
int32_t qi_runtime_vault_register_artifact(
    int64_t vault_handle,
    const uint8_t *node_id_ptr,
    size_t node_id_len,
    const uint8_t *fn_name_ptr,
    size_t fn_name_len,
    const uint8_t *artifact_ptr,
    size_t artifact_len
);

/**
 * Executes a NodeVault node on the zero-JSON POD hot path with O(1) TLS snapshot
 * reads, non-blocking cold bypass, and TinyLFU bounded hot-rotation.
 */
int32_t qi_runtime_vault_invoke_pod(
    int64_t vault_handle,
    const uint8_t *node_id_ptr,
    size_t node_id_len,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/** Returns live JSON telemetry (active regime, hit rate, peak slots, evictions, admission_k). */
QiByteBuffer qi_runtime_vault_metrics(int64_t vault_handle);

/** Releases a NodeVault handle. Returns 0 on success. */
int32_t qi_runtime_vault_free(int64_t vault_handle);

#ifdef __cplusplus
}
#endif

#endif /* QI_RUNTIME_CAPI_H */
