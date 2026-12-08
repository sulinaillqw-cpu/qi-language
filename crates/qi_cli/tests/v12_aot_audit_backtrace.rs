use std::fs;
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "qi_v12_{label}_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn native_aot_build_run_c_header_tamper_rejection_and_limits() {
    let dir = temp_dir("aot");
    let src = dir.join("math_kernel.qi");
    let aot_path = dir.join("math_kernel.qiaot");
    let hdr_path = dir.join("math_kernel.h");

    fs::write(
        &src,
        r#"
fun fib(n: Int) -> Int {
    if n < 2 {
        return n
    }
    return fib(n - 1) + fib(n - 2)
}

fun scale_add(x: Float, y: Float, negate: Bool) -> Float {
    let s = x * 2.0 + y
    if negate {
        return -s
    }
    return s
}

fun main() {}
"#,
    )
    .unwrap();

    // 1. Build native .qiaot + C99 header
    let build = Command::new(qi_bin())
        .args([
            "build",
            "--native",
            src.to_str().unwrap(),
            "--out",
            aot_path.to_str().unwrap(),
            "--c-header",
            hdr_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "qi build --native failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let build_json: Value = serde_json::from_slice(&build.stdout).unwrap();
    assert_eq!(build_json["ok"], true);
    assert!(build_json["code_bytes"].as_u64().unwrap() > 0);
    let header_text = fs::read_to_string(&hdr_path).unwrap();
    assert!(header_text.contains("QI_AOT_OFFSET_FIB"));
    assert!(header_text.contains("QI_AOT_OFFSET_SCALE_ADD"));
    assert!(header_text.contains("QiAotContext"));

    // 2. Run native fib(20) = 6765 with zero JIT compile latency
    let run_fib = Command::new(qi_bin())
        .args([
            "run-native",
            aot_path.to_str().unwrap(),
            "--function",
            "fib",
            "--arg",
            "20",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        run_fib.status.success(),
        "qi run-native fib failed: {}",
        String::from_utf8_lossy(&run_fib.stderr)
    );
    let fib_json: Value = serde_json::from_slice(&run_fib.stdout).unwrap();
    assert_eq!(fib_json["ok"], true);
    assert_eq!(fib_json["value"], 6765);
    assert!(fib_json["instructions"].as_u64().unwrap() > 10_000);

    // 3. Run multi-type scalar float + bool function
    let run_flt = Command::new(qi_bin())
        .args([
            "run-native",
            aot_path.to_str().unwrap(),
            "--function",
            "scale_add",
            "--arg",
            "3.5",
            "--arg",
            "1.5",
            "--arg",
            "true",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(run_flt.status.success());
    let flt_json: Value = serde_json::from_slice(&run_flt.stdout).unwrap();
    assert_eq!(flt_json["value"], -8.5);

    // 4. Enforce cooperative instruction limit inside native AOT execution
    let run_lim = Command::new(qi_bin())
        .args([
            "run-native",
            aot_path.to_str().unwrap(),
            "--function",
            "fib",
            "--arg",
            "25",
            "--max-instructions",
            "50",
        ])
        .output()
        .unwrap();
    assert!(!run_lim.status.success());
    let stderr = String::from_utf8_lossy(&run_lim.stderr);
    assert!(stderr.contains("LYI5021"), "expected LYI5021, got: {stderr}");

    // 5. Tampered .qiaot must be rejected by SHA-256 verification before mapping memory
    let mut raw = fs::read(&aot_path).unwrap();
    let mid = raw.len() / 2;
    raw[mid] ^= 0xFF;
    let bad_path = dir.join("tampered.qiaot");
    fs::write(&bad_path, &raw).unwrap();
    let run_bad = Command::new(qi_bin())
        .args(["run-native", bad_path.to_str().unwrap(), "--function", "fib", "--arg", "5"])
        .output()
        .unwrap();
    assert!(!run_bad.status.success());
    assert!(String::from_utf8_lossy(&run_bad.stderr).contains("SHA-256"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn qi_audit_verifies_new_ai_guardrail_packs_end_to_end() {
    let root = repo_root();
    for (pack, dataset, expected_cases) in [
        (
            "policies/packs/prompt_injection.qi",
            "policies/packs/golden_prompt_injection.jsonl",
            7,
        ),
        (
            "policies/packs/pii_redaction.qi",
            "policies/packs/golden_pii_redaction.jsonl",
            6,
        ),
    ] {
        let out = Command::new(qi_bin())
            .current_dir(&root)
            .args([
                "audit",
                pack,
                "--dataset",
                dataset,
                "--fuzz-iters",
                "30",
                "--json",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "qi audit failed on {pack}: stdout={} stderr={}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        let parsed: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(parsed["ok"], true);
        assert_eq!(parsed["static_check"]["ok"], true);
        assert_eq!(parsed["replay"]["matched"], expected_cases);
        assert_eq!(parsed["replay"]["changed"], 0);
        assert_eq!(parsed["replay"]["errors"], 0);
        assert_eq!(parsed["fuzz"]["passed"], 30);
        assert_eq!(parsed["fuzz"]["runtime_errors"], 0);
    }
}

#[test]
fn cli_renders_multi_frame_runtime_backtrace_on_nested_failure() {
    let dir = temp_dir("backtrace");
    let src = dir.join("nested_fail.qi");
    fs::write(
        &src,
        r#"
struct Req {
    tag: String
    x: Int
}
fun boom(r: Req) -> Int {
    if string_is_empty(r.tag) {
        return 0
    }
    return 10 / r.x
}
fun middle(r: Req) -> Int {
    return boom(r)
}
fun main() {
    let _ = middle(Req(tag: "trace", x: 0))
}
"#,
    )
    .unwrap();

    let out = Command::new(qi_bin())
        .args(["run", src.to_str().unwrap(), "--bounded"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("LYI5017"), "expected LYI5017, got: {stderr}");
    assert!(
        stderr.contains("stack backtrace:"),
        "expected structured stack backtrace in stderr, got: {stderr}"
    );
    assert!(stderr.contains("boom"), "missing boom frame: {stderr}");
    assert!(stderr.contains("middle"), "missing middle frame: {stderr}");
    assert!(stderr.contains("main"), "missing main frame: {stderr}");
    let _ = fs::remove_dir_all(&dir);
}
