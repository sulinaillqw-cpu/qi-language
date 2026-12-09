//! Source-level nominal aggregates, arm scopes, and diagnostic origins.
use lyi_diagnostics::{Diagnostic, SourceMap};
use lyi_hir::{LocalBindingKind, Type, TypedExprKind, TypedProgram, TypedStmtKind};
use qi_frontend::{analyze, QiSourceFile};

fn analyze_sources(sources: &[(&str, &str)]) -> (SourceMap, Result<TypedProgram, Vec<Diagnostic>>) {
    let mut map = SourceMap::new();
    let mut files = Vec::new();
    let mut ids = Vec::new();
    for &(name, text) in sources {
        ids.push(map.add_source(name, text));
        files.push(QiSourceFile {
            name: name.into(),
            text: text.into(),
        });
    }
    (map, analyze(&files, &ids))
}

fn accepted(sources: &[(&str, &str)]) -> TypedProgram {
    let (map, result) = analyze_sources(sources);
    let program = result.unwrap_or_else(|errors| {
        panic!(
            "{}",
            errors
                .iter()
                .map(|e| e.render(&map))
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    program.validate().expect("frontend HIR validates");
    program
}

fn rejected(source: &str, code: &str, fragment: &str, token: Option<&str>) {
    let (map, result) = analyze_sources(&[("src/main.qi", source)]);
    let errors = result.expect_err("source must be rejected");
    assert_eq!(errors.len(), 1);
    let error = &errors[0];
    let rendered = error.render(&map);
    assert_eq!(error.code(), code, "{rendered}");
    assert!(rendered.contains(fragment), "{rendered}");
    if let Some(token) = token {
        let span = error.labels()[0].span();
        assert_eq!(
            &source[span.start() as usize..span.end() as usize],
            token,
            "{rendered}"
        );
    }
}

#[test]
fn forward_types_share_one_schema_and_initializers_keep_source_order() {
    let program = accepted(&[
        ("src/a.qi", "struct Boxed { point: Point }\nfun make(p: Point) { return Boxed(point: p) }\nfun main() { let b = make(Point(y: 2, x: 1))\nprintln(b.point.x) }"),
        ("src/z.qi", "struct Point { x: Int\ny: Int }"),
    ]);
    let schema = program.schema().unwrap();
    let main = program.entry_function().unwrap();
    let TypedStmtKind::Let { initializer, .. } = &main.body[0].kind else {
        panic!()
    };
    let TypedExprKind::Call { arguments, .. } = &initializer.kind else {
        panic!()
    };
    let TypedExprKind::StructConstruct { ty, fields } = &arguments[0].kind else {
        panic!()
    };
    assert_eq!(schema.declaration(ty).unwrap().name, "Point");
    assert_eq!(fields.iter().map(|f| f.field).collect::<Vec<_>>(), [1, 0]);
    let make = program.functions.iter().find(|f| f.name == "make").unwrap();
    assert_eq!(make.parameters[0].ty, Type::Named(ty.clone()));
    assert_eq!(make.return_type, Type::Named(schema.type_id(0).unwrap()));
}

#[test]
fn exhaustive_match_binds_readonly_named_payloads_and_allows_reused_arm_names() {
    let program = accepted(&[(
        "src/main.qi",
        r#"
struct Empty {}
struct Point { x: Int }
enum Event { Idle
Moved(Point)
Failed(Int,String) }
fun get(e: Event) -> Int {
  match e {
    Event::Idle => { return 0 }
    Event::Moved(p) => { return p.x }
    Event::Failed(p, _) => { return p }
  }
}
fun pass(p: Point) -> Point { return p }
fun main() {
  let empty = Empty()
  println(get(Event::Moved(pass(Point(x: 4)))))
}
"#,
    )]);
    let get = program.functions.iter().find(|f| f.name == "get").unwrap();
    assert_eq!(get.locals.len(), 2);
    assert!(get
        .locals
        .iter()
        .all(|local| matches!(local.kind, LocalBindingKind::Pattern { .. })));
    assert_eq!(get.locals[0].name, get.locals[1].name);
}

#[test]
fn nominal_identity_and_unsupported_aggregate_operations_are_rejected() {
    let prefix = "struct A { x: Int }\nstruct B { x: Int }\nfun takes(a: A) {}\n";
    rejected(
        &format!("{prefix}fun main() {{ takes(B(x: 1)) }}"),
        "QI4102",
        "argument 1",
        Some("B(x: 1)"),
    );
    for expression in ["println(A(x: 1))", "let different = A(x: 1) != B(x: 1)"] {
        rejected(
            &format!("{prefix}fun main() {{ {expression} }}"),
            if expression.starts_with("println") {
                "QI4102"
            } else {
                "QI4201"
            },
            if expression.starts_with("println") {
                "accepts"
            } else {
                "operator"
            },
            None,
        );
    }
    rejected(
        &format!("{prefix}fun main() {{ let a = A(x: 1)\na.x = 2 }}"),
        "QI3002",
        "new line",
        Some("="),
    );
}

#[test]
fn malformed_members_kinds_and_payloads_point_to_source() {
    let prefix = "struct Point { x: Int\ny: Int }\nenum Event { Idle\nMoved(Point) }\n";
    for (body, code, fragment, token) in [
        ("let p = Point(x: 1, z: 2)", "QI4101", "unknown field", "z"),
        (
            "let p = Point(x: 1, x: 2)",
            "QI4104",
            "duplicate field",
            "x",
        ),
        ("let p = Point(x: 1)", "QI4006", "missing field", "Point"),
        (
            "let p = Point(x: true, y: 2)",
            "QI4102",
            "field `x`",
            "true",
        ),
        ("let p = Event()", "QI4102", "found enum", "Event"),
        ("let p = Point::Idle", "QI4102", "found struct", "Point"),
        (
            "let p = Event::Unknown",
            "QI4101",
            "unknown variant",
            "Unknown",
        ),
        ("let p = Event::Idle()", "QI4006", "parentheses", "Idle"),
        ("let p = Event::Moved", "QI4006", "payload count", "Moved"),
        ("let p = Event::Moved(3)", "QI4102", "variant payload", "3"),
        ("let p = Event::Idle.x", "QI4102", "found enum", "x"),
        ("let p = Point(x: 1,y: 2).z", "QI4101", "unknown field", "z"),
    ] {
        rejected(
            &format!("{prefix}fun main() {{ {body} }}"),
            code,
            fragment,
            Some(token),
        );
    }
}

#[test]
fn schema_recursion_empty_enums_duplicates_and_top_level_collisions_fail() {
    for (declarations, code, fragment, token) in [
        (
            "struct A { b: B }\nstruct B { a: A }",
            "QI4102",
            "recursive",
            "A",
        ),
        ("enum Empty {}", "QI4102", "no variants", "Empty"),
        (
            "struct A { x: Int\nx: Bool }",
            "QI4102",
            "duplicate field",
            "x",
        ),
        (
            "enum A { Same\nSame }",
            "QI4102",
            "duplicate variant",
            "Same",
        ),
        (
            "struct A { x: Missing }",
            "QI4101",
            "unknown type",
            "Missing",
        ),
        (
            "struct Point {}\nfun Point() {}",
            "QI4003",
            "duplicate function",
            "Point",
        ),
        ("struct Int {}", "QI4005", "reserved", "Int"),
        ("struct println {}", "QI4005", "reserved", "println"),
        (
            "struct A {}\nenum A { One }",
            "QI4003",
            "duplicate type",
            "A",
        ),
    ] {
        rejected(
            &format!("{declarations}\nfun main() {{}}"),
            code,
            fragment,
            Some(token),
        );
    }
}

#[test]
fn match_coverage_and_pattern_ownership_are_checked() {
    let prefix = "enum E { A\nB(Int) }\nenum F { A }\n";
    for (body, code, fragment) in [
        ("match E::A { E::A => {} }", "QI4108", "does not cover"),
        (
            "match E::A { E::A => {} E::A => {} E::B(_) => {} }",
            "QI4104",
            "duplicate match",
        ),
        (
            "match E::A { E::A => {} E::B(_) => {} _ => {} }",
            "QI4104",
            "unreachable",
        ),
        (
            "match E::A { _ => {} E::B(_) => {} }",
            "QI4104",
            "must be last",
        ),
        (
            "match E::A { F::A => {} _ => {} }",
            "QI4102",
            "does not match",
        ),
        (
            "match E::A { E::B => {} _ => {} }",
            "QI4006",
            "payload count",
        ),
        (
            "match E::A { E::B(_,_) => {} _ => {} }",
            "QI4006",
            "payload count",
        ),
        (
            "match E::A { E::A() => {} _ => {} }",
            "QI4006",
            "parentheses",
        ),
        ("match 1.5 { _ => {} }", "QI4102", "requires an enum"),
    ] {
        rejected(
            &format!("{prefix}fun main() {{ {body} }}"),
            code,
            fragment,
            None,
        );
    }
}

#[test]
fn pattern_bindings_cannot_escape_mutate_shadow_or_cross_arms() {
    let prefix = "enum E { A(Int)\nB(Int) }\n";
    for (body, code, fragment, token) in [
        (
            "match E::A(1) { E::A(p) => { p = 2 } _ => {} }",
            "QI4110",
            "pattern binding",
            "p",
        ),
        (
            "let p = 0\nmatch E::A(1) { E::A(p) => {} _ => {} }",
            "QI4104",
            "duplicate binding",
            "p",
        ),
        (
            "match E::A(1) { E::A(p) => {} E::B(_) => { println(p) } }",
            "QI4101",
            "unknown name",
            "p",
        ),
        (
            "match E::A(1) { E::A(p) => {} _ => {} }\nprintln(p)",
            "QI4101",
            "unknown name",
            "p",
        ),
        (
            "match E::A(1) { E::A(p) => { let p = 2 } _ => {} }",
            "QI4104",
            "duplicate binding",
            "p",
        ),
        (
            "match E::A(1) { E::A(println) => {} _ => {} }",
            "QI4005",
            "reserved",
            "println",
        ),
        (
            "match E::A(1) { E::A(_) => { break } _ => {} }",
            "QI4111",
            "inside",
            "break",
        ),
    ] {
        rejected(
            &format!("{prefix}fun main() {{ {body} }}"),
            code,
            fragment,
            Some(token),
        );
    }
    rejected("enum E { A\nB }\nfun f(e: E) -> Int { match e { E::A => { return 1 } E::B => {} } }\nfun main() {}", "QI4108", "not every path", Some("f"));
    for branch in [
        "match e { E::A => { break } _ => { return 1 } }",
        "match e { E::A => { if true { break } } _ => { return 1 } }",
        "if true { match e { E::A => { break } _ => { return 1 } } }",
    ] {
        rejected(&format!("enum E {{ A\nB }}\nfun f(e: E) -> Int {{ while true {{ {branch}\nreturn 2 }} }}\nfun main() {{}}"), "QI4108", "not every path", Some("f"));
    }
    accepted(&[("src/main.qi", "enum E { A\nB }\nfun f(e: E) -> Int { while true { match e { E::A => { while true { break }\nreturn 2 } _ => { return 1 } } } }\nfun main() {}")]);
}
