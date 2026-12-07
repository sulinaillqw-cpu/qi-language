//! cargo run -p qi_host_sdk --example json_summary -- input.json summary.sqlite3
use lyi_hir::schema::{RawListElement, RawType};
use qi_host_sdk::{
    services::{
        clock, files, json,
        sqlite::{Database, SqlValue},
        ServiceLimits,
    },
    values::SchemaBindings,
    OperationLimits, Program, Type,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if arguments.len() != 2 {
        return Err("expected input.json and output.sqlite3 paths".into());
    }
    let control = OperationLimits::default();
    let limits = ServiceLimits::default();
    let input = files::read(&arguments[0], &limits, &control)?;
    let document = json::parse(&input, &limits, &control)?;
    let amounts = document
        .value
        .get("amounts")
        .and_then(serde_json::Value::as_array)
        .ok_or("expected amounts array")?;
    let amounts = amounts
        .iter()
        .map(|value| value.as_i64().ok_or("expected i64 amount"))
        .collect::<Result<Vec<_>, _>>()?;
    let program = Program::compile(
        "summary.qi",
        include_str!("../../../libraries/qi_std/examples/summary.qi"),
    )?;
    let schema = program.schema().ok_or("missing schema")?;
    let bindings = SchemaBindings::new(schema)?;
    bindings.check_struct(
        "Summary",
        &[("count", RawType::Int), ("total", RawType::Int)],
    )?;
    let list = schema
        .list_type(RawListElement::Int)
        .ok_or("missing List<Int>")?;
    let summarize = program.bind_function(
        "summarize",
        &[Type::List(list.clone())],
        &bindings.named_type("Summary")?,
    )?;
    let result = program.invoke(
        &summarize,
        &control,
        |context| {
            let values = amounts
                .iter()
                .map(|amount| context.integer(*amount))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(vec![context.list_from_values(&list, &values)?])
        },
        |context, value| {
            let count = bindings.field(context, value, "Summary", "count")?;
            let total = bindings.field(context, value, "Summary", "total")?;
            Ok((context.as_int(&count)?, context.as_int(&total)?))
        },
    )?;
    let timestamp = clock::now_utc(&control)?.to_rfc3339();
    let mut database = Database::open(&arguments[1], &control)?;
    database.execute("CREATE TABLE IF NOT EXISTS summaries(created_at TEXT NOT NULL,record_count INTEGER NOT NULL,total INTEGER NOT NULL)",&[],&limits,&control)?;
    database.transaction(&limits, &control, |database| {
        database.execute(
            "INSERT INTO summaries(created_at,record_count,total) VALUES(?1,?2,?3)",
            &[
                SqlValue::Text(timestamp),
                SqlValue::Integer(result.value.0),
                SqlValue::Integer(result.value.1),
            ],
            &limits,
            &control,
        )
    })?;
    println!("count={} total={}", result.value.0, result.value.1);
    Ok(())
}
