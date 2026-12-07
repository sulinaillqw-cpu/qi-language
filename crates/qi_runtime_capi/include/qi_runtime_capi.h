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

#ifdef __cplusplus
}
#endif

#endif /* QI_RUNTIME_CAPI_H */
