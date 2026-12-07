use std::{sync::Arc, thread, time::{Duration, Instant}};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    governance::{sign_rule_envelope, MultiTenantRuleRegistry, RegistryError},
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
