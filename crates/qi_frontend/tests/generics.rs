use lyi_diagnostics::SourceMap;
use qi_frontend::{analyze, QiSourceFile};

fn result(source: &str) -> Result<lyi_hir::TypedProgram, Vec<lyi_diagnostics::Diagnostic>> {
    let mut sources = SourceMap::new();
    let id = sources.add_source("src/main.qi", source);
    analyze(
        &[QiSourceFile {
            name: "src/main.qi".into(),
            text: source.into(),
        }],
        &[id],
    )
}

fn accepted(source: &str) -> lyi_hir::TypedProgram {
    let program = result(source).unwrap_or_else(|errors| panic!("{errors:?}"));
    program
        .validate()
        .expect("specializations preserve valid HIR");
    program
}

#[test]
fn explicit_and_inferred_functions_share_concrete_type_instances() {
    let program = accepted(
        r#"
struct Box<T> { value: T }
enum Maybe<T> { None
Some(T) }
fun identity<T>(value: T) -> T { return value }
fun wrap<T>(value: T) -> Box<T> { return Box<T>(value: value) }
fun main() {
    let a = wrap<Int>(identity(4))
    let b = Box<Int>(value: identity<Int>(4))
    assert(a == b)
    let optional = Maybe<Int>::Some(a.value)
    match optional {
        Maybe<Int>::None => {}
        Maybe<Int>::Some(n) => { println(n) }
    }
}
"#,
    );
    assert_eq!(program.schema().unwrap().declaration_count(), 2);
    assert_eq!(
        program
            .functions
            .iter()
            .filter(|function| function.name.contains("$identity"))
            .count(),
        1
    );
}

#[test]
fn generic_empty_structs_and_annotated_recursion_are_supported() {
    accepted(
        r#"
struct Empty<T> {}
fun repeat<T>(value: T, count: Int) -> T {
    if count == 0 { return value }
    return repeat<T>(value, count - 1)
}
fun main() {
    let empty = Empty<Int>()
    assert(empty == Empty<Int>())
    println(repeat<String>("kept", 3))
}
"#,
    );
}

#[test]
fn arity_type_mismatch_and_uninferable_arguments_report_errors() {
    for (source, code) in [
        ("fun id<T>(x: T) -> T { return x }\nfun main() { let x = id<Int,String>(1) }", "QI4402"),
        ("fun id<T>(x: T) -> T { return x }\nfun main() { let x = id<Int>(\"bad\") }", "QI4102"),
        ("fun make<T>() -> Int { return 1 }\nfun main() { let x = make() }", "QI4402"),
        ("struct Box<T> { x: T }\nfun take(x: Box) {}\nfun main() {}", "QI4402"),
        ("fun duplicate<T,T>(x: T) -> T { return x }\nfun main() {}", "QI4401"),
        ("fun duplicate<T>(x: T) -> T { return x }\nfun duplicate(x: Int) -> Int { return x }\nfun main() {}", "QI4003"),
    ] {
        let errors = result(source).unwrap_err();
        assert_eq!(errors[0].code(), code, "{errors:?}");
    }
}

#[test]
fn growing_recursive_instances_stop_at_the_expansion_budget() {
    let errors = result(
        r#"
fun grow<T>(value: T) -> Int {
    return grow<List<T>>(list_append(List<T>(), value))
}
fun main() { println(grow<Int>(1)) }
"#,
    )
    .unwrap_err();
    assert_eq!(errors[0].code(), "QI4403", "{errors:?}");
}

#[test]
fn maps_lower_to_closed_nominal_values_and_typed_helpers() {
    accepted(
        r#"
fun main() {
    let original = Map<String,Int>()
    let values = map_put(original, "first", 1)
    values = map_put(values, "second", 2)
    values = map_put(values, "first", 7)
    assert(map_length(original) == 0)
    assert(map_get(values, "first", -1) == 7)
    assert(map_contains(values, "second"))
    let removed = map_remove(values, "first")
    assert(map_length(removed) == 1)
    assert(map_get(removed, "first", -1) == -1)
    let reordered = map_put(map_put(Map<String,Int>(), "second", 2), "first", 7)
    assert(values == reordered)
    assert(map_put(values, "first", 8) != reordered)
}
"#,
    );
}

#[test]
fn map_type_errors_and_representation_construction_are_rejected() {
    for (source, code) in [
        (
            "fun main() { let m = Map<String,Int>()\nlet bad = map_put(m, 1, 2) }",
            "QI4102",
        ),
        (
            "fun main() { let bad = Map<String,Int>(entries: List<Int>()) }",
            "QI4401",
        ),
        (
            "fun main() { let bad = MapEntry<String,Int>(key: \"x\", value: 1) }",
            "QI4401",
        ),
        (
            "fun main() { let bad = _qi_generic_type_map_0() }",
            "QI3001",
        ),
    ] {
        assert_eq!(result(source).unwrap_err()[0].code(), code);
    }
}

#[test]
fn local_closures_capture_values_and_can_call_captured_closures() {
    accepted(
        r#"
enum Input { Value(Int) }
fun main() {
    let base = 3
    let add = fun(value: Int) -> Int { return base + value }
    base = 100
    let twice = fun(value: Int) -> Int { return add(value) + add(value) }
    assert(add(4) == 7)
    assert(twice(4) == 14)
    match Input::Value(5) {
        Input::Value(value) => {
            let captured = fun(extra: Int) { return value + extra }
            assert(captured(2) == 7)
        }
    }
    let nested = fun(a: Int) -> Int {
        let inner = fun(b: Int) -> Int { return a + b }
        return inner(2)
    }
    assert(nested(4) == 6)
}
"#,
    );
}

#[test]
fn copied_closures_keep_their_function_type() {
    accepted("fun main() { let f = fun(x: Int) -> Int { return x }\nlet copy = f\nassert(copy(3) == 3) }");
}

#[test]
fn signature_changes_and_bad_closure_calls_are_rejected() {
    for (source, code) in [
        (
            "fun main() { let f = fun(x: Int) -> Int { return x }\nf = 2 }",
            "QI4102",
        ),
        (
            "fun main() { let f = fun(x: Int) -> Int { return x }\nprintln(f(\"bad\")) }",
            "QI4102",
        ),
        (
            "fun main() { let f = fun(x: Int) -> Int { return x }\nprintln(f()) }",
            "QI4006",
        ),
        (
            "fun main() { let f = fun(x: Int) -> Int { if x > 0 { return x } } }",
            "QI4108",
        ),
    ] {
        assert_eq!(result(source).unwrap_err()[0].code(), code);
    }
}
