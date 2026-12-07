//! Cooperative limits for automated embedding; not an OS memory sandbox.
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::{Duration, Instant};

use crate::RuntimeError;
use lyi_diagnostics::Span;

#[derive(Debug, Clone, Default)]
pub struct CancellationToken(Arc<AtomicBool>);

impl CancellationToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

/// Limits reset for each invocation. Deadline is absolute and deliberately does
/// not reset when the same limits are reused. Limited execution never reads stdin.
#[derive(Debug, Clone)]
pub struct ExecutionLimits {
    pub max_instructions: u64,
    pub deadline: Option<Instant>,
    pub cancellation: CancellationToken,
    pub max_stdout_bytes: usize,
    pub max_string_bytes: usize,
}

impl Default for ExecutionLimits {
    fn default() -> Self {
        Self {
            max_instructions: 100_000,
            deadline: Some(Instant::now() + Duration::from_secs(1)),
            cancellation: CancellationToken::default(),
            max_stdout_bytes: 65_536,
            max_string_bytes: 65_536,
        }
    }
}

impl ExecutionLimits {
    pub(crate) fn check(&self, executed: u64, span: Span) -> Result<(), RuntimeError> {
        if self.cancellation.is_cancelled() {
            return Err(RuntimeError::ExecutionCancelled { span });
        }
        if self.deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(RuntimeError::ExecutionDeadlineExceeded { span });
        }
        if executed >= self.max_instructions {
            return Err(RuntimeError::ExecutionBudgetExceeded {
                limit: self.max_instructions,
                span,
            });
        }
        Ok(())
    }

    pub(crate) fn check_size(
        &self,
        resource: &'static str,
        size: usize,
        span: Span,
    ) -> Result<(), RuntimeError> {
        let limit = if resource == "stdout" {
            self.max_stdout_bytes
        } else {
            self.max_string_bytes
        };
        if size > limit {
            return Err(RuntimeError::ExecutionSizeExceeded {
                resource,
                limit,
                span,
            });
        }
        Ok(())
    }
}
