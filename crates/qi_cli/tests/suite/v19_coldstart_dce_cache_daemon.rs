use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("qi_v19_{tag}_{}_{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

#[test]
fn dce_shrinks_qi_std_artifacts_dramatically_and_no_dce_preserves_full_stdlib() {
    let dir = temp_dir("dce");
    let src = dir.join("dec_only.qi");
    fs::write(
        &src,
        r#"import qi_std.decimal as dec

pub fun add_cents(a: Int, b: Int) -> String {
    let da = dec.unwrap_or(dec.from_cents(a), dec.Decimal(mantissa: 0, scale: 2))
    let db = dec.unwrap_or(dec.from_cents(b), dec.Decimal(mantissa: 0, scale: 2))
    return dec.add_or(da, db, dec.Decimal(mantissa: 0, scale: 2)).format()
}

fun main() {
    println(add_cents(1999, 2501))
}
"#,
    )
    .unwrap();

    let pruned_out = dir.join("pruned.lybc");
    let full_out = dir.join("full.lybc");

    let build_pruned = Command::new(qi_bin())
        .args(["build", src.to_str().unwrap(), "--out", pruned_out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        build_pruned.status.success(),
        "DCE build failed: {}",
        String::from_utf8_lossy(&build_pruned.stderr)
    );

    let build_full = Command::new(qi_bin())
        .args([
            "build",
            src.to_str().unwrap(),
            "--no-dce",
            "--out",
            full_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        build_full.status.success(),
        "--no-dce build failed: {}",
        String::from_utf8_lossy(&build_full.stderr)
    );

    let pruned_sz = fs::metadata(&pruned_out).unwrap().len();
    let full_sz = fs::metadata(&full_out).unwrap().len();
    assert!(
        pruned_sz * 2 < full_sz,
        "expected DCE to shrink artifact >2x (pruned={pruned_sz}B, full={full_sz}B)"
    );

    // Both artifacts produce identical output.
    for art in [&pruned_out, &full_out] {
        let run = Command::new(qi_bin())
            .args(["run-artifact", art.to_str().unwrap()])
            .output()
            .unwrap();
        assert!(run.status.success());
        assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "45.00");
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn disk_cache_populates_reuses_and_self_heals_corrupted_entries() {
    let dir = temp_dir("cache");
    let cache_dir = dir.join("qicache");
    let src = dir.join("app.qi");
    fs::write(
        &src,
        r#"import qi_std.decimal as dec

fun main() {
    let a = dec.unwrap_or(dec.from_cents(1250), dec.Decimal(mantissa: 0, scale: 2))
    let b = dec.unwrap_or(dec.from_cents(750), dec.Decimal(mantissa: 0, scale: 2))
    println(dec.add_or(a, b, a).format())
}
"#,
    )
    .unwrap();

    // 1. Cold run with --no-cache creates zero cache files.
    let no_cache_run = Command::new(qi_bin())
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap(), "--no-cache"])
        .output()
        .unwrap();
    assert!(no_cache_run.status.success());
    assert_eq!(String::from_utf8_lossy(&no_cache_run.stdout).trim(), "20.00");
    assert!(!cache_dir.exists());

    // 2. Default run populates .qi-cache.
    let run1 = Command::new(qi_bin())
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run1.status.success());
    assert_eq!(String::from_utf8_lossy(&run1.stdout).trim(), "20.00");

    let mut entries = Vec::new();
    for bucket in fs::read_dir(&cache_dir).unwrap() {
        let bp = bucket.unwrap().path();
        if bp.is_dir() {
            for f in fs::read_dir(&bp).unwrap() {
                let fp = f.unwrap().path();
                if fp.extension().and_then(|e| e.to_str()) == Some("qicache") {
                    entries.push(fp);
                }
            }
        }
    }
    assert_eq!(entries.len(), 1, "expected 1 .qicache entry");

    // 3. Corrupt cache payload -> next run must self-heal transparently and still print 20.00.
    let mut raw = fs::read(&entries[0]).unwrap();
    *raw.last_mut().unwrap() ^= 0xAA;
    fs::write(&entries[0], &raw).unwrap();

    let run2 = Command::new(qi_bin())
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(run2.status.success());
    assert_eq!(String::from_utf8_lossy(&run2.stdout).trim(), "20.00");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opt_in_daemon_serves_check_and_run_and_stops_cleanly() {
    let dir = temp_dir("daemon");
    let state_file = dir.join("daemon_state.json");
    let cache_dir = dir.join("cache");
    let src = dir.join("hello.qi");
    fs::write(
        &src,
        "import qi_std.decimal as dec\nfun main() {\n    let d = dec.unwrap_or(dec.from_whole(7), dec.Decimal(mantissa: 0, scale: 0))\n    println(d.format())\n}\n",
    )
    .unwrap();

    // Initially not running.
    let st0 = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    assert!(st0.status.success());
    let v0: serde_json::Value = serde_json::from_slice(&st0.stdout).unwrap();
    assert_eq!(v0["running"], serde_json::json!(false));

    // Explicitly start daemon with short idle timeout.
    let started = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "start", "--idle-secs", "120", "--json"])
        .output()
        .unwrap();
    assert!(
        started.status.success(),
        "daemon start failed: {}",
        String::from_utf8_lossy(&started.stderr)
    );
    let vs: serde_json::Value = serde_json::from_slice(&started.stdout).unwrap();
    assert_eq!(vs["running"], serde_json::json!(true));

    // Forward `qi check --json --daemon` and `qi run --daemon`.
    let chk = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["check", src.to_str().unwrap(), "--json", "--daemon"])
        .output()
        .unwrap();
    assert!(chk.status.success());
    let vchk: serde_json::Value = serde_json::from_slice(&chk.stdout).unwrap();
    assert_eq!(vchk["ok"], serde_json::json!(true));

    let run = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["run", src.to_str().unwrap(), "--daemon"])
        .output()
        .unwrap();
    assert!(run.status.success());
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "7");

    // Verify requests_served >= 2.
    let st1 = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    assert!(st1.status.success());
    let v1: serde_json::Value = serde_json::from_slice(&st1.stdout).unwrap();
    assert_eq!(v1["running"], serde_json::json!(true));
    assert!(v1["requests_served"].as_u64().unwrap_or(0) >= 2);

    // Stop cleanly.
    let stopped = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "stop"])
        .output()
        .unwrap();
    assert!(stopped.status.success());

    let st2 = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "status", "--json"])
        .output()
        .unwrap();
    let v2: serde_json::Value = serde_json::from_slice(&st2.stdout).unwrap();
    assert_eq!(v2["running"], serde_json::json!(false));

    let _ = fs::remove_dir_all(&dir);
}
