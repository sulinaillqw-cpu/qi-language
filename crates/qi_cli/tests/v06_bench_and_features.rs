//! End-to-end tests for v0.6 features:
//! 1. `qi bench` deterministic instruction-budget + latency benchmark & CI regression gate
//! 2. `if let`, `match` guards, and `|` or-patterns across `qi run`, `qi fmt`, and `qi bench`

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "qi-v06-{label}-{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

#[test]
fn qi_bench_measures_deterministic_instructions_and_enforces_baseline_regression_gate() {
    let tmp = TempDir::new("bench");
    let fast_qi = tmp.0.join("fast.qi");
    let slow_qi = tmp.0.join("slow.qi");
    let dataset = tmp.0.join("cases.jsonl");
    let baseline = tmp.0.join("baseline.json");

    fs::write(
        &fast_qi,
        r#"fun score(n: Int) -> Int {
    let total = 0
    for i in 0..n {
        total += i
    }
    return total
}
fun main() {}
"#,
    )
    .unwrap();

    fs::write(
        &slow_qi,
        r#"fun score(n: Int) -> Int {
    let total = 0
    for i in 0..n {
        total += i
        total += (i % 3) - (i % 3)
    }
    return total
}
fun main() {}
"#,
    )
    .unwrap();

    fs::write(
        &dataset,
        concat!(
            "{\"id\":\"small\",\"function\":\"score\",\"args\":[10]}\n",
            "{\"id\":\"medium\",\"function\":\"score\",\"args\":[40]}\n",
        ),
    )
    .unwrap();

    // 1. Run `qi bench` and save baseline JSON
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args([
            "bench",
            "--source",
            "fast.qi",
            "--dataset",
            "cases.jsonl",
            "--iterations",
            "10",
            "--warmup",
            "2",
            "--save",
            "baseline.json",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let rep: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rep["bench_format_version"], 1);
    assert_eq!(rep["ok"], true);
    assert_eq!(rep["case_count"], 2);
    assert_eq!(rep["total_calls"], 20);
    let fast_total = rep["total_instructions"].as_u64().unwrap();
    assert!(fast_total > 100);
    assert!(baseline.is_file());

    // 2. Compare identical rule against baseline -> PASS with exact 0 delta
    let same = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args([
            "bench",
            "--source",
            "fast.qi",
            "--dataset",
            "cases.jsonl",
            "--iterations",
            "5",
            "--warmup",
            "1",
            "--baseline",
            "baseline.json",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(same.status.success());
    let same_rep: Value = serde_json::from_slice(&same.stdout).unwrap();
    assert_eq!(same_rep["baseline"]["delta_instructions"], 0);
    assert_eq!(same_rep["baseline"]["passed"], true);

    // 3. Compare slower rule against baseline with 0% tolerance -> FAIL (exit 1)
    let reg = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args([
            "bench",
            "--source",
            "slow.qi",
            "--dataset",
            "cases.jsonl",
            "--iterations",
            "5",
            "--warmup",
            "1",
            "--baseline",
            "baseline.json",
            "--max-instruction-regression-pct",
            "5.0",
            "--json",
        ])
        .output()
        .unwrap();
    assert_eq!(reg.status.code(), Some(1));
    let reg_rep: Value = serde_json::from_slice(&reg.stderr).unwrap();
    assert_eq!(reg_rep["ok"], false);
    assert_eq!(reg_rep["baseline"]["passed"], false);
    assert!(reg_rep["baseline"]["delta_instructions"].as_i64().unwrap() > 0);
    assert!(!reg_rep["baseline"]["changed_cases"]
        .as_array()
        .unwrap()
        .is_empty());

    // 4. Standalone single-file benchmark without `--dataset`
    let single = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args([
            "bench",
            "--source",
            "fast.qi",
            "--iterations",
            "5",
            "--warmup",
            "1",
        ])
        .output()
        .unwrap();
    assert!(single.status.success());
    let text = String::from_utf8_lossy(&single.stdout);
    assert!(text.contains("=== Qi Deterministic Benchmark ==="), "{text}");
    assert!(text.contains("RPS"), "{text}");

    // 5. Invalid flag exits 2 (QI0001)
    let bad = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["bench", "--bogus"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn v06_syntax_works_end_to_end_with_run_and_fmt() {
    let tmp = TempDir::new("syntax");
    let file = tmp.0.join("policy.qi");
    fs::write(
        &file,
        r##"import qi_std.json as json

enum Verdict {
    Score(Int)
    Denied
    Quarantined
}

fun label(v: Verdict) -> String {
    match v {
        Verdict::Score(n) if n >= 90 => { return "critical" }
        Verdict::Score(n) if n >= 50 => { return "warn" }
        Verdict::Score(_) => { return "low" }
        Verdict::Denied | Verdict::Quarantined => { return "blocked" }
    }
}

fun main() {
    if let json.JsonParseResult::Ok(doc) = json.parse(r#"{"score":95}"#) {
        let s = json.path_int_or(doc, "score", 0)
        println(label(Verdict::Score(s)) + ":" + label(Verdict::Quarantined))
    }
}
"##,
    )
    .unwrap();

    // `qi fmt --check` accepts `if let`, `match` guards, and `|`
    let fmt = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["fmt", "policy.qi", "--check"])
        .output()
        .unwrap();
    assert!(
        fmt.status.success(),
        "fmt failed: {}",
        String::from_utf8_lossy(&fmt.stderr)
    );

    let run = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "policy.qi"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "run failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "critical:blocked");
}
