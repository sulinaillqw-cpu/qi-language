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

#[test]
fn v07_scalar_match_match_expressions_and_struct_update() {
    check_ok(
        r#"
struct User {
    name: String
    role: String
    level: Int
}

struct Pair<T> {
    left: T
    right: T
}

enum Status {
    Ok(Int)
    Denied(String)
}

fun classify_code(code: Int, strict: Bool) -> String {
    return match code {
        200 | 201 => "ok",
        401 if strict => "strict-unauth",
        401 => "unauth",
        -1 => "sentinel",
        -9223372036854775808 => "min",
        _ if code >= 500 => "server-err",
        _ => "other"
    }
}

fun role_weight(role: String) -> Int {
    let w = match role {
        "admin" | "root" => 100
        "auditor" => {
            let base = 40
            base + 10
        }
        "鳍" => 77
        _ => 1
    }
    return w
}

fun bool_exhaustive(flag: Bool, fast: Bool) -> Int {
    return match flag {
        true if fast => 10
        true => 20
        false => 0
    }
}

fun unwrap_or_default(s: Status) -> Int {
    let n = match s {
        Status::Ok(v) if v > 0 => v * 2
        Status::Ok(_) => 1
        Status::Denied(_) => -1
    }
    return n
}

fun update_generic<T>(p: Pair<T>, next_left: T) -> Pair<T> {
    return Pair<T>(left: next_left, ..p)
}

fun main() {
    let u = User(name: "alice", role: "viewer", level: 1)
    let promoted = User(role: match u.level { 1 => "admin", _ => "viewer" }, level: 2, ..u)
    let cloned = User(..promoted)
    let pair = Pair<Int>(left: 1, right: 2)
    let updated_pair = update_generic<Int>(pair, 9)
    println(classify_code(200, true))
    println(role_weight(cloned.role) + bool_exhaustive(true, false) + unwrap_or_default(Status::Ok(5)) + updated_pair.left)
}
"#,
    );

    // Missing wildcard on Int match rejected (QI4108)
    check_err(
        "fun main() { match 1 { 1 => {} 2 => {} } }",
        "QI4108",
        "wildcard arm",
    );

    // Missing wildcard on String match rejected (QI4108)
    check_err(
        "fun main() { match \"a\" { \"a\" => {} } }",
        "QI4108",
        "wildcard arm",
    );

    // Non-exhaustive Bool match rejected (QI4108)
    check_err(
        "fun main() { match true { true => {} } }",
        "QI4108",
        "both `true` and `false`",
    );

    // Duplicate Int pattern rejected (QI4104)
    check_err(
        "fun main() { match 1 { 1 | 1 => {} _ => {} } }",
        "QI4104",
        "duplicate match pattern",
    );

    // Duplicate String pattern rejected (QI4104)
    check_err(
        "fun main() { match \"x\" { \"x\" => {} \"x\" => {} _ => {} } }",
        "QI4104",
        "duplicate match pattern",
    );

    // Scalar pattern type mismatch rejected (QI4102)
    check_err(
        "fun main() { match 1 { \"1\" => {} _ => {} } }",
        "QI4102",
        "string pattern cannot match Int",
    );

    // Scalar pattern on enum rejected (QI4102)
    check_err(
        "enum E { A }\nfun main() { match E::A { 1 => {} _ => {} } }",
        "QI4102",
        "scalar pattern cannot match an enum value",
    );

    // Match expression arm type mismatch rejected (QI4102)
    check_err(
        "fun main() { let x = match 1 { 1 => 10, _ => \"oops\" } }",
        "QI4102",
        "produces String",
    );

    // Struct update base type mismatch rejected (QI4102)
    check_err(
        "struct A { x: Int }\nstruct B { x: Int }\nfun main() { let b = B(x: 1)\nlet a = A(x: 2, ..b) }",
        "QI4102",
        "struct update base must be A, found B",
    );

    // Struct update unknown field suggests closest field (QI4101)
    check_err(
        "struct User { email: String\n role: String }\nfun main() { let u = User(email: \"a\", role: \"b\")\nlet u2 = User(emial: \"c\", ..u) }",
        "QI4101",
        "did you mean `email`?",
    );

    // Struct update duplicate override rejected (QI4104)
    check_err(
        "struct User { email: String\n role: String }\nfun main() { let u = User(email: \"a\", role: \"b\")\nlet u2 = User(role: \"x\", role: \"y\", ..u) }",
        "QI4104",
        "duplicate field argument `role`",
    );
}

#[test]
fn v07_if_expressions_numeric_literals_and_module_visibility() {
    check_ok(
        r#"
pub enum Opt {
    Some(Int)
    None
}

pub fun choose(x: Int) -> Int {
    let base = if x > 10 {
        let bonus = 0x10_00
        bonus + 1_000_000
    } else if x > 0 {
        0b1010_0101
    } else {
        0o755
    }
    let f = 3.141_592 + 1_000e-2
    let neg_min = -0x8000_0000_0000_0000
    return if x == 0 {
        if base > 0 { base } else { 1 }
    } else {
        let opt = Opt::Some(base)
        let unwrapped = if let Opt::Some(v) = opt { v + 1 } else { 0 }
        unwrapped + float_to_int(f) + (neg_min / neg_min)
    }
}

priv fun secret_helper(n: Int) -> Int {
    return n * 2
}

fun main() {
    println(choose(secret_helper(5)))
}
"#,
    );

    // `if` expression without `else` rejected clearly (QI3002)
    check_err(
        "fun main() { let x = if true { 1 } }",
        "QI3002",
        "`if` expression requires an `else` branch",
    );

    // `if` expression branch type mismatch rejected (QI4102)
    check_err(
        "fun main() { let x = if true { 1 } else { \"no\" } }",
        "QI4102",
        "produces String",
    );

    // Invalid hex/binary/octal/underscore literals rejected (QI3001)
    check_err("fun main() { let x = 0x1g }", "QI3001", "invalid digit");
    check_err("fun main() { let x = 0b102 }", "QI3001", "invalid digit");
    check_err("fun main() { let x = 0o78 }", "QI3001", "invalid digit");
    check_err("fun main() { let x = 1_000_ }", "QI3001", "cannot end with `_`");
    check_err("fun main() { let x = 0x }", "QI3001", "at least one digit");

    // Multi-module `pub` / `priv` visibility enforcement
    let good_files = [
        QiSourceFile {
            name: "src/secret.qi".into(),
            text: "module secret\npriv fun internal() -> Int { return 42 }\npub fun exposed() -> Int { return internal() }\n".into(),
        },
        QiSourceFile {
            name: "src/main.qi".into(),
            text: "import secret as s\nfun main() { println(s.exposed()) }\n".into(),
        },
    ];
    assert!(analyze(&good_files, &[SourceId::new(0), SourceId::new(1)]).is_ok());

    let bad_files = [
        QiSourceFile {
            name: "src/secret.qi".into(),
            text: "module secret\npriv fun internal() -> Int { return 42 }\npub fun exposed() -> Int { return internal() }\n".into(),
        },
        QiSourceFile {
            name: "src/main.qi".into(),
            text: "import secret as s\nfun main() { println(s.internal()) }\n".into(),
        },
    ];
    let Err(diags) = analyze(&bad_files, &[SourceId::new(0), SourceId::new(1)]) else {
        panic!("expected private member access to fail with QI4306");
    };
    assert!(
        diags
            .iter()
            .any(|d| d.code() == "QI4306" && d.message().contains("is private to module `secret`")),
        "unexpected diagnostics: {diags:?}"
    );
}

#[test]
fn v08_bitwise_operators_and_crypto_prelude() {
    check_ok(
        r#"
struct Wrap<T> {
    v: T
}

fun main() {
    let x = 0xAB
    assert(x & 0x0F == 0x0B)
    assert((x >> 4) & 0x0F == 0x0A)
    let y = (~x & 0xFF) | (1 << 8) ^ 0x10
    y &= 0xFFFF
    y |= 0x01
    y ^= 0x02
    y <<= 2
    y >>= 1
    let nested = Wrap<Wrap<Int>>(v: Wrap<Int>(v: y))
    let d = crypto_sha256("abc")
    let m = crypto_hmac_sha256("key", "msg")
    assert(!crypto_constant_time_eq(d, m))
    println(int_to_string(nested.v.v))
}
"#,
    );

    // Non-Int bitwise operands rejected clearly (QI4201)
    check_err("fun main() { let x = 1.5 & 2.5 }", "QI4201", "needs two Int operands");
    check_err("fun main() { let x = \"a\" | \"b\" }", "QI4201", "needs two Int operands");
    check_err("fun main() { let x = ~true }", "QI4201", "unary `~` needs an Int operand");
    check_err(
        "fun main() { let x = crypto_sha256(42) }",
        "QI4102",
        "must be String, found Int",
    );
}
