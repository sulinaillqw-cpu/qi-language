use lyi_diagnostics::SourceId;
use qi_frontend::{analyze, QiSourceFile};

fn check_ok(src: &str) {
    let files = [QiSourceFile {
        name: "src/main.qi".into(),
        text: src.into(),
    }];
    let ids = [SourceId::new(0)];
    if let Err(diags) = analyze(&files, &ids) {
        let msgs: Vec<String> = diags
            .iter()
            .map(|d| format!("{}: {}", d.code(), d.message()))
            .collect();
        panic!("expected program to typecheck, got errors:\n{}", msgs.join("\n"));
    }
}

fn check_err(src: &str, expected_code: &str, expected_substr: &str) {
    let files = [QiSourceFile {
        name: "src/main.qi".into(),
        text: src.into(),
    }];
    let ids = [SourceId::new(0)];
    let Err(diags) = analyze(&files, &ids) else {
        panic!("expected error `{expected_code}` containing `{expected_substr}`, but program succeeded");
    };
    let found = diags
        .iter()
        .any(|d| d.code() == expected_code && d.message().contains(expected_substr));
    assert!(
        found,
        "expected `{expected_code}` containing `{expected_substr}`, got: {:?}",
        diags
            .iter()
            .map(|d| format!("{}: {}", d.code(), d.message()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn list_map_literals_indexing_and_compound_assign_typecheck() {
    check_ok(
        r#"
struct Bag {
    tags: List<String>
    counts: Map<String, Int>
}

fun pair<T>(a: T, b: T) -> List<T> {
    return [a, b]
}

fun make_bag(first: String) -> Bag {
    let tags = [
        first,
        "beta",
        "gamma",
    ]
    let counts = Map {
        "alpha": 1,
        "beta": 2,
    }
    return Bag(tags: tags, counts: counts)
}

fun main() {
    let nums = [10, 20, 30]
    let x = nums[0]
    x += nums[1]
    x -= 5
    x *= 2
    x /= 5
    let label = "hi"
    label += "!"
    let ratio = 1.5
    ratio += 0.5
    ratio *= 2.0
    let bag = make_bag("alpha")
    let first_tag = bag.tags[0]
    let c = map_get(bag.counts, first_tag, 0)
    let p = pair(x, c)
    let f = fun(k: Int) -> List<Int> {
        return [x, p[0], k]
    }
    let out = f(99)
    assert(out[2] == 99)
    assert(label == "hi!")
    assert(ratio == 4.0)
}
"#,
    );
}

#[test]
fn list_map_literal_and_compound_assign_diagnostics() {
    // Empty list literal points user to List<T>()
    check_err(
        "fun main() { let xs = [] }",
        "QI4102",
        "List<T>()",
    );
    // Empty Map literal points user to Map<K, V>()
    check_err(
        "fun main() { let m = Map {} }",
        "QI4102",
        "Map<K, V>()",
    );
    // Mismatched element types in list literal
    check_err(
        "fun main() { let xs = [1, \"two\"] }",
        "QI4102",
        "list_append item",
    );
    // Mismatched value types in Map literal
    check_err(
        "fun main() { let m = Map { \"a\": 1, \"b\": \"oops\" } }",
        "QI4102",
        "must be Int",
    );
    // Direct List<List<T>> via literal is rejected
    check_err(
        "fun main() { let xs = [[1, 2]] }",
        "QI4102",
        "List<List<T>>",
    );
    // Compound assign to immutable parameter is rejected
    check_err(
        "fun f(x: Int) -> Int { x += 1\nreturn x }\nfun main() {}",
        "QI4110",
        "parameter",
    );
    // List indexing requires Int index
    check_err(
        "fun main() { let xs = [1, 2]\nlet y = xs[\"0\"] }",
        "QI4102",
        "Int",
    );
}
