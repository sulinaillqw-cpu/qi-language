//! Source resolutions come from checked scopes and exact nominal owners.
use lyi_diagnostics::{SourceMap, Span};
use qi_frontend::{analyze, analyze_with_definitions, QiSourceFile, SourceDefinition};

fn indexed(sources: &[(&str, &str)]) -> Vec<SourceDefinition> {
    let mut map = SourceMap::new();
    let files: Vec<_> = sources
        .iter()
        .map(|(name, text)| QiSourceFile {
            name: (*name).into(),
            text: (*text).into(),
        })
        .collect();
    let ids: Vec<_> = files
        .iter()
        .map(|file| map.add_source(&file.name, &file.text))
        .collect();
    let (result, definitions) = analyze_with_definitions(&files, &ids);
    let (program, _) = result.unwrap_or_else(|errors| panic!("{errors:?}"));
    let ordinary = analyze(&files, &ids).unwrap();
    program.validate().unwrap();
    ordinary.validate().unwrap();
    // Each analysis creates a fresh schema identity. Debug includes the raw
    // type IDs, schema content and every HIR node while omitting that identity.
    assert_eq!(format!("{program:?}"), format!("{ordinary:?}"));
    definitions
}

fn span(text: &str, needle: &str, token: &str) -> (u32, u32) {
    let context = text.find(needle).unwrap();
    let start = context + needle.find(token).unwrap();
    (start as u32, (start + token.len()) as u32)
}

fn assert_resolution(
    definitions: &[SourceDefinition],
    source: &str,
    occurrence: &str,
    declaration: &str,
    token: &str,
) {
    let usage = span(source, occurrence, token);
    let target = span(source, declaration, token);
    assert!(
        definitions.iter().any(
            |entry| (entry.occurrence.start(), entry.occurrence.end()) == usage
                && (entry.declaration.start(), entry.declaration.end()) == target
        ),
        "{occurrence:?} must resolve to {declaration:?}: {definitions:?}"
    );
}

#[test]
fn lexical_bindings_assignments_loops_and_match_arms_resolve_to_own_declarations() {
    let source = r#"
enum Choice { Some(Int)
None }
fun inspect(value: Int) -> Int {
    if true {
        let item = value
        item = item + 1
        println(item)
    } else {
        let item = 9
        println(item + 2)
    }
    for index in 0..2 { println(index) }
    match Choice::Some(value) {
        Choice::Some(payload) => { println(payload) }
        Choice::None => { println(0) }
    }
    return value
}
fun main() { println(inspect(3)) }
"#;
    let definitions = indexed(&[("src/main.qi", source)]);
    assert_resolution(
        &definitions,
        source,
        "return value",
        "inspect(value:",
        "value",
    );
    assert_resolution(
        &definitions,
        source,
        "item = item +",
        "let item = value",
        "item",
    );
    assert_resolution(
        &definitions,
        source,
        "println(item)",
        "let item = value",
        "item",
    );
    assert_resolution(
        &definitions,
        source,
        "println(item + 2)",
        "let item = 9",
        "item",
    );
    assert_resolution(
        &definitions,
        source,
        "println(index)",
        "for index in",
        "index",
    );
    assert_resolution(
        &definitions,
        source,
        "println(payload)",
        "Some(payload)",
        "payload",
    );
}

#[test]
fn fields_follow_inferred_nominal_owner_and_generic_templates() {
    let source = r#"
struct Left { item: Int }
struct Right { item: String }
struct Box<T> { value: T }
fun main() {
    let left = Left(item: 3)
    let right = Right(item: "x")
    let box = Box<Right>(value: right)
    println(left.item)
    println(right.item)
    println(box.value.item)
    let values = map_put(Map<Int,String>(), 2, "two")
    println(map_get(values, 2, "missing"))
}
"#;
    let definitions = indexed(&[("src/main.qi", source)]);
    assert_resolution(
        &definitions,
        source,
        "Left(item: 3)",
        "Left { item:",
        "item",
    );
    assert_resolution(&definitions, source, "left.item)", "Left { item:", "item");
    assert_resolution(&definitions, source, "right.item)", "Right { item:", "item");
    assert_resolution(
        &definitions,
        source,
        "box.value.item)",
        "Right { item:",
        "item",
    );
    assert_resolution(
        &definitions,
        source,
        "box.value.item)",
        "Box<T> { value:",
        "value",
    );
    assert_resolution(
        &definitions,
        source,
        "map_get(values,",
        "let values =",
        "values",
    );
    for definition in &definitions {
        let declaration =
            &source[definition.declaration.start() as usize..definition.declaration.end() as usize];
        assert!(
            declaration
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
            "generated declarations must not point into user expressions: {declaration:?}"
        );
    }
}

#[test]
fn closure_captures_and_callable_fields_preserve_exact_source_tokens() {
    let source = r#"
struct Holder { callback: fun(Int) -> Int }
fun make(base: Int) -> fun(Int) -> Int {
    let adjustment = base
    return fun(amount: Int) { return adjustment + base + amount }
}
fun main() {
    let holder = Holder(callback: make(2))
    println(holder.callback(4))
    println(holder . callback(5))
}
"#;
    let definitions = indexed(&[("src/main.qi", source)]);
    assert_resolution(
        &definitions,
        source,
        "return adjustment +",
        "let adjustment =",
        "adjustment",
    );
    assert_resolution(
        &definitions,
        source,
        "+ base + amount",
        "make(base:",
        "base",
    );
    assert_resolution(&definitions, source, "+ amount }", "fun(amount:", "amount");
    assert_resolution(
        &definitions,
        source,
        "holder.callback(4)",
        "Holder { callback:",
        "callback",
    );
    assert_resolution(
        &definitions,
        source,
        "holder.callback(4)",
        "let holder =",
        "holder",
    );
    assert_resolution(
        &definitions,
        source,
        "holder . callback(5)",
        "Holder { callback:",
        "callback",
    );
    assert_resolution(
        &definitions,
        source,
        "holder . callback(5)",
        "let holder =",
        "holder",
    );
}

#[test]
fn forbidden_shadowing_has_a_diagnostic_and_keeps_only_observed_valid_bindings() {
    let source = "fun main() { let value = 1\nprintln(value)\nif true { let value = 2 } }";
    let mut map = SourceMap::new();
    let id = map.add_source("src/main.qi", source);
    let files = [QiSourceFile {
        name: "src/main.qi".into(),
        text: source.into(),
    }];
    let (result, definitions) = analyze_with_definitions(&files, &[id]);
    assert_eq!(result.unwrap_err()[0].code(), "QI4104");
    assert_resolution(
        &definitions,
        source,
        "println(value)",
        "let value = 1",
        "value",
    );
    let rejected = source.rfind("value").unwrap() as u32;
    assert!(!definitions
        .iter()
        .any(|entry| entry.declaration == Span::new(id, rejected, rejected + 5)));
}

#[test]
fn module_members_aliases_and_variants_keep_distinct_source_identities() {
    let model = "module geometry\nstruct Item { value: Int }\nenum Choice { Some(Int)\nNone }\nfun make(value: Int) -> Item { return Item(value: value) }\n";
    let main = "module app\nimport geometry as geo\nfun main() {\nlet item = geo.make(3)\nprintln(item.value)\nmatch geo.Choice::Some(2) {\ngeo.Choice::Some(payload) => { println(payload) }\ngeo.Choice::None => { println(0) }\n}\n}\n";
    let definitions = indexed(&[("src/model.qi", model), ("src/main.qi", main)]);
    let resolves = |occurrence: &str, token: &str, declaration: &str, target: &str, source: u32| {
        let occurrence = span(main, occurrence, token);
        let declaration = span(target, declaration, token);
        assert!(
            definitions.iter().any(|definition| {
                definition.occurrence.source_id() == lyi_diagnostics::SourceId::new(1)
                    && (definition.occurrence.start(), definition.occurrence.end()) == occurrence
                    && definition.declaration.source_id() == lyi_diagnostics::SourceId::new(source)
                    && (definition.declaration.start(), definition.declaration.end()) == declaration
            }),
            "missing binding for {occurrence:?}"
        );
    };
    resolves("geo.make(3)", "make", "fun make", model, 0);
    resolves("geo.make(3)", "geo", "as geo", main, 1);
    resolves("item.value)", "value", "Item { value", model, 0);
    resolves("geo.Choice::Some(2)", "Choice", "enum Choice", model, 0);
    resolves("geo.Choice::Some(2)", "Some", "Choice { Some", model, 0);
    resolves(
        "geo.Choice::Some(payload)",
        "Some",
        "Choice { Some",
        model,
        0,
    );
}

#[test]
fn generic_names_and_template_type_parameters_are_recorded_before_specialization() {
    let source = "struct Box<T> { value: T }\nfun identity<U>(value: U) -> U { return value }\nfun main() {\nlet box = Box<Int>(value: identity<Int>(3))\nprintln(box.value)\n}\n";
    let definitions = indexed(&[("src/main.qi", source)]);
    assert_resolution(&definitions, source, "Box<Int>", "struct Box", "Box");
    assert_resolution(
        &definitions,
        source,
        "identity<Int>",
        "fun identity",
        "identity",
    );
    assert_resolution(&definitions, source, "value: T", "Box<T>", "T");
    assert_resolution(&definitions, source, "value: U", "identity<U>", "U");
    assert_resolution(&definitions, source, "-> U", "identity<U>", "U");
}
