use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn qi_bin() -> String {
    env!("CARGO_BIN_EXE_qi").to_owned()
}

#[test]
fn qi_spec_ai_and_module_filter_work() {
    let out = Command::new(qi_bin())
        .args(["spec", "--ai"])
        .output()
        .expect("run qi spec --ai");
    assert!(out.status.success(), "stderr: {}", String::from_utf8_lossy(&out.stderr));
    let stdout = String::from_utf8(out.stdout).expect("utf8");
    assert!(stdout.contains("AI Agent Reference Card"), "missing header: {stdout}");
    assert!(stdout.contains("qi_std.jwt"), "missing stdlib index");
    assert!(stdout.contains("fun "), "missing fun keyword guidance");

    let json_out = Command::new(qi_bin())
        .args(["spec", "--ai", "--json", "--module", "jwt"])
        .output()
        .expect("run qi spec --ai --json --module jwt");
    assert!(json_out.status.success());
    let val: Value = serde_json::from_slice(&json_out.stdout).expect("valid json");
    assert_eq!(val["language"], "Qi");
    assert_eq!(val["module_filter"], "jwt");
    assert!(val["llms_txt"].as_str().unwrap().contains("qi_std.jwt"));
}

#[test]
fn qi_check_json_emits_fixes_and_qi_fix_self_heals_file() {
    let dir = std::env::temp_dir().join(format!(
        "qi_ai_native_fix_test_{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let broken_path = dir.join("broken.qi");

    // Deliberate AI-hallucinated mistakes: `fn`, trailing `;`, missing `qi_std.hash` import, typo `sha255`.
    let broken_src = "fn main() {\n    let d = hash.sha255(\"abc\");\n    println(d);\n}\n";
    fs::write(&broken_path, broken_src).unwrap();

    // First verify `qi check --json` reports structured fixes on a parse-valid file with missing import + typo.
    let typo_path = dir.join("typo.qi");
    fs::write(
        &typo_path,
        "import qi_std.hash as hash\nfun main() {\n    println(hash.sha255(\"abc\"))\n}\n",
    )
    .unwrap();
    let check_out = Command::new(qi_bin())
        .args(["check", typo_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run qi check --json");
    assert!(!check_out.status.success());
    let check_raw = if !check_out.stdout.is_empty() {
        &check_out.stdout
    } else {
        &check_out.stderr
    };
    let check_json: Value = serde_json::from_slice(check_raw).expect("check json");
    let diags = check_json["diagnostics"].as_array().expect("diagnostics");
    assert!(!diags.is_empty());
    let fixes = diags[0]["fixes"].as_array().expect("fixes array");
    assert!(
        fixes.iter().any(|f| f["kind"] == "typo_fix" && f["replacement"] == "hash.sha256"),
        "expected typo_fix to hash.sha256, got: {fixes:?}"
    );

    // Dry-run fix leaves broken file untouched on disk.
    let dry = Command::new(qi_bin())
        .args(["fix", broken_path.to_str().unwrap(), "--dry-run", "--json"])
        .output()
        .expect("run qi fix --dry-run");
    assert!(dry.status.success(), "dry stderr: {}", String::from_utf8_lossy(&dry.stderr));
    let dry_json: Value = serde_json::from_slice(&dry.stdout).expect("dry json");
    assert_eq!(dry_json["ok"], true);
    assert_eq!(dry_json["dry_run"], true);
    assert_eq!(fs::read_to_string(&broken_path).unwrap(), broken_src);

    // Real fix rewrites file and passes `qi run`.
    let fix = Command::new(qi_bin())
        .args(["fix", broken_path.to_str().unwrap(), "--json"])
        .output()
        .expect("run qi fix");
    assert!(fix.status.success(), "fix stderr: {}", String::from_utf8_lossy(&fix.stderr));
    let fix_json: Value = serde_json::from_slice(&fix.stdout).expect("fix json");
    assert_eq!(fix_json["ok"], true);
    assert!(
        fix_json["edits_applied"].as_array().unwrap().len() >= 3,
        "expected >=3 edits, got: {fix_json}"
    );

    let run = Command::new(qi_bin())
        .args(["run", broken_path.to_str().unwrap(), "--bounded"])
        .output()
        .expect("run healed file");
    assert!(run.status.success(), "run stderr: {}", String::from_utf8_lossy(&run.stderr));
    let run_stdout = String::from_utf8_lossy(&run.stdout);
    assert!(
        run_stdout.contains("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        "expected sha256(\"abc\"), got: {run_stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn qi_mcp_stdio_jsonrpc_supports_all_six_tools_and_llms_resource() {
    let mut child = Command::new(qi_bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn qi mcp");

    let requests = vec![
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "resources/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "resources/read", "params": {"uri": "qi://llms.txt"}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list"}),
        json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "tools/call",
            "params": {
                "name": "qi_spec",
                "arguments": {"module": "hash"}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "qi_fix_and_format",
                "arguments": {"source": "fn digest(s: String) -> String {\n    return hash.sha255(s);\n}\n"}
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "tools/call",
            "params": {
                "name": "qi_run",
                "arguments": {
                    "source": "import qi_std.hash as hash\nfun digest(s: String) -> String {\n    return hash.sha256(s)\n}\n",
                    "function": "digest",
                    "args": ["abc"],
                    "profile": true
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "qi_bench",
                "arguments": {
                    "source": "import qi_std.hash as hash\nfun digest(s: String) -> String {\n    return hash.sha256(s)\n}\n",
                    "function": "digest",
                    "dataset": [["abc"], ["hello"]],
                    "iterations": 3
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 9,
            "method": "tools/call",
            "params": {
                "name": "qi_shadow_diff",
                "arguments": {
                    "baseline_source": "fun allow(amount: Int) -> Bool { return amount <= 100 }",
                    "candidate_source": "fun allow(amount: Int) -> Bool { return amount <= 50 }",
                    "function": "allow",
                    "inputs": [[20], [80]]
                }
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "tools/call",
            "params": {
                "name": "qi_audit",
                "arguments": {
                    "source": "fun check_tier(amount: Int) -> String {\n    if amount < 0 { return \"REJECT\" }\n    if amount > 1000 { return \"REVIEW\" }\n    return \"ALLOW\"\n}\n",
                    "function": "check_tier",
                    "dataset": [
                        {"id": "ok-1", "args": [50], "expected": "ALLOW"},
                        {"id": "ok-2", "args": [-5], "expected": "REJECT"}
                    ],
                    "fuzz_iters": 20
                }
            }
        }),
    ];

    {
        let stdin = child.stdin.as_mut().expect("stdin");
        for req in &requests {
            writeln!(stdin, "{}", req).unwrap();
        }
    }

    let output = child.wait_with_output().expect("wait qi mcp");
    assert!(
        output.status.success(),
        "qi mcp exited non-zero; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).expect("utf8 stdout");
    let responses: Vec<Value> = stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid jsonrpc line"))
        .collect();
    assert_eq!(responses.len(), 10, "expected 10 responses (1 notification skipped), got: {stdout}");

    assert_eq!(responses[0]["id"], 1);
    assert_eq!(responses[0]["result"]["serverInfo"]["name"], "qi-mcp");
    assert_eq!(responses[1]["id"], 2);
    assert_eq!(responses[1]["result"]["resources"][0]["uri"], "qi://llms.txt");
    assert_eq!(responses[2]["id"], 3);
    assert!(responses[2]["result"]["contents"][0]["text"].as_str().unwrap().contains("AI Agent Reference Card"));
    assert_eq!(responses[3]["id"], 4);
    assert_eq!(responses[3]["result"]["tools"].as_array().unwrap().len(), 7);

    // id 5: qi_spec
    let spec_sc = &responses[4]["result"]["structuredContent"];
    assert_eq!(spec_sc["ok"], true);
    assert!(spec_sc["spec"].as_str().unwrap().contains("qi_std.hash"));

    // id 6: qi_fix_and_format
    let fix_sc = &responses[5]["result"]["structuredContent"];
    assert_eq!(fix_sc["ok"], true, "fix failed: {fix_sc}");
    assert!(fix_sc["fixed_source"].as_str().unwrap().contains("hash.sha256(s)"));

    // id 7: qi_run with profile
    let run_sc = &responses[6]["result"]["structuredContent"];
    assert_eq!(run_sc["ok"], true, "run failed: {run_sc}");
    assert_eq!(
        run_sc["value"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert!(run_sc["profile"].as_array().unwrap().len() >= 1);

    // id 8: qi_bench
    let bench_sc = &responses[7]["result"]["structuredContent"];
    assert_eq!(bench_sc["ok"], true, "bench failed: {bench_sc}");
    assert_eq!(bench_sc["cases"].as_array().unwrap().len(), 2);

    // id 9: qi_shadow_diff
    let diff_sc = &responses[8]["result"]["structuredContent"];
    assert_eq!(diff_sc["ok"], true, "diff failed: {diff_sc}");
    assert_eq!(diff_sc["matched"], 1);
    assert_eq!(diff_sc["diverged"], 1);

    // id 10: qi_audit
    let audit_sc = &responses[9]["result"]["structuredContent"];
    assert_eq!(audit_sc["ok"], true, "audit failed: {audit_sc}");
    assert_eq!(audit_sc["replay"]["matched"], 2);
    assert_eq!(audit_sc["fuzz"]["passed"], 20);
}
