use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        loop {
            let root = parent.join(format!(
                "qi-replay-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self { root },
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("create fixture: {err}"),
            }
        }
    }

    fn write(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn qi(&self, args: &[&str]) -> Output {
        qi(&self.root, args)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn qi(cwd: &Path, args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_qi");
    Command::new(bin)
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("run qi binary")
}

fn decimal_pricing_source(vip_discount_bps: i64) -> String {
    format!(
        r#"import qi_std.decimal as dec

struct QuoteReq {{
    amount_cents: Int
    tier: String
    spins: Int
}}

struct QuoteDecision {{
    approved: Bool
    discount_bps: Int
    final_cents: Int
}}

fun quote(req: QuoteReq) -> QuoteDecision {{
    if req.spins > 0 {{
        let i = 0
        while i < req.spins {{
            i = i + 1
        }}
    }}
    let bps = 0
    if req.tier == "vip" {{
        bps = {vip_discount_bps}
    }} else if req.tier == "std" {{
        bps = 200
    }}
    let gross = dec.Decimal(mantissa: req.amount_cents, scale: 2)
    let rate = dec.Decimal(mantissa: 10000 - bps, scale: 4)
    match dec.mul(gross, rate, 2, dec.RoundingMode::HalfUp) {{
        dec.DecimalResult::Ok(net) => {{
            return QuoteDecision(approved: true, discount_bps: bps, final_cents: net.mantissa)
        }}
        dec.DecimalResult::Err(_) => {{
            return QuoteDecision(approved: false, discount_bps: 0, final_cents: 0)
        }}
    }}
}}

fun main() {{}}
"#
    )
}

fn standalone_artifact_source() -> &'static str {
    r#"struct GateReq {
    risk_score: Int
    change_window_open: Bool
}

struct GateDecision {
    allow: Bool
    reason: String
}

fun evaluate(req: GateReq) -> GateDecision {
    if !req.change_window_open {
        return GateDecision(allow: false, reason: "change_window_closed")
    }
    if req.risk_score >= 80 {
        return GateDecision(allow: false, reason: "risk_too_high")
    }
    return GateDecision(allow: true, reason: "ok")
}

fun main() {}
"#
}

#[test]
fn replay_records_verifies_detects_regression_and_replays_artifact() {
    let fixture = Fixture::new();
    fixture.write("qi.toml", "[project]\nname = \"crm_replay\"\n");
    fixture.write("src/main.qi", &decimal_pricing_source(1000));
    fixture.write(
        "raw_quotes.jsonl",
        concat!(
            r#"{"id":"q-vip","function":"quote","args":[{"amount_cents":10000,"tier":"vip","spins":0}]}"#,
            "\n",
            r#"{"id":"q-std","function":"quote","args":[{"amount_cents":25005,"tier":"std","spins":0}]}"#,
            "\n",
            r#"{"id":"q-runaway","function":"quote","args":[{"amount_cents":100,"tier":"std","spins":100000}]}"#,
            "\n"
        ),
    );

    // 1. Record golden baseline with tight instruction budget so runaway hits limit_exceeded.
    let rec = fixture.qi(&[
        "replay",
        "--dataset",
        "raw_quotes.jsonl",
        "--golden",
        "golden.jsonl",
        "--record",
        "--max-instructions",
        "5000",
        "--json",
    ]);
    assert!(
        rec.status.success(),
        "record failed: stdout={} stderr={}",
        String::from_utf8_lossy(&rec.stdout),
        String::from_utf8_lossy(&rec.stderr)
    );
    let rec_json: Value = serde_json::from_slice(&rec.stdout).unwrap();
    assert_eq!(rec_json["passed"], true);
    assert_eq!(rec_json["summary"]["recorded"], 3);
    assert!(fixture.root.join("golden.jsonl").is_file());

    // 2. Replay dataset against golden expectations -> 3 matched, 0 regressions.
    let verify = fixture.qi(&[
        "replay",
        "--dataset",
        "raw_quotes.jsonl",
        "--golden",
        "golden.jsonl",
        "--max-instructions",
        "5000",
        "--json",
    ]);
    assert!(
        verify.status.success(),
        "verify failed: stdout={} stderr={}",
        String::from_utf8_lossy(&verify.stdout),
        String::from_utf8_lossy(&verify.stderr)
    );
    let ver_json: Value = serde_json::from_slice(&verify.stdout).unwrap();
    assert_eq!(ver_json["summary"]["total"], 3);
    assert_eq!(ver_json["summary"]["matched"], 3);
    assert_eq!(ver_json["summary"]["changed"], 0);
    assert_eq!(ver_json["summary"]["errors"], 0);

    // 3. Replay inline golden.jsonl directly via `--source` (without `--golden`).
    let inline = fixture.qi(&[
        "replay",
        "--source",
        "src/main.qi",
        "--dataset",
        "golden.jsonl",
        "--max-instructions",
        "5000",
        "--json",
    ]);
    assert!(
        inline.status.success(),
        "inline source replay failed: stderr={}",
        String::from_utf8_lossy(&inline.stderr)
    );

    // 4. Introduce a pricing regression (VIP discount changed 1000 -> 1500 bps) -> must fail exit 1 with diff!
    fixture.write("src/main.qi", &decimal_pricing_source(1500));
    let reg = fixture.qi(&[
        "replay",
        "--dataset",
        "golden.jsonl",
        "--max-instructions",
        "5000",
        "--json",
    ]);
    assert!(!reg.status.success(), "expected regression exit 1");
    let reg_json: Value = serde_json::from_slice(&reg.stderr).unwrap();
    assert_eq!(reg_json["passed"], false);
    assert_eq!(reg_json["summary"]["matched"], 2);
    assert_eq!(reg_json["summary"]["changed"], 1);
    let vip_diffs = reg_json["cases"][0]["diffs"].as_array().unwrap();
    assert!(
        vip_diffs
            .iter()
            .any(|d| d.as_str().unwrap_or("").contains("discount_bps")),
        "expected discount_bps diff, got {vip_diffs:?}"
    );

    // 5. Build checked .lybc artifact for standalone gate rule and replay directly from binary artifact.
    fixture.write("src/main.qi", standalone_artifact_source());
    fixture.write(
        "gate_golden.jsonl",
        concat!(
            r#"{"id":"g1","function":"evaluate","args":[{"risk_score":20,"change_window_open":true}],"expected":{"allow":true,"reason":"ok"}}"#,
            "\n",
            r#"{"id":"g2","function":"evaluate","args":[{"risk_score":90,"change_window_open":true}],"expected":{"allow":false,"reason":"risk_too_high"}}"#,
            "\n",
            r#"{"id":"g3","function":"evaluate","args":[{"risk_score":10,"change_window_open":false}],"expected":{"allow":false,"reason":"change_window_closed"}}"#,
            "\n"
        ),
    );
    let build = fixture.qi(&["build", "--out", "gate_v1.lybc"]);
    assert!(
        build.status.success(),
        "qi build failed: stderr={}",
        String::from_utf8_lossy(&build.stderr)
    );
    let art_replay = fixture.qi(&[
        "replay",
        "--artifact",
        "gate_v1.lybc",
        "--dataset",
        "gate_golden.jsonl",
        "--json",
    ]);
    assert!(
        art_replay.status.success(),
        "artifact replay failed: stderr={}",
        String::from_utf8_lossy(&art_replay.stderr)
    );
    let art_json: Value = serde_json::from_slice(&art_replay.stdout).unwrap();
    assert_eq!(art_json["summary"]["matched"], 3);
}

#[test]
fn replay_fuzz_and_test_jobs_auto_match_single_thread_deterministically() {
    let fixture = Fixture::new();
    fixture.write("qi.toml", "[project]\nname = \"parallel_check\"\n");
    fixture.write("src/main.qi", standalone_artifact_source());
    fixture.write(
        "tests/t1.qi",
        "fun main() {\n    let d = evaluate(GateReq(risk_score: 10, change_window_open: true))\n    assert(d.allow)\n}\n",
    );
    fixture.write(
        "tests/t2.qi",
        "fun main() {\n    let d = evaluate(GateReq(risk_score: 90, change_window_open: true))\n    assert(!d.allow)\n}\n",
    );
    fixture.write(
        "tests/t3.qi",
        "fun main() {\n    let d = evaluate(GateReq(risk_score: 10, change_window_open: false))\n    assert(!d.allow)\n}\n",
    );

    // 1. Build 64-row dataset and verify `--jobs 1` vs `--jobs auto` produce identical order & counts.
    let mut rows = String::new();
    for i in 0..64 {
        let risk = (i * 7) % 110;
        let open = i % 3 != 0;
        let allow = open && risk < 80;
        let reason = if !open {
            "change_window_closed"
        } else if risk >= 80 {
            "risk_too_high"
        } else {
            "ok"
        };
        rows.push_str(&format!(
            "{{\"id\":\"c{i:03}\",\"function\":\"evaluate\",\"args\":[{{\"risk_score\":{risk},\"change_window_open\":{open}}}],\"expected\":{{\"allow\":{allow},\"reason\":\"{reason}\"}}}}\n"
        ));
    }
    fixture.write("batch64.jsonl", &rows);

    let r1 = fixture.qi(&["replay", "--dataset", "batch64.jsonl", "--jobs", "1", "--json"]);
    let ra = fixture.qi(&["replay", "--dataset", "batch64.jsonl", "--jobs", "auto", "--json"]);
    assert!(r1.status.success(), "replay --jobs 1 failed");
    assert!(ra.status.success(), "replay --jobs auto failed");
    let j1: Value = serde_json::from_slice(&r1.stdout).unwrap();
    let ja: Value = serde_json::from_slice(&ra.stdout).unwrap();
    assert_eq!(j1["summary"]["matched"], 64);
    assert_eq!(ja["summary"]["matched"], 64);
    assert_eq!(j1["summary"]["total_instructions"], ja["summary"]["total_instructions"]);
    assert_eq!(j1["summary"]["jobs"], 1);
    assert!(ja["summary"]["jobs"].as_u64().unwrap_or(0) >= 1);
    let ids1: Vec<&str> = j1["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    let idsa: Vec<&str> = ja["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids1, idsa, "parallel replay must preserve exact row order");

    // 2. Verify `qi fuzz --jobs 1` vs `--jobs auto` produce bit-for-bit identical verdicts & instruction stats.
    let f1 = fixture.qi(&[
        "fuzz",
        "--function",
        "evaluate",
        "--iterations",
        "64",
        "--seed",
        "42",
        "--jobs",
        "1",
        "--json",
    ]);
    let fa = fixture.qi(&[
        "fuzz",
        "--function",
        "evaluate",
        "--iterations",
        "64",
        "--seed",
        "42",
        "--jobs",
        "auto",
        "--json",
    ]);
    assert!(f1.status.success(), "fuzz --jobs 1 failed");
    assert!(fa.status.success(), "fuzz --jobs auto failed");
    let fj1: Value = serde_json::from_slice(&f1.stdout).unwrap();
    let fja: Value = serde_json::from_slice(&fa.stdout).unwrap();
    assert_eq!(fj1["passed"], fja["passed"]);
    assert_eq!(fj1["unique_outputs"], fja["unique_outputs"]);
    assert_eq!(fj1["instructions"], fja["instructions"]);
    assert_eq!(fj1["hotspot"]["iteration"], fja["hotspot"]["iteration"]);
    assert_eq!(fj1["hotspot"]["instructions"], fja["hotspot"]["instructions"]);

    // 3. Verify `qi test --jobs auto --json` preserves exact sorted test order.
    let t1 = fixture.qi(&["test", "--jobs", "1", "--json"]);
    let ta = fixture.qi(&["test", "--jobs", "auto", "--json"]);
    assert!(t1.status.success(), "test --jobs 1 failed");
    assert!(ta.status.success(), "test --jobs auto failed");
    let tj1: Value = serde_json::from_slice(&t1.stdout).unwrap();
    let tja: Value = serde_json::from_slice(&ta.stdout).unwrap();
    assert_eq!(tj1["passed"], 3);
    assert_eq!(tja["passed"], 3);
    assert_eq!(tj1["total_instructions"], tja["total_instructions"]);
    let p1: Vec<&str> = tj1["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["path"].as_str().unwrap())
        .collect();
    let pa: Vec<&str> = tja["tests"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["path"].as_str().unwrap())
        .collect();
    assert_eq!(p1, pa);
}
