use lyi_diagnostics::SourceMap;
use qi_frontend::{
    analyze,
    lexer::{lex, TokenKind},
    QiSourceFile,
};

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
fn finite_float_arithmetic_collections_generics_and_closures_typecheck() {
    let program = result(
        r#"
struct Box<T> { value: T }
fun id<T>(value: T) -> T { return value }
fun main() {
    let number = id(1.25e2)
    let f = fun(x: Float) -> Float { return x / 2.0 + number }
    let boxed = Box<Float>(value: f(-2.5))
    let xs = list_append(List<Float>(), boxed.value)
    let map = map_put(Map<Float,String>(), 0.0, "zero")
    assert(map_get(map, -0.0, "missing") == "zero")
    assert(list_get(xs, 0) >= 0.0)
    assert(float_to_int(int_to_float(2)) == 2)
    println(float_to_string(float_from_string("3.5")))
}
"#,
    )
    .unwrap_or_else(|errors| panic!("{errors:?}"));
    program.validate().unwrap();
}

#[test]
fn int_range_tokens_and_float_exponents_remain_distinct() {
    let tokens = lex(lyi_diagnostics::SourceId::new(0), "1..3 1.5 1e3 1.25e-2").unwrap();
    assert!(matches!(tokens[0].kind, TokenKind::Int { value: 1, .. }));
    assert!(matches!(tokens[1].kind, TokenKind::DotDot));
    assert!(matches!(tokens[3].kind, TokenKind::Float(_)));
    assert!(lex(lyi_diagnostics::SourceId::new(0), "1e+").is_err());
}

#[test]
fn mixed_numbers_and_nonfinite_literals_have_explicit_diagnostics() {
    for (expression, code) in [
        ("1 + 1.0", "QI4201"),
        ("1.0 == 1", "QI4201"),
        ("1e309", "QI4202"),
        ("-1e309", "QI4202"),
    ] {
        let source = format!("fun main() {{ let invalid = {expression} }}");
        assert_eq!(result(&source).unwrap_err()[0].code(), code);
    }
}
