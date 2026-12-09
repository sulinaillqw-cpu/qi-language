//! SDK composition boundaries registered by continuation 401.
use qi_host_sdk::{
    services::{
        sqlite::{Database, SqlValue},
        ServiceLimits,
    },
    BoundFunction, HostErrorKind, OperationLimits, Program, Stage, Type, ValueError,
};
use std::{cell::Cell, time::Instant};

fn increment() -> (Program, BoundFunction) {
    let program = Program::compile(
        "execution-control-boundaries.qi",
        "fun increment(value: Int) -> Int { return value + 1 }\nfun main() {}",
    )
    .unwrap();
    let function = program
        .bind_function("increment", &[Type::Int], &Type::Int)
        .unwrap();
    (program, function)
}

fn assert_reusable(program: &Program, function: &BoundFunction) {
    let measured = program
        .invoke(
            function,
            &OperationLimits::default(),
            |context| Ok(vec![context.integer(41)?]),
            |context, value| context.as_int(value),
        )
        .unwrap();
    assert_eq!(measured.value, 42);
    assert!(measured.usage.execution.unwrap().instructions > 0);
}

#[test]
fn cancelled_input_and_expired_entry_skip_later_stages_and_allow_fresh_invocation() {
    let (program, function) = increment();
    let control = OperationLimits::default();
    let token = control.execution.execution.cancellation.clone();
    let decoded = Cell::new(false);
    let error = program
        .invoke(
            &function,
            &control,
            |context| {
                let value = context.integer(41)?;
                token.cancel();
                Ok(vec![value])
            },
            |context, value| {
                decoded.set(true);
                context.as_int(value)
            },
        )
        .unwrap_err();
    assert_eq!(error.stage, Stage::Input);
    assert_eq!(error.category(), "cancelled");
    assert!(matches!(
        error.kind,
        HostErrorKind::Value(ValueError::Cancelled)
    ));
    assert!(error.usage.input_values.unwrap().work > 0);
    assert!(error.usage.input_lists.is_some());
    assert!(error.usage.execution.is_none());
    assert!(error.usage.output_values.is_none());
    assert!(!decoded.get());

    let mut expired = OperationLimits::default();
    expired.execution.execution.deadline = Some(Instant::now());
    let encoded = Cell::new(false);
    let error = program
        .invoke(
            &function,
            &expired,
            |context| {
                encoded.set(true);
                Ok(vec![context.integer(41)?])
            },
            |context, value| {
                decoded.set(true);
                context.as_int(value)
            },
        )
        .unwrap_err();
    assert_eq!(error.stage, Stage::Input);
    assert_eq!(error.category(), "limit_exceeded");
    assert!(matches!(
        error.kind,
        HostErrorKind::Value(ValueError::DeadlineExceeded)
    ));
    assert!(error.usage.input_values.is_none());
    assert!(error.usage.execution.is_none());
    assert!(!encoded.get());
    assert!(!decoded.get());
    assert_reusable(&program, &function);
}

#[test]
fn vm_limit_and_cancelled_output_preserve_completed_usage_without_success_result() {
    let (program, function) = increment();
    let mut no_instructions = OperationLimits::default();
    no_instructions.execution.execution.max_instructions = 0;
    let decoded = Cell::new(false);
    let error = program
        .invoke(
            &function,
            &no_instructions,
            |context| Ok(vec![context.integer(41)?]),
            |context, value| {
                decoded.set(true);
                context.as_int(value)
            },
        )
        .unwrap_err();
    assert_eq!(error.stage, Stage::Run);
    assert_eq!(error.category(), "limit_exceeded");
    assert!(matches!(
        error.kind,
        HostErrorKind::Runtime(lyi_vm::CheckedRuntimeErrorKind::LimitExceeded {
            kind: lyi_vm::CheckedExecutionLimitKind::Instructions
        })
    ));
    assert!(error.usage.input_values.unwrap().work > 0);
    assert_eq!(error.usage.execution.unwrap().instructions, 0);
    assert!(error.usage.runtime_values.is_some());
    assert!(error.usage.runtime_lists.is_some());
    assert!(error.usage.output_values.is_none());
    assert!(!decoded.get());
    assert_eq!(
        error.location.unwrap().source_name,
        "execution-control-boundaries.qi"
    );

    let control = OperationLimits::default();
    let token = control.execution.execution.cancellation.clone();
    let error = program
        .invoke(
            &function,
            &control,
            |context| Ok(vec![context.integer(41)?]),
            |context, value| {
                let value = context.as_int(value)?;
                assert_eq!(value, 42);
                decoded.set(true);
                token.cancel();
                Ok(value)
            },
        )
        .unwrap_err();
    assert!(decoded.get());
    assert_eq!(error.stage, Stage::Output);
    assert_eq!(error.category(), "cancelled");
    assert!(matches!(
        error.kind,
        HostErrorKind::Value(ValueError::Cancelled)
    ));
    assert!(error.usage.input_values.unwrap().work > 0);
    assert!(error.usage.execution.unwrap().instructions > 0);
    assert!(error.usage.runtime_values.is_some());
    assert!(error.usage.runtime_lists.is_some());
    assert!(error.usage.output_values.unwrap().work > 0);
    assert!(error.usage.output_lists.is_some());
    assert_reusable(&program, &function);
}

#[test]
fn cancellation_after_sql_insert_rolls_back_before_commit_and_connection_is_reusable() {
    let control = OperationLimits::default();
    let limits = ServiceLimits::default();
    let mut database = Database::memory(&control).unwrap();
    database
        .execute("CREATE TABLE data(id INTEGER)", &[], &limits, &control)
        .unwrap();
    let result = database.transaction(&limits, &control, |database| {
        assert_eq!(
            database.execute("INSERT INTO data VALUES(1)", &[], &limits, &control)?,
            1
        );
        control.execution.execution.cancellation.cancel();
        Ok(())
    });
    assert_eq!(result.unwrap_err().code, "Cancelled");

    let fresh = OperationLimits::default();
    assert!(database
        .query("SELECT id FROM data", &[], &limits, &fresh)
        .unwrap()
        .rows
        .is_empty());
    assert_eq!(
        database
            .transaction(&limits, &fresh, |database| {
                database.execute("INSERT INTO data VALUES(2)", &[], &limits, &fresh)
            })
            .unwrap(),
        1
    );
    assert_eq!(
        database
            .query("SELECT id FROM data", &[], &limits, &fresh)
            .unwrap()
            .rows,
        vec![vec![SqlValue::Integer(2)]]
    );
}
