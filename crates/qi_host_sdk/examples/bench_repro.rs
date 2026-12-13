//! Self-contained, one-command reproducible benchmark for Qi v1.8.0 in-process
//! resident engines (Pure Interpreter `lyi_vm`, Scalar JIT, Unboxed Frame/POD JIT,
//! `policy table` BSP JIT, Auto-AC Fusion, `qi_ext/curriculum` Frame JIT,
//! `qi_std.math.route_math_op` Frame JIT, `SemanticVaultRouter` Markov-2 + 2-bit Vault,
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
    Markov2PrefetchConfig, MathWorkloadFrame, NodeVault, NodeVaultConfig, OperationLimits,
    PredicateGuard, Program, SecurityDecisionPod, SecurityVerdict, SemanticVaultRouter,
    StdAttachmentMode, TextLiteralGuard, ValueContext, MATH_WORKLOAD_RIGID_3D_KINEMATICS,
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
    println!("=== Qi v1.8.0 Reproducible In-Process Resident Benchmark ===");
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

    // 7. Pure-VM W3_struct_enum_list (0% JIT: 1,000 iters x 10-field Struct + Enum + List)
    let w3_src = r#"
struct Record10 {
    a: Int
    b: Int
    c: Int
    d: Int
    e: Int
    f: Int
    g: Int
    h: Int
    i: Int
    j: Int
}

enum StepTag {
    Keep(Int)
    Boost(Int, Int)
}

pub fun w3_struct_enum_list(iters: Int) -> Int {
    let acc = 0
    let k = 0
    let xs = List<Int>()
    xs = list_append(xs, 3)
    xs = list_append(xs, 5)
    xs = list_append(xs, 7)
    xs = list_append(xs, 11)
    while k < iters {
        let r = Record10(
            a: k, b: k + 1, c: k + 2, d: k + 3, e: k + 4,
            f: k + 5, g: k + 6, h: k + 7, i: k + 8, j: k + 9
        )
        let tag = if (k & 1) == 0 { StepTag::Keep(r.a + r.j) } else { StepTag::Boost(r.c, r.g) }
        let delta = match tag {
            StepTag::Keep(v) => v
            StepTag::Boost(x, y) => x + y
        }
        let item = list_get(xs, k & 3)
        acc = (acc + delta + item) & 2147483647
        k += 1
    }
    return acc
}
fun main() {}
"#;
    let w3_prog = Arc::new(Program::compile("w3.qi", w3_src).unwrap());
    let w3_fn = w3_prog.bind_any("w3_struct_enum_list").unwrap();
    let w3_fn_id = w3_fn.id();
    let w3_probe = {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(1000).unwrap();
        let r = run_checked_function_with_lists(
            w3_prog.verified(),
            w3_fn_id,
            &[a],
            &lim.execution,
            &lim.lists,
        )
        .unwrap();
        vc.as_int(&r.execution.return_value.unwrap()).unwrap()
    };
    let p_clone = Arc::clone(&w3_prog);
    let (w3_1t_ns, w3_1t_rps) = bench_mt(1, 400, move |_, n| {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(1000).unwrap();
        let mut acc = 0i64;
        for _ in 0..n {
            let r = run_checked_function_with_lists(
                p_clone.verified(),
                w3_fn_id,
                &[a.clone()],
                &lim.execution,
                &lim.lists,
            )
            .unwrap();
            let got = vc.as_int(&r.execution.return_value.unwrap()).unwrap();
            assert_eq!(got, w3_probe);
            acc ^= got;
        }
        acc
    });
    let p_clone = Arc::clone(&w3_prog);
    let (_, w3_mt_rps) = bench_mt(nt, 200, move |_, n| {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(1000).unwrap();
        let mut acc = 0i64;
        for _ in 0..n {
            let r = run_checked_function_with_lists(
                p_clone.verified(),
                w3_fn_id,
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
        "[Pure-VM 0% JIT W3 (1000x 10-field Struct+Enum)] 1T: {:.1} us ({:.0} RPS) | {nt}T: {:.0} RPS ({:.2}x)",
        w3_1t_ns / 1e3,
        w3_1t_rps,
        w3_mt_rps,
        w3_mt_rps / w3_1t_rps,
    );

    // 8. Pure-VM interface dynamic dispatch (heterogeneous List<Rule> + closure vtables)
    let iface_src = r#"
interface ScoreRule {
    fun score(self, x: Int) -> Int
}

struct LinearRule {
    weight: Int
    bias: Int
}

impl ScoreRule for LinearRule {
    fun score(self, x: Int) -> Int {
        return x * self.weight + self.bias
    }
}

struct ClampRule {
    ceiling: Int
}

impl ScoreRule for ClampRule {
    fun score(self, x: Int) -> Int {
        if x > self.ceiling { return self.ceiling }
        return x
    }
}

pub fun eval_interface_batch(seed: Int) -> Int {
    let r1 = LinearRule(weight: 3, bias: 7)
    let r2 = ClampRule(ceiling: 500)
    let r3 = LinearRule(weight: 2, bias: 11)
    let rules = List<ScoreRule>()
    rules = list_append(rules, r1)
    rules = list_append(rules, r2)
    rules = list_append(rules, r3)
    let acc = 0
    let i = 0
    while i < 100 {
        for rule in rules {
            acc = (acc + rule.score(seed + i)) & 2147483647
        }
        i += 1
    }
    return acc
}
fun main() {}
"#;
    let iface_prog = Arc::new(Program::compile("iface.qi", iface_src).unwrap());
    let iface_fn = iface_prog.bind_any("eval_interface_batch").unwrap();
    let iface_fn_id = iface_fn.id();
    let iface_probe = {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(42).unwrap();
        let r = run_checked_function_with_lists(
            iface_prog.verified(),
            iface_fn_id,
            &[a],
            &lim.execution,
            &lim.lists,
        )
        .unwrap();
        vc.as_int(&r.execution.return_value.unwrap()).unwrap()
    };
    let p_clone = Arc::clone(&iface_prog);
    let (if_1t_ns, if_1t_rps) = bench_mt(1, 400, move |_, n| {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(42).unwrap();
        let mut acc = 0i64;
        for _ in 0..n {
            let r = run_checked_function_with_lists(
                p_clone.verified(),
                iface_fn_id,
                &[a.clone()],
                &lim.execution,
                &lim.lists,
            )
            .unwrap();
            let got = vc.as_int(&r.execution.return_value.unwrap()).unwrap();
            assert_eq!(got, iface_probe);
            acc ^= got;
        }
        acc
    });
    let p_clone = Arc::clone(&iface_prog);
    let (_, if_mt_rps) = bench_mt(nt, 200, move |_, n| {
        let lim = unbounded_limits(500_000);
        let mut vc = ValueContext::scalar_only(lim.execution.values);
        let a = vc.integer(42).unwrap();
        let mut acc = 0i64;
        for _ in 0..n {
            let r = run_checked_function_with_lists(
                p_clone.verified(),
                iface_fn_id,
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
        "[Pure-VM 0% JIT interface (300 vtable calls)]    1T: {:.1} us ({:.0} RPS) | {nt}T: {:.0} RPS ({:.2}x)",
        if_1t_ns / 1e3,
        if_1t_rps,
        if_mt_rps,
        if_mt_rps / if_1t_rps,
    );

    // 9. qi_ext/curriculum 216B -> 160B Frame ([Int; 16] + Decimal)
    let curr_src = include_str!("../../../libraries/qi_ext/curriculum/src/lib.qi");
    let curr_prog = Arc::new(
        Program::compile_with_std(
            &[
                QiSourceFile {
                    name: "src/curriculum.qi".to_owned(),
                    text: curr_src.to_owned(),
                },
                QiSourceFile {
                    name: "src/main.qi".to_owned(),
                    text: "import curriculum\nfun main() {}\n".to_owned(),
                },
            ],
            StdAttachmentMode::Auto,
        )
        .unwrap(),
    );
    let mut curr_in = [0u8; 216];
    // step=1000, free_disk_mb=80000, daily_tokens_m=120, daily_quota_m=500
    curr_in[0..8].copy_from_slice(&1000i64.to_le_bytes());
    curr_in[8..16].copy_from_slice(&80000i64.to_le_bytes());
    curr_in[16..24].copy_from_slice(&120i64.to_le_bytes());
    curr_in[24..32].copy_from_slice(&500i64.to_le_bytes());
    // val_loss={18500, 4}, best_val_loss={18000, 4}
    curr_in[32..40].copy_from_slice(&18500i64.to_le_bytes());
    curr_in[40..48].copy_from_slice(&4i64.to_le_bytes());
    curr_in[48..56].copy_from_slice(&18000i64.to_le_bytes());
    curr_in[56..64].copy_from_slice(&4i64.to_le_bytes());
    // lang_err_bp[0..4] = [500, 1000, 4000, 500]
    curr_in[64..72].copy_from_slice(&500i64.to_le_bytes());
    curr_in[72..80].copy_from_slice(&1000i64.to_le_bytes());
    curr_in[80..88].copy_from_slice(&4000i64.to_le_bytes());
    curr_in[88..96].copy_from_slice(&500i64.to_le_bytes());
    // active_langs=4, min_disk_mb=10000, max_loss_spike_bp=1500
    curr_in[192..200].copy_from_slice(&4i64.to_le_bytes());
    curr_in[200..208].copy_from_slice(&10000i64.to_le_bytes());
    curr_in[208..216].copy_from_slice(&1500i64.to_le_bytes());
    {
        let f = curr_prog.bind_any("curriculum.decide_curriculum").unwrap();
        let mut out = [0u8; 160];
        let _ = curr_prog
            .invoke_pod(&f, &curr_in, &mut out, &unbounded_limits(100_000))
            .unwrap();
        let action = i64::from_le_bytes(out[0..8].try_into().unwrap());
        let reason = i64::from_le_bytes(out[8..16].try_into().unwrap());
        assert_eq!(action, 1);
        assert_eq!(reason, 1001);
    }
    let p_clone = Arc::clone(&curr_prog);
    let (cur_1t_ns, cur_1t_rps) = bench_mt(1, 20_000, move |_, n| {
        let f = p_clone.bind_any("curriculum.decide_curriculum").unwrap();
        let lim = unbounded_limits(100_000);
        let mut out = [0u8; 160];
        let mut acc = 0i64;
        for _ in 0..n {
            let _ = p_clone.invoke_pod(&f, &curr_in, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out[32..40].try_into().unwrap());
        }
        acc
    });
    let p_clone = Arc::clone(&curr_prog);
    let (_, cur_mt_rps) = bench_mt(nt, 10_000, move |_, n| {
        let f = p_clone.bind_any("curriculum.decide_curriculum").unwrap();
        let lim = unbounded_limits(100_000);
        let mut out = [0u8; 160];
        let mut acc = 0i64;
        for _ in 0..n {
            let _ = p_clone.invoke_pod(&f, &curr_in, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out[32..40].try_into().unwrap());
        }
        acc
    });
    println!(
        "[qi_ext/curriculum 216B->160B ([Int;16]+Dec)]   1T: {:.2} us ({:.1}k RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        cur_1t_ns / 1e3,
        cur_1t_rps / 1e3,
        cur_mt_rps / 1e6,
        cur_mt_rps / cur_1t_rps,
    );

    // 10. Compiler Auto-AC Fusion (8-literal `s.contains(...) || ...` on 2KB text)
    let auto_ac_src = r#"
pub fun check_8_lits(s: String) -> Bool {
    return s.contains("DROP TABLE") || s.contains("UNION SELECT") || s.contains("IGNORE PREVIOUS") || s.contains("169.254.169.254") || s.contains("BEGIN RSA PRIVATE KEY") || s.contains("metadata.google.internal") || s.contains("xp_cmdshell") || s.contains("ngram_token_3199_decontam")
}
fun main() {}
"#;
    let auto_ac_prog = Arc::new(Program::compile("auto_ac.qi", auto_ac_src).unwrap());
    {
        let f = auto_ac_prog.bind_any("check_8_lits").unwrap();
        let r = auto_ac_prog
            .invoke(
                &f,
                &unbounded_limits(100_000),
                |ctx| Ok(vec![ctx.string(&doc_2kb)?]),
                |ctx, v| ctx.as_bool(v),
            )
            .unwrap();
        assert!(r.value);
    }
    let p_clone = Arc::clone(&auto_ac_prog);
    let d1 = doc_2kb.clone();
    let (aac_1t_ns, aac_1t_rps) = bench_mt(1, 100_000, move |_, n| {
        let f = p_clone.bind_any("check_8_lits").unwrap();
        let lim = unbounded_limits(100_000);
        let mut acc = 0i64;
        for _ in 0..n {
            let r = p_clone
                .invoke(&f, &lim, |ctx| Ok(vec![ctx.string(&d1)?]), |ctx, v| ctx.as_bool(v))
                .unwrap();
            acc += r.value as i64;
        }
        acc
    });
    let p_clone = Arc::clone(&auto_ac_prog);
    let d2 = doc_2kb.clone();
    let (_, aac_mt_rps) = bench_mt(nt, 50_000, move |_, n| {
        let f = p_clone.bind_any("check_8_lits").unwrap();
        let lim = unbounded_limits(100_000);
        let mut acc = 0i64;
        for _ in 0..n {
            let r = p_clone
                .invoke(&f, &lim, |ctx| Ok(vec![ctx.string(&d2)?]), |ctx, v| ctx.as_bool(v))
                .unwrap();
            acc += r.value as i64;
        }
        acc
    });
    println!(
        "[Compiler Auto-AC Fusion (8 lits x 2KB doc)]    1T: {:.2} us ({:.1}k RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        aac_1t_ns / 1e3,
        aac_1t_rps / 1e3,
        aac_mt_rps / 1e6,
        aac_mt_rps / aac_1t_rps,
    );

    // 11. First-class `policy table` (64 rules x 2 dims lowered to O(log R) BSP + Frame JIT)
    let mut pt_src = String::from("pub policy table route_64(x: Int, y: Int) -> Int {\n");
    for r in 0..64i64 {
        let lo0 = (r % 8) * 100;
        let lo1 = (r / 8) * 100;
        pt_src.push_str(&format!(
            "    when x >= {} && x <= {} && y >= {} && y <= {} => {}\n",
            lo0,
            lo0 + 99,
            lo1,
            lo1 + 99,
            1000 + r
        ));
    }
    pt_src.push_str("    default => 0\n}\nfun main() {}\n");
    let pt_prog = Arc::new(Program::compile("policy_table64.qi", &pt_src).unwrap());
    let mut pt_in = [0u8; 16];
    pt_in[0..8].copy_from_slice(&350i64.to_le_bytes());
    pt_in[8..16].copy_from_slice(&550i64.to_le_bytes());
    {
        let f = pt_prog.bind_any("route_64").unwrap();
        let mut out = [0u8; 8];
        let _ = pt_prog
            .invoke_pod(&f, &pt_in, &mut out, &unbounded_limits(100_000))
            .unwrap();
        assert_eq!(i64::from_le_bytes(out), 1043);
    }
    let p_clone = Arc::clone(&pt_prog);
    let (pt_1t_ns, pt_1t_rps) = bench_mt(1, 500_000, move |_, n| {
        let f = p_clone.bind_any("route_64").unwrap();
        let lim = unbounded_limits(100_000);
        let mut in_buf = [0u8; 16];
        let mut out = [0u8; 8];
        let mut acc = 0i64;
        for i in 0..n {
            let x = ((i * 37) % 800) as i64;
            let y = ((i * 53) % 800) as i64;
            in_buf[0..8].copy_from_slice(&x.to_le_bytes());
            in_buf[8..16].copy_from_slice(&y.to_le_bytes());
            let _ = p_clone.invoke_pod(&f, &in_buf, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out);
        }
        acc
    });
    let p_clone = Arc::clone(&pt_prog);
    let (_, pt_mt_rps) = bench_mt(nt, 300_000, move |tid, n| {
        let f = p_clone.bind_any("route_64").unwrap();
        let lim = unbounded_limits(100_000);
        let mut in_buf = [0u8; 16];
        let mut out = [0u8; 8];
        let mut acc = 0i64;
        for i in 0..n {
            let k = i + (tid as u64) * 17;
            let x = ((k * 37) % 800) as i64;
            let y = ((k * 53) % 800) as i64;
            in_buf[0..8].copy_from_slice(&x.to_le_bytes());
            in_buf[8..16].copy_from_slice(&y.to_le_bytes());
            let _ = p_clone.invoke_pod(&f, &in_buf, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out);
        }
        acc
    });
    println!(
        "[policy table 64 rules (BSP -> Unboxed JIT)]    1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        pt_1t_ns,
        pt_1t_rps / 1e6,
        pt_mt_rps / 1e6,
        pt_mt_rps / pt_1t_rps,
    );

    // 12. `qi_std.math.route_math_op` (64B -> 32B Unboxed Frame JIT, v1.8.0)
    let math_src = r#"
import qi_std.math as m
pub fun route_op(spec: m.MathWorkloadFrame) -> m.MathRouteFrame {
    return m.route_math_op(spec)
}
fun main() {}
"#;
    let math_prog = Arc::new(
        Program::compile_with_std(
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: math_src.to_owned(),
            }],
            StdAttachmentMode::Auto,
        )
        .unwrap(),
    );
    let math_in = MathWorkloadFrame {
        workload_kind: MATH_WORKLOAD_RIGID_3D_KINEMATICS,
        payload_bytes: 64,
        dim: 3,
        ..Default::default()
    }
    .to_frame_bytes();
    let p_clone = Arc::clone(&math_prog);
    let (mr_1t_ns, mr_1t_rps) = bench_mt(1, 500_000, move |_, n| {
        let f = p_clone.bind_any("route_op").unwrap();
        let lim = unbounded_limits(100_000);
        let mut out = [0u8; 32];
        let mut acc = 0i64;
        for _ in 0..n {
            let _ = p_clone.invoke_pod(&f, &math_in, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out[8..16].try_into().unwrap());
        }
        acc
    });
    let p_clone = Arc::clone(&math_prog);
    let (_, mr_mt_rps) = bench_mt(nt, 300_000, move |_, n| {
        let f = p_clone.bind_any("route_op").unwrap();
        let lim = unbounded_limits(100_000);
        let mut out = [0u8; 32];
        let mut acc = 0i64;
        for _ in 0..n {
            let _ = p_clone.invoke_pod(&f, &math_in, &mut out, &lim).unwrap();
            acc ^= i64::from_le_bytes(out[8..16].try_into().unwrap());
        }
        acc
    });
    println!(
        "[qi_std.math route_math_op (64B->32B JIT)]      1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        mr_1t_ns,
        mr_1t_rps / 1e6,
        mr_mt_rps / 1e6,
        mr_mt_rps / mr_1t_rps,
    );

    // 13. `SemanticVaultRouter` (1,024 x 64D 2-bit FWHT + exact FP32 + bounded NodeVault cap 64 + Markov-2)
    let sv_dim = 64usize;
    let sv_n = 1024usize;
    let mut sv_router = SemanticVaultRouter::<u64>::new(
        sv_dim,
        0x2026_1800,
        NodeVaultConfig {
            max_resident_nodes: 64,
            max_resident_bytes: 0,
            base_admission_k: 2,
            storm_admission_k: 4,
            aging_window: 2048,
        },
        Markov2PrefetchConfig::default(),
    )
    .unwrap();
    let mut sv_vecs = Vec::with_capacity(sv_n);
    let mut sv_seed = 0xCAFE_1800_55AAu64;
    for _ in 0..sv_n {
        let mut v = vec![0.0f32; sv_dim];
        let mut s2 = 0.0f32;
        for d in 0..sv_dim {
            sv_seed = sv_seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            let x = (((sv_seed >> 40) as f32) / ((1u64 << 24) as f32)) * 2.0 - 1.0;
            v[d] = x;
            s2 += x * x;
        }
        let inv = 1.0 / s2.sqrt();
        for x in &mut v { *x *= inv; }
        sv_router.push_embedding(&v);
        sv_vecs.push(v);
    }
    let sv_router = Arc::new(sv_router);
    let sv_vecs = Arc::new(sv_vecs);
    // Warm hot chain (0..16)
    for _ in 0..4 {
        for i in 0..16 {
            let _ = sv_router
                .query_and_execute(&sv_vecs[i], 4, 24, |idx| Ok::<_, ()>((Arc::new(idx as u64), 64)), |x| *x)
                .unwrap();
        }
    }
    let r_c = Arc::clone(&sv_router);
    let v_c = Arc::clone(&sv_vecs);
    let (sv_hot_1t_ns, sv_hot_1t_rps) = bench_mt(1, 500_000, move |_, n| {
        let mut acc = 0i64;
        for i in 0..n {
            let target = (i as usize) % 16;
            let (_, _, val) = r_c
                .query_and_execute_tiered(
                    &v_c[target],
                    0.985,
                    4,
                    16,
                    |idx| Ok::<_, ()>((Arc::new(idx as u64), 64)),
                    |x| *x,
                )
                .unwrap()
                .unwrap();
            acc ^= val as i64;
        }
        acc
    });
    let r_c = Arc::clone(&sv_router);
    let v_c = Arc::clone(&sv_vecs);
    let (_, sv_hot_mt_rps) = bench_mt(nt, 300_000, move |tid, n| {
        let mut acc = 0i64;
        for i in 0..n {
            let target = ((i as usize) + tid) % 16;
            let (_, _, val) = r_c
                .query_and_execute_tiered(
                    &v_c[target],
                    0.985,
                    4,
                    16,
                    |idx| Ok::<_, ()>((Arc::new(idx as u64), 64)),
                    |x| *x,
                )
                .unwrap()
                .unwrap();
            acc ^= val as i64;
        }
        acc
    });
    let r_c = Arc::clone(&sv_router);
    let v_c = Arc::clone(&sv_vecs);
    let (sv_1t_ns, sv_1t_rps) = bench_mt(1, 100_000, move |_, n| {
        let mut acc = 0i64;
        for i in 0..n {
            let target = (i as usize) % 16;
            let (_, _, val) = r_c
                .query_and_execute_fast(&v_c[target], 4, 16, |idx| Ok::<_, ()>((Arc::new(idx as u64), 64)), |x| *x)
                .unwrap()
                .unwrap();
            acc ^= val as i64;
        }
        acc
    });
    let r_c = Arc::clone(&sv_router);
    let v_c = Arc::clone(&sv_vecs);
    let (_, sv_mt_rps) = bench_mt(nt, 50_000, move |tid, n| {
        let mut acc = 0i64;
        for i in 0..n {
            let target = ((i as usize) + tid) % 16;
            let (_, _, val) = r_c
                .query_and_execute_fast(&v_c[target], 4, 16, |idx| Ok::<_, ()>((Arc::new(idx as u64), 64)), |x| *x)
                .unwrap()
                .unwrap();
            acc ^= val as i64;
        }
        acc
    });
    let sv_m = sv_router.metrics();
    assert!(sv_m.vault.peak_resident_nodes <= 64);
    assert!(sv_m.hot_tier_hits > 0);
    println!(
        "[SemanticVaultRouter 1024x64D (Hot L1 Exact)]   1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x, peak={}/64)",
        sv_hot_1t_ns,
        sv_hot_1t_rps / 1e6,
        sv_hot_mt_rps / 1e6,
        sv_hot_mt_rps / sv_hot_1t_rps,
        sv_m.vault.peak_resident_nodes,
    );
    println!(
        "[SemanticVaultRouter 1024x64D (Cold 2bit+FP32)] 1T: {:.0} ns ({:.1}k RPS) | {nt}T: {:.2}M RPS ({:.2}x, peak={}/64)",
        sv_1t_ns,
        sv_1t_rps / 1e3,
        sv_mt_rps / 1e6,
        sv_mt_rps / sv_1t_rps,
        sv_m.vault.peak_resident_nodes,
    );

    println!("\nALL_BENCH_REPRO_OK");
}
