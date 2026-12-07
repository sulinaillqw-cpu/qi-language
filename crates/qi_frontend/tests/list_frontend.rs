//! Source List specialization, complete schema collection, and explicit apps.
use lyi_diagnostics::{Diagnostic, SourceMap};
use lyi_hir::{SystemOperation, Type, TypedExprKind, TypedProgram, TypedStmtKind};
use qi_frontend::{analyze, analyze_application, QiSourceFile};

fn source(
    sources: &[(&str, &str)],
    application: bool,
) -> (SourceMap, Result<TypedProgram, Vec<Diagnostic>>) {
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
    let result = if application {
        analyze_application(&files, &ids)
    } else {
        analyze(&files, &ids)
    };
    (map, result)
}

fn accepted(sources: &[(&str, &str)], application: bool) -> TypedProgram {
    let (map, result) = source(sources, application);
    let program = result.unwrap_or_else(|errors| {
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
        .expect("all generated HIR metadata is valid");
    program
}

fn rejected(text: &str, application: bool, code: &str, token: Option<&str>) {
    let (map, result) = source(&[("src/main.qi", text)], application);
    let errors = result.expect_err("invalid source accepted");
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code(), code, "{}", errors[0].render(&map));
    if let Some(token) = token {
        let span = errors[0].labels()[0].span();
        assert_eq!(&text[span.start() as usize..span.end() as usize], token);
    }
}

#[test]
fn list_only_program_collects_scalars_and_specializes_all_four_operations() {
    let program = accepted(
        &[(
            "src/main.qi",
            r#"
fun echo(xs: List<Int>) -> List<Int> { return xs }
fun main() {
    let xs = List<Int>()
    let ys = list_append(xs, 7)
    println(list_get(echo(ys), 0))
    println(list_length(xs))
    let ss = List<String>()
    let bs = List<Bool>()
}
"#,
        )],
        false,
    );
    assert_eq!(program.schema().unwrap().list_type_count(), 3);
    let main = program.entry_function().unwrap();
    let TypedStmtKind::Let { initializer, .. } = &main.body[0].kind else {
        panic!()
    };
    assert!(matches!(initializer.kind, TypedExprKind::ListNew { .. }));
    let TypedStmtKind::Let { initializer, .. } = &main.body[1].kind else {
        panic!()
    };
    assert!(matches!(initializer.kind, TypedExprKind::ListAppend { .. }));
}

#[test]
fn named_members_enum_payloads_and_forward_list_elements_share_one_schema() {
    accepted(&[
        ("src/a.qi", "struct Batch { items: List<Item> }\nenum Envelope { Values(List<Item>) }\nfun build(xs: List<Item>) -> Batch { return Batch(items: xs) }\nfun main() { let xs = list_append(List<Item>(), Item(n: 9))\nlet b = build(xs)\nlet e = Envelope::Values(b.items)\nmatch e { Envelope::Values(values) => { println(list_get(values, 0).n) } } }"),
        ("src/z.qi", "struct Item { n: Int }"),
    ], false);
}

#[test]
fn unused_signature_and_dead_constructor_list_types_are_collected() {
    let program = accepted(&[("src/main.qi", "fun unused(xs: List<Bool>) -> Int { return 0\nlet ys = List<String>() }\nfun main() { let xs = List<Int>() }")], false);
    assert_eq!(program.schema().unwrap().list_type_count(), 3);
}

#[test]
fn list_only_unknown_type_has_actual_element_span_without_named_declarations() {
    rejected(
        "fun unused(xs: List<Missing>) {}\nfun main() {}",
        false,
        "QI4101",
        Some("Missing"),
    );
}

#[test]
fn nested_and_untyped_constructors_are_rejected() {
    rejected(
        "fun main() { let x = List<List<Int>>() }",
        false,
        "QI3002",
        Some("List"),
    );
    rejected(
        "fun main() { let x = List() }",
        false,
        "QI4102",
        Some("List()"),
    );
    rejected(
        "fun main() { let x = List<Unit>() }",
        false,
        "QI4101",
        Some("Unit"),
    );
    rejected(
        "fun main() { let x = List<OptionInt>() }",
        false,
        "QI4101",
        Some("OptionInt"),
    );
    rejected(
        "fun main() { let x = List<Int>(1) }",
        false,
        "QI3002",
        Some("1"),
    );
}

#[test]
fn list_calls_require_exact_elements_and_integer_indices() {
    rejected(
        "fun main() { let x = list_append(List<Int>(), true) }",
        false,
        "QI4102",
        Some("true"),
    );
    rejected(
        "fun main() { let x = list_get(List<String>(), false) }",
        false,
        "QI4102",
        Some("false"),
    );
    rejected(
        "fun main() { let x = list_length(1) }",
        false,
        "QI4102",
        Some("1"),
    );
    rejected("struct A { n: Int }\nstruct B { n: Int }\nfun main() { let x = list_append(List<A>(), B(n: 1)) }", false, "QI4102", Some("B(n: 1)"));
    rejected(
        "fun main() { let x = list_get(List<Int>()) }",
        false,
        "QI4006",
        Some("list_get(List<Int>())"),
    );
}

#[test]
fn complete_type_graph_rejects_unused_list_mediated_cycles() {
    rejected(
        "struct Node { children: List<Node> }\nfun main() {}",
        false,
        "QI4102",
        Some("Node"),
    );
    rejected(
        "struct A { values: List<B> }\nstruct B { owner: A }\nfun main() {}",
        false,
        "QI4102",
        None,
    );
}

#[test]
fn reserved_list_and_system_names_cannot_be_shadowed() {
    for name in [
        "List",
        "list_length",
        "list_get",
        "list_append",
        "sys_read_utf8",
        "string_split",
        "AppResult",
    ] {
        rejected(
            &format!("fun {name}() {{}}\nfun main() {{}}"),
            false,
            "QI4005",
            Some(name),
        );
        rejected(
            &format!("fun main() {{ let {name} = 1 }}"),
            false,
            "QI4005",
            Some(name),
        );
    }
}

#[test]
fn lists_support_equality_but_retain_print_and_match_restrictions() {
    rejected("fun main() { println(List<Int>()) }", false, "QI4102", None);
    accepted(
        &[(
            "src/main.qi",
            "fun main() { let equal = List<Int>() == List<Int>() }",
        )],
        false,
    );
    rejected(
        "fun main() { match List<Int>() { _ => {} } }",
        false,
        "QI4102",
        None,
    );
}

#[test]
fn list_operation_origin_covers_exact_call_without_following_token() {
    let text = "fun main() { let xs = List<Int>()\nlet x = list_get(xs, -1)\nprintln(x) }";
    let program = accepted(&[("src/main.qi", text)], false);
    let TypedStmtKind::Let { initializer, .. } = &program.entry_function().unwrap().body[1].kind
    else {
        panic!()
    };
    assert!(matches!(initializer.kind, TypedExprKind::ListGet { .. }));
    assert_eq!(
        &text[initializer.span.start() as usize..initializer.span.end() as usize],
        "list_get(xs, -1)"
    );
}

const APP: &str = r#"
fun app_main(args: List<String>) -> AppResult {
    let checked = sys_preflight_new_utf8("report", args)
    let text = sys_read_utf8("input")
    let parts = string_split("a|", "|")
    return AppResult(exit_code: 0, stdout: "", stderr: "", output: OutputPlan::None)
}
"#;

#[test]
fn application_has_same_schema_prelude_and_three_finite_system_calls_without_main() {
    let program = accepted(&[("src/main.qi", APP)], true);
    let entry = program.entry_function().unwrap();
    assert_eq!(entry.name, "app_main");
    assert!(matches!(entry.parameters[0].ty, Type::List(_)));
    assert!(matches!(entry.return_type, Type::Named(_)));
    for (stmt, expected) in entry.body.iter().take(3).zip([
        SystemOperation::PreflightNewUtf8,
        SystemOperation::ReadUtf8,
        SystemOperation::StringSplit,
    ]) {
        let TypedStmtKind::Let { initializer, .. } = &stmt.kind else {
            panic!()
        };
        let TypedExprKind::SystemCall {
            operation,
            result_type,
            ..
        } = &initializer.kind
        else {
            panic!()
        };
        assert_eq!(*operation, expected);
        assert_eq!(*result_type, initializer.ty);
    }
    let second = accepted(&[("src/main.qi", APP)], true);
    assert_ne!(
        entry.return_type,
        second.entry_function().unwrap().return_type,
        "prelude identities cannot leak across schema instances"
    );
}

#[test]
fn application_system_results_can_be_matched_in_qi() {
    accepted(&[("src/main.qi", "fun text(result: ReadText) -> String { match result { ReadText::Ok(value) => { return value } ReadText::Err(error) => { return \"\" } } }\nfun app_main(args: List<String>) -> AppResult { let value = text(ReadText::Ok(\"x\"))\nreturn AppResult(exit_code: 0, stdout: value, stderr: \"\", output: OutputPlan::NewUtf8(\"new\", List<String>(), args)) }")], true);
}

#[test]
fn application_text_primitives_have_closed_signatures_and_real_call_spans() {
    let text = APP.replace(
        "let parts = string_split(\"a|\", \"|\")",
        "let bytes = string_utf8_length(\"中🙂\")\nlet part = string_slice(\"中🙂\", 1, 2)",
    );
    let program = accepted(&[("src/main.qi", &text)], true);
    let body = &program.entry_function().unwrap().body;
    for (stmt, expected) in body.iter().skip(2).take(2).zip([
        SystemOperation::StringUtf8Length,
        SystemOperation::StringSlice,
    ]) {
        let TypedStmtKind::Let { initializer, .. } = &stmt.kind else {
            panic!()
        };
        let TypedExprKind::SystemCall { operation, .. } = &initializer.kind else {
            panic!()
        };
        assert_eq!(*operation, expected);
    }
    rejected(
        "fun main() { let x = string_utf8_length(\"x\") }",
        false,
        "QI4005",
        None,
    );
    rejected(
        &APP.replace(
            "let parts = string_split(\"a|\", \"|\")",
            "let parts = string_slice(\"x\", false, 1)",
        ),
        true,
        "QI4102",
        Some("false"),
    );
}

#[test]
fn application_entry_and_output_policy_are_explicit() {
    for call in ["println(1)", "print(1)", "read_line()"] {
        rejected(
            &APP.replace(
                "let checked = sys_preflight_new_utf8(\"report\", args)",
                &format!("let checked = {call}"),
            ),
            true,
            "QI4005",
            None,
        );
    }
    rejected(
        "fun app_main(args: List<Int>) -> AppResult { return AppResult(exit_code: 0, stdout: \"\", stderr: \"\", output: OutputPlan::None) }",
        true,
        "QI4002",
        None,
    );
    rejected(
        &APP.replace("fun app_main", "fun other"),
        true,
        "QI4001",
        None,
    );
    rejected(
        "fun main() { let x = sys_read_utf8(\"x\") }",
        false,
        "QI4005",
        Some("sys_read_utf8(\"x\")"),
    );
    rejected(
        "fun main() { let x = string_split(\"a\", \",\") }",
        false,
        "QI4005",
        None,
    );
    rejected(
        "struct AppResult { value: Int }\nfun app_main(args: List<String>) -> Int { return 0 }",
        true,
        "QI4005",
        Some("AppResult"),
    );
    rejected(
        "fun app_main(args: List<String>) -> Int { return 0 }",
        false,
        "QI4001",
        None,
    );
}
