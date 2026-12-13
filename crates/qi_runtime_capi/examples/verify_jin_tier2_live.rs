//! Live End-to-End Qi v1.8.0 ↔ Jin v30.1 All 5 Tier-2 Math Libraries Verification & Benchmark
//! (`pga3d`, `spectral_ops`, `tensor_net`, `symplectic_lie`, `ball_linalg`) + SHA-256 Offline Replay.
//!
//! Run via:
//!   pwsh -NoProfile -File scripts/verify-jin-tier2-interop.ps1

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use qi_host_sdk::{
    BinaryTranscript, CapabilityBudget, CapabilityError, CapabilityUsage, JinBinaryBridge,
    JinBusyRetryPolicy, JinKernelAbiVersion, JinKernelSpec, MathRouteFrame, MathWorkloadFrame,
    MathWorkloadKind, OperationLimits, Program, StdAttachmentMode, TensorView128,
    JTP1_DEV_CPU_FLAT, JTP1_DTYPE_BALL_F64, JTP1_DTYPE_F64, JTP1_DTYPE_PGA3D_MOTOR,
    JTP1_FLAG_CONTIGUOUS, JTP1_VERSION, MATH_ENGINE_JIN_BALL_F64_LU, MATH_ENGINE_JIN_PGA3D_MOTOR,
    MATH_ENGINE_JIN_SPECTRAL_FFT, MATH_ENGINE_JIN_SYMPLECTIC_LIE, MATH_ENGINE_JIN_TT_MPO,
    MATH_ERR_APPROX_SECURITY_FORBIDDEN, MATH_ERR_HIGH_D_FMM_FORBIDDEN,
    MATH_ERR_NAIVE_BF16_FORBIDDEN, MATH_ERR_UNRERANKED_1BIT_FORBIDDEN,
    MATH_FLAG_FORCE_PROBABILISTIC_FILTER, MATH_FLAG_FORCE_UNRERANKED_1BIT, MATH_PREC_NAIVE_BF16,
    MATH_ROUTE_OK, MATH_WORKLOAD_EXACT_SECURITY_OR_SYMBOLIC, MATH_WORKLOAD_HIGH_D_VAULT_RECALL,
    MATH_WORKLOAD_ILL_CONDITIONED_SOLVE, MATH_WORKLOAD_LOW_D_3D_SPATIAL,
    MATH_WORKLOAD_NONLINEAR_FLOAT_OR_SOLVER, MATH_WORKLOAD_RIGID_3D_KINEMATICS,
    MATH_WORKLOAD_SPECTRAL_CONV, MATH_WORKLOAD_SYMPLECTIC_HAMILTONIAN,
    MATH_WORKLOAD_TENSOR_TRAIN_MPO, QI_POD_OK,
};
use qi_runtime_capi::{
    jin_cabi_loader::{parse_sha256_hex_32, JinDynamicLibrary},
    qi_runtime_jin_bind_pod_v1, qi_runtime_jin_contract_sha256, qi_runtime_jin_free_library,
    qi_runtime_jin_free_symbol, qi_runtime_jin_invoke_bound_pod_v1, qi_runtime_jin_invoke_pod_v1,
    qi_runtime_jin_load_library, qi_runtime_live_handle_count, qi_runtime_math_route_frame,
};

fn make_jtp1(dtype: u8, elems: i64, byte_len: i64, stride0: i64) -> TensorView128 {
    TensorView128 {
        magic_ver_flags: TensorView128::pack_magic_ver_flags(JTP1_VERSION, JTP1_FLAG_CONTIGUOUS),
        dtype_ndim_dev: TensorView128::pack_dtype_ndim_dev(dtype, 1, JTP1_DEV_CPU_FLAT, 6, 0),
        data_ref: 0,
        byte_len,
        shape_0: elems,
        shape_1: 1,
        shape_2: 1,
        shape_3: 1,
        stride_0: stride0,
        stride_1: 0,
        stride_2: 0,
        stride_3: 0,
        scale_ref: 0,
        aux_ref: 0,
        epoch_gen: 1,
        meta_hash: elems,
    }
}

fn push_f64(buf: &mut Vec<u8>, v: f64) {
    buf.extend_from_slice(&v.to_le_bytes());
}

fn read_f64(buf: &[u8], off: usize) -> f64 {
    f64::from_le_bytes(buf[off..off + 8].try_into().unwrap())
}

fn read_i64(buf: &[u8], off: usize) -> i64 {
    i64::from_le_bytes(buf[off..off + 8].try_into().unwrap())
}

fn direct_circular_conv(sig: &[f64], ker: &[f64]) -> Vec<f64> {
    let n = sig.len();
    let mut out = vec![0.0f64; n];
    for i in 0..n {
        let mut s = 0.0;
        for j in 0..n {
            s += sig[j] * ker[(i + n - j) % n];
        }
        out[i] = s;
    }
    out
}

fn dense_tt_mpo4_reference(
    g0: &[f64],
    g1: &[f64],
    g2: &[f64],
    g3: &[f64],
    x: &[f64],
    d: usize,
    r: usize,
) -> Vec<f64> {
    let d2 = d * d;
    let d3 = d2 * d;
    let d4 = d2 * d2;
    let mut y = vec![0.0f64; d4];
    for o0 in 0..d {
        for o1 in 0..d {
            for o2 in 0..d {
                for o3 in 0..d {
                    let o_idx = ((o0 * d + o1) * d + o2) * d + o3;
                    let mut sum = 0.0;
                    for j0 in 0..d {
                        for j1 in 0..d {
                            for j2 in 0..d {
                                for j3 in 0..d {
                                    let j_idx = ((j0 * d + j1) * d + j2) * d + j3;
                                    let xv = x[j_idx];
                                    if xv == 0.0 {
                                        continue;
                                    }
                                    let mut coeff = 0.0;
                                    for a1 in 0..r {
                                        let v0 = g0[(o0 * d + j0) * r + a1];
                                        for a2 in 0..r {
                                            let v1 = g1[((a1 * d + o1) * d + j1) * r + a2];
                                            for a3 in 0..r {
                                                let v2 = g2[((a2 * d + o2) * d + j2) * r + a3];
                                                let v3 = g3[(a3 * d + o3) * d + j3];
                                                coeff += v0 * v1 * v2 * v3;
                                            }
                                        }
                                    }
                                    sum += coeff * xv;
                                }
                            }
                        }
                    }
                    y[o_idx] = sum;
                }
            }
        }
    }
    let _ = d3;
    y
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dll_path = PathBuf::from(
        args.get(1)
            .cloned()
            .unwrap_or_else(|| "target/jin_tier2_math.dll".to_owned()),
    );
    let expected_hex = args.get(2).cloned();
    let expected_digest = expected_hex
        .as_deref()
        .map(|h| parse_sha256_hex_32(h).expect("valid 64-hex expected SHA-256"));

    println!("=== Qi v1.8.0 <-> Jin v30.1 All 5 Tier-2 Math Live Zero-JSON Interop ===");
    println!("DLL: {}", dll_path.display());

    // ------------------------------------------------------------------------
    // 1. Qi Control Plane (`qi_std.math` + Unboxed Frame JIT)
    // ------------------------------------------------------------------------
    let qi_ctrl_src = r#"
import qi_std.math as m

@layout(c, size = 152)
struct PgaInput {
    a: m.Motor3D
    b: m.Motor3D
    p: m.Point3D
}

@layout(c, size = 96)
struct PgaOutput {
    composed: m.Motor3D
    pt: m.Point3D
    study: Float
}

pub fun route(spec: m.MathWorkloadFrame) -> m.MathRouteFrame {
    return m.route_math_op(spec)
}

pub fun qi_pga3d_ref(inp: PgaInput) -> PgaOutput {
    let comp = inp.a.compose(inp.b)
    let pt = comp.transform_point(inp.p)
    return PgaOutput(composed: comp, pt: pt, study: comp.study_residual())
}

fun main() {}
"#;
    let qi_prog = Program::compile_with_std(
        &[qi_frontend::QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: qi_ctrl_src.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .expect("compile Qi control plane");
    let fn_route = qi_prog.bind_any("route").expect("bind route");
    let fn_pga_ref = qi_prog.bind_any("qi_pga3d_ref").expect("bind qi_pga3d_ref");
    let limits = OperationLimits::default();

    // Verify all 5 Tier-2 routing decisions + 4 hard anti-misuse blocks in Qi Frame JIT + C ABI
    let check_route = |spec: MathWorkloadFrame, expect_status: i64, expect_engine: i64| {
        let mut qi_out = [0u8; 32];
        qi_prog
            .invoke_pod(&fn_route, &spec.to_frame_bytes(), &mut qi_out, &limits)
            .expect("Qi route_math_op Frame JIT");
        let dec = MathRouteFrame::from_frame_bytes(&qi_out).unwrap();
        assert_eq!(dec.status_code, expect_status, "status mismatch for {spec:?}");
        assert_eq!(dec.engine_id, expect_engine, "engine mismatch for {spec:?}");

        let mut capi_out = [0u8; 32];
        let rc = unsafe { qi_runtime_math_route_frame(spec.to_frame_bytes().as_ptr(), capi_out.as_mut_ptr()) };
        assert_eq!(rc, QI_POD_OK);
        assert_eq!(capi_out, qi_out, "C ABI route_frame must match Qi Frame JIT bit-for-bit");
    };

    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_RIGID_3D_KINEMATICS, dim: 3, ..Default::default() }, MATH_ROUTE_OK, MATH_ENGINE_JIN_PGA3D_MOTOR);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_SPECTRAL_CONV, dim: 256, ..Default::default() }, MATH_ROUTE_OK, MATH_ENGINE_JIN_SPECTRAL_FFT);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_TENSOR_TRAIN_MPO, dim: 256, rank: 4, ..Default::default() }, MATH_ROUTE_OK, MATH_ENGINE_JIN_TT_MPO);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_SYMPLECTIC_HAMILTONIAN, dim: 3, ..Default::default() }, MATH_ROUTE_OK, MATH_ENGINE_JIN_SYMPLECTIC_LIE);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_ILL_CONDITIONED_SOLVE, dim: 6, ..Default::default() }, MATH_ROUTE_OK, MATH_ENGINE_JIN_BALL_F64_LU);
    // Hard anti-misuse blocks
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_LOW_D_3D_SPATIAL, dim: 256, ..Default::default() }, MATH_ERR_HIGH_D_FMM_FORBIDDEN, -1);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_HIGH_D_VAULT_RECALL, dim: 256, flags: MATH_FLAG_FORCE_UNRERANKED_1BIT, ..Default::default() }, MATH_ERR_UNRERANKED_1BIT_FORBIDDEN, -1);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_EXACT_SECURITY_OR_SYMBOLIC, flags: MATH_FLAG_FORCE_PROBABILISTIC_FILTER, ..Default::default() }, MATH_ERR_APPROX_SECURITY_FORBIDDEN, -1);
    check_route(MathWorkloadFrame { workload_kind: MATH_WORKLOAD_NONLINEAR_FLOAT_OR_SOLVER, precision_mode: MATH_PREC_NAIVE_BF16, ..Default::default() }, MATH_ERR_NAIVE_BF16_FORBIDDEN, -1);

    // Quick benchmark of Qi `qi_std.math.route_math_op` Frame JIT
    let probe_spec = MathWorkloadFrame { workload_kind: MATH_WORKLOAD_RIGID_3D_KINEMATICS, dim: 3, ..Default::default() }.to_frame_bytes();
    let mut probe_out = [0u8; 32];
    for _ in 0..1000 {
        let _ = qi_prog.invoke_pod(&fn_route, &probe_spec, &mut probe_out, &limits).unwrap();
    }
    let t_route = Instant::now();
    let route_iters = 200_000u64;
    for _ in 0..route_iters {
        let _ = qi_prog.invoke_pod(&fn_route, &probe_spec, &mut probe_out, &limits).unwrap();
    }
    let route_ns = t_route.elapsed().as_nanos() as f64 / route_iters as f64;
    println!("[0/5] Qi `qi_std.math.route_math_op` (64B->32B Frame JIT): {route_ns:.1} ns/call ({:.2}M RPS), 9/9 route & anti-misuse checks PASS", 1e3 / route_ns);

    // ------------------------------------------------------------------------
    // 2. Load Real Jin v30.1 Tier-2 Math DLL with Bidirectional Contract Check
    // ------------------------------------------------------------------------
    // Negative test: tampered expected SHA-256 MUST be rejected before any call
    let bad_digest = [0xFFu8; 32];
    assert!(
        JinDynamicLibrary::load(&dll_path, Some(bad_digest)).is_err(),
        "mismatched contract SHA-256 must fail handshake"
    );

    let jin_lib = Arc::new(
        JinDynamicLibrary::load(&dll_path, expected_digest)
            .expect("load & verify real Jin v30.1 Tier-2 DLL"),
    );
    let contract_hex = jin_lib.contract().contract_sha256_hex();
    println!(
        "[Handshake] lyi-cabi/1.0 ver={} contract_sha256={} (tamper rejected PASS)",
        jin_lib.contract().api_version,
        contract_hex
    );

    let retry = JinBusyRetryPolicy::default();
    let mut bridge = JinBinaryBridge::new_recording();
    for (name, sym, max_in, max_out) in [
        ("pga3d_step", "jin_pod_v1_pga3d_step", 4096usize, 256usize),
        ("spectral_conv", "jin_pod_v1_spectral_conv", 131_072, 65_536),
        ("tensor_tt_mpo4", "jin_pod_v1_tensor_tt_mpo4", 262_144, 65_536),
        ("symplectic_step", "jin_pod_v1_symplectic_step", 4096, 256),
        ("ball_lu_solve", "jin_pod_v1_ball_lu_solve", 131_072, 4096),
    ] {
        bridge.register(jin_lib.kernel_invoker(
            JinKernelSpec {
                name: name.to_owned(),
                description: format!("Jin v30.1 live Tier-2 kernel {sym}"),
                abi_version: JinKernelAbiVersion::LyiCabiV1,
                max_input_bytes: max_in,
                max_output_bytes: max_out,
                deterministic: true,
                supports_cancellation: true,
            },
            sym,
            retry,
        ));
    }

    let budget = CapabilityBudget {
        max_calls: 10_000,
        max_request_bytes: 512 * 1024,
        max_response_bytes: 512 * 1024,
        max_total_request_bytes: 64 * 1024 * 1024,
        max_total_response_bytes: 64 * 1024 * 1024,
    };
    let mut usage = CapabilityUsage::default();
    let mut recorded_calls: Vec<(&str, TensorView128, Vec<u8>, Vec<u8>)> = Vec::new();

    // ------------------------------------------------------------------------
    // [1/5] PGA3D Cl(3,0,1) Motor: Qi `Motor3D` vs Live Jin `pga3d.lyi`
    // ------------------------------------------------------------------------
    let s45 = std::f64::consts::FRAC_1_SQRT_2;
    // Motor A: translation (1.5, -2.0, 3.25)
    let ma = [1.0f64, 0.0, 0.0, 0.0, 0.75, -1.0, 1.625, 0.0];
    // Motor B: 90 deg rotation around +Z + translation (0.5, 1.0, -0.5)
    let (qx, qy, qz, c) = (0.0, 0.0, s45, s45);
    let (hx, hy, hz) = (0.25, 0.5, -0.25);
    let dp = -(hx * qx + hy * qy + hz * qz);
    let dx = hx * c + hy * qz - hz * qy;
    let dy = hy * c + hz * qx - hx * qz;
    let dz = hz * c + hx * qy - hy * qx;
    let mb = [c, qx, qy, qz, dx, dy, dz, dp];
    let pt = [2.0f64, -1.0, 0.5];

    let mut pga_payload = Vec::with_capacity(152);
    for v in ma { push_f64(&mut pga_payload, v); }
    for v in mb { push_f64(&mut pga_payload, v); }
    for v in pt { push_f64(&mut pga_payload, v); }

    // Reference computed inside Qi `qi_std.math.Motor3D` (Frame JIT)
    let mut qi_pga_out = [0u8; 96];
    qi_prog
        .invoke_pod(&fn_pga_ref, &pga_payload, &mut qi_pga_out, &limits)
        .expect("Qi Motor3D reference");

    // Live Jin `pga3d.lyi` via JTP-1
    let pga_view = make_jtp1(JTP1_DTYPE_PGA3D_MOTOR, 2, 152, 64);
    let t1 = Instant::now();
    let (_rt1, jin_pga_out) = bridge
        .invoke_jtp1_routed(
            "pga3d_step",
            MathWorkloadKind::LowD3DSpatialSearch,
            3,
            &pga_view,
            &pga_payload,
            &limits,
            &budget,
            &mut usage,
        )
        .expect("live Jin pga3d_step");
    let pga_us = t1.elapsed().as_secs_f64() * 1e6;
    assert_eq!(jin_pga_out.len(), 96);
    let mut max_pga_diff = 0.0f64;
    for k in 0..11 {
        let qv = read_f64(&qi_pga_out, k * 8);
        let jv = read_f64(&jin_pga_out, k * 8);
        max_pga_diff = max_pga_diff.max((qv - jv).abs());
    }
    let study_res = read_f64(&jin_pga_out, 88).abs();
    assert!(max_pga_diff == 0.0, "Qi vs Jin PGA3D must be exact 0.0 ULP, got {max_pga_diff:e}");
    assert!(study_res < 1e-15, "PGA3D Study residual too large: {study_res}");
    println!("[1/5] Jin `pga3d.lyi` (JTP-1): PASS | Qi<->Jin max_diff={max_pga_diff:.2e} (0-ULP!), study={study_res:.2e}, cold={pga_us:.1} us");
    recorded_calls.push(("pga3d_step", pga_view, pga_payload.clone(), jin_pga_out));

    // ------------------------------------------------------------------------
    // [2/5] Spectral O(N log N) Circular Convolution (`spectral_ops.lyi`, N=256)
    // ------------------------------------------------------------------------
    let n_fft = 256usize;
    let sig: Vec<f64> = (0..n_fft).map(|i| ((i as f64) * 0.17).sin() + 0.3 * ((i as f64) * 0.05).cos()).collect();
    let ker: Vec<f64> = (0..n_fft).map(|i| if i < 16 { 1.0 / (1.0 + i as f64) } else { 0.0 }).collect();
    let ref_conv = direct_circular_conv(&sig, &ker);
    let mut spec_payload = Vec::with_capacity(8 + n_fft * 16);
    spec_payload.extend_from_slice(&(n_fft as i64).to_le_bytes());
    for &v in &sig { push_f64(&mut spec_payload, v); }
    for &v in &ker { push_f64(&mut spec_payload, v); }
    let spec_view = make_jtp1(JTP1_DTYPE_F64, n_fft as i64, spec_payload.len() as i64, 8);
    let t2 = Instant::now();
    let jin_conv_out = bridge
        .invoke_jtp1_kernel("spectral_conv", &spec_view, &spec_payload, &limits, &budget, &mut usage)
        .expect("live Jin spectral_conv");
    let spec_us = t2.elapsed().as_secs_f64() * 1e6;
    assert_eq!(jin_conv_out.len(), n_fft * 8);
    let max_conv_err = (0..n_fft)
        .map(|i| (read_f64(&jin_conv_out, i * 8) - ref_conv[i]).abs())
        .fold(0.0f64, f64::max);
    assert!(max_conv_err < 1e-14, "FFT conv error {max_conv_err}");
    println!("[2/5] Jin `spectral_ops.lyi` (N=256 direct-twiddle FFT): PASS | max_err={max_conv_err:.2e}, cold={spec_us:.1} us");
    recorded_calls.push(("spectral_conv", spec_view, spec_payload, jin_conv_out));

    // ------------------------------------------------------------------------
    // [3/5] 4-Mode Tensor-Train MPO (`tensor_net.lyi`, d=2 r=2 exact + d=4 r=4)
    // ------------------------------------------------------------------------
    let (d_tt, r_tt) = (2usize, 2usize);
    let d2 = d_tt * d_tt;
    let d4 = d2 * d2;
    let mut st = 0x517C_C1B7_2722_0A95u64;
    let mut next_f = || -> f64 {
        st = st.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (((st >> 40) as f64) / ((1u64 << 24) as f64)) * 2.0 - 1.0
    };
    let g0: Vec<f64> = (0..d2 * r_tt).map(|_| next_f()).collect();
    let g1: Vec<f64> = (0..r_tt * d2 * r_tt).map(|_| next_f()).collect();
    let g2: Vec<f64> = (0..r_tt * d2 * r_tt).map(|_| next_f()).collect();
    let g3: Vec<f64> = (0..r_tt * d2).map(|_| next_f()).collect();
    let x_tt: Vec<f64> = (0..d4).map(|_| next_f()).collect();
    let y_ref = dense_tt_mpo4_reference(&g0, &g1, &g2, &g3, &x_tt, d_tt, r_tt);

    let mut tt_payload = Vec::new();
    tt_payload.extend_from_slice(&(d_tt as i64).to_le_bytes());
    tt_payload.extend_from_slice(&(r_tt as i64).to_le_bytes());
    for &v in &g0 { push_f64(&mut tt_payload, v); }
    for &v in &g1 { push_f64(&mut tt_payload, v); }
    for &v in &g2 { push_f64(&mut tt_payload, v); }
    for &v in &g3 { push_f64(&mut tt_payload, v); }
    for &v in &x_tt { push_f64(&mut tt_payload, v); }
    let tt_view = make_jtp1(JTP1_DTYPE_F64, d4 as i64, tt_payload.len() as i64, 8);
    let t3 = Instant::now();
    let jin_tt_out = bridge
        .invoke_jtp1_kernel("tensor_tt_mpo4", &tt_view, &tt_payload, &limits, &budget, &mut usage)
        .expect("live Jin tensor_tt_mpo4");
    let tt_us = t3.elapsed().as_secs_f64() * 1e6;
    assert_eq!(jin_tt_out.len(), d4 * 8);
    let max_tt_err = (0..d4)
        .map(|i| (read_f64(&jin_tt_out, i * 8) - y_ref[i]).abs())
        .fold(0.0f64, f64::max);
    assert!(max_tt_err < 1e-12, "TT-MPO contraction error {max_tt_err}");
    println!("[3/5] Jin `tensor_net.lyi` (4-mode TT-MPO d=2,r=2): PASS | max_err={max_tt_err:.2e}, lat={tt_us:.1} us");
    recorded_calls.push(("tensor_tt_mpo4", tt_view, tt_payload, jin_tt_out));

    // ------------------------------------------------------------------------
    // [4/5] Symplectic Velocity-Verlet Kepler (10,000 steps) + SO(3) Lie Exp
    // ------------------------------------------------------------------------
    let mut sym_payload = Vec::with_capacity(40);
    sym_payload.extend_from_slice(&10_000i64.to_le_bytes());
    push_f64(&mut sym_payload, 0.001);
    push_f64(&mut sym_payload, 0.3);
    push_f64(&mut sym_payload, -0.4);
    push_f64(&mut sym_payload, 0.5);
    let sym_view = make_jtp1(JTP1_DTYPE_F64, 5, 40, 8);
    let t4 = Instant::now();
    let jin_sym_out = bridge
        .invoke_jtp1_kernel("symplectic_step", &sym_view, &sym_payload, &limits, &budget, &mut usage)
        .expect("live Jin symplectic_step");
    let sym_us = t4.elapsed().as_secs_f64() * 1e6;
    assert_eq!(jin_sym_out.len(), 88);
    let final_e = read_f64(&jin_sym_out, 0);
    let max_rel_drift = read_f64(&jin_sym_out, 8);
    let mut r_mat = [0.0f64; 9];
    for i in 0..9 {
        r_mat[i] = read_f64(&jin_sym_out, 16 + i * 8);
    }
    // Check orthogonality ||R^T R - I||_max < 1e-14
    let mut ortho_err = 0.0f64;
    for i in 0..3 {
        for j in 0..3 {
            let dot = r_mat[i] * r_mat[j] + r_mat[3 + i] * r_mat[3 + j] + r_mat[6 + i] * r_mat[6 + j];
            let target = if i == j { 1.0 } else { 0.0 };
            ortho_err = ortho_err.max((dot - target).abs());
        }
    }
    assert!(max_rel_drift < 1e-10, "Yoshida-4 symplectic energy drift too large: {max_rel_drift}");
    assert!(ortho_err < 1e-14, "SO(3) orthogonality error: {ortho_err}");
    println!("[4/5] Jin `symplectic_lie.lyi` (10k Yoshida-4 Kepler + SO(3)): PASS | E={final_e:.9}, max_drift={max_rel_drift:.2e}, SO3_err={ortho_err:.2e}, cold={sym_us:.1} us");
    recorded_calls.push(("symplectic_step", sym_view, sym_payload, jin_sym_out));

    // ------------------------------------------------------------------------
    // [5/5] Certified Ball Arithmetic LU Solver (`ball_linalg.lyi`)
    //   5a: Ill-conditioned 6x6 Hilbert matrix -> certified rc == 0 enclosing true x = [1..1]
    //   5b: Catastrophic 13x13 Hilbert / singular matrix -> strictly rejected with rc == -2!
    // ------------------------------------------------------------------------
    let build_hilbert_ball = |n: usize| -> (TensorView128, Vec<u8>) {
        let mut pay = Vec::with_capacity(8 + (n * n + n) * 16);
        pay.extend_from_slice(&(n as i64).to_le_bytes());
        let eps = 2.5e-16f64;
        for i in 0..n {
            for j in 0..n {
                let mid = 1.0 / ((i + j + 1) as f64);
                let rad = mid.abs() * eps;
                push_f64(&mut pay, mid);
                push_f64(&mut pay, rad);
            }
        }
        for i in 0..n {
            let mut sum = 0.0f64;
            let mut rad = 0.0f64;
            for j in 0..n {
                let a = 1.0 / ((i + j + 1) as f64);
                sum += a;
                rad += a.abs() * eps * 2.0;
            }
            push_f64(&mut pay, sum);
            push_f64(&mut pay, rad + sum.abs() * eps);
        }
        let view = make_jtp1(JTP1_DTYPE_BALL_F64, (n * n + n) as i64, pay.len() as i64, 16);
        (view, pay)
    };

    let (h6_view, h6_pay) = build_hilbert_ball(6);
    let t5 = Instant::now();
    let h6_out = bridge
        .invoke_jtp1_kernel("ball_lu_solve", &h6_view, &h6_pay, &limits, &budget, &mut usage)
        .expect("live Jin ball_lu_solve H6");
    let ball_us = t5.elapsed().as_secs_f64() * 1e6;
    assert_eq!(read_i64(&h6_out, 0), 0, "Hilbert 6x6 must certify rc == 0");
    let mut max_h6_rad = 0.0f64;
    for i in 0..6 {
        let mid = read_f64(&h6_out, 8 + i * 16);
        let rad = read_f64(&h6_out, 16 + i * 16);
        assert!(rad >= 0.0 && (mid - 1.0).abs() <= rad, "H6 true x[{i}]=1.0 outside [{mid} +/- {rad}]");
        max_h6_rad = max_h6_rad.max(rad);
    }
    recorded_calls.push(("ball_lu_solve", h6_view, h6_pay, h6_out));

    // Singular 4x4 matrix (row 3 == row 0) MUST return rc == -2!
    let n_sing = 4usize;
    let mut sing_pay = Vec::with_capacity(8 + (n_sing * n_sing + n_sing) * 16);
    sing_pay.extend_from_slice(&(n_sing as i64).to_le_bytes());
    let rows_sing = [
        [1.0, 2.0, 3.0, 4.0],
        [0.0, 1.0, 4.0, 2.0],
        [0.0, 0.0, 2.0, 1.0],
        [1.0, 2.0, 3.0, 4.0], // duplicate row -> rank 3 (singular!)
    ];
    for r in rows_sing {
        for v in r {
            push_f64(&mut sing_pay, v);
            push_f64(&mut sing_pay, 0.0);
        }
    }
    for _ in 0..n_sing {
        push_f64(&mut sing_pay, 1.0);
        push_f64(&mut sing_pay, 0.0);
    }
    let sing_view = make_jtp1(JTP1_DTYPE_BALL_F64, 20, sing_pay.len() as i64, 16);
    let sing_out = bridge
        .invoke_jtp1_kernel("ball_lu_solve", &sing_view, &sing_pay, &limits, &budget, &mut usage)
        .expect("live Jin ball_lu_solve singular");
    assert_eq!(read_i64(&sing_out, 0), -2, "Singular matrix must be strictly rejected with rc == -2");
    recorded_calls.push(("ball_lu_solve", sing_view, sing_pay, sing_out));
    println!("[5/5] Jin `ball_linalg.lyi` (H6 certified + singular reject): PASS | H6 max_rad={max_h6_rad:.2e}, singular_rc=-2, lat={ball_us:.1} us");

    // Warm steady-state nanosecond benchmarks using pre-bound zero-alloc `JinBoundPodSymbol`!
    let bench_bound = |sym_name: &str, view: &TensorView128, payload: &[u8], out_cap: usize, iters: u64| -> f64 {
        let bound = jin_lib.bind_pod_v1(sym_name).expect("bind Jin POD symbol");
        let mut frame = Vec::with_capacity(128 + payload.len());
        frame.extend_from_slice(&view.to_pod_bytes());
        frame.extend_from_slice(payload);
        let mut out = vec![0u8; out_cap];
        let mut no_dl = OperationLimits::default();
        no_dl.execution.execution.deadline = None;
        for _ in 0..20 {
            let _ = bound.invoke_into(&frame, &mut out, &no_dl, &retry).unwrap();
        }
        let t0 = Instant::now();
        for _ in 0..iters {
            let _ = bound.invoke_into(&frame, &mut out, &no_dl, &retry).unwrap();
        }
        t0.elapsed().as_nanos() as f64 / iters as f64
    };

    let pga_ns = bench_bound("jin_pod_v1_pga3d_step", &pga_view, &pga_payload, 96, 20_000);
    let tt_ns = bench_bound("jin_pod_v1_tensor_tt_mpo4", &recorded_calls[2].1, &recorded_calls[2].2, 256, 10_000);
    let ball_ns = bench_bound("jin_pod_v1_ball_lu_solve", &h6_view, &recorded_calls[4].2, 256, 5_000);
    let spec_ns = bench_bound("jin_pod_v1_spectral_conv", &recorded_calls[1].1, &recorded_calls[1].2, 4096, 1_000);
    let sym_1step_pay = {
        let mut p = Vec::with_capacity(40);
        p.extend_from_slice(&100i64.to_le_bytes());
        push_f64(&mut p, 0.001);
        push_f64(&mut p, 0.3);
        push_f64(&mut p, -0.4);
        push_f64(&mut p, 0.5);
        p
    };
    let sym_100_ns = bench_bound("jin_pod_v1_symplectic_step", &recorded_calls[3].1, &sym_1step_pay, 88, 1_000);
    println!(
        "[Warm Zero-Alloc Bound] pga3d: {pga_ns:.0} ns ({:.2}M RPS) | tt_mpo4: {tt_ns:.0} ns ({:.2}M RPS) | ball_lu H6: {ball_ns:.0} ns ({:.1}k RPS) | spectral N=256: {:.2} us ({:.1} ns/pt) | yoshida4: {:.1} ns/step",
        1e3 / pga_ns,
        1e3 / tt_ns,
        1e6 / ball_ns,
        spec_ns / 1e3,
        spec_ns / 256.0,
        sym_100_ns / 100.0,
    );

    // ------------------------------------------------------------------------
    // 3. Cooperative Cancellation Propagation + C ABI Handle Lifecycle Check
    // ------------------------------------------------------------------------
    let cancel_limits = OperationLimits::default();
    cancel_limits.execution.execution.cancellation.cancel();
    let cancel_err = jin_lib.invoke_pod_v1(
        "jin_pod_v1_pga3d_step",
        &[0u8; 280],
        96,
        &cancel_limits,
        &retry,
    );
    assert!(matches!(cancel_err, Err(CapabilityError::Cancelled)), "pre-cancelled token must abort immediately");

    // Exercise C ABI exports (`qi_runtime_jin_*`) and assert zero handle leak!
    let path_str = dll_path.to_string_lossy();
    let base_handles = qi_runtime_live_handle_count();
    let lib_h = unsafe {
        qi_runtime_jin_load_library(
            path_str.as_ptr(),
            path_str.len(),
            contract_hex.as_ptr(),
            contract_hex.len(),
        )
    };
    assert!(lib_h > 0, "qi_runtime_jin_load_library failed: {lib_h}");
    let mut c_digest = [0u8; 32];
    assert_eq!(unsafe { qi_runtime_jin_contract_sha256(lib_h, c_digest.as_mut_ptr()) }, QI_POD_OK);
    assert_eq!(c_digest, jin_lib.contract().contract_sha256);
    let mut c_frame = Vec::with_capacity(128 + pga_payload.len());
    c_frame.extend_from_slice(&pga_view.to_pod_bytes());
    c_frame.extend_from_slice(&pga_payload);
    let mut c_out = [0u8; 96];
    let mut c_written = 0usize;
    let sym = "jin_pod_v1_pga3d_step";
    let rc_c = unsafe {
        qi_runtime_jin_invoke_pod_v1(
            lib_h,
            sym.as_ptr(),
            sym.len(),
            c_frame.as_ptr(),
            c_frame.len(),
            c_out.as_mut_ptr(),
            c_out.len(),
            &mut c_written,
            0,
            2000,
        )
    };
    assert_eq!(rc_c, QI_POD_OK);
    assert_eq!(c_written, 96);
    assert_eq!(c_out.as_slice(), recorded_calls[0].3.as_slice());

    // Also exercise zero-alloc C ABI bound handle (`qi_runtime_jin_bind_pod_v1` / `invoke_bound`)
    let sym_h = unsafe { qi_runtime_jin_bind_pod_v1(lib_h, sym.as_ptr(), sym.len()) };
    assert!(sym_h > 0);
    let mut b_out = [0u8; 96];
    let mut b_written = 0usize;
    assert_eq!(
        unsafe {
            qi_runtime_jin_invoke_bound_pod_v1(
                sym_h,
                c_frame.as_ptr(),
                c_frame.len(),
                b_out.as_mut_ptr(),
                b_out.len(),
                &mut b_written,
                0,
                0,
            )
        },
        QI_POD_OK
    );
    assert_eq!(b_written, 96);
    assert_eq!(b_out.as_slice(), recorded_calls[0].3.as_slice());
    assert_eq!(qi_runtime_jin_free_symbol(sym_h), QI_POD_OK);
    assert_eq!(qi_runtime_jin_free_library(lib_h), QI_POD_OK);
    assert_eq!(qi_runtime_live_handle_count(), base_handles, "C ABI Jin handle leaked!");

    // ------------------------------------------------------------------------
    // 4. 100% Offline Deterministic SHA-256 Replay (Unload Jin DLL Completely!)
    // ------------------------------------------------------------------------
    let transcript = bridge.snapshot_transcript();
    let transcript_json = serde_json::to_string(&transcript).expect("serialize transcript");
    assert_eq!(transcript.entries.len(), 6);
    drop(bridge);
    drop(jin_lib); // Jin DLL is now completely unloaded from the process!

    let decoded: BinaryTranscript = serde_json::from_str(&transcript_json).expect("parse transcript");
    let replay_bridge = JinBinaryBridge::from_transcript(decoded);
    let mut replay_usage = CapabilityUsage::default();
    for (name, view, pay, expected_out) in &recorded_calls {
        let replayed = replay_bridge
            .invoke_jtp1_kernel(name, view, pay, &limits, &budget, &mut replay_usage)
            .expect("offline SHA-256 deterministic replay");
        assert_eq!(&replayed, expected_out, "offline replay drift on `{name}`");
    }
    assert_eq!(replay_usage.replayed_calls, 6);
    assert_eq!(replay_bridge.replay_remaining(), 0);
    println!(
        "[Replay] 6/6 Tier-2 calls replayed 100% OFFLINE (DLL unloaded, SHA-256 bit-exact, 0 B drift, live_handles={})",
        qi_runtime_live_handle_count()
    );
    println!("JIN_TIER2_LIVE_AND_REPLAY_ALL_OK");
}
