use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    services::ServiceLimits, CapabilityBudget, CapabilityError, CapabilityGateway,
    CapabilityHandler, CapabilityTranscript, CapabilityUsage, JinBridge, JinKernelAbiVersion,
    JinKernelInvoker, JinKernelSpec, OperationLimits, Program, StdAttachmentMode,
};
use serde_json::{json, Value};

struct CountingEchoCapability {
    live_calls: Arc<AtomicUsize>,
}

impl CapabilityHandler for CountingEchoCapability {
    fn name(&self) -> &str {
        "kv.lookup"
    }

    fn description(&self) -> &str {
        "Read-only metered KV lookup capability"
    }

    fn invoke(
        &self,
        request: &Value,
        _limits: &OperationLimits,
    ) -> Result<Value, CapabilityError> {
        self.live_calls.fetch_add(1, Ordering::SeqCst);
        let key = request
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("missing");
        Ok(json!({
            "key": key,
            "tier": if key == "vip-user" { "enterprise" } else { "standard" },
            "limit_cents": if key == "vip-user" { 500_000 } else { 10_000 },
        }))
    }
}

struct SumSquaresJinKernel {
    spec: JinKernelSpec,
    live_calls: Arc<AtomicUsize>,
}

impl JinKernelInvoker for SumSquaresJinKernel {
    fn spec(&self) -> &JinKernelSpec {
        &self.spec
    }

    fn execute(
        &self,
        input: &[u8],
        limits: &OperationLimits,
    ) -> Result<Vec<u8>, CapabilityError> {
        if limits.execution.execution.cancellation.is_cancelled() {
            return Err(CapabilityError::Cancelled);
        }
        self.live_calls.fetch_add(1, Ordering::SeqCst);
        if input.len() % 8 != 0 {
            return Err(CapabilityError::InvalidPayload {
                message: "expected little-endian i64 slice".to_owned(),
            });
        }
        let mut acc: i64 = 0;
        for chunk in input.chunks_exact(8) {
            let v = i64::from_le_bytes(chunk.try_into().unwrap());
            acc = acc
                .checked_add(v.checked_mul(v).ok_or_else(|| CapabilityError::HandlerFailed {
                    code: "JIN_OVERFLOW".to_owned(),
                    message: "square overflow".to_owned(),
                })?)
                .ok_or_else(|| CapabilityError::HandlerFailed {
                    code: "JIN_OVERFLOW".to_owned(),
                    message: "accumulator overflow".to_owned(),
                })?;
        }
        Ok(acc.to_le_bytes().to_vec())
    }
}

#[test]
fn capability_gateway_enforces_default_deny_budgets_cancellation_and_offline_replay() {
    let live_calls = Arc::new(AtomicUsize::new(0));
    let mut rec_gateway = CapabilityGateway::new_recording();
    rec_gateway.register(CountingEchoCapability {
        live_calls: live_calls.clone(),
    });
    rec_gateway.set_allowlist(["kv.lookup"]);

    let limits = OperationLimits::default();
    let budget = CapabilityBudget {
        max_calls: 2,
        max_request_bytes: 128,
        max_total_request_bytes: 256,
        max_response_bytes: 256,
        max_total_response_bytes: 512,
    };
    let mut usage = CapabilityUsage::default();

    // 1. Default-deny rejects unregistered/unlisted capability.
    let denied = rec_gateway
        .invoke("net.raw_socket", &json!({}), &limits, &budget, &mut usage)
        .unwrap_err();
    assert_eq!(denied.code(), "CAP_NOT_AUTHORIZED");
    assert_eq!(usage.denied_calls, 1);

    // 2. Oversized request rejected before invoking live handler.
    let huge = json!({"key": "x".repeat(256)});
    let too_big = rec_gateway
        .invoke("kv.lookup", &huge, &limits, &budget, &mut usage)
        .unwrap_err();
    assert_eq!(too_big.code(), "CAP_BUDGET_EXCEEDED");
    assert_eq!(live_calls.load(Ordering::SeqCst), 0);

    // 3. Two valid calls succeed and are recorded.
    let r1 = rec_gateway
        .invoke("kv.lookup", &json!({"key": "vip-user"}), &limits, &budget, &mut usage)
        .unwrap();
    let r2 = rec_gateway
        .invoke("kv.lookup", &json!({"key": "guest"}), &limits, &budget, &mut usage)
        .unwrap();
    assert_eq!(r1["tier"], "enterprise");
    assert_eq!(r2["tier"], "standard");
    assert_eq!(usage.calls, 2);
    assert_eq!(live_calls.load(Ordering::SeqCst), 2);

    // 4. Third call hits max_calls budget cap cleanly.
    let over_calls = rec_gateway
        .invoke("kv.lookup", &json!({"key": "extra"}), &limits, &budget, &mut usage)
        .unwrap_err();
    assert_eq!(over_calls.code(), "CAP_BUDGET_EXCEEDED");

    // 5. Serialize transcript -> deserialize -> 100% offline replay with ZERO live handler calls!
    let transcript_json = rec_gateway.snapshot_transcript().to_json_pretty().unwrap();
    let loaded = CapabilityTranscript::from_json(&transcript_json).unwrap();
    let replay_gateway = CapabilityGateway::from_transcript(loaded);
    let mut replay_usage = CapabilityUsage::default();

    let rr1 = replay_gateway
        .invoke("kv.lookup", &json!({"key": "vip-user"}), &limits, &budget, &mut replay_usage)
        .unwrap();
    let rr2 = replay_gateway
        .invoke("kv.lookup", &json!({"key": "guest"}), &limits, &budget, &mut replay_usage)
        .unwrap();
    assert_eq!(rr1, r1);
    assert_eq!(rr2, r2);
    assert_eq!(replay_usage.replayed_calls, 2);
    assert_eq!(replay_gateway.replay_remaining(), 0);
    // Live handler counter MUST NOT increase during replay!
    assert_eq!(live_calls.load(Ordering::SeqCst), 2);

    // 6. Shared CancellationToken and expired deadline abort immediately.
    let cancelled_limits = OperationLimits::default();
    cancelled_limits.execution.execution.cancellation.cancel();
    let cancel_err = rec_gateway
        .invoke(
            "kv.lookup",
            &json!({"key": "vip-user"}),
            &cancelled_limits,
            &CapabilityBudget::default(),
            &mut CapabilityUsage::default(),
        )
        .unwrap_err();
    assert_eq!(cancel_err, CapabilityError::Cancelled);

    let mut expired_limits = OperationLimits::default();
    expired_limits.execution.execution.deadline = Some(Instant::now() - Duration::from_millis(1));
    let deadline_err = rec_gateway
        .invoke(
            "kv.lookup",
            &json!({"key": "vip-user"}),
            &expired_limits,
            &CapabilityBudget::default(),
            &mut CapabilityUsage::default(),
        )
        .unwrap_err();
    assert_eq!(deadline_err, CapabilityError::DeadlineExceeded);
}

#[test]
fn qi_policy_to_jin_native_kernel_pipeline_supports_budgets_and_deterministic_replay() {
    // End-to-end synergy test:
    // 1. Qi pure policy validates human/user request & determines if Jin kernel may run.
    // 2. JinBridge executes metered native kernel under the SAME CancellationToken/deadline.
    // 3. Qi pure post-validator checks Jin output & formats final human decision.
    // 4. Entire pipeline replays 100% deterministically offline from transcript!
    let qi_source = r#"
        fun preflight(count: Int, max_allowed: Int) -> Bool {
            return count > 0 && count <= max_allowed
        }

        fun post_classify(sum_sq: Int, threshold: Int) -> String {
            if sum_sq >= threshold {
                return "HIGH_ENERGY:" + int_to_string(sum_sq)
            }
            return "NORMAL:" + int_to_string(sum_sq)
        }

        fun main() {}
    "#;
    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: qi_source.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .unwrap();
    let preflight_fn = program.bind_any("preflight").unwrap();
    let post_fn = program.bind_any("post_classify").unwrap();

    let jin_calls = Arc::new(AtomicUsize::new(0));
    let mut rec_gateway = CapabilityGateway::new_recording();
    JinBridge::register(
        &mut rec_gateway,
        SumSquaresJinKernel {
            spec: JinKernelSpec {
                name: "simd.sum_squares_i64".to_owned(),
                description: "Jin vectorized i64 sum-of-squares kernel".to_owned(),
                abi_version: JinKernelAbiVersion::V1,
                max_input_bytes: 1024,
                max_output_bytes: 64,
                deterministic: true,
                supports_cancellation: true,
            },
            live_calls: jin_calls.clone(),
        },
    );

    let run_pipeline = |gateway: &CapabilityGateway, values: &[i64]| -> String {
        let limits = OperationLimits::default();
        let svc = ServiceLimits::default();
        let cap_budget = CapabilityBudget::default();
        let mut cap_usage = CapabilityUsage::default();

        // Step A: Qi preflight policy
        let allowed = program
            .invoke_json_bytes(
                &preflight_fn,
                json!([values.len() as i64, 16]).to_string().as_bytes(),
                &limits,
                &svc,
            )
            .unwrap()
            .value
            .as_bool()
            .unwrap();
        assert!(allowed);

        // Step B: Jin kernel via metered JinBridge
        let mut payload = Vec::with_capacity(values.len() * 8);
        for &v in values {
            payload.extend_from_slice(&v.to_le_bytes());
        }
        let jin_res = JinBridge::invoke_kernel(
            gateway,
            "simd.sum_squares_i64",
            JinKernelAbiVersion::V1,
            &payload,
            &limits,
            &cap_budget,
            &mut cap_usage,
        )
        .unwrap();
        let sum_sq = i64::from_le_bytes(jin_res.output_bytes.try_into().unwrap());

        // Step C: Qi post-validation & human-facing decision
        program
            .invoke_json_bytes(
                &post_fn,
                json!([sum_sq, 50]).to_string().as_bytes(),
                &limits,
                &svc,
            )
            .unwrap()
            .value
            .as_str()
            .unwrap()
            .to_owned()
    };

    // Live run (3^2 + 4^2 + 5^2 = 50 -> HIGH_ENERGY:50)
    let live_out = run_pipeline(&rec_gateway, &[3, 4, 5]);
    assert_eq!(live_out, "HIGH_ENERGY:50");
    assert_eq!(jin_calls.load(Ordering::SeqCst), 1);

    // Offline replay produces byte-identical decision with ZERO live Jin kernel calls!
    let replay_gw = CapabilityGateway::from_transcript(rec_gateway.snapshot_transcript());
    let replay_out = run_pipeline(&replay_gw, &[3, 4, 5]);
    assert_eq!(replay_out, live_out);
    assert_eq!(jin_calls.load(Ordering::SeqCst), 1);
    assert_eq!(replay_gw.replay_remaining(), 0);
}

#[test]
fn host_error_populates_structured_multi_frame_backtrace() {
    let src = r#"
        fun leaf(x: Int) -> Int {
            return 100 / x
        }
        fun mid(x: Int) -> Int {
            return leaf(x)
        }
        fun entry(x: Int) -> Int {
            return mid(x)
        }
        fun main() {}
    "#;
    let program = Program::compile_with_std(
        &[QiSourceFile {
            name: "src/bt.qi".to_owned(),
            text: src.to_owned(),
        }],
        StdAttachmentMode::Auto,
    )
    .unwrap();
    let bound = program.bind_any("entry").unwrap();
    let err = program
        .invoke_json_bytes(
            &bound,
            b"[0]",
            &OperationLimits::default(),
            &ServiceLimits::default(),
        )
        .unwrap_err();
    assert!(!err.backtrace.is_empty(), "expected non-empty backtrace");
    assert_eq!(err.backtrace[0].function, "leaf");
    assert!(err.backtrace[0].location.is_some());
}
