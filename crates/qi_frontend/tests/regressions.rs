//! Public frontend behavior: source projects in, typed programs or Qi diagnostics out.

use lyi_diagnostics::{Diagnostic, LabelStyle, Severity, SourceMap};
use lyi_hir::{FunctionId, Type, TypedExprKind, TypedProgram, TypedStmtKind};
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
            "expected a valid project:\n{}",
            errors
                .iter()
                .map(|error| error.render(&map))
                .collect::<Vec<_>>()
                .join("\n")
        )
    });
    program
        .validate()
        .expect("frontend must produce valid shared IR");
    let entry = program.entry_function().expect("entry function must exist");
    assert_eq!(entry.name, "main");
    assert!(entry.parameters.is_empty());
    assert_eq!(entry.return_type, Type::Unit);
    program
}

fn rejected(source: &str, code: &str, message_fragment: &str) -> Diagnostic {
    let (_, result) = analyze_sources(&[("src/main.qi", source)]);
    let errors = result.expect_err("invalid source must be rejected");
    assert_eq!(errors.len(), 1, "unexpected diagnostics: {errors:?}");
    let error = errors.into_iter().next().unwrap();
    assert_eq!(error.code(), code, "unexpected diagnostic: {error:?}");
    assert_eq!(error.severity(), Severity::Error);
    assert!(
        error.message().contains(message_fragment),
        "expected message to mention {message_fragment:?}: {error:?}"
    );
    assert!(
        error.labels().iter().any(|label| {
            let span = label.span();
            label.style() == LabelStyle::Primary
                && span.start() <= span.end()
                && span.end() as usize <= source.len()
        }),
        "diagnostic must label its source location: {error:?}"
    );
    error
}

fn return_type(program: &TypedProgram, name: &str) -> Type {
    program
        .functions
        .iter()
        .find(|function| function.name == name)
        .unwrap_or_else(|| panic!("missing function {name}"))
        .return_type
        .clone()
}

#[test]
fn minimal_project_has_a_valid_unit_entry() {
    let program = accepted(&[("src/main.qi", "fun main() {}\n")]);
    assert_eq!(program.modules.len(), 1);
    assert_eq!(program.modules[0].path, "src/main.qi");
    assert_eq!(program.functions.len(), 1);
}

#[test]
fn calls_resolve_across_files_before_the_callee_is_declared() {
    let program = accepted(&[
        ("src/main.qi", "fun main() { println(greeting()) }\n"),
        ("src/greeting.qi", "fun greeting() { return \"hello\" }\n"),
    ]);
    assert_eq!(program.modules.len(), 2);
    assert_eq!(program.functions.len(), 2);
    assert_eq!(return_type(&program, "greeting"), Type::String);
    let greeting = program
        .functions
        .iter()
        .find(|f| f.name == "greeting")
        .unwrap();
    assert_eq!(
        program.module(greeting.module).unwrap().path,
        "src/greeting.qi"
    );
}

#[test]
fn cached_scalar_returns_remain_reusable_through_calls_locals_and_branches() {
    let program = accepted(&[
        (
            "src/main.qi",
            r#"fun main() {
    let first = choose_text(true, "first")
    let second = choose_text(false, first)
    let number = identity_number(7)
    let another_number = identity_number(number)
    let flag = identity_flag(true)
    let another_flag = identity_flag(flag)
    println(first)
    println(second)
    println(number)
    println(another_number)
    assert(flag)
    assert(another_flag)
}
"#,
        ),
        (
            "src/helpers.qi",
            r#"fun choose_text(flag: Bool, value: String) {
    if flag { return value }
    return value
}
fun identity_number(value: Int) { return value }
fun identity_flag(value: Bool) { return value }
"#,
        ),
    ]);
    assert_eq!(return_type(&program, "choose_text"), Type::String);
    assert_eq!(return_type(&program, "identity_number"), Type::Int);
    assert_eq!(return_type(&program, "identity_flag"), Type::Bool);
    let main = program.entry_function().expect("entry function");
    for (name, expected) in [
        ("first", Type::String),
        ("second", Type::String),
        ("number", Type::Int),
        ("another_number", Type::Int),
        ("flag", Type::Bool),
        ("another_flag", Type::Bool),
    ] {
        let local = main
            .locals
            .iter()
            .find(|local| local.name == name)
            .expect("source local remains in the typed function");
        assert_eq!(local.ty, expected);
    }
}

#[test]
fn inferred_option_and_result_types_remain_reusable_in_the_prelude() {
    let program = accepted(&[(
        "src/main.qi",
        r#"fun main() {
    let maybe = optional_value()
    let another_maybe = optional_value()
    assert(option_is_some_int(maybe))
    println(option_unwrap_or_int(maybe, 0))
    println(option_unwrap_or_int(another_maybe, 0))
    let parsed = parsed_value()
    let another_parsed = parsed_value()
    assert(result_is_ok_int(parsed))
    println(result_unwrap_or_int(parsed, 0))
    println(result_error_or_int(parsed, "no error"))
    println(result_unwrap_or_int(another_parsed, 0))
}
fun optional_value() { return option_some_int(7) }
fun parsed_value() { return int_from_string("42") }
"#,
    )]);
    assert_eq!(return_type(&program, "optional_value"), Type::OptionInt);
    assert_eq!(return_type(&program, "parsed_value"), Type::ResultInt);
    let main = program.entry_function().expect("entry function");
    for (name, expected) in [
        ("maybe", Type::OptionInt),
        ("another_maybe", Type::OptionInt),
        ("parsed", Type::ResultInt),
        ("another_parsed", Type::ResultInt),
    ] {
        let local = main
            .locals
            .iter()
            .find(|local| local.name == name)
            .expect("source local remains in the typed function");
        assert_eq!(local.ty, expected);
    }
}

#[test]
fn explicit_return_types_allow_direct_and_mutual_recursion() {
    let program = accepted(&[(
        "src/main.qi",
        r#"fun main() {
    assert(is_even(count(4)))
}
fun count(n: Int) -> Int {
    if n <= 0 { return 0 }
    return 1 + count(n - 1)
}
fun is_even(n: Int) -> Bool {
    if n == 0 { return true }
    return is_odd(n - 1)
}
fun is_odd(n: Int) -> Bool {
    if n == 0 { return false }
    return is_even(n - 1)
}
"#,
    )]);
    assert_eq!(return_type(&program, "count"), Type::Int);
    assert_eq!(return_type(&program, "is_even"), Type::Bool);
    assert_eq!(return_type(&program, "is_odd"), Type::Bool);
}

#[test]
fn unicode_strings_concatenation_and_equality_infer_their_result_types() {
    let program = accepted(&[(
        "src/main.qi",
        r#"fun main() {
    // The newline after an operator continues the expression.
    assert(greeting() ==
        "你好\nQi")
    assert(same())
}
fun greeting() {
    return "你" + "好\nQi"
}
fun same() {
    return greeting() == "你好\nQi"
}
"#,
    )]);
    assert_eq!(return_type(&program, "greeting"), Type::String);
    assert_eq!(return_type(&program, "same"), Type::Bool);
}

#[test]
fn loops_allow_existing_local_assignment_and_scoped_control_flow() {
    let program = accepted(&[(
        "src/main.qi",
        r#"fun main() {
    let total = 0
    for i in 0..5 {
        if i == 2 { continue }
        total = total + i
        if total > 5 { break }
    }
    while total > 0 {
        total = total - 1
        if total == 2 { continue }
        if total == 1 { break }
    }
    println(int_to_string(total))
}
"#,
    )]);
    assert_eq!(program.functions.len(), 1);
    assert!(program
        .entry_function()
        .unwrap()
        .locals
        .iter()
        .any(|local| { local.name == "total" && local.ty == Type::Int }));
}

#[test]
fn signed_integer_endpoints_are_accepted() {
    let program = accepted(&[(
        "src/main.qi",
        "fun main() {}\nfun minimum() -> Int { return -9223372036854775808 }\nfun maximum() -> Int { return 9223372036854775807 }\n",
    )]);
    for (name, expected) in [("minimum", i64::MIN), ("maximum", i64::MAX)] {
        let function = program.functions.iter().find(|f| f.name == name).unwrap();
        assert_eq!(function.return_type, Type::Int);
        match &function.body[0].kind {
            TypedStmtKind::Return(value) => assert_eq!(value.kind, TypedExprKind::Int(expected)),
            other => panic!("expected a returned endpoint literal, found {other:?}"),
        }
    }
}

#[test]
fn recursive_return_inference_requires_an_annotation() {
    rejected(
        "fun main() { println(repeat(2)) }\nfun repeat(n: Int) {\n    if n <= 0 { return \"\" }\n    return \"x\" + repeat(n - 1)\n}\n",
        "QI4109",
        "repeat",
    );
}

#[test]
fn lexical_and_syntax_errors_are_collected_with_each_files_source_location() {
    let lexical = "fun main() {\n    雪\n}\n";
    let syntax = "fun helper( {}\n";
    let (map, result) = analyze_sources(&[("src/unicode.qi", lexical), ("src/broken.qi", syntax)]);
    let errors = result.unwrap_err();
    assert_eq!(errors.len(), 2);
    assert_eq!(errors[0].code(), "QI3001");
    assert_eq!(errors[1].code(), "QI3002");
    let span = errors[0].labels()[0].span();
    assert_eq!(&lexical[span.start() as usize..span.end() as usize], "雪");
    assert_ne!(span.source_id(), errors[1].labels()[0].span().source_id());
    assert!(errors[0].render(&map).contains("src/unicode.qi:2:5"));
    assert!(errors[1].render(&map).contains("src/broken.qi:1:"));
}

#[test]
fn integer_literals_outside_the_signed_range_are_rejected() {
    rejected(
        "fun main() { let value = 9223372036854775808 }\n",
        "QI3002",
        "Int",
    );
    for literal in [
        "9223372036854775809",
        "-9223372036854775809",
        "18446744073709551615",
        "-18446744073709551615",
        "18446744073709551616",
    ] {
        let source = format!("fun main() {{ let value = {literal} }}\n");
        rejected(&source, "QI3001", "Int");
    }
}

#[test]
fn entry_must_exist_and_have_no_parameters_or_return_value() {
    rejected("fun helper() {}\n", "QI4001", "main");
    rejected("fun main(value: Int) {}\n", "QI4002", "main");
    rejected("fun main() { return 1 }\n", "QI4002", "main");
}

#[test]
fn function_names_are_unique_across_source_files() {
    let (map, result) = analyze_sources(&[
        ("src/main.qi", "fun main() {}\n"),
        ("src/duplicate.qi", "fun main() {}\n"),
    ]);
    let errors = result.unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0].code(), "QI4003");
    assert!(errors[0].message().contains("main"));
    assert!(errors[0].render(&map).contains("src/duplicate.qi:1:5"));
}

#[test]
fn an_unknown_local_reports_the_identifier_location() {
    let source = "fun main() {\n    println(missing)\n}\n";
    let error = rejected(source, "QI4101", "missing");
    let span = error.labels()[0].span();
    assert_eq!(
        &source[span.start() as usize..span.end() as usize],
        "missing"
    );
}

#[test]
fn an_unknown_function_is_distinct_from_an_unknown_local() {
    rejected("fun main() { missing() }\n", "QI4004", "missing");
}

#[test]
fn user_and_prelude_calls_enforce_argument_count() {
    rejected(
        "fun echo(value: String) { println(value) }\nfun main() { echo() }\n",
        "QI4006",
        "echo",
    );
    rejected("fun main() { println() }\n", "QI4006", "println");
    rejected(
        "fun main() { int_to_string(1, 2) }\n",
        "QI4006",
        "int_to_string",
    );
}

#[test]
fn user_and_prelude_calls_enforce_argument_types() {
    rejected(
        "fun echo(value: String) { println(value) }\nfun main() { echo(1) }\n",
        "QI4102",
        "String",
    );
    rejected("fun main() { assert(1) }\n", "QI4102", "Bool");
    rejected("fun main() { int_to_string(\"one\") }\n", "QI4102", "Int");
}

#[test]
fn bindings_and_assignments_preserve_types_and_parameter_immutability() {
    rejected(
        "fun main() {\n    let value = 1\n    value = \"wrong\"\n}\n",
        "QI4102",
        "Int",
    );
    rejected(
        "fun main() { let value = println(\"no value\") }\n",
        "QI4102",
        "Unit",
    );
    rejected(
        "fun set(value: Int) { value = 2 }\nfun main() {}\n",
        "QI4110",
        "immutable",
    );
}

#[test]
fn local_and_parameter_names_cannot_be_redeclared() {
    rejected(
        "fun main() {\n    let value = 1\n    let value = 2\n}\n",
        "QI4104",
        "value",
    );
    rejected(
        "fun helper(value: Int, value: Int) {}\nfun main() {}\n",
        "QI4104",
        "value",
    );
}

#[test]
fn both_if_and_while_require_boolean_conditions() {
    rejected("fun main() { if 1 {} }\n", "QI4103", "Bool");
    rejected("fun main() { while \"yes\" {} }\n", "QI4103", "Bool");
}

#[test]
fn break_and_continue_cannot_escape_a_loop() {
    rejected("fun main() { break }\n", "QI4111", "break");
    rejected("fun main() { continue }\n", "QI4111", "continue");
}

#[test]
fn returns_require_a_value_consistent_with_all_reachable_paths() {
    rejected("fun bad() -> Int { return }\nfun main() {}\n", "QI4107", "bare");
    let _ = accepted(&[(
        "src/main.qi",
        "fun main() {\n    if true { return }\n    println(\"unreachable\")\n}\n",
    )]);
    rejected(
        "fun choose(flag: Bool) -> Int {\n    if flag { return 1 }\n}\nfun main() {}\n",
        "QI4108",
        "not every path",
    );
    rejected(
        "fun choose() -> Int { return \"wrong\" }\nfun main() {}\n",
        "QI4102",
        "Int",
    );
}

#[test]
fn boolean_and_string_inequality_results_infer_through_arguments_and_recursion() {
    let program = accepted(&[(
        "src/main.qi",
        r#"fun main() {
    assert(identity(different("界", "文")))
    assert(even(4) == true)
    assert((false == true) != (true != false))
}
fun identity(value: Bool) { return value }
fun different(left: String, right: String) { return left != right }
fun even(n: Int) -> Bool {
    if n == 0 { return true }
    return odd(n - 1) == true
}
fun odd(n: Int) -> Bool {
    if n == 0 { return false }
    return even(n - 1) != false
}
"#,
    )]);
    for name in ["identity", "different", "even", "odd"] {
        assert_eq!(return_type(&program, name), Type::Bool);
    }
    rejected(
        "fun main() { assert(recur(1)) }\nfun recur(n: Int) { return recur(n - 1) == true }\n",
        "QI4109",
        "recur",
    );
}

#[test]
fn comparison_helpers_preserve_source_function_ids_modules_and_per_operation_spans() {
    let first =
        "fun first() { return false == true }\nfun main() { assert(second() != first()) }\n";
    let second = "fun second() { return \"界\" != \"文\" }\n";
    let program = accepted(&[("src/a.qi", first), ("src/b.qi", second)]);
    assert_eq!(program.entry, FunctionId::new(1));
    assert_eq!(program.functions.len(), 7); // three declarations, four internal functions
    for (index, name) in ["first", "main", "second"].iter().enumerate() {
        assert_eq!(program.functions[index].id, FunctionId::new(index as u32));
        assert_eq!(program.functions[index].name, *name);
    }
    assert_eq!(
        program.modules[0].functions[..2],
        [FunctionId::new(0), FunctionId::new(1)]
    );
    assert_eq!(program.modules[1].functions[0], FunctionId::new(2));

    let mut locations = Vec::new();
    for helper in &program.functions[3..] {
        assert!(
            helper.name.contains('$'),
            "{} must be unspellable in Qi",
            helper.name
        );
        let module = program.module(helper.module).unwrap();
        assert!(module.functions.contains(&helper.id));
        let source = match module.path.as_str() {
            "src/a.qi" => first,
            "src/b.qi" => second,
            other => panic!("unexpected helper source module {other}"),
        };
        let span = helper.span;
        locations.push(source[span.start() as usize..span.end() as usize].to_owned());
        assert_eq!(span.source_id().raw(), helper.module.raw());
        assert!(helper
            .parameters
            .iter()
            .all(|parameter| parameter.ty == Type::Bool));
        assert_eq!(helper.return_type, Type::Bool);
    }
    locations.sort();
    assert_eq!(
        locations,
        [
            "\"界\" != \"文\"",
            "false == true",
            "second() != first()",
            "second() != first()"
        ]
    );
}

#[test]
fn mixed_and_ordered_non_integer_comparisons_keep_operator_diagnostics() {
    for expression in [
        "true == 1",
        "1 != false",
        "\"text\" != true",
        "false == \"text\"",
        "true < false",
        "false >= true",
        "\"a\" < \"b\"",
        "\"a\" >= \"b\"",
        "true + false",
    ] {
        let source = format!("fun main() {{ let invalid = {expression} }}\n");
        let error = rejected(&source, "QI4201", "operator");
        let span = error.labels()[0].span();
        assert_eq!(
            &source[span.start() as usize..span.end() as usize],
            expression
        );
    }
}

#[test]
fn generated_helper_names_are_unavailable_to_source_function_lookup() {
    let program = accepted(&[(
        "src/main.qi",
        "fun main() { assert(qi_eq(false, true) == false) }\nfun qi_eq(a: Bool, b: Bool) { return a == b }\n",
    )]);
    for helper in &program.functions[2..] {
        let source = format!("fun main() {{ {}(false, true) }}\n", helper.name);
        let (_, result) = analyze_sources(&[("src/main.qi", &source)]);
        assert!(
            result
                .unwrap_err()
                .iter()
                .any(|error| error.code() == "QI3001"),
            "internal names must fail lexing, not become user-visible functions"
        );
    }
    rejected("fun main() { qi_eq(false, true) }\n", "QI4004", "qi_eq");
}
