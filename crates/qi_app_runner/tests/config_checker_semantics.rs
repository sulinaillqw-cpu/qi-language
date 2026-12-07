#![cfg(windows)]

use lyi_bytecode::VerifiedProgram;
use lyi_vm::application::{AppControl, OutputPlan, PublicationState};
use qi_app_runner::{compile_application, development_limits, execute, LaunchConfig, RunOutcome};
use std::{
    fs,
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::Instant,
};

const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");

fn program() -> &'static VerifiedProgram {
    static PROGRAM: OnceLock<VerifiedProgram> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        compile_application(SOURCE, &development_limits(), &AppControl::new(None))
            .expect("compile the unmodified real Qi application")
    })
}

// These are fixed expectation DTOs. They neither parse inputs nor classify values.
#[derive(Clone)]
struct Diagnostic {
    line: Option<usize>,
    column: Option<usize>,
    key: Option<&'static str>,
    code: &'static str,
    related: Option<(usize, usize)>,
}

fn at(line: usize, column: usize, key: Option<&'static str>, code: &'static str) -> Diagnostic {
    Diagnostic {
        line: Some(line),
        column: Some(column),
        key,
        code,
        related: None,
    }
}

fn missing(key: &'static str) -> Diagnostic {
    Diagnostic {
        line: None,
        column: None,
        key: Some(key),
        code: "KV_MISSING_KEY",
        related: None,
    }
}

fn duplicate(line: usize, key: &'static str, first_line: usize) -> Diagnostic {
    Diagnostic {
        related: Some((first_line, 1)),
        ..at(line, 1, Some(key), "KV_DUPLICATE_KEY")
    }
}

fn invalid_utf8() -> Diagnostic {
    Diagnostic {
        line: None,
        column: None,
        key: None,
        code: "KV_IO_INVALID_UTF8",
        related: None,
    }
}

struct ExpectedFile {
    name: String,
    status: &'static str,
    diagnostics: Vec<Diagnostic>,
}

fn passed(name: impl Into<String>) -> ExpectedFile {
    ExpectedFile {
        name: name.into(),
        status: "passed",
        diagnostics: vec![],
    }
}

fn failed(name: impl Into<String>, diagnostics: Vec<Diagnostic>) -> ExpectedFile {
    ExpectedFile {
        name: name.into(),
        status: "failed",
        diagnostics,
    }
}

fn unreadable(name: impl Into<String>) -> ExpectedFile {
    ExpectedFile {
        name: name.into(),
        status: "unreadable",
        diagnostics: vec![invalid_utf8()],
    }
}

#[derive(Clone, Copy)]
struct Counts {
    passed: usize,
    failed: usize,
    unreadable: usize,
    diagnostics: usize,
}

fn counts(passed: usize, failed: usize, unreadable: usize, diagnostics: usize) -> Counts {
    Counts {
        passed,
        failed,
        unreadable,
        diagnostics,
    }
}

fn quote(text: &str) -> String {
    let mut result = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\0'..='\u{1f}' => result.push_str(&format!("\\u{:04x}", ch as u32)),
            _ => result.push(ch),
        }
    }
    result.push('"');
    result
}

fn diagnostic_line(file: &str, diagnostic: &Diagnostic) -> String {
    let position = |value: Option<usize>| {
        value
            .map(|value| value.to_string())
            .unwrap_or_else(|| "null".into())
    };
    let message = match diagnostic.code {
        "KV_INT_RANGE" => "整数超出规则范围",
        "KV_DUPLICATE_KEY" => "键重复出现",
        "KV_UNKNOWN_KEY" => "规则未声明此键",
        "KV_STRING_LENGTH" => "字符串长度不符合规则",
        "KV_MISSING_KEY" => "缺少必需键",
        "KV_BOOL_TYPE" => "布尔值必须为true或false",
        "KV_INT_SYNTAX" => "整数格式不符合规则",
        "KV_SYNTAX" => "配置行缺少等号",
        "KV_INVALID_KEY" => "配置键不合法",
        "KV_BARE_CR" => "不接受裸CR",
        "KV_IO_INVALID_UTF8" => "无法完整读取输入文件",
        _ => panic!("unregistered literal expected code"),
    };
    let related = diagnostic
        .related
        .map(|(line, column)| format!(",\"related_line\":{line},\"related_column\":{column}"))
        .unwrap_or_default();
    format!(
        "{{\"record\":\"diagnostic\",\"file\":{},\"line\":{},\"column\":{},\"key\":{},\"code\":{}{related},\"message\":{}}}\n",
        quote(file),
        position(diagnostic.line),
        position(diagnostic.column),
        diagnostic.key.map(quote).unwrap_or_else(|| "null".into()),
        quote(diagnostic.code),
        quote(message)
    )
}

fn expected_report(files: &[ExpectedFile], totals: Counts) -> (String, &'static str, i64) {
    assert_eq!(
        files.len(),
        totals.passed + totals.failed + totals.unreadable
    );
    assert_eq!(
        files
            .iter()
            .map(|file| file.diagnostics.len())
            .sum::<usize>(),
        totals.diagnostics
    );
    for (status, count) in [
        ("passed", totals.passed),
        ("failed", totals.failed),
        ("unreadable", totals.unreadable),
    ] {
        assert_eq!(
            files.iter().filter(|file| file.status == status).count(),
            count
        );
    }
    let (status, code) = if totals.unreadable > 0 {
        ("partial", 2)
    } else if totals.failed > 0 {
        ("failed", 1)
    } else {
        ("passed", 0)
    };
    let mut report =
        String::from("{\"record\":\"header\",\"schema\":\"qi-config-check-report-candidate-1\"}\n");
    for file in files {
        for diagnostic in &file.diagnostics {
            report.push_str(&diagnostic_line(&file.name, diagnostic));
        }
        report.push_str(&format!(
            "{{\"record\":\"file_result\",\"file\":{},\"status\":{},\"diagnostics\":{}}}\n",
            quote(&file.name),
            quote(file.status),
            file.diagnostics.len()
        ));
    }
    report.push_str(&format!(
        "{{\"record\":\"summary\",\"status\":{},\"complete\":{},\"files_requested\":{},\"files_processed\":{},\"files_passed\":{},\"files_failed\":{},\"files_unreadable\":{},\"files_not_checked\":0,\"diagnostics\":{}}}\n",
        quote(status),
        totals.unreadable == 0,
        files.len(),
        totals.passed + totals.failed,
        totals.passed,
        totals.failed,
        totals.unreadable,
        totals.diagnostics
    ));
    (report, status, code)
}

struct Evidence(PathBuf);

impl Evidence {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        let path = root.join(format!(
            "config-checker-semantics-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn base(&self) -> String {
        let path = self.0.to_str().unwrap();
        path.strip_prefix("\\\\?\\").unwrap_or(path).into()
    }

    fn fixture(&self, name: &str) {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../verification/config-checker/fixtures")
            .join(name);
        fs::copy(source, self.0.join(name.rsplit('/').next().unwrap())).unwrap();
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn run(&self, label: &str, rules: &str, files: &[ExpectedFile], totals: Counts) {
        let (expected, status, code) = expected_report(files, totals);
        let output = format!("{label}.jsonl");
        self.write(&format!("{label}.expected.jsonl"), &expected);
        let mut reads = vec![rules.to_string()];
        reads.extend(files.iter().map(|file| file.name.clone()));
        let mut argv = vec![
            "--rules".into(),
            rules.into(),
            "--report-new".into(),
            output.clone(),
        ];
        argv.extend(files.iter().map(|file| file.name.clone()));
        let control = AppControl::new(None);
        let start = Instant::now();
        let executed = execute(
            program(),
            LaunchConfig {
                base: self.base(),
                read_files: reads.clone(),
                new_utf8: Some(output.clone()),
                argv,
            },
            &development_limits(),
            &control,
        );
        if let Err(error) = &executed {
            self.write(&format!("{label}-failure.txt"), format!("{error:?}\n"));
        }
        let outcome = executed.unwrap_or_else(|error| panic!("{label}: {error:?}"));
        self.record(label, start.elapsed().as_secs_f64(), &outcome);
        let actual = fs::read(self.0.join(&output)).unwrap();
        assert_eq!(actual, expected.as_bytes(), "{label}: exact ordered JSONL");
        assert_eq!(outcome.result.exit_code, code, "{label}");
        assert_eq!(outcome.publication, PublicationState::Published, "{label}");
        assert_eq!(
            outcome.result.stdout,
            format!("{status}: report saved to {output}\n"),
            "{label}"
        );
        assert_eq!(outcome.result.stderr, "", "{label}");
        assert_eq!(
            outcome.result.usage.io.read_attempts,
            files.len() as u64 + 1
        );
        assert_eq!(outcome.result.usage.io.preflight_calls, 1);
        assert!(!actual.starts_with(&[0xef, 0xbb, 0xbf]));
        assert!(!actual.contains(&b'\r'));
        assert_eq!(actual.last(), Some(&b'\n'));
        let OutputPlan::NewUtf8 {
            path,
            chunks,
            protected_paths,
        } = &outcome.result.output
        else {
            panic!("{label}: expected a real published report")
        };
        assert_eq!(path, &output);
        assert_eq!(chunks.concat().as_bytes(), actual);
        assert_eq!(protected_paths, &reads);
        for canary in [
            "PT05_CANARY_A",
            "PT05_CANARY_B",
            "EMPTY_KEY_CANARY",
            "INVALID_KEY_CANARY",
            "PT12_VALUE_CANARY",
        ] {
            assert!(!expected.contains(canary));
            assert!(!outcome.result.stdout.contains(canary));
            assert!(!outcome.result.stderr.contains(canary));
        }
        println!("{label}: {}", self.base());
    }

    fn record(&self, label: &str, seconds: f64, outcome: &RunOutcome) {
        let v = outcome.result.usage.values;
        let e = outcome.result.usage.execution;
        let l = outcome.result.usage.lists;
        let io = outcome.result.usage.io;
        let local = outcome.local_io;
        self.write(
            &format!("{label}-usage.json"),
            format!(
                concat!(
                    "{{\"case\":{},\"platform\":{},\"arch\":{},\"seconds\":{},\"exit_code\":{},",
                    "\"values\":{{\"stored_nodes\":{},\"stored_slots\":{},\"stored_string_bytes\":{},\"reference_copies\":{},\"work\":{}}},",
                    "\"execution\":{{\"instructions\":{},\"work\":{},\"workspace_bytes\":{},\"peak_operand_slots\":{},\"peak_frames\":{},\"peak_frame_slots\":{}}},",
                    "\"lists\":{{\"array_request_bytes\":{},\"checkpoints\":{}}},",
                    "\"gateway_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{}}},",
                    "\"local_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{},\"cleanup_failures\":{}}}}}\n"
                ),
                quote(label),
                quote(std::env::consts::OS),
                quote(std::env::consts::ARCH),
                seconds,
                outcome.result.exit_code,
                v.stored_nodes, v.stored_slots, v.stored_string_bytes, v.reference_copies, v.work,
                e.instructions, e.work, e.workspace_bytes, e.peak_operand_slots, e.peak_frames, e.peak_frame_slots,
                l.array_request_bytes, l.checkpoints,
                io.read_attempts, io.preflight_calls, io.read_bytes, io.metadata_ops, io.work, io.request_bytes, io.open_handles, io.peak_open_handles,
                local.read_attempts, local.preflight_calls, local.read_bytes, local.metadata_ops, local.work, local.request_bytes, local.open_handles, local.peak_open_handles, local.cleanup_failures
            ),
        );
    }
}

#[test]
fn expectation_builder_matches_the_existing_product_golden() {
    let (actual, _, _) = expected_report(
        &[
            passed("good.qcfg"),
            failed(
                "bad-values.qcfg",
                vec![
                    at(3, 11, Some("retries"), "KV_INT_RANGE"),
                    duplicate(4, "retries", 3),
                    at(5, 1, Some("extra"), "KV_UNKNOWN_KEY"),
                ],
            ),
            failed(
                "missing.qcfg",
                vec![
                    at(2, 11, Some("app_name"), "KV_STRING_LENGTH"),
                    missing("enabled"),
                ],
            ),
        ],
        counts(1, 2, 0, 5),
    );
    assert_eq!(
        actual,
        include_str!("../../../verification/config-checker/fixtures/original-three.expected.jsonl")
    );
}

#[test]
fn pt04_first_invalid_value_and_later_duplicate_keep_first_presence() {
    let evidence = Evidence::new("pt04");
    for name in [
        "rules.qrules",
        "duplicate-invalid.qcfg",
        "semantics/first-valid-duplicate-invalid.qcfg",
    ] {
        evidence.fixture(name);
    }
    evidence.run(
        "pt04-duplicates",
        "rules.qrules",
        &[
            failed(
                "duplicate-invalid.qcfg",
                vec![
                    at(2, 11, Some("enabled"), "KV_BOOL_TYPE"),
                    duplicate(3, "enabled", 2),
                    at(4, 11, Some("retries"), "KV_INT_SYNTAX"),
                    duplicate(5, "retries", 4),
                ],
            ),
            failed(
                "first-valid-duplicate-invalid.qcfg",
                vec![duplicate(2, "enabled", 1)],
            ),
        ],
        counts(0, 2, 0, 5),
    );
}

#[test]
fn pt05_required_optional_unknown_repetition_and_case_sensitive_keys() {
    let evidence = Evidence::new("pt05");
    for name in [
        "semantics/presence.qrules",
        "semantics/presence-unknown.qcfg",
        "semantics/presence-case.qcfg",
    ] {
        evidence.fixture(name);
    }
    evidence.run(
        "pt05-presence",
        "presence.qrules",
        &[
            failed(
                "presence-unknown.qcfg",
                vec![
                    at(1, 1, Some("mystery"), "KV_UNKNOWN_KEY"),
                    at(2, 1, Some("mystery"), "KV_UNKNOWN_KEY"),
                    missing("required_z"),
                    missing("required_a"),
                ],
            ),
            failed(
                "presence-case.qcfg",
                vec![
                    at(1, 1, Some("Required_z"), "KV_UNKNOWN_KEY"),
                    missing("required_z"),
                ],
            ),
        ],
        counts(0, 2, 0, 6),
    );
}

#[test]
fn pt06_syntax_continues_and_literal_values_preserve_separators_and_spaces() {
    let evidence = Evidence::new("pt06");
    for name in [
        "rules.qrules",
        "semantics/no-equal.qcfg",
        "semantics/empty-key.qcfg",
        "semantics/invalid-key.qcfg",
        "semantics/literals.qrules",
        "semantics/literal-values.qcfg",
    ] {
        evidence.fixture(name);
    }
    evidence.write(
        "nbsp-before-key.qcfg",
        "\u{a0}app_name = hidden\napp_name=ok\nenabled=true\nretries=3\n",
    );
    evidence.run(
        "pt06-syntax",
        "rules.qrules",
        &[
            failed("no-equal.qcfg", vec![at(1, 1, None, "KV_SYNTAX")]),
            failed("empty-key.qcfg", vec![at(1, 2, None, "KV_INVALID_KEY")]),
            failed("invalid-key.qcfg", vec![at(1, 4, None, "KV_INVALID_KEY")]),
            failed(
                "nbsp-before-key.qcfg",
                vec![at(1, 1, None, "KV_INVALID_KEY")],
            ),
        ],
        counts(0, 4, 0, 4),
    );
    evidence.run(
        "pt06-literals",
        "literals.qrules",
        &[passed("literal-values.qcfg")],
        counts(1, 0, 0, 0),
    );
}

#[test]
fn pt07_empty_whitespace_comments_and_middle_empty_lines_are_not_eof() {
    let evidence = Evidence::new("pt07");
    for name in [
        "rules.qrules",
        "empty.qcfg",
        "semantics/whitespace-only.qcfg",
        "semantics/comments-only.qcfg",
        "semantics/middle-empty-lines.qcfg",
    ] {
        evidence.fixture(name);
    }
    let all_missing = || vec![missing("app_name"), missing("enabled"), missing("retries")];
    evidence.run(
        "pt07-blank-lines",
        "rules.qrules",
        &[
            failed("empty.qcfg", all_missing()),
            failed("whitespace-only.qcfg", all_missing()),
            failed("comments-only.qcfg", all_missing()),
            failed(
                "middle-empty-lines.qcfg",
                vec![at(7, 9, Some("retries"), "KV_INT_SYNTAX")],
            ),
        ],
        counts(0, 4, 0, 10),
    );
}

#[test]
fn pt08_lf_crlf_and_unterminated_last_line_have_identical_logical_diagnostics() {
    let evidence = Evidence::new("pt08");
    for name in [
        "rules.qrules",
        "good.qcfg",
        "good-crlf.qcfg",
        "good-no-final-lf.qcfg",
        "bad-values.qcfg",
    ] {
        evidence.fixture(name);
    }
    evidence.run(
        "pt08-valid-encodings",
        "rules.qrules",
        &[
            passed("good.qcfg"),
            passed("good-crlf.qcfg"),
            passed("good-no-final-lf.qcfg"),
        ],
        counts(3, 0, 0, 0),
    );
    let lf = fs::read_to_string(evidence.0.join("bad-values.qcfg")).unwrap();
    assert!(lf.ends_with('\n'));
    evidence.write("errors-crlf.qcfg", lf.replace('\n', "\r\n"));
    evidence.write("errors-no-final-lf.qcfg", lf.strip_suffix('\n').unwrap());
    let diagnostics = || {
        vec![
            at(3, 11, Some("retries"), "KV_INT_RANGE"),
            duplicate(4, "retries", 3),
            at(5, 1, Some("extra"), "KV_UNKNOWN_KEY"),
        ]
    };
    evidence.run(
        "pt08-error-encodings",
        "rules.qrules",
        &[
            failed("bad-values.qcfg", diagnostics()),
            failed("errors-crlf.qcfg", diagnostics()),
            failed("errors-no-final-lf.qcfg", diagnostics()),
        ],
        counts(0, 3, 0, 9),
    );
}

#[test]
fn pt09_only_one_initial_bom_is_ignored_and_bare_cr_has_real_position() {
    let evidence = Evidence::new("pt09");
    for name in [
        "rules.qrules",
        "middle-bom.qcfg",
        "double-bom.qcfg",
        "bare-cr.qcfg",
    ] {
        evidence.fixture(name);
    }
    evidence.write(
        "bom-first-duplicate.qcfg",
        "\u{feff}app_name=ok\napp_name=second\nenabled=true\nretries=3\n",
    );
    evidence.write(
        "bare-cr-at-eof.qcfg",
        "app_name=a\nenabled=true\nretries=3\r",
    );
    evidence.run(
        "pt09-bom-and-cr",
        "rules.qrules",
        &[
            failed(
                "bom-first-duplicate.qcfg",
                vec![duplicate(2, "app_name", 1)],
            ),
            failed(
                "middle-bom.qcfg",
                vec![at(2, 1, None, "KV_INVALID_KEY"), missing("enabled")],
            ),
            failed(
                "double-bom.qcfg",
                vec![at(1, 1, None, "KV_INVALID_KEY"), missing("app_name")],
            ),
            failed(
                "bare-cr.qcfg",
                vec![at(1, 13, None, "KV_BARE_CR"), missing("app_name")],
            ),
            failed(
                "bare-cr-at-eof.qcfg",
                vec![at(3, 10, None, "KV_BARE_CR"), missing("retries")],
            ),
        ],
        counts(0, 5, 0, 9),
    );
}

#[test]
fn pt10_invalid_and_truncated_utf8_are_unreadable_and_both_allow_later_files() {
    let evidence = Evidence::new("pt10");
    for name in [
        "rules.qrules",
        "bad-utf8.qcfg",
        "truncated-utf8.qcfg",
        "good.qcfg",
    ] {
        evidence.fixture(name);
    }
    let good = fs::read(evidence.0.join("good.qcfg")).unwrap();
    evidence.write("after-invalid.qcfg", &good);
    evidence.write("after-truncated.qcfg", &good);
    evidence.run(
        "pt10-utf8-continues",
        "rules.qrules",
        &[
            unreadable("bad-utf8.qcfg"),
            passed("after-invalid.qcfg"),
            unreadable("truncated-utf8.qcfg"),
            passed("after-truncated.qcfg"),
        ],
        counts(2, 0, 2, 2),
    );
}

#[test]
fn pt11_unicode_scalar_columns_and_lengths_do_not_normalize_or_count_utf16() {
    let evidence = Evidence::new("pt11");
    for name in [
        "semantics/scalar.qrules",
        "semantics/scalar-one.qrules",
        "string-3.qrules",
        "unicode-column.qcfg",
    ] {
        evidence.fixture(name);
    }
    let text = "\ts = 中🙂e\u{301}\rX\ns=ok\n";
    let prefix = text.split('\r').next().unwrap();
    assert_eq!(prefix.chars().count(), 9);
    assert_eq!(prefix.encode_utf16().count(), 10);
    assert_eq!(prefix.len(), 15);
    evidence.write("unicode-before-cr.qcfg", text);
    evidence.run(
        "pt11-scalar-column",
        "scalar.qrules",
        &[failed(
            "unicode-before-cr.qcfg",
            vec![at(1, 10, None, "KV_BARE_CR")],
        )],
        counts(0, 1, 0, 1),
    );
    evidence.run(
        "pt11-tab-value-column",
        "string-3.qrules",
        &[failed(
            "unicode-column.qcfg",
            vec![at(1, 13, Some("app_name"), "KV_STRING_LENGTH")],
        )],
        counts(0, 1, 0, 1),
    );
    for (name, value) in [
        ("cjk.qcfg", "中"),
        ("astral.qcfg", "🙂"),
        ("composed.qcfg", "é"),
        ("decomposed.qcfg", "e\u{301}"),
    ] {
        evidence.write(name, format!("s={value}\n"));
    }
    evidence.run(
        "pt11-no-normalization",
        "scalar-one.qrules",
        &[
            passed("cjk.qcfg"),
            passed("astral.qcfg"),
            passed("composed.qcfg"),
            failed(
                "decomposed.qcfg",
                vec![at(1, 3, Some("s"), "KV_STRING_LENGTH")],
            ),
        ],
        counts(3, 1, 0, 1),
    );
}

#[test]
fn pt12_string_inclusive_bounds_empty_value_positions_and_no_value_echo() {
    let evidence = Evidence::new("pt12");
    evidence.fixture("semantics/string-bounds.qrules");
    evidence.fixture("semantics/string-zero.qrules");
    let rows = [
        ("empty-value.qcfg", "v=\n", false, 3),
        ("below-lower.qcfg", "v=a\n", false, 3),
        ("at-lower.qcfg", "v=ab\n", true, 3),
        ("at-upper.qcfg", "v=abc\n", true, 3),
        ("above-upper.qcfg", "v=abcd\n", false, 3),
        ("empty-after-trim.qcfg", "v =\t  \n", false, 7),
        ("value-canary.qcfg", "v=PT12_VALUE_CANARY\n", false, 3),
        ("unicode-lower.qcfg", "v=中🙂\n", true, 3),
        ("unicode-upper.qcfg", "v=e\u{301}x\n", true, 3),
    ];
    let mut expected = Vec::new();
    for (name, text, valid, column) in rows {
        evidence.write(name, text);
        expected.push(if valid {
            passed(name)
        } else {
            failed(name, vec![at(1, column, Some("v"), "KV_STRING_LENGTH")])
        });
    }
    evidence.run(
        "pt12-string-bounds",
        "string-bounds.qrules",
        &expected,
        counts(4, 5, 0, 5),
    );
    evidence.write("zero-length.qcfg", "v=");
    evidence.run(
        "pt12-empty-allowed",
        "string-zero.qrules",
        &[passed("zero-length.qcfg")],
        counts(1, 0, 0, 0),
    );
}

#[test]
fn pt13_bool_and_integer_grammar_have_no_implicit_coercion() {
    let evidence = Evidence::new("pt13");
    evidence.fixture("semantics/bool.qrules");
    evidence.fixture("semantics/int-grammar.qrules");
    let mut bool_files = Vec::new();
    for (index, (value, valid)) in [
        ("true", true),
        ("false", true),
        ("TRUE", false),
        ("True", false),
        ("FALSE", false),
        ("False", false),
        ("1", false),
        ("0", false),
        ("\"true\"", false),
        ("", false),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("bool-{index:02}.qcfg");
        evidence.write(&name, format!("b={value}\n"));
        bool_files.push(if valid {
            passed(name)
        } else {
            failed(name, vec![at(1, 3, Some("b"), "KV_BOOL_TYPE")])
        });
    }
    evidence.run("pt13-bool", "bool.qrules", &bool_files, counts(2, 8, 0, 8));
    let mut int_files = Vec::new();
    for (index, (value, valid)) in [
        ("-3", true),
        ("0", true),
        ("3", true),
        ("0003", true),
        ("-0", true),
        ("-000", true),
        ("000", true),
        ("-", false),
        ("+3", false),
        ("1.0", false),
        ("1e0", false),
        ("1E0", false),
        ("", false),
        ("--1", false),
        ("1 2", false),
        ("１２", false),
        ("−3", false),
    ]
    .into_iter()
    .enumerate()
    {
        let name = format!("int-{index:02}.qcfg");
        evidence.write(&name, format!("n={value}\n"));
        int_files.push(if valid {
            passed(name)
        } else {
            failed(name, vec![at(1, 3, Some("n"), "KV_INT_SYNTAX")])
        });
    }
    evidence.run(
        "pt13-int",
        "int-grammar.qrules",
        &int_files,
        counts(7, 10, 0, 10),
    );
}
