#![forbid(unsafe_code)]
//! Checked Qi embedding and explicitly invoked host services.
pub mod agent_loop;
pub mod algorithm;
pub mod capability;
pub mod cartridge_v2;
pub mod decision_table;
pub mod governance;
pub mod jin_bridge;
pub mod jqn_client;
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

pub use agent_loop::{
    run_agent_heal_and_pack, AgentLoopReport, AgentLoopRequest, AgentShadowCase,
    AgentShadowOutcome, QI_AI_SPEC_CARD,
};
pub use algorithm::{
    AdaptiveGuardChain, FastGuardVerdict, GuardChainMetrics, GuardVerdict, PredicateGuard,
    TextLiteralGuard,
};
pub use capability::{
    CapabilityBudget, CapabilityDescriptor, CapabilityError, CapabilityGateway, CapabilityHandler,
    CapabilityTranscript, CapabilityTranscriptEntry, CapabilityUsage,
};
pub use cartridge_v2::{
    canonical_signing_bytes, compute_key_id, generate_ed25519_keypair, pack_qicart_v2,
    pack_qicart_v2_from_artifact, verify_qicart_v2, QicartBuildMeta, QicartManifest, QicartV2,
    QicartVerifyPolicy, VerifiedQicartV2, QICART_V2_FORMAT, QICART_V2_SCHEMA_VERSION,
};
pub use decision_table::{
    CompiledDecisionTree, DecisionRule, DecisionTableCompiler, FeatureRange, SecurityDecisionPod,
    SecurityVerdict, TableAuditFinding, TableAuditReport,
};
pub use jqn_client::{
    crc32_ieee, jqn_dispatch_udp_or_stream, jqn_pack_frame, jqn_verify_frame, JqnDaemonEndpoint,
    JqnDispatchResult, JqnKeepAliveClient, JQN_HDR_BYTES, JQN_MAGIC,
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
    Markov2PrefetchConfig, NodeVault, NodeVaultConfig, NodeVaultMetrics, QiNodeVault,
    QiSemanticVaultRouter, ResidentQiNode, SemanticRouteOutcome, SemanticVaultMetrics,
    SemanticVaultRouter, VaultRegime,
};
pub use non_matrix_math::{
    fwht_inplace, route_hetero_op, route_math_frame, ButterflyOrthogonal, HadamardBitPlaneVault,
    HeteroRouteDecision, MathRouteFrame, MathWorkloadFrame, MathWorkloadKind, SparseSemiringGraph,
    SpatialMultipole3D, SplitBf16Codec, BUTTERFLY_RECOMMENDED_MIN_DIM,
    MATH_BACKEND_CPU_PINNED_ASYNC_FRAME, MATH_BACKEND_GPU_TENSOR_OR_SPLIT_BF16,
    MATH_BACKEND_JIN_TIER2_CPU, MATH_BACKEND_QI_EXACT_CPU, MATH_BACKEND_QI_NON_MATRIX_CPU,
    MATH_BACKEND_REJECTED, MATH_ENGINE_CPU_DIRECT_CONV, MATH_ENGINE_CPU_EXACT_DETERMINISTIC,
    MATH_ENGINE_CPU_PINNED_ASYNC_FRAME, MATH_ENGINE_CPU_SMALL_DENSE_GIVENS,
    MATH_ENGINE_DENSE_GEMM, MATH_ENGINE_GPU_EXACT_OR_SPLIT_BF16, MATH_ENGINE_JIN_BALL_F64_LU,
    MATH_ENGINE_JIN_PGA3D_MOTOR, MATH_ENGINE_JIN_SPECTRAL_FFT, MATH_ENGINE_JIN_SYMPLECTIC_LIE,
    MATH_ENGINE_JIN_TT_MPO, MATH_ENGINE_MATRIX_4X4, MATH_ENGINE_QI_BUTTERFLY_FWHT,
    MATH_ENGINE_QI_DECIMAL_EXACT, MATH_ENGINE_QI_HADAMARD_2BIT_VAULT,
    MATH_ENGINE_QI_SPARSE_SEMIRING, MATH_ENGINE_QI_SPATIAL_MULTIPOLE_3D, MATH_ENGINE_REJECTED,
    MATH_ERR_APPROX_SECURITY_FORBIDDEN, MATH_ERR_HIGH_D_FMM_FORBIDDEN,
    MATH_ERR_INVALID_DIMENSION, MATH_ERR_NAIVE_BF16_FORBIDDEN, MATH_ERR_PCIE_OFFLOAD_FORBIDDEN,
    MATH_ERR_UNKNOWN_WORKLOAD, MATH_ERR_UNRERANKED_1BIT_FORBIDDEN, MATH_FLAG_DISSIPATIVE_SYSTEM,
    MATH_FLAG_FINANCIAL_LEDGER, MATH_FLAG_FORCE_CPU_OFFLOAD, MATH_FLAG_FORCE_PROBABILISTIC_FILTER,
    MATH_FLAG_FORCE_UNRERANKED_1BIT, MATH_FLAG_NONE, MATH_FLAG_NON_UNIFORM_SCALE, MATH_PREC_AUTO,
    MATH_PREC_DECIMAL_EXACT, MATH_PREC_NAIVE_BF16, MATH_ROUTE_OK,
    MATH_WORKLOAD_CONTROL_FRAME_TELEMETRY, MATH_WORKLOAD_CPU_ORTHOGONAL_BRIDGE,
    MATH_WORKLOAD_EXACT_SECURITY_OR_SYMBOLIC, MATH_WORKLOAD_GPU_DENSE_BATCH,
    MATH_WORKLOAD_HIGH_D_VAULT_RECALL, MATH_WORKLOAD_ILL_CONDITIONED_SOLVE,
    MATH_WORKLOAD_LOW_D_3D_SPATIAL, MATH_WORKLOAD_NONLINEAR_FLOAT_OR_SOLVER,
    MATH_WORKLOAD_RIGID_3D_KINEMATICS, MATH_WORKLOAD_SPARSE_SEMIRING_GRAPH,
    MATH_WORKLOAD_SPECTRAL_CONV, MATH_WORKLOAD_SYMPLECTIC_HAMILTONIAN,
    MATH_WORKLOAD_TENSOR_TRAIN_MPO,
};
pub use lyi_hir::Type;
pub use lyi_vm::{CancellationToken, CheckedValue, ValueContext, ValueError};
pub use qi_frontend::QiSourceFile;
pub use pod::{
    BallF64, MachineProfileFrame128, Motor64, PodError, PodField, PodFunctionLayout, PodLayout,
    SnapGuardDecision32, SnapGuardPod64, TensorView128, JTP1_DEV_CPU_FLAT, JTP1_DEV_CPU_PINNED,
    JTP1_DEV_CPU_RESIDENT, JTP1_DEV_CUDA_VRAM, JTP1_DEV_METAL_SHARED, JTP1_DEV_VULKAN_VRAM,
    JTP1_DTYPE_BALL_F64, JTP1_DTYPE_BF16, JTP1_DTYPE_BITNET_158, JTP1_DTYPE_F16, JTP1_DTYPE_F32,
    JTP1_DTYPE_F64, JTP1_DTYPE_FP8_E4M3, JTP1_DTYPE_I32, JTP1_DTYPE_I64, JTP1_DTYPE_I8,
    JTP1_DTYPE_PGA3D_MOTOR, JTP1_DTYPE_Q2_32, JTP1_DTYPE_Q4_0, JTP1_DTYPE_Q8_64, JTP1_DTYPE_U8,
    JTP1_FLAG_CONTIGUOUS, JTP1_FLAG_HAS_CRC32, JTP1_FLAG_QUANT_BLOCK, JTP1_FLAG_READONLY,
    JTP1_MAGIC, JTP1_VERSION, MP10_BUS_NVME, MP10_BUS_RAID, MP10_BUS_SAS, MP10_BUS_SATA,
    MP10_BUS_UNKNOWN, MP10_BUS_USB, MP10_BUS_VIRTUAL, MP10_MAGIC, MP10_VERSION,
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
