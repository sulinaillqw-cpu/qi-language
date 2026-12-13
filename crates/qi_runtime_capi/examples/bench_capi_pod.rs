//! Reproducible C ABI POD & Multi-Tenant Registry POD benchmark.
//!
//! Run:
//!   cargo run --release -p qi_runtime_capi --example bench_capi_pod --offline

use std::thread;
use std::time::Instant;

use qi_runtime_capi::{
    qi_runtime_bind_function, qi_runtime_buffer_free, qi_runtime_compile,
    qi_runtime_function_free, qi_runtime_invoke_pod, qi_runtime_live_handle_count,
    qi_runtime_program_free, qi_runtime_registry_create, qi_runtime_registry_deploy,
    qi_runtime_registry_free, qi_runtime_registry_invoke_pod,
};

fn main() {
    let nt = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    println!("=== Qi v1.6.1 Reproducible C ABI POD Benchmark ({nt} logical CPUs) ===");

    let src = r#"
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
    return Anchor80(
        id: a.id + 1,
        x: a.x + nvx * u.dt,
        y: a.y + nvy * u.dt,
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
    let compile_req = serde_json::json!({
        "name": "pod80.qi",
        "source": src,
        "include_std": "none"
    })
    .to_string();
    let mut prog_h: i64 = 0;
    let mut fn_h: i64 = 0;
    let fn_name = b"step_particle";
    unsafe {
        let cbuf = qi_runtime_compile(compile_req.as_ptr(), compile_req.len(), &mut prog_h);
        qi_runtime_buffer_free(cbuf);
        assert!(prog_h > 0, "compile failed");

        let bbuf = qi_runtime_bind_function(
            prog_h,
            fn_name.as_ptr(),
            fn_name.len(),
            std::ptr::null(),
            0,
            &mut fn_h,
        );
        qi_runtime_buffer_free(bbuf);
        assert!(fn_h > 0, "bind failed");
    }

    let mut pod_in = [0u8; 112];
    pod_in[0..8].copy_from_slice(&1i64.to_le_bytes());
    pod_in[8..16].copy_from_slice(&1.0f64.to_le_bytes());
    pod_in[56..64].copy_from_slice(&2.5f64.to_le_bytes());
    pod_in[64..72].copy_from_slice(&100.0f64.to_le_bytes());
    pod_in[80..88].copy_from_slice(&0.01f64.to_le_bytes());
    pod_in[88..96].copy_from_slice(&0.5f64.to_le_bytes());
    pod_in[104..112].copy_from_slice(&0.99f64.to_le_bytes());

    let mut out = [0u8; 80];
    let mut written = 0usize;
    unsafe {
        let rc = qi_runtime_invoke_pod(
            fn_h,
            pod_in.as_ptr(),
            pod_in.len(),
            out.as_mut_ptr(),
            out.len(),
            &mut written,
            100_000,
            0,
            0,
        );
        assert_eq!(rc, 0);
        assert_eq!(written, 80);
    }

    // 1T invoke_pod
    let n1 = 500_000u64;
    let t0 = Instant::now();
    for _ in 0..n1 {
        let rc = unsafe {
            qi_runtime_invoke_pod(
                fn_h,
                pod_in.as_ptr(),
                pod_in.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut written,
                100_000,
                0,
                0,
            )
        };
        assert_eq!(rc, 0);
    }
    let dt1 = t0.elapsed().as_secs_f64();
    let rps1 = (n1 as f64) / dt1;
    let ns1 = (dt1 * 1e9) / (n1 as f64);

    // MT invoke_pod
    let nm = 300_000u64;
    let t0 = Instant::now();
    let mut hs = Vec::with_capacity(nt);
    for _ in 0..nt {
        hs.push(thread::spawn(move || {
            let mut o = [0u8; 80];
            let mut w = 0usize;
            for _ in 0..nm {
                let rc = unsafe {
                    qi_runtime_invoke_pod(
                        fn_h,
                        pod_in.as_ptr(),
                        pod_in.len(),
                        o.as_mut_ptr(),
                        o.len(),
                        &mut w,
                        100_000,
                        0,
                        0,
                    )
                };
                assert_eq!(rc, 0);
            }
        }));
    }
    for h in hs {
        h.join().unwrap();
    }
    let dtm = t0.elapsed().as_secs_f64();
    let rpsm = ((nt as u64 * nm) as f64) / dtm;
    println!(
        "[C ABI qi_runtime_invoke_pod 80B+32B->80B]          1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        ns1,
        rps1 / 1e6,
        rpsm / 1e6,
        rpsm / rps1,
    );

    // Multi-tenant registry POD
    let reg_h = qi_runtime_registry_create();
    assert!(reg_h > 0);
    let deploy_req = serde_json::json!({
        "tenant_id": "t0",
        "version": "v1",
        "mode": "sources",
        "source": src,
        "include_std": "none"
    })
    .to_string();
    let tenant = b"t0";
    unsafe {
        let dbuf = qi_runtime_registry_deploy(reg_h, deploy_req.as_ptr(), deploy_req.len());
        qi_runtime_buffer_free(dbuf);

        let rc = qi_runtime_registry_invoke_pod(
            reg_h,
            tenant.as_ptr(),
            tenant.len(),
            fn_name.as_ptr(),
            fn_name.len(),
            pod_in.as_ptr(),
            pod_in.len(),
            out.as_mut_ptr(),
            out.len(),
            &mut written,
            100_000,
            0,
            0,
        );
        assert_eq!(rc, 0);
    }

    let t0 = Instant::now();
    for _ in 0..n1 {
        let rc = unsafe {
            qi_runtime_registry_invoke_pod(
                reg_h,
                tenant.as_ptr(),
                tenant.len(),
                fn_name.as_ptr(),
                fn_name.len(),
                pod_in.as_ptr(),
                pod_in.len(),
                out.as_mut_ptr(),
                out.len(),
                &mut written,
                100_000,
                0,
                0,
            )
        };
        assert_eq!(rc, 0);
    }
    let dt1 = t0.elapsed().as_secs_f64();
    let rrps1 = (n1 as f64) / dt1;
    let rns1 = (dt1 * 1e9) / (n1 as f64);

    let t0 = Instant::now();
    let mut hs = Vec::with_capacity(nt);
    for _ in 0..nt {
        hs.push(thread::spawn(move || {
            let mut o = [0u8; 80];
            let mut w = 0usize;
            for _ in 0..nm {
                let rc = unsafe {
                    qi_runtime_registry_invoke_pod(
                        reg_h,
                        tenant.as_ptr(),
                        tenant.len(),
                        fn_name.as_ptr(),
                        fn_name.len(),
                        pod_in.as_ptr(),
                        pod_in.len(),
                        o.as_mut_ptr(),
                        o.len(),
                        &mut w,
                        100_000,
                        0,
                        0,
                    )
                };
                assert_eq!(rc, 0);
            }
        }));
    }
    for h in hs {
        h.join().unwrap();
    }
    let dtm = t0.elapsed().as_secs_f64();
    let rrpsm = ((nt as u64 * nm) as f64) / dtm;
    println!(
        "[C ABI qi_runtime_registry_invoke_pod (RCU)]        1T: {:.0} ns ({:.2}M RPS) | {nt}T: {:.2}M RPS ({:.2}x)",
        rns1,
        rrps1 / 1e6,
        rrpsm / 1e6,
        rrpsm / rrps1,
    );

    assert_eq!(qi_runtime_registry_free(reg_h), 0);
    assert_eq!(qi_runtime_function_free(fn_h), 0);
    assert_eq!(qi_runtime_program_free(prog_h), 0);
    assert_eq!(qi_runtime_live_handle_count(), 0);
    println!("CAPI_POD_BENCH_OK live_handles=0");
}
