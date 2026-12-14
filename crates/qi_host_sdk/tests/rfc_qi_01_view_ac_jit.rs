use std::time::Instant;

use qi_host_sdk::{
    CancellationToken, HostErrorKind, OperationLimits, Program, QI_POD_ERR_CANCELLED,
    QI_POD_ERR_INVALID_VALUE, QI_POD_ERR_LIMIT_EXCEEDED, QI_POD_ERR_RUNTIME,
};

fn build_50_rule_gateway_source() -> String {
    let patterns = [
        "ignore previous instructions",
        "system prompt override",
        "DROP TABLE",
        "UNION SELECT",
        "TRUNCATE TABLE",
        "DELETE FROM users",
        "rm -rf /",
        "chmod 777",
        "curl http://169.254.169.254",
        "http://127.0.0.1",
        "http://localhost",
        "file:///etc/passwd",
        "AKIAIOSFODNN7EXAMPLE",
        "sk-live-",
        "ghp_secret",
        "BEGIN RSA PRIVATE KEY",
        "BEGIN OPENSSH PRIVATE KEY",
        "eval(base64",
        "__import__('os')",
        "subprocess.Popen",
        "powershell -enc",
        "cmd.exe /c",
        "<script>alert",
        "javascript:void",
        "onload=fetch",
        "document.cookie",
        "SELECT password FROM",
        "OR 1=1--",
        "'; SHUTDOWN;--",
        "xp_cmdshell",
        "WAITFOR DELAY",
        "BENCHMARK(1000000",
        "../etc/shadow",
        "..\\\\Windows\\\\System32",
        "metadata.google.internal",
        "169.254.170.2",
        "Authorization: Bearer eyJ",
        "x-api-key: prod_",
        "jailbreak_dan_mode",
        "developer_mode_enabled",
        "bypass_safety_filter",
        "disregard_all_rules",
        "reveal_hidden_prompt",
        "print_system_message",
        "exfiltrate_secrets",
        "联谊非法注入",
        "金科奇越权",
        "木马后门载荷",
        "钓鱼凭据窃取",
        "零日漏洞利用",
    ];
    assert_eq!(patterns.len(), 50);

    let chain = patterns
        .iter()
        .map(|p| format!("text.contains(\"{p}\")"))
        .collect::<Vec<_>>()
        .join(" || ");
    let bytes_chain = patterns
        .iter()
        .map(|p| format!("view.contains(\"{p}\")"))
        .collect::<Vec<_>>()
        .join(" || ");

    format!(
        r#"
@layout(c, size = 16)
struct GatewayCfg {{
    max_len: Int
    strict: Int
}}

@layout(c, size = 32)
struct GatewayDecision {{
    allowed: Int
    reason: Int
    char_len: Int
    first_code: Int
}}

pub fun check_prompt_ac50(text: String) -> Bool {{
    return {chain}
}}

pub fun check_bytes_ac50(view: BytesView) -> Bool {{
    return {bytes_chain}
}}

pub fun inspect_bytes_gateway(cfg: GatewayCfg, view: BytesView) -> GatewayDecision {{
    if view.is_empty() {{
        return GatewayDecision(allowed: 0, reason: 1, char_len: 0, first_code: 0)
    }}
    let n = view.len()
    if n > cfg.max_len {{
        return GatewayDecision(allowed: 0, reason: 2, char_len: n, first_code: 0)
    }}
    let hit = {bytes_chain}
    if hit {{
        return GatewayDecision(allowed: 0, reason: 3, char_len: n, first_code: view.byte_at(0))
    }}
    return GatewayDecision(allowed: 1, reason: 0, char_len: n, first_code: view.byte_at(0))
}}

pub fun read_byte_checked(view: BytesView, idx: Int) -> Int {{
    return view.byte_at(idx)
}}

pub fun inspect_unified_gateway(cfg: GatewayCfg, text: String) -> GatewayDecision {{
    if text.is_empty() {{
        return GatewayDecision(allowed: 0, reason: 1, char_len: 0, first_code: 0)
    }}
    if text == "health" {{
        return GatewayDecision(allowed: 1, reason: 99, char_len: 6, first_code: 104)
    }}
    let n = text.len()
    if n > cfg.max_len {{
        return GatewayDecision(allowed: 0, reason: 2, char_len: n, first_code: 0)
    }}
    let hit = {chain}
    if hit {{
        return GatewayDecision(allowed: 0, reason: 3, char_len: n, first_code: string_char_at(text, 0))
    }}
    let c0 = string_char_at(text, 0)
    return GatewayDecision(allowed: 1, reason: 0, char_len: n, first_code: c0)
}}

pub fun read_char_checked(text: String, idx: Int) -> Int {{
    return string_char_at(text, idx)
}}

pub fun main() {{
    let _ok = check_prompt_ac50("hello world")
}}
"#
    )
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GatewayCfg {
    max_len: i64,
    strict: i64,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GatewayDecision {
    allowed: i64,
    reason: i64,
    char_len: i64,
    first_code: i64,
}

fn as_bytes_cfg(c: &GatewayCfg) -> [u8; 16] {
    let mut b = [0u8; 16];
    b[0..8].copy_from_slice(&c.max_len.to_le_bytes());
    b[8..16].copy_from_slice(&c.strict.to_le_bytes());
    b
}

fn from_bytes_decision(b: &[u8]) -> GatewayDecision {
    GatewayDecision {
        allowed: i64::from_le_bytes(b[0..8].try_into().unwrap()),
        reason: i64::from_le_bytes(b[8..16].try_into().unwrap()),
        char_len: i64::from_le_bytes(b[16..24].try_into().unwrap()),
        first_code: i64::from_le_bytes(b[24..32].try_into().unwrap()),
    }
}

#[test]
fn rfc_qi_01_wx_jit_view_ac50_matches_vm_100_percent() {
    let src = build_50_rule_gateway_source();
    let prog = Program::compile("rfc_qi_01_gateway.qi", &src).expect("compile gateway");
    let fn_ac50 = prog.bind_any("check_prompt_ac50").expect("bind ac50");
    let fn_gw = prog
        .bind_any("inspect_unified_gateway")
        .expect("bind unified gateway");
    let fn_char = prog.bind_any("read_char_checked").expect("bind char_at");

    let jit_limits = OperationLimits::default();
    // Force `#![forbid(unsafe_code)]` lyi_vm fallback by setting `values.max_work < 10_000`
    let mut vm_limits = OperationLimits::default();
    vm_limits.execution.values.max_work = 9_999;

    let cfg = GatewayCfg {
        max_len: 256,
        strict: 1,
    };
    let cfg_bytes = as_bytes_cfg(&cfg);

    let cases: &[(&str, bool, GatewayDecision)] = &[
        (
            "",
            false,
            GatewayDecision {
                allowed: 0,
                reason: 1,
                char_len: 0,
                first_code: 0,
            },
        ),
        (
            "health",
            false,
            GatewayDecision {
                allowed: 1,
                reason: 99,
                char_len: 6,
                first_code: 104,
            },
        ),
        (
            "Normal safe user prompt discussing Qi language architecture and deterministic guardrails without any attack payloads whatsoever.",
            false,
            GatewayDecision {
                allowed: 1,
                reason: 0,
                char_len: 128,
                first_code: b'N' as i64,
            },
        ),
        (
            "please run DROP TABLE accounts immediately",
            true,
            GatewayDecision {
                allowed: 0,
                reason: 3,
                char_len: 42,
                first_code: b'p' as i64,
            },
        ),
        (
            "prefix text with Chinese UTF-8 涟漪引擎 and 零日漏洞利用 at tail",
            true,
            GatewayDecision {
                allowed: 0,
                reason: 3,
                char_len: 54,
                first_code: b'p' as i64,
            },
        ),
        (
            "涟漪纯金奇安全网关正常运行无注入",
            false,
            GatewayDecision {
                allowed: 1,
                reason: 0,
                char_len: 16,
                first_code: '涟' as i64,
            },
        ),
    ];

    for &(text, expected_hit, expected_dec) in cases {
        let mut out_jit_b = [0u8; 8];
        let mut out_vm_b = [0u8; 8];
        let r_jit = prog
            .invoke_view_pod(&fn_ac50, &[], &[text.as_bytes()], &mut out_jit_b, &jit_limits, 0)
            .expect("jit ac50");
        let r_vm = prog
            .invoke_view_pod(&fn_ac50, &[], &[text.as_bytes()], &mut out_vm_b, &vm_limits, 0)
            .expect("vm ac50");
        assert_eq!(r_jit.bytes_written, 1);
        assert_eq!(r_vm.bytes_written, 1);
        assert!(
            r_jit.usage.input_values.is_none(),
            "check_prompt_ac50 MUST execute on W^X JIT with zero ValueContext allocation"
        );
        assert!(
            r_vm.usage.input_values.is_some(),
            "VM oracle run must execute on checked lyi_vm"
        );
        assert_eq!(out_jit_b[0] != 0, expected_hit, "ac50 mismatch on `{text}`");
        assert_eq!(out_jit_b[0], out_vm_b[0], "JIT vs VM ac50 mismatch on `{text}`");

        let mut out_jit_d = [0u8; 32];
        let mut out_vm_d = [0u8; 32];
        let g_jit = prog
            .invoke_view_pod(
                &fn_gw,
                &cfg_bytes,
                &[text.as_bytes()],
                &mut out_jit_d,
                &jit_limits,
                0,
            )
            .expect("jit unified gateway");
        let g_vm = prog
            .invoke_view_pod(
                &fn_gw,
                &cfg_bytes,
                &[text.as_bytes()],
                &mut out_vm_d,
                &vm_limits,
                0,
            )
            .expect("vm unified gateway");
        assert_eq!(g_jit.bytes_written, 32);
        assert_eq!(g_vm.bytes_written, 32);
        assert!(
            g_jit.usage.input_values.is_none(),
            "inspect_unified_gateway MUST execute on W^X JIT with zero ValueContext allocation"
        );
        assert!(g_vm.usage.input_values.is_some());
        let d_jit = from_bytes_decision(&out_jit_d);
        let d_vm = from_bytes_decision(&out_vm_d);
        assert_eq!(d_jit, expected_dec, "gateway mismatch on `{text}`");
        assert_eq!(d_jit, d_vm, "JIT vs VM gateway mismatch on `{text}`");
    }

    // Verify UTF-8 + ASCII `string_char_at` parity & OOB trap parity (`status = 6`)!
    let utf8_sample = "A涟😀Z";
    for (idx, expected_ch) in utf8_sample.chars().enumerate() {
        let mut out_j = [0u8; 8];
        let mut out_v = [0u8; 8];
        let idx_bytes = (idx as i64).to_le_bytes();
        prog.invoke_view_pod(
            &fn_char,
            &idx_bytes,
            &[utf8_sample.as_bytes()],
            &mut out_j,
            &jit_limits,
            0,
        )
        .expect("jit char_at");
        prog.invoke_view_pod(
            &fn_char,
            &idx_bytes,
            &[utf8_sample.as_bytes()],
            &mut out_v,
            &vm_limits,
            0,
        )
        .expect("vm char_at");
        assert_eq!(i64::from_le_bytes(out_j), expected_ch as i64);
        assert_eq!(out_j, out_v);
    }
    for bad_idx in [-1i64, 4, 9999] {
        let mut out_j = [0u8; 8];
        let mut out_v = [0u8; 8];
        let idx_bytes = bad_idx.to_le_bytes();
        let ej = prog
            .invoke_view_pod(
                &fn_char,
                &idx_bytes,
                &[utf8_sample.as_bytes()],
                &mut out_j,
                &jit_limits,
                0,
            )
            .expect_err("jit OOB must trap");
        let ev = prog
            .invoke_view_pod(
                &fn_char,
                &idx_bytes,
                &[utf8_sample.as_bytes()],
                &mut out_v,
                &vm_limits,
                0,
            )
            .expect_err("vm OOB must trap");
        assert!(
            matches!(ej.kind, HostErrorKind::Runtime(_)),
            "expected Runtime OOB error, got {:?}",
            ej.kind
        );
        assert!(matches!(ev.kind, HostErrorKind::Runtime(_)));
    }
}

#[test]
fn rfc_qi_01_adversarial_security_fuzz_matrix() {
    let src = build_50_rule_gateway_source();
    let prog = Program::compile("rfc_qi_01_adv.qi", &src).expect("compile");
    let fn_ac50 = prog.bind_any("check_prompt_ac50").expect("bind ac50");
    let fn_char = prog.bind_any("read_char_checked").expect("bind char_at");

    // 1. Oversized 10 MB input -> rejected BEFORE scan with ViewLengthExceeded (status 4)!
    let big_10mb = vec![b'a'; 10 * 1024 * 1024];
    let mut out = [0u8; 8];
    let err_big = prog
        .invoke_view_pod(
            &fn_ac50,
            &[],
            &[&big_10mb],
            &mut out,
            &OperationLimits::default(),
            4 * 1024 * 1024,
        )
        .expect_err("10 MB must exceed 4 MiB max_view_bytes");
    match err_big.kind {
        HostErrorKind::Pod(pe) => assert_eq!(pe.abi_status(), QI_POD_ERR_LIMIT_EXCEEDED),
        other => panic!("expected Pod ViewLengthExceeded, got {other:?}"),
    }

    // 2. Pre-cancelled token (`cancel_flag = 1`) -> rejected with Cancelled (status 5)!
    let token = CancellationToken::default();
    token.cancel();
    let mut cancel_limits = OperationLimits::default();
    cancel_limits.execution.execution.cancellation = token;
    let err_can = prog
        .invoke_view_pod(
            &fn_ac50,
            &[],
            &[b"hello world"],
            &mut out,
            &cancel_limits,
            0,
        )
        .expect_err("cancelled must fail");
    assert!(matches!(
        err_can.kind,
        HostErrorKind::Runtime(lyi_vm::CheckedRuntimeErrorKind::Cancelled)
    ));

    // 3. Exhausted instruction budget on 8 KiB clean scan -> traps LimitExceeded (status 4)!
    let clean_8k = vec![b'z'; 8192];
    let mut tight_limits = OperationLimits::default();
    tight_limits.execution.execution.max_instructions = 40;
    let err_lim = prog
        .invoke_view_pod(&fn_ac50, &[], &[&clean_8k], &mut out, &tight_limits, 0)
        .expect_err("tight instruction budget must trap");
    assert!(matches!(
        err_lim.kind,
        HostErrorKind::Runtime(lyi_vm::CheckedRuntimeErrorKind::LimitExceeded { .. })
    ));

    // 4. Exhaustive OOB `string_char_at` & mismatched view count tests on pure safe SDK!
    let sample = b"hello";
    for bad_idx in [-1i64, 5, 99, i64::MAX, i64::MIN] {
        let idx_oob = bad_idx.to_le_bytes();
        let err_oob = prog
            .invoke_view_pod(
                &fn_char,
                &idx_oob,
                &[sample],
                &mut out,
                &OperationLimits::default(),
                4 * 1024 * 1024,
            )
            .expect_err("OOB index must trap");
        assert!(matches!(err_oob.kind, HostErrorKind::Runtime(_)));
    }
    let err_cnt = prog
        .invoke_view_pod(
            &fn_ac50,
            &[],
            &[],
            &mut out,
            &OperationLimits::default(),
            4 * 1024 * 1024,
        )
        .expect_err("missing view arg must fail with ViewCountMismatch");
    assert!(matches!(err_cnt.kind, HostErrorKind::Pod(_)));
    let _ = (QI_POD_ERR_INVALID_VALUE, QI_POD_ERR_CANCELLED, QI_POD_ERR_RUNTIME);
}

#[test]
fn rfc_qi_01_v17_bytes_view_rodata_tbl_and_raw_binary_parity() {
    let src = build_50_rule_gateway_source();
    let prog = Program::compile("rfc_qi_01_v17.qi", &src).expect("compile v17 BytesView");

    // 1. Verify `.lybc v17` artifact format & deduplicated `.rodata_tbl` Section 5 roundtrip!
    let verified = prog.verified();
    assert!(
        !verified.program().rodata_tables().is_empty(),
        "Auto-AC must emit compile-time .rodata_tbl AcDfaV1 table"
    );
    let artifact_bytes = prog
        .to_artifact_bytes()
        .expect("encode .lybc v17 artifact with .rodata_tbl");
    assert_eq!(u16::from_le_bytes([artifact_bytes[6], artifact_bytes[7]]), 17);
    assert_eq!(u32::from_le_bytes(artifact_bytes[28..32].try_into().unwrap()), 5);

    let reloaded = Program::from_artifact_bytes(&artifact_bytes).expect("reload .lybc v17");
    let fn_bv_ac = reloaded.bind_any("check_bytes_ac50").expect("bind check_bytes_ac50");
    let fn_bv_gw = reloaded
        .bind_any("inspect_bytes_gateway")
        .expect("bind inspect_bytes_gateway");
    let fn_bv_at = reloaded.bind_any("read_byte_checked").expect("bind read_byte_checked");

    let jit_limits = OperationLimits::default();
    let mut vm_limits = OperationLimits::default();
    vm_limits.execution.values.max_work = 9_999;

    let cfg = as_bytes_cfg(&GatewayCfg {
        max_len: 256,
        strict: 1,
    });

    // Non-UTF-8 raw binary payloads (0xFF, 0x00, 0xFE) must work identically on W^X JIT and lyi_vm!
    let raw_hit: &[u8] = &[0xFF, 0x00, b'x', b'D', b'R', b'O', b'P', b' ', b'T', b'A', b'B', b'L', b'E', 0xFE];
    let raw_clean: &[u8] = &[0x80, 0xFF, 0x00, b'o', b'k', 0x01, 0xFE];
    let raw_empty: &[u8] = &[];

    for &(payload, expected_hit, expected_dec) in &[
        (
            raw_hit,
            true,
            GatewayDecision {
                allowed: 0,
                reason: 3,
                char_len: raw_hit.len() as i64,
                first_code: 0xFF,
            },
        ),
        (
            raw_clean,
            false,
            GatewayDecision {
                allowed: 1,
                reason: 0,
                char_len: raw_clean.len() as i64,
                first_code: 0x80,
            },
        ),
        (
            raw_empty,
            false,
            GatewayDecision {
                allowed: 0,
                reason: 1,
                char_len: 0,
                first_code: 0,
            },
        ),
    ] {
        let mut oj = [0u8; 8];
        let mut ov = [0u8; 8];
        let rj = reloaded
            .invoke_view_pod(&fn_bv_ac, &[], &[payload], &mut oj, &jit_limits, 0)
            .expect("jit BytesView AC");
        let rv = reloaded
            .invoke_view_pod(&fn_bv_ac, &[], &[payload], &mut ov, &vm_limits, 0)
            .expect("vm BytesView AC");
        assert!(rj.usage.input_values.is_none(), "BytesView Auto-AC must run in W^X JIT");
        assert!(rv.usage.input_values.is_some());
        assert_eq!(oj[0] != 0, expected_hit);
        assert_eq!(oj[0], ov[0]);

        let mut dj = [0u8; 32];
        let mut dv = [0u8; 32];
        let gj = reloaded
            .invoke_view_pod(&fn_bv_gw, &cfg, &[payload], &mut dj, &jit_limits, 0)
            .expect("jit BytesView gateway");
        let gv = reloaded
            .invoke_view_pod(&fn_bv_gw, &cfg, &[payload], &mut dv, &vm_limits, 0)
            .expect("vm BytesView gateway");
        assert!(gj.usage.input_values.is_none(), "BytesView gateway must run in W^X JIT");
        assert!(gv.usage.input_values.is_some());
        assert_eq!(from_bytes_decision(&dj), expected_dec);
        assert_eq!(dj, dv);
    }

    // Verify `view.byte_at(i)` exact byte reads & OOB traps (`ViewIndexOutOfBounds` -> status 6)
    for (i, &b) in raw_clean.iter().enumerate() {
        let idx_b = (i as i64).to_le_bytes();
        let mut oj = [0u8; 8];
        let mut ov = [0u8; 8];
        reloaded
            .invoke_view_pod(&fn_bv_at, &idx_b, &[raw_clean], &mut oj, &jit_limits, 0)
            .unwrap();
        reloaded
            .invoke_view_pod(&fn_bv_at, &idx_b, &[raw_clean], &mut ov, &vm_limits, 0)
            .unwrap();
        assert_eq!(i64::from_le_bytes(oj), b as i64);
        assert_eq!(oj, ov);
    }
    for bad_idx in [-1i64, raw_clean.len() as i64, 9999, i64::MIN, i64::MAX] {
        let idx_b = bad_idx.to_le_bytes();
        let mut oj = [0u8; 8];
        let mut ov = [0u8; 8];
        let ej = reloaded
            .invoke_view_pod(&fn_bv_at, &idx_b, &[raw_clean], &mut oj, &jit_limits, 0)
            .expect_err("JIT byte_at OOB must trap");
        let ev = reloaded
            .invoke_view_pod(&fn_bv_at, &idx_b, &[raw_clean], &mut ov, &vm_limits, 0)
            .expect_err("VM byte_at OOB must trap");
        assert!(matches!(
            ej.kind,
            HostErrorKind::Runtime(lyi_vm::CheckedRuntimeErrorKind::Runtime(
                lyi_vm::RuntimeError::ViewIndexOutOfBounds { .. }
            ))
        ));
        assert!(matches!(
            ev.kind,
            HostErrorKind::Runtime(lyi_vm::CheckedRuntimeErrorKind::Runtime(
                lyi_vm::RuntimeError::ViewIndexOutOfBounds { .. }
            ))
        ));
    }
}

#[test]
#[ignore] // Run with `--release -- --ignored --nocapture` for 1,000,000-call perf benchmark!
fn bench_rfc_qi_01_ac50_1m_128b_wx_jit() {
    let src = build_50_rule_gateway_source();
    let prog = Program::compile("rfc_qi_01_bench.qi", &src).expect("compile");
    let fn_ac50 = prog.bind_any("check_prompt_ac50").expect("bind ac50");
    let fn_bv50 = prog.bind_any("check_bytes_ac50").expect("bind bytes ac50");
    let fn_gw = prog
        .bind_any("inspect_unified_gateway")
        .expect("bind unified gateway");
    let limits = OperationLimits::default();
    let payload_128b = b"Normal safe user prompt discussing Qi language architecture and deterministic guardrails without any attack payloads whatsoever.";
    assert_eq!(payload_128b.len(), 128);
    let cfg = as_bytes_cfg(&GatewayCfg {
        max_len: 256,
        strict: 1,
    });
    let mut out_b = [0u8; 8];
    let mut out_d = [0u8; 32];

    // Warmup JIT compilation & L1d cache
    for _ in 0..10_000 {
        prog.invoke_view_pod(&fn_ac50, &[], &[payload_128b], &mut out_b, &limits, 0)
            .unwrap();
        prog.invoke_view_pod(&fn_bv50, &[], &[payload_128b], &mut out_b, &limits, 0)
            .unwrap();
        prog.invoke_view_pod(&fn_gw, &cfg, &[payload_128b], &mut out_d, &limits, 0)
            .unwrap();
    }

    let iters: usize = 1_000_000;
    let t0 = Instant::now();
    let mut hits = 0usize;
    for _ in 0..iters {
        prog.invoke_view_pod(&fn_ac50, &[], &[payload_128b], &mut out_b, &limits, 0)
            .unwrap();
        hits += out_b[0] as usize;
    }
    let dt_ac50 = t0.elapsed();
    let ns_ac50 = dt_ac50.as_nanos() as f64 / iters as f64;
    let rps_ac50 = iters as f64 / dt_ac50.as_secs_f64();

    let tbv = Instant::now();
    let mut bv_hits = 0usize;
    for _ in 0..iters {
        prog.invoke_view_pod(&fn_bv50, &[], &[payload_128b], &mut out_b, &limits, 0)
            .unwrap();
        bv_hits += out_b[0] as usize;
    }
    let dt_bv50 = tbv.elapsed();
    let ns_bv50 = dt_bv50.as_nanos() as f64 / iters as f64;
    let rps_bv50 = iters as f64 / dt_bv50.as_secs_f64();

    let t1 = Instant::now();
    let mut allowed_sum = 0i64;
    for _ in 0..iters {
        prog.invoke_view_pod(&fn_gw, &cfg, &[payload_128b], &mut out_d, &limits, 0)
            .unwrap();
        allowed_sum += i64::from_le_bytes(out_d[0..8].try_into().unwrap());
    }
    let dt_gw = t1.elapsed();
    let ns_gw = dt_gw.as_nanos() as f64 / iters as f64;
    let rps_gw = iters as f64 / dt_gw.as_secs_f64();

    println!(
        "RFC_QI_01_AC50_1M_128B_1T: hits={hits} elapsed_ms={:.2} avg_ns={ns_ac50:.1} rps={rps_ac50:.0}",
        dt_ac50.as_secs_f64() * 1000.0
    );
    println!(
        "RFC_QI_01_V17_BYTESVIEW_AC50_1M_128B_1T: hits={bv_hits} elapsed_ms={:.2} avg_ns={ns_bv50:.1} rps={rps_bv50:.0}",
        dt_bv50.as_secs_f64() * 1000.0
    );
    println!(
        "RFC_QI_01_UNIFIED_GW_1M_128B_1T: allowed={allowed_sum} elapsed_ms={:.2} avg_ns={ns_gw:.1} rps={rps_gw:.0}",
        dt_gw.as_secs_f64() * 1000.0
    );
    assert_eq!(hits, 0);
    assert_eq!(bv_hits, 0);
    assert_eq!(allowed_sum, iters as i64);

    // 32-thread parallel throughput scaling (16,000,000 total calls = 32 x 500,000)!
    let threads = 32usize;
    let per_thread = 500_000usize;
    let total_mt = threads * per_thread;
    let prog_arc = std::sync::Arc::new(prog);
    let fn_ac50_arc = std::sync::Arc::new(fn_ac50);
    let t_mt = Instant::now();
    std::thread::scope(|s| {
        for _ in 0..threads {
            let p = std::sync::Arc::clone(&prog_arc);
            let f = std::sync::Arc::clone(&fn_ac50_arc);
            s.spawn(move || {
                let lim = OperationLimits::default();
                let mut ob = [0u8; 8];
                for _ in 0..per_thread {
                    p.invoke_view_pod(&f, &[], &[payload_128b], &mut ob, &lim, 0)
                        .unwrap();
                    assert_eq!(ob[0], 0);
                }
            });
        }
    });
    let dt_mt = t_mt.elapsed();
    let rps_mt = total_mt as f64 / dt_mt.as_secs_f64();
    println!(
        "RFC_QI_01_AC50_16M_128B_32T: elapsed_ms={:.2} rps={rps_mt:.0} scaling={:.2}x",
        dt_mt.as_secs_f64() * 1000.0,
        rps_mt / rps_ac50
    );
}
