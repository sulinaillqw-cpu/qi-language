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

#[test]
fn foreach_rem_raw_and_format_strings_typecheck() {
    check_ok(
        r###"
struct Item {
    name: String
    price: Int
}

fun id<T>(x: T) -> T {
    return x
}

fun main() {
    // Raw strings r"..." and r#"..."# (plus normal identifier `r`)
    let r = 10
    let pat = r"(?i)(?:drop|truncate)\s+table"
    let quoted = r#"say "hi" \d+"#
    assert(string_length(pat) > 0 && string_length(quoted) > 0)

    // Checked remainder `%` and `%=`
    let rem = r % 3
    let acc = 17
    acc %= 5
    assert(rem == 1 && acc == 2)

    // `for item in list` with generics, structs, break, continue
    let items = [
        Item(name: "a", price: 10),
        Item(name: "b", price: 25),
    ]
    let sum = 0
    for it in items {
        let same = id(it)
        if same.price == 10 {
            continue
        }
        sum += same.price
        break
    }

    // Formatted string interpolation f"..." + escaped braces + normal string with ${IFS}
    let shell_literal = "${IFS}"
    let flag = true
    let ratio = 1.5
    let msg = f"sum={sum}, flag={flag}, ratio={ratio}, raw={r"\d+"}, {{ok}}={shell_literal}"
    let empty_f = f""
    assert(string_length(msg) > 0 && string_is_empty(empty_f))
}
"###,
    );
}

#[test]
fn foreach_rem_format_and_did_you_mean_diagnostics() {
    // `for x in non_list` rejected clearly
    check_err(
        "fun main() { for x in 42 { println(x) } }",
        "QI4102",
        "must be a List",
    );
    // `%` requires Int operands
    check_err(
        "fun main() { let x = 1.5 % 0.5 }",
        "QI4201",
        "operator `%` needs two Int operands",
    );
    // `f"..."` rejects non-primitive interpolation explicitly (no implicit object reflection)
    check_err(
        "struct S { v: Int }\nfun main() { let s = S(v: 1)\nlet t = f\"{s}\" }",
        "QI4102",
        "format string interpolation supports String, Int, Float, and Bool",
    );
    // Empty `{}` and unmatched `}` rejected by lexer
    check_err("fun main() { let t = f\"{}\" }", "QI3001", "empty `{}`");
    check_err("fun main() { let t = f\"oops }\" }", "QI3001", "unmatched `}`");
    // Unclosed raw string rejected cleanly
    check_err("fun main() { let s = r#\"abc\" }", "QI3001", "closing quote");

    // Smart "did you mean" suggestions on unknown variable, assignment target, function, field
    check_err(
        "fun main() { let total_amount = 10\nlet x = total_amout }",
        "QI4101",
        "did you mean `total_amount`?",
    );
    check_err(
        "fun main() { let counter = 1\ncountr = 2 }",
        "QI4101",
        "did you mean `counter`?",
    );
    check_err(
        "fun compute_tax(v: Int) -> Int { return v }\nfun main() { let x = comput_tax(1) }",
        "QI4004",
        "did you mean `compute_tax`?",
    );
    check_err(
        "struct User { email: String }\nfun main() { let u = User(email: \"a\")\nlet e = u.emial }",
        "QI4101",
        "did you mean `email`?",
    );
}

#[test]
fn v06_if_let_match_guards_and_or_patterns() {
    check_ok(
        r#"
enum Res {
    Ok(Int)
    Warn(Int)
    Err(String)
    Empty
}

fun classify(r: Res) -> Int {
    match r {
        Res::Ok(n) if n > 100 => { return 3 }
        Res::Ok(n) if n > 0 => { return 2 }
        Res::Ok(_) => { return 1 }
        Res::Warn(_) | Res::Empty => { return 0 }
        Res::Err(_) => { return -1 }
    }
}

fun main() {
    let x = Res::Ok(42)
    let out = 0
    if let Res::Ok(v) = x {
        out = v
    } else if let Res::Warn(w) = x {
        out = w
    } else {
        out = -1
    }
    println(classify(x) + out)
}
"#,
    );

    // Non-Bool guard rejected with QI4103
    check_err(
        "enum E { A(Int)\n B }\nfun main() { let e = E::A(1)\nmatch e {\n E::A(n) if n => {}\n _ => {}\n} }",
        "QI4103",
        "match guard must be Bool",
    );

    // Guarded arm alone does not satisfy exhaustiveness (QI4108)
    check_err(
        "enum E { A(Int)\n B }\nfun main() { let e = E::A(1)\nmatch e {\n E::A(n) if n > 0 => {}\n E::B => {}\n} }",
        "QI4108",
        "match does not cover every enum variant",
    );

    // Or-pattern with variable binding rejected clearly (QI3002)
    check_err(
        "enum E { A(Int)\n B(Int) }\nfun main() { let e = E::A(1)\nmatch e {\n E::A(x) | E::B(x) => {}\n} }",
        "QI3002",
        "cannot bind variables",
    );

    // Duplicate variant inside or-pattern rejected (QI4104)
    check_err(
        "enum E { A\n B }\nfun main() { let e = E::A\nmatch e {\n E::A | E::A => {}\n E::B => {}\n} }",
        "QI4104",
        "duplicate match variant",
    );
}
