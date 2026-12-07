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

#[test]
fn immutable_bulk_updates_and_map_replacements_validate() {
    let program = result(
        r#"
struct Key { parts: List<Int> }
fun main() {
    let initial = list_append(List<Int>(), 1)
    let updated = list_set(initial, 0, 2)
    let removed = list_remove(updated, 0)
    assert(list_get(initial, 0) == 1)
    assert(list_get(updated, 0) == 2)
    assert(list_length(removed) == 0)
    let key = Key(parts: initial)
    let map = map_put(Map<Key,String>(), key, "first")
    let replaced = map_put(map, Key(parts: list_append(List<Int>(), 1)), "second")
    assert(map_length(replaced) == 1)
    assert(map_get(map, key, "missing") == "first")
    assert(map_get(replaced, key, "missing") == "second")
    assert(map_length(map_remove(replaced, key)) == 0)
    assert(map_remove(replaced, Key(parts: updated)) == replaced)
    assert(!(false && list_get(list_set(initial, 0, 3), 0) == 3))
}
"#,
    )
    .unwrap_or_else(|errors| panic!("{errors:?}"));
    program
        .validate()
        .expect("bulk operations preserve valid HIR");
}

#[test]
fn bulk_operation_arity_and_element_types_are_checked() {
    for (source, code) in [
        ("fun main() { let x = list_set(List<Int>(), 0) }", "QI4006"),
        (
            "fun main() { let x = list_remove(List<Int>(), false) }",
            "QI4102",
        ),
        (
            "fun main() { let x = list_set(List<Int>(), 0, false) }",
            "QI4102",
        ),
        ("fun main() { let x = list_remove(1, 0) }", "QI4102"),
    ] {
        let errors = result(source).unwrap_err();
        assert_eq!(errors[0].code(), code, "{errors:?}");
    }
}
