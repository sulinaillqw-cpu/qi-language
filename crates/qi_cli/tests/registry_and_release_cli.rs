//! End-to-end TCP/HTTP tests for `qi deps publish`, `qi deps serve`,
//! `qi release sign`, `qi release verify`, and `qi self-update --check`.

use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "qi-registry-release-{label}-{}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn qi() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

fn run_qi(cwd: &Path, args: &[&str]) -> Output {
    Command::new(qi())
        .current_dir(cwd)
        .args(args)
        .output()
        .expect("spawn qi")
}

fn pick_free_addr() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

fn wait_for_server(addr: &str) {
    for _ in 0..50 {
        if std::net::TcpStream::connect(addr).is_ok() {
            return;
        }
        thread::sleep(Duration::from_millis(20));
    }
    panic!("server did not start listening on {addr}");
}

#[test]
fn publish_serve_and_online_install_over_http_with_root_trust() {
    let root = temp_dir("pkg-flow");
    let lib_dir = root.join("catalog").join("mathlib").join("1.0.0");
    fs::create_dir_all(lib_dir.join("src")).unwrap();
    fs::write(
        lib_dir.join("qi.toml"),
        "[project]\nname = \"mathlib\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    fs::write(
        lib_dir.join("src").join("lib.qi"),
        "module mathlib\nfun double(x: Int) -> Int { return x * 2 }\n",
    )
    .unwrap();

    // Publisher project that locks mathlib from local catalog.
    let producer = root.join("producer");
    fs::create_dir_all(producer.join("src")).unwrap();
    let catalog_path = root
        .join("catalog")
        .to_string_lossy()
        .replace('\\', "/");
    fs::write(
        producer.join("qi.toml"),
        format!(
            "[project]\nname = \"demo_app\"\nversion = \"0.2.0\"\n\n[dependencies]\nmath = {{ registry = \"{catalog_path}\", package = \"mathlib\", version = \"^1.0\" }}\n"
        ),
    )
    .unwrap();
    fs::write(
        producer.join("src").join("main.qi"),
        "import math.mathlib as m\nfun main() { println(m.double(21)) }\n",
    )
    .unwrap();

    let lock_out = run_qi(&producer, &["deps", "lock"]);
    assert!(
        lock_out.status.success(),
        "lock failed: {}",
        String::from_utf8_lossy(&lock_out.stderr)
    );

    let addr = pick_free_addr();
    let source_url = format!("http://{addr}/stable");
    let publisher_dir = root.join("publisher");
    let registry_dir = root.join("registry");

    let init_out = run_qi(
        &producer,
        &[
            "deps",
            "publisher",
            "init",
            "--dir",
            publisher_dir.to_str().unwrap(),
            "--source",
            &source_url,
        ],
    );
    assert!(
        init_out.status.success(),
        "publisher init failed: {}",
        String::from_utf8_lossy(&init_out.stderr)
    );

    let pub_out = run_qi(
        &producer,
        &[
            "deps",
            "publish",
            "--publisher",
            publisher_dir.to_str().unwrap(),
            "--registry",
            registry_dir.to_str().unwrap(),
            "--channel",
            "stable",
        ],
    );
    assert!(
        pub_out.status.success(),
        "publish failed: {}",
        String::from_utf8_lossy(&pub_out.stderr)
    );
    assert!(registry_dir.join("index.json").is_file());
    assert!(registry_dir.join("keys.json").is_file());
    assert!(registry_dir.join("stable").join("bundle-signature.json").is_file());

    // Start real HTTP registry server in background process.
    let mut server = Command::new(qi())
        .args([
            "deps",
            "serve",
            "--dir",
            registry_dir.to_str().unwrap(),
            "--bind",
            &addr,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn qi deps serve");
    wait_for_server(&addr);

    // Consumer project in an isolated directory with NO access to the original catalog.
    let consumer = root.join("consumer");
    fs::create_dir_all(consumer.join("src")).unwrap();
    fs::write(
        consumer.join("qi.toml"),
        fs::read_to_string(producer.join("qi.toml")).unwrap(),
    )
    .unwrap();
    fs::write(
        consumer.join("src").join("main.qi"),
        fs::read_to_string(producer.join("src").join("main.qi")).unwrap(),
    )
    .unwrap();

    let trust_root = publisher_dir.join("root.pub");
    let install_out = run_qi(
        &consumer,
        &[
            "deps",
            "install",
            "--from",
            &source_url,
            "--trust-root",
            trust_root.to_str().unwrap(),
            "--allow-http",
        ],
    );
    let _ = server.kill();
    let _ = server.wait();

    assert!(
        install_out.status.success(),
        "online install from qi deps serve failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&install_out.stdout),
        String::from_utf8_lossy(&install_out.stderr)
    );

    // Remove original catalog and run consumer strictly from installed signed snapshot!
    fs::remove_dir_all(root.join("catalog")).unwrap();
    let run_out = run_qi(&consumer, &["run", "--bounded"]);
    assert!(
        run_out.status.success(),
        "consumer run failed: {}",
        String::from_utf8_lossy(&run_out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run_out.stdout).trim(), "42");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn release_sign_verify_and_self_update_check_detect_tampering_and_downgrade() {
    let root = temp_dir("release-flow");
    let addr = pick_free_addr();
    let channel_url = format!("http://{addr}/releases");
    let publisher_dir = root.join("publisher");
    let serve_root = root.join("site");
    let release_dir = serve_root.join("releases");

    let init_out = run_qi(
        &root,
        &[
            "deps",
            "publisher",
            "init",
            "--dir",
            publisher_dir.to_str().unwrap(),
            "--source",
            &channel_url,
        ],
    );
    assert!(init_out.status.success());

    let artifact = root.join("qi-toolchain-0.4.0.zip");
    fs::write(&artifact, b"synthetic-signed-release-payload-v0.4.0").unwrap();

    let sign_out = run_qi(
        &root,
        &[
            "release",
            "sign",
            "--publisher",
            publisher_dir.to_str().unwrap(),
            "--version",
            "0.4.0",
            "--channel",
            "stable",
            "--artifact",
            artifact.to_str().unwrap(),
            "--target",
            "x86_64-pc-windows-msvc",
            "--url",
            &format!("{channel_url}/qi-toolchain-0.4.0.zip"),
            "--out",
            release_dir.to_str().unwrap(),
        ],
    );
    assert!(
        sign_out.status.success(),
        "release sign failed: {}",
        String::from_utf8_lossy(&sign_out.stderr)
    );

    let trust_root = publisher_dir.join("root.pub");
    // 1. Verify valid release + artifact hash.
    let verify_ok = run_qi(
        &root,
        &[
            "release",
            "verify",
            "--dir",
            release_dir.to_str().unwrap(),
            "--trust-root",
            trust_root.to_str().unwrap(),
            "--source",
            &channel_url,
            "--artifact",
            artifact.to_str().unwrap(),
            "--min-version",
            "0.3.0",
        ],
    );
    assert!(
        verify_ok.status.success(),
        "release verify failed: {}",
        String::from_utf8_lossy(&verify_ok.stderr)
    );

    // 2. Reject downgrade when min-version > manifest version.
    let verify_downgrade = run_qi(
        &root,
        &[
            "release",
            "verify",
            "--dir",
            release_dir.to_str().unwrap(),
            "--trust-root",
            trust_root.to_str().unwrap(),
            "--source",
            &channel_url,
            "--min-version",
            "0.5.0",
        ],
    );
    assert!(!verify_downgrade.status.success());
    assert!(String::from_utf8_lossy(&verify_downgrade.stderr).contains("downgrade rejected"));

    // 3. Reject tampered artifact bytes.
    let tampered = root.join("tampered.zip");
    fs::write(&tampered, b"corrupted-bytes").unwrap();
    let verify_tampered = run_qi(
        &root,
        &[
            "release",
            "verify",
            "--dir",
            release_dir.to_str().unwrap(),
            "--trust-root",
            trust_root.to_str().unwrap(),
            "--source",
            &channel_url,
            "--artifact",
            tampered.to_str().unwrap(),
        ],
    );
    assert!(!verify_tampered.status.success());
    assert!(String::from_utf8_lossy(&verify_tampered.stderr).contains("integrity mismatch"));

    // 4. Live HTTP `qi self-update --check` against `qi deps serve`.
    let mut server = Command::new(qi())
        .args([
            "deps",
            "serve",
            "--dir",
            serve_root.to_str().unwrap(),
            "--bind",
            &addr,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn server");
    wait_for_server(&addr);

    let update_out = run_qi(
        &root,
        &[
            "self-update",
            "--check",
            "--from",
            &channel_url,
            "--trust-root",
            trust_root.to_str().unwrap(),
            "--current-version",
            "0.3.0",
            "--target",
            "x86_64-pc-windows-msvc",
            "--allow-http",
        ],
    );
    let _ = server.kill();
    let _ = server.wait();

    assert!(
        update_out.status.success(),
        "self-update check failed: {}",
        String::from_utf8_lossy(&update_out.stderr)
    );
    let stdout = String::from_utf8_lossy(&update_out.stdout);
    let parsed: serde_json::Value = serde_json::from_str(&stdout).expect("valid JSON");
    assert_eq!(parsed["status"], "update_available");
    assert_eq!(parsed["latest_version"], "0.4.0");

    let _ = fs::remove_dir_all(&root);
}
