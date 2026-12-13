use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use lyi_bytecode::{lower_typed_program, BytecodeProgram};
use lyi_diagnostics::{SourceMap, Span};
use lyi_vm::{ExecutionLimits, Value, Vm};
use qi_frontend::{analyze, QiSourceFile};

static NEXT_FIXTURE: AtomicUsize = AtomicUsize::new(0);

/// Each test owns a newly created directory; no test changes the process cwd.
struct Fixture {
    root: PathBuf,
    parent: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).expect("resolve temporary directory");
        loop {
            let id = NEXT_FIXTURE.fetch_add(1, Ordering::Relaxed);
            let root = parent.join(format!("qi-cli-regression-{}-{id}", std::process::id()));
            match fs::create_dir(&root) {
                Ok(()) => return Self { root, parent },
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create isolated CLI fixture: {error}"),
            }
        }
    }

    fn project(&self, sources: &[(&str, &str)]) {
        fs::write(
            self.root.join("qi.toml"),
            "[project]\nname = \"regression\"\n",
        )
        .expect("write project manifest");
        fs::create_dir(self.root.join("src")).expect("create source directory");
        for (name, source) in sources {
            fs::write(self.root.join("src").join(name), source).expect("write Qi source");
        }
    }

    fn qi(&self, args: &[&str]) -> Output {
        qi(&self.root, args)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        // Refuse recursive cleanup if this is no longer our original direct child.
        if let Ok(resolved) = fs::canonicalize(&self.root) {
            if resolved == self.root && resolved.parent() == Some(self.parent.as_path()) {
                let _ = fs::remove_dir_all(resolved);
            }
        }
    }
}

fn qi(directory: &Path, args: &[&str]) -> Output {
    qi_with_stdin(directory, args, None)
}

/// A supplied input pipe stays open until exit, including when input is empty.
/// This distinguishes input refusal from accidentally succeeding only at EOF.
fn qi_with_stdin(directory: &Path, args: &[&str], input: Option<&[u8]>) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(args)
        .current_dir(directory)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start qi CLI");

    // Drain both pipes while waiting: successful boundary output exceeds the
    // Windows pipe capacity and must not block the child before it can exit.
    let stdout_reader = read_pipe(child.stdout.take().expect("capture stdout"));
    let stderr_reader = read_pipe(child.stderr.take().expect("capture stderr"));
    let mut stdin_pipe = child.stdin.take();
    if let Some(bytes) = input {
        // Test inputs are short single lines, well below pipe capacity.
        stdin_pipe
            .as_mut()
            .expect("capture stdin")
            .write_all(bytes)
            .expect("provide CLI input");
    }
    let started = Instant::now();
    let (status, timed_out) = loop {
        if let Some(status) = child.try_wait().expect("poll qi CLI") {
            break (status, false);
        }
        // Loop-lowering regressions must fail the test instead of hanging Cargo.
        if started.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            break (child.wait().expect("reap timed-out qi CLI"), true);
        }
        thread::sleep(Duration::from_millis(10));
    };
    drop(stdin_pipe);
    let output = Output {
        status,
        stdout: stdout_reader.join().expect("join stdout reader"),
        stderr: stderr_reader.join().expect("join stderr reader"),
    };
    assert!(!timed_out, "qi {args:?} exceeded 10 seconds: {output:?}");
    output
}

fn read_pipe(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).expect("read CLI output pipe");
        bytes
    })
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone())
        .expect("UTF-8 stdout")
        .replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8(output.stderr.clone())
        .expect("UTF-8 stderr")
        .replace("\r\n", "\n")
}

fn assert_success(output: &Output) {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        output.stderr.is_empty(),
        "unexpected stderr: {}",
        stderr(output)
    );
}

fn assert_diagnostic(output: &Output, exit_code: i32, code: &str) {
    assert_eq!(output.status.code(), Some(exit_code), "{output:?}");
    assert!(
        output.stdout.is_empty(),
        "error wrote stdout: {}",
        stdout(output)
    );
    assert!(
        stderr(output).contains(code),
        "missing {code}: {}",
        stderr(output)
    );
}

fn lower_sources(sources: &[(&str, &str)]) -> (SourceMap, BytecodeProgram) {
    let mut map = SourceMap::new();
    let mut ids = Vec::new();
    let files: Vec<_> = sources
        .iter()
        .map(|&(name, text)| {
            ids.push(map.add_source(name, text));
            QiSourceFile {
                name: name.into(),
                text: text.into(),
            }
        })
        .collect();
    let typed = analyze(&files, &ids).unwrap_or_else(|errors| {
        panic!(
            "{}",
            errors
                .iter()
                .map(|error| error.render(&map))
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    typed.validate().expect("valid generated HIR");
    let bytecode = lower_typed_program(&typed).expect("lower actual Qi comparison source");
    bytecode.validate().expect("valid generated bytecode");
    (map, bytecode)
}

fn instruction_limits(max_instructions: u64) -> ExecutionLimits {
    ExecutionLimits {
        max_instructions,
        deadline: None,
        ..ExecutionLimits::default()
    }
}

#[test]
fn new_project_checks_and_runs_generated_example() {
    let fixture = Fixture::new();
    let created = fixture.qi(&["new", "sample"]);
    assert_success(&created);
    let project = fixture.root.join("sample");
    assert!(project.join("qi.toml").is_file());
    assert!(project.join("src/main.qi").is_file());

    let checked = qi(&project, &["check"]);
    assert_success(&checked);
    assert!(stdout(&checked).contains("2 function(s)"));

    let executed = qi(&project, &["run"]);
    assert_success(&executed);
    assert_eq!(
        stdout(&executed).trim_end(),
        "Hello, Qi!\n1..10 sum = 55\ncountdown: ---go"
    );
}

#[test]
fn new_never_overwrites_existing_project_files() {
    let fixture = Fixture::new();
    let project = fixture.root.join("existing");
    fs::create_dir_all(project.join("src")).expect("create existing project");
    let preserved = [
        ("qi.toml", b"original manifest\0".as_slice()),
        ("src/main.qi", b"original source\r\n".as_slice()),
        ("keep.txt", b"unrelated file\xff".as_slice()),
    ];
    for (path, contents) in preserved {
        fs::write(project.join(path), contents).expect("write original file");
    }

    assert_diagnostic(&fixture.qi(&["new", "existing"]), 1, "QI0003");
    for (path, contents) in preserved {
        assert_eq!(
            fs::read(project.join(path)).unwrap(),
            contents,
            "changed {path}"
        );
    }
}

#[test]
fn invalid_invocations_return_usage_error_and_create_nothing() {
    let fixture = Fixture::new();
    let invalid: &[&[&str]] = &[
        &[],
        &["new"],
        &["unknown-command"],
        &["check", "unexpected-argument"],
        &["new", "1invalid"],
        &["new", "two words"],
    ];
    for args in invalid {
        assert_diagnostic(&fixture.qi(args), 2, "QI0001");
    }
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 0);
}

#[test]
fn invalid_layouts_return_project_error() {
    let fixture = Fixture::new();
    for command in ["check", "run"] {
        assert_diagnostic(&fixture.qi(&[command]), 1, "QI0002");
    }
    fs::write(
        fixture.root.join("qi.toml"),
        "[project]\nname = \"empty\"\n",
    )
    .unwrap();
    for command in ["check", "run"] {
        assert_diagnostic(&fixture.qi(&[command]), 1, "QI0002");
    }
    fs::create_dir(fixture.root.join("src")).unwrap();
    fs::write(fixture.root.join("src/ignored.txt"), "not a Qi source").unwrap();
    for command in ["check", "run"] {
        assert_diagnostic(&fixture.qi(&[command]), 1, "QI0002");
    }
}

#[test]
fn semantic_error_points_to_correct_source_in_multifile_project() {
    let fixture = Fixture::new();
    fixture.project(&[
        (
            "a_helper.qi",
            "fun helper() -> Int {\n    return missing_value\n}\n",
        ),
        (
            "z_main.qi",
            "fun main() {\n    println(int_to_string(helper()))\n}\n",
        ),
    ]);
    for command in ["check", "run"] {
        let output = fixture.qi(&[command]);
        assert_diagnostic(&output, 1, "QI4101");
        let diagnostic = stderr(&output);
        assert!(diagnostic.contains("src/a_helper.qi"), "{diagnostic}");
        assert!(diagnostic.contains("return missing_value"), "{diagnostic}");
    }
}

#[test]
fn check_analyzes_without_executing_runtime_assertions() {
    let fixture = Fixture::new();
    fixture.project(&[("main.qi", "fun main() {\n    assert(false)\n}\n")]);

    assert_success(&fixture.qi(&["check"]));
    let executed = fixture.qi(&["run"]);
    assert_eq!(executed.status.code(), Some(1), "{executed:?}");
    assert!(executed.stdout.is_empty());
    let err = stderr(&executed);
    assert!(
        err.contains("LYI5007") && err.contains("assertion evaluated to false"),
        "{err}"
    );
}

#[test]
fn run_resolves_recursive_functions_across_files() {
    let fixture = Fixture::new();
    fixture.project(&[
        ("a_main.qi", "fun main() {\n    println(int_to_string(factorial(5)))\n}\n"),
        (
            "z_math.qi",
            "fun factorial(n: Int) -> Int {\n    if n <= 1 {\n        return 1\n    }\n    return n * factorial(n - 1)\n}\n",
        ),
    ]);
    let checked = fixture.qi(&["check"]);
    assert_success(&checked);
    assert!(stdout(&checked).contains("2 module(s), 2 function(s)"));
    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "120");
}

#[test]
fn loops_execute_continue_increment_break_and_assignment() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        r#"fun main() {
    let total = 0
    for i in 0..6 {
        if i == 2 {
            continue
        }
        if i == 5 {
            break
        }
        total = total + i
    }
    println(int_to_string(total))
    let n = 0
    while n < 3 {
        n = n + 1
    }
    println(int_to_string(n))
}
"#,
    )]);
    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "8\n3");
}

#[test]
fn for_range_end_reloads_a_local_changed_by_the_body() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        include_str!("../../../../verification/for-semantics/end-rechecked/src/main.qi"),
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "01\n2");
}

#[test]
fn for_start_runs_once_and_end_runs_on_every_condition_check() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        include_str!("../../../../verification/for-semantics/endpoint-effects/src/main.qi"),
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(
        stdout(&executed).trim_end(),
        "start\nend\nbody:1\nend\nbody:2\nend"
    );
}

#[test]
fn for_body_assignment_precedes_the_single_tail_increment() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        include_str!("../../../../verification/for-semantics/assigned-counter/src/main.qi"),
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "036");
}

#[test]
fn for_continue_increments_an_assigned_loop_variable_exactly_once() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        r#"fun main() {
    let visited = ""
    for i in 0..8 {
        visited = visited + int_to_string(i)
        if i < 4 {
            i = i + 1
            continue
        }
    }
    println(visited)
}
"#,
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "024567");
}

#[test]
fn nested_for_continue_does_not_increment_the_outer_variable() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        r#"fun main() {
    let visited = ""
    for outer in 0..3 {
        for inner in 0..3 {
            if inner < 2 {
                continue
            }
            visited = visited + int_to_string(outer) + int_to_string(inner) + ","
        }
    }
    println(visited)
}
"#,
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "02,12,22,");
}

#[test]
fn empty_and_reversed_for_ranges_skip_the_body_but_check_the_end() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        r#"fun main() {
    for reversed in 3..end() {
        println("unexpected reversed body")
    }
    for empty in 2..2 {
        println("unexpected empty body")
    }
    println("done")
}

fun end() -> Int {
    println("end")
    return 1
}
"#,
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "end\ndone");
}

#[test]
fn for_ranges_at_int_endpoints_do_not_increment_after_a_failed_condition() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        r#"fun main() {
    for empty in 9223372036854775807..9223372036854775807 {
        println("unexpected maximum body")
    }
    for low in -9223372036854775808..-9223372036854775807 {
        println(int_to_string(low))
    }
    for high in 9223372036854775806..9223372036854775807 {
        println(int_to_string(high))
    }
    println("done")
}
"#,
    )]);

    let executed = fixture.qi(&["run"]);
    assert_success(&executed);
    assert_eq!(
        stdout(&executed).trim_end(),
        "-9223372036854775808\n9223372036854775806\ndone"
    );
}

#[test]
fn bounded_run_matches_ordinary_recursive_and_loop_output() {
    let fixture = Fixture::new();
    fixture.project(&[
        (
            "main.qi",
            r#"fun main() {
    let total = 0
    for i in 1..6 {
        total = total + i
    }
    println(int_to_string(factorial(5) + total))
    println("中文结果")
}
"#,
        ),
        (
            "math.qi",
            r#"fun factorial(n: Int) -> Int {
    if n <= 1 {
        return 1
    }
    return n * factorial(n - 1)
}
"#,
        ),
    ]);

    let ordinary = fixture.qi(&["run"]);
    let bounded = fixture.qi(&["run", "--bounded"]);
    assert_success(&ordinary);
    assert_success(&bounded);
    assert_eq!(stdout(&ordinary).trim_end(), "135\n中文结果");
    assert_eq!(bounded.stdout, ordinary.stdout);
}

#[test]
fn bounded_loop_stops_with_a_limit_code_and_source_location() {
    let fixture = Fixture::new();
    fixture.project(&[("main.qi", "fun main() {\n    while true { }\n}\n")]);

    let executed = fixture.qi(&["run", "--bounded"]);
    assert_diagnostic(&executed, 1, "LYI502");
    let diagnostic = stderr(&executed);
    assert!(
        diagnostic.contains("LYI5021") || diagnostic.contains("LYI5023"),
        "expected the actual instruction or deadline limit: {diagnostic}"
    );
    assert!(diagnostic.contains("src/main.qi:"), "{diagnostic}");
    assert!(diagnostic.contains("while true"), "{diagnostic}");
}

#[test]
fn bounded_read_line_is_rejected_without_waiting_for_open_stdin() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        "fun main() {\n    print(\"buffered-before-input\")\n    let line = read_line()\n    println(line)\n}\n",
    )]);

    // An empty but still-open pipe would block ordinary read_line forever.
    let executed = qi_with_stdin(&fixture.root, &["run", "--bounded"], Some(b""));
    assert_diagnostic(&executed, 1, "LYI5024");
    let diagnostic = stderr(&executed);
    assert!(diagnostic.contains("src/main.qi:3:"), "{diagnostic}");
    assert!(diagnostic.contains("read_line()"), "{diagnostic}");
}

#[test]
fn ordinary_run_still_reads_live_stdin() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        "fun main() {\n    let line = read_line()\n    println(line)\n}\n",
    )]);

    let executed = qi_with_stdin(&fixture.root, &["run"], Some("Hello，Qi!\n".as_bytes()));
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "Hello，Qi!");
}

#[test]
fn bounded_stdout_counts_utf8_bytes_at_the_exact_limit() {
    let fixture = Fixture::new();
    let prefix = r#"fun main() {
    let text = "界a"
    for i in 0..14 {
        text = text + text
    }
    print(text)
"#;
    fixture.project(&[("main.qi", &format!("{prefix}}}\n"))]);

    let edge = fixture.qi(&["run", "--bounded"]);
    assert_success(&edge);
    // The VM buffer holds exactly 65,536 UTF-8 bytes (32,768 scalars).
    // The CLI's existing final println adds one byte outside the VM buffer.
    let expected = format!("{}\n", "界a".repeat(16_384));
    assert_eq!(edge.stdout, expected.as_bytes());

    fs::write(
        fixture.root.join("src/main.qi"),
        format!("{prefix}    print(\"x\")\n}}\n"),
    )
    .unwrap();
    let overflow = fixture.qi(&["run", "--bounded"]);
    assert_diagnostic(&overflow, 1, "LYI5025");
    assert!(stderr(&overflow).contains("print(\"x\")"));
}

#[test]
fn bounded_println_counts_its_newline_in_the_stdout_limit() {
    let fixture = Fixture::new();
    let prefix = r#"fun main() {
    let text = ""
    for i in 0..14 {
        text = text + text + "界a"
    }
    text = text + "界"
    println(text)
"#;
    fixture.project(&[("main.qi", &format!("{prefix}}}\n"))]);

    let edge = fixture.qi(&["run", "--bounded"]);
    assert_success(&edge);
    let expected = format!("{}界\n\n", "界a".repeat(16_383));
    assert_eq!(edge.stdout, expected.as_bytes());

    fs::write(
        fixture.root.join("src/main.qi"),
        format!("{prefix}    print(\"x\")\n}}\n"),
    )
    .unwrap();
    assert_diagnostic(&fixture.qi(&["run", "--bounded"]), 1, "LYI5025");
}

#[test]
fn bounded_string_limit_checks_generated_unicode_without_printing_it() {
    let fixture = Fixture::new();
    let prefix = r#"fun main() {
    let text = "界a"
    for i in 0..14 {
        text = text + text
    }
"#;
    fixture.project(&[(
        "main.qi",
        &format!("{prefix}    println(int_to_string(string_length(text)))\n}}\n"),
    )]);

    let edge = fixture.qi(&["run", "--bounded"]);
    assert_success(&edge);
    assert_eq!(stdout(&edge).trim_end(), "32768");

    fs::write(
        fixture.root.join("src/main.qi"),
        format!(
            "{prefix}    let expanded = text + \"x\"\n    println(int_to_string(string_length(expanded)))\n}}\n"
        ),
    )
    .unwrap();
    let overflow = fixture.qi(&["run", "--bounded"]);
    assert_diagnostic(&overflow, 1, "LYI5025");
    assert!(stderr(&overflow).contains("let expanded = text + \"x\""));

    // The same 65,537-byte string is allowed by the ordinary VM entry point.
    let ordinary = fixture.qi(&["run"]);
    assert_success(&ordinary);
    assert_eq!(stdout(&ordinary).trim_end(), "32769");
}

#[test]
fn bounded_runtime_failures_keep_code_location_and_discard_buffered_output() {
    let fixture = Fixture::new();
    fixture.project(&[
        (
            "a_main.qi",
            "fun main() {\n    print(\"must-not-leak\")\n    fail()\n}\n",
        ),
        ("z_fail.qi", "fun fail() {\n    assert(false)\n}\n"),
    ]);

    let executed = fixture.qi(&["run", "--bounded"]);
    assert_diagnostic(&executed, 1, "LYI5007");
    let diagnostic = stderr(&executed);
    assert!(diagnostic.contains("src/z_fail.qi:2:"), "{diagnostic}");
    assert!(diagnostic.contains("assert(false)"), "{diagnostic}");
    assert!(!diagnostic.contains("must-not-leak"), "{diagnostic}");
}

#[test]
fn bounded_mode_rejects_unsupported_flags_and_is_documented_in_help() {
    let fixture = Fixture::new();
    let invalid: &[&[&str]] = &[
        &["--bounded"],
        &["check", "--bounded"],
        &["run", "--unknown"],
        &["run", "--bounded=1"],
        &["run", "--bounded", "--bounded"],
        &["run", "--bounded", "extra"],
        &["run", "--max-instructions", "0"],
        &["run", "--timeout-ms", "0"],
    ];
    for args in invalid {
        assert_diagnostic(&fixture.qi(args), 2, "QI0001");
    }
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 0);

    let output = fixture.qi(&["--help"]);
    assert_success(&output);
    let help = stdout(&output);
    let numeric_help = help.replace(',', "").replace('_', "");
    assert!(help.contains("--bounded"), "{help}");
    assert!(numeric_help.contains("100000"), "{help}");
    assert!(numeric_help.contains("65536"), "{help}");
    assert!(
        help.contains("stdin") || help.contains("read_line"),
        "{help}"
    );
}

#[test]
fn bounded_mode_preserves_project_errors_and_frontend_source_locations() {
    let fixture = Fixture::new();
    assert_diagnostic(&fixture.qi(&["run", "--bounded"]), 1, "QI0002");
    fixture.project(&[
        (
            "a_helper.qi",
            "fun helper() -> Int {\n    return missing_value\n}\n",
        ),
        (
            "z_main.qi",
            "fun main() {\n    println(int_to_string(helper()))\n}\n",
        ),
    ]);

    let output = fixture.qi(&["run", "--bounded"]);
    assert_diagnostic(&output, 1, "QI4101");
    let diagnostic = stderr(&output);
    assert!(diagnostic.contains("src/a_helper.qi:2:"), "{diagnostic}");
    assert!(diagnostic.contains("return missing_value"), "{diagnostic}");
}

#[test]
fn comparison_truth_tables_and_unicode_strings_execute_in_both_modes() {
    let fixture = Fixture::new();
    let mut source = String::from("fun main() {\n");
    let mut expected = Vec::new();
    for left in [false, true] {
        for right in [false, true] {
            for operator in ["==", "!="] {
                source.push_str(&format!("    println({left} {operator} {right})\n"));
                expected.push(if operator == "==" {
                    left == right
                } else {
                    left != right
                });
            }
        }
    }
    for (left, right) in [
        ("", ""),
        ("界", "界"),
        ("界", "文"),
        ("a", "A"),
        ("é", "e\u{301}"),
    ] {
        source.push_str(&format!("    println(\"{left}\" != \"{right}\")\n"));
        expected.push(left != right);
    }
    source.push_str("}\n");
    fixture.project(&[("main.qi", &source)]);

    let expected = expected
        .iter()
        .map(bool::to_string)
        .collect::<Vec<_>>()
        .join("\n");
    let ordinary = fixture.qi(&["run"]);
    let bounded = fixture.qi(&["run", "--bounded"]);
    assert_success(&ordinary);
    assert_success(&bounded);
    assert_eq!(stdout(&ordinary).trim_end(), expected);
    assert_eq!(bounded.stdout, ordinary.stdout);
}

#[test]
fn comparison_operands_evaluate_once_in_order_without_short_circuiting() {
    let fixture = Fixture::new();
    fixture.project(&[(
        "main.qi",
        r#"fun main() {
    println(mark("L", false) == mark("R", true))
    println(mark("L", false) != mark("R", true))
    println(text("L", "界") != text("R", "文"))
    println((mark("A", false) == mark("B", true)) != mark("C", true))
}
fun mark(label: String, value: Bool) -> Bool {
    print(label)
    return value
}
fun text(label: String, value: String) -> String {
    print(label)
    return value
}
"#,
    )]);
    for args in [vec!["run"], vec!["run", "--bounded"]] {
        let output = fixture.qi(&args);
        assert_success(&output);
        assert_eq!(
            stdout(&output).trim_end(),
            "LRfalse\nLRtrue\nLRtrue\nABCtrue"
        );
    }
}

#[test]
fn comparisons_compose_with_recursive_returns_arguments_and_loop_control() {
    let fixture = Fixture::new();
    fixture.project(&[
        (
            "a_main.qi",
            r#"fun main() {
    println(identity(even(6) == true))
    let active = true
    while active != false {
        println("once")
        active = false != false
    }
    for i in 0..end() {
        if (i == 1) == true { continue }
        print(i)
    }
    println("done")
}
fun identity(value: Bool) -> Bool { return value }
fun end() -> Int {
    print("E")
    return 3
}
"#,
        ),
        (
            "z_recursion.qi",
            r#"fun even(n: Int) -> Bool {
    if n == 0 { return true }
    return odd(n - 1) == true
}
fun odd(n: Int) -> Bool {
    if n == 0 { return false }
    return even(n - 1) != false
}
"#,
        ),
    ]);
    for args in [vec!["run"], vec!["run", "--bounded"]] {
        let output = fixture.qi(&args);
        assert_success(&output);
        assert_eq!(stdout(&output).trim_end(), "true\nonce\nE0EE2Edone");
    }
}

#[test]
fn check_counts_only_source_functions_when_internal_comparisons_are_generated() {
    let fixture = Fixture::new();
    fixture.project(&[
        (
            "a_main.qi",
            "fun main() { println(compare(false, true) == true) }\n",
        ),
        (
            "z_compare.qi",
            "fun compare(a: Bool, b: Bool) -> Bool { return a != b }\n",
        ),
    ]);
    let checked = fixture.qi(&["check"]);
    assert_success(&checked);
    assert_eq!(
        stdout(&checked).trim_end(),
        "check ok: 2 module(s), 2 function(s), entry `main`"
    );
    let executed = fixture.qi(&["run", "--bounded"]);
    assert_success(&executed);
    assert_eq!(stdout(&executed).trim_end(), "true");
}

#[test]
fn unsupported_comparisons_keep_multifile_frontend_diagnostics_in_all_modes() {
    for expression in [
        "true == 1",
        "\"text\" != false",
        "true < false",
        "\"a\" >= \"b\"",
    ] {
        let fixture = Fixture::new();
        fixture.project(&[
            ("a_main.qi", "fun main() { invalid() }\n"),
            (
                "z_bad.qi",
                &format!("fun invalid() {{\n    let value = {expression}\n}}\n"),
            ),
        ]);
        for args in [vec!["check"], vec!["run"], vec!["run", "--bounded"]] {
            let output = fixture.qi(&args);
            assert_diagnostic(&output, 1, "QI4201");
            let diagnostic = stderr(&output);
            assert!(diagnostic.contains("src/z_bad.qi:2:"), "{diagnostic}");
            assert!(diagnostic.contains(expression), "{diagnostic}");
        }
    }
}

#[test]
fn comparison_operand_failures_keep_the_original_source_location() {
    // Failing the left operand prevents the right operand's input operation.
    // Failing the right operand must retain that operation's own source span.
    for (expression, file, line, code) in [
        ("failure() == input()", "src/a_values.qi", 2, "LYI5007"),
        ("true != input()", "src/a_values.qi", 6, "LYI5024"),
    ] {
        let fixture = Fixture::new();
        fixture.project(&[
            ("a_values.qi", "fun failure() -> Bool {\n    assert(false)\n    return true\n}\nfun input() -> Bool {\n    return read_line() == \"yes\"\n}\n"),
            ("z_main.qi", &format!("fun main() {{\n    print(\"buffered\")\n    println({expression})\n}}\n")),
        ]);
        let output = qi_with_stdin(&fixture.root, &["run", "--bounded"], Some(b""));
        assert_diagnostic(&output, 1, code);
        assert!(
            stderr(&output).contains(&format!("{file}:{line}:")),
            "{}",
            stderr(&output)
        );
    }
}

#[test]
fn generated_comparisons_charge_actual_instructions_and_one_extra_call_frame() {
    let source = r#"fun main() {}
fun eq_false() -> Bool { return false == true }
fun eq_true() -> Bool { return true == false }
fun ne_false() -> Bool { return false != true }
fun ne_true() -> Bool { return true != false }
fun string_ne() -> Bool { return "界" != "文" }
"#;
    let (_, bytecode) = lower_sources(&[("src/cost.qi", source)]);
    // Totals include two operand constants and the source ReturnValue, in
    // addition to helper calls/body (5/7, 10/12, or 6 instructions).
    for (name, total, expected) in [
        ("eq_false", 10, false),
        ("eq_true", 8, false),
        ("ne_false", 15, true),
        ("ne_true", 13, true),
        ("string_ne", 9, true),
    ] {
        let under = Vm::default()
            .run_function_with_limits(&bytecode, name, &[], &instruction_limits(total - 1))
            .unwrap_err();
        assert_eq!(under.code(), "LYI5021", "{name}: {under:?}");
        let exact = Vm::default()
            .run_function_with_limits(&bytecode, name, &[], &instruction_limits(total))
            .unwrap();
        assert_eq!(exact.return_value, Some(Value::Bool(expected)), "{name}");
        let shallow = Vm::with_max_call_depth(1)
            .run_function(&bytecode, name, &[])
            .unwrap_err();
        assert_eq!(shallow.code(), "LYI5006", "{name}: {shallow:?}");
        Vm::with_max_call_depth(2)
            .run_function(&bytecode, name, &[])
            .unwrap();
    }
}

#[test]
fn helper_budget_errors_keep_each_operations_span_across_files() {
    let first = "fun main() {}\nfun first() -> Bool { return false == true }\n";
    let second = "fun second() -> Bool { return true != false }\nfun third() -> Bool { return \"界\" != \"文\" }\n";
    let (_, bytecode) = lower_sources(&[("src/a.qi", first), ("src/z.qi", second)]);
    for (name, source, source_id, expression, budget) in [
        ("first", first, 0, "false == true", 3),
        ("second", second, 1, "true != false", 3),
        ("third", second, 1, "\"界\" != \"文\"", 4),
    ] {
        let start = source.find(expression).unwrap() as u32;
        let expected = Span::new(
            lyi_diagnostics::SourceId::new(source_id),
            start,
            start + expression.len() as u32,
        );
        let limited = Vm::default()
            .run_function_with_limits(&bytecode, name, &[], &instruction_limits(budget))
            .unwrap_err();
        assert_eq!(limited.code(), "LYI5021", "{name}: {limited:?}");
        assert_eq!(limited.span(), Some(expected), "{name}");
        let depth = Vm::with_max_call_depth(1)
            .run_function(&bytecode, name, &[])
            .unwrap_err();
        assert_eq!(depth.code(), "LYI5006");
        assert_eq!(depth.span(), Some(expected), "{name}");
    }
}
