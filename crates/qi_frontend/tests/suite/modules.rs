use lyi_diagnostics::{Diagnostic, SourceMap};
use qi_frontend::{analyze, QiSourceFile};

fn analyze_sources(sources: &[(&str, &str)]) -> Result<lyi_hir::TypedProgram, Vec<Diagnostic>> {
    let mut map = SourceMap::new();
    let mut files = Vec::new();
    let mut ids = Vec::new();
    for (name, text) in sources {
        ids.push(map.add_source(*name, *text));
        files.push(QiSourceFile {
            name: (*name).into(),
            text: (*text).into(),
        });
    }
    analyze(&files, &ids)
}

fn accepted(sources: &[(&str, &str)]) -> lyi_hir::TypedProgram {
    let program = analyze_sources(sources).unwrap_or_else(|errors| panic!("{errors:?}"));
    program
        .validate()
        .expect("module normalization must preserve valid shared HIR");
    program
}

#[test]
fn explicit_modules_isolate_same_named_functions_and_types() {
    let program = accepted(&[
        ("src/main.qi", "import first as a\nimport second as b\nfun main() { let p = a.Point(x: a.value())\nlet q = b.Point(x: b.value())\nprintln(a.get(p) + b.get(q)) }"),
        ("src/a.qi", "module first\nstruct Point { x: Int }\nfun value() -> Int { return 2 }\nfun get(p: Point) -> Int { return p.x }"),
        ("src/b.qi", "module second\nstruct Point { x: Int }\nfun value() -> Int { return 3 }\nfun get(p: Point) -> Int { return p.x }"),
    ]);
    assert!(program
        .functions
        .iter()
        .any(|function| function.name == "first.value"));
    assert!(program
        .functions
        .iter()
        .any(|function| function.name == "second.value"));
    assert_eq!(program.entry_function().unwrap().name, "main");
}

#[test]
fn qualified_types_enum_patterns_and_list_elements_resolve_together() {
    accepted(&[
        ("src/main.qi", "import domain.model as model\nfun pass(p: model.Point) -> model.Point { return p }\nfun main() { let items = list_append(List<model.Point>(), pass(model.Point(x: 7)))\nlet event = model.Event::Moved(list_get(items, 0))\nmatch event { model.Event::Idle => {}\nmodel.Event::Moved(point) => { println(point.x) } } }"),
        ("src/domain/model.qi", "struct Point { x: Int }\nenum Event { Idle\nMoved(Point) }"),
    ]);
}

#[test]
fn dependency_aliases_and_relative_imports_have_distinct_identities() {
    let program = accepted(&[
        (
            "src/main.qi",
            "import geometry.lib as geometry\nfun main() { println(geometry.make().x) }",
        ),
        (
            "deps/geometry/src/lib.qi",
            "module lib\nimport model\nfun make() -> model.Point { return model.Point(x: 8) }",
        ),
        ("deps/geometry/src/model.qi", "struct Point { x: Int }"),
    ]);
    assert!(program
        .functions
        .iter()
        .any(|function| function.name == "geometry.lib.make"));
}

#[test]
fn legacy_flat_calls_and_imported_file_members_coexist() {
    let program = accepted(&[
        (
            "src/main.qi",
            "import utility as util\nfun main() { println(legacy() + util.value()) }",
        ),
        (
            "src/utility.qi",
            "fun value() -> Int { return 4 }\nfun legacy() -> Int { return value() }",
        ),
    ]);
    assert_eq!(
        program
            .functions
            .iter()
            .find(|function| function.name == "value")
            .unwrap()
            .name,
        "value"
    );
    accepted(&[("src/old-file.qi", "fun main() {}")]);
}

#[test]
fn imported_declaration_cycles_allow_annotated_mutual_recursion() {
    accepted(&[
        ("src/main.qi", "import numbers.even as even\nfun main() { assert(even.test(2)) }"),
        ("src/numbers/even.qi", "import numbers.odd as odd\nfun test(n: Int) -> Bool { if n == 0 { return true }\nreturn odd.test(n - 1) }"),
        ("src/numbers/odd.qi", "import numbers.even as even\nfun test(n: Int) -> Bool { if n == 0 { return false }\nreturn even.test(n - 1) }"),
    ]);
}

#[test]
fn missing_modules_alias_collisions_and_hidden_members_have_source_diagnostics() {
    for (main, expected) in [
        ("import missing\nfun main() {}", "QI4301"),
        (
            "import library as x\nimport library as x\nfun main() {}",
            "QI4303",
        ),
        ("import library as main\nfun main() {}", "QI4303"),
        ("fun main() { library.value() }", "QI4304"),
        ("import library\nfun main() { library.missing() }", "QI4304"),
        (
            "import library\nfun take(p: library.value) {}\nfun main() {}",
            "QI4304",
        ),
    ] {
        let errors = analyze_sources(&[
            ("src/main.qi", main),
            (
                "src/library.qi",
                "module library\nfun value() -> Int { return 1 }",
            ),
        ])
        .unwrap_err();
        assert_eq!(errors[0].code(), expected, "{errors:?}");
        assert_eq!(errors[0].labels()[0].span().source_id().raw(), 0);
    }
}

#[test]
fn duplicate_modules_and_foreign_nominal_arguments_are_rejected() {
    let errors = analyze_sources(&[
        ("src/main.qi", "fun main() {}"),
        ("src/a.qi", "module duplicate\nfun a() {}"),
        ("src/b.qi", "module duplicate\nfun b() {}"),
    ])
    .unwrap_err();
    assert_eq!(errors[0].code(), "QI4302");
    let errors = analyze_sources(&[
        (
            "src/main.qi",
            "import a\nimport b\nfun main() { a.take(b.Point(x: 1)) }",
        ),
        (
            "src/a.qi",
            "module a\nstruct Point { x: Int }\nfun take(p: Point) {}",
        ),
        ("src/b.qi", "module b\nstruct Point { x: Int }"),
    ])
    .unwrap_err();
    assert_eq!(errors[0].code(), "QI4102");
}

#[test]
fn dependency_main_cannot_become_the_project_entry() {
    let errors = analyze_sources(&[
        ("src/lib.qi", "fun library() {}"),
        ("deps/dependency/src/lib.qi", "fun main() {}"),
    ])
    .unwrap_err();
    assert_eq!(errors[0].code(), "QI4001");
}

#[test]
fn public_schema_keys_match_namespace_declarations_and_preserve_flat_names() {
    let program = accepted(&[
        (
            "src/main.qi",
            "import model\nfun main() { let p = model.Point(x: 1) }",
        ),
        ("src/model.qi", "module model\nstruct Point { x: Int }"),
    ]);
    let schema = program.schema().unwrap();
    let (_, declaration) = schema.declaration_at(0).unwrap();
    assert_eq!(
        declaration.name,
        qi_frontend::schema_type_name(Some("model"), "Point")
    );
    assert_eq!(qi_frontend::schema_type_name(None, "Point"), "Point");
    assert_ne!(
        qi_frontend::schema_type_name(Some("a.bc"), "Point"),
        qi_frontend::schema_type_name(Some("ab.c"), "Point")
    );
}

#[test]
fn generic_modules_and_local_closures_resolve_without_flattening_names() {
    accepted(&[
        ("src/main.qi", "import calculations as math\nfun main() { println(math.make().value) }"),
        ("src/math.qi", "module calculations\nstruct Box<T> { value: T }\nfun id<T>(value: T) -> T { return value }\nfun make() -> Box<Int> { let increment = fun(value: Int) -> Int { return id<Int>(value) + 1 }\nreturn Box<Int>(value: increment(3)) }"),
    ]);
}
