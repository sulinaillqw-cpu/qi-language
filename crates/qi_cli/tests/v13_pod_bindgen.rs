use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("qi_v13_{tag}_{}_{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

#[test]
fn qi_bindgen_emits_verified_c99_rust_and_jin_bindings_and_rustc_compiles_rust_output() {
    let dir = temp_dir("bindgen_ok");
    let src_path = dir.join("particle_policy.qi");
    let out_dir = dir.join("gen");

    let src = r#"@repr(c, size = 80)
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
    return ParticleAnchor(x: anchor.x + anchor.vx, y: anchor.y + anchor.vy, z: anchor.z + anchor.vz, flags: anchor.flags | 2, ..anchor)
}

fun describe_label(anchor: ParticleAnchor) -> String {
    return "p-" + int_to_string(anchor.id)
}

fun main() {
}
"#;
    fs::write(&src_path, src).unwrap();

    // 1. `qi check` & `qi fmt --check` pass cleanly on `@repr(c, size = 80)`
    let check_out = Command::new(qi_bin())
        .args(["check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        check_out.status.success(),
        "qi check failed: {}",
        String::from_utf8_lossy(&check_out.stderr)
    );

    let fmt_out = Command::new(qi_bin())
        .args(["fmt", "--check", src_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        fmt_out.status.success(),
        "qi fmt --check failed: stdout={} stderr={}",
        String::from_utf8_lossy(&fmt_out.stdout),
        String::from_utf8_lossy(&fmt_out.stderr)
    );
    assert!(fs::read_to_string(&src_path).unwrap().contains("@repr(c, size = 80)"));

    // 2. `qi bindgen --lang all --out-dir ... --prefix sim --json`
    let bg_out = Command::new(qi_bin())
        .args([
            "bindgen",
            src_path.to_str().unwrap(),
            "--lang",
            "all",
            "--out-dir",
            out_dir.to_str().unwrap(),
            "--prefix",
            "sim",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        bg_out.status.success(),
        "qi bindgen failed: {}",
        String::from_utf8_lossy(&bg_out.stderr)
    );

    let report: Value = serde_json::from_slice(&bg_out.stdout).expect("valid bindgen JSON");
    assert_eq!(report["ok"], true);
    assert_eq!(report["abi"], "QI_JIN_POD_ABI_V1");
    assert_eq!(report["structs"].as_array().unwrap().len(), 2);
    assert_eq!(report["structs"][0]["name"], "ParticleAnchor");
    assert_eq!(report["structs"][0]["size"], 80);
    assert_eq!(report["structs"][1]["name"], "HostTelemetry");
    assert_eq!(report["structs"][1]["size"], 32);
    assert_eq!(report["functions"].as_array().unwrap().len(), 1);
    assert_eq!(report["functions"][0]["name"], "step_policy");
    assert_eq!(report["functions"][0]["in_bytes"], 112);
    assert_eq!(report["functions"][0]["out_bytes"], 80);
    assert_eq!(report["skipped_functions"].as_array().unwrap().len(), 1);
    assert_eq!(report["skipped_functions"][0]["name"], "describe_label");

    // 3. Verify generated C99 header assertions & zero-JSON POD wrapper
    let c_header = fs::read_to_string(out_dir.join("sim_qi_pod.h")).unwrap();
    assert!(c_header.contains("QI_POD_STATIC_ASSERT(sizeof(ParticleAnchor) == 80"));
    assert!(c_header.contains("QI_POD_STATIC_ASSERT(sizeof(HostTelemetry) == 32"));
    assert!(c_header.contains("QI_POD_STATIC_ASSERT(offsetof(HostTelemetry, healthy) == 24"));
    assert!(c_header.contains("QI_POD_STATIC_ASSERT(sizeof(sim_step_policy_Args) == 112"));
    assert!(c_header.contains("qi_runtime_invoke_pod("));
    assert!(c_header.contains("qi_runtime_registry_invoke_pod("));

    // 4. Verify generated Jin bridge constants & ABI contract
    let jin_bridge = fs::read_to_string(out_dir.join("sim_qi_bridge.lyi")).unwrap();
    assert!(jin_bridge.contains("pub const PARTICLEANCHOR_BYTES: Int = 80"));
    assert!(jin_bridge.contains("pub const HOSTTELEMETRY_HEALTHY_OFFSET: Int = 24"));
    assert!(jin_bridge.contains("pub const STEP_POLICY_IN_BYTES: Int = 112"));
    assert!(jin_bridge.contains("pub const STEP_POLICY_OUT_BYTES: Int = 80"));
    assert!(jin_bridge.contains("JinKernelExecV1"));

    // 5. Actually compile generated Rust module with `rustc --crate-type lib`!
    //    This proves compile-time `size_of`, `align_of`, `offset_of!`, and `#![forbid(unsafe_code)]`!
    let rs_path = out_dir.join("sim_qi_pod.rs");
    let rlib_path = out_dir.join("libsim_qi_pod.rlib");
    let rustc_out = Command::new("rustc")
        .args([
            "--edition",
            "2021",
            "--crate-type",
            "lib",
            "-D",
            "warnings",
            "-o",
            rlib_path.to_str().unwrap(),
            rs_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        rustc_out.status.success(),
        "generated Rust POD bindings failed rustc compile:\n{}",
        String::from_utf8_lossy(&rustc_out.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn qi_bindgen_rejects_mismatched_repr_c_size_at_compile_time() {
    let dir = temp_dir("bindgen_bad");
    let src_path = dir.join("bad_size.qi");
    fs::write(
        &src_path,
        r#"@repr(c, size = 72)
struct WrongAnchor {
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

fun main() {}
"#,
    )
    .unwrap();

    let out = Command::new(qi_bin())
        .args(["bindgen", src_path.to_str().unwrap(), "--lang", "c"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("QI4602"),
        "expected QI4602 size mismatch diagnostic, got: {stderr}"
    );

    let _ = fs::remove_dir_all(&dir);
}
