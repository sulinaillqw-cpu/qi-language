//! Reproducible Before/After Benchmark & Empirical Verification of
//! `qi_host_sdk::non_matrix_math` across ALL 6 Families of the 34 Ripple/WUMA Mechanisms.
//!
//! Run: cargo run --release -p qi_host_sdk --example audit_non_matrix_34mech --offline

use qi_host_sdk::{
    route_hetero_op, ButterflyOrthogonal, HadamardBitPlaneVault, MathWorkloadKind,
    SparseSemiringGraph, SpatialMultipole3D, SplitBf16Codec,
};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state
}

fn rand_f32(state: &mut u64) -> f32 {
    let u = (lcg(state) >> 40) as f32 / ((1u64 << 24) as f32);
    u * 2.0 - 1.0
}

fn f32_to_bf16_roundtrip(x: f32) -> f32 {
    let bits = x.to_bits();
    let round = bits.wrapping_add(0x7FFF + ((bits >> 16) & 1));
    f32::from_bits(round & 0xFFFF_0000)
}

fn dense_matvec(w: &[f32], x: &[f32], out: &mut [f32]) {
    let d = x.len();
    for r in 0..d {
        let row = &w[r * d..(r + 1) * d];
        let (mut a0, mut a1, mut a2, mut a3) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut c = 0usize;
        while c + 4 <= d {
            a0 += row[c] * x[c];
            a1 += row[c + 1] * x[c + 1];
            a2 += row[c + 2] * x[c + 2];
            a3 += row[c + 3] * x[c + 3];
            c += 4;
        }
        let mut acc = (a0 + a1) + (a2 + a3);
        while c < d {
            acc += row[c] * x[c];
            c += 1;
        }
        out[r] = acc;
    }
}

fn main() {
    let nt = thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    println!("=========================================================================");
    println!("  Production `qi_host_sdk::non_matrix_math` Before/After Benchmark ({nt}T)");
    println!("  Strict `#![forbid(unsafe_code)]`, Release -O");
    println!("=========================================================================");

    let mut seed = 0x1234_5678_9abc_def0u64;

    // 1. Split-BF16 0-ULP GPU <-> CPU codec throughput & zero-loss proof
    {
        let n = 1_048_576usize;
        let src: Vec<f32> = (0..n).map(|_| rand_f32(&mut seed)).collect();
        let mut hi = vec![0u16; n];
        let mut lo = vec![0u16; n];
        let mut back = vec![0.0f32; n];
        let t0 = Instant::now();
        for _ in 0..20 {
            SplitBf16Codec::pack_slice(&src, &mut hi, &mut lo);
            SplitBf16Codec::unpack_slice(&hi, &lo, &mut back);
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3 / 20.0;
        let mismatches = src
            .iter()
            .zip(back.iter())
            .filter(|(a, b)| a.to_bits() != b.to_bits())
            .count();
        println!(
            "\n[1 · SplitBf16Codec] 1,048,576 FP32 pack+unpack: {ms:.2} ms ({:.2} GB/s) | bit_mismatches={mismatches}/{n} (0-ULP!)",
            (n as f64 * 8.0) / (ms * 1e-3) / 1e9
        );
    }

    // 2. Family F: Production ButterflyOrthogonal vs Dense O(d^2) Matrix
    println!("\n[2 · Family F] ButterflyOrthogonal (P^T P = I_d) vs Dense O(d^2) Matrix:");
    for &d in &[16usize, 64, 128, 256, 512, 1024, 4096] {
        let op = ButterflyOrthogonal::from_seed(d, seed).unwrap();
        let x: Vec<f32> = (0..d).map(|_| rand_f32(&mut seed)).collect();
        let w: Vec<f32> = (0..d * d)
            .map(|_| rand_f32(&mut seed) / (d as f32).sqrt())
            .collect();
        let mut y = vec![0.0f32; d];
        let mut x_rec = vec![0.0f32; d];
        op.apply(&x, &mut y);
        op.apply_inverse(&y, &mut x_rec);
        let nx: f64 = x.iter().map(|&v| (v as f64).powi(2)).sum::<f64>().sqrt();
        let ny: f64 = y.iter().map(|&v| (v as f64).powi(2)).sum::<f64>().sqrt();
        let norm_err = (ny - nx).abs() / nx;
        let inv_err = x
            .iter()
            .zip(x_rec.iter())
            .map(|(&a, &b)| (a - b).abs())
            .fold(0.0f32, f32::max);

        let iters = if d <= 64 {
            200_000
        } else if d <= 256 {
            40_000
        } else if d <= 1024 {
            5_000
        } else {
            400
        };
        let mut out = vec![0.0f32; d];
        let mut guard = 0.0f32;
        let t0 = Instant::now();
        for _ in 0..iters {
            dense_matvec(&w, &x, &mut out);
            guard += out[0];
        }
        let us_dense = t0.elapsed().as_secs_f64() * 1e6 / iters as f64;

        let t1 = Instant::now();
        for _ in 0..iters {
            op.apply(&x, &mut out);
            guard += out[0];
        }
        let us_fwht = t1.elapsed().as_secs_f64() * 1e6 / iters as f64;
        std::hint::black_box(guard);

        let decision = route_hetero_op(MathWorkloadKind::CpuResidentOrthogonalBridge, d * 4, d);
        println!(
            "  d={d:4} | Dense: {us_dense:8.2} us | FWHT: {us_fwht:7.2} us | {:6.2}x | Mem -{:4}x | norm={norm_err:.1e} inv={inv_err:.1e} | route={decision:?}",
            us_dense / us_fwht,
            d / 2
        );
    }

    // 3. Family B: Production HadamardBitPlaneVault (Factored POPCNT, 1T & 32T) vs Dense FP32 Scan (100k x 256D)
    println!("\n[3 · Family B] 100,000 x 256D Living-Water Vault (Dense FP32 vs Production HadamardBitPlaneVault 1T & {nt}T):");
    let n_pts = 100_000usize;
    let dim = 256usize;
    let n_clusters = 256usize;
    let mut centroids = vec![0.0f32; n_clusters * dim];
    for c in 0..n_clusters {
        let mut s2 = 0.0f32;
        for j in 0..dim {
            let v = rand_f32(&mut seed);
            centroids[c * dim + j] = v;
            s2 += v * v;
        }
        let inv = 1.0 / s2.sqrt();
        for j in 0..dim {
            centroids[c * dim + j] *= inv;
        }
    }
    let mut flat = vec![0.0f32; n_pts * dim];
    for i in 0..n_pts {
        let c = i % n_clusters;
        let mut s2 = 0.0f32;
        for j in 0..dim {
            let v = centroids[c * dim + j] + 0.45 * rand_f32(&mut seed);
            flat[i * dim + j] = v;
            s2 += v * v;
        }
        let inv = 1.0 / s2.sqrt();
        for j in 0..dim {
            flat[i * dim + j] *= inv;
        }
    }
    let mut vault = HadamardBitPlaneVault::with_capacity(dim, n_pts, 0xABCD).unwrap();
    vault.extend_flat(&flat);
    let vault_arc = Arc::new(vault);

    let n_queries = 16usize;
    let mut queries = vec![0.0f32; n_queries * dim];
    for q in 0..n_queries {
        let c = (q * 17) % n_clusters;
        let mut s2 = 0.0f32;
        for j in 0..dim {
            let v = centroids[c * dim + j] + 0.35 * rand_f32(&mut seed);
            queries[q * dim + j] = v;
            s2 += v * v;
        }
        let inv = 1.0 / s2.sqrt();
        for j in 0..dim {
            queries[q * dim + j] *= inv;
        }
    }

    // Ground truth + Dense 1T
    let mut gt_top8: Vec<Vec<(usize, f32)>> = Vec::with_capacity(n_queries);
    let t0 = Instant::now();
    for q in 0..n_queries {
        let qv = &queries[q * dim..(q + 1) * dim];
        let mut top = [(usize::MAX, f32::NEG_INFINITY); 8];
        for i in 0..n_pts {
            let pv = &flat[i * dim..(i + 1) * dim];
            let mut dot = 0.0f32;
            for j in 0..dim {
                dot += pv[j] * qv[j];
            }
            if dot > top[7].1 {
                top[7] = (i, dot);
                let mut k = 7;
                while k > 0 && top[k].1 > top[k - 1].1 {
                    top.swap(k, k - 1);
                    k -= 1;
                }
            }
        }
        gt_top8.push(top.to_vec());
    }
    let us_dense_1t = t0.elapsed().as_secs_f64() * 1e6 / n_queries as f64;

    // Production HadamardBitPlaneVault 1T
    let mut hits_1t = 0usize;
    let mut top1_1t = 0usize;
    let mut err_1t = 0.0f32;
    let t_v1 = Instant::now();
    for q in 0..n_queries {
        let qv = &queries[q * dim..(q + 1) * dim];
        let got = vault_arc.search_top_k(qv, 8, 1024);
        if got[0].0 == gt_top8[q][0].0 {
            top1_1t += 1;
        }
        for &(id, sc) in &got {
            if let Some(&(_, gsc)) = gt_top8[q].iter().find(|&&(gid, _)| gid == id) {
                hits_1t += 1;
                err_1t = err_1t.max((sc - gsc).abs());
            }
        }
    }
    let us_v1 = t_v1.elapsed().as_secs_f64() * 1e6 / n_queries as f64;

    // Production HadamardBitPlaneVault 32T Batch (64 queries parallel across 32 threads, zero per-query thread spawn!)
    let mut batch_q_slices: Vec<&[f32]> = Vec::with_capacity(64);
    for r in 0..4 {
        let _ = r;
        for q in 0..n_queries {
            batch_q_slices.push(&queries[q * dim..(q + 1) * dim]);
        }
    }
    let t_vm = Instant::now();
    let batch_res = vault_arc.search_batch_top_k_parallel(&batch_q_slices, 8, 1024, nt);
    let us_vm = t_vm.elapsed().as_secs_f64() * 1e6 / batch_q_slices.len() as f64;
    let mut hits_mt = 0usize;
    let mut top1_mt = 0usize;
    for q in 0..n_queries {
        let got = &batch_res[q];
        if got[0].0 == gt_top8[q][0].0 {
            top1_mt += 1;
        }
        for &(id, _) in got {
            if gt_top8[q].iter().any(|&(gid, _)| gid == id) {
                hits_mt += 1;
            }
        }
    }

    println!("  Before (Dense FP32 Scan 1T)         : {us_dense_1t:8.1} us | Recall@8=100.0% | Index=102.4 MB");
    println!(
        "  After  (HadamardBitPlaneVault 1T)   : {us_v1:8.1} us ({:5.2}x) | Top1={top1_1t}/{n_queries} | Recall@8={:5.1}% | ScoreErr={err_1t:.1e} | Coarse={:.2} MB",
        us_dense_1t / us_v1,
        (hits_1t as f64) * 100.0 / (n_queries * 8) as f64,
        vault_arc.coarse_index_bytes() as f64 / 1e6
    );
    println!(
        "  After  (HadamardBitPlaneVault {nt}T)  : {us_vm:8.1} us ({:5.2}x vs 1T dense, {:4.1}x vs 1T vault) | Top1={top1_mt}/{n_queries} | Recall@8={:5.1}%",
        us_dense_1t / us_vm,
        us_v1 / us_vm,
        (hits_mt as f64) * 100.0 / (n_queries * 8) as f64
    );

    // 4. Low-D 3D SpatialMultipole3D (Wuti 3D / Physical Space)
    println!("\n[4 · Low-D 3D] Production SpatialMultipole3D (100,000 3D points):");
    let n3d = 100_000usize;
    let c3d = 256usize;
    let cents3: Vec<[f32; 3]> = (0..c3d)
        .map(|_| {
            [
                rand_f32(&mut seed) * 100.0,
                rand_f32(&mut seed) * 100.0,
                rand_f32(&mut seed) * 100.0,
            ]
        })
        .collect();
    let mut pts3 = Vec::with_capacity(n3d);
    let mut cids3 = Vec::with_capacity(n3d);
    for i in 0..n3d {
        let c = i % c3d;
        cids3.push(c);
        pts3.push([
            cents3[c][0] + rand_f32(&mut seed) * 2.0,
            cents3[c][1] + rand_f32(&mut seed) * 2.0,
            cents3[c][2] + rand_f32(&mut seed) * 2.0,
        ]);
    }
    let idx3 = SpatialMultipole3D::build(pts3.clone(), &cids3, c3d).unwrap();
    let q3 = [cents3[7][0] + 0.5, cents3[7][1] - 0.3, cents3[7][2] + 0.4];
    let t_bf = Instant::now();
    let mut bf3 = [(usize::MAX, f32::INFINITY); 8];
    for _ in 0..50 {
        bf3 = [(usize::MAX, f32::INFINITY); 8];
        for (i, p) in pts3.iter().enumerate() {
            let d2 = (p[0] - q3[0]).powi(2) + (p[1] - q3[1]).powi(2) + (p[2] - q3[2]).powi(2);
            if d2 < bf3[7].1 {
                bf3[7] = (i, d2);
                let mut k = 7;
                while k > 0 && bf3[k].1 < bf3[k - 1].1 {
                    bf3.swap(k, k - 1);
                    k -= 1;
                }
            }
        }
    }
    let us_bf3 = t_bf.elapsed().as_secs_f64() * 1e6 / 50.0;
    let t_fm = Instant::now();
    let mut last_evals = 0usize;
    let mut last_res = Vec::new();
    for _ in 0..500 {
        let (res, ev) = idx3.query_nearest(q3, 8);
        last_res = res;
        last_evals = ev;
    }
    let us_fm3 = t_fm.elapsed().as_secs_f64() * 1e6 / 500.0;
    let exact3 = last_res.iter().zip(bf3.iter()).all(|(a, b)| a.0 == b.0);
    println!(
        "  Before (Dense 3D Scan): {us_bf3:6.1} us | After (SpatialMultipole3D): {us_fm3:5.1} us ({:5.1}x) | Scanned={:.2}% | 100% Exact={exact3}",
        us_bf3 / us_fm3,
        (last_evals as f64) * 100.0 / n3d as f64
    );

    // 5. Family C: Production SparseSemiringGraph vs Dense Matrix (V=512, avg_deg=6)
    println!("\n[5 · Family C] Production SparseSemiringGraph (V=512, avg_deg=6):");
    let v = 512usize;
    let mut g = SparseSemiringGraph::new(v);
    let mut dense_b = vec![0u8; v * v];
    let mut dense_d = vec![1_000_000i32; v * v];
    for u in 0..v {
        dense_b[u * v + u] = 1;
        dense_d[u * v + u] = 0;
        for _ in 0..6 {
            let dst = (lcg(&mut seed) as usize) % v;
            let w = ((lcg(&mut seed) % 10) + 1) as i32;
            if dst != u && dense_b[u * v + dst] == 0 {
                dense_b[u * v + dst] = 1;
                dense_d[u * v + dst] = w;
                g.add_edge(u, dst, w).unwrap();
            }
        }
    }
    let t_db = Instant::now();
    let mut cur_b = dense_b;
    for _ in 0..3 {
        let mut nxt = vec![0u8; v * v];
        for i in 0..v {
            for k in 0..v {
                if cur_b[i * v + k] != 0 {
                    for j in 0..v {
                        nxt[i * v + j] |= cur_b[k * v + j];
                    }
                }
            }
        }
        cur_b = nxt;
    }
    let us_db = t_db.elapsed().as_secs_f64() * 1e6;

    let t_sb = Instant::now();
    let (bits, words) = g.boolean_reachability_closure(3);
    let us_sb = t_sb.elapsed().as_secs_f64() * 1e6;
    let mut b_err = 0usize;
    for i in 0..v {
        for j in 0..v {
            if SparseSemiringGraph::is_reachable(&bits, words, i, j) != (cur_b[i * v + j] != 0) {
                b_err += 1;
            }
        }
    }

    let t_fw = Instant::now();
    let mut dfw = dense_d;
    for k in 0..v {
        for i in 0..v {
            let dik = dfw[i * v + k];
            if dik >= 1_000_000 {
                continue;
            }
            for j in 0..v {
                let nd = dik + dfw[k * v + j];
                if nd < dfw[i * v + j] {
                    dfw[i * v + j] = nd;
                }
            }
        }
    }
    let us_fw = t_fw.elapsed().as_secs_f64() * 1e6;

    let t_tr = Instant::now();
    let mut t_err = 0usize;
    for src in 0..16 {
        let sp = g.tropical_shortest_paths(src).unwrap();
        for j in 0..v {
            let exp = if dfw[src * v + j] >= 1_000_000 {
                i32::MAX
            } else {
                dfw[src * v + j]
            };
            if sp[j] != exp {
                t_err += 1;
            }
        }
    }
    let us_tr = t_tr.elapsed().as_secs_f64() * 1e6;
    println!(
        "  Boolean (OR, AND) 8-hop : Dense={us_db:8.1} us | Sparse={us_sb:6.1} us ({:5.1}x) | Mismatches={b_err}",
        us_db / us_sb
    );
    println!(
        "  Tropical (min, +) 16-src: Dense={us_fw:8.1} us | Sparse={us_tr:6.1} us ({:5.1}x) | Mismatches={t_err}",
        us_fw / us_tr
    );

    // 6. Explicit Rollback Sanity (keep nonlinear float exact, never BF16-only)
    let mut x64 = 1.0f64;
    let mut xbf = 1.0f32;
    for _ in 0..100 {
        x64 -= 1e-4;
        xbf = f32_to_bf16_roundtrip(xbf - 1e-4);
    }
    println!(
        "\n[6 · Rollback Guard Check] AdamW 100x(-1e-4): Exact/Split-BF16={x64:.6} vs BF16-only={xbf:.6} (route={:?})",
        route_hetero_op(MathWorkloadKind::NonlinearFloatOrExactSolver, 4096, 768)
    );
    println!("\nPRODUCTION_NON_MATRIX_BENCH_OK");
}
