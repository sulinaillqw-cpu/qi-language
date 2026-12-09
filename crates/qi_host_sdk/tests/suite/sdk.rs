use lyi_hir::schema::{RawListElement, RawType};
use qi_host_sdk::{
    services::{
        clock,
        files::{self, WriteMode},
        json,
        sqlite::{Database, SqlValue},
        ServiceError, ServiceLimits,
    },
    values::SchemaBindings,
    OperationLimits, Program, Stage, Type,
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

#[test]
fn reusable_program_invocation_checks_signatures_program_identity_and_control() {
    let first = Program::compile(
        "first.qi",
        "fun increment(value: Int) -> Int { return value + 1 }\nfun main() {}",
    )
    .unwrap();
    let bound = first
        .bind_function("increment", &[Type::Int], &Type::Int)
        .unwrap();
    let result = first
        .invoke(
            &bound,
            &OperationLimits::default(),
            |context| Ok(vec![context.integer(41)?]),
            |context, value| context.as_int(value),
        )
        .unwrap();
    assert_eq!(result.value, 42);
    assert!(result.usage.execution.unwrap().instructions > 0);
    assert!(first
        .bind_function("increment", &[Type::String], &Type::Int)
        .is_err());
    let second = Program::compile(
        "second.qi",
        "fun decrement(value: Int) -> Int { return value - 1 }\nfun main() {}",
    )
    .unwrap();
    assert_eq!(
        second
            .invoke(
                &bound,
                &OperationLimits::default(),
                |context| Ok(vec![context.integer(41)?]),
                |context, value| context.as_int(value)
            )
            .unwrap_err()
            .stage,
        Stage::Bind
    );
    let control = OperationLimits::default();
    control.execution.execution.cancellation.cancel();
    assert_eq!(
        first
            .invoke(
                &bound,
                &control,
                |context| Ok(vec![context.integer(41)?]),
                |context, value| context.as_int(value)
            )
            .unwrap_err()
            .category(),
        "cancelled"
    );
}

#[test]
fn returned_closure_survives_context_drop_and_is_reused_across_host_calls() {
    let source = r#"fun maker(base: Int) -> fun(Int)->Int {
    return fun(value: Int) -> Int { return base + value }
}
fun apply(callback: fun(Int)->Int, value: Int) -> Int {
    return callback(value)
}
fun main() {}
"#;
    let program = Program::compile("callbacks.qi", source).unwrap();
    let bindings = SchemaBindings::new(program.schema().unwrap()).unwrap();
    let callback_type = bindings.function_type(&[Type::Int], &Type::Int).unwrap();
    let maker = program
        .bind_function("maker", &[Type::Int], &callback_type)
        .unwrap();
    let apply = program
        .bind_function("apply", &[callback_type, Type::Int], &Type::Int)
        .unwrap();
    let callback = program
        .invoke(
            &maker,
            &OperationLimits::default(),
            |context| Ok(vec![context.integer(40)?]),
            |context, value| context.copy(value),
        )
        .unwrap()
        .value;
    for argument in [2, 5] {
        let result = program
            .invoke(
                &apply,
                &OperationLimits::default(),
                |context| Ok(vec![context.copy(&callback)?, context.integer(argument)?]),
                |context, value| context.as_int(value),
            )
            .unwrap();
        assert_eq!(result.value, 40 + argument);
    }

    let foreign = Program::compile("foreign.qi", source).unwrap();
    let foreign_bindings = SchemaBindings::new(foreign.schema().unwrap()).unwrap();
    let foreign_type = foreign_bindings
        .function_type(&[Type::Int], &Type::Int)
        .unwrap();
    let foreign_apply = foreign
        .bind_function("apply", &[foreign_type, Type::Int], &Type::Int)
        .unwrap();
    assert!(foreign
        .invoke(
            &foreign_apply,
            &OperationLimits::default(),
            |context| Ok(vec![context.copy(&callback)?, context.integer(2)?]),
            |context, value| context.as_int(value),
        )
        .is_err());
}

#[test]
fn named_value_contracts_handle_reordered_fields_variants_and_foreign_schema() {
    let source="enum Mode { Off\nOn(Int) }\nstruct Input { label: String\nmode: Mode }\nfun echo(input: Input)->Input { return input }\nfun main() {}";
    let program = Program::compile("values.qi", source).unwrap();
    let bindings = SchemaBindings::new(program.schema().unwrap()).unwrap();
    bindings
        .check_enum("Mode", &[("On", vec![RawType::Int]), ("Off", vec![])])
        .unwrap();
    bindings
        .check_struct(
            "Input",
            &[
                ("mode", bindings.raw_type("Mode").unwrap()),
                ("label", RawType::String),
            ],
        )
        .unwrap();
    let echo = program
        .bind_function(
            "echo",
            &[bindings.named_type("Input").unwrap()],
            &bindings.named_type("Input").unwrap(),
        )
        .unwrap();
    let result = program
        .invoke(
            &echo,
            &OperationLimits::default(),
            |context| {
                let integer = context.integer(5)?;
                let mode = bindings.enumeration(context, "Mode", "On", &[integer])?;
                let label = context.string("中文😀")?;
                Ok(vec![bindings.structure(
                    context,
                    "Input",
                    vec![("mode", mode), ("label", label)],
                )?])
            },
            |context, value| {
                let mode = bindings.field(context, value, "Input", "mode")?;
                assert!(bindings.is_variant(context, &mode, "Mode", "On")?);
                let label = bindings.field(context, value, "Input", "label")?;
                Ok(context.as_string(&label)?.to_owned())
            },
        )
        .unwrap();
    assert_eq!(result.value, "中文😀");
    assert!(bindings.named_type("Missing").is_err());
}

#[test]
fn clock_handles_leap_days_offsets_negative_epoch_and_checked_arithmetic() {
    let leap = clock::parse_rfc3339("2024-02-29T23:59:59.123+08:00").unwrap();
    assert_eq!(
        clock::format_rfc3339(&clock::add_millis(&leap, 1000).unwrap()),
        "2024-03-01T00:00:00.123+08:00"
    );
    assert!(clock::parse_rfc3339("2023-02-29T00:00:00Z").is_err());
    assert_eq!(clock::from_unix_millis(-1).unwrap().timestamp_millis(), -1);
    let utc = clock::parse_rfc3339("2024-02-29T15:59:59.123Z").unwrap();
    assert_eq!(leap.timestamp_millis(), utc.timestamp_millis());
    let control = OperationLimits::default();
    assert!(clock::now_utc(&control).is_ok());
    control.execution.execution.cancellation.cancel();
    assert_eq!(clock::now_utc(&control).unwrap_err().code, "Cancelled");
}

#[test]
fn json_rejects_duplicate_keys_and_applies_node_depth_byte_and_control_limits() {
    let limits = ServiceLimits::default();
    let control = OperationLimits::default();
    for invalid in [
        r#"{"a":1,"a":2}"#,
        r#"{"x":{"a":1,"\u0061":2}}"#,
        "NaN",
        "{}[]",
        r#""\uD800""#,
    ] {
        assert!(
            json::parse(invalid.as_bytes(), &limits, &control).is_err(),
            "{invalid}"
        );
    }
    let document = json::parse(br#"{"amounts":[1,2,3],"note":"x"}"#, &limits, &control).unwrap();
    assert_eq!(document.nodes, 6);
    assert_eq!(
        json::parse(
            &json::encode(&document.value, &limits, &control).unwrap(),
            &limits,
            &control
        )
        .unwrap()
        .value,
        document.value
    );
    let mut small = limits.clone();
    small.max_json_nodes = 2;
    assert_eq!(
        json::parse(b"[1,2]", &small, &control).unwrap_err().code,
        "JsonNodesExceeded"
    );
    small = limits.clone();
    small.max_json_depth = 1;
    assert_eq!(
        json::parse(b"[1]", &small, &control).unwrap_err().code,
        "JsonDepthExceeded"
    );
    small = limits.clone();
    small.max_bytes = 1;
    assert_eq!(
        json::parse(b"{}", &small, &control).unwrap_err().code,
        "ByteLimitExceeded"
    );
    assert_eq!(
        json::encode(&document.value, &small, &control)
            .unwrap_err()
            .code,
        "ByteLimitExceeded"
    );
    let mut expired = OperationLimits::default();
    expired.execution.execution.deadline = Some(Instant::now() - Duration::from_secs(1));
    assert_eq!(
        json::parse(b"{}", &limits, &expired).unwrap_err().code,
        "DeadlineExceeded"
    );
}

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "qi-sdk-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        assert!(self.0.is_absolute() && self.0.starts_with(std::env::temp_dir()));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn bounded_files_preserve_utf8_and_report_disposition_errors() {
    let directory = Directory::new();
    let path = directory.0.join("data.txt");
    let limits = ServiceLimits::default();
    let control = OperationLimits::default();
    files::write(
        &path,
        "原样\r\n😀".as_bytes(),
        WriteMode::CreateNew,
        &limits,
        &control,
    )
    .unwrap();
    assert!(files::write(&path, b"overwrite", WriteMode::CreateNew, &limits, &control).is_err());
    files::write(&path, b"!", WriteMode::Append, &limits, &control).unwrap();
    assert_eq!(
        files::read_utf8(&path, &limits, &control).unwrap(),
        "原样\r\n😀!"
    );
    let mut small = limits.clone();
    small.max_bytes = 1;
    assert_eq!(
        files::read(&path, &small, &control).unwrap_err().code,
        "ByteLimitExceeded"
    );
    let cancelled = OperationLimits::default();
    cancelled.execution.execution.cancellation.cancel();
    let absent = directory.0.join("cancelled.txt");
    assert_eq!(
        files::write(&absent, b"data", WriteMode::Replace, &limits, &cancelled)
            .unwrap_err()
            .code,
        "Cancelled"
    );
    assert!(!absent.exists());
    files::write(&path, &[0xff], WriteMode::Replace, &limits, &control).unwrap();
    assert_eq!(
        files::read_utf8(&path, &limits, &control).unwrap_err().code,
        "InvalidUtf8"
    );
}

#[test]
fn sqlite_uses_typed_parameters_transactions_limits_and_cancelled_progress() {
    let control = OperationLimits::default();
    let limits = ServiceLimits::default();
    let mut database = Database::memory(&control).unwrap();
    database
        .execute(
            "CREATE TABLE data(id INTEGER PRIMARY KEY,note TEXT)",
            &[],
            &limits,
            &control,
        )
        .unwrap();
    database
        .transaction(&limits, &control, |database| {
            database.execute(
                "INSERT INTO data(id,note) VALUES(?1,?2)",
                &[SqlValue::Integer(1), SqlValue::Text("中文😀".into())],
                &limits,
                &control,
            )
        })
        .unwrap();
    let rollback: Result<(), ServiceError> = database.transaction(&limits, &control, |database| {
        database.execute(
            "INSERT INTO data(id,note) VALUES(2,'rollback')",
            &[],
            &limits,
            &control,
        )?;
        Err(ServiceError::new("ExpectedFailure", "rollback"))
    });
    assert_eq!(rollback.unwrap_err().code, "ExpectedFailure");
    let result = database
        .query(
            "SELECT id,note FROM data ORDER BY id",
            &[],
            &limits,
            &control,
        )
        .unwrap();
    assert_eq!(
        result.rows,
        vec![vec![SqlValue::Integer(1), SqlValue::Text("中文😀".into())]]
    );
    assert_eq!(
        database
            .execute(
                "INSERT INTO data(id,note) VALUES(3,'returning') RETURNING id",
                &[],
                &limits,
                &control
            )
            .unwrap_err()
            .code,
        "ExpectedExecuteStatement"
    );
    assert!(database
        .query("DELETE FROM data", &[], &limits, &control)
        .is_err());
    let mut tiny = limits.clone();
    tiny.max_sql_rows = 0;
    assert!(database
        .query("SELECT * FROM data", &[], &tiny, &control)
        .is_err());
    tiny = limits.clone();
    tiny.max_sql_work = 1000;
    assert_eq!(database.query("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000) SELECT sum(x) FROM n",&[],&tiny,&control).unwrap_err().code,"SqlWorkExceeded");
    let cancelled = OperationLimits::default();
    cancelled.execution.execution.cancellation.cancel();
    assert_eq!(
        database
            .query("SELECT 1", &[], &limits, &cancelled)
            .unwrap_err()
            .code,
        "Cancelled"
    );
}

#[test]
fn second_consumer_reads_json_injects_checked_values_and_persists_qi_summary() {
    let directory = Directory::new();
    let path = directory.0.join("amounts.json");
    let control = OperationLimits::default();
    let limits = ServiceLimits::default();
    files::write(
        &path,
        br#"{"amounts":[10,20,-3]}"#,
        WriteMode::CreateNew,
        &limits,
        &control,
    )
    .unwrap();
    let input = files::read(&path, &limits, &control).unwrap();
    let document = json::parse(&input, &limits, &control).unwrap();
    let amounts = document.value["amounts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_i64().unwrap())
        .collect::<Vec<_>>();
    let program = Program::compile(
        "summary.qi",
        include_str!("../../../../libraries/qi_std/examples/summary.qi"),
    )
    .unwrap();
    let schema = program.schema().unwrap();
    let bindings = SchemaBindings::new(schema).unwrap();
    let list = schema.list_type(RawListElement::Int).unwrap();
    let function = program
        .bind_function(
            "summarize",
            &[Type::List(list.clone())],
            &bindings.named_type("Summary").unwrap(),
        )
        .unwrap();
    let result = program
        .invoke(
            &function,
            &control,
            |context| {
                let values = amounts
                    .iter()
                    .map(|value| context.integer(*value))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(vec![context.list_from_values(&list, &values)?])
            },
            |context, value| {
                let count = bindings.field(context, value, "Summary", "count")?;
                let total = bindings.field(context, value, "Summary", "total")?;
                Ok((context.as_int(&count)?, context.as_int(&total)?))
            },
        )
        .unwrap();
    assert_eq!(result.value, (3, 27));
    let mut database = Database::open(directory.0.join("summary.sqlite3"), &control).unwrap();
    database
        .execute(
            "CREATE TABLE summary(count INTEGER,total INTEGER)",
            &[],
            &limits,
            &control,
        )
        .unwrap();
    database
        .execute(
            "INSERT INTO summary VALUES(?1,?2)",
            &[
                SqlValue::Integer(result.value.0),
                SqlValue::Integer(result.value.1),
            ],
            &limits,
            &control,
        )
        .unwrap();
    assert_eq!(
        database
            .query("SELECT count,total FROM summary", &[], &limits, &control)
            .unwrap()
            .rows[0],
        vec![SqlValue::Integer(3), SqlValue::Integer(27)]
    );
}

#[test]
fn sqlite_busy_commit_is_rolled_back_before_the_database_accepts_another_transaction() {
    let directory = Directory::new();
    let path = directory.0.join("busy.sqlite3");
    let control = OperationLimits::default();
    let limits = ServiceLimits::default();
    let mut database = Database::open(&path, &control).unwrap();
    database
        .execute("CREATE TABLE data(id INTEGER)", &[], &limits, &control)
        .unwrap();
    let reader = rusqlite::Connection::open(&path).unwrap();
    reader.execute_batch("BEGIN; SELECT * FROM data;").unwrap();
    let error = database
        .transaction(&limits, &control, |database| {
            database.execute("INSERT INTO data VALUES(1)", &[], &limits, &control)
        })
        .unwrap_err();
    assert_eq!(error.code, "CommitFailedRolledBack");
    assert!(database
        .query("SELECT * FROM data", &[], &limits, &control)
        .unwrap()
        .rows
        .is_empty());
    reader.execute_batch("ROLLBACK").unwrap();
    database
        .transaction(&limits, &control, |database| {
            database.execute("INSERT INTO data VALUES(2)", &[], &limits, &control)
        })
        .unwrap();
    assert_eq!(
        database
            .query("SELECT id FROM data", &[], &limits, &control)
            .unwrap()
            .rows,
        vec![vec![SqlValue::Integer(2)]]
    );
}

#[test]
fn float_struct_and_list_arguments_use_the_same_schema_bound_checked_value_path() {
    let source="struct Reading { value: Float }\nfun calculate(record: Reading, values: List<Float>)->Reading { return Reading(value:record.value + list_get(values,0)) }\nfun main() {}";
    let program = Program::compile("float-aggregates.qi", source).unwrap();
    let schema = program.schema().unwrap();
    let bindings = SchemaBindings::new(schema).unwrap();
    bindings
        .check_struct("Reading", &[("value", RawType::Float)])
        .unwrap();
    let list = schema.list_type(RawListElement::Float).unwrap();
    let function = program
        .bind_function(
            "calculate",
            &[
                bindings.named_type("Reading").unwrap(),
                Type::List(list.clone()),
            ],
            &bindings.named_type("Reading").unwrap(),
        )
        .unwrap();
    let result = program
        .invoke(
            &function,
            &OperationLimits::default(),
            |context| {
                let scalar = context.float(lyi_hir::FiniteFloat::new(1.5).unwrap())?;
                let record = bindings.structure(context, "Reading", vec![("value", scalar)])?;
                let scalar = context.float(lyi_hir::FiniteFloat::new(2.0).unwrap())?;
                let values = context.list_from_values(&list, &[scalar])?;
                Ok(vec![record, values])
            },
            |context, value| {
                let value = bindings.field(context, value, "Reading", "value")?;
                context.as_float(&value)
            },
        )
        .unwrap();
    assert_eq!(result.value.get(), 3.5);
}

#[test]
fn result_queries_reject_transaction_and_attach_statements_before_execution() {
    let control = OperationLimits::default();
    let limits = ServiceLimits::default();
    let mut database = Database::memory(&control).unwrap();
    database
        .execute("CREATE TABLE data(id INTEGER)", &[], &limits, &control)
        .unwrap();
    for sql in [
        "BEGIN",
        "COMMIT",
        "ROLLBACK",
        "SAVEPOINT hidden",
        "ATTACH DATABASE ':memory:' AS sneaky",
        "DETACH DATABASE sneaky",
    ] {
        assert_eq!(
            database
                .query(sql, &[], &limits, &control)
                .unwrap_err()
                .code,
            "ExpectedReadQuery",
            "{sql}"
        );
    }
    database
        .transaction(&limits, &control, |database| {
            database.execute("INSERT INTO data VALUES(7)", &[], &limits, &control)
        })
        .unwrap();
    assert_eq!(
        database
            .query(
                "WITH ids AS (SELECT id FROM data) SELECT id FROM ids",
                &[],
                &limits,
                &control
            )
            .unwrap()
            .rows,
        vec![vec![SqlValue::Integer(7)]]
    );
    assert_eq!(
        database
            .query(
                "SELECT name FROM pragma_database_list",
                &[],
                &limits,
                &control
            )
            .unwrap()
            .rows,
        vec![vec![SqlValue::Text("main".into())]]
    );
}
