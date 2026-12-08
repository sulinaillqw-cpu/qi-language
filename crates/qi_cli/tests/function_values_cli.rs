//! Real Qi processes exercise first-class functions and the v13 artifact path.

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
    fn new(source: &str) -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        loop {
            let root = parent.join(format!(
                "qi-function-values-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => {
                    fs::create_dir(root.join("src")).unwrap();
                    fs::write(
                        root.join("qi.toml"),
                        "[project]\nname = \"function_values_acceptance\"\n",
                    )
                    .unwrap();
                    fs::write(root.join("src/main.qi"), source).unwrap();
                    return Self { root, parent };
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("create function fixture: {error}"),
            }
        }
    }

    fn qi(&self, arguments: &[&str]) -> Output {
        qi(&self.root, arguments)
    }

    fn write(&self, relative: &str, source: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }

    fn run(&self) -> String {
        let output = self.qi(&["run", "--bounded"]);
        success(&output);
        text(&output.stdout)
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

fn qi(directory: &Path, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(arguments)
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
fn returned_lambdas_named_references_and_specialized_generic_references_execute() {
    let fixture = Fixture::new(
        r#"fun increment(value: Int) -> Int { return value + 1 }
fun identity<T>(value: T) -> T { return value }
fun maker(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}
fun main() {
    let named = increment
    let generic = identity<Int>
    assert(named(4) == 5)
    assert(generic(9) == 9)
    let returned = maker(7)
    assert(returned(5) == 12)
    assert(maker(2)(3) == 5)
    println("function values")
}
"#,
    );
    assert_eq!(fixture.run().trim_end(), "function values");
}

#[test]
fn higher_order_compose_returns_and_captures_function_arguments() {
    let fixture = Fixture::new(
        r#"fun increment(value: Int) -> Int { return value + 1 }
fun double(value: Int) -> Int { return value * 2 }
fun apply(callback: fun(Int)->Int, value: Int) -> Int {
    return callback(value)
}
fun compose(first: fun(Int)->Int, second: fun(Int)->Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return first(second(value)) }
}
fun main() {
    let callback = compose(increment, double)
    assert(callback(3) == 7)
    assert(apply(callback, 4) == 9)
    assert(compose(double, compose(increment, increment))(3) == 10)
    assert(apply(fun(value: Int) -> Int { return value - 2 }, 8) == 6)
}
"#,
    );
    fixture.run();
}

#[test]
fn functions_are_stored_in_struct_enum_list_and_map_and_called_after_reading() {
    let fixture = Fixture::new(
        r#"struct Holder { callback: fun(Int)->Int }
enum Callback { Missing
Found(fun(Int)->Int) }
fun increment(value: Int) -> Int { return value + 1 }
fun maker(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}
fun main() {
    let holder = Holder(callback: maker(10))
    assert(holder.callback(3) == 13)
    let optional = Callback::Found(increment)
    match optional {
        Callback::Missing => { assert(false) }
        Callback::Found(callback) => { assert(callback(3) == 4) }
    }
    let callbacks = list_append(list_append(List<fun(Int)->Int>(), increment), maker(20))
    assert(list_get(callbacks, 0)(4) == 5)
    assert(list_get(callbacks, 1)(4) == 24)
    let fallback = maker(100)
    let mapping = map_put(Map<String,fun(Int)->Int>(), "加法😀", maker(30))
    assert(map_get(mapping, "加法😀", fallback)(5) == 35)
    assert(map_get(mapping, "missing", fallback)(5) == 105)
    assert(map_contains(mapping, "加法😀"))
    assert(map_length(mapping) == 1)
}
"#,
    );
    fixture.run();
}

#[test]
fn captures_keep_their_values_after_source_and_function_bindings_are_reassigned() {
    let fixture = Fixture::new(
        r#"fun main() {
    let base = 3
    let first = fun(value: Int) -> Int { return base + value }
    base = 100
    assert(first(2) == 5)
    let callback = first
    let captured = fun(value: Int) -> Int { return callback(value) }
    callback = fun(value: Int) -> Int { return value * 10 }
    assert(callback(2) == 20)
    assert(captured(2) == 5)
    assert(first(2) == 5)
    let saved = callback
    callback = first
    assert(saved(2) == 20)
    assert(callback(2) == 5)
}
"#,
    );
    fixture.run();
}

#[test]
fn indirect_call_evaluates_callee_then_arguments_from_left_to_right_once() {
    let fixture = Fixture::new(
        r#"fun callee() -> fun(Int,Int)->Int {
    println("callee")
    return fun(first: Int, second: Int) -> Int {
        println("body")
        return first * 10 + second
    }
}
fun argument(name: String, value: Int) -> Int {
    println(name)
    return value
}
fun main() {
    assert(callee()(argument("first", 2), argument("second", 3)) == 23)
}
"#,
    );
    assert_eq!(fixture.run().trim_end(), "callee\nfirst\nsecond\nbody");
}

#[test]
fn returned_function_environment_retains_aggregate_and_function_captures() {
    let fixture = Fixture::new(
        r#"struct Payload { title: String
value: Int }
fun create(base: Int) -> fun(Int)->Int {
    let payload = Payload(title: "环境😀", value: base)
    let values = list_append(List<Int>(), base + 1)
    let local = fun(value: Int) -> Int { return payload.value + value }
    return fun(value: Int) -> Int {
        assert(payload.title == "环境😀")
        return local(value) + list_get(values, 0)
    }
}
fun main() {
    let first = create(3)
    let second = create(20)
    assert(first(2) == 9)
    assert(second(2) == 43)
    assert(first(4) == 11)
}
"#,
    );
    fixture.run();
}

#[test]
fn unit_returning_function_values_execute_through_typed_parameters() {
    let fixture = Fixture::new(
        r#"fun display(value: Int) { println(value) }
fun apply(callback: fun(Int), value: Int) {
    callback(value)
}
fun main() {
    apply(display, 7)
    apply(fun(value: Int) { println(value + 1) }, 8)
}
"#,
    );
    assert_eq!(fixture.run().trim_end(), "7\n9");
}

#[test]
fn v13_checked_artifact_retains_returned_and_aggregate_function_values_outside_project() {
    let fixture = Fixture::new(
        r#"struct Holder { callback: fun(Int)->Int }
fun make(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}
fun main() {
    let holder = Holder(callback: make(40))
    let callbacks = list_append(List<fun(Int)->Int>(), holder.callback)
    assert(list_get(callbacks, 0)(2) == 42)
    println("v13 函数值😀")
}
"#,
    );
    let source_output = fixture.run();
    success(&fixture.qi(&["build", "--out", "functions-v13.lybc"]));
    let artifact_path = fixture.root.join("functions-v13.lybc");
    let bytes = fs::read(&artifact_path).unwrap();
    assert_eq!(&bytes[..6], b"LYIBC\0");
    assert_eq!(
        u16::from_le_bytes([bytes[6], bytes[7]]),
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
    );
    let identity: Value =
        serde_json::from_slice(&fs::read(fixture.root.join("functions-v13.qi.json")).unwrap())
            .unwrap();
    assert_eq!(
        identity["artifact_format"],
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION
    );
    let output = qi(
        &fixture.parent,
        &["run-artifact", artifact_path.to_str().unwrap()],
    );
    success(&output);
    assert_eq!(text(&output.stdout), source_output);
}

#[test]
fn incompatible_signatures_noncallable_values_and_arity_have_specific_diagnostics() {
    let cases = [
        (
            "argument signature",
            "fun accept(callback: fun(Int)->Int) {}\nfun main() {\n    accept(fun(value: String)->Int { return 1 })\n}\n",
            "QI4102",
        ),
        (
            "return signature",
            "fun make() -> fun(Int)->Int {\n    return fun(value: Int)->String { return \"wrong\" }\n}\nfun main() {}\n",
            "QI4102",
        ),
        (
            "assignment signature",
            "fun main() {\n    let callback = fun(value: Int)->Int { return value }\n    callback = fun(value: String)->Int { return 1 }\n}\n",
            "QI4102",
        ),
        (
            "argument value",
            "fun main() {\n    let callback = fun(value: Int)->Int { return value }\n    callback(\"wrong\")\n}\n",
            "QI4102",
        ),
        (
            "noncallable value",
            "fun main() {\n    let value = 3\n    value(2)\n}\n",
            "QI4102",
        ),
        (
            "wrong arity",
            "fun main() {\n    let callback = fun(value: Int)->Int { return value }\n    callback()\n}\n",
            "QI4006",
        ),
    ];
    for (name, source, code) in cases {
        let fixture = Fixture::new(source);
        let output = fixture.qi(&["check"]);
        assert!(!output.status.success(), "{name} unexpectedly accepted");
        assert!(
            text(&output.stderr).contains(code),
            "{name} expected {code}, stderr={}",
            text(&output.stderr)
        );
    }
}

#[test]
fn unknown_function_reference_and_mutation_of_captured_environment_are_rejected() {
    let cases = [
        (
            "fun main() {\n    let callback = missing_function\n}\n",
            "QI4101",
        ),
        (
            "fun main() {\n    let base = 3\n    let callback = fun(value: Int)->Int {\n        base = value\n        return base\n    }\n}\n",
            "QI4110",
        ),
    ];
    for (source, code) in cases {
        let fixture = Fixture::new(source);
        let output = fixture.qi(&["check"]);
        assert!(!output.status.success());
        assert!(
            text(&output.stderr).contains(code),
            "expected {code}, stderr={}",
            text(&output.stderr)
        );
    }
}

#[test]
fn ordinary_run_executes_standard_library_function_references() {
    let fixture = Fixture::new(
        r#"fun main() {
    let stringify = int_to_string
    let ensure = assert
    ensure(true)
    ensure(stringify(7) == "7")
    println(stringify(7))
}
"#,
    );
    let output = fixture.qi(&["run"]);
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "7");
}

#[test]
fn ordinary_run_calls_returned_closure_from_neighbor_path_dependency() {
    let fixture = Fixture::new("fun main() {}\n");
    fixture.write(
        "app/qi.toml",
        "[project]\nname = \"function_consumer\"\n[dependencies]\nhelpers = { path = \"../library\" }\n",
    );
    fixture.write(
        "app/src/main.qi",
        r#"import helpers.lib as h
struct Holder { callback: fun(Int)->Int }
fun main() {
    let callback = h.maker(3)
    assert(callback(2) == 5)
    assert(h.maker(4)(3) == 7)
    let holder = Holder(callback: h.maker(20))
    assert(holder.callback(2) == 22)
    println("dependency closure")
}
"#,
    );
    fixture.write(
        "library/qi.toml",
        "[project]\nname = \"function_library\"\nversion = \"0.1.0\"\n",
    );
    fixture.write(
        "library/src/lib.qi",
        r#"module lib
fun maker(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}
"#,
    );
    let output = qi(&fixture.root.join("app"), &["run"]);
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "dependency closure");
}

#[test]
fn qi_test_retains_function_typed_helpers_when_replacing_root_main() {
    let fixture = Fixture::new(
        r#"fun main() {
    assert(false)
}
fun make(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}
fun invoke(callback: fun(Int)->Int, value: Int) -> Int {
    return callback(value)
}
"#,
    );
    fixture.write(
        "tests/callback.qi",
        r#"fun main() {
    let callback = make(3)
    assert(invoke(callback, 2) == 5)
    assert(invoke(fun(value: Int) -> Int { return value * 2 }, 4) == 8)
}
"#,
    );
    let output = fixture.qi(&["test"]);
    success(&output);
    assert!(
        text(&output.stdout).contains("1 passed, 0 failed"),
        "{}",
        text(&output.stdout)
    );
}

#[test]
fn ordinary_run_selects_checked_execution_for_function_values_and_reassignment() {
    let fixture = Fixture::new(
        r#"fun main() {
    let base = 4
    let callback = fun(value: Int) -> Int { return base + value }
    base = 90
    let captured = callback
    callback = fun(value: Int) -> Int { return value * 2 }
    assert(captured(3) == 7)
    assert(callback(3) == 6)
    println(captured(5))
}
"#,
    );
    let output = fixture.qi(&["run"]);
    success(&output);
    assert_eq!(text(&output.stdout).trim_end(), "9");
}
