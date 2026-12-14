//! Real Qi source acceptance for build/test/fmt/pack and editor integration.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    root: PathBuf,
    parent: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        loop {
            let root = parent.join(format!(
                "qi-toolchain-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self { root, parent },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create test fixture: {error}"),
            }
        }
    }
    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn project(&self, source: &str) {
        self.write("qi.toml", "[project]\nname = \"acceptance\"\n");
        self.write("src/main.qi", source);
    }
    fn qi(&self, args: &[&str]) -> Output {
        qi(&self.root, args)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(resolved) = fs::canonicalize(&self.root) {
            if resolved == self.root && resolved.parent() == Some(self.parent.as_path()) {
                let _ = fs::remove_dir_all(resolved);
            }
        }
    }
}

fn qi(directory: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(args)
        .current_dir(directory)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}
fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .replace("\r\n", "\n")
}
fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        text(&output.stdout),
        text(&output.stderr)
    );
}

#[test]
fn build_and_consume_shared_checked_artifact_outside_project() {
    let fixture = Fixture::new();
    let version = fixture.qi(&["--version"]);
    success(&version);
    assert!(text(&version.stdout).contains(&format!(
        "reads v10/v11/v12/v13/v14/v15/v16/v{}",
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
    )));
    fixture.project("fun main() {\n    println(\"制品 😀\")\n}\n");
    success(&fixture.qi(&["build", "--out", "product.lybc"]));
    let bytes = fs::read(fixture.root.join("product.lybc")).unwrap();
    assert_eq!(&bytes[..6], b"LYIBC\0");
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
    );
    let artifact = fixture.root.join("product.lybc");
    let output = qi(
        &fixture.parent,
        &["run-artifact", artifact.to_str().unwrap()],
    );
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "制品 😀");
    assert!(!fixture
        .qi(&["build", "--out", "product.lybc"])
        .status
        .success());
    assert_eq!(fs::read(&artifact).unwrap(), bytes);
    success(&fixture.qi(&["build"]));
    let cached = fixture.qi(&["build"]);
    success(&cached);
    assert!(text(&cached.stdout).contains("verified cache"));
}

#[test]
fn typed_list_artifact_roundtrips_and_bad_identity_is_rejected() {
    let fixture = Fixture::new();
    fixture.project("struct Item {\n    title: String\n}\nfun main() {\n    let rows = list_append(List<Item>(), Item(title: \"中文\"))\n    assert(list_length(rows) == 1)\n    println(\"typed\")\n}\n");
    success(&fixture.qi(&["build", "--out", "typed.lybc"]));
    let output = fixture.qi(&["run-artifact", "typed.lybc"]);
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "typed");
    let path = fixture.root.join("typed.qi.json");
    let mut identity: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    identity["artifact_sha256"] = Value::String("0".repeat(64));
    fs::write(&path, serde_json::to_vec(&identity).unwrap()).unwrap();
    let output = fixture.qi(&["run-artifact", "typed.lybc"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("SHA256"));
}

#[test]
fn pack_carries_runner_and_runs_from_unrelated_working_directory() {
    let fixture = Fixture::new();
    fixture.project("fun main() {\n    println(\"standalone\")\n}\n");
    success(&fixture.qi(&["pack", "--out", "package"]));
    let directory = fixture.root.join("package");
    let runner = directory.join(if cfg!(windows) {
        "qi-runner.exe"
    } else {
        "qi-runner"
    });
    let output = Command::new(&runner)
        .arg("run-artifact")
        .arg(directory.join("program.lybc"))
        .current_dir(&fixture.parent)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "standalone");
    let manifest: Value =
        serde_json::from_slice(&fs::read(directory.join("package.json")).unwrap()).unwrap();
    assert_eq!(manifest["architecture"], std::env::consts::ARCH);
    let preserved = fs::read(directory.join("program.lybc")).unwrap();
    assert!(!fixture.qi(&["pack", "--out", "package"]).status.success());
    assert_eq!(fs::read(directory.join("program.lybc")).unwrap(), preserved);
}

#[test]
fn qi_test_executes_source_assertions_and_preserves_same_file_helpers() {
    let fixture = Fixture::new();
    fixture.project("fun main() {\n    assert(false)\n}\nfun double(value: Int) -> Int {\n    return value * 2\n}\n");
    fixture.write(
        "tests/helper.qi",
        "fun main() {\n    assert(double(3) == 6)\n}\n",
    );
    let output = fixture.qi(&["test"]);
    success(&output);
    assert!(text(&output.stdout).contains("1 passed, 0 failed"));
    fixture.write("tests/failing.qi", "fun main() {\n    assert(false)\n}\n");
    let output = fixture.qi(&["test"]);
    assert_eq!(output.status.code(), Some(1));
    let error = text(&output.stderr);
    assert!(error.contains("1 passed, 1 failed"), "{error}");
    assert!(error.contains("tests/failing.qi"), "{error}");
}

#[test]
fn formatter_preserves_strings_comments_tokens_and_is_idempotent() {
    let fixture = Fixture::new();
    let source = "fun main() {\r\n\t// } keep comment and trailing spaces  \r\n println(\"{ // 字符串 \\\" }\")  \r\n if true {\r\nprintln(\"nested\")\r\n }\r\n}\r\n";
    fixture.project(source);
    assert_eq!(fixture.qi(&["fmt", "--check"]).status.code(), Some(1));
    assert_eq!(
        fs::read_to_string(fixture.root.join("src/main.qi")).unwrap(),
        source
    );
    success(&fixture.qi(&["fmt"]));
    let formatted = fs::read_to_string(fixture.root.join("src/main.qi")).unwrap();
    assert!(formatted.contains("    // } keep comment and trailing spaces  \r\n"));
    assert!(formatted.contains("        println(\"nested\")\r\n"));
    assert!(formatted.contains("println(\"{ // 字符串 \\\" }\")  \r\n"));
    success(&fixture.qi(&["fmt"]));
    success(&fixture.qi(&["fmt", "--check"]));
    assert_eq!(
        fs::read_to_string(fixture.root.join("src/main.qi")).unwrap(),
        formatted
    );
    success(&fixture.qi(&["run"]));
}

#[test]
fn lexical_formatter_failure_keeps_all_sources_unchanged() {
    let fixture = Fixture::new();
    let original = "fun main() {\nprintln(\"ok\")\n}\n";
    fixture.project(original);
    fixture.write(
        "src/z_invalid.qi",
        "fun broken() {\n println(\"unterminated)\n}\n",
    );
    assert!(!fixture.qi(&["fmt"]).status.success());
    assert_eq!(
        fs::read_to_string(fixture.root.join("src/main.qi")).unwrap(),
        original
    );
}

#[test]
fn local_neighbor_dependency_alias_and_nested_source_modules_work() {
    let fixture = Fixture::new();
    fixture.write(
        "app/qi.toml",
        "[project]\nname = \"app\"\n[dependencies]\nmath = { path = \"../library\" }\n",
    );
    fixture.write("app/src/main.qi", "import math.lib as math\nimport utility.counter as count\nfun main() {\n    assert(math.twice(count.value()) == 12)\n    println(\"module ok\")\n}\n");
    fixture.write(
        "app/src/utility/counter.qi",
        "module utility.counter\nfun value() -> Int {\n    return 6\n}\n",
    );
    fixture.write("library/qi.toml", "[project]\nname = \"library\"\n");
    fixture.write(
        "library/src/lib.qi",
        "module lib\nfun twice(value: Int) -> Int {\n    return value * 2\n}\n",
    );
    let output = qi(&fixture.root.join("app"), &["run"]);
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "module ok");
    success(&qi(
        &fixture.root.join("app"),
        &["build", "--out", "module.lybc"],
    ));
}

#[test]
fn local_dependency_missing_paths_cycles_and_application_sources_are_diagnosed() {
    let fixture = Fixture::new();
    fixture.project("fun main() {}\n");
    fixture.write(
        "qi.toml",
        "[project]\nname = \"app\"\n[dependencies]\nmissing = { path = \"not-present\" }\n",
    );
    let output = fixture.qi(&["check"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("cannot resolve dependency `missing`"));
    fixture.write(
        "library/qi.toml",
        "[project]\nname = \"library\"\n[dependencies]\nroot = { path = \"..\" }\n",
    );
    fixture.write(
        "library/src/lib.qi",
        "fun helper() -> Int {\n    return 1\n}\n",
    );
    fixture.write(
        "qi.toml",
        "[project]\nname = \"app\"\n[dependencies]\nlib = { path = \"library\" }\n",
    );
    let output = fixture.qi(&["check"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("dependency cycle"));
    fixture.write("library/qi.toml", "[project]\nname = \"library\"\n");
    fixture.write("library/src/main.qi", "fun main() {}\n");
    let output = fixture.qi(&["check"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("libraries use src/lib.qi"));
}

#[test]
fn editor_json_positions_instruction_origins_and_explanations_are_usable() {
    let fixture = Fixture::new();
    fixture.project("fun main() {\n    println(unknown)\n}\n");
    let output = fixture.qi(&["check", "--json"]);
    assert_eq!(output.status.code(), Some(1));
    let diagnostics: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(diagnostics["ok"], false);
    assert_eq!(
        diagnostics["diagnostics"][0]["labels"][0]["path"],
        "src/main.qi"
    );
    assert_eq!(diagnostics["diagnostics"][0]["labels"][0]["line"], 2);
    success(&fixture.qi(&["explain", "QI4101"]));
    success(&fixture.qi(&["explain", "LYI5021"]));
    fixture.project("fun main() {\n    println(\"debug\")\n}\n");
    let output = fixture.qi(&["debug"]);
    success(&output);
    assert!(text(&output.stdout).contains("src/main.qi:2:"));
    success(&fixture.qi(&["editor"]));
    let tasks: Value =
        serde_json::from_slice(&fs::read(fixture.root.join(".vscode/tasks.json")).unwrap())
            .unwrap();
    assert_eq!(tasks["tasks"].as_array().unwrap().len(), 4);
    assert!(!fixture.qi(&["editor"]).status.success());
}

#[test]
fn boolean_short_circuit_precedence_and_rhs_captures_run_on_normal_entry() {
    let fixture = Fixture::new();
    fixture.project(
        r#"enum Choice { Some(Int)
None }
fun observe(value: Bool) -> Bool {
    println("called")
    return value
}
fun main() {
    assert(!(false && (1 / 0 == 0)))
    assert(true || (1 / 0 == 0))
    assert(!false && true || false)
    assert(true || false && false)
    let a = observe(false) && observe(true)
    let b = observe(true) || observe(false)
    let c = observe(true) && observe(true)
    let d = observe(false) || observe(true)
    assert(!a && b && c && d)
    let captured = 7
    assert(true && captured == 7)
    let choice = Choice::Some(9)
    match choice {
        Choice::Some(value) => { assert(false || value == 9) }
        Choice::None => { assert(false) }
    }
}
"#,
    );
    let output = fixture.qi(&["run", "--bounded"]);
    success(&output);
    assert_eq!(
        text(&output.stdout).trim_end(),
        "called\ncalled\ncalled\ncalled\ncalled\ncalled"
    );
}

#[test]
fn nested_aggregate_enum_and_list_equality_execute_and_nominal_mismatch_rejects() {
    let fixture = Fixture::new();
    fixture.project(
        r#"enum Flag { Value(Int)
Empty }
struct Row { title: String
flags: List<Flag> }
fun main() {
    let one = Row(title: "相等😀", flags: list_append(List<Flag>(), Flag::Value(3)))
    let same = Row(title: "相等😀", flags: list_append(List<Flag>(), Flag::Value(3)))
    let other = Row(title: "相等😀", flags: list_append(List<Flag>(), Flag::Value(4)))
    assert(one == same)
    assert(one != other)
    assert(Flag::Empty != Flag::Value(0))
}

"#,
    );
    success(&fixture.qi(&["run", "--bounded"]));
    success(&fixture.qi(&["build", "--out", "aggregate.lybc"]));
    success(&fixture.qi(&["run-artifact", "aggregate.lybc"]));
    fixture.project("struct First { value: Int }\nstruct Second { value: Int }\nfun main() {\n    assert(First(value: 1) == Second(value: 1))\n}\n");
    let output = fixture.qi(&["check"]);
    assert!(!output.status.success());
    assert!(text(&output.stderr).contains("QI4201"));
}

#[test]
fn generic_functions_types_and_immutable_closure_captures_execute() {
    let fixture = Fixture::new();
    fixture.project(
        r#"struct Box<T> { value: T }
enum Maybe<T> { None
Some(T) }
fun id<T>(value: T) -> T { return value }
fun main() {
    let number = id(7)
    assert(id<Int>(number) == 7)
    assert(id<String>("generic") == "generic")
    let box = Box<Int>(value: number)
    let maybe = Maybe<Int>::Some(box.value)
    match maybe {
        Maybe<Int>::None => { assert(false) }
        Maybe<Int>::Some(value) => { assert(value == 7) }
    }
    let base = 4
    let add = fun(value: Int) -> Int { return base + value }
    base = 100
    assert(add(3) == 7)
    let twice = fun(value: Int) -> Int { return add(add(value)) }
    assert(twice(1) == 9)
}
"#,
    );
    success(&fixture.qi(&["run", "--bounded"]));
    success(&fixture.qi(&["build", "--out", "generic.lybc"]));
    success(&fixture.qi(&["run-artifact", "generic.lybc"]));
}

#[test]
fn map_association_equality_replacement_removal_and_eager_fallback_execute() {
    let fixture = Fixture::new();
    fixture.project(
        r#"fun fallback() -> Int {
    println("fallback")
    return -1
}
fun main() {
    let first = map_put(map_put(Map<String,Int>(), "a", 1), "b", 2)
    let reverse = map_put(map_put(Map<String,Int>(), "b", 2), "a", 1)
    assert(first == reverse)
    assert(map_put(reverse, "a", 9) != first)
    assert(map_length(first) == 2)
    assert(map_contains(first, "a"))
    assert(map_get(first, "a", fallback()) == 1)
    let removed = map_remove(first, "a")
    assert(map_length(removed) == 1)
    assert(map_length(first) == 2)
    assert(map_get(removed, "a", -1) == -1)
}
"#,
    );
    let output = fixture.qi(&["run", "--bounded"]);
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "fallback");
}

#[test]
fn finite_float_source_and_latest_artifact_preserve_values_and_reject_nonfinite_literals() {
    let fixture = Fixture::new();
    fixture.project("fun main() {\n    println(1.5 + 2.5)\n}\n");
    let scalar = fixture.qi(&["run"]);
    success(&scalar);
    assert_eq!(text(&scalar.stdout).trim_end(), "4.0");
    fixture.project("fun main() {\n    let value = 1.25e2\n    let values = list_append(List<Float>(), value / 2.0)\n    assert(list_get(values, 0) == 62.5)\n    assert(float_to_int(int_to_float(7)) == 7)\n    println(float_to_string(value))\n}\n");
    let checked = fixture.qi(&["run", "--bounded"]);
    success(&checked);
    assert_eq!(text(&checked.stdout).trim_end(), "125.0");
    success(&fixture.qi(&["build", "--out", "float.lybc"]));
    let identity: Value =
        serde_json::from_slice(&fs::read(fixture.root.join("float.qi.json")).unwrap()).unwrap();
    assert_eq!(
        identity["artifact_format"],
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
    );
    let artifact = fixture.qi(&["run-artifact", "float.lybc"]);
    success(&artifact);
    assert_eq!(text(&artifact.stdout), text(&checked.stdout));
    fixture.project("fun main() {\n    let invalid = 1e309\n}\n");
    let rejected = fixture.qi(&["check"]);
    assert!(!rejected.status.success());
    assert!(text(&rejected.stderr).contains("QI4202"));
}

#[test]
fn legacy_v10_and_non_float_v11_artifacts_remain_consumable() {
    use lyi_diagnostics::SourceMap;
    let fixture = Fixture::new();
    let source = "fun main() {\n    println(\"compat\")\n}\n";
    fixture.project(source);
    let mut map = SourceMap::new();
    let id = map.add_source("src/main.qi", source);
    let typed = qi_frontend::analyze(
        &[qi_frontend::QiSourceFile {
            name: "src/main.qi".into(),
            text: source.into(),
        }],
        &[id],
    )
    .unwrap();
    let legacy = lyi_bytecode::lower_typed_program(&typed).unwrap();
    lyi_build::write_artifact(&legacy, &fixture.root.join("legacy-v10.lybc")).unwrap();
    let old = fixture.qi(&["run-artifact", "legacy-v10.lybc"]);
    success(&old);
    assert_eq!(text(&old.stdout).trim_end(), "compat");
    success(&fixture.qi(&["build", "--artifact-version", "16", "--out", "compat16.lybc"]));
    // The 4-section v16 envelope shares the 128-byte header with v11..v16. Select its
    // historical envelope version to exercise the actual v11 decoder path.
    let mut v11 = fs::read(fixture.root.join("compat16.lybc")).unwrap();
    let start = lyi_build::ARTIFACT_MAGIC.len();
    v11[start..start + 2].copy_from_slice(&lyi_build::NEW_ARTIFACT_FORMAT_VERSION.to_le_bytes());
    fs::write(fixture.root.join("compat-v11.lybc"), v11).unwrap();
    let old = fixture.qi(&["run-artifact", "compat-v11.lybc"]);
    success(&old);
    assert_eq!(text(&old.stdout).trim_end(), "compat");
}

#[test]
fn expanding_generic_recursion_returns_the_specific_compiler_limit() {
    let fixture = Fixture::new();
    fixture.project("struct Box<T> { value: T }\nfun expand<T>(value: T) -> Int {\n    return expand<Box<T>>(Box<T>(value: value))\n}\nfun main() {\n    println(expand<Int>(1))\n}\n");
    let output = fixture.qi(&["check"]);
    assert!(!output.status.success());
    assert!(
        text(&output.stderr).contains("QI4403"),
        "{}",
        text(&output.stderr)
    );
}

#[test]
fn thousand_entry_primitive_map_fits_the_original_cli_profile() {
    for size in [10, 100, 1000] {
        let fixture = Fixture::new();
        fixture.project(&format!("fun main() {{\n    let entries = Map<Int,Int>()\n    for key in 0..{size} {{\n        entries = map_put(entries, key, key * 2)\n    }}\n    assert(map_length(entries) == {size})\n}}\n"));
        let started = std::time::Instant::now();
        let output = fixture.qi(&["run", "--bounded", "--metrics"]);
        let elapsed = started.elapsed().as_micros();
        let metrics: Value = serde_json::from_slice(if output.status.success() {
            &output.stdout
        } else {
            &output.stderr
        })
        .unwrap();
        assert!(metrics["usage"]["instructions"].is_u64());
        eprintln!(
            "QI_MAP_SAMPLE {}",
            serde_json::json!({"records": size, "elapsed_microseconds": elapsed,
            "exit_code": output.status.code(), "stdout": text(&output.stdout), "stderr": text(&output.stderr),
            "usage": metrics["usage"], "profile": {"max_instructions": 100000, "deadline_ms": 1000}, "algorithm": "bulk immutable updates with native primitive-key lookup"})
        );
        success(&output);
        assert_eq!(metrics["outcome"], "ok");
        assert!(metrics["usage"]["instructions"].as_u64().unwrap() < 100000);
    }
}
