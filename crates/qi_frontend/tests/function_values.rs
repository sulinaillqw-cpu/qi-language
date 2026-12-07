use lyi_diagnostics::{Diagnostic, SourceMap};
use lyi_hir::schema::RawDeclKind;
use qi_frontend::{analyze, QiSourceFile};

fn result(sources: &[(&str, &str)]) -> Result<lyi_hir::TypedProgram, Vec<Diagnostic>> {
    let mut map = SourceMap::new();
    let ids = sources
        .iter()
        .map(|(name, text)| map.add_source(*name, *text))
        .collect::<Vec<_>>();
    let files = sources
        .iter()
        .map(|(name, text)| QiSourceFile {
            name: (*name).into(),
            text: (*text).into(),
        })
        .collect::<Vec<_>>();
    analyze(&files, &ids)
}

fn accepted(source: &str) -> lyi_hir::TypedProgram {
    let program = result(&[("src/main.qi", source)]).unwrap_or_else(|errors| panic!("{errors:?}"));
    program
        .validate()
        .expect("function values preserve valid HIR");
    program
}

#[test]
fn escaping_captures_and_all_source_containers_validate() {
    accepted(
        r#"
struct Holder { callback: fun(Int) -> Int }
enum Callback { Found(fun(Int) -> Int) }
fun make(base: Int) -> fun(Int) -> Int {
    return fun(value: Int) { return base + value }
}
fun apply(callback: fun(Int) -> Int, value: Int) -> Int { return callback(value) }
fun main() {
    let callback = make(3)
    let copied = callback
    callback = make(10)
    assert(copied(2) == 5)
    assert(apply(callback, 2) == 12)
    let holder = Holder(callback: copied)
    assert(holder.callback(2) == 5)
    let callbacks = list_append(List<fun(Int) -> Int>(), copied)
    assert(list_get(callbacks, 0)(2) == 5)
    let map = map_put(Map<String,fun(Int) -> Int>(), "callback", copied)
    assert(map_get(map, "callback", callback)(2) == 5)
    match Callback::Found(copied) {
        Callback::Found(found) => { assert(found(2) == 5) }
    }
    assert(make(4)(2) == 6)
}
"#,
    );
}

#[test]
fn structural_signatures_intern_across_spans_and_unit_spellings() {
    let program = accepted(
        r#"
struct Callbacks {
    first: fun(Int) -> Int
    second: fun(Int) -> Int
    unit_first: fun(Int)
    unit_second: fun(Int) -> Unit
}
fun increment(value: Int) -> Int { return value + 1 }
fun consume(value: Int) { assert(value > 0) }
fun main() {
    let callbacks = Callbacks(first: increment, second: increment, unit_first: consume, unit_second: consume)
    assert(callbacks.first(2) == 3)
    callbacks.unit_second(2)
}
"#,
    );
    let schema = program.schema().unwrap();
    let count = (0..schema.declaration_count())
        .filter(|index| {
            matches!(
                schema
                    .declaration(&schema.type_id(*index as u32).unwrap())
                    .unwrap()
                    .kind,
                RawDeclKind::Function { .. }
            )
        })
        .count();
    assert_eq!(count, 2);
}

#[test]
fn function_signature_edges_can_reference_the_containing_nominal_type() {
    accepted(
        r#"
struct Node { visit: fun(Node) -> Int }
fun visit(node: Node) -> Int { return 7 }
fun main() {
    let node = Node(visit: visit)
    assert(node.visit(node) == 7)
}
"#,
    );
}

#[test]
fn module_function_references_and_captured_field_calls_resolve_lexically() {
    let program = result(&[
        (
            "src/main.qi",
            r#"
import numbers as numbers
struct Holder { callback: fun(Int) -> Int }
fun main() {
    let callback = numbers.increment
    let holder = Holder(callback: callback)
    let use_holder = fun(value: Int) -> Int { return holder.callback(value) }
    let numbers = holder
    let use_shadow = fun(value: Int) -> Int { return numbers.callback(value) }
    assert(use_holder(2) == 3)
    assert(use_shadow(3) == 4)
}
"#,
        ),
        (
            "src/numbers.qi",
            "module numbers\nfun increment(value: Int) -> Int { return value + 1 }",
        ),
    ])
    .unwrap_or_else(|errors| panic!("{errors:?}"));
    program.validate().unwrap();
}

#[test]
fn generic_signatures_and_explicit_generic_function_references_validate() {
    accepted(
        r#"
fun identity<T>(value: T) -> T { return value }
fun twice<T>(callback: fun(T) -> T, value: T) -> T { return callback(callback(value)) }
fun main() {
    let identity_int = identity<Int>
    assert(twice(identity_int, 4) == 4)
    let plus = identity(fun(value: Int) { return value + 1 })
    assert(twice(plus, 4) == 6)
}
"#,
    );
}

#[test]
fn generic_closure_return_inference_preserves_negated_operand_types() {
    accepted(
        r#"
fun identity<T>(value: T) -> T { return value }
fun main() {
    let floating = identity(fun() { return -1.5 })
    let integer = identity(fun() { return -2 })
    let negated_parameter = identity(fun(value: Float) { return -value })
    assert(floating() == -1.5)
    assert(integer() == -2)
    assert(negated_parameter(2.5) == -2.5)
}
"#,
    );
}

#[test]
fn fixed_container_results_keep_the_previous_list_element_boundary() {
    for name in ["Unit", "OptionInt", "ResultInt"] {
        let source = format!("fun main() {{ let values = List<{name}>() }}");
        let errors = result(&[("src/main.qi", &source)]).unwrap_err();
        assert_eq!(errors[0].code(), "QI4101", "{errors:?}");
        assert!(errors[0]
            .message()
            .contains(&format!("unknown type `{name}`")));
    }
}

#[test]
fn generic_closure_inference_agrees_for_field_calls_and_parenthesized_calls() {
    accepted(
        r#"
struct Holder { callback: fun() -> Int }
fun identity<T>(value: T) -> T { return value }
fun main() {
    let holder = Holder(callback: fun() -> Int { return 7 })
    let direct = identity(fun() { return holder.callback() })
    let parenthesized = identity(fun() { return (holder.callback)() })
    assert(direct() == parenthesized())
}
"#,
    );
}

#[test]
fn generic_closure_return_inference_binds_enum_payloads_in_each_arm() {
    accepted(
        r#"
enum Item { Found(Int) }
fun identity<T>(value: T) -> T { return value }
fun main() {
    let value = "outer"
    let callback = identity(fun(item: Item) {
        match item { Item::Found(value) => { return value } }
    })
    assert(callback(Item::Found(3)) == 3)
    assert(value == "outer")
}
"#,
    );
}

#[test]
fn generic_unit_callback_returns_normalize_omitted_and_explicit_unit() {
    accepted(
        r#"
fun execute<T>(callback: fun() -> T) { callback() }
fun main() {
    execute(fun() { assert(true) })
    execute(fun() -> Unit { assert(true) })
    execute<Unit>(fun() { assert(true) })
}
"#,
    );
}

#[test]
fn signature_mismatch_readonly_captures_and_function_equality_are_rejected() {
    for (source, code) in [
        ("fun main() { let n = 1\nn(2) }", "QI4102"),
        ("fun main() { let base = 1\nlet f = fun(x: Int) -> Int { base = x\nreturn base } }", "QI4110"),
        ("fun take(f: fun(Int) -> Int) {}\nfun main() { take(fun(x: String) -> Int { return 1 }) }", "QI4102"),
        ("fun main() { let f = fun(x: Int) -> Int { return x }\nassert(f == f) }", "QI4201"),
        ("fun main() { let f = fun(x: Unit) {} }", "QI4102"),
    ] {
        let errors = result(&[("src/main.qi", source)]).unwrap_err();
        assert_eq!(errors[0].code(), code, "{errors:?}");
    }
}
