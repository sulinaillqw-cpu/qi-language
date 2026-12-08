#![forbid(unsafe_code)]
//! Checked Qi embedding and explicitly invoked host services.
pub mod capability;
pub mod governance;
pub mod jin_bridge;
pub mod limits;
pub mod program;
pub mod schema_json;
pub mod services;
pub mod stdlib;
pub mod values;

pub use capability::{
    CapabilityBudget, CapabilityDescriptor, CapabilityError, CapabilityGateway, CapabilityHandler,
    CapabilityTranscript, CapabilityTranscriptEntry, CapabilityUsage,
};
pub use jin_bridge::{
    JinBridge, JinKernelAbiVersion, JinKernelInvoker, JinKernelResult, JinKernelSpec,
};
pub use limits::{Measured, OperationLimits, OperationUsage, Stage};
pub use lyi_hir::Type;
pub use lyi_vm::{CancellationToken, CheckedValue, ValueContext, ValueError};
pub use program::{
    usage_to_json, BoundFunction, HostError, HostErrorKind, MeasuredInvocation, Program,
    SourceLocation, StackFrameLocation, StageTimingsUs,
};
pub use qi_jit::{
    cache_stats as jit_cache_stats, is_native_jit_supported, CacheConfig as JitCacheConfig,
    CacheStats as JitCacheStats,
};
pub use stdlib::StdAttachmentMode;
