use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use qi_host_sdk::{
    cartridge_v2::{verify_qicart_v2, QicartV2, QicartVerifyPolicy},
    jqn_client::{
        jqn_dispatch_udp_or_stream, JqnDaemonEndpoint, JqnDispatchResult, JqnKeepAliveClient,
    },
    OperationLimits,
};
use serde_json::{json, Value};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("qi_v20_m1_{tag}_{}_{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn psr_and_wuma_qicart_v2_cli_pack_inspect_verify_tamper_rollback_and_bindgen_repro() {
    let dir = temp_dir("qicart_bindgen");
    let root = repo_root();
    let psr_qi = root.join("examples/psr_typed_workflow_v2/psr_scene_planner.qi");
    let wuma_qi = root.join("examples/wuma_v44_unified_v2/wuma_unified_policy.qi");

    // 1. Keygen
    let priv_key = dir.join("dev.key");
    let pub_key = dir.join("dev.pub");
    let kg = Command::new(qi_bin())
        .args([
            "cartridge",
            "keygen",
            "--private",
            priv_key.to_str().unwrap(),
            "--public",
            pub_key.to_str().unwrap(),
            "--force",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(kg.status.success(), "keygen failed: {}", String::from_utf8_lossy(&kg.stderr));

    // 2. Pack PSR .qicart v2
    let psr_cart = dir.join("psr_scene_planner.qicart");
    let pack_psr = Command::new(qi_bin())
        .args([
            "cartridge",
            "pack",
            "--source",
            psr_qi.to_str().unwrap(),
            "--sign-key",
            priv_key.to_str().unwrap(),
            "--id",
            "psr.scene.planner",
            "--name",
            "PSR 6-Domain Planner",
            "--author",
            "PSR Studio",
            "--version",
            "2.0.0",
            "--version-seq",
            "5",
            "--domain",
            "psr-creative",
            "--entry",
            "plan_scene",
            "--permissions",
            "modeling,photo,vector,audio,video,animation",
            "--max-instructions",
            "300000",
            "--timeout-ms",
            "100",
            "--out",
            psr_cart.to_str().unwrap(),
            "--force",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        pack_psr.status.success(),
        "pack psr failed: stdout={} stderr={}",
        String::from_utf8_lossy(&pack_psr.stdout),
        String::from_utf8_lossy(&pack_psr.stderr)
    );
    let pack_val: Value = serde_json::from_slice(&pack_psr.stdout).unwrap();
    let key_id = pack_val["key_id"].as_str().unwrap().to_owned();

    // 3. Inspect .qicart v2
    let insp = Command::new(qi_bin())
        .args([
            "cartridge",
            "inspect",
            "--file",
            psr_cart.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(insp.status.success(), "inspect failed: {}", String::from_utf8_lossy(&insp.stderr));
    let insp_val: Value = serde_json::from_slice(&insp.stdout).unwrap();
    assert_eq!(insp_val["schema_version"], 2);
    assert_eq!(insp_val["manifest"]["id"], "psr.scene.planner");
    assert_eq!(insp_val["manifest"]["version_seq"], 5);

    // 4. Verify valid .qicart v2
    let ver_ok = Command::new(qi_bin())
        .args([
            "cartridge",
            "verify",
            "--file",
            psr_cart.to_str().unwrap(),
            "--public-key",
            pub_key.to_str().unwrap(),
            "--min-version-seq",
            "5",
            "--allowed-permissions",
            "modeling,photo,vector,audio,video,animation",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        ver_ok.status.success(),
        "verify ok failed: stdout={} stderr={}",
        String::from_utf8_lossy(&ver_ok.stdout),
        String::from_utf8_lossy(&ver_ok.stderr)
    );

    // 5. Reject rollback (min-version-seq 6 > 5)
    let ver_rb = Command::new(qi_bin())
        .args([
            "cartridge",
            "verify",
            "--file",
            psr_cart.to_str().unwrap(),
            "--public-key",
            pub_key.to_str().unwrap(),
            "--min-version-seq",
            "6",
        ])
        .output()
        .unwrap();
    assert!(!ver_rb.status.success(), "rollback must fail verify");

    // 6. Reject unauthorized permission
    let ver_perm = Command::new(qi_bin())
        .args([
            "cartridge",
            "verify",
            "--file",
            psr_cart.to_str().unwrap(),
            "--public-key",
            pub_key.to_str().unwrap(),
            "--allowed-permissions",
            "modeling,photo",
        ])
        .output()
        .unwrap();
    assert!(!ver_perm.status.success(), "unauthorized permission must fail verify");

    // 7. Reject revoked key_id
    let ver_rev = Command::new(qi_bin())
        .args([
            "cartridge",
            "verify",
            "--file",
            psr_cart.to_str().unwrap(),
            "--public-key",
            pub_key.to_str().unwrap(),
            "--revoked-key-ids",
            &key_id,
        ])
        .output()
        .unwrap();
    assert!(!ver_rev.status.success(), "revoked key_id must fail verify");

    // 8. Reject 1-byte tampered .qicart v2
    let tampered_path = dir.join("tampered.qicart");
    let raw_cart = fs::read_to_string(&psr_cart).unwrap();
    let tampered = raw_cart.replacen("\"version_seq\": 5", "\"version_seq\": 6", 1);
    assert_ne!(raw_cart, tampered);
    fs::write(&tampered_path, tampered).unwrap();
    let ver_tamper = Command::new(qi_bin())
        .args([
            "cartridge",
            "verify",
            "--file",
            tampered_path.to_str().unwrap(),
            "--public-key",
            pub_key.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!ver_tamper.status.success(), "tampered .qicart must fail verify");

    // 9. Pack & live-execute Wuma v44 .qicart v2 (route_math + eval_organism_step + SSRF check_crawl_url)
    let wuma_cart_path = dir.join("wuma_v44.qicart");
    let pack_wuma = Command::new(qi_bin())
        .args([
            "cartridge",
            "pack",
            "--source",
            wuma_qi.to_str().unwrap(),
            "--sign-key",
            priv_key.to_str().unwrap(),
            "--id",
            "wuma.v44.policy",
            "--name",
            "Wuma v44 Unified Policy",
            "--author",
            "Lianyi",
            "--version",
            "2.0.0",
            "--version-seq",
            "44",
            "--domain",
            "wuma-organism",
            "--entry",
            "route_math",
            "--permissions",
            "math_router,organism_safety,crawl_guard",
            "--max-instructions",
            "100000",
            "--timeout-ms",
            "50",
            "--out",
            wuma_cart_path.to_str().unwrap(),
            "--force",
        ])
        .output()
        .unwrap();
    assert!(
        pack_wuma.status.success(),
        "pack wuma failed: {}",
        String::from_utf8_lossy(&pack_wuma.stderr)
    );
    let pub_hex = fs::read_to_string(&pub_key).unwrap().trim().to_owned();
    let wuma_cart: QicartV2 =
        serde_json::from_str(&fs::read_to_string(&wuma_cart_path).unwrap()).unwrap();
    let verified_wuma = verify_qicart_v2(
        &wuma_cart,
        &QicartVerifyPolicy {
            trusted_public_keys_hex: vec![pub_hex],
            min_version_seq: 44,
            allowed_permissions: Some(vec![
                "math_router".to_owned(),
                "organism_safety".to_owned(),
                "crawl_guard".to_owned(),
            ]),
            ..Default::default()
        },
    )
    .expect("verify wuma .qicart v2");
    let wuma_prog = verified_wuma.load_program().expect("load wuma program");
    let fn_org = wuma_prog.bind_any("eval_organism_step").unwrap();
    let fn_url = wuma_prog.bind_any("check_crawl_url").unwrap();
    let limits = verified_wuma.clamp_limits(OperationLimits::default());

    // POD call: GPU temp 90C -> action_code = 3 (HALT_SAFETY)
    let mut in40 = [0u8; 40];
    in40[0..8].copy_from_slice(&90_000i64.to_le_bytes());
    in40[8..16].copy_from_slice(&10_000i64.to_le_bytes());
    in40[16..24].copy_from_slice(&1_200i64.to_le_bytes());
    in40[24..32].copy_from_slice(&0i64.to_le_bytes());
    in40[32..40].copy_from_slice(&100i64.to_le_bytes());
    let mut out32 = [0u8; 32];
    wuma_prog
        .invoke_pod(&fn_org, &in40, &mut out32, &limits)
        .expect("eval_organism_step POD");
    assert_eq!(i64::from_le_bytes(out32[0..8].try_into().unwrap()), 3);

    // SSRF gate check via invoke_json_value
    let ok_url = wuma_prog
        .invoke_json_value(
            &fn_url,
            &json!(["https://docs.example.com/guide"]),
            &limits,
            &qi_host_sdk::services::ServiceLimits::default(),
            std::time::Instant::now(),
            qi_host_sdk::OperationUsage::default(),
        )
        .unwrap();
    assert_eq!(ok_url.value, json!("ALLOW"));
    let ssrf_url = wuma_prog
        .invoke_json_value(
            &fn_url,
            &json!(["https://169.254.169.254/latest/meta-data"]),
            &limits,
            &qi_host_sdk::services::ServiceLimits::default(),
            std::time::Instant::now(),
            qi_host_sdk::OperationUsage::default(),
        )
        .unwrap();
    assert!(
        ssrf_url.value.as_str().unwrap().starts_with("BLOCK:"),
        "SSRF URL must be blocked, got {}",
        ssrf_url.value
    );

    // 10. Verify `qi bindgen --lang rust-bridge` & `--lang jin-bridge` reproduce checked-in proofs
    let bg_out = dir.join("bindgen_repro");
    let bg_psr = Command::new(qi_bin())
        .current_dir(&root)
        .args([
            "bindgen",
            "examples/psr_typed_workflow_v2/psr_scene_planner.qi",
            "--lang",
            "rust-bridge",
            "--prefix",
            "psr_planner",
            "--out-dir",
            bg_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(bg_psr.status.success(), "rust-bridge failed: {}", String::from_utf8_lossy(&bg_psr.stderr));
    let gen_rs = fs::read_to_string(bg_out.join("psr_planner_qi_host_bridge.rs")).unwrap();
    let ref_rs =
        fs::read_to_string(root.join("examples/psr_typed_workflow_v2/psr_planner_qi_host_bridge.rs"))
            .unwrap();
    assert_eq!(gen_rs, ref_rs, "checked-in PSR rust-bridge must match live `qi bindgen` output");

    let bg_wuma = Command::new(qi_bin())
        .current_dir(&root)
        .args([
            "bindgen",
            "examples/wuma_v44_unified_v2/wuma_unified_policy.qi",
            "--lang",
            "jin-bridge",
            "--prefix",
            "wuma_v44",
            "--out-dir",
            bg_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(bg_wuma.status.success(), "jin-bridge failed: {}", String::from_utf8_lossy(&bg_wuma.stderr));
    let gen_lyi = fs::read_to_string(bg_out.join("wuma_v44_jin_inproc_bridge.lyi")).unwrap();
    let ref_lyi =
        fs::read_to_string(root.join("examples/wuma_v44_unified_v2/wuma_v44_jin_inproc_bridge.lyi"))
            .unwrap();
    assert_eq!(gen_lyi, ref_lyi, "checked-in Wuma jin-bridge must match live `qi bindgen` output");

    // 11. v2.0-M2: verify PSR-Ziyan generic drop-in bridge, Wuma v45 dual-track bridge, and RFC-QI-03 20-profile compute_policy replay!
    let bg_psr2 = Command::new(qi_bin())
        .current_dir(&root)
        .args([
            "bindgen",
            "examples/psr_typed_workflow_v2/psr_liucheng_dropin.qi",
            "--lang",
            "rust-bridge",
            "--prefix",
            "psr_liucheng_v2",
            "--out-dir",
            bg_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(bg_psr2.status.success(), "psr_liucheng_v2 rust-bridge failed: {}", String::from_utf8_lossy(&bg_psr2.stderr));
    assert_eq!(
        fs::read_to_string(bg_out.join("psr_liucheng_v2_qi_host_bridge.rs")).unwrap(),
        fs::read_to_string(root.join("examples/psr_typed_workflow_v2/psr_liucheng_v2_qi_host_bridge.rs")).unwrap(),
        "checked-in PSR liucheng v2 drop-in bridge must match live `qi bindgen` output"
    );

    let bg_wuma45 = Command::new(qi_bin())
        .current_dir(&root)
        .args([
            "bindgen",
            "examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi",
            "--lang",
            "jin-bridge",
            "--prefix",
            "wuma_v45_dropin",
            "--out-dir",
            bg_out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(bg_wuma45.status.success(), "wuma_v45 jin-bridge failed: {}", String::from_utf8_lossy(&bg_wuma45.stderr));
    let gen_w45 = fs::read_to_string(bg_out.join("wuma_v45_dropin_jin_inproc_bridge.lyi")).unwrap();
    assert!(gen_w45.contains("import vm from \"std/jin_qi_vm_kernel.lyi\""));
    assert!(gen_w45.contains("call_check_egress_ssrf_str_view"));
    assert_eq!(
        gen_w45,
        fs::read_to_string(root.join("examples/wuma_v44_unified_v2/wuma_v45_dropin_jin_inproc_bridge.lyi")).unwrap(),
        "checked-in Wuma v45 drop-in jin-bridge must match live `qi bindgen` output"
    );

    let replay_cp = Command::new(qi_bin())
        .current_dir(&root)
        .args([
            "replay",
            "--project",
            "libraries/qi_ext/compute_policy",
            "--function",
            "evaluate_profile_code",
            "--dataset",
            "libraries/qi_ext/compute_policy/dataset_20_profiles.jsonl",
            "--golden",
            "libraries/qi_ext/compute_policy/golden_20_profiles.jsonl",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        replay_cp.status.success(),
        "compute_policy 20-profile replay failed: stdout={} stderr={}",
        String::from_utf8_lossy(&replay_cp.stdout),
        String::from_utf8_lossy(&replay_cp.stderr)
    );
    let rep_val: Value = serde_json::from_slice(&replay_cp.stdout).unwrap();
    assert_eq!(rep_val["passed"], true);
    assert_eq!(rep_val["summary"]["total"], 20);
    assert_eq!(rep_val["summary"]["matched"], 20);
    assert_eq!(rep_val["summary"]["changed"], 0);
    assert_eq!(rep_val["summary"]["errors"], 0);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn jqn_client_live_daemon_udp_and_keepalive_roundtrip() {
    let dir = temp_dir("jqn_client");
    let state_file = dir.join("daemon_state.json");
    let cache_dir = dir.join("cache");
    let root = repo_root();

    let start = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "start", "--idle-secs", "30"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(start.success(), "daemon start failed: {start:?}");

    let ep = JqnDaemonEndpoint::from_state_file(&state_file).expect("read JqnDaemonEndpoint");
    assert!(ep.tcp_port > 0);
    assert!(ep.udp_port > 0);

    let cwd_s = root.to_string_lossy().to_string();
    let psr_rel = "examples/psr_typed_workflow_v2/psr_scene_planner.qi";

    // 1. UDP 6G Zero-Copy dispatch via official qi_host_sdk::jqn_client
    let udp_res = jqn_dispatch_udp_or_stream(
        &ep,
        &cwd_s,
        &["run", psr_rel],
        Duration::from_secs(5),
    )
    .expect("jqn_dispatch_udp_or_stream");
    assert_eq!(
        udp_res,
        JqnDispatchResult::Ok("photo: non-destructive exposure + filmic grade\n".to_owned())
    );

    // 2. Persistent Keep-Alive JqnKeepAliveClient (ping + 10 sequential RPCs on 1 connection)
    let mut client =
        JqnKeepAliveClient::connect(&ep, Duration::from_secs(5)).expect("JqnKeepAliveClient connect");
    client.ping().expect("JQN1 ping");
    for _ in 0..10 {
        let r = client
            .dispatch(&cwd_s, &["run", psr_rel])
            .expect("keep-alive dispatch");
        assert_eq!(
            r,
            JqnDispatchResult::Ok("photo: non-destructive exposure + filmic grade\n".to_owned())
        );
    }
    drop(client);

    // Stop cleanly
    let stop = Command::new(qi_bin())
        .env("QI_DAEMON_STATE", &state_file)
        .env("QI_CACHE_DIR", &cache_dir)
        .args(["daemon", "stop"])
        .output()
        .unwrap();
    assert!(stop.status.success());

    let _ = fs::remove_dir_all(&dir);
}
