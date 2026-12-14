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

/* ---------- Canonical Jin v30.1 <-> Qi Shared Zero-JSON POD Contracts ---------- */

/* 1. JTP-1 Zero-Copy Tensor Descriptor (`TensorView128` = 128 bytes = 16 x int64_t) */
#define QI_JTP1_MAGIC              0x3150544AU /* "JTP1" LE */
#define QI_JTP1_VERSION            1U

#define QI_JTP1_DTYPE_F64          1U
#define QI_JTP1_DTYPE_F32          2U
#define QI_JTP1_DTYPE_F16          3U
#define QI_JTP1_DTYPE_BF16         4U
#define QI_JTP1_DTYPE_FP8_E4M3     5U
#define QI_JTP1_DTYPE_I64          6U
#define QI_JTP1_DTYPE_I32          7U
#define QI_JTP1_DTYPE_I8           8U
#define QI_JTP1_DTYPE_U8           9U
#define QI_JTP1_DTYPE_Q8_64        10U
#define QI_JTP1_DTYPE_Q4_0         11U
#define QI_JTP1_DTYPE_Q2_32        12U
#define QI_JTP1_DTYPE_BITNET_158   13U
#define QI_JTP1_DTYPE_PGA3D_MOTOR  14U
#define QI_JTP1_DTYPE_BALL_F64     15U

#define QI_JTP1_DEV_CPU_FLAT       0U
#define QI_JTP1_DEV_CPU_RESIDENT   1U
#define QI_JTP1_DEV_CPU_PINNED     2U
#define QI_JTP1_DEV_CUDA_VRAM      3U
#define QI_JTP1_DEV_VULKAN_VRAM    4U
#define QI_JTP1_DEV_METAL_SHARED   5U

#define QI_JTP1_FLAG_CONTIGUOUS    1U
#define QI_JTP1_FLAG_QUANT_BLOCK   2U
#define QI_JTP1_FLAG_READONLY      4U
#define QI_JTP1_FLAG_HAS_CRC32     8U

typedef struct QiTensorView128 {
    int64_t magic_ver_flags; /* low32=0x3150544A ("JTP1"), bits 32..47=ver(1), bits 48..63=flags */
    int64_t dtype_ndim_dev;  /* b0=dtype(1..15), b1=ndim(1..4), b2=device(0..5), b3=align_log2, hi32=crc32 */
    int64_t data_ref;        /* 64B-aligned JTP_BUNDLE offset or jin_resident_store/VRAM handle */
    int64_t byte_len;        /* exact payload bytes */
    int64_t shape_0;
    int64_t shape_1;
    int64_t shape_2;
    int64_t shape_3;
    int64_t stride_0;        /* byte stride along axis 0 (O(1) zero-copy transpose & slice) */
    int64_t stride_1;
    int64_t stride_2;
    int64_t stride_3;
    int64_t scale_ref;       /* quantized block scale offset/handle */
    int64_t aux_ref;         /* zero-point / BallF64 radius offset/handle */
    int64_t epoch_gen;       /* ABA / generational safety token */
    int64_t meta_hash;       /* logical element count or structural fingerprint */
} QiTensorView128;

/* 2. `jin snap --guard-qi-dll` Binary Gate (`SnapGuardPod64` -> `SnapGuardDecision32`) */
#define QI_SGP1_MAGIC              0x31504753U /* "SGP1" LE */
#define QI_SGP1_VERSION            1U

#define QI_SNAP_REASON_OK                       0
#define QI_SNAP_REASON_MISSING_LICENSE          1
#define QI_SNAP_REASON_MONOLITH_LINES           2
#define QI_SNAP_REASON_TOO_MANY_LARGE_ARTIFACTS 3
#define QI_SNAP_REASON_TOTAL_LARGE_MB_EXCEEDED  4
#define QI_SNAP_REASON_BAD_MAGIC                5

typedef struct QiSnapGuardPod64 {
    int64_t magic_ver;       /* low32=0x31504753 ("SGP1"), bits 32..47=ver(1) */
    int64_t has_license;     /* 1=LICENSE present, 0=missing */
    int64_t src_files;
    int64_t changed_files;
    int64_t large_artifacts;
    int64_t src_bytes;
    int64_t max_file_lines;  /* max changed source lines (blocks monolith files) */
    int64_t total_large_mb;
} QiSnapGuardPod64;

typedef struct QiSnapGuardDecision32 {
    int64_t allowed;         /* 1=allow, 0=block */
    int64_t reason_code;     /* 0=OK, 1=no LICENSE, 2=monolith lines, 3=large_artifacts, 4=total_mb, 5=bad magic */
    int64_t max_lines_seen;
    int64_t policy_ver;
} QiSnapGuardDecision32;

/* 3. Jin v30.1 `lyi-cabi/1.0` & Tier-2 Math Frames (`QiMotor64`, `QiBallF64`) */
#define QI_JIN_CABI_API_VERSION_V1 65536
#define QI_JIN_STATUS_OK           0
#define QI_JIN_STATUS_CAPACITY     1
#define QI_JIN_STATUS_OVERFLOW     2
#define QI_JIN_STATUS_ENCODING     3
#define QI_JIN_STATUS_ARGUMENT     4
#define QI_JIN_STATUS_PROVIDER     5
#define QI_JIN_STATUS_LENGTH       6
#define QI_JIN_STATUS_BUSY         7

typedef struct QiMotor64 {
    double s;   /* [0] scalar (1) */
    double qx;  /* [1] e23 */
    double qy;  /* [2] e31 */
    double qz;  /* [3] e12 */
    double dx;  /* [4] e01 */
    double dy;  /* [5] e02 */
    double dz;  /* [6] e03 */
    double dp;  /* [7] e0123 */
} QiMotor64;

typedef struct QiBallF64 {
    double mid; /* midpoint */
    double rad; /* non-negative certified rounding radius (>= 0.0) */
} QiBallF64;

/* 4. Hardware-Agnostic Machine Profile (`QiMachineProfile128` = 128 bytes, magic "MP10") */
#define QI_MP10_MAGIC              0x3031504DU /* "MP10" LE */
#define QI_MP10_VERSION            1U
#define QI_MP10_BUS_UNKNOWN        0
#define QI_MP10_BUS_USB            7
#define QI_MP10_BUS_RAID           8
#define QI_MP10_BUS_SAS            10
#define QI_MP10_BUS_SATA           11
#define QI_MP10_BUS_VIRTUAL        14
#define QI_MP10_BUS_NVME           17

typedef struct QiMachineProfile128 {
    int64_t magic_ver;
    int64_t logical_cores;
    int64_t physical_cores;
    int64_t l3_groups;
    int64_t l3_size_bytes;
    int64_t ram_total_mb;
    int64_t ram_avail_mb;
    int64_t cuda_devices;
    int64_t cuda_vram_mb;
    int64_t has_vulkan;
    int64_t volume_count;
    int64_t hot_vol_idx;
    int64_t hot_vol_bus;
    int64_t hot_free_gb;
    int64_t cold_vol_idx;
    int64_t cold_free_gb;
} QiMachineProfile128;

/**
 * Opaque 16-byte C99 read-only byte-slice view descriptor (RFC-QI-01).
 * Strictly validated at entry for `len >= 0`, `len <= max_view_bytes`, and
 * `len == 0 || ptr != NULL` before any byte is read.
 */
typedef struct QiBytesView {
    const uint8_t *ptr;
    int64_t len;
} QiBytesView;

#if defined(__STDC_VERSION__) && __STDC_VERSION__ >= 201112L
_Static_assert(sizeof(QiTensorView128) == 128, "QiTensorView128 must be exactly 128 bytes");
_Static_assert(sizeof(QiSnapGuardPod64) == 64, "QiSnapGuardPod64 must be exactly 64 bytes");
_Static_assert(sizeof(QiSnapGuardDecision32) == 32, "QiSnapGuardDecision32 must be exactly 32 bytes");
_Static_assert(sizeof(QiMotor64) == 64, "QiMotor64 must be exactly 64 bytes");
_Static_assert(sizeof(QiBallF64) == 16, "QiBallF64 must be exactly 16 bytes");
_Static_assert(sizeof(QiMachineProfile128) == 128, "QiMachineProfile128 must be exactly 128 bytes");
_Static_assert(sizeof(QiBytesView) == 16, "QiBytesView must be exactly 16 bytes");
#endif

/**
 * Zero-JSON, zero-allocation W^X JIT invocation for Qi functions taking any mix of
 * `@layout(c)` POD structs/scalars and read-only `QiBytesView` slices (including
 * compile-time Byte-Class `.rodata` Auto-AC DFAs), returning a non-escaping POD/scalar.
 * Pass `max_view_bytes == 0` for the default 4 MiB ceiling.
 */
int32_t qi_runtime_invoke_view(
    int64_t fn_handle,
    const uint8_t *pod_in_ptr,
    size_t pod_in_len,
    const QiBytesView *views_ptr,
    size_t views_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_len_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle,
    size_t max_view_bytes
);

/* ---------- Batch Zero-JSON Frame Execution (`Frame` / `POD` Batch Fast Path) ---------- */

/**
 * Executes `count` contiguous packed fixed-layout frames in one C ABI crossing,
 * eliminating per-call FFI/ctypes/N-API overhead while enforcing cancellation and deadlines.
 */
int32_t qi_runtime_invoke_frame_batch(
    int64_t fn_handle,
    size_t count,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_frames_executed,
    size_t *out_bytes_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/** Backward-compatible alias for `qi_runtime_invoke_frame_batch`. */
int32_t qi_runtime_invoke_pod_batch(
    int64_t fn_handle,
    size_t count,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_frames_executed,
    size_t *out_bytes_written,
    uint64_t max_instructions,
    uint64_t timeout_ms,
    int64_t cancel_handle
);

/* ---------- Verified Non-Matrix Mathematical Computing Engines (`qi_runtime_math_*`) ---------- */

#define QI_MATH_WORKLOAD_NONLINEAR_FLOAT       0U
#define QI_MATH_WORKLOAD_EXACT_SECURITY        1U
#define QI_MATH_WORKLOAD_CONTROL_FRAME         2U
#define QI_MATH_WORKLOAD_CPU_ORTHOGONAL_BRIDGE 3U
#define QI_MATH_WORKLOAD_GPU_DENSE_BATCH       4U
#define QI_MATH_WORKLOAD_HIGHD_PARTICLE_VAULT  5U
#define QI_MATH_WORKLOAD_LOWD_3D_SPATIAL       6U
#define QI_MATH_WORKLOAD_SPARSE_SEMIRING_GRAPH 7U

#define QI_MATH_ROUTE_KEEP_GPU_EXACT_OR_SPLIT_BF16 0
#define QI_MATH_ROUTE_KEEP_CPU_EXACT_DETERMINISTIC 1
#define QI_MATH_ROUTE_CPU_PINNED_ASYNC_FRAME       2
#define QI_MATH_ROUTE_CPU_BUTTERFLY_FWHT           3
#define QI_MATH_ROUTE_CPU_SMALL_DENSE_OR_GIVENS    4
#define QI_MATH_ROUTE_CPU_HADAMARD_BITPLANE_VAULT  5
#define QI_MATH_ROUTE_CPU_SPATIAL_MULTIPOLE_3D     6
#define QI_MATH_ROUTE_CPU_SPARSE_SEMIRING_GRAPH    7

int32_t qi_runtime_math_route_hetero_op(uint32_t workload_kind, size_t payload_bytes, size_t dim);

int32_t qi_runtime_math_split_bf16_pack(
    const float *src_f32,
    size_t count,
    uint16_t *out_hi_bf16,
    uint16_t *out_lo_u16
);
int32_t qi_runtime_math_split_bf16_unpack(
    const uint16_t *hi_bf16,
    const uint16_t *lo_u16,
    size_t count,
    float *out_f32
);

int64_t qi_runtime_math_butterfly_create(size_t dim, uint64_t seed);
int32_t qi_runtime_math_butterfly_apply(
    int64_t handle,
    const float *in_f32,
    float *out_f32,
    size_t len,
    int32_t inverse
);
int32_t qi_runtime_math_butterfly_free(int64_t handle);

int64_t qi_runtime_math_vault_create(size_t dim, size_t capacity, uint64_t seed);
int32_t qi_runtime_math_vault_extend_f32(int64_t handle, const float *flat_vecs, size_t num_vecs);
int32_t qi_runtime_math_vault_search_top_k(
    int64_t handle,
    const float *query_f32,
    size_t query_len,
    size_t top_k,
    size_t shortlist,
    uint32_t *out_ids,
    float *out_scores,
    size_t *out_count
);
int32_t qi_runtime_math_vault_free(int64_t handle);

int64_t qi_runtime_math_spatial3d_create(
    const float *xyz_flat,
    const uint32_t *cluster_ids,
    size_t num_points,
    size_t num_clusters
);
int32_t qi_runtime_math_spatial3d_query(
    int64_t handle,
    float qx,
    float qy,
    float qz,
    size_t top_k,
    uint32_t *out_ids,
    float *out_dist_sq,
    size_t *out_count,
    size_t *out_evaluated
);
int32_t qi_runtime_math_spatial3d_free(int64_t handle);

int64_t qi_runtime_math_graph_create(size_t num_nodes);
int32_t qi_runtime_math_graph_add_edge(int64_t handle, size_t src, size_t dst, int32_t weight);
int32_t qi_runtime_math_graph_tropical_shortest(
    int64_t handle,
    size_t src,
    int32_t *out_dist,
    size_t out_len
);
int32_t qi_runtime_math_graph_free(int64_t handle);

/* ── v1.8.0: Unified `qi_std.math` 64B -> 32B Router & Live Jin `lyi-cabi/1.0` Bridge ── */
int32_t qi_runtime_math_route_frame(const uint8_t *in_64, uint8_t *out_32);

int64_t qi_runtime_jin_load_library(
    const uint8_t *path_ptr,
    size_t path_len,
    const uint8_t *expected_sha256_hex_ptr,
    size_t expected_sha256_hex_len
);
int32_t qi_runtime_jin_contract_sha256(int64_t lib_handle, uint8_t *out_32);
int32_t qi_runtime_jin_invoke_pod_v1(
    int64_t lib_handle,
    const uint8_t *symbol_ptr,
    size_t symbol_len,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_written,
    int64_t cancel_handle,
    uint64_t timeout_ms
);
int32_t qi_runtime_jin_free_library(int64_t lib_handle);

int64_t qi_runtime_jin_bind_pod_v1(
    int64_t lib_handle,
    const uint8_t *symbol_ptr,
    size_t symbol_len
);
int32_t qi_runtime_jin_invoke_bound_pod_v1(
    int64_t sym_handle,
    const uint8_t *in_ptr,
    size_t in_len,
    uint8_t *out_ptr,
    size_t out_cap,
    size_t *out_written,
    int64_t cancel_handle,
    uint64_t timeout_ms
);
int32_t qi_runtime_jin_free_symbol(int64_t sym_handle);

/* ── v2.0-M1: Unified `.qicart` v2 Signed Cartridges & Embeddable AI-to-Qi Closed-Loop C ABI ── */

/**
 * Compiles (or takes `artifact_hex`) and Ed25519-signs a unified `.qicart` v2 cartridge envelope,
 * optionally writing it to `out_path`. Release returned `QiByteBuffer` via `qi_runtime_buffer_free`.
 */
QiByteBuffer qi_runtime_pack_qicart_v2_json(
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

/**
 * Verifies a `.qicart` v2 cartridge (inline JSON or disk `path`) against trusted Ed25519 keys,
 * revocation list, anti-rollback `min_version_seq`, and least-privilege `allowed_permissions`.
 * Release returned `QiByteBuffer` via `qi_runtime_buffer_free`.
 */
QiByteBuffer qi_runtime_verify_qicart_v2_json(
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

/**
 * Verifies and loads a `.qicart` v2 file directly from disk into a live `program_handle`
 * ready for `qi_runtime_bind_function` + `qi_runtime_invoke_pod` / `qi_runtime_invoke_bin`.
 * Release returned `QiByteBuffer` via `qi_runtime_buffer_free` and positive handle via `qi_runtime_program_free`.
 */
QiByteBuffer qi_runtime_load_qicart_v2_file(
    const uint8_t *path_ptr,
    size_t path_len,
    const uint8_t *policy_json_ptr,
    size_t policy_json_len,
    int64_t *program_handle_out
);

/**
 * Returns Qi's official always-synced AI coding-agent spec card (`llms.txt`) as UTF-8 JSON.
 * Release returned `QiByteBuffer` via `qi_runtime_buffer_free`.
 */
QiByteBuffer qi_runtime_agent_spec_card(void);

/**
 * Runs Qi's official embeddable AI-to-Qi closed loop: deterministic LLM reflex auto-heal
 * + bounded Shadow dry-run (with optional baseline diff) + optional Ed25519 `.qicart` v2 seal.
 * Release returned `QiByteBuffer` via `qi_runtime_buffer_free`.
 */
QiByteBuffer qi_runtime_agent_heal_and_pack_json(
    const uint8_t *req_json_ptr,
    size_t req_json_len
);

#ifdef __cplusplus
}
#endif

#endif /* QI_RUNTIME_CAPI_H */
