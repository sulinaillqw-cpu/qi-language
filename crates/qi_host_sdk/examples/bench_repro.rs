//! Self-contained, one-command reproducible benchmark for Qi v1.6.1 in-process
//! resident engines (Pure Interpreter `lyi_vm`, Scalar JIT, Unboxed POD JIT,
//! `CompiledDecisionTree`, `AdaptiveGuardChain`, `NodeVault`, `qi_std` Byte-Class AC).
//!
//! Run:
//!   cargo run --release -p qi_host_sdk --example bench_repro --offline

use std::sync::Arc;
use std::thread;
use std::time::Instant;

use lyi_vm::run_checked_function_with_lists;
use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    AdaptiveGuardChain, DecisionRule, DecisionTableCompiler, FastGuardVerdict, FeatureRange,
    NodeVault, NodeVaultConfig, OperationLimits, PredicateGuard, Program, SecurityDecisionPod,
    SecurityVerdict, StdAttachmentMode, TextLiteralGuard, ValueContext,
};

fn threads() -> usize {
    thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

fn bench_mt<F>(num_threads: usize, iters_per_thread: u64, work: F) -> (f64, f64)
where
    F: Fn(usize, u64) -> i64 + Send + Sync + 'static,
{
    let work = Arc::new(work);
    let started = Instant::now();
    if num_threads == 1 {
        let sink = work(0, iters_per_thread);
        std::hint::black_box(sink);
    } else {
        let mut handles = Vec::with_capacity(num_threads);
        for tid in 0..num_threads {
            let w = Arc::clone(&work);
            handles.push(thread::spawn(move || {
                let sink = w(tid, iters_per_thread);
                std::hint::black_box(sink);
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
    }
    let elapsed_s = started.elapsed().as_secs_f64();
    let total_ops = (num_threads as u64 * iters_per_thread) as f64;
    let rps = total_ops / elapsed_s;
    let avg_ns = (elapsed_s * 1e9) / (iters_per_thread as f64);
    (avg_ns, rps)
}

fn unbounded_limits(max_instructions: u64) -> OperationLimits {
    let mut lim = OperationLimits::default();
    lim.execution.execution.max_instructions = max_instructions;
    lim.execution.execution.deadline = None;
    lim.execution.max_work = max_instructions.saturating_mul(100).max(100_000_000);
    lim.execution.values.max_work = max_instructions.saturating_mul(20).max(10_000_000);
    lim.execution.values.max_stored_nodes = max_instructions.saturating_mul(2).max(1_000_000);
    lim.execution.values.max_stored_slots = max_instructions.saturating_mul(2).max(1_000_000);
    lim.execution.values.max_reference_copies = max_instructions.saturating_mul(2).max(1_000_000);
    lim.execution.execution.max_string_bytes = 262_144;
    lim.execution.values.max_string_bytes = 262_144;
    lim
}

fn main() {
    let nt = threads();
    println!("=== Qi v1.6.1 Reproducible In-Process Resident Benchmark ===");
    println!("Logical CPUs detected: {nt}");
    println!("Note: All numbers below are in-process resident (zero process spawn / zero cold compile).\n");

    // 1. Pure Interpreter (0% JIT) vs Scalar Native JIT on lcg_10k
    let lcg_src = r#"
pub fun lcg_10k(seed: Int) -> Int {
    let x = seed
    let i = 0
    while i < 10000 {
        x = (x * 1103515245 + 12345) & 2147483647
        i += 1
    }
    return x
}
fun main() {}
"#;
    let lcg_prog = Arc::new(Program::compile("lcg.qi", lcg_src).unwrap());
    let lcg_fn = lcg_prog.bind_any("lcg_10k").unwrap();
    let lcg_fn_id = lcg_fn.id();
    let lcg_lim = unbounded_limits(500_000);

    // Measure exact VM instruction count for one call
    let mut vc = ValueContext::scalar_only(lcg_lim.execution.values);
    let arg0 = vc.integer(42).unwrap();
    let probe = run_checked_function_with_lists(
        lcg_prog.verified(),
        lcg_fn_id,
        &[arg0],
        &lcg_lim.execution,
        &lcg_lim.lists,
    )
    .unwrap();
    let exact_ins = probe.execution.execution_usage.instructions;
    let expected_lcg = vc.as_int(&probe.execution.return_value.unwrap()).unwrap();

    // Pure Interpreter (0% JIT)
    let p_clone = Arc::clone(&lcg_prog);
    let (vm_1t_ns, vm_1t_rps) = bench_mt(1, 400, move |_, n| {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(42).unwrap();
        let mut acc = 0i64;
        for _ in 0..n {
            let r = run_checked_function_with_lists(
                p_clone.verified(),
                lcg_fn_id,
                &[a.clone()],
                &lim.execution,
                &lim.lists,
            )
            .unwrap();
            let got = vc.as_int(&r.execution.return_value.unwrap()).unwrap();
            assert_eq!(got, expected_lcg);
            acc ^= got;
        }
        acc
    });
    let p_clone = Arc::clone(&lcg_prog);
    let (_, vm_mt_rps) = bench_mt(nt, 200, move |_, n| {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(42).unwrap();
        let mut acc = 0i64;
        for _ in 0..n {
            let r = run_checked_function_with_lists(
                p_clone.verified(),
                lcg_fn_id,
                &[a.clone()],
                &lim.execution,
                &lim.lists,
            )
            .unwrap();
            if let Some(rv) = r.execution.return_value {
                acc ^= vc.as_int(&rv).unwrap_or(0);
            }
        }
        acc
    });
    println!(
        "[Pure-VM 0% JIT lcg_10k ({exact_ins} exact ins)] 1T: {:.1} us ({:.1} MIPS) | {nt}T: {:.1} MIPS ({:.2}x)",
        vm_1t_ns / 1e3,
        (vm_1t_rps * exact_ins as f64) / 1e6,
        (vm_mt_rps * exact_ins as f64) / 1e6,
        vm_mt_rps / vm_1t_rps,
    );

    // Scalar Native JIT lcg_10k (warmup once first)
    let _ = lcg_prog
        .invoke(
            &lcg_fn,
            &lcg_lim,
            |ctx| Ok(vec![ctx.integer(42)?]),
            |ctx, v| ctx.as_int(v),
        )
        .unwrap();
    let p_clone = Arc::clone(&lcg_prog);
    let (jit_1t_ns, jit_1t_rps) = bench_mt(1, 5_000, move |_, n| {
        let f = p_clone.bind_any("lcg_10k").unwrap();
        let lim = unbounded_limits(500_000);
        let mut acc = 0i64;
        for _ in 0..n {
            let r = p_clone
                .invoke(
                    &f,
                    &lim,
                    |ctx| Ok(vec![ctx.integer(42)?]),
                    |ctx, v| ctx.as_int(v),
                )
                .unwrap();
            acc ^= r.value;
        }
        acc
    });
    let p_clone = Arc::clone(&lcg_prog);
    let (_, jit_mt_rps) = bench_mt(nt, 5_000, move |_, n| {
        let f = p_clone.bind_any("lcg_10k").unwrap();
        let lim = unbounded_limits(500_000);
        let mut acc = 0i64;
        for _ in 0..n {
            let r = p_clone
                .invoke(
                    &f,
                    &lim,
                    |ctx| Ok(vec![ctx.integer(42)?]),
                    |ctx, v| ctx.as_int(v),
                )
                .unwrap();
            acc ^= r.value;
        }
        acc
    });
    println!(
        "[Scalar JIT lcg_10k ({exact_ins} ins)]          1T: {:.2} us ({:.2} BIPS) | {nt}T: {:.2} BIPS ({:.2}x)",
        jit_1t_ns / 1e3,
        (jit_1t_rps * exact_ins as f64) / 1e9,
        (jit_mt_rps * exact_ins as f64) / 1e9,
        jit_mt_rps / jit_1t_rps,
    );

    // 2. Unboxed POD Native JIT (80B + 32B -> 80B particle step)
    let pod_src = r#"
@repr(c, size = 80)
struct Anchor80 {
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
struct Impulse32 {
    dt: Float
    dx: Float
    dy: Float
    damp: Float
}

pub fun step_particle(a: Anchor80, u: Impulse32) -> Anchor80 {
    let nvx = (a.vx + u.dx * u.dt) * u.damp
    let nvy = (a.vy + u.dy * u.dt) * u.damp
    let nx = a.x + nvx * u.dt
    let ny = a.y + nvy * u.dt
    return Anchor80(
        id: a.id + 1,
        x: nx,
        y: ny,
        z: a.z,
        vx: nvx,
        vy: nvy,
        vz: a.vz,
        mass: a.mass,
        energy: a.energy * u.damp,
        flags: a.flags
    )
}
fun main() {}
"#;
    let pod_prog = Arc::new(Program::compile("pod80.qi", pod_src).unwrap());
    let mut pod_in = [0u8; 112];
    pod_in[0..8].copy_from_slice(&1i64.to_le_bytes());
    pod_in[8..16].copy_from_slice(&1.0f64.to_le_bytes());
    pod_in[56..64].copy_from_slice(&2.5f64.to_le_bytes());
    pod_in[64..72].copy_from_slice(&100.0f64.to_le_bytes());
    pod_in[80..88].copy_from_slice(&0.01f64.to_le_bytes());
    pod_in[88..96].copy_from_slice(&0.5f64.to_le_bytes());
    pod_in[104..112].copy_from_slice(&0.99f64.to_le_bytes());
    {
        let f = pod_prog.bind_any("step_particle").unwrap();
        let mut out = [0u8; 80];
        let _ = pod_prog
            .invoke_pod(&f, &pod_in, &mut out, &unbounded_limits(100_000))
            .unwrap();
    }
    let p_clone = Arc::clone(&pod_prog);
    let (pod_1t_ns, pod_1t_rps) = bench_mt(1, 500_000, move |_, n| {
        let f = p_clone.bind_any("step_particle").unwrap();
        let lim = unbounded_limits(100_000);
        let mut out = [0u8; 80];
        let mut acc = 0i64;
        for _ in 0..n {
            let _ = p_clone.invoke_pod(&f, &pod_in, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out[0..8].try_into().unwrap());
        }
        acc
    });
    let p_clone = Arc::clone(&pod_prog);
    let (_, pod_mt_rps) = bench_mt(nt, 300_000, move |_, n| {
        let f = p_clone.bind_any("step_particle").unwrap();
        let lim = unbounded_limits(100_000);
        let mut out = [0u8; 80];
        let mut acc = 0i64;
        for _ in 0..n {
            let _ = p_clone.invoke_pod(&f, &pod_in, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out[0..8].try_into().unwrap());
        }
        acc
    });
    println!(
        "[Unboxed POD JIT 80B+32B->80B (Rust direct)]    1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        pod_1t_ns,
        pod_1t_rps / 1e6,
        pod_mt_rps / 1e6,
        pod_mt_rps / pod_1t_rps,
    );

    // 3. CompiledDecisionTree (64 rules x 4 features)
    let mut compiler = DecisionTableCompiler::new(
        4,
        SecurityDecisionPod {
            verdict: SecurityVerdict::Allow as i64,
            reason_code: 0,
            risk_score_bp: 0,
            flags: 0,
        },
    );
    for r in 0..64i64 {
        let lo0 = (r % 8) * 100;
        let lo1 = (r / 8) * 100;
        compiler = compiler
            .add_rule(DecisionRule {
                name: format!("rule_{r}"),
                conditions: vec![
                    FeatureRange { lo: lo0, hi: lo0 + 99 },
                    FeatureRange { lo: lo1, hi: lo1 + 99 },
                    FeatureRange::ANY,
                    FeatureRange::ANY,
                ],
                decision: SecurityDecisionPod {
                    verdict: if r % 3 == 0 {
                        SecurityVerdict::Deny as i64
                    } else {
                        SecurityVerdict::Allow as i64
                    },
                    reason_code: 1000 + r,
                    risk_score_bp: r * 100,
                    flags: 1,
                },
            })
            .unwrap();
    }
    let tree = Arc::new(compiler.compile().unwrap());
    let t_clone = Arc::clone(&tree);
    let (dt_1t_ns, dt_1t_rps) = bench_mt(1, 2_000_000, move |_, n| {
        let mut acc = 0i64;
        for i in 0..n {
            let f = [((i * 37) % 800) as i64, ((i * 53) % 800) as i64, 10, 20];
            acc ^= t_clone.evaluate(&f).reason_code;
        }
        acc
    });
    let t_clone = Arc::clone(&tree);
    let (_, dt_mt_rps) = bench_mt(nt, 2_000_000, move |tid, n| {
        let mut acc = 0i64;
        for i in 0..n {
            let k = i + (tid as u64) * 17;
            let f = [((k * 37) % 800) as i64, ((k * 53) % 800) as i64, 10, 20];
            acc ^= t_clone.evaluate(&f).reason_code;
        }
        acc
    });
    println!(
        "[CompiledDecisionTree 64 rules x 4 dims]        1T: {:.1} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        dt_1t_ns,
        dt_1t_rps / 1e6,
        dt_mt_rps / 1e6,
        dt_mt_rps / dt_1t_rps,
    );

    // 4. AdaptiveGuardChain (300 literal rules + AC fusion)
    let mut lits = Vec::with_capacity(300);
    for i in 0..300usize {
        lits.push(TextLiteralGuard {
            id: format!("lit_{i}"),
            reason_code: (2000 + i) as u32,
            pattern: format!("evil_sig_{i:04}_payload"),
        });
    }
    let preds: Vec<PredicateGuard<()>> = Vec::new();
    let chain = Arc::new(AdaptiveGuardChain::build(preds, lits, false, 4096).unwrap());
    let sample_text =
        "normal request payload without attacks, repeated context for realistic scan size "
            .repeat(8);
    let c_clone = Arc::clone(&chain);
    let txt_clone = sample_text.clone();
    let (ac_1t_ns, ac_1t_rps) = bench_mt(1, 500_000, move |_, n| {
        let mut acc = 0i64;
        for _ in 0..n {
            if matches!(c_clone.evaluate_fast(&(), &txt_clone), FastGuardVerdict::Deny { .. }) {
                acc += 1;
            }
        }
        acc
    });
    let c_clone = Arc::clone(&chain);
    let txt_clone = sample_text.clone();
    let (_, ac_mt_rps) = bench_mt(nt, 300_000, move |_, n| {
        let mut acc = 0i64;
        for _ in 0..n {
            if matches!(c_clone.evaluate_fast(&(), &txt_clone), FastGuardVerdict::Deny { .. }) {
                acc += 1;
            }
        }
        acc
    });
    println!(
        "[AdaptiveGuardChain 300 rules + AC]             1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        ac_1t_ns,
        ac_1t_rps / 1e6,
        ac_mt_rps / 1e6,
        ac_mt_rps / ac_1t_rps,
    );

    // 5. NodeVault Regime A (95% hot / 5% cold, cap 64)
    let vault = Arc::new(NodeVault::<u64>::new(NodeVaultConfig {
        max_resident_nodes: 64,
        ..NodeVaultConfig::default()
    }));
    for k in 0..48u64 {
        let _ = vault.access_with(k, || Ok::<(Arc<u64>, usize), ()>((Arc::new(k * 7), 64)), |v| *v);
    }
    let v_clone = Arc::clone(&vault);
    let (nv_1t_ns, nv_1t_rps) = bench_mt(1, 1_000_000, move |_, n| {
        let mut acc = 0u64;
        for i in 0..n {
            let key = if i % 20 == 0 { 100 + (i % 900) } else { i % 48 };
            acc ^= v_clone
                .access_with(
                    key,
                    || Ok::<(Arc<u64>, usize), ()>((Arc::new(key * 7), 64)),
                    |v| *v,
                )
                .unwrap();
        }
        acc as i64
    });
    let v_clone = Arc::clone(&vault);
    let (_, nv_mt_rps) = bench_mt(nt, 500_000, move |tid, n| {
        let mut acc = 0u64;
        for i in 0..n {
            let k = i + (tid as u64) * 31;
            let key = if k % 20 == 0 { 100 + (k % 900) } else { k % 48 };
            acc ^= v_clone
                .access_with(
                    key,
                    || Ok::<(Arc<u64>, usize), ()>((Arc::new(key * 7), 64)),
                    |v| *v,
                )
                .unwrap();
        }
        acc as i64
    });
    println!(
        "[NodeVault Regime A (cap 64, 95/5)]             1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        nv_1t_ns,
        nv_1t_rps / 1e6,
        nv_mt_rps / 1e6,
        nv_mt_rps / nv_1t_rps,
    );

    // 6a. Resident Byte-Class AC engine (lyi_stdlib zero-unsafe DFA, 3,200 patterns x 2KB doc)
    let raw_pats: Vec<String> = (0..3200)
        .map(|i| format!("ngram_token_{i:04}_decontam"))
        .collect();
    let doc_2kb = format!(
        "{} ngram_token_3199_decontam",
        "fn compute(x: i64) -> i64 { x + 1 }\n".repeat(55)
    );
    let resident_ac = Arc::new(lyi_stdlib::ByteClassAhoCorasick::compile(&raw_pats, false).unwrap());
    let ac_r1 = Arc::clone(&resident_ac);
    let d_r1 = doc_2kb.clone();
    let (res_ac_1t_ns, res_ac_1t_rps) = bench_mt(1, 200_000, move |_, n| {
        let mut acc = 0i64;
        for _ in 0..n {
            if let Some(m) = ac_r1.find_first(&d_r1) {
                acc += m.pattern_index as i64;
            }
        }
        acc
    });
    let ac_r2 = Arc::clone(&resident_ac);
    let d_r2 = doc_2kb.clone();
    let (_, res_ac_mt_rps) = bench_mt(nt, 100_000, move |_, n| {
        let mut acc = 0i64;
        for _ in 0..n {
            if let Some(m) = ac_r2.find_first(&d_r2) {
                acc += m.pattern_index as i64;
            }
        }
        acc
    });
    println!(
        "[Resident Byte-Class AC DFA (3200 x 2KB, 0-copy)] 1T: {:.2} us ({:.1}k RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        res_ac_1t_ns / 1e3,
        res_ac_1t_rps / 1e3,
        res_ac_mt_rps / 1e6,
        res_ac_mt_rps / res_ac_1t_rps,
    );

    // 6b. qi_std.pattern.ac_first sandboxed end-to-end (includes per-call 80KB pattern string transfer)
    let pat_src = r#"import qi_std.pattern as pat
pub fun scan_multi(packed: String, text: String) -> Int {
    let mp = pat.MultiPattern(packed: packed, num_patterns: 3200, ignore_case: false)
    match pat.ac_first(mp, text) {
        pat.MultiMatchResult::Found(m) => { return m.pattern_index }
        _ => { return -1 }
    }
}
fun main() {}
"#;
    let ac_prog = Arc::new(
        Program::compile_with_std(
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: pat_src.to_owned(),
            }],
            StdAttachmentMode::Auto,
        )
        .unwrap(),
    );
    let packed_pats: String = raw_pats.join("\x1f");
    let ac_lim = unbounded_limits(500_000);
    {
        let f = ac_prog.bind_any("scan_multi").unwrap();
        let r = ac_prog
            .invoke(
                &f,
                &ac_lim,
                |ctx| Ok(vec![ctx.string(&packed_pats)?, ctx.string(&doc_2kb)?]),
                |ctx, v| ctx.as_int(v),
            )
            .unwrap();
        assert_eq!(r.value, 3199);
    }
    let p_clone = Arc::clone(&ac_prog);
    let pk1 = packed_pats.clone();
    let d1 = doc_2kb.clone();
    let (std_ac_1t_ns, std_ac_1t_rps) = bench_mt(1, 20_000, move |_, n| {
        let f = p_clone.bind_any("scan_multi").unwrap();
        let lim = unbounded_limits(500_000);
        let mut acc = 0i64;
        for _ in 0..n {
            let r = p_clone
                .invoke(
                    &f,
                    &lim,
                    |ctx| Ok(vec![ctx.string(&pk1)?, ctx.string(&d1)?]),
                    |ctx, v| ctx.as_int(v),
                )
                .unwrap();
            acc += r.value;
        }
        acc
    });
    let p_clone = Arc::clone(&ac_prog);
    let pk2 = packed_pats.clone();
    let d2 = doc_2kb.clone();
    let (_, std_ac_mt_rps) = bench_mt(nt, 10_000, move |_, n| {
        let f = p_clone.bind_any("scan_multi").unwrap();
        let lim = unbounded_limits(500_000);
        let mut acc = 0i64;
        for _ in 0..n {
            let r = p_clone
                .invoke(
                    &f,
                    &lim,
                    |ctx| Ok(vec![ctx.string(&pk2)?, ctx.string(&d2)?]),
                    |ctx, v| ctx.as_int(v),
                )
                .unwrap();
            acc += r.value;
        }
        acc
    });
    println!(
        "[qi_std.pattern Byte-Class AC (3200 x 2KB)]     1T: {:.2} us ({:.1}k RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        std_ac_1t_ns / 1e3,
        std_ac_1t_rps / 1e3,
        std_ac_mt_rps / 1e6,
        std_ac_mt_rps / std_ac_1t_rps,
    );

    println!("\nALL_BENCH_REPRO_OK");
}
