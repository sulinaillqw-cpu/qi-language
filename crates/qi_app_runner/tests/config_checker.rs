#![cfg(windows)]
use lyi_vm::application::{AppControl, AppLimits, OutputPlan, PublicationState};
use qi_app_runner::{compile_application, development_limits, execute, LaunchConfig, RunOutcome};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::Instant,
};

const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
fn limits() -> AppLimits {
    let mut limits = development_limits();
    limits.max_file_bytes = 65536;
    limits.max_read_bytes = 1_179_648;
    limits.max_report_bytes = 1_048_576;
    limits
}
struct Evidence(PathBuf);
impl Evidence {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        let path = root.join(format!(
            "config-checker-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }
    fn base(&self) -> String {
        self.0
            .to_str()
            .unwrap()
            .strip_prefix("\\\\?\\")
            .unwrap_or(self.0.to_str().unwrap())
            .into()
    }
    fn fixture(&self, name: &str) {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../verification/config-checker/fixtures")
            .join(name);
        fs::copy(source, self.0.join(name)).unwrap();
    }
    fn run(
        &self,
        program: &lyi_bytecode::VerifiedProgram,
        limits: &AppLimits,
        label: &str,
        rules: &str,
        inputs: &[&str],
    ) -> RunOutcome {
        let output = format!("{label}.jsonl");
        let mut reads = vec![rules.to_owned()];
        reads.extend(inputs.iter().map(|s| (*s).into()));
        let mut argv = vec![
            "--rules".into(),
            rules.into(),
            "--report-new".into(),
            output.clone(),
        ];
        argv.extend(inputs.iter().map(|s| (*s).into()));
        let control = AppControl::new(None);
        let start = Instant::now();
        let executed = execute(
            program,
            LaunchConfig {
                base: self.base(),
                read_files: reads,
                new_utf8: Some(output),
                argv,
            },
            limits,
            &control,
        );
        if let Err(error) = &executed {
            fs::write(
                self.0.join(format!("{label}-failure.txt")),
                format!("{error:?}\n"),
            )
            .unwrap();
        }
        let result = executed.unwrap();
        self.record(label, start.elapsed().as_secs_f64(), &result);
        result
    }
    fn record(&self, label: &str, seconds: f64, out: &RunOutcome) {
        let u = out.result.usage;
        let e = u.execution;
        let v = u.values;
        let b = out.local_io;
        let (chunks, bytes) = match &out.result.output {
            OutputPlan::None => (0, 0),
            OutputPlan::NewUtf8 { chunks, .. } => {
                (chunks.len(), chunks.iter().map(String::len).sum::<usize>())
            }
        };
        let json = format!(concat!("{{\n\"case\":\"{}\",\"seconds\":{},\"exit_code\":{},\"chunks\":{},\"report_bytes\":{},",
            "\"stored_nodes\":{},\"stored_slots\":{},\"stored_string_bytes\":{},\"reference_copies\":{},\"value_work\":{},",
            "\"instructions\":{},\"execution_work\":{},\"workspace_bytes\":{},\"peak_operand_slots\":{},\"peak_frames\":{},\"peak_frame_slots\":{},",
            "\"array_request_bytes\":{},\"list_checkpoints\":{},\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"io_work\":{},\"io_request_bytes\":{},\"peak_open_handles\":{},\"cleanup_failures\":{},",
            "\"local_open_handles\":{},\"gateway_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"metadata_ops\":{},\"read_bytes\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{}}}\n}}\n"),
            label, seconds, out.result.exit_code, chunks, bytes, v.stored_nodes, v.stored_slots, v.stored_string_bytes, v.reference_copies, v.work,
            e.instructions, e.work, e.workspace_bytes, e.peak_operand_slots, e.peak_frames, e.peak_frame_slots,
            u.lists.array_request_bytes, u.lists.checkpoints, b.read_attempts, b.preflight_calls, b.read_bytes, b.metadata_ops, b.work, b.request_bytes, b.peak_open_handles, b.cleanup_failures,
            b.open_handles, u.io.read_attempts, u.io.preflight_calls, u.io.metadata_ops, u.io.read_bytes, u.io.work, u.io.request_bytes, u.io.open_handles, u.io.peak_open_handles);
        fs::write(self.0.join(format!("{label}-usage.json")), &json).unwrap();
        println!("{}\n{}", self.base(), json);
    }
    fn report(&self, label: &str) -> String {
        let bytes = fs::read(self.0.join(format!("{label}.jsonl"))).unwrap();
        assert!(!bytes.starts_with(&[0xef, 0xbb, 0xbf]));
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.ends_with('\n'));
        assert!(!text.contains("\n\n"));
        text
    }
}

#[test]
fn real_qi_product_golden_rule_change_and_error_classification() {
    let evidence = Evidence::new("acceptance");
    let limits = limits();
    let program = compile_application(SOURCE, &limits, &AppControl::new(None)).unwrap();
    for file in [
        "rules.qrules",
        "rules-12.qrules",
        "good.qcfg",
        "bad-values.qcfg",
        "missing.qcfg",
        "bad-rules.qrules",
        "good-bom.qcfg",
        "good-crlf.qcfg",
        "good-no-final-lf.qcfg",
        "bare-cr.qcfg",
        "bad-utf8.qcfg",
        "truncated-utf8.qcfg",
        "i64.qrules",
        "i64-min.qcfg",
        "i64-max.qcfg",
        "i64-overflow.qcfg",
        "duplicate-invalid.qcfg",
        "unknown-repeated.qcfg",
    ] {
        evidence.fixture(file);
    }
    let out = evidence.run(
        &program,
        &limits,
        "golden",
        "rules.qrules",
        &["good.qcfg", "bad-values.qcfg", "missing.qcfg"],
    );
    assert_eq!(out.result.exit_code, 1);
    assert_eq!(out.publication, PublicationState::Published);
    let report = evidence.report("golden");
    assert_eq!(
        report,
        include_str!("../../../verification/config-checker/fixtures/original-three.expected.jsonl")
    );
    assert_eq!(report.lines().count(), 10);
    assert!(report.contains("\"files_requested\":3,\"files_processed\":3,\"files_passed\":1,\"files_failed\":2,\"files_unreadable\":0,\"files_not_checked\":0,\"diagnostics\":5"));
    assert!(report.contains("\"line\":3,\"column\":11,\"key\":\"retries\""));
    assert!(report.contains("\"related_line\":3,\"related_column\":1"));
    assert!(report.contains("\"line\":null,\"column\":null,\"key\":\"enabled\""));
    let out = evidence.run(
        &program,
        &limits,
        "rule-change",
        "rules-12.qrules",
        &["good.qcfg", "bad-values.qcfg", "missing.qcfg"],
    );
    assert_eq!(out.result.exit_code, 1);
    assert_eq!(
        evidence.report("rule-change"),
        include_str!("../../../verification/config-checker/fixtures/upper12.expected.jsonl")
    );
    assert!(evidence
        .report("rule-change")
        .contains("\"diagnostics\":4}"));
    let out = evidence.run(
        &program,
        &limits,
        "encodings",
        "rules.qrules",
        &["good-bom.qcfg", "good-crlf.qcfg", "good-no-final-lf.qcfg"],
    );
    assert_eq!(out.result.exit_code, 0);
    let out = evidence.run(
        &program,
        &limits,
        "read-errors",
        "rules.qrules",
        &["absent.qcfg", "bad-utf8.qcfg", "truncated-utf8.qcfg"],
    );
    assert_eq!(out.result.exit_code, 2);
    let report = evidence.report("read-errors");
    assert!(report.contains("KV_IO_NOT_FOUND"));
    assert!(report.contains("KV_IO_INVALID_UTF8"));
    assert!(report.contains("\"files_unreadable\":3"));
    let out = evidence.run(
        &program,
        &limits,
        "i64",
        "i64.qrules",
        &["i64-min.qcfg", "i64-max.qcfg", "i64-overflow.qcfg"],
    );
    assert_eq!(out.result.exit_code, 1);
    assert!(evidence.report("i64").contains("KV_INT_OVERFLOW"));
    let out = evidence.run(
        &program,
        &limits,
        "invalid-rules",
        "bad-rules.qrules",
        &["good.qcfg"],
    );
    assert_eq!(out.result.exit_code, 2);
    assert!(matches!(out.result.output, OutputPlan::None));
    assert_eq!(out.result.usage.io.read_attempts, 1);
    assert!(!evidence.0.join("invalid-rules.jsonl").exists());

    // Export failure keeps the completed VM and I/O counters and publishes nothing.
    let mut narrow = limits.clone();
    narrow.max_terminal_bytes = 0;
    let error = execute(
        &program,
        LaunchConfig {
            base: evidence.base(),
            read_files: vec!["rules.qrules".into(), "good.qcfg".into()],
            new_utf8: Some("export-failure.jsonl".into()),
            argv: vec![
                "--rules".into(),
                "rules.qrules".into(),
                "--report-new".into(),
                "export-failure.jsonl".into(),
                "good.qcfg".into(),
            ],
        },
        &narrow,
        &AppControl::new(None),
    )
    .err()
    .unwrap();
    let qi_app_runner::RunnerError::Application(error) = error else {
        panic!("unexpected error {error:?}")
    };
    assert!(matches!(
        error.root_cause(),
        lyi_vm::application::AppFailure::Limit(_)
    ));
    let usage = error.usage().expect("export failure must retain usage");
    assert!(usage.execution.instructions > 0);
    assert_eq!(usage.io.read_attempts, 2);
    assert!(!evidence.0.join("export-failure.jsonl").exists());
}

#[test]
fn real_qi_packer_keeps_one_jsonl_record_over_64k_and_cross_record_tail() {
    packer_case(20000, "", "packing");
}
#[test]
#[ignore = "explicit release report boundary measurement"]
fn measure_exact_1m_report_and_unicode_chunks() {
    packer_case(149792, "abcdef", "packing-1m");
}
fn packer_case(repetitions: usize, suffix: &str, label: &str) {
    let evidence = Evidence::new(label);
    let mut limits = limits();
    limits.checked.values.max_string_bytes = 65536;
    limits.checked.execution.max_string_bytes = 65536;
    let mut source = SOURCE.replace("fun app_main(", "fun product_main(");
    source.push_str(r#"
fun app_main(args: List<String>) -> AppResult {
    let path = list_get(args, 0)
    let checked = sys_preflight_new_utf8(path, List<String>())
    let b = report_put(report_new(1048576), "{\"text\":\"")
    let i = 0
    while i < 20000 { b = report_put(b, "甲😀")
        i = i + 1 }
    b = report_put(b, "__PACKER_SUFFIX__")
    b = report_put(b, "\"}\n{\"tail\":true}\n")
    let out = report_finish(b)
    return AppResult(exit_code: 0, stdout: "", stderr: "", output: OutputPlan::NewUtf8(path, out.chunks, List<String>()))
}
"#);
    source = source.replace("while i < 20000", &format!("while i < {repetitions}"));
    source = source.replace("__PACKER_SUFFIX__", suffix);
    let control = AppControl::new(None);
    let start = Instant::now();
    let program = compile_application(&source, &limits, &control).unwrap();
    let out = execute(
        &program,
        LaunchConfig {
            base: evidence.base(),
            read_files: vec![],
            new_utf8: Some("packing.jsonl".into()),
            argv: vec!["packing.jsonl".into()],
        },
        &limits,
        &control,
    )
    .unwrap();
    evidence.record("packing", start.elapsed().as_secs_f64(), &out);
    let expected = format!(
        "{{\"text\":\"{}{suffix}\"}}\n{{\"tail\":true}}\n",
        "甲😀".repeat(repetitions)
    );
    assert_eq!(evidence.report("packing"), expected);
    let OutputPlan::NewUtf8 { chunks, .. } = out.result.output else {
        panic!("no output")
    };
    assert!(chunks.len() >= 3);
    for chunk in &chunks[..chunks.len() - 1] {
        assert!((65533..=65536).contains(&chunk.len()));
    }
    assert!(chunks.iter().all(|c| c.len() <= 65536));
    if repetitions == 149792 {
        assert_eq!(expected.len(), 1_048_576);
    }
}

#[test]
fn measure_actual_qi_32_files_256k_and_input_budget_partial() {
    let evidence = Evidence::new("capacity");
    let limits = limits();
    evidence.fixture("rules.qrules");
    let program = compile_application(SOURCE, &limits, &AppControl::new(None)).unwrap();
    let prefix = "app_name = candidate\nenabled = true\nretries = 1\n";
    let mut input = prefix.to_owned();
    while input.len() + 257 <= 8192 {
        input.push('#');
        input.push_str(&"x".repeat(255));
        input.push('\n');
    }
    if input.len() < 8192 {
        input.push('#');
        input.push_str(&"x".repeat(8192 - input.len()));
    }
    assert_eq!(input.len(), 8192);
    let names: Vec<String> = (0..32).map(|n| format!("input-{n:02}.qcfg")).collect();
    for name in &names {
        fs::write(evidence.0.join(name), &input).unwrap();
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let out = evidence.run(&program, &limits, "32-files-256k", "rules.qrules", &refs);
    assert_eq!(out.result.exit_code, 0);
    assert!(evidence
        .report("32-files-256k")
        .contains("\"files_processed\":32,\"files_passed\":32"));
    let mut large = prefix.to_owned();
    while large.len() + 257 <= 65536 {
        large.push('#');
        large.push_str(&"x".repeat(255));
        large.push('\n');
    }
    if large.len() < 65536 {
        large.push('#');
        large.push_str(&"x".repeat(65536 - large.len()));
    }
    let names: Vec<String> = (0..18).map(|n| format!("large-{n:02}.qcfg")).collect();
    for name in &names {
        fs::write(evidence.0.join(name), &large).unwrap();
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let out = evidence.run(
        &program,
        &limits,
        "total-input-partial",
        "rules.qrules",
        &refs,
    );
    assert_eq!(out.result.exit_code, 2);
    let report = evidence.report("total-input-partial");
    assert!(report.contains("\"files_processed\":16,\"files_passed\":16"));
    assert!(report.contains("\"files_not_checked\":2"));
    assert_eq!(out.result.usage.io.read_attempts, 18);
}

#[test]
#[ignore = "explicit release input and diagnostic boundary measurement"]
fn measure_full_lf_split_64_inputs_and_128_rules_1000_diagnostics() {
    let evidence = Evidence::new("policy-boundaries");
    let limits = limits();
    evidence.fixture("rules.qrules");
    let program = compile_application(SOURCE, &limits, &AppControl::new(None)).unwrap();
    let names: Vec<String> = (0..64).map(|n| format!("blank-{n:02}.qcfg")).collect();
    for (index, name) in names.iter().enumerate() {
        fs::write(
            evidence.0.join(name),
            if index < 16 {
                "\n".repeat(65536)
            } else {
                String::new()
            },
        )
        .unwrap();
    }
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let out = evidence.run(
        &program,
        &limits,
        "64-inputs-full-lf-1m",
        "rules.qrules",
        &refs,
    );
    assert_eq!(out.result.exit_code, 1);
    let report = evidence.report("64-inputs-full-lf-1m");
    assert!(report.contains("\"files_processed\":64,\"files_passed\":0,\"files_failed\":64"));
    assert!(report.contains("\"diagnostics\":192}"));

    let mut rules = String::from("rules 1\nunknown error\n");
    for index in 0..128 {
        rules.push_str(&format!("key{index} | Int | optional | 0 | 10\n"));
    }
    fs::write(evidence.0.join("128.qrules"), rules).unwrap();
    fs::write(evidence.0.join("1001.qcfg"), "unknown = 1\n".repeat(1001)).unwrap();
    let out = evidence.run(
        &program,
        &limits,
        "128-rules-1000-diagnostics",
        "128.qrules",
        &["1001.qcfg"],
    );
    assert_eq!(out.result.exit_code, 2);
    let report = evidence.report("128-rules-1000-diagnostics");
    assert_eq!(
        report
            .lines()
            .filter(|l| l.contains("\"record\":\"diagnostic\""))
            .count(),
        1000
    );
    assert!(report.contains("\"files_not_checked\":1,\"diagnostics\":1000}"));
}
