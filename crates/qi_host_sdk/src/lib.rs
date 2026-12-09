#![forbid(unsafe_code)]
//! Checked Qi embedding and explicitly invoked host services.
pub mod algorithm;
pub mod capability;
pub mod decision_table;
pub mod governance;
pub mod jin_bridge;
pub mod limits;
pub mod node_vault;
pub mod pod;
pub mod program;
pub mod schema_json;
pub mod services;
pub mod stdlib;
pub mod values;
pub mod wire;

pub use algorithm::{
    AdaptiveGuardChain, FastGuardVerdict, GuardChainMetrics, GuardVerdict, PredicateGuard,
    TextLiteralGuard,
};
pub use capability::{
    CapabilityBudget, CapabilityDescriptor, CapabilityError, CapabilityGateway, CapabilityHandler,
    CapabilityTranscript, CapabilityTranscriptEntry, CapabilityUsage,
};
pub use decision_table::{
    CompiledDecisionTree, DecisionRule, DecisionTableCompiler, FeatureRange, SecurityDecisionPod,
    SecurityVerdict, TableAuditFinding, TableAuditReport,
};
pub use jin_bridge::{
    BinaryTranscript, BinaryTranscriptEntry, JinBinaryBridge, JinBridge, JinKernelAbiVersion,
    JinKernelInvoker, JinKernelResult, JinKernelSpec,
};
pub use limits::{Measured, OperationLimits, OperationUsage, Stage};
pub use node_vault::{
    NodeVault, NodeVaultConfig, NodeVaultMetrics, QiNodeVault, ResidentQiNode, VaultRegime,
};
pub use lyi_hir::Type;
pub use lyi_vm::{CancellationToken, CheckedValue, ValueContext, ValueError};
pub use pod::{
    PodError, PodField, PodFunctionLayout, PodLayout, QI_POD_ERR_CANCELLED,
    QI_POD_ERR_INVALID_HANDLE, QI_POD_ERR_INVALID_VALUE, QI_POD_ERR_LAYOUT_MISMATCH,
    QI_POD_ERR_LIMIT_EXCEEDED, QI_POD_ERR_RUNTIME, QI_POD_OK,
};
pub use program::{
    usage_to_json, BoundFunction, HostError, HostErrorKind, MeasuredInvocation,
    MeasuredPodInvocation, Program, SourceLocation, StackFrameLocation, StageTimingsUs,
};
pub use qi_jit::{
    cache_stats as jit_cache_stats, is_native_jit_supported, CacheConfig as JitCacheConfig,
    CacheStats as JitCacheStats,
};
pub use stdlib::StdAttachmentMode;
pub use wire::{
    encode_error_frame as encode_bin_error_frame, WireError, QI_BIN_ERR_CANCELLED,
    QI_BIN_ERR_INVALID_HANDLE, QI_BIN_ERR_INVALID_VALUE, QI_BIN_ERR_LIMIT_EXCEEDED,
    QI_BIN_ERR_RUNTIME, QI_BIN_ERR_WIRE_FORMAT, QI_BIN_OK, QI_BIN_VERSION,
};
