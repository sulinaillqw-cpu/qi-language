#![cfg(windows)]
//! PT15: actual Qi rule rejection, with fixed expectations and real local I/O.
//! Rust only creates fixtures and compares results; it does not parse rules.
use lyi_bytecode::VerifiedProgram;
use lyi_vm::application::{AppControl, OutputPlan, PublicationState};
use qi_app_runner::{compile_application, development_limits, execute, LaunchConfig, RunOutcome};
use std::{
    ffi::c_void,
    fs::{self, File},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        OnceLock,
    },
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
const HEADERS: &str = "rules 1\nunknown error\n";
const INPUT: &str = "business.qcfg";
const REPORT: &str = "reports/report.jsonl";
const PASSED_REPORT: &str = concat!(
    "{\"record\":\"header\",\"schema\":\"qi-config-check-report-candidate-1\"}\n",
    "{\"record\":\"file_result\",\"file\":\"business.qcfg\",\"status\":\"passed\",\"diagnostics\":0}\n",
    "{\"record\":\"summary\",\"status\":\"passed\",\"complete\":true,\"files_requested\":1,\"files_processed\":1,\"files_passed\":1,\"files_failed\":0,\"files_unreadable\":0,\"files_not_checked\":0,\"diagnostics\":0}\n",
);

fn program() -> &'static VerifiedProgram {
    static PROGRAM: OnceLock<VerifiedProgram> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        compile_application(SOURCE, &development_limits(), &AppControl::new(None))
            .expect("compile the actual production Qi source once")
    })
}

fn quote(text: &str) -> String {
    let mut result = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => result.push_str("\\\""),
            '\\' => result.push_str("\\\\"),
            '\0'..='\u{1f}' => result.push_str(&format!("\\u{:04x}", c as u32)),
            _ => result.push(c),
        }
    }
    result.push('"');
    result
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

#[repr(C)]
#[derive(Default)]
struct FileInformation {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut FileInformation) -> i32;
}

#[derive(Debug, PartialEq, Eq)]
struct Original {
    name: &'static str,
    volume: u32,
    index: u64,
    bytes: Vec<u8>,
}

impl Original {
    fn capture(base: &Path, name: &'static str) -> Self {
        let file = File::open(base.join(name)).unwrap();
        let mut info = FileInformation::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
            0
        );
        Self {
            name,
            volume: info.volume,
            index: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
            bytes: fs::read(base.join(name)).unwrap(),
        }
    }

    fn json(&self) -> String {
        format!(
            "{{\"path\":{},\"volume\":{},\"file_index\":{},\"byte_length\":{},\"complete_bytes_hex\":{}}}",
            quote(self.name), self.volume, self.index, self.bytes.len(), quote(&hex(&self.bytes)),
        )
    }
}

struct Case {
    label: String,
    rules: Vec<u8>,
    input: Vec<u8>,
    stderr: String,
    valid: bool,
}

fn reject(label: &str, rules: impl AsRef<[u8]>, line: usize, column: usize, reason: &str) -> Case {
    Case {
        label: label.into(),
        rules: rules.as_ref().to_vec(),
        // If business input is accidentally read, it cannot silently pass.
        input: b"PT15_BUSINESS_MUST_NOT_BE_READ\xff".to_vec(),
        stderr: format!("invalid rules at rules.qrules:{line}:{column}: {reason}\n"),
        valid: false,
    }
}

fn rule_reject(label: &str, body: &str, reason: &str) -> Case {
    reject(label, format!("{HEADERS}{body}\n"), 3, 1, reason)
}

fn read_reject(label: &str, rules: impl AsRef<[u8]>, code: &str) -> Case {
    Case {
        stderr: format!("rules read failed: {code}\n"),
        ..reject(label, rules, 1, 1, "unused")
    }
}

fn valid(label: &str, rules: &str, input: &str) -> Case {
    Case {
        label: label.into(),
        rules: rules.as_bytes().to_vec(),
        input: input.as_bytes().to_vec(),
        stderr: String::new(),
        valid: true,
    }
}

struct Evidence {
    root: PathBuf,
    records: Vec<String>,
}

impl Evidence {
    fn new(group: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        fs::create_dir_all(&parent).unwrap();
        let parent = parent.canonicalize().unwrap();
        let root = parent.join(format!(
            "continuation-pt15-27-rules-{group}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).unwrap();
        assert_eq!(
            root.canonicalize().unwrap().parent(),
            Some(parent.as_path())
        );
        println!("PT15 {group} evidence: {}", root.display());
        Self {
            root,
            records: vec![],
        }
    }

    fn run_all(&mut self, cases: Vec<Case>) {
        // Compile before case execution; all cases retain original finite limits.
        let compiled = program();
        let count = cases.len();
        let mut failed = Vec::new();
        for case in cases {
            let label = case.label.clone();
            if !self.run(compiled, &case) {
                failed.push(label);
            }
        }
        assert!(
            failed.is_empty(),
            "PT15 mismatches: {failed:?}; {} cases; evidence {}",
            count,
            self.root.display()
        );
    }

    fn run(&mut self, compiled: &VerifiedProgram, case: &Case) -> bool {
        let path = self.root.join(&case.label);
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("reports")).unwrap();
        fs::write(path.join("rules.qrules"), &case.rules).unwrap();
        fs::write(path.join(INPUT), &case.input).unwrap();
        let before = [
            Original::capture(&path, "rules.qrules"),
            Original::capture(&path, INPUT),
        ];
        let expected_stdout = if case.valid {
            "passed: report saved to reports/report.jsonl\n"
        } else {
            ""
        };
        let expected_exit = if case.valid { 0 } else { 2 };
        let expected_reads = if case.valid { 2 } else { 1 };
        let expected_publication = if case.valid {
            PublicationState::Published
        } else {
            PublicationState::Pending
        };
        fs::write(path.join("expected.json"), format!(
            "{{\"case\":{},\"exit_code\":{},\"stdout\":{},\"stderr\":{},\"output_plan\":{},\"publication\":{},\"gateway_read_attempts\":{},\"local_read_attempts\":{},\"business_input_read_attempts\":{},\"gateway_preflight_calls\":1,\"local_preflight_calls\":1,\"gateway_snapshot_open_handles\":\"retained_preflight_pins_between_one_and_peak\",\"local_final_open_handles\":0,\"cleanup_failures\":0,\"report\":{}}}\n",
            quote(&case.label), expected_exit, quote(expected_stdout), quote(&case.stderr),
            quote(if case.valid { "NewUtf8" } else { "None" }), quote(&format!("{expected_publication:?}")),
            expected_reads, expected_reads, if case.valid { 1 } else { 0 },
            if case.valid { quote(PASSED_REPORT) } else { "null".into() },
        )).unwrap();
        let absolute = path.canonicalize().unwrap();
        let base = absolute.to_str().unwrap();
        let base = base.strip_prefix(r"\\?\").unwrap_or(base).to_owned();
        let control = AppControl::new(None);
        let start = Instant::now();
        let executed = execute(
            compiled,
            LaunchConfig {
                base,
                read_files: vec!["rules.qrules".into(), INPUT.into()],
                new_utf8: Some(REPORT.into()),
                argv: vec![
                    "--rules".into(),
                    "rules.qrules".into(),
                    "--report-new".into(),
                    REPORT.into(),
                    INPUT.into(),
                ],
            },
            &development_limits(),
            &control,
        );
        let seconds = start.elapsed().as_secs_f64();
        let after = [
            Original::capture(&path, "rules.qrules"),
            Original::capture(&path, INPUT),
        ];
        let report = fs::read(path.join(REPORT)).ok();
        let mut report_names: Vec<_> = fs::read_dir(path.join("reports"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        report_names.sort();
        let mut root_temporaries: Vec<_> = fs::read_dir(&path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".qi-report-"))
            .collect();
        root_temporaries.sort();
        let names_json = |names: &[String]| {
            names
                .iter()
                .map(|name| quote(name))
                .collect::<Vec<_>>()
                .join(",")
        };
        let unchanged = before == after;
        let mut checks: Vec<(&str, bool)> = vec![
            ("originals_complete_bytes_and_identity_unchanged", unchanged),
            ("no_root_temporary", root_temporaries.is_empty()),
            (
                "report_directory_exact",
                if case.valid {
                    report_names == ["report.jsonl"]
                } else {
                    report_names.is_empty()
                },
            ),
            (
                "report_exact",
                if case.valid {
                    report.as_deref() == Some(PASSED_REPORT.as_bytes())
                } else {
                    report.is_none()
                },
            ),
        ];
        let (actual, usage) = match &executed {
            Ok(outcome) => {
                fs::write(path.join("stdout.txt"), &outcome.result.stdout).unwrap();
                fs::write(path.join("stderr.txt"), &outcome.result.stderr).unwrap();
                checks.extend([
                    ("exit_code", outcome.result.exit_code == expected_exit),
                    ("stdout_exact", outcome.result.stdout == expected_stdout),
                    ("stderr_exact", outcome.result.stderr == case.stderr),
                    ("publication", outcome.publication == expected_publication),
                    (
                        "control_publication",
                        control.state() == expected_publication,
                    ),
                    (
                        "gateway_read_attempts",
                        outcome.result.usage.io.read_attempts == expected_reads,
                    ),
                    (
                        "local_read_attempts",
                        outcome.local_io.read_attempts == expected_reads,
                    ),
                    (
                        "gateway_preflight_calls",
                        outcome.result.usage.io.preflight_calls == 1,
                    ),
                    (
                        "local_preflight_calls",
                        outcome.local_io.preflight_calls == 1,
                    ),
                    // AppResult captures gateway usage before execute publishes
                    // (or discards) the plan. At that moment the successful
                    // preflight's Receipt still pins its parent chain. Local
                    // usage below is measured after publish releases those pins.
                    (
                        "gateway_snapshot_retains_preflight_pins",
                        outcome.result.usage.io.open_handles > 0
                            && outcome.result.usage.io.open_handles
                                <= outcome.result.usage.io.peak_open_handles
                            && outcome.result.usage.io.peak_open_handles
                                <= development_limits().max_open_handles,
                    ),
                    ("local_no_open_handles", outcome.local_io.open_handles == 0),
                    (
                        "no_cleanup_failures",
                        outcome.local_io.cleanup_failures == 0,
                    ),
                ]);
                let (output_name, output_ok) = match &outcome.result.output {
                    OutputPlan::None => ("None", !case.valid),
                    OutputPlan::NewUtf8 {
                        path,
                        chunks,
                        protected_paths,
                    } => (
                        "NewUtf8",
                        case.valid
                            && path == REPORT
                            && chunks.concat() == PASSED_REPORT
                            && protected_paths
                                == &vec!["rules.qrules".to_owned(), INPUT.to_owned()],
                    ),
                };
                checks.push(("output_plan_exact", output_ok));
                (format!(
                    "{{\"kind\":\"AppResult\",\"exit_code\":{},\"stdout\":{},\"stderr\":{},\"output_plan\":{},\"publication\":{},\"control_publication\":{}}}",
                    outcome.result.exit_code, quote(&outcome.result.stdout), quote(&outcome.result.stderr),
                    quote(output_name), quote(&format!("{:?}", outcome.publication)), quote(&format!("{:?}", control.state())),
                ), usage_json(outcome, seconds))
            }
            Err(error) => {
                fs::write(path.join("runner-error.txt"), format!("{error:?}\n")).unwrap();
                checks.push(("execute_returns_app_result", false));
                (
                    format!(
                        "{{\"kind\":\"RunnerError\",\"error\":{}}}",
                        quote(&format!("{error:?}"))
                    ),
                    format!("{{\"seconds\":{seconds},\"unavailable_after_runner_error\":true}}"),
                )
            }
        };
        fs::write(path.join("actual.json"), format!("{actual}\n")).unwrap();
        fs::write(path.join("usage.json"), format!("{usage}\n")).unwrap();
        let passed = checks.iter().all(|(_, passed)| *passed);
        let check_json = checks
            .iter()
            .map(|(name, value)| format!("{}:{value}", quote(name)))
            .collect::<Vec<_>>()
            .join(",");
        let originals_json = |values: &[Original]| {
            values
                .iter()
                .map(Original::json)
                .collect::<Vec<_>>()
                .join(",")
        };
        fs::write(path.join("evidence.json"), format!(
            "{{\"schema\":\"qi-continuation-pt15-rule-rejection-1\",\"case\":{},\"method\":\"actual_qi_source_execute_real_local_io\",\"source\":\"apps/config-checker/src/main.qi\",\"limits\":\"unmodified_development_limits\",\"valid_control\":{},\"passed\":{},\"actual\":{},\"checks\":{{{}}},\"originals_before\":[{}],\"originals_after\":[{}],\"report_exists\":{},\"report_directory_names\":[{}],\"root_temporary_names\":[{}],\"files\":[\"expected.json\",\"actual.json\",\"usage.json\",\"stdout.txt\",\"stderr.txt\"]}}\n",
            quote(&case.label), case.valid, passed, actual, check_json,
            originals_json(&before), originals_json(&after), report.is_some(), names_json(&report_names), names_json(&root_temporaries),
        )).unwrap();
        self.records.push(format!(
            "{{\"case\":{},\"valid_control\":{},\"passed\":{},\"evidence\":{}}}",
            quote(&case.label),
            case.valid,
            passed,
            quote(&format!("{}/evidence.json", case.label))
        ));
        fs::write(
            self.root.join("manifest.json"),
            format!(
            "{{\"schema\":\"qi-continuation-pt15-manifest-1\",\"case_count\":{},\"cases\":[{}]}}\n",
            self.records.len(), self.records.join(","),
        ),
        )
        .unwrap();
        if !passed {
            eprintln!(
                "PT15 {} failed checks: {:?}; evidence {}",
                case.label,
                checks
                    .iter()
                    .filter(|(_, passed)| !*passed)
                    .map(|(name, _)| *name)
                    .collect::<Vec<_>>(),
                path.display()
            );
        }
        passed
    }
}

fn usage_json(outcome: &RunOutcome, seconds: f64) -> String {
    let u = &outcome.result.usage;
    let v = &u.values;
    let e = &u.execution;
    let l = &u.lists;
    let io = &u.io;
    let local = &outcome.local_io;
    format!(concat!(
        "{{\"platform\":{},\"arch\":{},\"seconds\":{},",
        "\"values\":{{\"stored_nodes\":{},\"stored_slots\":{},\"stored_string_bytes\":{},\"reference_copies\":{},\"work\":{}}},",
        "\"execution\":{{\"instructions\":{},\"work\":{},\"workspace_bytes\":{},\"peak_operand_slots\":{},\"peak_frames\":{},\"peak_frame_slots\":{}}},",
        "\"lists\":{{\"array_request_bytes\":{},\"checkpoints\":{}}},",
        "\"gateway_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{}}},",
        "\"local_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{},\"cleanup_failures\":{}}}}}"
    ), quote(std::env::consts::OS), quote(std::env::consts::ARCH), seconds,
        v.stored_nodes, v.stored_slots, v.stored_string_bytes, v.reference_copies, v.work,
        e.instructions, e.work, e.workspace_bytes, e.peak_operand_slots, e.peak_frames, e.peak_frame_slots,
        l.array_request_bytes, l.checkpoints,
        io.read_attempts, io.preflight_calls, io.read_bytes, io.metadata_ops, io.work, io.request_bytes, io.open_handles, io.peak_open_handles,
        local.read_attempts, local.preflight_calls, local.read_bytes, local.metadata_ops, local.work, local.request_bytes, local.open_handles, local.peak_open_handles, local.cleanup_failures,
    )
}

#[test]
fn pt15_rejects_every_rule_structure_category_with_precise_position() {
    let mut cases = vec![
        reject("empty", "", 1, 1, "missing rule headers"),
        reject(
            "only_comments_and_ascii_whitespace",
            " \t\n# comment\n",
            1,
            1,
            "missing rule headers",
        ),
        reject(
            "only_first_header",
            "rules 1\n",
            1,
            1,
            "missing rule headers",
        ),
        reject(
            "wrong_version",
            "rules 2\nunknown error\n",
            1,
            1,
            "expected rules 1 header",
        ),
        reject(
            "header_case_sensitive",
            "Rules 1\nunknown error\n",
            1,
            1,
            "expected rules 1 header",
        ),
        reject(
            "header_after_blank_and_comment",
            "\n# comment\n \trules 2\n",
            3,
            3,
            "expected rules 1 header",
        ),
        reject(
            "unknown_ignore",
            "rules 1\nunknown ignore\n",
            2,
            1,
            "expected unknown error policy",
        ),
        reject(
            "policy_case_sensitive",
            "rules 1\nUnknown error\n",
            2,
            1,
            "expected unknown error policy",
        ),
        reject(
            "policy_extra_token",
            "rules 1\nunknown error extra\n",
            2,
            1,
            "expected unknown error policy",
        ),
        rule_reject("one_column", "x", "rule requires five columns"),
        rule_reject(
            "four_columns",
            "x | Int | optional | 0",
            "rule requires five columns",
        ),
        rule_reject(
            "six_columns",
            "x | Int | optional | 0 | 1 | extra",
            "rule requires five columns",
        ),
        reject(
            "empty_key",
            format!("{HEADERS} | Int | optional | 0 | 1\n"),
            3,
            2,
            "invalid rule key",
        ),
        rule_reject(
            "key_starts_digit",
            "1x | Int | optional | 0 | 1",
            "invalid rule key",
        ),
        rule_reject(
            "key_punctuation",
            "x! | Int | optional | 0 | 1",
            "invalid rule key",
        ),
        rule_reject(
            "key_non_ascii",
            "中文 | Int | optional | 0 | 1",
            "invalid rule key",
        ),
        rule_reject(
            "key_internal_space",
            "x y | Int | optional | 0 | 1",
            "invalid rule key",
        ),
        reject(
            "duplicate_key_at_trimmed_position",
            format!("{HEADERS}x | Int | optional | 0 | 1\n \tx | Bool | optional | - | -\n"),
            4,
            3,
            "duplicate rule key",
        ),
        rule_reject(
            "presence_case_sensitive",
            "x | Int | Required | 0 | 1",
            "invalid rule presence",
        ),
        rule_reject(
            "presence_empty",
            "x | Int | | 0 | 1",
            "invalid rule presence",
        ),
        rule_reject(
            "type_unknown",
            "x | Float | optional | 0 | 1",
            "invalid rule type",
        ),
        rule_reject(
            "type_case_sensitive",
            "x | int | optional | 0 | 1",
            "invalid rule type",
        ),
        rule_reject(
            "bool_lower_not_dash",
            "x | Bool | optional | 0 | -",
            "Bool bounds must be dashes",
        ),
        rule_reject(
            "bool_upper_not_dash",
            "x | Bool | optional | - | 0",
            "Bool bounds must be dashes",
        ),
        reject(
            "embedded_bare_cr",
            format!("{HEADERS}x\r|Int|optional|0|1\n"),
            3,
            2,
            "bare CR in rules",
        ),
        reject(
            "bare_cr_without_final_lf",
            "rules 1\r",
            1,
            8,
            "bare CR in rules",
        ),
        reject(
            "comment_bare_cr_uses_scalar_column",
            format!("{HEADERS}#😀\rX\n"),
            3,
            3,
            "bare CR in rules",
        ),
        reject(
            "comment_exceeds_scalar_limit",
            format!("{HEADERS}#{}\n", "a".repeat(4096)),
            3,
            4097,
            "rule line exceeds scalar limit",
        ),
        reject(
            "unicode_comment_exceeds_scalar_limit",
            format!("{HEADERS}#{}\n", "😀".repeat(4096)),
            3,
            4097,
            "rule line exceeds scalar limit",
        ),
        reject(
            "two_initial_boms",
            "\u{feff}\u{feff}rules 1\nunknown error\n",
            1,
            1,
            "expected rules 1 header",
        ),
        rule_reject(
            "interior_bom_key",
            "\u{feff}x | Int | optional | 0 | 1",
            "invalid rule key",
        ),
    ];
    // A non-comment 129th rule is rejected before field parsing. Every prior
    // rule is independently valid and small, isolating the count restriction.
    let mut many = String::from(HEADERS);
    for index in 0..129 {
        many.push_str(&format!("key{index} | Int | optional | 0 | 1\n"));
    }
    cases.push(reject(
        "rule_129",
        many,
        131,
        1,
        "rule count limit exceeded",
    ));
    Evidence::new("structure").run_all(cases);
}

#[test]
fn pt15_rejects_bound_grammar_range_and_order_categories() {
    let mut cases = Vec::new();
    // Fixed lexical probes in each bound independently; the opposite bound
    // remains valid so one invalid field cannot hide another invalid field.
    for (label, text) in [
        ("empty", ""),
        ("minus_only", "-"),
        ("plus", "+1"),
        ("decimal", "1.0"),
        ("exponent", "1e2"),
        ("non_ascii_digit", "１"),
        ("internal_space", "1 0"),
    ] {
        cases.push(rule_reject(
            &format!("lower_{label}"),
            &format!("x|Int|optional|{text}|10"),
            "invalid rule lower bound",
        ));
        cases.push(rule_reject(
            &format!("upper_{label}"),
            &format!("x|Int|optional|0|{text}"),
            "invalid rule upper bound",
        ));
    }
    cases.extend([
        rule_reject(
            "lower_below_i64",
            "x|Int|optional|-9223372036854775809|0",
            "rule lower bound outside i64",
        ),
        rule_reject(
            "lower_above_i64",
            "x|Int|optional|9223372036854775808|9223372036854775807",
            "rule lower bound outside i64",
        ),
        rule_reject(
            "upper_below_i64",
            "x|Int|optional|-9223372036854775808|-9223372036854775809",
            "rule upper bound outside i64",
        ),
        rule_reject(
            "upper_above_i64",
            "x|Int|optional|0|9223372036854775808",
            "rule upper bound outside i64",
        ),
        rule_reject(
            "string_lower_negative",
            "x|String|optional|-1|0",
            "String lower bound is negative",
        ),
        rule_reject(
            "string_upper_negative",
            "x|String|optional|0|-1",
            "String upper bound is negative",
        ),
        rule_reject(
            "int_lower_exceeds_upper",
            "x|Int|optional|1|0",
            "rule lower bound exceeds upper bound",
        ),
        rule_reject(
            "string_lower_exceeds_upper",
            "x|String|optional|1|0",
            "rule lower bound exceeds upper bound",
        ),
    ]);
    Evidence::new("bounds").run_all(cases);
}

#[test]
fn pt15_rejects_unreadable_rule_bytes_before_reading_business_input() {
    let mut oversized = HEADERS.as_bytes().to_vec();
    oversized.resize(65_537, b'#');
    Evidence::new("read-errors").run_all(vec![
        read_reject(
            "invalid_utf8",
            b"rules 1\nunknown error\n\xff",
            "KV_IO_INVALID_UTF8",
        ),
        read_reject(
            "truncated_utf8",
            b"rules 1\nunknown error\n\xe4\xb8",
            "KV_IO_INVALID_UTF8",
        ),
        read_reject("rules_over_65536_bytes", oversized, "KV_IO_TOO_LARGE"),
    ]);
}

#[test]
fn pt15_valid_controls_publish_reports_and_read_business_input() {
    Evidence::new("valid-controls").run_all(vec![
        valid("zero_rules_legal", HEADERS, ""),
        valid("lf_with_final_newline", "rules 1\nunknown error\nx|Int|required|0|1\n", "x=1\n"),
        valid("crlf_with_final_newline", "rules 1\r\nunknown error\r\nx|Bool|required|-|-\r\n", "x=true\r\n"),
        valid("no_final_newline", "rules 1\nunknown error\nx|String|required|1|1", "x=a"),
        valid("one_initial_bom", "\u{feff}rules 1\nunknown error\nx|Int|required|0|1\n", "x=0\n"),
        valid("case_sensitive_distinct_keys", "rules 1\nunknown error\nx|Int|required|0|1\nX|Bool|required|-|-\n", "x=1\nX=false\n"),
        valid("ascii_trim_and_comments", " \t# comment\n \trules 1 \t\n\tunknown error \t\n\n \t x \t| Int \t| required \t| -0 \t| 0001 \t\n", "x=1\n"),
        valid("all_types_and_presences", "rules 1\nunknown error\ns|String|required|0|3\nb|Bool|required|-|-\ni|Int|required|-2|2\noptional|String|optional|0|2\n", "s=ab\nb=true\ni=-2\n"),
        valid("integer_leading_zero_and_negative_zero", "rules 1\nunknown error\nx|Int|required|-0|0001\n", "x=1\n"),
        valid("i64_lower_endpoint", "rules 1\nunknown error\nx|Int|required|-9223372036854775808|9223372036854775807\n", "x=-9223372036854775808\n"),
        valid("i64_upper_endpoint", "rules 1\nunknown error\nx|Int|required|-9223372036854775808|9223372036854775807\n", "x=9223372036854775807\n"),
        valid("string_negative_zero_bounds", "rules 1\nunknown error\nx|String|optional|-0|-0\n", ""),
        valid("ascii_key_grammar", "rules 1\nunknown error\n_A.z-9|Int|required|0|1\n", "_A.z-9=1\n"),
    ]);
}

#[test]
fn pt26_27_rule_domain_scalar_and_file_byte_edges() {
    let mut cases = Vec::new();
    for scalars in [4095, 4096, 4097] {
        // One emoji scalar is four UTF-8 bytes; e + combining acute are two
        // scalars. The third logical line isolates the rules scalar policy.
        let line = format!("#{}e\u{301}", "😀".repeat(scalars - 3));
        assert_eq!(line.chars().count(), scalars);
        let rules = format!("{HEADERS}{line}\n");
        assert!(rules.len() < 65_536);
        let label = format!("rule_line_scalars_{scalars}");
        let mut case = if scalars <= 4096 {
            valid(&label, &rules, "")
        } else {
            reject(&label, &rules, 3, 4097, "rule line exceeds scalar limit")
        };
        case.input.clear();
        cases.push(case);
    }
    for bytes in [65_535, 65_536, 65_537] {
        let mut rules = String::from(HEADERS);
        while rules.len() < bytes {
            // Every generated ASCII comment segment is <=1024 bytes including
            // its LF, keeping logical line length below the scalar restriction.
            let segment_bytes = (bytes - rules.len()).min(1024);
            rules.push('#');
            rules.extend(std::iter::repeat('a').take(segment_bytes.saturating_sub(2)));
            if segment_bytes > 1 {
                rules.push('\n');
            }
        }
        assert_eq!(rules.len(), bytes);
        assert!(rules.lines().all(|line| line.chars().count() < 4096));
        let label = format!("rule_file_bytes_{bytes}");
        let mut case = if bytes <= 65_536 {
            valid(&label, &rules, "")
        } else {
            read_reject(&label, &rules, "KV_IO_TOO_LARGE")
        };
        case.input.clear();
        cases.push(case);
    }
    Evidence::new("rule-domain-policy-edges").run_all(cases);
}
