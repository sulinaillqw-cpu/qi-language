//! End-to-end CLI tests for Qi v0.8.0 + Shared VM Bytecode v14
//! (checked bitwise operators + zero-unsafe native crypto primitives).

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "qi-v08-v14-{}-{}-{}",
        tag,
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn bounded_default_100k_runs_sha256_hmac_and_jwt_hs256() {
    let dir = temp_dir("bounded-crypto");
    let src = dir.join("bounded_crypto.qi");
    fs::write(
        &src,
        r#"import qi_std.hash as hash
import qi_std.jwt as jwt

fun main() {
    let digest = hash.sha256("abc")
    assert(digest == "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
    let mac = hash.hmac_sha256("Jefe", "what do ya want for nothing?")
    assert(mac == "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843")
    assert(hash.constant_time_eq(digest, digest))
    assert(!hash.constant_time_eq(digest, mac))

    let tok = jwt.sign_hs256("{\"sub\":\"ops-1\",\"exp\":2000000000}", "top-secret")
    match jwt.verify_hs256(tok, "top-secret", 1900000000, 10) {
        jwt.JwtResult::Ok(verified) => { println("ok:" + verified.sub) }
        jwt.JwtResult::Err(err) => {
            println("err:" + err)
            assert(false)
        }
    }
}
"#,
    )
    .unwrap();

    // Default `--bounded` (100,000 instructions) now handles SHA-256 + HMAC + JWT sign + verify!
    let out = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["run", src.to_str().unwrap(), "--bounded"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "ok:ops-1");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn eval_bitwise_and_checked_shift_rejection() {
    let ok = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["eval", "((0xAB & 0x0F) << 4) | (~0 & 0x05)"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(String::from_utf8(ok.stdout).unwrap().trim(), "181");

    let crypto = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["eval", "crypto_sha256(\"abc\")"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(crypto.status.success());
    assert_eq!(
        String::from_utf8(crypto.stdout).unwrap().trim(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    // Out-of-range shift fails cleanly without panicking.
    for expr in ["1 << 64", "1 << -1", "1 >> 64", "1 >> -1"] {
        let bad = Command::new(env!("CARGO_BIN_EXE_qi"))
            .args(["eval", expr])
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(!bad.status.success(), "expected failure for `{expr}`");
        let stderr = String::from_utf8_lossy(&bad.stderr);
        assert!(
            stderr.contains("shift count out of range"),
            "unexpected stderr for `{expr}`: {stderr}"
        );
    }
}

#[test]
fn v14_artifact_build_and_standalone_run() {
    let dir = temp_dir("v14-build");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("qi.toml"),
        "[project]\nname = \"v14_demo\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        dir.join("src/main.qi"),
        r#"fun main() {
    let x = 0x0F
    x <<= 4
    x |= 0x0A
    println(int_to_string(x) + ":" + crypto_sha256("qi"))
}
"#,
    )
    .unwrap();

    let build = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["build", "--out", "demo-v14.lybc"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&build.stderr)
    );
    let artifact = dir.join("demo-v14.lybc");
    let bytes = fs::read(&artifact).unwrap();
    assert_eq!(&bytes[..6], b"LYIBC\0");
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
    );

    let run = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["run-artifact", artifact.to_str().unwrap()])
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "stderr={}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(String::from_utf8(run.stdout)
        .unwrap()
        .trim()
        .starts_with("250:"));
    let _ = fs::remove_dir_all(&dir);
}
