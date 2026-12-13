use std::{sync::Arc, thread, time::{Duration, Instant}};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    governance::{
        sign_artifact_envelope, sign_rule_envelope, AutoRollbackPolicy, MultiTenantRuleRegistry,
        RegistryError,
    },
    services::ServiceLimits,
    OperationLimits, Program, Stage, StdAttachmentMode,
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::json;

#[test]
fn invoke_json_supports_structs_enums_lists_maps_and_qi_std_modules() {
    let source = r#"
import qi_std.decimal as dec
import qi_std.pattern as pat
import qi_std.datetime as dt

enum Risk { Low
    Medium(Int)
    High(String, Int) }

struct QuoteReq {
    tier: String
    price: String
    qty: Int
    tags: Map<String, String>
    risk: Risk
    when: String
}

struct QuoteResp {
    total: String
    tag_hit: Bool
    weekday: String
}

fun eval_quote(req: QuoteReq) -> QuoteResp {
    let total = "0.00"
    match dec.parse(req.price) {
        dec.DecimalResult::Ok(p) => {
            match dec.from_int(req.qty, 0) {
                dec.DecimalResult::Ok(q) => {
                    match dec.mul(p, q, 2, dec.RoundingMode::HalfEven) {
                        dec.DecimalResult::Ok(t) => { total = dec.to_string(t) }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
    let hit = false
    if map_get(req.tags, "channel", "") == "vip" {
        match pat.full_matches("^VIP-[0-9]{3}$", req.tier) {
            pat.MatchBoolResult::Ok(ok) => { hit = ok }
            _ => {}
        }
    }
    let wd = "Invalid"
    match dt.parse_rfc3339(req.when) {
        dt.DateTimeResult::Ok(ts) => {
            if dt.is_weekend(ts) { wd = "Weekend" } else { wd = "Weekday" }
        }
        _ => {}
    }
    return QuoteResp(total: total, tag_hit: hit, weekday: wd)
}

fun main() {}
"#;
    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/main.qi".into(),
            text: source.into(),
        }],
        StdAttachmentMode::Auto,
    )
    .expect("compile with qi_std");
    let fn_quote = program.bind_any("eval_quote").unwrap();
    let payload = json!([{
        "tier": "VIP-007",
        "price": "19.99",
        "qty": 3,
        "tags": {"channel": "vip", "region": "cn"},
        "risk": {"High": ["manual", 90]},
        "when": "2026-12-07T10:00:00+08:00"
    }]);
    let inv = program
        .invoke_json_bytes(
            &fn_quote,
            payload.to_string().as_bytes(),
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .expect("invoke_json_bytes");
    assert_eq!(inv.value["total"], "59.97");
    assert_eq!(inv.value["tag_hit"], true);
    assert_eq!(inv.value["weekday"], "Weekday");
    assert!(inv.usage.execution.unwrap().instructions > 0);
}

#[test]
fn multi_tenant_hot_swap_rollback_ed25519_and_concurrent_drain() {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_key = keypair.public_key().as_ref().to_vec();

    let v1_src = "fun discount(amount: Int) -> Int { return amount - 10 }\nfun main() {}";
    let v2_src = "fun discount(amount: Int) -> Int { return amount - 25 }\nfun main() {}";
    let loop_src = "fun discount(amount: Int) -> Int { let x = amount\nwhile true { x = x + 1 }\nreturn x }\nfun main() {}";

    let env_v1 = sign_rule_envelope(pkcs8.as_ref(), "tenant_a", "v1.0.0", "sources", v1_src).unwrap();
    let env_v2 = sign_rule_envelope(pkcs8.as_ref(), "tenant_a", "v2.0.0", "sources", v2_src).unwrap();

    // Tampered envelope must be rejected before deployment.
    let mut tampered = env_v1.clone();
    tampered.payload_utf8 = "fun discount(amount: Int) -> Int { return 0 }\nfun main() {}".into();
    let registry = Arc::new(MultiTenantRuleRegistry::new());
    assert!(matches!(
        registry.deploy_signed_sources(&tampered, &pub_key, StdAttachmentMode::Auto),
        Err(RegistryError::SignatureRejected(_))
    ));

    // Deploy v1 for tenant_a and infinite-loop rule for tenant_b.
    let d1 = registry
        .deploy_signed_sources(&env_v1, &pub_key, StdAttachmentMode::Auto)
        .unwrap();
    assert!(!d1.has_previous);
    registry
        .deploy_sources(
            "tenant_b",
            "v1-bad",
            &[QiSourceFile {
                name: "src/main.qi".into(),
                text: loop_src.into(),
            }],
            StdAttachmentMode::Auto,
        )
        .unwrap();

    // Concurrent calls on tenant_a while hot-swapping to v2 and rolling back to v1.
    let reg_bg = Arc::clone(&registry);
    let handle = thread::spawn(move || {
        for _ in 0..30 {
            let res = reg_bg
                .invoke_json(
                    "tenant_a",
                    "discount",
                    b"[100]",
                    &OperationLimits::default(),
                    &ServiceLimits::default(),
                )
                .unwrap()
                .expect("tenant_a must stay healthy during hot-swap");
            let val = res.invocation.value.as_i64().unwrap();
            assert!(val == 90 || val == 75, "unexpected value {val}");
        }
    });
    let d2 = registry
        .deploy_signed_sources(&env_v2, &pub_key, StdAttachmentMode::Auto)
        .unwrap();
    assert!(d2.has_previous);
    handle.join().unwrap();

    let after_v2 = registry
        .invoke_json(
            "tenant_a",
            "discount",
            b"[100]",
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(after_v2.invocation.value, 75);

    // One-click rollback restores v1 atomically.
    let rb = registry.rollback("tenant_a").unwrap();
    assert_eq!(rb.rule_version, "v1.0.0");
    let after_rb = registry
        .invoke_json(
            "tenant_a",
            "discount",
            b"[100]",
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(after_rb.invocation.value, 90);

    // Tenant B infinite loop must trip 2ms timeout / instruction budget without harming Tenant A.
    let mut tight = OperationLimits::default();
    tight.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(2));
    tight.execution.execution.max_instructions = 50_000;
    let err_b = registry
        .invoke_json("tenant_b", "discount", b"[100]", &tight, &ServiceLimits::default())
        .unwrap()
        .unwrap_err();
    assert_eq!(err_b.error.category(), "limit_exceeded");
    assert_eq!(err_b.error.stage, Stage::Run);

    let prom = registry.prometheus_metrics();
    assert!(prom.contains("qi_rule_calls_total{tenant=\"tenant_a\",outcome=\"ok\"}"));
    assert!(prom.contains("qi_rule_calls_total{tenant=\"tenant_b\",outcome=\"limit_exceeded\"} 1"));
    assert!(prom.contains("qi_rule_hot_swaps_total{tenant=\"tenant_a\"} 1"));
    assert!(prom.contains("qi_rule_rollbacks_total{tenant=\"tenant_a\"} 1"));
    assert!(!registry.recent_audits(10).is_empty());
}

#[test]
fn signed_artifact_zero_compile_hotswap_and_health_auto_rollback() {
    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng).unwrap();
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
    let pub_key = keypair.public_key().as_ref().to_vec();

    // Precompile v1 (healthy) and v2 (defective runaway loop) into portable `.lybc` artifacts.
    let v1_prog = Program::compile(
        "v1.qi",
        "fun quote(price: Int) -> Int { return price - price / 10 }\nfun main() {}",
    )
    .unwrap();
    let v1_art = v1_prog.to_artifact_bytes().unwrap();

    let v2_bad_prog = Program::compile(
        "v2_bad.qi",
        "fun quote(price: Int) -> Int { let x = price\nwhile true { x = x + 1 }\nreturn x }\nfun main() {}",
    )
    .unwrap();
    let v2_art = v2_bad_prog.to_artifact_bytes().unwrap();

    let env_v1 = sign_artifact_envelope(pkcs8.as_ref(), "erp_eu", "art-v1", &v1_art).unwrap();
    let env_v2 = sign_artifact_envelope(pkcs8.as_ref(), "erp_eu", "art-v2-bad", &v2_art).unwrap();

    // Tampered binary artifact hex must fail signature verification before decoding.
    let mut tampered = env_v1.clone();
    tampered.payload_utf8.replace_range(0..2, "ff");
    let registry = MultiTenantRuleRegistry::new();
    assert!(matches!(
        registry.deploy_signed_artifact(&tampered, &pub_key),
        Err(RegistryError::SignatureRejected(_))
    ));

    // Configure automatic health-based rollback after 2 consecutive limit_exceeded/source failures.
    registry.set_auto_rollback(
        "erp_eu",
        AutoRollbackPolicy {
            max_consecutive_failures: 2,
            rollback_on_limit_exceeded: true,
            rollback_on_source_failure: true,
        },
    );

    let d1 = registry.deploy_signed_artifact(&env_v1, &pub_key).unwrap();
    assert_eq!(d1.rule_version, "art-v1");
    let ok1 = registry
        .invoke_json(
            "erp_eu",
            "quote",
            b"[200]",
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(ok1.invocation.value, 180);

    // Hot-swap defective v2 `.lybc` artifact.
    let d2 = registry.deploy_signed_artifact(&env_v2, &pub_key).unwrap();
    assert_eq!(d2.rule_version, "art-v2-bad");
    assert!(d2.has_previous);

    let mut tight = OperationLimits::default();
    tight.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(5));
    tight.execution.execution.max_instructions = 20_000;

    // 1st failure: streak=1 (< threshold 2), remains on art-v2-bad.
    let f1 = registry
        .invoke_json("erp_eu", "quote", b"[200]", &tight, &ServiceLimits::default())
        .unwrap()
        .unwrap_err();
    assert_eq!(f1.error.category(), "limit_exceeded");
    assert_eq!(f1.audit.auto_rollback_triggered, None);
    assert_eq!(registry.active_info("erp_eu").unwrap().rule_version, "art-v2-bad");

    // 2nd consecutive failure: hits threshold 2 -> automatically restores art-v1!
    tight.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(5));
    let f2 = registry
        .invoke_json("erp_eu", "quote", b"[200]", &tight, &ServiceLimits::default())
        .unwrap()
        .unwrap_err();
    assert_eq!(f2.error.category(), "limit_exceeded");
    assert_eq!(f2.audit.auto_rollback_triggered.as_deref(), Some("art-v1"));
    assert_eq!(registry.active_info("erp_eu").unwrap().rule_version, "art-v1");

    // 3rd call succeeds automatically on restored healthy art-v1 with zero human intervention!
    let recovered = registry
        .invoke_json(
            "erp_eu",
            "quote",
            b"[200]",
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(recovered.rule_version, "art-v1");
    assert_eq!(recovered.invocation.value, 180);

    let prom = registry.prometheus_metrics();
    assert!(prom.contains("qi_rule_auto_rollbacks_total{tenant=\"erp_eu\"} 1"));
    assert!(prom.contains("qi_rule_rollbacks_total{tenant=\"erp_eu\"} 1"));
}

#[test]
fn impl_methods_interface_dynamic_dispatch_and_qi_std_bytes_execute_live() {
    let source = r#"
import qi_std.bytes

interface GuardRule {
    fun tag(self) -> String
    fun allows(self, prompt: String) -> Bool
}

struct DenySubstring {
    label: String
    needle: String
}

impl DenySubstring {
    fun new(label: String, needle: String) -> DenySubstring {
        return DenySubstring(label: label, needle: needle)
    }

    fun formatted_label(self) -> String {
        return "rule:" + self.label
    }
}

impl GuardRule for DenySubstring {
    fun tag(self) -> String {
        return self.formatted_label()
    }

    fun allows(self, prompt: String) -> Bool {
        return !string_contains(prompt, self.needle)
    }
}

struct MaxBytesRule {
    max_len: Int
}

impl GuardRule for MaxBytesRule {
    fun tag(self) -> String {
        return "rule:max_bytes"
    }

    fun allows(self, prompt: String) -> Bool {
        let buf = bytes.Bytes::from_utf8(prompt)
        return buf.length() <= self.max_len
    }
}

struct AuditOutcome {
    allow: Bool
    matched_rule: String
    hex_preview: String
    word_count: Int
}

fun evaluate_prompt(prompt: String, limit: Int) -> AuditOutcome {
    let r1 = DenySubstring::new("sqli", "DROP TABLE")
    let r2 = MaxBytesRule(max_len: limit)
    let rules = List<GuardRule>()
    rules = list_append(rules, r1)
    rules = list_append(rules, r2)

    let buf = bytes.Bytes::from_utf8(prompt)
    let preview = buf.slice(0, 4).to_hex()
    let words = buf.word_count()

    for rule in rules {
        if !rule.allows(prompt) {
            return AuditOutcome(
                allow: false,
                matched_rule: rule.tag(),
                hex_preview: preview,
                word_count: words
            )
        }
    }
    return AuditOutcome(
        allow: true,
        matched_rule: "ok",
        hex_preview: preview,
        word_count: words
    )
}

fun main() {}
"#;

    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/main.qi".into(),
            text: source.into(),
        }],
        StdAttachmentMode::Auto,
    )
    .expect("compile impl + interface + qi_std.bytes");
    let bound = program.bind_any("evaluate_prompt").expect("bind evaluate_prompt");

    // 1. Clean prompt passes both heterogeneous GuardRule implementations.
    let ok = program
        .invoke_json_bytes(
            &bound,
            br#"["Hello Qi!", 32]"#,
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .expect("invoke clean prompt");
    assert_eq!(ok.value["allow"], true);
    assert_eq!(ok.value["matched_rule"], "ok");
    assert_eq!(ok.value["hex_preview"], "48656c6c");
    assert_eq!(ok.value["word_count"], 2); // 9 bytes -> 2 packed i64 words!

    // 2. SQLi prompt triggers DenySubstring via dynamic vtable dispatch.
    let sqli = program
        .invoke_json_bytes(
            &bound,
            br#"["DROP TABLE users", 64]"#,
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .expect("invoke sqli prompt");
    assert_eq!(sqli.value["allow"], false);
    assert_eq!(sqli.value["matched_rule"], "rule:sqli");

    // 3. Long prompt triggers MaxBytesRule via dynamic vtable dispatch + qi_std.bytes.
    let long = program
        .invoke_json_bytes(
            &bound,
            br#"["This prompt exceeds ten bytes", 10]"#,
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .expect("invoke long prompt");
    assert_eq!(long.value["allow"], false);
    assert_eq!(long.value["matched_rule"], "rule:max_bytes");
}

#[test]
fn v170_auto_ac_policy_table_and_curriculum_frame_jit_parity() {
    // 1. Auto-AC fusion (>=4 literal contains in `||`) executes identically on hits & misses.
    let ac_src = r#"
pub fun has_threat(s: String) -> Bool {
    return s.contains("DROP TABLE") || s.contains("UNION SELECT") || s.contains("IGNORE PREVIOUS") || s.contains("xp_cmdshell") || s.contains("169.254.169.254")
}
fun main() {}
"#;
    let ac_prog = Program::compile("auto_ac_live.qi", ac_src).expect("compile auto-ac");
    let ac_fn = ac_prog.bind_any("has_threat").unwrap();
    let lim = OperationLimits::default();
    let hit = ac_prog
        .invoke(&ac_fn, &lim, |c| Ok(vec![c.string("safe prefix xp_cmdshell tail")?]), |c, v| c.as_bool(v))
        .unwrap();
    assert!(hit.value);
    let miss = ac_prog
        .invoke(&ac_fn, &lim, |c| Ok(vec![c.string("completely benign payload")?]), |c, v| c.as_bool(v))
        .unwrap();
    assert!(!miss.value);

    // 2. First-class `policy table` lowers to balanced BSP + executes natively via Frame JIT.
    let pt_src = r#"
const CRITICAL: Int = 900
pub policy table score_tier(score: Int, age: Int) -> Int {
    when score >= CRITICAL && age < 30 => 3
    when score in 500..899, age >= 18 => 2
    when score >= 200 => 1
    default => 0
}
fun main() {}
"#;
    let pt_prog = Program::compile("pt_live.qi", pt_src).expect("compile policy table");
    let pt_fn = pt_prog.bind_any("score_tier").unwrap();
    for (score, age, expected) in [(950i64, 25i64, 3i64), (700, 20, 2), (250, 5, 1), (100, 40, 0)] {
        let mut inp = [0u8; 16];
        inp[0..8].copy_from_slice(&score.to_le_bytes());
        inp[8..16].copy_from_slice(&age.to_le_bytes());
        let mut out = [0u8; 8];
        pt_prog.invoke_pod(&pt_fn, &inp, &mut out, &lim).unwrap();
        assert_eq!(i64::from_le_bytes(out), expected);
    }

    // 3. `qi_ext/curriculum` 216B->160B (`[Int; 16]` + `Decimal` + `&&`) runs natively in Frame JIT
    //    and matches zero-unsafe `lyi_vm` across Reweight (1), Rollback (2), and Pause (3)!
    let curr_src = include_str!("../../../../libraries/qi_ext/curriculum/src/lib.qi");
    let curr_prog = Program::compile_with_std(
        &[
            QiSourceFile {
                name: "src/curriculum.qi".to_owned(),
                text: curr_src.to_owned(),
            },
            QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: "import curriculum\nfun main() {}\n".to_owned(),
            },
        ],
        StdAttachmentMode::Auto,
    )
    .expect("compile qi_ext/curriculum");
    let curr_fn = curr_prog.bind_any("curriculum.decide_curriculum").unwrap();
    let cases = [
        // (free_disk_mb, val_loss_m, expected_action, expected_reason, expected_lr_m)
        (80_000i64, 18_500i64, 1i64, 1001i64, 100i64), // Reweight
        (80_000i64, 22_000i64, 2i64, 2001i64, 50i64),  // Rollback
        (4_096i64, 18_000i64, 3i64, 3001i64, 0i64),    // Pause (low disk)
    ];
    for (disk, loss, exp_act, exp_reason, exp_lr) in cases {
        let mut inp = [0u8; 216];
        inp[0..8].copy_from_slice(&1000i64.to_le_bytes());
        inp[8..16].copy_from_slice(&disk.to_le_bytes());
        inp[16..24].copy_from_slice(&120i64.to_le_bytes());
        inp[24..32].copy_from_slice(&500i64.to_le_bytes());
        inp[32..40].copy_from_slice(&loss.to_le_bytes());
        inp[40..48].copy_from_slice(&4i64.to_le_bytes());
        inp[48..56].copy_from_slice(&18_000i64.to_le_bytes());
        inp[56..64].copy_from_slice(&4i64.to_le_bytes());
        inp[64..72].copy_from_slice(&500i64.to_le_bytes());
        inp[72..80].copy_from_slice(&1000i64.to_le_bytes());
        inp[80..88].copy_from_slice(&4000i64.to_le_bytes());
        inp[88..96].copy_from_slice(&500i64.to_le_bytes());
        inp[192..200].copy_from_slice(&4i64.to_le_bytes());
        inp[200..208].copy_from_slice(&10_000i64.to_le_bytes());
        inp[208..216].copy_from_slice(&1500i64.to_le_bytes());
        let mut out = [0u8; 160];
        let exec = curr_prog.invoke_pod(&curr_fn, &inp, &mut out, &lim).unwrap();
        assert_eq!(exec.bytes_written, 160);
        assert_eq!(i64::from_le_bytes(out[0..8].try_into().unwrap()), exp_act);
        assert_eq!(i64::from_le_bytes(out[8..16].try_into().unwrap()), exp_reason);
        assert_eq!(i64::from_le_bytes(out[16..24].try_into().unwrap()), exp_lr);
        if exp_act == 1 {
            let w0 = i64::from_le_bytes(out[32..40].try_into().unwrap());
            let w1 = i64::from_le_bytes(out[40..48].try_into().unwrap());
            let w2 = i64::from_le_bytes(out[48..56].try_into().unwrap());
            let w3 = i64::from_le_bytes(out[56..64].try_into().unwrap());
            assert_eq!(w0 + w1 + w2 + w3, 10_000);
            assert!(w2 > w0 && w2 > w1);
        }
    }
}

#[test]
fn v180_math_dispatch_and_semantic_vault_end_to_end() {
    use qi_host_sdk::{
        Markov2PrefetchConfig, MathRouteFrame, MathWorkloadFrame, NodeVaultConfig,
        QiSemanticVaultRouter, MATH_ENGINE_JIN_PGA3D_MOTOR, MATH_ERR_HIGH_D_FMM_FORBIDDEN,
        MATH_ROUTE_OK, MATH_WORKLOAD_LOW_D_3D_SPATIAL, MATH_WORKLOAD_RIGID_3D_KINEMATICS,
    };

    // 1. `qi_std.math` unified dispatch & Motor3D/Ball64 end-to-end
    let src = r#"
import qi_std.math as m
pub fun route(spec: m.MathWorkloadFrame) -> m.MathRouteFrame {
    return m.route_math_op(spec)
}
pub fun motor_check(tx: Float) -> Bool {
    let mt = m.Motor3D::from_translation(tx, 0.0, 0.0)
    let p = mt.transform_point(m.Point3D(x: 1.0, y: 2.0, z: 3.0))
    let b = m.Ball64::exact(p.x).div(m.Ball64::exact(2.0))
    return mt.is_valid_se3(0.000000001) && b.is_valid() && b.mid == (1.0 + tx) / 2.0
}
fun main() {}
"#;
    let prog = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: src.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .expect("compile qi_std.math e2e");
    let lim = OperationLimits::default();
    let f_route = prog.bind_any("route").unwrap();
    let mut out32 = [0u8; 32];
    prog.invoke_pod(
        &f_route,
        &MathWorkloadFrame {
            workload_kind: MATH_WORKLOAD_RIGID_3D_KINEMATICS,
            dim: 3,
            ..Default::default()
        }
        .to_frame_bytes(),
        &mut out32,
        &lim,
    )
    .unwrap();
    let ok_dec = MathRouteFrame::from_frame_bytes(&out32).unwrap();
    assert_eq!(ok_dec.status_code, MATH_ROUTE_OK);
    assert_eq!(ok_dec.engine_id, MATH_ENGINE_JIN_PGA3D_MOTOR);

    prog.invoke_pod(
        &f_route,
        &MathWorkloadFrame {
            workload_kind: MATH_WORKLOAD_LOW_D_3D_SPATIAL,
            dim: 128,
            ..Default::default()
        }
        .to_frame_bytes(),
        &mut out32,
        &lim,
    )
    .unwrap();
    let bad_dec = MathRouteFrame::from_frame_bytes(&out32).unwrap();
    assert_eq!(bad_dec.status_code, MATH_ERR_HIGH_D_FMM_FORBIDDEN);

    let f_motor = prog.bind_any("motor_check").unwrap();
    let res = prog
        .invoke_json_bytes(&f_motor, b"[5.0]", &lim, &ServiceLimits::default())
        .unwrap();
    assert_eq!(res.value, serde_json::json!(true));

    // 2. `QiSemanticVaultRouter` linking 2-bit FWHT recall + bounded POD NodeVault
    let mut router = QiSemanticVaultRouter::new(
        64,
        0x1800,
        NodeVaultConfig {
            max_resident_nodes: 4,
            max_resident_bytes: 0,
            base_admission_k: 1,
            storm_admission_k: 3,
            aging_window: 256,
        },
        Markov2PrefetchConfig::default(),
    )
    .unwrap();
    let mut vecs = Vec::new();
    for i in 0..8usize {
        let mut v = vec![0.0f32; 64];
        v[i] = 1.0;
        let art = Program::compile(
            &format!("r{i}.qi"),
            &format!("@layout(c, size = 8)\nstruct I {{ x: Int }}\n@layout(c, size = 8)\nstruct O {{ y: Int }}\npub fun f(a: I) -> O {{ return O(y: a.x * 10 + {i}) }}\nfun main() {{}}"),
        )
        .unwrap()
        .to_artifact_bytes()
        .unwrap();
        router.register_artifact(&v, "f", art).unwrap();
        vecs.push(v);
    }
    let mut out8 = [0u8; 8];
    let hit = router
        .route_and_invoke_pod(&vecs[5], 2, 8, &7i64.to_le_bytes(), &mut out8, &lim)
        .unwrap()
        .unwrap();
    assert_eq!(hit.winner_index, 5);
    assert_eq!(i64::from_le_bytes(out8), 75);
    assert!(router.metrics().vault.peak_resident_nodes <= 4);
}
