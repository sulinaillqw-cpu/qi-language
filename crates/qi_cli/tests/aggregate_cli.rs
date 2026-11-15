//! Actual Qi source exercises the CLI's finite checked aggregate pipeline.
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
    fn new(sources: &[(&str, &str)]) -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = loop {
            let root = parent.join(format!(
                "qi-aggregate-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => break root,
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create fixture: {error}"),
            }
        };
        fs::write(root.join("qi.toml"), "[project]\nname = \"aggregates\"\n").unwrap();
        fs::create_dir(root.join("src")).unwrap();
        for (name, source) in sources {
            fs::write(root.join("src").join(name), source).unwrap();
        }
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
        let stdout = read_pipe(child.stdout.take().unwrap());
        let stderr = read_pipe(child.stderr.take().unwrap());
        let start = Instant::now();
        let mut timed_out = false;
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if start.elapsed() > Duration::from_secs(10) {
                timed_out = true;
                let _ = child.kill();
                break child.wait().unwrap();
            }
            thread::sleep(Duration::from_millis(10));
        };
        let output = Output {
            status,
            stdout: stdout.join().unwrap(),
            stderr: stderr.join().unwrap(),
        };
        assert!(!timed_out, "CLI timed out: {output:?}");
        output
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
fn read_pipe(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.read_to_end(&mut bytes).unwrap();
        bytes
    })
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
fn aggregates_preserve_effects_single_scrutinee_and_named_calls_across_files() {
    let project = Project::new(&[
        (
            "a_types.qi",
            r#"
struct Nested { point: Point
empty: Empty }
enum Event { Idle
Moved(Point)
Failed(Int,String) }
fun relay(n: Nested) -> Nested { return n }
fun classify(e: Event) -> Int {
  match e {
    Event::Idle => { return 0 }
    Event::Moved(p) => { return p.x }
    Event::Failed(code, _) => { return code }
  }
}
fun fallback(e: Event) {
  match e {
    Event::Moved(_) => { println(8) }
    _ => { println(9) }
  }
}
"#,
        ),
        (
            "z_main.qi",
            r#"
struct Empty {}
struct Point { x: Int
y: Int }
fun mark(v: Int) -> Int { println(v)
return v }
fun make() { return Point(y: mark(2), x: mark(1)) }
fun event() -> Event { println(90)
return Event::Moved(make()) }
fun main() {
  let n = relay(Nested(empty: Empty(), point: make()))
  println(n.point.x)
  println(n.point.y)
  match event() {
    Event::Idle => { println(100) }
    Event::Moved(p) => { println(p.x) }
    Event::Failed(_, _) => { println(200) }
  }
  println(classify(Event::Idle))
  println(classify(Event::Moved(n.point)))
  println(classify(Event::Failed(7, "discard")))
  fallback(Event::Moved(n.point))
  fallback(Event::Failed(5, "wildcard"))
}
"#,
        ),
    ]);
    // The CLI prints the completed stdout buffer with its existing final newline.
    let expected = "2\n1\n1\n2\n90\n2\n1\n1\n0\n1\n7\n8\n9\n\n";
    for args in [&["run"][..], &["run", "--bounded"][..]] {
        success(project.qi(args), expected);
    }
}

#[test]
fn match_continue_rewriting_stops_at_inner_loops_and_break_targets_real_loop() {
    let project = Project::new(&[(
        "main.qi",
        r#"
enum E { Keep(Int)
Skip }
fun main() {
  for i in 0..3 {
    match E::Keep(i) {
      E::Keep(v) => {
        for j in 0..3 {
          match E::Keep(j) {
            E::Keep(q) => {
              if q == 0 { continue }
              if q == 2 { break }
              println(q)
            }
            _ => {}
          }
        }
        if v == 1 { continue }
        println(v)
      }
      E::Skip => { continue }
    }
  }
}
"#,
    )]);
    for args in [&["run"][..], &["run", "--bounded"][..]] {
        success(project.qi(args), "1\n0\n1\n1\n2\n\n");
    }
}

#[test]
fn source_errors_keep_qi_codes_and_member_spans_in_check_and_run() {
    let project = Project::new(&[(
        "main.qi",
        "struct Point { x: Int }\nfun main() {\n  let p = Point(x: 1)\n  println(p.missing)\n}\n",
    )]);
    for args in [&["check"][..], &["run"][..], &["run", "--bounded"][..]] {
        let output = project.qi(args);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("QI4101")
                && stderr.contains("missing")
                && stderr.contains("src/main.qi:4:13"),
            "{stderr}"
        );
    }
}

#[test]
fn schema_programs_enforce_budgets_and_input_denial_without_partial_stdout() {
    for (body, code) in [
        ("print(\"buffered\")\nwhile true {}", "LYI5021"),
        (
            "print(\"buffered\")\nlet s = read_line()\nprintln(s)",
            "LYI5024",
        ),
    ] {
        let project = Project::new(&[(
            "main.qi",
            &format!("struct Empty {{}}\nfun main() {{\n{body}\n}}"),
        )]);
        for args in [&["run"][..], &["run", "--bounded"][..]] {
            let output = project.qi(args);
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert!(output.stdout.is_empty(), "failure exposed buffered output");
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(
                stderr.contains(code) && stderr.contains("src/main.qi:"),
                "{stderr}"
            );
        }
    }
}
