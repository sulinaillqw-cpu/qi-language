#![forbid(unsafe_code)]
//! CPU reference execution for Lianyi bytecode.
//!
//! The VM intentionally implements bounded value-stack execution, positional
//! calls, fixed `OptionInt` / `ResultInt` values, and buffered stdout. Heap
//! objects, generic containers, effects, and broader runtime services belong
//! to later language phases.

pub mod application;
mod checked_control;
mod checked_value;
mod checked_vm;
mod compact_code;
mod control;
mod vm;

pub use control::{CancellationToken, ExecutionLimits};

pub use checked_control::{
    CheckedExecutionLimitKind, CheckedExecutionLimits, CheckedExecutionUsage, CheckedRuntimeError,
    CheckedRuntimeErrorKind, RuntimeStackFrame,
};
pub use checked_vm::{run_checked, run_checked_function, CheckedExecution};
pub use checked_vm::{
    run_checked_function_with_lists, run_checked_with_lists, CheckedListExecution,
    CheckedListRuntimeError,
};
pub use checked_vm::{
    run_checked_function_with_observer, DebugAction, DebugFrame, DebugState, ExecutionObserver,
};

pub use checked_value::{
    clear_tls_value_pool, CheckedValue, CheckedValueKind, ListPolicy, ListUsage, ValueContext,
    ValueError, ValueLimitKind, ValueLimits, ValueMetrics, ValueUsage,
};

pub use vm::{
    run, OptionInt, ResultInt, ResultIntError, RuntimeError, Value, Vm, VmExecution,
    DEFAULT_MAX_CALL_DEPTH,
};
