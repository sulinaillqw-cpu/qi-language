#![forbid(unsafe_code)]

//! Live compile + execution proof for `qi bindgen --lang rust-bridge` (v2.0-M1).
//!
//! Directly includes the auto-generated `examples/psr_typed_workflow_v2/psr_planner_qi_host_bridge.rs`
//! (ZERO manual edits!) and exercises BOTH:
//!   - `QI_BIN_ABI_V1` strongly-typed `SceneSnapshot -> ScenePlan` (enums + structs + `Vec<WorkflowStep>`, ZERO JSON!)
//!   - `QI_JIN_POD_ABI_V1` nanosecond `@layout(c)` `BrushStrokePod -> BrushEvalPod`
//!   - Unified `.qicart` v2 Ed25519 signature verification, anti-rollback, least-privilege permissions,
//!     and automatic host/cartridge limit clamping.

#[path = "../../../examples/psr_typed_workflow_v2/psr_planner_qi_host_bridge.rs"]
mod psr_bridge;

#[path = "../../../examples/psr_typed_workflow_v2/psr_liucheng_v2_qi_host_bridge.rs"]
mod psr_liucheng_v2_bridge;

use psr_bridge::{
    BrushStrokePod, CreativeDomain, PsrPlannerBridge, SceneSnapshot, StepAction,
};
use qi_host_sdk::{
    cartridge_v2::{
        generate_ed25519_keypair, pack_qicart_v2, QicartBuildMeta, QicartVerifyPolicy,
    },
    OperationLimits, Program, QiSourceFile, StdAttachmentMode,
};

#[test]
fn generated_psr_rust_bridge_compiles_and_executes_qicart_v2_bin_and_pod_zero_json() {
    let psr_src = include_str!("../../../examples/psr_typed_workflow_v2/psr_scene_planner.qi");
    let prog = Program::compile_with_std(
        &[QiSourceFile {
            name: "psr_scene_planner.qi".to_owned(),
            text: psr_src.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .expect("compile psr_scene_planner.qi");

    let (pkcs8, pub_hex, key_id) = generate_ed25519_keypair().expect("ed25519 keygen");
    let meta = QicartBuildMeta {
        id: "psr.scene.planner".to_owned(),
        name: "PSR 6-Domain Planner".to_owned(),
        author: "PSR Studio".to_owned(),
        version: "2.0.0".to_owned(),
        version_seq: 7,
        domain: "psr-creative".to_owned(),
        description: "Typed 6-domain creative workflow planner + brush POD".to_owned(),
        tags: vec!["psr".to_owned(), "typed".to_owned()],
        permissions: vec![
            "modeling".to_owned(),
            "photo".to_owned(),
            "vector".to_owned(),
            "audio".to_owned(),
            "video".to_owned(),
            "animation".to_owned(),
        ],
        entry_function: "plan_scene".to_owned(),
        max_instructions: 300_000,
        timeout_ms: 100,
        abi: "dual".to_owned(),
    };
    let cart = pack_qicart_v2(&meta, &prog, &pkcs8).expect("pack .qicart v2");

    // Verify rejection on unauthorized permission or rollback or revoked key
    let bad_perm = PsrPlannerBridge::from_qicart_v2(
        &cart,
        &QicartVerifyPolicy {
            trusted_public_keys_hex: vec![pub_hex.clone()],
            min_version_seq: 7,
            allowed_permissions: Some(vec!["modeling".to_owned()]),
            ..Default::default()
        },
    );
    assert!(bad_perm.is_err(), "unauthorized permission must be rejected");

    let bad_seq = PsrPlannerBridge::from_qicart_v2(
        &cart,
        &QicartVerifyPolicy {
            trusted_public_keys_hex: vec![pub_hex.clone()],
            min_version_seq: 8,
            ..Default::default()
        },
    );
    assert!(bad_seq.is_err(), "rollback version_seq must be rejected");

    let bad_revoked = PsrPlannerBridge::from_qicart_v2(
        &cart,
        &QicartVerifyPolicy {
            trusted_public_keys_hex: vec![pub_hex.clone()],
            revoked_key_ids: vec![key_id],
            ..Default::default()
        },
    );
    assert!(bad_revoked.is_err(), "revoked key must be rejected");

    // Valid load from signed .qicart v2
    let bridge = PsrPlannerBridge::from_qicart_v2(
        &cart,
        &QicartVerifyPolicy {
            trusted_public_keys_hex: vec![pub_hex],
            min_version_seq: 7,
            allowed_permissions: Some(vec![
                "modeling".to_owned(),
                "photo".to_owned(),
                "vector".to_owned(),
                "audio".to_owned(),
                "video".to_owned(),
                "animation".to_owned(),
            ]),
            ..Default::default()
        },
    )
    .expect("verified .qicart v2 bridge load");
    assert_eq!(bridge.cartridge_manifest().unwrap().id, "psr.scene.planner");

    let limits = OperationLimits::default();

    // 1. Photo domain (QI_BIN_ABI_V1, zero JSON strings!)
    let photo_plan = bridge
        .plan_scene(
            &SceneSnapshot {
                domain: CreativeDomain::Photo,
                asset_name: "hero_portrait.raw".to_owned(),
                poly_count: 0,
                exposure_ev: -1.25,
                noise_floor_db: -48.0,
                target_fps: 60,
                allow_destructive: false,
            },
            &limits,
        )
        .expect("photo plan_scene");
    assert!(photo_plan.accepted);
    assert_eq!(photo_plan.estimated_cost_ms, 9);
    assert_eq!(photo_plan.steps.len(), 2);
    assert_eq!(photo_plan.steps[0].action, StepAction::AutoExposure);
    assert!((photo_plan.steps[0].intensity - 1.25).abs() < 1e-9);
    assert_eq!(photo_plan.steps[1].action, StepAction::ColorGrade);

    // 2. Modeling domain with destructive subdivide allowed
    let mod_plan = bridge
        .plan_scene(
            &SceneSnapshot {
                domain: CreativeDomain::Modeling,
                asset_name: "mech_arm.mesh".to_owned(),
                poly_count: 120_000,
                exposure_ev: 0.0,
                noise_floor_db: -60.0,
                target_fps: 60,
                allow_destructive: true,
            },
            &limits,
        )
        .expect("modeling plan_scene");
    assert!(mod_plan.accepted);
    assert_eq!(mod_plan.steps.len(), 2);
    assert_eq!(mod_plan.steps[0].action, StepAction::Subdivide);
    assert!(mod_plan.steps[0].destructive);
    assert_eq!(mod_plan.steps[1].action, StepAction::SculptSmooth);

    // 3. Video domain rejects invalid FPS cleanly
    let bad_vid = bridge
        .plan_scene(
            &SceneSnapshot {
                domain: CreativeDomain::Video,
                asset_name: "clip_01.mov".to_owned(),
                poly_count: 0,
                exposure_ev: 0.0,
                noise_floor_db: -40.0,
                target_fps: 999,
                allow_destructive: false,
            },
            &limits,
        )
        .expect("video plan_scene");
    assert!(!bad_vid.accepted);
    assert!(bad_vid.steps.is_empty());

    // 4. Coexisting nanosecond POD fast path (QI_JIN_POD_ABI_V1: 32B in -> 24B out)
    let brush = bridge
        .eval_brush_pod(
            &BrushStrokePod {
                pressure: 0.8,
                velocity: 20.0,
                radius_px: 40.0,
                hardness: 0.5,
            },
            &limits,
        )
        .expect("eval_brush_pod");
    // eff_r = 40 * (0.25 + 0.75 * 0.8) = 34.0
    // damp = 1 / (1 + 20 * 0.05) = 0.5; eff_op = (0.1 + 0.72) * 0.5 = 0.41
    // spacing = 34.0 * (0.12 + 0.04) = 5.44
    assert!((brush.effective_radius - 34.0).abs() < 1e-9);
    assert!((brush.effective_opacity - 0.41).abs() < 1e-9);
    assert!((brush.spacing_px - 5.44).abs() < 1e-9);

    // 5. Generic Result<ScenePlan, String> + Option<String> + Map<String, Float> (v2.0-M2!)
    let checked_ok = bridge
        .plan_scene_checked(
            &SceneSnapshot {
                domain: CreativeDomain::Photo,
                asset_name: "studio_raw.dng".to_owned(),
                poly_count: 0,
                exposure_ev: -0.5,
                noise_floor_db: -52.0,
                target_fps: 60,
                allow_destructive: false,
            },
            &Some("filmic_pro".to_owned()),
            &vec![("intensity".to_owned(), 1.75)],
            &limits,
        )
        .expect("wire call plan_scene_checked")
        .expect("Ok(ScenePlan)");
    assert!(checked_ok.summary.contains("[preset=filmic_pro]"));
    assert!((checked_ok.steps[0].intensity - 1.75).abs() < 1e-9);

    let checked_err = bridge
        .plan_scene_checked(
            &SceneSnapshot {
                domain: CreativeDomain::Photo,
                asset_name: String::new(),
                poly_count: 0,
                exposure_ev: 0.0,
                noise_floor_db: -50.0,
                target_fps: 60,
                allow_destructive: false,
            },
            &None,
            &Vec::new(),
            &limits,
        )
        .expect("wire call plan_scene_checked Err");
    assert!(
        checked_err.is_err(),
        "empty asset_name must return Result::Err"
    );
}

#[test]
#[ignore]
fn bench_v20_m1_release_metrics() {
    use qi_host_sdk::{
        agent_loop::{run_agent_heal_and_pack, AgentLoopRequest, AgentShadowCase},
        cartridge_v2::verify_qicart_v2,
        services::ServiceLimits,
        OperationUsage,
    };
    use serde_json::json;
    use std::time::Instant;

    let psr_src = include_str!("../../../examples/psr_typed_workflow_v2/psr_scene_planner.qi");
    let prog = Program::compile_with_std(
        &[QiSourceFile {
            name: "psr_scene_planner.qi".to_owned(),
            text: psr_src.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .unwrap();
    let (pkcs8, pub_hex, _) = generate_ed25519_keypair().unwrap();
    let meta = QicartBuildMeta {
        id: "psr.scene.planner".to_owned(),
        name: "PSR 6-Domain Planner".to_owned(),
        author: "PSR Studio".to_owned(),
        version: "2.0.0".to_owned(),
        version_seq: 1,
        domain: "psr-creative".to_owned(),
        description: "Bench".to_owned(),
        tags: vec!["psr".to_owned()],
        permissions: vec!["modeling".to_owned(), "photo".to_owned()],
        entry_function: "plan_scene".to_owned(),
        max_instructions: 300_000,
        timeout_ms: 100,
        abi: "dual".to_owned(),
    };
    let cart = pack_qicart_v2(&meta, &prog, &pkcs8).unwrap();
    let policy = QicartVerifyPolicy {
        trusted_public_keys_hex: vec![pub_hex],
        min_version_seq: 1,
        allowed_permissions: Some(vec!["modeling".to_owned(), "photo".to_owned()]),
        ..Default::default()
    };

    let bridge = PsrPlannerBridge::from_qicart_v2(&cart, &policy).unwrap();
    let limits = OperationLimits::default();
    let svc_limits = ServiceLimits::default();
    let fn_plan = prog.bind_any("plan_scene").unwrap();

    let snap = SceneSnapshot {
        domain: CreativeDomain::Photo,
        asset_name: "hero_portrait.raw".to_owned(),
        poly_count: 0,
        exposure_ev: -1.25,
        noise_floor_db: -48.0,
        target_fps: 60,
        allow_destructive: false,
    };
    let snap_json_args = json!([{
        "domain": "Photo",
        "asset_name": "hero_portrait.raw",
        "poly_count": 0,
        "exposure_ev": -1.25,
        "noise_floor_db": -48.0,
        "target_fps": 60,
        "allow_destructive": false
    }]);
    let stroke = BrushStrokePod {
        pressure: 0.8,
        velocity: 20.0,
        radius_px: 40.0,
        hardness: 0.5,
    };

    // Warmup
    for _ in 0..200 {
        let _ = bridge.plan_scene(&snap, &limits).unwrap();
        let _ = prog
            .invoke_json_value(&fn_plan, &snap_json_args, &limits, &svc_limits, Instant::now(), OperationUsage::default())
            .unwrap();
        let _ = bridge.eval_brush_pod(&stroke, &limits).unwrap();
    }

    // 1. Legacy JSON vs New Zero-JSON rust-bridge (QI_BIN_ABI_V1) on PSR plan_scene
    let iters_bin = 10_000usize;
    let t_json = Instant::now();
    for _ in 0..iters_bin {
        let r = prog
            .invoke_json_value(&fn_plan, &snap_json_args, &limits, &svc_limits, Instant::now(), OperationUsage::default())
            .unwrap();
        assert_eq!(r.value["accepted"], true);
    }
    let dt_json = t_json.elapsed().as_secs_f64();

    let t_bin = Instant::now();
    for _ in 0..iters_bin {
        let r = bridge.plan_scene(&snap, &limits).unwrap();
        assert!(r.accepted);
    }
    let dt_bin = t_bin.elapsed().as_secs_f64();

    // 2. Coexisting POD JIT eval_brush_pod (QI_JIN_POD_ABI_V1)
    let iters_pod = 200_000usize;
    let t_pod = Instant::now();
    for _ in 0..iters_pod {
        let r = bridge.eval_brush_pod(&stroke, &limits).unwrap();
        assert!(r.effective_radius > 0.0);
    }
    let dt_pod = t_pod.elapsed().as_secs_f64();

    // 3. .qicart v2 Ed25519 verify-only & verify+load
    let iters_ver = 1_000usize;
    let t_ver = Instant::now();
    for _ in 0..iters_ver {
        let v = verify_qicart_v2(&cart, &policy).unwrap();
        assert_eq!(v.manifest.version_seq, 1);
    }
    let dt_ver = t_ver.elapsed().as_secs_f64();

    let iters_load = 500usize;
    let t_load = Instant::now();
    for _ in 0..iters_load {
        let b = PsrPlannerBridge::from_qicart_v2(&cart, &policy).unwrap();
        assert!(b.cartridge_manifest().is_some());
    }
    let dt_load = t_load.elapsed().as_secs_f64();

    // 4. AgentLoop end-to-end (dirty LLM auto-heal + Shadow dry-run + Ed25519 .qicart v2 seal)
    let dirty_llm = "```qi\npub fn calc_fee(a: Int, b: Int) -> String {\n    var da = decimal.unwrap_or(decimal.from_cents(a), decimal.Decimal(mantissa: 0, scale: 2));\n    var db = decimal.unwrap_or(decimal.from_cents(b), decimal.Decimal(mantissa: 0, scale: 2));\n    return decimal.add_or(da, db, decimal.Decimal(mantissa: 0, scale: 2)).format();\n}\n```";
    let agent_req = AgentLoopRequest {
        source: dirty_llm.to_owned(),
        entry_function: "calc_fee".to_owned(),
        max_heal_rounds: 4,
        shadow_cases: vec![AgentShadowCase {
            label: "cents".to_owned(),
            args: json!([10, 20]),
            expect_ok: true,
        }],
        max_instructions: 200_000,
        timeout_ms: 500,
        baseline_program: None,
        cartridge_meta: Some(QicartBuildMeta {
            id: "bench.agent.fee".to_owned(),
            name: "Bench Fee".to_owned(),
            author: "Agent".to_owned(),
            version: "2.0.0".to_owned(),
            version_seq: 1,
            domain: "finance".to_owned(),
            description: String::new(),
            tags: vec![],
            permissions: vec!["decimal".to_owned()],
            entry_function: "calc_fee".to_owned(),
            max_instructions: 200_000,
            timeout_ms: 200,
            abi: "QI_BIN_ABI_V1".to_owned(),
        }),
        sign_pkcs8: Some(pkcs8),
    };
    let _ = run_agent_heal_and_pack(&agent_req); // warmup
    let iters_agent = 20usize;
    let t_agent = Instant::now();
    for _ in 0..iters_agent {
        let rep = run_agent_heal_and_pack(&agent_req);
        assert!(rep.ok);
    }
    let dt_agent = t_agent.elapsed().as_secs_f64();

    println!(
        "BENCH_V20_M1 plan_scene_json_us={:.2} plan_scene_json_rps={:.0} plan_scene_bin_us={:.2} plan_scene_bin_rps={:.0} speedup={:.2}x",
        dt_json * 1e6 / iters_bin as f64,
        iters_bin as f64 / dt_json,
        dt_bin * 1e6 / iters_bin as f64,
        iters_bin as f64 / dt_bin,
        dt_json / dt_bin
    );
    println!(
        "BENCH_V20_M1 eval_brush_pod_ns={:.1} eval_brush_pod_rps={:.0}",
        dt_pod * 1e9 / iters_pod as f64,
        iters_pod as f64 / dt_pod
    );
    println!(
        "BENCH_V20_M1 qicart_v2_verify_us={:.2} qicart_v2_verify_load_us={:.2}",
        dt_ver * 1e6 / iters_ver as f64,
        dt_load * 1e6 / iters_load as f64
    );
    println!(
        "BENCH_V20_M1 agent_loop_e2e_ms={:.2}",
        dt_agent * 1e3 / iters_agent as f64
    );
}

#[test]
fn psr_liucheng_v2_dropin_generic_bridge_replaces_bitpacking_zero_unsafe() {
    use psr_liucheng_v2_bridge::{LightingRig, PsrLiuchengV2Bridge, RgbaColor};

    let src = include_str!("../../../examples/psr_typed_workflow_v2/psr_liucheng_dropin.qi");
    let bridge = PsrLiuchengV2Bridge::from_source(src).expect("bind PsrLiuchengV2Bridge");
    let limits = OperationLimits::default();

    // 1. Native Result<RgbaColor, String> replacing `r*16777216+...` bit-packing & `-1` sentinel
    let ok_rgba = bridge
        .validate_fill_rgba(255, 128, 64, 255, &limits)
        .expect("call validate_fill_rgba");
    assert_eq!(
        ok_rgba,
        Ok(RgbaColor {
            r: 255,
            g: 128,
            b: 64,
            a: 255
        })
    );
    let err_rgba = bridge
        .validate_fill_rgba(300, 0, 0, 255, &limits)
        .expect("call invalid rgba");
    assert!(err_rgba.is_err());

    // 2. Native Map<String, Int> overrides + Result<GlowParams, String>
    let glow = bridge
        .validate_glow(
            500,
            1000,
            &vec![("threshold".to_owned(), 750), ("intensity".to_owned(), 4200)],
            &limits,
        )
        .expect("call validate_glow")
        .expect("valid glow");
    assert_eq!(glow.threshold_permille, 750);
    assert_eq!(glow.intensity_permille, 4200);

    // 3. Native Option<String> preset override + Result<GradientPreset, String>
    let g_def = bridge
        .validate_gradient(&None, 90, &limits)
        .expect("call default gradient")
        .expect("valid default gradient");
    assert_eq!(g_def.preset_name, "studio_soft");
    assert_eq!(g_def.angle_deg, 90);
    let g_custom = bridge
        .validate_gradient(&Some("cinema_sunset".to_owned()), 180, &limits)
        .expect("call custom gradient")
        .expect("valid custom gradient");
    assert_eq!(g_custom.preset_name, "cinema_sunset");

    // 4. Native Result<LightingRig, String> typed enum
    let rig = bridge
        .select_lighting_rig(2, &limits)
        .expect("call select_lighting_rig");
    assert_eq!(rig, Ok(LightingRig::RimDramatic));
    let bad_rig = bridge
        .select_lighting_rig(99, &limits)
        .expect("call invalid lighting rig");
    assert!(bad_rig.is_err());
}
