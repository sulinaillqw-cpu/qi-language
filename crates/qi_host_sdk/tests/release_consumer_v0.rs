//! Frozen public API caller, registered under the 391 pre-1.0 compatibility policy.
use qi_host_sdk::{OperationLimits, Program, Stage, Type};

#[test]
fn registered_v0_caller_rebinds_after_recompile_and_rejects_old_binding() {
    let source = "fun increment(value: Int) -> Int { return value + 1 }\nfun main() {}\n";
    let first = Program::compile("consumer.qi", source).unwrap();
    let binding = first
        .bind_function("increment", &[Type::Int], &Type::Int)
        .unwrap();
    let result = first
        .invoke(
            &binding,
            &OperationLimits::default(),
            |context| Ok(vec![context.integer(41)?]),
            |context, value| context.as_int(value),
        )
        .unwrap();
    assert_eq!(result.value, 42);
    let rebuilt = Program::compile("consumer.qi", source).unwrap();
    let error = rebuilt
        .invoke(
            &binding,
            &OperationLimits::default(),
            |context| Ok(vec![context.integer(41)?]),
            |context, value| context.as_int(value),
        )
        .unwrap_err();
    assert_eq!(error.stage, Stage::Bind);
    let rebound = rebuilt
        .bind_function("increment", &[Type::Int], &Type::Int)
        .unwrap();
    let result = rebuilt
        .invoke(
            &rebound,
            &OperationLimits::default(),
            |context| Ok(vec![context.integer(41)?]),
            |context, value| context.as_int(value),
        )
        .unwrap();
    assert_eq!(result.value, 42);
}
