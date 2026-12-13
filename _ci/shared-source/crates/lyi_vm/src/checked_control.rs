//! Cooperative accounting for the checked interpreter, without production defaults.
use std::{
    cell::Cell,
    fmt,
    mem::size_of,
    ops::{Deref, DerefMut},
    time::Instant,
};

/// A `Vec<T>` backed by a thread-local recycled allocation whose metered
/// logical capacity always starts at `0` on every invocation, preserving
/// bit-for-bit identical `workspace_bytes` and `work` limit accounting while
/// avoiding OS `HeapAlloc`/`HeapFree` churn across calls.
pub(crate) struct MeteredVec<T> {
    inner: Vec<T>,
    accounted_cap: usize,
}

impl<T> MeteredVec<T> {
    #[inline(always)]
    pub(crate) fn from_reused(mut inner: Vec<T>) -> Self {
        inner.clear();
        Self {
            inner,
            accounted_cap: 0,
        }
    }

    #[inline(always)]
    pub(crate) fn take_inner(&mut self) -> Vec<T> {
        self.accounted_cap = 0;
        let mut vec = std::mem::take(&mut self.inner);
        vec.clear();
        vec
    }

    #[inline(always)]
    pub(crate) fn capacity(&self) -> usize {
        self.accounted_cap
    }
}

impl<T> Deref for MeteredVec<T> {
    type Target = Vec<T>;

    #[inline(always)]
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl<T> DerefMut for MeteredVec<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}

use lyi_bytecode::FunctionId;
use lyi_diagnostics::Span;

use crate::{ExecutionLimits, RuntimeError, ValueError, ValueLimits, ValueUsage};

#[derive(Debug, Clone)]
pub struct CheckedExecutionLimits {
    pub execution: ExecutionLimits,
    pub values: ValueLimits,
    pub max_call_depth: usize,
    pub max_operand_slots: usize,
    pub max_frame_slots: usize,
    pub max_workspace_bytes: u64,
    pub max_work: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckedExecutionLimitKind {
    Instructions,
    CallDepth,
    OperandSlots,
    FrameSlots,
    WorkspaceBytes,
    Work,
    StdoutBytes,
    StringBytes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckedExecutionUsage {
    pub instructions: u64,
    pub work: u64,
    pub workspace_bytes: u64,
    pub peak_operand_slots: usize,
    pub peak_frames: usize,
    pub peak_frame_slots: usize,
    pub stdout_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckedRuntimeErrorKind {
    Application(crate::application::AppFailure),
    InvalidFunction { function: FunctionId },
    HostArity { expected: usize, actual: usize },
    HostType { index: usize, error: ValueError },
    Value { error: ValueError },
    LimitExceeded { kind: CheckedExecutionLimitKind },
    ArithmeticOverflow,
    Cancelled,
    DeadlineExceeded,
    InputDisabled,
    Runtime(RuntimeError),
    InvalidVerifiedState,
}

/// One call-stack frame captured lazily when a checked execution fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuntimeStackFrame {
    pub function: FunctionId,
    pub name: String,
    pub pc: usize,
    pub span: Option<Span>,
}

/// Failures expose counters and a bounded call-stack backtrace, never partial program output or values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedRuntimeError {
    pub kind: CheckedRuntimeErrorKind,
    pub span: Option<Span>,
    pub execution_usage: CheckedExecutionUsage,
    pub value_usage: ValueUsage,
    pub backtrace: Vec<RuntimeStackFrame>,
}

impl CheckedRuntimeError {
    pub fn code(&self) -> Option<&'static str> {
        match &self.kind {
            CheckedRuntimeErrorKind::Runtime(error) => Some(error.code()),
            _ => None,
        }
    }
}

impl fmt::Display for CheckedRuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "checked execution failed: {:?}", self.kind)
    }
}

impl std::error::Error for CheckedRuntimeError {}

#[derive(Debug)]
pub(crate) struct CheckedFailure {
    pub(crate) kind: CheckedRuntimeErrorKind,
    pub(crate) span: Option<Span>,
}

impl CheckedFailure {
    pub(crate) fn new(kind: CheckedRuntimeErrorKind, span: Option<Span>) -> Self {
        Self { kind, span }
    }

    pub(crate) fn value(error: ValueError, span: Option<Span>) -> Self {
        let kind = match error {
            ValueError::Cancelled => CheckedRuntimeErrorKind::Cancelled,
            ValueError::DeadlineExceeded => CheckedRuntimeErrorKind::DeadlineExceeded,
            error => CheckedRuntimeErrorKind::Value { error },
        };
        Self::new(kind, span)
    }

    pub(crate) fn runtime(error: RuntimeError) -> Self {
        let span = error.span();
        Self::new(CheckedRuntimeErrorKind::Runtime(error), span)
    }
}

const DEADLINE_CHECK_STRIDE: u32 = 64;
const CANCEL_CHECK_STRIDE: u32 = 32;

/// The value copy loop observes the invocation's existing token and absolute
/// deadline. Its additional checkpoint work is recorded by the List context.
#[inline(always)]
pub(crate) fn list_checkpoint(limits: &ExecutionLimits) -> Result<(), ValueError> {
    if limits.cancellation.is_cancelled() {
        return Err(ValueError::Cancelled);
    }
    if limits.deadline.is_some_and(|end| Instant::now() >= end) {
        return Err(ValueError::DeadlineExceeded);
    }
    Ok(())
}

#[inline(always)]
pub(crate) fn list_checkpoint_throttled(
    limits: &ExecutionLimits,
    countdown: &Cell<u32>,
) -> Result<(), ValueError> {
    if limits.cancellation.is_cancelled() {
        return Err(ValueError::Cancelled);
    }
    if let Some(end) = limits.deadline {
        let remaining = countdown.get();
        if remaining == 0 {
            if Instant::now() >= end {
                return Err(ValueError::DeadlineExceeded);
            }
            countdown.set(DEADLINE_CHECK_STRIDE);
        } else {
            countdown.set(remaining - 1);
        }
    }
    Ok(())
}

pub(crate) struct CheckedControl<'a> {
    limits: &'a CheckedExecutionLimits,
    usage: CheckedExecutionUsage,
    deadline_countdown: Cell<u32>,
    cancel_countdown: Cell<u32>,
}

impl<'a> CheckedControl<'a> {
    pub(crate) fn new(limits: &'a CheckedExecutionLimits) -> Self {
        Self {
            limits,
            usage: CheckedExecutionUsage {
                instructions: 0,
                work: 0,
                workspace_bytes: 0,
                peak_operand_slots: 0,
                peak_frames: 0,
                peak_frame_slots: 0,
                stdout_bytes: 0,
            },
            deadline_countdown: Cell::new(0),
            cancel_countdown: Cell::new(0),
        }
    }

    pub(crate) fn usage(&self) -> CheckedExecutionUsage {
        self.usage
    }

    fn overflow(span: Option<Span>) -> CheckedFailure {
        CheckedFailure::new(CheckedRuntimeErrorKind::ArithmeticOverflow, span)
    }

    fn limit(kind: CheckedExecutionLimitKind, span: Option<Span>) -> CheckedFailure {
        CheckedFailure::new(CheckedRuntimeErrorKind::LimitExceeded { kind }, span)
    }

    #[inline(always)]
    pub(crate) fn checkpoint(&self, span: Option<Span>) -> Result<(), CheckedFailure> {
        if self.limits.execution.cancellation.is_cancelled() {
            return Err(CheckedFailure::new(
                CheckedRuntimeErrorKind::Cancelled,
                span,
            ));
        }
        if let Some(end) = self.limits.execution.deadline {
            let remaining = self.deadline_countdown.get();
            if remaining == 0 {
                if Instant::now() >= end {
                    return Err(CheckedFailure::new(
                        CheckedRuntimeErrorKind::DeadlineExceeded,
                        span,
                    ));
                }
                self.deadline_countdown.set(DEADLINE_CHECK_STRIDE);
            } else {
                self.deadline_countdown.set(remaining - 1);
            }
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn check_before_instruction(&self, span: Span) -> Result<(), CheckedFailure> {
        if self.limits.execution.cancellation.is_cancelled() {
            return Err(CheckedFailure::new(
                CheckedRuntimeErrorKind::Cancelled,
                Some(span),
            ));
        }
        if let Some(end) = self.limits.execution.deadline {
            if self.deadline_countdown.get() == 0 && Instant::now() >= end {
                return Err(CheckedFailure::new(
                    CheckedRuntimeErrorKind::DeadlineExceeded,
                    Some(span),
                ));
            }
        }
        if self.usage.instructions >= self.limits.execution.max_instructions {
            return Err(Self::limit(
                CheckedExecutionLimitKind::Instructions,
                Some(span),
            ));
        }
        let total = self
            .usage
            .work
            .checked_add(1)
            .ok_or_else(|| Self::overflow(Some(span)))?;
        if total > self.limits.max_work {
            return Err(Self::limit(CheckedExecutionLimitKind::Work, Some(span)));
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn commit_fast_batch(&mut self, instructions: u64, vm_work: u64) {
        self.usage.instructions += instructions;
        self.usage.work += vm_work;
    }

    #[inline(always)]
    pub(crate) fn fast_window_headroom(&self) -> u64 {
        let rem_instr = self
            .limits
            .execution
            .max_instructions
            .saturating_sub(self.usage.instructions);
        // Conservative power-of-two shift (/32 <= /20): 1-cycle shr instead of 64-bit div.
        let rem_work = self.limits.max_work.saturating_sub(self.usage.work) >> 5;
        rem_instr.min(rem_work)
    }

    #[inline(always)]
    pub(crate) fn checkpoint_window(&self) -> Result<(), CheckedRuntimeErrorKind> {
        if self.limits.execution.cancellation.is_cancelled() {
            return Err(CheckedRuntimeErrorKind::Cancelled);
        }
        if let Some(end) = self.limits.execution.deadline {
            let remaining = self.deadline_countdown.get();
            if remaining == 0 {
                if Instant::now() >= end {
                    return Err(CheckedRuntimeErrorKind::DeadlineExceeded);
                }
                self.deadline_countdown.set(DEADLINE_CHECK_STRIDE);
            } else {
                self.deadline_countdown.set(remaining - 1);
            }
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn before_instruction_hot(&mut self) -> Result<(), CheckedRuntimeErrorKind> {
        let rem = self.cancel_countdown.get();
        if rem == 0 {
            self.checkpoint_kind()?;
            self.cancel_countdown.set(CANCEL_CHECK_STRIDE - 1);
        } else {
            self.cancel_countdown.set(rem - 1);
        }
        if self.usage.instructions < self.limits.execution.max_instructions
            && self.usage.work < self.limits.max_work
        {
            self.usage.instructions += 1;
            self.usage.work += 1;
            return Ok(());
        }
        self.before_instruction_limit_slow()
    }

    #[cold]
    #[inline(never)]
    fn checkpoint_kind(&self) -> Result<(), CheckedRuntimeErrorKind> {
        if self.limits.execution.cancellation.is_cancelled() {
            return Err(CheckedRuntimeErrorKind::Cancelled);
        }
        if let Some(end) = self.limits.execution.deadline {
            let remaining = self.deadline_countdown.get();
            if remaining == 0 {
                if Instant::now() >= end {
                    return Err(CheckedRuntimeErrorKind::DeadlineExceeded);
                }
                self.deadline_countdown.set(DEADLINE_CHECK_STRIDE);
            } else {
                self.deadline_countdown.set(remaining - 1);
            }
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn before_instruction_limit_slow(&self) -> Result<(), CheckedRuntimeErrorKind> {
        if self.usage.instructions >= self.limits.execution.max_instructions {
            return Err(CheckedRuntimeErrorKind::LimitExceeded {
                kind: CheckedExecutionLimitKind::Instructions,
            });
        }
        if self.usage.work.checked_add(1).is_none() {
            return Err(CheckedRuntimeErrorKind::ArithmeticOverflow);
        }
        Err(CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::Work,
        })
    }

    #[inline(always)]
    pub(crate) fn before_instruction(&mut self, span: Span) -> Result<(), CheckedFailure> {
        self.checkpoint(Some(span))?;
        if self.usage.instructions >= self.limits.execution.max_instructions {
            return Err(Self::limit(
                CheckedExecutionLimitKind::Instructions,
                Some(span),
            ));
        }
        let total = self
            .usage
            .work
            .checked_add(1)
            .ok_or_else(|| Self::overflow(Some(span)))?;
        if total > self.limits.max_work {
            return Err(Self::limit(CheckedExecutionLimitKind::Work, Some(span)));
        }
        self.usage.work = total;
        self.usage.instructions += 1;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn can_charge_work(&self, amount: u64) -> bool {
        self.usage
            .work
            .checked_add(amount)
            .is_some_and(|total| total <= self.limits.max_work)
    }

    #[inline(always)]
    pub(crate) fn add_work_prechecked(&mut self, amount: u64) {
        self.usage.work += amount;
    }

    #[inline(always)]
    pub(crate) fn charge_work(
        &mut self,
        amount: u64,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        self.checkpoint(span)?;
        self.charge_work_fast(amount, span)
    }

    /// Charges work inside an instruction that has already passed `before_instruction`'s
    /// cancellation/deadline checkpoint, avoiding 4-6 redundant atomic loads per opcode.
    #[inline(always)]
    pub(crate) fn charge_work_fast(
        &mut self,
        amount: u64,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        let total = self
            .usage
            .work
            .checked_add(amount)
            .ok_or_else(|| Self::overflow(span))?;
        if total > self.limits.max_work {
            return Err(Self::limit(CheckedExecutionLimitKind::Work, span));
        }
        self.usage.work = total;
        Ok(())
    }

    /// Charge a requested allocation before reserving it. Logical capacity is
    /// cumulative, even after the allocation is released. Hidden allocator
    /// capacity and allocator failure are outside this cooperative policy.
    pub(crate) fn workspace<T>(
        &mut self,
        capacity: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        self.checkpoint(span)?;
        let bytes = capacity
            .checked_mul(size_of::<T>())
            .ok_or_else(|| Self::overflow(span))?;
        if bytes > isize::MAX as usize {
            return Err(Self::overflow(span));
        }
        let bytes = u64::try_from(bytes).map_err(|_| Self::overflow(span))?;
        let total = self
            .usage
            .workspace_bytes
            .checked_add(bytes)
            .ok_or_else(|| Self::overflow(span))?;
        if total > self.limits.max_workspace_bytes {
            return Err(Self::limit(CheckedExecutionLimitKind::WorkspaceBytes, span));
        }
        self.charge_work(1, span)?;
        self.usage.workspace_bytes = total;
        Ok(())
    }

    fn requested_capacity(
        current: usize,
        required: usize,
        span: Option<Span>,
    ) -> Result<usize, CheckedFailure> {
        // Saturating geometric growth would conceal an arithmetic overflow.
        let doubled = current.checked_mul(2).ok_or_else(|| Self::overflow(span))?;
        Ok(required.max(doubled).max(4))
    }

    pub(crate) fn reserve<T>(
        &mut self,
        vec: &mut MeteredVec<T>,
        additional: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        self.checkpoint(span)?;
        let required = vec
            .inner
            .len()
            .checked_add(additional)
            .ok_or_else(|| Self::overflow(span))?;
        if required > vec.accounted_cap {
            let capacity = Self::requested_capacity(vec.accounted_cap, required, span)?;
            self.workspace::<T>(capacity, span)?;
            self.charge_work(
                u64::try_from(vec.inner.len()).map_err(|_| Self::overflow(span))?,
                span,
            )?;
            if capacity > vec.inner.capacity() {
                vec.inner.reserve_exact(capacity - vec.inner.len());
            }
            vec.accounted_cap = capacity;
        }
        Ok(())
    }

    pub(crate) fn check_string_len(
        &self,
        bytes: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        self.checkpoint(span)?;
        if bytes > isize::MAX as usize {
            return Err(Self::overflow(span));
        }
        if bytes > self.limits.execution.max_string_bytes {
            return Err(Self::limit(CheckedExecutionLimitKind::StringBytes, span));
        }
        Ok(())
    }

    pub(crate) fn record_stdout(&mut self, bytes: usize) {
        self.usage.stdout_bytes = bytes;
    }

    pub(crate) fn ensure_frame(
        &self,
        depth: usize,
        slots: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        self.checkpoint(span)?;
        if depth > self.limits.max_call_depth {
            return Err(Self::limit(CheckedExecutionLimitKind::CallDepth, span));
        }
        if slots > self.limits.max_frame_slots {
            return Err(Self::limit(CheckedExecutionLimitKind::FrameSlots, span));
        }
        Ok(())
    }

    pub(crate) fn record_frame(&mut self, depth: usize, slots: usize) {
        self.usage.peak_frames = self.usage.peak_frames.max(depth);
        self.usage.peak_frame_slots = self.usage.peak_frame_slots.max(slots);
    }

    pub(crate) fn ensure_operands(
        &self,
        slots: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        self.checkpoint(span)?;
        if slots > self.limits.max_operand_slots {
            return Err(Self::limit(CheckedExecutionLimitKind::OperandSlots, span));
        }
        Ok(())
    }

    pub(crate) fn workspace_fast<T>(
        &mut self,
        capacity: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        let bytes = capacity
            .checked_mul(size_of::<T>())
            .ok_or_else(|| Self::overflow(span))?;
        if bytes > isize::MAX as usize {
            return Err(Self::overflow(span));
        }
        let bytes = u64::try_from(bytes).map_err(|_| Self::overflow(span))?;
        let total = self
            .usage
            .workspace_bytes
            .checked_add(bytes)
            .ok_or_else(|| Self::overflow(span))?;
        if total > self.limits.max_workspace_bytes {
            return Err(Self::limit(CheckedExecutionLimitKind::WorkspaceBytes, span));
        }
        self.charge_work_fast(1, span)?;
        self.usage.workspace_bytes = total;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn reserve_fast<T>(
        &mut self,
        vec: &mut MeteredVec<T>,
        additional: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        let required = vec
            .inner
            .len()
            .checked_add(additional)
            .ok_or_else(|| Self::overflow(span))?;
        if required > vec.accounted_cap {
            self.reserve_grow_fast(vec, required, span)?;
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn reserve_grow_fast<T>(
        &mut self,
        vec: &mut MeteredVec<T>,
        required: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        let capacity = Self::requested_capacity(vec.accounted_cap, required, span)?;
        self.workspace_fast::<T>(capacity, span)?;
        self.charge_work_fast(
            u64::try_from(vec.inner.len()).map_err(|_| Self::overflow(span))?,
            span,
        )?;
        if capacity > vec.inner.capacity() {
            vec.inner.reserve_exact(capacity - vec.inner.len());
        }
        vec.accounted_cap = capacity;
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn reserve_string_fast(
        &mut self,
        text: &mut String,
        additional: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        let required = text
            .len()
            .checked_add(additional)
            .ok_or_else(|| Self::overflow(span))?;
        if required > text.capacity() {
            let capacity = Self::requested_capacity(text.capacity(), required, span)?;
            self.workspace_fast::<u8>(capacity, span)?;
            self.charge_work_fast(
                u64::try_from(text.len()).map_err(|_| Self::overflow(span))?,
                span,
            )?;
            text.reserve_exact(capacity - text.len());
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn check_string_len_fast(
        &self,
        bytes: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        if bytes > isize::MAX as usize {
            return Err(Self::overflow(span));
        }
        if bytes > self.limits.execution.max_string_bytes {
            return Err(Self::limit(CheckedExecutionLimitKind::StringBytes, span));
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn check_stdout_len_fast(
        &self,
        bytes: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        if bytes > isize::MAX as usize {
            return Err(Self::overflow(span));
        }
        if bytes > self.limits.execution.max_stdout_bytes {
            return Err(Self::limit(CheckedExecutionLimitKind::StdoutBytes, span));
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn ensure_frame_fast(
        &self,
        depth: usize,
        slots: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        if depth > self.limits.max_call_depth {
            return Err(Self::limit(CheckedExecutionLimitKind::CallDepth, span));
        }
        if slots > self.limits.max_frame_slots {
            return Err(Self::limit(CheckedExecutionLimitKind::FrameSlots, span));
        }
        Ok(())
    }

    #[inline(always)]
    pub(crate) fn ensure_operands_fast(
        &self,
        slots: usize,
        span: Option<Span>,
    ) -> Result<(), CheckedFailure> {
        if slots > self.limits.max_operand_slots {
            return Err(Self::limit(CheckedExecutionLimitKind::OperandSlots, span));
        }
        Ok(())
    }

    pub(crate) fn record_operands(&mut self, slots: usize) {
        self.usage.peak_operand_slots = self.usage.peak_operand_slots.max(slots);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CancellationToken;

    #[test]
    fn unrepresentable_capacities_fail_before_allocation_or_charging() {
        let limits = CheckedExecutionLimits {
            execution: ExecutionLimits {
                max_instructions: u64::MAX,
                deadline: None,
                cancellation: CancellationToken::default(),
                max_stdout_bytes: usize::MAX,
                max_string_bytes: usize::MAX,
            },
            values: ValueLimits {
                max_string_bytes: usize::MAX,
                max_logical_nodes: usize::MAX,
                max_logical_slots: usize::MAX,
                max_logical_string_bytes: usize::MAX,
                max_depth: usize::MAX,
                max_stored_nodes: u64::MAX,
                max_stored_slots: u64::MAX,
                max_stored_string_bytes: u64::MAX,
                max_reference_copies: u64::MAX,
                max_work: u64::MAX,
            },
            max_call_depth: usize::MAX,
            max_operand_slots: usize::MAX,
            max_frame_slots: usize::MAX,
            max_workspace_bytes: u64::MAX,
            max_work: u64::MAX,
        };
        let mut control = CheckedControl::new(&limits);
        let before = control.usage();
        for capacity in [isize::MAX as usize + 1, usize::MAX] {
            let error = control.workspace::<u8>(capacity, None).unwrap_err();
            assert_eq!(error.kind, CheckedRuntimeErrorKind::ArithmeticOverflow);
            assert_eq!(control.usage(), before);
        }
        let error = control.workspace::<u64>(usize::MAX, None).unwrap_err();
        assert_eq!(error.kind, CheckedRuntimeErrorKind::ArithmeticOverflow);
        assert_eq!(control.usage(), before);
        assert!(CheckedControl::requested_capacity(usize::MAX, 1, None).is_err());
    }
}
