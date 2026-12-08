use std::fs;
use std::process::Command;

use serde_json::Value;

fn qi_bin() -> String {
    env!("CARGO_BIN_EXE_qi").to_owned()
}

#[test]
fn qi_test_coverage_reports_line_and_branch_coverage() {
    let root = std::env::temp_dir().join(format!("qi_v10_coverage_{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();

    fs::write(root.join("qi.toml"), "[project]\nname = \"cov_demo\"\n").unwrap();
    fs::write(
        root.join("src/main.qi"),
        r#"fun classify(n: Int) -> String {
    if n > 10 {
        return "high"
    }
    if n < 0 {
        return "neg"
    }
    return "mid"
}

fun main() {
    println(classify(5))
}
"#,
    )
    .unwrap();
    // Only hits n=5 and n=20, deliberately leaving `n < 0` branch uncovered!
    fs::write(
        root.join("tests/basic.qi"),
        r#"fun main() {
    assert(classify(20) == "high")
    assert(classify(5) == "mid")
}
"#,
    )
    .unwrap();

    let out = Command::new(qi_bin())
        .current_dir(&root)
        .args(["test", "--coverage", "--json"])
        .output()
        .expect("run qi test --coverage --json");
    assert!(
        out.status.success(),
        "coverage failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(val["ok"], true);
    let cov = &val["coverage"];
    let total_lines = cov["total_lines"].as_u64().unwrap();
    let covered_lines = cov["covered_lines"].as_u64().unwrap();
    let total_branches = cov["total_branches"].as_u64().unwrap();
    let covered_branches = cov["covered_branches"].as_u64().unwrap();
    assert!(total_lines >= 5, "cov: {cov}");
    assert!(covered_lines > 0 && covered_lines < total_lines, "expected partial line cov: {cov}");
    assert!(total_branches >= 4, "expected >=4 branch arms: {cov}");
    assert!(
        covered_branches >= 3 && covered_branches < total_branches,
        "expected 3/4 branch outcomes covered: {cov}"
    );

    // Human-readable table also succeeds
    let table_out = Command::new(qi_bin())
        .current_dir(&root)
        .args(["test", "--coverage"])
        .output()
        .expect("run qi test --coverage");
    assert!(table_out.status.success());
    let text = String::from_utf8_lossy(&table_out.stdout);
    assert!(text.contains("Qi Deterministic Coverage Report"), "got: {text}");
    assert!(text.contains("src/main.qi"), "got: {text}");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn qi_fuzz_passes_safe_policy_and_catches_faulty_policy() {
    let dir = std::env::temp_dir().join(format!("qi_v10_fuzz_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();

    // 1. Safe guardrail rule: handles all adversarial strings & boundary ints cleanly.
    let safe_path = dir.join("safe.qi");
    fs::write(
        &safe_path,
        r#"import qi_std.net as net
struct Req {
    url: String
    amount: Int
}
pub fun check_req(req: Req) -> Bool {
    if req.amount < 0 || req.amount > 10000 {
        return false
    }
    if net.is_blocked_egress_host(req.url) {
        return false
    }
    return true
}
"#,
    )
    .unwrap();
    let corpus_path = dir.join("safe_corpus.jsonl");
    let safe_out = Command::new(qi_bin())
        .args([
            "fuzz",
            safe_path.to_str().unwrap(),
            "--function",
            "check_req",
            "--iterations",
            "60",
            "--seed",
            "42",
            "--save-corpus",
            corpus_path.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("run qi fuzz safe");
    assert!(
        safe_out.status.success(),
        "safe fuzz failed: {}",
        String::from_utf8_lossy(&safe_out.stderr)
    );
    let safe_json: Value = serde_json::from_slice(&safe_out.stdout).expect("safe fuzz json");
    assert_eq!(safe_json["ok"], true);
    assert_eq!(safe_json["passed"], 60);
    assert_eq!(safe_json["runtime_errors"], 0);
    assert!(safe_json["hotspot"]["instructions"].as_u64().unwrap() > 0);
    assert!(corpus_path.is_file());

    // 2. Buggy rule (unchecked division by zero): fuzzer MUST catch it!
    let buggy_path = dir.join("buggy.qi");
    fs::write(
        &buggy_path,
        "pub fun bad_div(x: Int) -> Int {\n    return 100 / x\n}\n",
    )
    .unwrap();
    let buggy_out = Command::new(qi_bin())
        .args([
            "fuzz",
            buggy_path.to_str().unwrap(),
            "--function",
            "bad_div",
            "--iterations",
            "40",
            "--seed",
            "7",
            "--json",
        ])
        .output()
        .expect("run qi fuzz buggy");
    assert!(!buggy_out.status.success(), "fuzzer should fail on division by zero");
    let raw = if !buggy_out.stderr.is_empty() {
        &buggy_out.stderr
    } else {
        &buggy_out.stdout
    };
    let buggy_json: Value = serde_json::from_slice(raw).expect("buggy fuzz json");
    assert_eq!(buggy_json["ok"], false);
    assert!(buggy_json["runtime_errors"].as_u64().unwrap() >= 1);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn qi_run_trace_emits_deterministic_call_tree_and_otlp_spans() {
    let dir = std::env::temp_dir().join(format!("qi_v10_trace_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("trace_demo.qi");
    fs::write(
        &path,
        r#"fun leaf(x: Int) -> Int {
    return x * 2
}
fun mid(x: Int) -> Int {
    return leaf(x) + 1
}
fun main() {
    println(mid(20))
}
"#,
    )
    .unwrap();

    let out = Command::new(qi_bin())
        .args(["run", path.to_str().unwrap(), "--trace", "--json"])
        .output()
        .expect("run qi run --trace --json");
    assert!(
        out.status.success(),
        "trace failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let val: Value = serde_json::from_slice(&out.stdout).expect("valid trace json");
    assert_eq!(val["trace_format_version"], 1);
    assert_eq!(val["outcome"], "ok");
    assert_eq!(val["stdout"].as_str().unwrap().trim(), "41");
    assert_eq!(val["trace_id"].as_str().unwrap().len(), 32);
    let spans = val["resourceSpans"][0]["scopeSpans"][0]["spans"]
        .as_array()
        .expect("otlp spans");
    assert!(spans.len() >= 3, "expected main -> mid -> leaf spans: {spans:?}");
    assert!(spans.iter().any(|s| s["name"] == "leaf"));
    assert!(spans.iter().any(|s| s["name"] == "mid"));

    // Human-readable trace output
    let txt_out = Command::new(qi_bin())
        .args(["run", path.to_str().unwrap(), "--trace"])
        .output()
        .expect("run qi run --trace");
    assert!(txt_out.status.success());
    let txt = String::from_utf8_lossy(&txt_out.stdout);
    assert!(txt.contains("Qi Decision Trace"), "got: {txt}");
    assert!(txt.contains("leaf"), "got: {txt}");

    let _ = fs::remove_dir_all(&dir);
}
