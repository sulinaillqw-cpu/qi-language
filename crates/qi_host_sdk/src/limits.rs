//! Finite experimental invocation profile. Accounting is per stage and cumulative within a stage.
use std::time::{Duration, Instant};

use lyi_vm::{
    CancellationToken, CheckedExecutionLimits, CheckedExecutionUsage, ExecutionLimits, ListPolicy,
    ListUsage, ValueError, ValueLimits, ValueUsage,
};

/// One request owns one token and one absolute deadline across all three stages.
#[derive(Debug, Clone)]
pub struct OperationLimits {
    pub execution: CheckedExecutionLimits,
    pub lists: ListPolicy,
}

pub fn checkpoint(limits: &OperationLimits) -> Result<(), ValueError> {
    let control = &limits.execution.execution;
    if control.cancellation.is_cancelled() {
        return Err(ValueError::Cancelled);
    }
    if control
        .deadline
        .is_some_and(|deadline| Instant::now() >= deadline)
    {
        return Err(ValueError::DeadlineExceeded);
    }
    Ok(())
}

impl Default for OperationLimits {
    fn default() -> Self {
        Self {
            execution: CheckedExecutionLimits {
                execution: ExecutionLimits {
                    max_instructions: 50_000_000,
                    deadline: Some(Instant::now() + Duration::from_secs(60)),
                    cancellation: CancellationToken::default(),
                    max_stdout_bytes: 0,
                    max_string_bytes: 65_536,
                },
                values: ValueLimits {
                    max_string_bytes: 65_536,
                    max_logical_nodes: 100_000,
                    max_logical_slots: 100_000,
                    max_logical_string_bytes: 16_777_216,
                    max_depth: 32,
                    max_stored_nodes: 20_000_000,
                    max_stored_slots: 20_000_000,
                    max_stored_string_bytes: 268_435_456,
                    max_reference_copies: 20_000_000,
                    max_work: 200_000_000,
                },
                max_call_depth: 64,
                max_operand_slots: 4096,
                max_frame_slots: 4096,
                max_workspace_bytes: 268_435_456,
                max_work: 100_000_000,
            },
            lists: ListPolicy {
                // 1001 and 10000 inputs reach the Qi capacity check.
                max_list_elements: 10_000,
                max_array_request_bytes: 268_435_456,
                checkpoint_batch_elements: 64,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Compile,
    Lower,
    Prepare,
    Bind,
    Input,
    Run,
    Output,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OperationUsage {
    pub input_values: Option<ValueUsage>,
    pub input_lists: Option<ListUsage>,
    pub execution: Option<CheckedExecutionUsage>,
    pub runtime_values: Option<ValueUsage>,
    pub runtime_lists: Option<ListUsage>,
    pub output_values: Option<ValueUsage>,
    pub output_lists: Option<ListUsage>,
}

#[derive(Debug)]
pub struct Measured<T> {
    pub value: T,
    pub usage: OperationUsage,
}
