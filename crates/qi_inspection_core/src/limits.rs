//! Inspection wire limits and the shared checked invocation profile.
pub use qi_host_sdk::limits::{checkpoint, Measured, OperationLimits, OperationUsage, Stage};

/// Owned import bytes, the request envelope, and the completed wire response.
/// A session retains one active request, one preview and one committed snapshot.
/// Its single pending response blocks admission of the following request.
pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ENVELOPE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 20 * 1024 * 1024;
