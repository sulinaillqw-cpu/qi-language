//! Real source -> List schema/HIR -> prepared checked execution.
use std::{
    fs,
    io::Read,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Project {
    root: PathBuf,
    parent: PathBuf,
}
impl Project {
    fn new(text: &str) -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = loop {
            let root = parent.join(format!(
                "qi-list-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => break root,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create fixture: {error}"),
            }
        };
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("qi.toml"), "[project]\nname = \"lists\"\n").unwrap();
        fs::write(root.join("src/main.qi"), text).unwrap();
        Self { root, parent }
    }
    fn qi(&self, args: &[&str]) -> Output {
        let mut child = Command::new(env!("CARGO_BIN_EXE_qi"))
            .args(args)
            .current_dir(&self.root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        fn pipe(mut value: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
            thread::spawn(move || {
                let mut bytes = Vec::new();
                value.read_to_end(&mut bytes).unwrap();
                bytes
            })
        }
        let stdout = pipe(child.stdout.take().unwrap());
        let stderr = pipe(child.stderr.take().unwrap());
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(10) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("List CLI fixture exceeded timeout");
            }
            thread::sleep(Duration::from_millis(10));
        };
        Output {
            status,
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        }
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        if let Ok(resolved) = fs::canonicalize(&self.root) {
            if resolved == self.root && resolved.parent() == Some(self.parent.as_path()) {
                let _ = fs::remove_dir_all(resolved);
            }
        }
    }
}
fn success(output: Output, expected: &str) {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout)
            .unwrap()
            .replace("\r\n", "\n"),
        expected
    );
}

#[test]
fn list_only_real_run_keeps_old_alias_and_supports_scalar_elements() {
    let project = Project::new(
        r#"
fun relay(xs: List<Int>) -> List<Int> { return xs }
fun main() {
    let xs = List<Int>()
    let old = xs
    xs = list_append(xs, 42)
    println(list_length(old))
    println(list_get(relay(xs), 0))
    let strings = list_append(List<String>(), "中文🙂")
    println(list_get(strings, 0))
    let bools = list_append(List<Bool>(), true)
    println(list_get(bools, 0))
}
"#,
    );
    success(project.qi(&["run"]), "0\n42\n中文🙂\ntrue\n\n");
    success(project.qi(&["run", "--bounded"]), "0\n42\n中文🙂\ntrue\n\n");
}

#[test]
fn list_named_members_and_payloads_execute() {
    let project = Project::new("struct Item { n: Int }\nstruct Batch { items: List<Item> }\nenum Result { Items(List<Item>) }\nfun main() { let b = Batch(items: list_append(List<Item>(), Item(n: 9)))\nmatch Result::Items(b.items) { Result::Items(xs) => { println(list_get(xs, 0).n) } } }");
    success(project.qi(&["run"]), "9\n\n");
}

#[test]
fn list_arguments_evaluate_once_in_source_order() {
    let project = Project::new("fun values() -> List<Int> { println(1)\nreturn List<Int>() }\nfun item() -> Int { println(2)\nreturn 7 }\nfun index() -> Int { println(3)\nreturn 0 }\nfun main() { let xs = list_append(values(), item())\nprintln(list_get(xs, index())) }");
    success(project.qi(&["run"]), "1\n2\n3\n7\n\n");
}

#[test]
fn negative_and_out_of_range_indices_report_actual_source_without_partial_stdout() {
    for index in ["-1", "0", "9223372036854775807"] {
        let project = Project::new(&format!("fun main() {{ let xs = List<Int>()\nprintln(99)\nlet value = list_get(xs, {index})\nprintln(value) }}"));
        let output = project.qi(&["run"]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            output.stdout.is_empty(),
            "failure exposed partial stdout: {output:?}"
        );
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains("src/main.qi:3:"), "{error}");
        assert!(error.contains("list_get"), "{error}");
    }
}

#[test]
fn repeated_append_cannot_bypass_cumulative_cli_budget_by_reassigning_local() {
    // Persistent chunked lists now comfortably support 2,000 appends within the CLI budget.
    let small = Project::new("fun main() { let xs = List<Int>()\nfor i in 0..2000 { xs = list_append(xs, i) }\nprintln(list_length(xs)) }");
    success(small.qi(&["run"]), "2000\n\n");

    // Reassigning a local still cannot bypass cumulative CLI execution/list budgets at large scale.
    let project = Project::new("fun main() { let xs = List<Int>()\nfor i in 0..20000 { xs = list_append(xs, i) }\nprintln(list_length(xs)) }");
    let output = project.qi(&["run"]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("LYI5025") || error.contains("LYI5023"),
        "{error}"
    );
}

#[test]
fn list_checked_path_does_not_enable_stdin_or_application_calls() {
    let project =
        Project::new("fun main() { let xs = List<Int>()\nlet text = read_line()\nprintln(text) }");
    let output = project.qi(&["run"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("LYI5024"));
    let app = Project::new("fun main() { let result = sys_read_utf8(\"x\") }");
    let output = app.qi(&["check"]);
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("application profile"));
}
