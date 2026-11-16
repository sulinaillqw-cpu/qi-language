//! Inspection wire limits and the shared checked invocation profile.
pub use qi_host_sdk::limits::{checkpoint, Measured, OperationLimits, OperationUsage, Stage};

/// Profile for 1000 inspection records with up to 2000 note scalars each.
pub fn product_profile() -> OperationLimits {
    let mut profile = OperationLimits::default();
    profile.execution.execution.max_instructions = 100_000_000;
    profile.execution.max_work = 320_000_000;
    profile.execution.values.max_work = 600_000_000;
    profile.execution.values.max_stored_nodes = 40_000_000;
    profile.execution.values.max_reference_copies = 40_000_000;
    profile
}

/// Owned import bytes, the request envelope, and the completed wire response.
/// A session retains one active request, one preview and one committed snapshot.
/// Its single pending response blocks admission of the following request.
pub const MAX_IMPORT_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ENVELOPE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_RESPONSE_BYTES: usize = 20 * 1024 * 1024;
