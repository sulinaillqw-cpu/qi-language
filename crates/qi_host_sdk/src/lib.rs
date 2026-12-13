#![forbid(unsafe_code)]
//! Checked Qi embedding and explicitly invoked host services.
pub mod algorithm;
pub mod capability;
pub mod decision_table;
pub mod governance;
pub mod jin_bridge;
pub mod limits;
pub mod node_vault;
pub mod non_matrix_math;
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
    map_jin_cabi_status, BinaryTranscript, BinaryTranscriptEntry, JinBinaryBridge, JinBridge,
    JinBusyRetryPolicy, JinCabiContractV1, JinKernelAbiVersion, JinKernelInvoker, JinKernelResult,
    JinKernelSpec, JIN_CABI_API_VERSION_V1, JIN_CABI_MAX_PAYLOAD_BYTES, JIN_STATUS_ARGUMENT,
    JIN_STATUS_BUSY, JIN_STATUS_CAPACITY, JIN_STATUS_ENCODING, JIN_STATUS_LENGTH, JIN_STATUS_OK,
    JIN_STATUS_OVERFLOW, JIN_STATUS_PROVIDER,
};
pub use limits::{Measured, OperationLimits, OperationUsage, Stage};
pub use node_vault::{
    NodeVault, NodeVaultConfig, NodeVaultMetrics, QiNodeVault, ResidentQiNode, VaultRegime,
};
pub use non_matrix_math::{
    fwht_inplace, route_hetero_op, ButterflyOrthogonal, HadamardBitPlaneVault, HeteroRouteDecision,
    MathWorkloadKind, SparseSemiringGraph, SpatialMultipole3D, SplitBf16Codec,
    BUTTERFLY_RECOMMENDED_MIN_DIM,
};
pub use lyi_hir::Type;
pub use lyi_vm::{CancellationToken, CheckedValue, ValueContext, ValueError};
pub use pod::{
    BallF64, Motor64, PodError, PodField, PodFunctionLayout, PodLayout, SnapGuardDecision32,
    SnapGuardPod64, TensorView128, JTP1_DEV_CPU_FLAT, JTP1_DEV_CPU_PINNED, JTP1_DEV_CPU_RESIDENT,
    JTP1_DEV_CUDA_VRAM, JTP1_DEV_METAL_SHARED, JTP1_DEV_VULKAN_VRAM, JTP1_DTYPE_BALL_F64,
    JTP1_DTYPE_BF16, JTP1_DTYPE_BITNET_158, JTP1_DTYPE_F16, JTP1_DTYPE_F32, JTP1_DTYPE_F64,
    JTP1_DTYPE_FP8_E4M3, JTP1_DTYPE_I32, JTP1_DTYPE_I64, JTP1_DTYPE_I8, JTP1_DTYPE_PGA3D_MOTOR,
    JTP1_DTYPE_Q2_32, JTP1_DTYPE_Q4_0, JTP1_DTYPE_Q8_64, JTP1_DTYPE_U8, JTP1_FLAG_CONTIGUOUS,
    JTP1_FLAG_HAS_CRC32, JTP1_FLAG_QUANT_BLOCK, JTP1_FLAG_READONLY, JTP1_MAGIC, JTP1_VERSION,
    QI_POD_ERR_CANCELLED, QI_POD_ERR_INVALID_HANDLE, QI_POD_ERR_INVALID_VALUE,
    QI_POD_ERR_LAYOUT_MISMATCH, QI_POD_ERR_LIMIT_EXCEEDED, QI_POD_ERR_RUNTIME, QI_POD_OK,
    SGP1_MAGIC, SGP1_VERSION, SNAP_REASON_BAD_MAGIC, SNAP_REASON_MISSING_LICENSE,
    SNAP_REASON_MONOLITH_LINES, SNAP_REASON_OK, SNAP_REASON_TOO_MANY_LARGE_ARTIFACTS,
    SNAP_REASON_TOTAL_LARGE_MB_EXCEEDED,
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
