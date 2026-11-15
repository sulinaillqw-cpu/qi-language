#![cfg(windows)]
//! PT26/PT27 policy boundaries through the actual Qi app_main and local file I/O.
//! Fixture generation and literal expectation formatting do not implement a checker.
//! This execute-based integration evidence is not evidence of a CLI process launch.

use lyi_bytecode::VerifiedProgram;
use lyi_vm::application::{AppControl, OutputPlan, PublicationState};
use qi_app_runner::{compile_application, development_limits, execute, LaunchConfig, RunOutcome};
use std::{
    ffi::c_void,
    fs::{self, File},
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

const SOURCE: &str = include_str!("../../../apps/config-checker/src/main.qi");
const RULES: &str = "rules 1\nunknown error\nok|Bool|optional|-|-\n";
const REPORT: &str = "reports/report.jsonl";
const LIMIT_STDERR: &str = "partial: application limit reached\n";
const REPORT_LIMIT: usize = 1_048_576;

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
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

// Fixed, independent expectation DTOs. No input parsing or outcome inference.
struct Diagnostic {
    line: Option<usize>,
    column: Option<usize>,
    key: Option<String>,
    code: &'static str,
    message: &'static str,
}

fn unknown(line: usize, key: impl Into<String>) -> Diagnostic {
    Diagnostic {
        line: Some(line),
        column: Some(1),
        key: Some(key.into()),
        code: "KV_UNKNOWN_KEY",
        message: "规则未声明此键",
    }
}

struct ExpectedFile {
    argument: String,
    status: &'static str,
    diagnostics: Vec<Diagnostic>,
}

fn file(argument: &str, status: &'static str, diagnostics: Vec<Diagnostic>) -> ExpectedFile {
    ExpectedFile {
        argument: argument.into(),
        status,
        diagnostics,
    }
}

struct Totals {
    status: &'static str,
    requested: usize,
    processed: usize,
    passed: usize,
    failed: usize,
    unreadable: usize,
    not_checked: usize,
    diagnostics: usize,
}

fn passed_totals(n: usize) -> Totals {
    Totals {
        status: "passed",
        requested: n,
        processed: n,
        passed: n,
        failed: 0,
        unreadable: 0,
        not_checked: 0,
        diagnostics: 0,
    }
}

fn interrupted_totals(processed: usize, diagnostics: usize) -> Totals {
    Totals {
        status: "partial",
        requested: processed + 1,
        processed,
        passed: processed,
        failed: 0,
        unreadable: 0,
        not_checked: 1,
        diagnostics,
    }
}

fn failed_totals(diagnostics: usize) -> Totals {
    Totals {
        status: "failed",
        requested: 1,
        processed: 1,
        passed: 0,
        failed: 1,
        unreadable: 0,
        not_checked: 0,
        diagnostics,
    }
}

fn expected_report(files: &[ExpectedFile], totals: &Totals) -> Vec<u8> {
    assert_eq!(files.len(), totals.requested);
    assert_eq!(totals.processed, totals.passed + totals.failed);
    assert_eq!(
        totals.requested,
        totals.processed + totals.unreadable + totals.not_checked
    );
    assert_eq!(
        files.iter().map(|f| f.diagnostics.len()).sum::<usize>(),
        totals.diagnostics
    );
    for (status, count) in [
        ("passed", totals.passed),
        ("failed", totals.failed),
        ("unreadable", totals.unreadable),
        ("not_checked", totals.not_checked),
    ] {
        assert_eq!(files.iter().filter(|f| f.status == status).count(), count);
    }
    let position = |value: Option<usize>| {
        value
            .map(|n| n.to_string())
            .unwrap_or_else(|| "null".into())
    };
    let mut out =
        String::from("{\"record\":\"header\",\"schema\":\"qi-config-check-report-candidate-1\"}\n");
    for f in files {
        for d in &f.diagnostics {
            out.push_str(&format!(
                "{{\"record\":\"diagnostic\",\"file\":{},\"line\":{},\"column\":{},\"key\":{},\"code\":{},\"message\":{}}}\n",
                quote(&f.argument), position(d.line), position(d.column),
                d.key.as_deref().map(quote).unwrap_or_else(|| "null".into()),
                quote(d.code), quote(d.message),
            ));
        }
        out.push_str(&format!(
            "{{\"record\":\"file_result\",\"file\":{},\"status\":{},\"diagnostics\":{}}}\n",
            quote(&f.argument),
            quote(f.status),
            f.diagnostics.len(),
        ));
    }
    out.push_str(&format!(
        "{{\"record\":\"summary\",\"status\":{},\"complete\":{},\"files_requested\":{},\"files_processed\":{},\"files_passed\":{},\"files_failed\":{},\"files_unreadable\":{},\"files_not_checked\":{},\"diagnostics\":{}}}\n",
        quote(totals.status), totals.status != "partial", totals.requested, totals.processed,
        totals.passed, totals.failed, totals.unreadable, totals.not_checked, totals.diagnostics,
    ));
    out.into_bytes()
}

struct Input {
    argument: String,
    physical: String,
    bytes: Vec<u8>,
}

fn input(name: impl Into<String>, bytes: impl AsRef<[u8]>) -> Input {
    let name = name.into();
    Input {
        argument: name.clone(),
        physical: name,
        bytes: bytes.as_ref().to_vec(),
    }
}

struct Case {
    label: String,
    boundary: &'static str,
    coordinate: usize,
    rules: Vec<u8>,
    inputs: Vec<Input>,
    report: Option<Vec<u8>>,
    stdout: String,
    stderr: String,
    exit: i64,
    reads: u64,
    read_bytes: u64,
    preflights: u64,
    // For the report-byte boundary this is the independent complete failed golden,
    // even when the actual N+1 result must publish a shorter partial report.
    complete_report: Option<Vec<u8>>,
}

fn report_case(
    label: String,
    boundary: &'static str,
    coordinate: usize,
    rules: Vec<u8>,
    inputs: Vec<Input>,
    files: Vec<ExpectedFile>,
    totals: Totals,
    stderr: &str,
    reads: u64,
    read_bytes: u64,
) -> Case {
    let exit = match totals.status {
        "passed" => 0,
        "failed" => 1,
        "partial" => 2,
        _ => unreachable!(),
    };
    Case {
        label,
        boundary,
        coordinate,
        rules,
        inputs,
        report: Some(expected_report(&files, &totals)),
        stdout: format!("{}: report saved to {REPORT}\n", totals.status),
        stderr: stderr.into(),
        exit,
        reads,
        read_bytes,
        preflights: 1,
        complete_report: None,
    }
}

fn no_report_case(
    label: String,
    boundary: &'static str,
    coordinate: usize,
    rules: Vec<u8>,
    inputs: Vec<Input>,
    stderr: &str,
    reads: u64,
    read_bytes: u64,
    preflights: u64,
) -> Case {
    Case {
        label,
        boundary,
        coordinate,
        rules,
        inputs,
        report: None,
        stdout: String::new(),
        stderr: stderr.into(),
        exit: 2,
        reads,
        read_bytes,
        preflights,
        complete_report: None,
    }
}

// Exact bytes using only comments; each physical line occupies at most 1024 bytes.
fn comments(bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes);
    while out.len() < bytes {
        let width = (bytes - out.len()).min(1024);
        out.push(b'#');
        if width > 1 {
            out.extend(std::iter::repeat_n(b'a', width - 2));
            out.push(b'\n');
        }
    }
    assert_eq!(out.len(), bytes);
    assert!(out.split(|b| *b == b'\n').all(|line| line.len() <= 1024));
    out
}

fn ordinary_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for n in [63, 64, 65] {
        let inputs = (0..n)
            .map(|i| input(format!("empty-{i:02}.qcfg"), b""))
            .collect::<Vec<_>>();
        if n == 65 {
            cases.push(no_report_case(
                format!("requested-{n}"),
                "requested_files",
                n,
                RULES.as_bytes().to_vec(),
                inputs,
                "usage: input request limit exceeded\n",
                0,
                0,
                0,
            ));
        } else {
            let files = inputs
                .iter()
                .map(|f| file(&f.argument, "passed", vec![]))
                .collect();
            cases.push(report_case(
                format!("requested-{n}"),
                "requested_files",
                n,
                RULES.as_bytes().to_vec(),
                inputs,
                files,
                passed_totals(n),
                "",
                n as u64 + 1,
                RULES.len() as u64,
            ));
        }
    }
    for n in [65_535, 65_536, 65_537] {
        let (files, totals, read_bytes) = if n == 65_537 {
            (
                vec![file(
                    "input.qcfg",
                    "unreadable",
                    vec![Diagnostic {
                        line: None,
                        column: None,
                        key: None,
                        code: "KV_IO_TOO_LARGE",
                        message: "无法完整读取输入文件",
                    }],
                )],
                Totals {
                    status: "partial",
                    requested: 1,
                    processed: 0,
                    passed: 0,
                    failed: 0,
                    unreadable: 1,
                    not_checked: 0,
                    diagnostics: 1,
                },
                RULES.len(),
            )
        } else {
            (
                vec![file("input.qcfg", "passed", vec![])],
                passed_totals(1),
                RULES.len() + n,
            )
        };
        cases.push(report_case(
            format!("file-bytes-{n}"),
            "single_file_bytes",
            n,
            RULES.as_bytes().to_vec(),
            vec![input("input.qcfg", comments(n))],
            files,
            totals,
            "",
            2,
            read_bytes as u64,
        ));
    }
    for tail in [15, 16, 17] {
        let n = 16 * 65_535 + tail;
        let mut inputs = (0..16)
            .map(|i| input(format!("bulk-{i:02}.qcfg"), comments(65_535)))
            .collect::<Vec<_>>();
        inputs.push(input("tail.qcfg", comments(tail)));
        let files = inputs
            .iter()
            .enumerate()
            .map(|(i, f)| {
                file(
                    &f.argument,
                    if tail == 17 && i == 16 {
                        "not_checked"
                    } else {
                        "passed"
                    },
                    vec![],
                )
            })
            .collect();
        cases.push(report_case(
            format!("total-bytes-{n}"),
            "total_input_bytes",
            n,
            RULES.as_bytes().to_vec(),
            inputs,
            files,
            if tail == 17 {
                interrupted_totals(16, 0)
            } else {
                passed_totals(17)
            },
            if tail == 17 { LIMIT_STDERR } else { "" },
            18,
            (RULES.len() + n) as u64,
        ));
    }
    for n in [127, 128, 129] {
        let mut rules = String::from("rules 1\nunknown error\n");
        for i in 0..n {
            rules.push_str(&format!("k{i:03}|Bool|optional|-|-\n"));
        }
        let read_bytes = rules.len() as u64;
        if n == 129 {
            cases.push(no_report_case(
                format!("rules-{n}"),
                "rule_count",
                n,
                rules.into_bytes(),
                vec![input("input.qcfg", b"")],
                "invalid rules at rules.qrules:131:1: rule count limit exceeded\n",
                1,
                read_bytes,
                1,
            ));
        } else {
            cases.push(report_case(
                format!("rules-{n}"),
                "rule_count",
                n,
                rules.into_bytes(),
                vec![input("input.qcfg", b"")],
                vec![file("input.qcfg", "passed", vec![])],
                passed_totals(1),
                "",
                2,
                read_bytes,
            ));
        }
    }
    for n in [4095, 4096, 4097] {
        let text = format!("#{}e\u{0301}", "😀".repeat(n - 3));
        assert_eq!(text.chars().count(), n);
        assert_eq!(text.len(), 4 * n - 8);
        assert_eq!(text.encode_utf16().count(), 2 * n - 3);
        // The n-3 isolated emoji, '#', and final e+combining-acute give n-1
        // grapheme clusters; no normalization is used in fixture generation.
        let diagnostics = if n == 4097 {
            vec![Diagnostic {
                line: Some(1),
                column: Some(4097),
                key: None,
                code: "KV_LINE_TOO_LONG",
                message: "行超过Unicode scalar上限",
            }]
        } else {
            vec![]
        };
        cases.push(report_case(
            format!("line-scalars-{n}"),
            "line_unicode_scalars",
            n,
            RULES.as_bytes().to_vec(),
            vec![input("input.qcfg", &text)],
            vec![file(
                "input.qcfg",
                if n == 4097 { "not_checked" } else { "passed" },
                diagnostics,
            )],
            if n == 4097 {
                interrupted_totals(0, 1)
            } else {
                passed_totals(1)
            },
            if n == 4097 { LIMIT_STDERR } else { "" },
            2,
            (RULES.len() + text.len()) as u64,
        ));
    }
    assert_eq!(cases.len(), 15);
    cases
}

fn diagnostic_cases() -> Vec<Case> {
    [999, 1000, 1001]
        .into_iter()
        .map(|n| {
            let text = "u=0\n".repeat(n);
            let count = if n == 1001 { 1000 } else { n };
            report_case(
                format!("diagnostics-{n}"),
                "diagnostic_count",
                n,
                RULES.as_bytes().to_vec(),
                vec![input("input.qcfg", &text)],
                vec![file(
                    "input.qcfg",
                    if n == 1001 { "not_checked" } else { "failed" },
                    (1..=count).map(|line| unknown(line, "u")).collect(),
                )],
                if n == 1001 {
                    interrupted_totals(0, 1000)
                } else {
                    failed_totals(n)
                },
                if n == 1001 { LIMIT_STDERR } else { "" },
                2,
                (RULES.len() + text.len()) as u64,
            )
        })
        .collect()
}

fn report_cases() -> Vec<Case> {
    let path = format!("{}input.qcfg", "./".repeat(514));
    assert_eq!(path.len(), 1038);
    let mut cases: Vec<_> = [1519, 1520, 1521]
        .into_iter()
        .map(|key_length| {
            let key = "u".repeat(key_length);
            let text = format!("{key}=0\n{}", "u=0\n".repeat(899));
            let n = REPORT_LIMIT + key_length - 1520;
            assert_eq!(text.len(), 5118 + key_length - 1519);
            let diagnostics = |count: usize| {
                (1..=count)
                    .map(|line| unknown(line, if line == 1 { key.as_str() } else { "u" }))
                    .collect()
            };
            let complete = expected_report(
                &[file(&path, "failed", diagnostics(900))],
                &failed_totals(900),
            );
            assert_eq!(
                complete.len(),
                n,
                "independent complete golden identifies the exact byte boundary"
            );
            let overflow = key_length == 1521;
            let mut case = report_case(
                format!("report-bytes-{n}"),
                "report_utf8_bytes",
                n,
                RULES.as_bytes().to_vec(),
                vec![Input {
                    argument: path.clone(),
                    physical: "input.qcfg".into(),
                    bytes: text.as_bytes().to_vec(),
                }],
                vec![file(
                    &path,
                    if overflow { "not_checked" } else { "failed" },
                    diagnostics(if overflow { 899 } else { 900 }),
                )],
                if overflow {
                    interrupted_totals(0, 899)
                } else {
                    failed_totals(900)
                },
                if overflow { LIMIT_STDERR } else { "" },
                2,
                (RULES.len() + text.len()) as u64,
            );
            case.complete_report = Some(complete);
            case
        })
        .collect();

    // The final summary discovers overflow after the following empty file has
    // already been read. Rollback must restore the first file's checkpoint and
    // classify both it and the following file as not_checked.
    let key = "u".repeat(1519);
    let text = format!("{key}=0\n{}", "u=0\n".repeat(899));
    let diagnostics = |count: usize| {
        (1..=count)
            .map(|line| unknown(line, if line == 1 { key.as_str() } else { "u" }))
            .collect()
    };
    let complete = expected_report(
        &[
            file(&path, "failed", diagnostics(900)),
            file("good.qcfg", "passed", vec![]),
        ],
        &Totals {
            status: "failed",
            requested: 2,
            processed: 2,
            passed: 1,
            failed: 1,
            unreadable: 0,
            not_checked: 0,
            diagnostics: 900,
        },
    );
    assert!(complete.len() > REPORT_LIMIT);
    let mut case = report_case(
        "report-rollback-across-future-file".into(),
        "report_checkpoint_cross_file",
        complete.len(),
        RULES.as_bytes().to_vec(),
        vec![
            Input {
                argument: path.clone(),
                physical: "input.qcfg".into(),
                bytes: text.as_bytes().to_vec(),
            },
            input("good.qcfg", b""),
        ],
        vec![
            file(&path, "not_checked", diagnostics(899)),
            file("good.qcfg", "not_checked", vec![]),
        ],
        Totals {
            status: "partial",
            requested: 2,
            processed: 0,
            passed: 0,
            failed: 0,
            unreadable: 0,
            not_checked: 2,
            diagnostics: 899,
        },
        LIMIT_STDERR,
        3,
        (RULES.len() + text.len()) as u64,
    );
    case.complete_report = Some(complete);
    cases.push(case);

    // A checkpoint between files must keep the completed first file's failed
    // verdict and 900 diagnostics when the next file pushes the report over N.
    let key = "u".repeat(1312);
    let text = format!("{key}=0\n{}", "u=0\n".repeat(899));
    assert_eq!(text.len(), 3600 + 1311);
    let diagnostics = || {
        (1..=900)
            .map(|line| unknown(line, if line == 1 { key.as_str() } else { "u" }))
            .collect()
    };
    let complete = expected_report(
        &[
            file(&path, "failed", diagnostics()),
            file("tail.qcfg", "failed", vec![unknown(1, "u")]),
        ],
        &Totals {
            status: "failed",
            requested: 2,
            processed: 2,
            passed: 0,
            failed: 2,
            unreadable: 0,
            not_checked: 0,
            diagnostics: 901,
        },
    );
    assert_eq!(complete.len(), 1_048_577);
    let mut case = report_case(
        "report-rollback-keeps-completed-file".into(),
        "report_checkpoint_completed_file",
        complete.len(),
        RULES.as_bytes().to_vec(),
        vec![
            Input {
                argument: path.clone(),
                physical: "input.qcfg".into(),
                bytes: text.as_bytes().to_vec(),
            },
            input("tail.qcfg", b"u=0\n"),
        ],
        vec![
            file(&path, "failed", diagnostics()),
            file("tail.qcfg", "not_checked", vec![]),
        ],
        Totals {
            status: "partial",
            requested: 2,
            processed: 1,
            passed: 0,
            failed: 1,
            unreadable: 0,
            not_checked: 1,
            diagnostics: 900,
        },
        LIMIT_STDERR,
        3,
        (RULES.len() + text.len() + 4) as u64,
    );
    assert_eq!(case.report.as_ref().unwrap().len(), 1_048_453);
    case.complete_report = Some(complete);
    cases.push(case);
    assert_eq!(cases.len(), 5);
    cases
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
    name: String,
    volume: u32,
    index: u64,
    bytes: Vec<u8>,
}

impl Original {
    fn capture(base: &Path, name: &str) -> Self {
        let file = File::open(base.join(name)).unwrap();
        let mut info = FileInformation::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
            0
        );
        Self {
            name: name.into(),
            volume: info.volume,
            index: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
            bytes: fs::read(base.join(name)).unwrap(),
        }
    }

    fn json(&self) -> String {
        format!(
            "{{\"path\":{},\"volume\":{},\"file_index\":{},\"byte_length\":{},\"complete_bytes_hex\":{}}}",
            quote(&self.name), self.volume, self.index, self.bytes.len(), quote(&hex(&self.bytes)),
        )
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
            "continuation-pt15-27-edges-{group}-{}-{}-{}",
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
        println!("PT26/PT27 {group} evidence: {}", root.display());
        Self {
            root,
            records: vec![],
        }
    }

    fn run_all(&mut self, cases: Vec<Case>) {
        // Each test group compiles the actual application once and retains all
        // development_limits, including the host limits, without raising them.
        let limits = development_limits();
        let compiled = compile_application(SOURCE, &limits, &AppControl::new(None)).unwrap();
        let count = cases.len();
        let mut failed = Vec::new();
        for case in cases {
            if !self.run(&compiled, &case) {
                failed.push(case.label);
            }
        }
        assert!(
            failed.is_empty(),
            "policy edge mismatches: {failed:?}; {count} cases; evidence {}",
            self.root.display()
        );
    }

    fn run(&mut self, compiled: &VerifiedProgram, case: &Case) -> bool {
        let path = self.root.join(&case.label);
        fs::create_dir(&path).unwrap();
        fs::create_dir(path.join("reports")).unwrap();
        fs::write(path.join("rules.qrules"), &case.rules).unwrap();
        for input in &case.inputs {
            fs::write(path.join(&input.physical), &input.bytes).unwrap();
        }
        let capture = || {
            std::iter::once("rules.qrules")
                .chain(case.inputs.iter().map(|f| f.physical.as_str()))
                .map(|name| Original::capture(&path, name))
                .collect::<Vec<_>>()
        };
        let before = capture();
        fs::write(path.join("expected.stdout.txt"), &case.stdout).unwrap();
        fs::write(path.join("expected.stderr.txt"), &case.stderr).unwrap();
        fs::write(
            path.join("expected.report.jsonl"),
            case.report.as_deref().unwrap_or_default(),
        )
        .unwrap();
        if let Some(bytes) = &case.complete_report {
            fs::write(path.join("expected.complete-failed.report.jsonl"), bytes).unwrap();
        }
        fs::write(path.join("expected.json"), format!(
            "{{\"case\":{},\"boundary\":{},\"coordinate\":{},\"exit_code\":{},\"stdout\":{},\"stderr\":{},\"report_present\":{},\"report_bytes\":{},\"read_attempts\":{},\"read_bytes\":{},\"preflight_calls\":{},\"final_local_open_handles\":0,\"cleanup_failures\":0}}\n",
            quote(&case.label), quote(case.boundary), case.coordinate, case.exit, quote(&case.stdout),
            quote(&case.stderr), case.report.is_some(), case.report.as_ref().map_or(0, Vec::len),
            case.reads, case.read_bytes, case.preflights,
        )).unwrap();
        let reads = std::iter::once("rules.qrules".to_owned())
            .chain(case.inputs.iter().map(|f| f.argument.clone()))
            .collect::<Vec<_>>();
        let mut argv = vec![
            "--rules".into(),
            "rules.qrules".into(),
            "--report-new".into(),
            REPORT.into(),
        ];
        argv.extend(case.inputs.iter().map(|f| f.argument.clone()));
        let absolute = path.canonicalize().unwrap();
        let base = absolute.to_str().unwrap();
        let base = base.strip_prefix(r"\\?\").unwrap_or(base).to_owned();
        let control = AppControl::new(None);
        let start = Instant::now();
        let executed = execute(
            compiled,
            LaunchConfig {
                base,
                read_files: reads.clone(),
                new_utf8: Some(REPORT.into()),
                argv,
            },
            &development_limits(),
            &control,
        );
        let seconds = start.elapsed().as_secs_f64();
        let after = capture();
        let report = fs::read(path.join(REPORT)).ok();
        fs::write(
            path.join("actual.report.jsonl"),
            report.as_deref().unwrap_or_default(),
        )
        .unwrap();
        let mut report_names = fs::read_dir(path.join("reports"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        report_names.sort();
        let root_temporaries = fs::read_dir(&path)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".qi-report-") || name.ends_with(".tmp"))
            .collect::<Vec<_>>();
        let expected_publication = if case.report.is_some() {
            PublicationState::Published
        } else {
            PublicationState::Pending
        };
        let mut checks = vec![
            (
                "original_rules_and_inputs_complete_bytes_and_identity_unchanged",
                before == after,
            ),
            ("no_root_temporary", root_temporaries.is_empty()),
            (
                "report_directory_exact",
                if case.report.is_some() {
                    report_names == ["report.jsonl"]
                } else {
                    report_names.is_empty()
                },
            ),
            ("report_complete_bytes_exact", report == case.report),
            (
                "report_utf8_lf_no_bom",
                report.as_deref().is_none_or(|bytes| {
                    !bytes.starts_with(&[0xef, 0xbb, 0xbf])
                        && !bytes.contains(&b'\r')
                        && bytes.last() == Some(&b'\n')
                        && std::str::from_utf8(bytes).is_ok()
                }),
            ),
        ];
        let (actual, usage) = match &executed {
            Ok(outcome) => {
                fs::write(path.join("actual.stdout.txt"), &outcome.result.stdout).unwrap();
                fs::write(path.join("actual.stderr.txt"), &outcome.result.stderr).unwrap();
                checks.extend([
                    ("exit_code", outcome.result.exit_code == case.exit),
                    ("stdout_exact", outcome.result.stdout == case.stdout),
                    ("stderr_exact", outcome.result.stderr == case.stderr),
                    ("publication", outcome.publication == expected_publication),
                    (
                        "control_publication",
                        control.state() == expected_publication,
                    ),
                    (
                        "gateway_read_attempts",
                        outcome.result.usage.io.read_attempts == case.reads,
                    ),
                    (
                        "local_read_attempts",
                        outcome.local_io.read_attempts == case.reads,
                    ),
                    (
                        "gateway_read_bytes",
                        outcome.result.usage.io.read_bytes == case.read_bytes,
                    ),
                    (
                        "local_read_bytes",
                        outcome.local_io.read_bytes == case.read_bytes,
                    ),
                    (
                        "gateway_preflight_calls",
                        outcome.result.usage.io.preflight_calls == case.preflights,
                    ),
                    (
                        "local_preflight_calls",
                        outcome.local_io.preflight_calls == case.preflights,
                    ),
                    // The VM gateway usage is captured before execute drops its
                    // capability directory; final handle closure is local_io.
                    (
                        "gateway_handle_snapshot_bounded",
                        outcome.result.usage.io.open_handles
                            <= outcome.result.usage.io.peak_open_handles,
                    ),
                    ("local_no_open_handles", outcome.local_io.open_handles == 0),
                    (
                        "no_cleanup_failures",
                        outcome.local_io.cleanup_failures == 0,
                    ),
                ]);
                let (output_name, chunks, output_ok) = match &outcome.result.output {
                    OutputPlan::None => ("None", 0, case.report.is_none()),
                    OutputPlan::NewUtf8 {
                        path,
                        chunks,
                        protected_paths,
                    } => (
                        "NewUtf8",
                        chunks.len(),
                        case.report.is_some()
                            && path == REPORT
                            && Some(chunks.concat().as_bytes()) == case.report.as_deref()
                            && protected_paths == &reads
                            && chunks.iter().all(|chunk| chunk.len() <= 65_536),
                    ),
                };
                checks.push(("output_plan_and_chunks_complete_bytes_exact", output_ok));
                (format!(
                    "{{\"kind\":\"AppResult\",\"exit_code\":{},\"stdout\":{},\"stderr\":{},\"output_plan\":{},\"chunks\":{},\"report_present\":{},\"report_bytes\":{},\"publication\":{},\"control_publication\":{}}}",
                    outcome.result.exit_code, quote(&outcome.result.stdout), quote(&outcome.result.stderr),
                    quote(output_name), chunks, report.is_some(), report.as_ref().map_or(0, Vec::len),
                    quote(&format!("{:?}", outcome.publication)), quote(&format!("{:?}", control.state())),
                ), usage_json(outcome, seconds))
            }
            Err(error) => {
                fs::write(path.join("actual.stdout.txt"), b"").unwrap();
                fs::write(path.join("actual.stderr.txt"), b"").unwrap();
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
        let passed = checks.iter().all(|(_, ok)| *ok);
        let checks_json = checks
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
            "{{\"case\":{},\"passed\":{},\"checks\":{{{}}},\"originals_before\":[{}],\"originals_after\":[{}]}}\n",
            quote(&case.label), passed, checks_json, originals_json(&before), originals_json(&after),
        )).unwrap();
        self.records.push(format!(
            "{{\"case\":{},\"boundary\":{},\"coordinate\":{},\"passed\":{},\"expected\":{},\"actual\":{},\"usage\":{},\"evidence\":{}}}",
            quote(&case.label), quote(case.boundary), case.coordinate, passed,
            quote(&format!("{}/expected.json", case.label)), quote(&format!("{}/actual.json", case.label)),
            quote(&format!("{}/usage.json", case.label)), quote(&format!("{}/evidence.json", case.label)),
        ));
        fs::write(self.root.join("manifest.json"), format!(
            "{{\"suite\":\"PT26/PT27 application policy edges\",\"execution\":\"compile_application + execute; real Qi app_main and local file I/O; not a CLI process\",\"source\":\"apps/config-checker/src/main.qi\",\"limits\":\"unmodified development_limits\",\"case_count\":{},\"cases\":[{}]}}\n",
            self.records.len(), self.records.join(","),
        )).unwrap();
        println!(
            "{}: {} ({seconds:.3}s)",
            case.label,
            if passed { "passed" } else { "FAILED" }
        );
        if !passed {
            eprintln!(
                "{} failing checks: {:?}",
                case.label,
                checks
                    .iter()
                    .filter(|(_, ok)| !*ok)
                    .map(|(name, _)| name)
                    .collect::<Vec<_>>()
            );
        }
        passed
    }
}

fn usage_json(outcome: &RunOutcome, seconds: f64) -> String {
    let v = outcome.result.usage.values;
    let e = outcome.result.usage.execution;
    let l = outcome.result.usage.lists;
    let io = outcome.result.usage.io;
    let local = outcome.local_io;
    format!(
        concat!(
            "{{\"platform\":{},\"arch\":{},\"seconds\":{},\"exit_code\":{},",
            "\"values\":{{\"stored_nodes\":{},\"stored_slots\":{},\"stored_string_bytes\":{},\"reference_copies\":{},\"work\":{}}},",
            "\"execution\":{{\"instructions\":{},\"work\":{},\"workspace_bytes\":{},\"peak_operand_slots\":{},\"peak_frames\":{},\"peak_frame_slots\":{}}},",
            "\"lists\":{{\"array_request_bytes\":{},\"checkpoints\":{}}},",
            "\"gateway_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{}}},",
            "\"local_io\":{{\"read_attempts\":{},\"preflight_calls\":{},\"read_bytes\":{},\"metadata_ops\":{},\"work\":{},\"request_bytes\":{},\"open_handles\":{},\"peak_open_handles\":{},\"cleanup_failures\":{}}}}}"
        ),
        quote(std::env::consts::OS), quote(std::env::consts::ARCH), seconds, outcome.result.exit_code,
        v.stored_nodes, v.stored_slots, v.stored_string_bytes, v.reference_copies, v.work,
        e.instructions, e.work, e.workspace_bytes, e.peak_operand_slots, e.peak_frames, e.peak_frame_slots,
        l.array_request_bytes, l.checkpoints,
        io.read_attempts, io.preflight_calls, io.read_bytes, io.metadata_ops, io.work, io.request_bytes, io.open_handles, io.peak_open_handles,
        local.read_attempts, local.preflight_calls, local.read_bytes, local.metadata_ops, local.work, local.request_bytes, local.open_handles, local.peak_open_handles, local.cleanup_failures,
    )
}

#[test]
fn pt26_pt27_ordinary_policy_edges_have_exact_n_minus_1_n_n_plus_1_evidence() {
    Evidence::new("ordinary").run_all(ordinary_cases());
}

#[test]
#[ignore = "large finite diagnostic matrix; run explicitly in release mode"]
fn pt26_pt27_diagnostic_count_edges_have_exact_n_minus_1_n_n_plus_1_evidence() {
    assert!(
        !cfg!(debug_assertions),
        "run this expensive matrix in release mode"
    );
    Evidence::new("diagnostics").run_all(diagnostic_cases());
}

#[test]
#[ignore = "large finite report-byte matrix; run explicitly in release mode"]
fn pt26_pt27_report_byte_edges_have_exact_n_minus_1_n_n_plus_1_evidence() {
    assert!(
        !cfg!(debug_assertions),
        "run this expensive matrix in release mode"
    );
    Evidence::new("report").run_all(report_cases());
}
