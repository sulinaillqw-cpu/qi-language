#ifndef QI_INSPECTION_APPLE_H
#define QI_INSPECTION_APPLE_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/**
 * Owned UTF-8 JSON buffer returned by Qi inspection C ABI functions.
 * Callers must release every returned buffer exactly once via
 * `qi_inspection_buffer_free`.
 */
typedef struct QiByteBuffer {
    uint8_t *ptr;
    size_t len;
    size_t cap;
} QiByteBuffer;

/** Returns the C ABI protocol version (currently 1). */
uint32_t qi_inspection_abi_version(void);

/**
 * Creates a session bound to a local UTF-8 directory path.
 * Returns a positive session handle on success, or <= 0 on error (writing a
 * UTF-8 JSON error payload into `err_out` if non-null).
 */
int64_t qi_inspection_create(
    const uint8_t *directory_utf8,
    size_t directory_len,
    QiByteBuffer *err_out
);

/**
 * Submits a JSON request envelope plus optional raw attachment bytes.
 * Always returns an owned UTF-8 JSON buffer (`outcome`: "accepted" or "error").
 */
QiByteBuffer qi_inspection_submit(
    int64_t handle,
    const uint8_t *envelope_ptr,
    size_t envelope_len,
    const uint8_t *attachment_ptr,
    size_t attachment_len
);

/**
 * Polls the result of a previously submitted request ID.
 * Returns an owned UTF-8 JSON buffer (`pending`, `unknown_request`, completed
 * response payload, or `error`).
 */
QiByteBuffer qi_inspection_poll(int64_t handle, int64_t request_id);

/**
 * Requests cooperative cancellation of a running request ID.
 * Returns an owned UTF-8 JSON buffer containing the cancellation acknowledgement.
 */
QiByteBuffer qi_inspection_cancel(int64_t handle, int64_t request_id);

/**
 * Closes a session handle and releases its worker and SQLite connection.
 * Returns 0 on success, non-zero on error (writing JSON into `err_out` if non-null).
 */
int32_t qi_inspection_close(int64_t handle, QiByteBuffer *err_out);

/** Releases a `QiByteBuffer` allocated by this library. Safe on empty buffers. */
void qi_inspection_buffer_free(QiByteBuffer buffer);

#ifdef __cplusplus
}
#endif

#endif /* QI_INSPECTION_APPLE_H */
