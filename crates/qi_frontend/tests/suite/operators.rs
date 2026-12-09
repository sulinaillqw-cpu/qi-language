//! Source operators retain evaluation order through the shared typed IR.
use lyi_diagnostics::SourceMap;
use lyi_hir::{CallTarget, Type, TypedExprKind, TypedStmtKind};
use qi_frontend::{
    analyze,
    lexer::{lex, TokenKind},
    QiSourceFile,
};

fn checked(source: &str) -> lyi_hir::TypedProgram {
    let mut map = SourceMap::new();
    let id = map.add_source("src/main.qi", source);
    let program = analyze(
        &[QiSourceFile {
            name: "src/main.qi".into(),
            text: source.into(),
        }],
        &[id],
    )
    .unwrap_or_else(|errors| {
        panic!(
            "{}",
            errors
                .iter()
                .map(|error| error.render(&map))
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    program
        .validate()
        .expect("operator helpers must preserve valid HIR");
    program
}

#[test]
fn short_circuit_rhs_is_in_a_conditional_and_captures_only_reads() {
    let program = checked("fun predicate(n: Int) -> Bool { return 1 / n == 0 }\nfun main() { let n = 0\nlet answer = false && predicate(n)\nassert(true || predicate(n))\nassert(!false && true || false) }");
    let main = program.entry_function().unwrap();
    let TypedStmtKind::Let { initializer, .. } = &main.body[1].kind else {
        panic!()
    };
    let TypedExprKind::Call {
        target: CallTarget::Function(id),
        arguments,
    } = &initializer.kind
    else {
        panic!()
    };
    assert!(matches!(arguments[0].kind, TypedExprKind::Bool(false)));
    assert!(matches!(arguments[1].kind, TypedExprKind::Local(_)));
    let helper = program.function(*id).unwrap();
    assert_eq!(
        helper
            .parameters
            .iter()
            .map(|parameter| parameter.ty.clone())
            .collect::<Vec<_>>(),
        [Type::Bool, Type::Int]
    );
    let TypedStmtKind::Conditional {
        then_block,
        else_block: Some(otherwise),
        ..
    } = &helper.body[0].kind
    else {
        panic!()
    };
    let TypedStmtKind::Return(right) = &then_block.statements[0].kind else {
        panic!()
    };
    assert!(matches!(right.kind, TypedExprKind::Call { .. }));
    let TypedStmtKind::Return(skipped) = &otherwise.statements[0].kind else {
        panic!()
    };
    assert!(matches!(skipped.kind, TypedExprKind::Bool(false)));
}

#[test]
fn named_values_and_lists_use_valid_structural_equality_helpers() {
    checked(
        r#"
struct Item { n: Int
    text: String
    valid: Bool }
enum Event { Idle
    Data(Item, List<Item>) }
fun main() {
    let item = Item(n: 3, text: "界", valid: true)
    let items = list_append(List<Item>(), item)
    assert(item == item)
    assert(Event::Data(item, items) == Event::Data(item, items))
    assert(Event::Idle != Event::Data(item, items))
    assert(items != List<Item>())
}
"#,
    );
}

#[test]
fn logical_type_errors_and_mixed_nominal_comparisons_keep_source_origins() {
    for expression in ["true && 1", "false || 0", "!1", "A(x: 1) == B(x: 1)"] {
        let source = format!(
            "struct A {{ x: Int }}\nstruct B {{ x: Int }}\nfun main() {{ let bad = {expression} }}"
        );
        let mut map = SourceMap::new();
        let id = map.add_source("src/main.qi", &source);
        let errors = analyze(
            &[QiSourceFile {
                name: "src/main.qi".into(),
                text: source.clone(),
            }],
            &[id],
        )
        .unwrap_err();
        assert_eq!(errors[0].code(), "QI4201");
        let span = errors[0].labels()[0].span();
        assert_eq!(span.source_id(), id);
        assert!(source[span.start() as usize..span.end() as usize]
            .contains(if expression == "!1" { "1" } else { expression }));
    }
}

#[test]
fn carriage_return_and_unicode_escapes_decode_to_exact_scalars() {
    let source = r#""\r\u4E2D\uD83D\uDE00\u{1F600}\u0000""#;
    let tokens = lex(lyi_diagnostics::SourceId::new(0), source).unwrap();
    assert_eq!(tokens[0].kind, TokenKind::Str("\r中😀😀\0".into()));
    checked(r#"fun main() { assert("\u{1F600}" == "\uD83D\uDE00") }"#);
}

#[test]
fn malformed_unicode_escapes_have_bounded_source_spans() {
    for source in [
        r#""\u{}""#,
        r#""\u{110000}""#,
        r#""\uD800""#,
        r#""\uDC00""#,
        r#""\uD800\u0041""#,
        r#""\u12""#,
        r#""\u{界}""#,
    ] {
        let error = lex(lyi_diagnostics::SourceId::new(0), source).unwrap_err();
        assert_eq!(error.code, "QI3001");
        assert!(source
            .get(error.span.start() as usize..error.span.end() as usize)
            .is_some());
    }
}
