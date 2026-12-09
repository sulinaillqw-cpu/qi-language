use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    governance::MultiTenantRuleRegistry, services::ServiceLimits, CapabilityBudget, CapabilityError,
    CapabilityUsage, HostErrorKind, JinBinaryBridge, JinKernelAbiVersion, JinKernelInvoker,
    JinKernelSpec, OperationLimits, PodError, Program, StdAttachmentMode,
};

struct ScaleVelocityJinKernel {
    spec: JinKernelSpec,
    live_calls: Arc<AtomicUsize>,
}

impl JinKernelInvoker for ScaleVelocityJinKernel {
    fn spec(&self) -> &JinKernelSpec {
        &self.spec
    }

    fn execute(&self, input: &[u8], limits: &OperationLimits) -> Result<Vec<u8>, CapabilityError> {
        if limits.execution.execution.cancellation.is_cancelled() {
            return Err(CapabilityError::Cancelled);
        }
        self.live_calls.fetch_add(1, Ordering::SeqCst);
        if input.len() != 80 {
            return Err(CapabilityError::InvalidPayload {
                message: format!("expected 80B ParticleAnchor, got {}", input.len()),
            });
        }
        let mut out = input.to_vec();
        // Double vx (offset 32..40) and increment flags (offset 72..80)
        let vx = f64::from_le_bytes(input[32..40].try_into().unwrap());
        let flags = i64::from_le_bytes(input[72..80].try_into().unwrap());
        out[32..40].copy_from_slice(&(vx * 2.0).to_le_bytes());
        out[72..80].copy_from_slice(&(flags | 0x10).to_le_bytes());
        Ok(out)
    }
}

#[test]
fn invoke_pod_80b_particle_anchor_and_telemetry_validates_layout_nan_and_bool() {
    let src = r#"
@repr(c, size = 80)
struct ParticleAnchor {
    id: Int
    x: Float
    y: Float
    z: Float
    vx: Float
    vy: Float
    vz: Float
    mass: Float
    energy: Float
    flags: Int
}

@repr(c, size = 32)
struct HostTelemetry {
    now_unix_ms: Int
    gpu_temp_mc: Int
    disk_free_mb: Int
    healthy: Bool
}

fun step_policy(anchor: ParticleAnchor, tel: HostTelemetry) -> ParticleAnchor {
    if !tel.healthy || tel.gpu_temp_mc > 85000 {
        return ParticleAnchor(energy: anchor.energy * 0.5, flags: anchor.flags | 1, ..anchor)
    }
    return ParticleAnchor(
        x: anchor.x + anchor.vx,
        y: anchor.y + anchor.vy,
        z: anchor.z + anchor.vz,
        flags: anchor.flags | 2,
        ..anchor
    )
}

fun main() {}
"#;
    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: src.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .unwrap();
    let step_fn = program.bind_any("step_policy").unwrap();
    let layout = program.function_pod_layout(&step_fn).unwrap();
    assert_eq!(layout.in_bytes, 112); // 80 + 32
    assert_eq!(layout.out_bytes, 80);

    // Pack 80B ParticleAnchor + 32B HostTelemetry directly into stack bytes (zero JSON!)
    let mut in_buf = [0u8; 112];
    in_buf[0..8].copy_from_slice(&42_i64.to_le_bytes()); // id
    in_buf[8..16].copy_from_slice(&1.5_f64.to_le_bytes()); // x
    in_buf[16..24].copy_from_slice(&2.5_f64.to_le_bytes()); // y
    in_buf[24..32].copy_from_slice(&3.5_f64.to_le_bytes()); // z
    in_buf[32..40].copy_from_slice(&0.5_f64.to_le_bytes()); // vx
    in_buf[40..48].copy_from_slice(&1.0_f64.to_le_bytes()); // vy
    in_buf[48..56].copy_from_slice(&(-0.5_f64).to_le_bytes()); // vz
    in_buf[56..64].copy_from_slice(&10.0_f64.to_le_bytes()); // mass
    in_buf[64..72].copy_from_slice(&100.0_f64.to_le_bytes()); // energy
    in_buf[72..80].copy_from_slice(&0_i64.to_le_bytes()); // flags
    // HostTelemetry at offset 80..112
    in_buf[80..88].copy_from_slice(&1_700_000_000_000_i64.to_le_bytes()); // now_unix_ms
    in_buf[88..96].copy_from_slice(&65_000_i64.to_le_bytes()); // gpu_temp_mc (65 C)
    in_buf[96..104].copy_from_slice(&50_000_i64.to_le_bytes()); // disk_free_mb
    in_buf[104] = 1; // healthy = true

    let mut out_buf = [0xAAu8; 80];
    let limits = OperationLimits::default();
    let res = program
        .invoke_pod(&step_fn, &in_buf, &mut out_buf, &limits)
        .unwrap();
    assert_eq!(res.bytes_written, 80);
    assert_eq!(i64::from_le_bytes(out_buf[0..8].try_into().unwrap()), 42);
    assert_eq!(f64::from_le_bytes(out_buf[8..16].try_into().unwrap()), 2.0);
    assert_eq!(f64::from_le_bytes(out_buf[16..24].try_into().unwrap()), 3.5);
    assert_eq!(f64::from_le_bytes(out_buf[24..32].try_into().unwrap()), 3.0);
    assert_eq!(i64::from_le_bytes(out_buf[72..80].try_into().unwrap()), 2);

    // Overheating GPU (> 85000 mC) deterministically triggers energy throttle!
    in_buf[88..96].copy_from_slice(&91_000_i64.to_le_bytes());
    let res2 = program
        .invoke_pod(&step_fn, &in_buf, &mut out_buf, &limits)
        .unwrap();
    assert_eq!(res2.bytes_written, 80);
    assert_eq!(
        f64::from_le_bytes(out_buf[64..72].try_into().unwrap()),
        50.0
    );
    assert_eq!(i64::from_le_bytes(out_buf[72..80].try_into().unwrap()), 1);

    // NaN float in POD buffer MUST be rejected at boundary!
    let mut bad_nan = in_buf;
    bad_nan[8..16].copy_from_slice(&f64::NAN.to_le_bytes());
    let err = program
        .invoke_pod(&step_fn, &bad_nan, &mut out_buf, &limits)
        .unwrap_err();
    assert!(matches!(
        err.kind,
        HostErrorKind::Pod(PodError::NonFiniteFloat { offset: 8 })
    ));

    // Invalid Bool byte (2) MUST be rejected at boundary!
    let mut bad_bool = in_buf;
    bad_bool[104] = 2;
    let err_b = program
        .invoke_pod(&step_fn, &bad_bool, &mut out_buf, &limits)
        .unwrap_err();
    assert!(matches!(
        err_b.kind,
        HostErrorKind::Pod(PodError::InvalidBool {
            offset: 104,
            byte: 2
        })
    ));

    // Multi-tenant registry zero-JSON POD invoke works cleanly too!
    let registry = MultiTenantRuleRegistry::new();
    registry
        .deploy_sources(
            "sim-tenant",
            "v1",
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: src.to_owned(),
            }],
            StdAttachmentMode::Auto,
        )
        .unwrap();
    let reg_res = registry
        .invoke_pod("sim-tenant", "step_policy", &in_buf, &mut out_buf, &limits)
        .unwrap()
        .unwrap();
    assert_eq!(reg_res.bytes_written, 80);
    assert_eq!(
        f64::from_le_bytes(out_buf[64..72].try_into().unwrap()),
        50.0
    );
}

#[test]
fn jin_binary_bridge_zero_json_zero_hex_record_and_offline_replay() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut rec = JinBinaryBridge::new_recording();
    rec.register(ScaleVelocityJinKernel {
        spec: JinKernelSpec {
            name: "particle.scale_vel".to_owned(),
            description: "Zero-JSON 80B ParticleAnchor velocity kernel".to_owned(),
            abi_version: JinKernelAbiVersion::V1,
            max_input_bytes: 80,
            max_output_bytes: 80,
            deterministic: true,
            supports_cancellation: true,
        },
        live_calls: calls.clone(),
    });

    let mut anchor = [0u8; 80];
    anchor[32..40].copy_from_slice(&3.25_f64.to_le_bytes());
    anchor[72..80].copy_from_slice(&0x03_i64.to_le_bytes());

    let limits = OperationLimits::default();
    let budget = CapabilityBudget::default();
    let mut usage = CapabilityUsage::default();

    let live_out = rec
        .invoke_pod_kernel("particle.scale_vel", &anchor, &limits, &budget, &mut usage)
        .unwrap();
    assert_eq!(live_out.len(), 80);
    assert_eq!(f64::from_le_bytes(live_out[32..40].try_into().unwrap()), 6.5);
    assert_eq!(i64::from_le_bytes(live_out[72..80].try_into().unwrap()), 0x13);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    // 100% offline binary replay produces byte-identical output with ZERO live kernel calls!
    let replay = JinBinaryBridge::from_transcript(rec.snapshot_transcript());
    let mut replay_usage = CapabilityUsage::default();
    let replay_out = replay
        .invoke_pod_kernel("particle.scale_vel", &anchor, &limits, &budget, &mut replay_usage)
        .unwrap();
    assert_eq!(replay_out, live_out);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(replay.replay_remaining(), 0);
}

#[test]
fn decimal_pod_runs_on_zero_json_hot_path() {
    let source = r#"
import qi_std.decimal as dec

@repr(c, size = 24)
struct LedgerEntry {
    account_id: Int
    amount: dec.Decimal
}

fun apply_ten_percent_discount(entry: LedgerEntry) -> LedgerEntry {
    // 85.50 * 0.90 = 76.95 (exact 12-digit scaled decimal math, zero float drift)
    let rate = dec.Decimal(mantissa: 90, scale: 2)
    let raw = entry.amount.mantissa * rate.mantissa
    let out_amount = dec.Decimal(mantissa: raw / 100, scale: entry.amount.scale)
    return LedgerEntry(
        account_id: entry.account_id,
        amount: out_amount
    )
}

fun main() {}
"#;
    let prog = Program::compile_with_std(
        &[QiSourceFile {
            name: "ledger_pod.qi".into(),
            text: source.into(),
        }],
        StdAttachmentMode::Auto,
    )
    .expect("compile decimal POD program");
    let func = prog.bind_any("apply_ten_percent_discount").expect("bind");
    let layout = prog.function_pod_layout(&func).expect("POD layout");
    assert_eq!(layout.in_bytes, 24);
    assert_eq!(layout.out_bytes, 24);

    // Encode LedgerEntry { account_id: 7, amount: Decimal { mantissa: 8550, scale: 2 } }
    let mut in_buf = [0u8; 24];
    in_buf[0..8].copy_from_slice(&7_i64.to_le_bytes());
    in_buf[8..16].copy_from_slice(&8550_i64.to_le_bytes());
    in_buf[16..24].copy_from_slice(&2_i64.to_le_bytes());

    let mut out_buf = [0u8; 24];
    let written = prog
        .invoke_pod(&func, &in_buf, &mut out_buf, &OperationLimits::default())
        .expect("invoke_pod decimal");
    assert_eq!(written.bytes_written, 24);
    assert_eq!(i64::from_le_bytes(out_buf[0..8].try_into().unwrap()), 7);
    assert_eq!(i64::from_le_bytes(out_buf[8..16].try_into().unwrap()), 7695);
    assert_eq!(i64::from_le_bytes(out_buf[16..24].try_into().unwrap()), 2);
}

#[test]
fn fixed_size_pod_arrays_work_across_pod_jit_json_and_bounds() {
    let source = r#"
@repr(c, size = 200)
struct TopKBatch {
    scores: [Float; 8]
    ids: [Int; 16]
    flags: [Bool; 4]
}

@repr(c, size = 72)
struct TopKResult {
    best_id: Int
    normalized: [Float; 8]
}

fun rank_topk(batch: TopKBatch) -> TopKResult {
    let sum = 0.0
    for s in batch.scores {
        sum = sum + s
    }
    let best_idx = 0
    let best_score = batch.scores[0]
    for i in 1..list_length(batch.scores) {
        let sc = batch.scores[i]
        if sc > best_score {
            best_score = sc
            best_idx = i
        }
    }
    let norm = [0.0; 8]
    for i in 0..8 {
        let v = batch.scores[i]
        if sum > 0.0 {
            norm = list_set(norm, i, v / sum)
        }
    }
    let best_id = if batch.flags[0] {
        batch.ids[best_idx]
    } else {
        -1
    }
    return TopKResult(
        best_id: best_id,
        normalized: norm
    )
}

fun read_oob(batch: TopKBatch, idx: Int) -> Int {
    return batch.ids[idx]
}

fun main() {}
"#;
    let prog = Program::compile("topk.qi", source).expect("compile fixed-array POD");
    let rank = prog.bind_any("rank_topk").expect("bind rank_topk");
    let layout = prog.function_pod_layout(&rank).expect("POD layout");
    assert_eq!(layout.in_bytes, 200);
    assert_eq!(layout.out_bytes, 72);

    // 64B scores + 128B ids + 4B flags + 4B tail padding = 200B
    let mut in_buf = [0u8; 200];
    let scores = [1.0_f64, 2.0, 5.0, 2.0, 0.0, 0.0, 0.0, 0.0]; // sum = 10.0, best = idx 2
    for (i, s) in scores.iter().enumerate() {
        in_buf[i * 8..(i + 1) * 8].copy_from_slice(&s.to_le_bytes());
    }
    for i in 0..16_usize {
        let id = 1000 + (i as i64) * 10;
        in_buf[64 + i * 8..64 + (i + 1) * 8].copy_from_slice(&id.to_le_bytes());
    }
    in_buf[192] = 1; // flags[0] = true

    let mut out_buf = [0u8; 72];
    let written = prog
        .invoke_pod(&rank, &in_buf, &mut out_buf, &OperationLimits::default())
        .expect("invoke_pod rank_topk");
    assert_eq!(written.bytes_written, 72);
    let best_id = i64::from_le_bytes(out_buf[0..8].try_into().unwrap());
    assert_eq!(best_id, 1020);
    let n2 = f64::from_le_bytes(out_buf[8 + 2 * 8..8 + 3 * 8].try_into().unwrap());
    assert!((n2 - 0.5).abs() < 1e-12, "expected 0.5, got {n2}");

    // Also verify JSON array codec round-trip
    let json_args = serde_json::to_vec(&serde_json::json!([{
        "scores": [1.0, 2.0, 5.0, 2.0, 0.0, 0.0, 0.0, 0.0],
        "ids": [1000, 1010, 1020, 1030, 1040, 1050, 1060, 1070, 1080, 1090, 1100, 1110, 1120, 1130, 1140, 1150],
        "flags": [true, false, false, false]
    }]))
    .unwrap();
    let json_out = prog
        .invoke_json_bytes(
            &rank,
            &json_args,
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .expect("invoke_json fixed-size array");
    assert_eq!(json_out.value["best_id"], 1020);
    assert!((json_out.value["normalized"][2].as_f64().unwrap() - 0.5).abs() < 1e-12);

    // Dynamic out-of-bounds index traps deterministically (no UB, no panic)
    let oob = prog.bind_any("read_oob").expect("bind read_oob");
    let mut oob_in = [0u8; 208];
    oob_in[..200].copy_from_slice(&in_buf);
    oob_in[200..208].copy_from_slice(&16_i64.to_le_bytes());
    let mut oob_out = [0u8; 8];
    let err = prog
        .invoke_pod(&oob, &oob_in, &mut oob_out, &OperationLimits::default())
        .expect_err("out-of-bounds index must trap");
    assert!(matches!(err.kind, HostErrorKind::Runtime(_) | HostErrorKind::Pod(_)));
}
