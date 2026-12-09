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
                "qi-cartridge-{}-{}",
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

    fn qi(&self, cwd: &Path, args: &[&str]) -> Output {
        let bin = env!("CARGO_BIN_EXE_qi");
        Command::new(bin)
            .current_dir(cwd)
            .args(args)
            .output()
            .expect("run qi binary")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn templates_replay_and_cartridge_sign_verify_roundtrip() {
    let fx = Fixture::new();

    // 1. Test all three enterprise project templates (`crm`, `cmdb`, `guardrail`) + immediate `qi replay`
    for template in ["crm", "cmdb", "guardrail"] {
        let proj_name = format!("demo_{template}");
        let created = fx.qi(&fx.root, &["new", &proj_name, "--template", template]);
        assert!(
            created.status.success(),
            "qi new --template {template} failed: {}",
            String::from_utf8_lossy(&created.stderr)
        );
        let proj_dir = fx.root.join(&proj_name);
        let rep = fx.qi(&proj_dir, &["replay", "--dataset", "golden.jsonl", "--json"]);
        assert!(
            rep.status.success(),
            "template `{template}` golden replay failed: {}",
            String::from_utf8_lossy(&rep.stderr)
        );
        let rep_json: Value = serde_json::from_slice(&rep.stdout).unwrap();
        assert_eq!(rep_json["passed"], true);
        assert_eq!(rep_json["summary"]["changed"], 0);
        assert_eq!(rep_json["summary"]["errors"], 0);
    }

    // 2. Generate Ed25519 cartridge keypair (must refuse overwrite without --force)
    let kg = fx.qi(
        &fx.root,
        &[
            "cartridge",
            "keygen",
            "--private",
            "keys/priv.hex",
            "--public",
            "keys/pub.hex",
            "--json",
        ],
    );
    assert!(
        kg.status.success(),
        "keygen failed: {}",
        String::from_utf8_lossy(&kg.stderr)
    );
    let kg_json: Value = serde_json::from_slice(&kg.stdout).unwrap();
    let pub_hex = kg_json["public_key_hex"].as_str().unwrap().to_owned();
    assert_eq!(pub_hex.len(), 64);

    let kg_dup = fx.qi(
        &fx.root,
        &[
            "cartridge",
            "keygen",
            "--private",
            "keys/priv.hex",
            "--public",
            "keys/pub.hex",
        ],
    );
    assert!(!kg_dup.status.success(), "must not overwrite existing key files");

    // 3. Sign the `demo_crm` project directly into a portable signed `.lybc` JSON envelope
    let sign = fx.qi(
        &fx.root,
        &[
            "cartridge",
            "sign",
            "--project",
            "demo_crm",
            "--tenant",
            "acme",
            "--version",
            "crm-v1.0.0",
            "--sign-key",
            "keys/priv.hex",
            "--out",
            "out/acme_crm_v1.json",
            "--json",
        ],
    );
    assert!(
        sign.status.success(),
        "cartridge sign failed: {}",
        String::from_utf8_lossy(&sign.stderr)
    );
    let sign_json: Value = serde_json::from_slice(&sign.stdout).unwrap();
    assert_eq!(sign_json["ok"], true);
    assert_eq!(sign_json["payload_kind"], "artifact_hex");
    assert!(sign_json["artifact_bytes"].as_u64().unwrap() > 1000);

    // 4. Verify envelope with key file AND inline public key hex
    let ver_file = fx.qi(
        &fx.root,
        &[
            "cartridge",
            "verify",
            "--envelope",
            "out/acme_crm_v1.json",
            "--public-key",
            "keys/pub.hex",
            "--json",
        ],
    );
    assert!(
        ver_file.status.success(),
        "verify with key file failed: {}",
        String::from_utf8_lossy(&ver_file.stderr)
    );
    let ver_json: Value = serde_json::from_slice(&ver_file.stdout).unwrap();
    assert_eq!(ver_json["ok"], true);
    assert_eq!(ver_json["tenant_id"], "acme");
    assert_eq!(ver_json["rule_version"], "crm-v1.0.0");

    let ver_hex = fx.qi(
        &fx.root,
        &[
            "cartridge",
            "verify",
            "--envelope",
            "out/acme_crm_v1.json",
            "--public-key",
            &pub_hex,
        ],
    );
    assert!(ver_hex.status.success());

    // 5. Tamper with envelope version -> verify MUST exit non-zero with SignatureRejected
    let env_path = fx.root.join("out/acme_crm_v1.json");
    let tampered = fs::read_to_string(&env_path)
        .unwrap()
        .replace("crm-v1.0.0", "crm-v9.9.9");
    fs::write(fx.root.join("out/tampered.json"), tampered).unwrap();
    let bad_ver = fx.qi(
        &fx.root,
        &[
            "cartridge",
            "verify",
            "--envelope",
            "out/tampered.json",
            "--public-key",
            "keys/pub.hex",
            "--json",
        ],
    );
    assert!(!bad_ver.status.success(), "tampered envelope must fail verify");
    let bad_json: Value = serde_json::from_slice(&bad_ver.stderr).unwrap();
    assert_eq!(bad_json["code"], "SignatureRejected");
}
