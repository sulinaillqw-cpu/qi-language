use lyi_vm::application::{AppCapabilities, AppRunOptions};
use qi_host_sdk::{
    services::{
        application::{default_application_limits, new_control, HostServices, NoFileServices},
        sqlite::Database,
    },
    OperationLimits, Program,
};
use std::{
    io::{Read, Write},
    net::TcpListener,
};

#[test]
fn actual_qi_application_calls_clock_json_loopback_http_and_sqlite_through_sdk() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(std::time::Duration::from_secs(5)))
            .unwrap();
        let mut request = [0u8; 2048];
        let _ = stream.read(&mut request);
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello")
            .unwrap();
    });
    let program = Program::compile_application(
        "services.qi",
        include_str!("../../../../libraries/qi_std/examples/services.qi"),
    )
    .unwrap();
    let mut services = HostServices::default();
    services.http.allow_origin(&origin).unwrap();
    services.register_database(
        "main",
        Database::memory(&OperationLimits::default()).unwrap(),
    );
    let limits = default_application_limits();
    let control = new_control();
    let capabilities = AppCapabilities::new(
        std::env::temp_dir().to_string_lossy().into_owned(),
        Vec::new(),
        None,
    );
    let result = program
        .run_application(
            &[origin],
            &mut services,
            AppRunOptions {
                limits: &limits,
                control: &control,
                capabilities: &capabilities,
            },
        )
        .unwrap();
    server.join().unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stderr, "");
    let parts = result.stdout.splitn(3, '|').collect::<Vec<_>>();
    assert_eq!(parts[0], "42");
    assert_eq!(parts[1], "hello");
    let rows: serde_json::Value = serde_json::from_str(parts[2]).unwrap();
    assert_eq!(rows["columns"], serde_json::json!(["answer"]));
    assert_eq!(rows["rows"], serde_json::json!([[41]]));
    assert_eq!(result.usage.io.metadata_ops, 4);
    assert!(result.usage.io.read_bytes > 0);
    assert!(result.usage.io.work > 0);
}

#[test]
fn old_services_implementations_receive_typed_unsupported_result_for_new_ops() {
    let source="fun app_main(argv: List<String>)->AppResult { match sys_now_millis() { SysTimeResult::Ok(value)=>{return AppResult(exit_code:1,stdout:\"\",stderr:\"unexpected\",output:OutputPlan::None)} SysTimeResult::Err(error)=>{return AppResult(exit_code:0,stdout:error.code,stderr:\"\",output:OutputPlan::None)} } }";
    let program = Program::compile_application("unsupported.qi", source).unwrap();
    let mut services = NoFileServices;
    let limits = default_application_limits();
    let control = new_control();
    let capabilities = AppCapabilities::new(
        std::env::temp_dir().to_string_lossy().into_owned(),
        Vec::new(),
        None,
    );
    let result = program
        .run_application(
            &[],
            &mut services,
            AppRunOptions {
                limits: &limits,
                control: &control,
                capabilities: &capabilities,
            },
        )
        .unwrap();
    assert_eq!(result.stdout, "Unsupported");
}

#[test]
fn qi_db_query_returns_typed_errors_for_begin_attach_and_keeps_registry_unchanged() {
    let source = r#"
fun failed(message: String) -> AppResult { return AppResult(exit_code: 3, stdout: "", stderr: message, output: OutputPlan::None) }
fun app_main(argv: List<String>) -> AppResult {
    match sys_db_query("main", "BEGIN", "[]") {
        SysDbResult::Rows(value) => { return failed("accepted BEGIN") }
        SysDbResult::Err(error) => { if error.code != "ExpectedReadQuery" { return failed(error.code) } }
    }
    match sys_db_query("main", "ATTACH DATABASE ':memory:' AS sneaky", "[]") {
        SysDbResult::Rows(value) => { return failed("accepted ATTACH") }
        SysDbResult::Err(error) => { if error.code != "ExpectedReadQuery" { return failed(error.code) } }
    }
    match sys_db_query("main", "SELECT name FROM pragma_database_list", "[]") {
        SysDbResult::Rows(value) => { return AppResult(exit_code: 0, stdout: value, stderr: "", output: OutputPlan::None) }
        SysDbResult::Err(error) => { return failed(error.code) }
    }
}
"#;
    let program = Program::compile_application("db-query-boundaries.qi", source).unwrap();
    let mut services = HostServices::default();
    services.register_database(
        "main",
        Database::memory(&OperationLimits::default()).unwrap(),
    );
    let limits = default_application_limits();
    let control = new_control();
    let capabilities = AppCapabilities::new(
        std::env::temp_dir().to_string_lossy().into_owned(),
        Vec::new(),
        None,
    );
    let result = program
        .run_application(
            &[],
            &mut services,
            AppRunOptions {
                limits: &limits,
                control: &control,
                capabilities: &capabilities,
            },
        )
        .unwrap();
    assert_eq!(result.exit_code, 0);
    assert_eq!(result.stderr, "");
    let value: serde_json::Value = serde_json::from_str(&result.stdout).unwrap();
    assert_eq!(value["rows"], serde_json::json!([["main"]]));
}
