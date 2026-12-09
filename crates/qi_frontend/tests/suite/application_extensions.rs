use lyi_diagnostics::SourceMap;
use qi_frontend::{analyze, analyze_application, QiSourceFile};

fn application(body: &str) -> String {
    format!("fun app_main(args: List<String>) -> AppResult {{\n{body}\nreturn AppResult(exit_code: 0, stdout: \"\", stderr: \"\", output: OutputPlan::None)\n}}")
}

fn checked(
    source: &str,
    app: bool,
) -> Result<lyi_hir::TypedProgram, Vec<lyi_diagnostics::Diagnostic>> {
    let mut sources = SourceMap::new();
    let id = sources.add_source("src/main.qi", source);
    let files = [QiSourceFile {
        name: "src/main.qi".into(),
        text: source.into(),
    }];
    if app {
        analyze_application(&files, &[id])
    } else {
        analyze(&files, &[id])
    }
}

#[test]
fn old_application_prelude_shape_is_preserved_and_strings_do_not_inject_services() {
    let old = checked(
        &application("let text = \"SysHttpResult sys_now_millis sys_db_query\""),
        true,
    )
    .unwrap();
    assert_eq!(old.schema().unwrap().declaration_count(), 6);
    let extended = checked(&application("let now = sys_now_millis()"), true).unwrap();
    let old_schema = old.schema().unwrap();
    let extended_schema = extended.schema().unwrap();
    assert_eq!(extended_schema.declaration_count(), 12);
    for index in 0..old_schema.declaration_count() {
        assert_eq!(
            old_schema.declaration_at(index).unwrap().1,
            extended_schema.declaration_at(index).unwrap().1
        );
    }
}

#[test]
fn service_calls_and_error_payloads_typecheck_with_complete_shared_prelude() {
    let source = application(
        r#"
let now = sys_now_millis()
let json = sys_json_get("{}", "/key")
let http = sys_http_get("https://example.invalid/value")
let rows = sys_db_query("fixture", "SELECT value FROM records", "[]")
match now { SysTimeResult::Ok(milliseconds) => { let text = int_to_string(milliseconds) }
SysTimeResult::Err(error) => { let message = error.message } }
match json { SysJsonResult::Found(text) => {}
SysJsonResult::Missing => {}
SysJsonResult::Err(error) => { let code = error.code } }
match http { SysHttpResult::Ok(response) => { let status = response.status
let headers = response.headers_json
let body = response.body }
SysHttpResult::Err(error) => {} }
match rows { SysDbResult::Rows(text) => {}
SysDbResult::Err(error) => {} }
"#,
    );
    let program = checked(&source, true).unwrap_or_else(|errors| panic!("{errors:?}"));
    program
        .validate()
        .expect("service source must retain valid shared HIR");
}

#[test]
fn service_types_alone_trigger_injection_and_bad_signatures_keep_diagnostics() {
    let source = format!("fun check(value: SysJsonResult) {{ match value {{ SysJsonResult::Found(text) => {{}}\nSysJsonResult::Missing => {{}}\nSysJsonResult::Err(error) => {{}} }} }}\n{}", application(""));
    assert_eq!(
        checked(&source, true)
            .unwrap()
            .schema()
            .unwrap()
            .declaration_count(),
        12
    );
    for (body, code) in [
        ("let time = sys_now_millis(1)", "QI4006"),
        ("let json = sys_json_get(1, \"\")", "QI4102"),
        ("let rows = sys_db_query(\"db\", \"SELECT 1\", 3)", "QI4102"),
    ] {
        assert_eq!(
            checked(&application(body), true).unwrap_err()[0].code(),
            code
        );
    }
    assert_eq!(
        checked(
            "fun main() { let response = sys_http_get(\"https://example.invalid\") }",
            false
        )
        .unwrap_err()[0]
            .code(),
        "QI4005"
    );
}
