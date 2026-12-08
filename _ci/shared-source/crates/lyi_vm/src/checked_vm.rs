//! Independent execution of an immutable, statically verified Typed program.
//!
//! Every invocation owns one value budget and one execution budget. No legacy
//! instruction clone, unmetered argument clone, process I/O or raw-program
//! execution path is used. Errors expose counters, never partial output.

use std::fmt;

use lyi_bytecode::{
    BytecodeProfile, BytecodeProgram, FunctionId, FunctionSignature, Instruction, Type,
    VerifiedProgram,
};
use lyi_diagnostics::Span;
use lyi_hir::schema::{RawDeclKind, Schema, SchemaTypeId};
use lyi_stdlib::{STRING_CHAR_AT_NAME, STRING_FROM_CHAR_NAME, STRING_WITH_CHAR_AT_NAME};

use crate::checked_control::{CheckedControl, CheckedFailure};
use crate::{
    CheckedExecutionLimits, CheckedExecutionUsage, CheckedRuntimeError, CheckedRuntimeErrorKind,
    CheckedValue, CheckedValueKind, ListPolicy, ListUsage, RuntimeError, ValueContext, ValueError,
    ValueLimitKind, ValueUsage,
};

/// Successful output. Formatting this result only reports sizes and metadata;
/// callers access the actual buffered output through `stdout` explicitly.
pub struct CheckedExecution {
    pub stdout: String,
    pub return_value: Option<CheckedValue>,
    pub instructions_executed: u64,
    pub value_usage: ValueUsage,
    pub execution_usage: CheckedExecutionUsage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebugAction {
    Continue,
    Cancel,
}
pub struct DebugFrame<'a> {
    pub function: FunctionId,
    pub pc: usize,
    pub parameters: &'a [CheckedValue],
    pub locals: &'a [Option<CheckedValue>],
}
pub struct DebugState<'a> {
    pub frames: &'a [DebugFrame<'a>],
    pub span: Span,
    pub schema: Option<&'a Schema>,
    pub limits: &'a CheckedExecutionLimits,
}
pub trait ExecutionObserver {
    fn before_instruction(&mut self, state: &DebugState<'_>) -> DebugAction;
}

pub fn run_checked_function_with_observer(
    verified: &VerifiedProgram,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
    list_policy: Option<&ListPolicy>,
    observer: &mut dyn ExecutionObserver,
) -> Result<CheckedExecution, CheckedRuntimeError> {
    run_entry(
        verified,
        function,
        arguments,
        limits,
        list_policy,
        None,
        None,
        Some(observer),
    )
    .0
}

impl fmt::Debug for CheckedExecution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CheckedExecution")
            .field("stdout_bytes", &self.stdout.len())
            .field("return_value", &self.return_value)
            .field("instructions_executed", &self.instructions_executed)
            .field("value_usage", &self.value_usage)
            .field("execution_usage", &self.execution_usage)
            .finish()
    }
}

/// Executes the verified entry function, whose signature has no parameters.
pub fn run_checked(
    program: &VerifiedProgram,
    limits: &CheckedExecutionLimits,
) -> Result<CheckedExecution, CheckedRuntimeError> {
    run_checked_function(program, program.program().entry, &[], limits)
}

/// Calls a verified function by compact identity. All host arguments and all
/// initial resource requests are checked before the first value copy or frame.
pub fn run_checked_function(
    verified: &VerifiedProgram,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
) -> Result<CheckedExecution, CheckedRuntimeError> {
    run_entry(
        verified, function, arguments, limits, None, None, None, None,
    )
    .0
}

#[derive(Debug)]
pub struct CheckedListExecution {
    pub execution: CheckedExecution,
    pub list_usage: ListUsage,
}

#[derive(Debug)]
pub struct CheckedListRuntimeError {
    pub error: CheckedRuntimeError,
    pub list_usage: ListUsage,
}

pub fn run_checked_with_lists(
    verified: &VerifiedProgram,
    limits: &CheckedExecutionLimits,
    policy: &ListPolicy,
) -> Result<CheckedListExecution, CheckedListRuntimeError> {
    run_checked_function_with_lists(verified, verified.program().entry, &[], limits, policy)
}

pub fn run_checked_function_with_lists(
    verified: &VerifiedProgram,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
    policy: &ListPolicy,
) -> Result<CheckedListExecution, CheckedListRuntimeError> {
    let (result, list_usage, _) = run_entry(
        verified,
        function,
        arguments,
        limits,
        Some(policy),
        None,
        None,
        None,
    );
    result
        .map(|execution| CheckedListExecution {
            execution,
            list_usage,
        })
        .map_err(|error| CheckedListRuntimeError { error, list_usage })
}

pub(crate) trait SystemGateway {
    fn call(
        &mut self,
        operation: lyi_hir::SystemOperation,
        arguments: &[CheckedValue],
        values: &mut ValueContext,
    ) -> Result<CheckedValue, crate::application::AppFailure>;
}

pub(crate) struct ApplicationExecution {
    pub execution: CheckedExecution,
    pub values: Option<ValueContext>,
}

pub(crate) fn run_application_checked(
    verified: &VerifiedProgram,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
    values: ValueContext,
    gateway: &mut dyn SystemGateway,
) -> (Result<ApplicationExecution, CheckedRuntimeError>, ListUsage) {
    let (result, usage, values) = run_entry(
        verified,
        verified.program().entry,
        arguments,
        limits,
        None,
        Some(values),
        Some(gateway),
        None,
    );
    (
        result.map(|execution| ApplicationExecution {
            execution,
            values: Some(values),
        }),
        usage,
    )
}

fn run_entry(
    verified: &VerifiedProgram,
    function: FunctionId,
    arguments: &[CheckedValue],
    limits: &CheckedExecutionLimits,
    policy: Option<&ListPolicy>,
    initial: Option<ValueContext>,
    gateway: Option<&mut dyn SystemGateway>,
    observer: Option<&mut dyn ExecutionObserver>,
) -> (
    Result<CheckedExecution, CheckedRuntimeError>,
    ListUsage,
    ValueContext,
) {
    let program = verified.program();
    let mut control = CheckedControl::new(limits);
    // This allocation-free placeholder has no usage. A bound context replaces
    // it exactly once, before any value operation; calls never reset it.
    let has_initial = initial.is_some();
    let mut values = initial.unwrap_or_else(|| ValueContext::scalar_only(limits.values));
    let result = (|| {
        if program.profile() == BytecodeProfile::Application && gateway.is_none() {
            return Err(invalid(None));
        }
        control.charge_work(1, None)?;
        let target = program.function(function).ok_or_else(|| {
            CheckedFailure::new(CheckedRuntimeErrorKind::InvalidFunction { function }, None)
        })?;
        let signature = signature(program, function, Some(target.span))?;
        if target.arity != signature.parameter_types.len()
            || target.local_count != signature.local_types.len()
        {
            return Err(invalid(Some(target.span)));
        }
        if arguments.len() != signature.parameter_types.len() {
            return Err(CheckedFailure::new(
                CheckedRuntimeErrorKind::HostArity {
                    expected: signature.parameter_types.len(),
                    actual: arguments.len(),
                },
                Some(target.span),
            ));
        }
        // An immutable schema handle is metadata, not a CheckedValue copy.
        control.charge_work(1, Some(target.span))?;
        if !has_initial {
            if let Some(schema) = program.schema() {
                values = match policy {
                    Some(policy) => ValueContext::new_with_lists(
                        schema.clone(),
                        limits.values,
                        *policy,
                        &limits.execution,
                    )
                    .map_err(|error| CheckedFailure::value(error, None))?,
                    None => ValueContext::new(schema.clone(), limits.values),
                };
            }
        }
        values.bind_execution(&limits.execution);
        values
            .bind_program(verified.identity())
            .map_err(|error| CheckedFailure::value(error, None))?;
        let mut engine = Engine {
            verified,
            program,
            limits,
            control: &mut control,
            values: &mut values,
            operands: Vec::new(),
            frames: Vec::new(),
            param_storage: Vec::new(),
            local_storage: Vec::new(),
            frame_slots: 0,
            stdout: String::new(),
            char_cursor: None,
            system: gateway,
            observer,
        };
        engine.start(function, arguments)?;
        engine.execute()
    })();
    let execution_usage = control.usage();
    let value_usage = values.usage();
    let list_usage = values.list_usage();
    let result = match result {
        Ok((stdout, return_value)) => Ok(CheckedExecution {
            stdout,
            return_value,
            instructions_executed: execution_usage.instructions,
            value_usage,
            execution_usage,
        }),
        Err(failure) => Err(CheckedRuntimeError {
            kind: failure.kind,
            span: failure.span,
            execution_usage,
            value_usage,
        }),
    };
    (result, list_usage, values)
}

fn invalid(span: Option<Span>) -> CheckedFailure {
    CheckedFailure::new(CheckedRuntimeErrorKind::InvalidVerifiedState, span)
}

fn overflow(span: Option<Span>) -> CheckedFailure {
    CheckedFailure::new(CheckedRuntimeErrorKind::ArithmeticOverflow, span)
}

fn to_u64(value: usize, span: Option<Span>) -> Result<u64, CheckedFailure> {
    u64::try_from(value).map_err(|_| overflow(span))
}

fn sum(left: usize, right: usize, span: Option<Span>) -> Result<usize, CheckedFailure> {
    left.checked_add(right).ok_or_else(|| overflow(span))
}

fn signature(
    program: &BytecodeProgram,
    function: FunctionId,
    span: Option<Span>,
) -> Result<&FunctionSignature, CheckedFailure> {
    program
        .signatures()
        .and_then(|signatures| signatures.get(function.index()))
        .ok_or_else(|| invalid(span))
}

struct Frame {
    function: FunctionId,
    pc: usize,
    stack_base: usize,
    param_base: usize,
    param_len: usize,
    local_base: usize,
    local_len: usize,
}

// A single immutable buffer stays alive while its scan position is cached. The
// address is only compared, never dereferenced, and cannot be reused while the
// owner is retained. This adds fixed storage and performs no value copies.
struct StringCharCursor {
    _owner: CheckedValue,
    buffer_address: usize,
    byte_len: usize,
    next_scalar: usize,
    next_byte: usize,
}

struct Engine<'p, 'c, 'l, 's, 'o> {
    verified: &'p VerifiedProgram,
    program: &'p BytecodeProgram,
    limits: &'l CheckedExecutionLimits,
    control: &'c mut CheckedControl<'l>,
    values: &'c mut ValueContext,
    operands: Vec<CheckedValue>,
    frames: Vec<Frame>,
    param_storage: Vec<CheckedValue>,
    local_storage: Vec<Option<CheckedValue>>,
    frame_slots: usize,
    stdout: String,
    char_cursor: Option<StringCharCursor>,
    system: Option<&'s mut dyn SystemGateway>,
    observer: Option<&'o mut dyn ExecutionObserver>,
}

impl Engine<'_, '_, '_, '_, '_> {
    fn start(
        &mut self,
        function: FunctionId,
        arguments: &[CheckedValue],
    ) -> Result<(), CheckedFailure> {
        let program = self.program;
        let target = program.function(function).ok_or_else(|| invalid(None))?;
        let span = Some(target.span);
        let signature = signature(program, function, span)?;
        for (index, (argument, expected)) in
            arguments.iter().zip(&signature.parameter_types).enumerate()
        {
            self.control.charge_work(1, span)?;
            self.values
                .validate_type(argument, expected)
                .map_err(|error| {
                    CheckedFailure::new(CheckedRuntimeErrorKind::HostType { index, error }, span)
                })?;
            self.control
                .check_string_len(argument.metrics().largest_string_bytes, span)?;
        }
        // The established successful copy fee is four. Validation above never
        // changes storage/reference counters, even for a late invalid argument.
        let usage = self.values.usage();
        let count = to_u64(arguments.len(), span)?;
        let references = usage
            .reference_copies
            .checked_add(count)
            .ok_or_else(|| overflow(span))?;
        if references > self.limits.values.max_reference_copies {
            return Err(CheckedFailure::value(
                ValueError::LimitExceeded {
                    kind: ValueLimitKind::ReferenceCopies,
                },
                span,
            ));
        }
        let copy_work = count.checked_mul(4).ok_or_else(|| overflow(span))?;
        let value_work = usage
            .work
            .checked_add(copy_work)
            .ok_or_else(|| overflow(span))?;
        if value_work > self.limits.values.max_work {
            return Err(CheckedFailure::value(
                ValueError::LimitExceeded {
                    kind: ValueLimitKind::Work,
                },
                span,
            ));
        }
        let slots = sum(arguments.len(), target.local_count, span)?;
        self.control.ensure_frame(1, slots, span)?;
        self.control.ensure_operands(0, span)?;
        let param_base = self.param_storage.len();
        let local_base = self.local_storage.len();
        self.control.reserve(&mut self.frames, 1, span)?;
        self.control
            .reserve(&mut self.param_storage, arguments.len(), span)?;
        self.control
            .reserve(&mut self.local_storage, target.local_count, span)?;
        self.control
            .charge_work(to_u64(sum(slots, 1, span)?, span)?, span)?;
        // No fallible VM accounting remains between the first copy and frame
        // commit. Immutable inputs and prechecked exact copy totals make every
        // value copy here fit the same context policy.
        for argument in arguments {
            self.param_storage.push(
                self.values
                    .copy(argument)
                    .map_err(|error| CheckedFailure::value(error, span))?,
            );
        }
        self.local_storage
            .resize(local_base + target.local_count, None);
        self.frames.push(Frame {
            function,
            pc: 0,
            stack_base: 0,
            param_base,
            param_len: arguments.len(),
            local_base,
            local_len: target.local_count,
        });
        self.frame_slots = slots;
        self.control.record_frame(1, slots);
        Ok(())
    }

    #[inline]
    fn prepare_push(&mut self, span: Span) -> Result<(), CheckedFailure> {
        let total = self
            .operands
            .len()
            .checked_add(1)
            .ok_or_else(|| overflow(Some(span)))?;
        if total > self.limits.max_operand_slots {
            return self.control.ensure_operands(total, Some(span));
        }
        if self.operands.len() == self.operands.capacity() {
            self.control.reserve(&mut self.operands, 1, Some(span))?;
        }
        self.control.charge_work_fast(1, Some(span))
    }

    #[inline]
    fn push_ready(&mut self, value: CheckedValue) {
        self.operands.push(value);
        self.control.record_operands(self.operands.len());
    }

    #[inline]
    fn push(&mut self, value: CheckedValue, span: Span) -> Result<(), CheckedFailure> {
        self.prepare_push(span)?;
        self.push_ready(value);
        Ok(())
    }

    #[inline]
    fn produce(
        &mut self,
        span: Span,
        construct: impl FnOnce(&mut ValueContext) -> Result<CheckedValue, ValueError>,
    ) -> Result<(), CheckedFailure> {
        self.prepare_push(span)?;
        let value =
            construct(self.values).map_err(|error| CheckedFailure::value(error, Some(span)))?;
        self.push_ready(value);
        Ok(())
    }

    #[inline]
    fn pop(&mut self, span: Span) -> Result<CheckedValue, CheckedFailure> {
        self.control.charge_work_fast(1, Some(span))?;
        let base = self
            .frames
            .last()
            .ok_or_else(|| invalid(Some(span)))?
            .stack_base;
        if self.operands.len() <= base {
            return Err(invalid(Some(span)));
        }
        self.operands.pop().ok_or_else(|| invalid(Some(span)))
    }

    fn float(&mut self, span: Span) -> Result<lyi_hir::FiniteFloat, CheckedFailure> {
        let value = self.pop(span)?;
        self.values
            .as_float(&value)
            .map_err(|error| CheckedFailure::value(error, Some(span)))
    }
    fn float_arithmetic(
        &mut self,
        span: Span,
        calculate: impl FnOnce(
            lyi_hir::FiniteFloat,
            lyi_hir::FiniteFloat,
        ) -> Result<lyi_hir::FiniteFloat, lyi_hir::FloatError>,
    ) -> Result<(), CheckedFailure> {
        let right = self.float(span)?;
        let left = self.float(span)?;
        self.control.charge_work(1, Some(span))?;
        let value = calculate(left, right).map_err(|error| {
            CheckedFailure::runtime(RuntimeError::FloatingPoint { error, span })
        })?;
        self.produce(span, |values| values.float(value))
    }
    fn float_compare(
        &mut self,
        span: Span,
        compare: impl FnOnce(lyi_hir::FiniteFloat, lyi_hir::FiniteFloat) -> bool,
    ) -> Result<(), CheckedFailure> {
        let right = self.float(span)?;
        let left = self.float(span)?;
        self.control.charge_work(1, Some(span))?;
        self.produce(span, |values| values.boolean(compare(left, right)))
    }
    fn float_text(
        &mut self,
        value: lyi_hir::FiniteFloat,
        span: Span,
    ) -> Result<String, CheckedFailure> {
        self.control.workspace::<u8>(384, Some(span))?;
        self.control.charge_work(384, Some(span))?;
        Ok(lyi_stdlib::float_to_string(value))
    }

    #[inline]
    fn integer(&mut self, span: Span) -> Result<i64, CheckedFailure> {
        let value = self.pop(span)?;
        self.values
            .as_int(&value)
            .map_err(|error| CheckedFailure::value(error, Some(span)))
    }

    #[inline]
    fn integers(&mut self, span: Span) -> Result<(i64, i64), CheckedFailure> {
        let right = self.integer(span)?;
        let left = self.integer(span)?;
        Ok((left, right))
    }

    #[inline]
    fn string<'v>(
        &mut self,
        value: &'v CheckedValue,
        span: Span,
    ) -> Result<&'v str, CheckedFailure> {
        self.values
            .as_string(value)
            .map_err(|error| CheckedFailure::value(error, Some(span)))
    }

    #[inline]
    fn boolean(&mut self, span: Span) -> Result<bool, CheckedFailure> {
        let value = self.pop(span)?;
        self.values
            .as_bool(&value)
            .map_err(|error| CheckedFailure::value(error, Some(span)))
    }

    fn text_work(&mut self, bytes: usize, span: Span) -> Result<(), CheckedFailure> {
        self.control
            .charge_work(to_u64(bytes, Some(span))?, Some(span))
    }

    fn string_limit(&mut self, bytes: usize, span: Span) -> Result<(), CheckedFailure> {
        self.control.check_string_len(bytes, Some(span))?;
        if bytes > self.limits.values.max_string_bytes {
            return Err(CheckedFailure::value(
                ValueError::LimitExceeded {
                    kind: ValueLimitKind::StringBytes,
                },
                Some(span),
            ));
        }
        Ok(())
    }

    fn temporary(&mut self, bytes: usize, span: Span) -> Result<String, CheckedFailure> {
        self.string_limit(bytes, span)?;
        self.text_work(bytes, span)?;
        self.control.workspace::<u8>(bytes, Some(span))?;
        Ok(String::with_capacity(bytes))
    }

    fn new_string(&mut self, text: &str, span: Span) -> Result<(), CheckedFailure> {
        self.string_limit(text.len(), span)?;
        self.text_work(text.len(), span)?;
        self.produce(span, |values| values.string(text))
    }

    fn result_error(
        &mut self,
        message: &str,
        origin: Span,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        self.string_limit(message.len(), span)?;
        self.text_work(message.len(), span)?;
        self.produce(span, |values| values.result_err_int(message, origin))
    }

    fn call(&mut self, target: FunctionId, argc: usize, span: Span) -> Result<(), CheckedFailure> {
        self.control.charge_work(1, Some(span))?;
        let program = self.program;
        let target_function = program
            .function(target)
            .ok_or_else(|| invalid(Some(span)))?;
        let signature = signature(program, target, Some(span))?;
        if argc != target_function.arity || argc != signature.parameter_types.len() {
            return Err(invalid(Some(span)));
        }
        let caller_base = self
            .frames
            .last()
            .ok_or_else(|| invalid(Some(span)))?
            .stack_base;
        let start = self
            .operands
            .len()
            .checked_sub(argc)
            .filter(|start| *start >= caller_base)
            .ok_or_else(|| invalid(Some(span)))?;
        for (argument, expected) in self.operands[start..]
            .iter()
            .zip(&signature.parameter_types)
        {
            self.control.charge_work(1, Some(span))?;
            self.values
                .validate_type(argument, expected)
                .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        }
        let depth = sum(self.frames.len(), 1, Some(span))?;
        let own_slots = sum(argc, target_function.local_count, Some(span))?;
        let slots = sum(self.frame_slots, own_slots, Some(span))?;
        self.control.ensure_frame(depth, slots, Some(span))?;
        let param_base = self.param_storage.len();
        let local_base = self.local_storage.len();
        self.control.reserve(&mut self.frames, 1, Some(span))?;
        self.control
            .reserve(&mut self.param_storage, argc, Some(span))?;
        self.control.reserve(
            &mut self.local_storage,
            target_function.local_count,
            Some(span),
        )?;
        let moves = sum(sum(own_slots, argc, Some(span))?, 1, Some(span))?;
        self.control
            .charge_work(to_u64(moves, Some(span))?, Some(span))?;
        // Moving an already checked handle is not an unmetered Arc clone.
        self.param_storage.extend(self.operands.drain(start..));
        self.local_storage
            .resize(local_base + target_function.local_count, None);
        self.frames.push(Frame {
            function: target,
            pc: 0,
            stack_base: start,
            param_base,
            param_len: argc,
            local_base,
            local_len: target_function.local_count,
        });
        self.frame_slots = slots;
        self.control.record_frame(depth, slots);
        Ok(())
    }

    fn call_indirect(
        &mut self,
        ty: &SchemaTypeId,
        argc: usize,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        let base = self
            .frames
            .last()
            .ok_or_else(|| invalid(Some(span)))?
            .stack_base;
        let start = self
            .operands
            .len()
            .checked_sub(argc)
            .and_then(|index| index.checked_sub(1))
            .filter(|index| *index >= base)
            .ok_or_else(|| invalid(Some(span)))?;
        self.values
            .validate_type(&self.operands[start], &Type::Function(ty.clone()))
            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        let (target, captures, _) = self
            .values
            .function_parts(&self.operands[start], self.verified.identity())
            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        let function = self
            .program
            .function(target)
            .ok_or_else(|| invalid(Some(span)))?;
        let signature = signature(self.program, target, Some(span))?;
        let count = sum(captures.len(), argc, Some(span))?;
        if count != function.arity || count != signature.parameter_types.len() {
            return Err(invalid(Some(span)));
        }
        for (index, (argument, expected)) in captures
            .iter()
            .chain(&self.operands[start + 1..])
            .zip(&signature.parameter_types)
            .enumerate()
        {
            if index % 64 == 0 {
                self.control.checkpoint(Some(span))?;
            }
            self.control.charge_work(1, Some(span))?;
            self.values
                .validate_type(argument, expected)
                .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        }
        let depth = sum(self.frames.len(), 1, Some(span))?;
        let own_slots = sum(count, function.local_count, Some(span))?;
        let slots = sum(self.frame_slots, own_slots, Some(span))?;
        self.control.ensure_frame(depth, slots, Some(span))?;
        let param_base = self.param_storage.len();
        let local_base = self.local_storage.len();
        self.control.reserve(&mut self.frames, 1, Some(span))?;
        self.control
            .reserve(&mut self.param_storage, count, Some(span))?;
        self.control
            .reserve(&mut self.local_storage, function.local_count, Some(span))?;
        self.control.charge_work(
            to_u64(
                sum(sum(own_slots, argc, Some(span))?, 2, Some(span))?,
                Some(span),
            )?,
            Some(span),
        )?;
        for (index, capture) in captures.iter().enumerate() {
            if index % 64 == 0 {
                if let Err(err) = self.control.checkpoint(Some(span)) {
                    self.param_storage.truncate(param_base);
                    return Err(err);
                }
            }
            match self.values.copy(capture) {
                Ok(copied) => self.param_storage.push(copied),
                Err(error) => {
                    self.param_storage.truncate(param_base);
                    return Err(CheckedFailure::value(error, Some(span)));
                }
            }
        }
        self.param_storage.extend(self.operands.drain(start + 1..));
        self.operands.pop().ok_or_else(|| invalid(Some(span)))?;
        self.local_storage
            .resize(local_base + function.local_count, None);
        self.frames.push(Frame {
            function: target,
            pc: 0,
            stack_base: start,
            param_base,
            param_len: count,
            local_base,
            local_len: function.local_count,
        });
        self.frame_slots = slots;
        self.control.record_frame(depth, slots);
        Ok(())
    }

    fn make_closure(
        &mut self,
        ty: &SchemaTypeId,
        target: FunctionId,
        count: usize,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        let base = self
            .frames
            .last()
            .ok_or_else(|| invalid(Some(span)))?
            .stack_base;
        let start = self
            .operands
            .len()
            .checked_sub(count)
            .filter(|start| *start >= base)
            .ok_or_else(|| invalid(Some(span)))?;
        self.control
            .ensure_operands(sum(start, 1, Some(span))?, Some(span))?;
        if count == 0 {
            self.control.reserve(&mut self.operands, 1, Some(span))?;
        }
        self.control
            .charge_work(to_u64(sum(count, 1, Some(span))?, Some(span))?, Some(span))?;
        self.control.checkpoint(Some(span))?;
        let value = self
            .values
            .closure(self.verified, ty, target, &self.operands[start..], span)
            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        self.operands.truncate(start);
        self.push_ready(value);
        Ok(())
    }

    /// Returns Some only when the invocation's final frame has completed.
    fn finish(
        &mut self,
        value: Option<CheckedValue>,
        span: Span,
    ) -> Result<Option<Option<CheckedValue>>, CheckedFailure> {
        let frame = self.frames.last().ok_or_else(|| invalid(Some(span)))?;
        let expected = &signature(self.program, frame.function, Some(span))?.return_type;
        match &value {
            Some(value) => self
                .values
                .validate_type(value, expected)
                .map_err(|error| CheckedFailure::value(error, Some(span)))?,
            None if !matches!(expected, Type::Unit) => return Err(invalid(Some(span))),
            None => {}
        }
        let base = frame.stack_base;
        let param_base = frame.param_base;
        let local_base = frame.local_base;
        let own_slots = sum(frame.param_len, frame.local_len, Some(span))?;
        let discarded = self
            .operands
            .len()
            .checked_sub(base)
            .ok_or_else(|| invalid(Some(span)))?;
        let slots = self
            .frame_slots
            .checked_sub(own_slots)
            .ok_or_else(|| invalid(Some(span)))?;
        let final_frame = self.frames.len() == 1;
        let moves = sum(sum(own_slots, discarded, Some(span))?, 1, Some(span))?;
        self.control
            .charge_work(to_u64(moves, Some(span))?, Some(span))?;
        if value.is_some() && !final_frame {
            let total = sum(base, 1, Some(span))?;
            self.control.ensure_operands(total, Some(span))?;
            if total > self.operands.len() {
                let additional = total - self.operands.len();
                self.control
                    .reserve(&mut self.operands, additional, Some(span))?;
            }
            self.control.charge_work(1, Some(span))?;
        }
        self.operands.truncate(base);
        self.param_storage.truncate(param_base);
        self.local_storage.truncate(local_base);
        self.frames.pop().ok_or_else(|| invalid(Some(span)))?;
        self.frame_slots = slots;
        if final_frame {
            return Ok(Some(value));
        }
        if let Some(value) = value {
            self.push_ready(value);
        }
        Ok(None)
    }

    fn output(&mut self, text: &str, newline: bool, span: Span) -> Result<(), CheckedFailure> {
        let added = sum(text.len(), usize::from(newline), Some(span))?;
        let total = sum(self.stdout.len(), added, Some(span))?;
        self.control.check_stdout_len(total, Some(span))?;
        self.text_work(added, span)?;
        self.control
            .reserve_string(&mut self.stdout, added, Some(span))?;
        self.stdout.push_str(text);
        if newline {
            self.stdout.push('\n');
        }
        self.control.record_stdout(total);
        Ok(())
    }

    fn print(&mut self, newline: bool, span: Span) -> Result<(), CheckedFailure> {
        let value = self.pop(span)?;
        match value.kind() {
            CheckedValueKind::String => {
                let text = self.string(&value, span)?;
                self.output(text, newline, span)
            }
            CheckedValueKind::Bool => {
                let boolean = self
                    .values
                    .as_bool(&value)
                    .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                self.output(if boolean { "true" } else { "false" }, newline, span)
            }
            CheckedValueKind::Float => {
                let number = self
                    .values
                    .as_float(&value)
                    .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                let text = self.float_text(number, span)?;
                self.output(&text, newline, span)
            }
            CheckedValueKind::Int => {
                let integer = self
                    .values
                    .as_int(&value)
                    .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                self.control.charge_work(40, Some(span))?;
                let mut buffer = [0u8; 20];
                let text = decimal(integer, &mut buffer).ok_or_else(|| invalid(Some(span)))?;
                self.output(text, newline, span)
            }
            CheckedValueKind::Function
            | CheckedValueKind::Struct
            | CheckedValueKind::Enum
            | CheckedValueKind::OptionInt
            | CheckedValueKind::ResultInt
            | CheckedValueKind::List => Err(invalid(Some(span))),
        }
    }

    #[inline]
    fn arithmetic(
        &mut self,
        operation: &'static str,
        span: Span,
        calculate: impl FnOnce(i64, i64) -> Option<i64>,
    ) -> Result<(), CheckedFailure> {
        let (left, right) = self.integers(span)?;
        self.control.charge_work_fast(1, Some(span))?;
        let value = calculate(left, right).ok_or_else(|| {
            CheckedFailure::runtime(RuntimeError::IntegerArithmetic {
                operation,
                reason: if operation == "/" && right == 0 {
                    "division by zero"
                } else {
                    "overflow"
                },
                span,
            })
        })?;
        self.produce(span, |values| values.integer(value))
    }

    #[inline]
    fn shift(
        &mut self,
        operation: &'static str,
        span: Span,
        calculate: impl FnOnce(i64, u32) -> i64,
    ) -> Result<(), CheckedFailure> {
        let (left, right) = self.integers(span)?;
        self.control.charge_work_fast(1, Some(span))?;
        if !(0..64).contains(&right) {
            return Err(CheckedFailure::runtime(RuntimeError::IntegerArithmetic {
                operation,
                reason: "shift count out of range (0..64)",
                span,
            }));
        }
        let value = calculate(left, right as u32);
        self.produce(span, |values| values.integer(value))
    }

    #[inline]
    fn compare(
        &mut self,
        span: Span,
        compare: impl FnOnce(i64, i64) -> bool,
    ) -> Result<(), CheckedFailure> {
        let (left, right) = self.integers(span)?;
        self.control.charge_work_fast(1, Some(span))?;
        let value = compare(left, right);
        self.produce(span, |values| values.boolean(value))
    }

    fn index_error(
        &self,
        function: &'static str,
        index: i64,
        text: &str,
        span: Span,
    ) -> Result<CheckedFailure, CheckedFailure> {
        // Callers have prepaid a full length rescan, including negative-index
        // and invalid-character paths that never call char_at itself.
        let length =
            i64::try_from(lyi_stdlib::string_length(text)).map_err(|_| overflow(Some(span)))?;
        Ok(CheckedFailure::runtime(
            RuntimeError::StringIndexOutOfBounds {
                function,
                index,
                length,
                span,
            },
        ))
    }

    fn char_scan_work(&mut self, bytes: usize, span: Span) -> Result<(), CheckedFailure> {
        let bound = sum(sum(bytes, bytes, Some(span))?, 1, Some(span))?;
        self.text_work(bound, span)
    }

    fn char_at(&mut self, span: Span) -> Result<(), CheckedFailure> {
        let index = self.integer(span)?;
        let value = self.pop(span)?;
        let text = self.string(&value, span)?;
        let position = usize::try_from(index).ok();
        let buffer_address = text.as_ptr() as usize;
        let byte_len = text.len();
        let (mut next_scalar, mut next_byte) = self
            .char_cursor
            .as_ref()
            .filter(|cursor| {
                cursor.buffer_address == buffer_address
                    && cursor.byte_len == byte_len
                    && position.map_or(true, |position| position >= cursor.next_scalar)
            })
            .map_or((0, 0), |cursor| (cursor.next_scalar, cursor.next_byte));
        // O(1) sequential ASCII fast path (exact 4-work cost, zero UTF-8 iterator overhead).
        if position == Some(next_scalar) && next_byte < byte_len {
            let byte = text.as_bytes()[next_byte];
            if byte < 0x80 {
                self.control.charge_work_fast(4, Some(span))?;
                self.char_cursor = Some(StringCharCursor {
                    _owner: value,
                    buffer_address,
                    byte_len,
                    next_scalar: next_scalar + 1,
                    next_byte: next_byte + 1,
                });
                return self.produce(span, |values| values.integer(i64::from(byte)));
            }
        }
        while next_byte < byte_len {
            // Four units cover the maximum UTF-8 scalar width. Charging before
            // decoding also checks cancellation and the invocation's deadline.
            self.control.charge_work(4, Some(span))?;
            let character = text
                .get(next_byte..)
                .and_then(|remaining| remaining.chars().next())
                .ok_or_else(|| invalid(Some(span)))?;
            let current = next_scalar;
            // Both positions are bounded by the immutable buffer's byte length.
            next_scalar += 1;
            next_byte += character.len_utf8();
            if position == Some(current) {
                self.char_cursor = Some(StringCharCursor {
                    _owner: value,
                    buffer_address,
                    byte_len,
                    next_scalar,
                    next_byte,
                });
                return self.produce(span, |values| {
                    values.integer(i64::from(u32::from(character)))
                });
            }
        }
        // Invalid indices finish the same metered scan to obtain the scalar
        // length. No separate, unmetered error-reporting rescan is required.
        let length = i64::try_from(next_scalar).map_err(|_| overflow(Some(span)))?;
        Err(CheckedFailure::runtime(
            RuntimeError::StringIndexOutOfBounds {
                function: STRING_CHAR_AT_NAME,
                index,
                length,
                span,
            },
        ))
    }

    fn char_from(&mut self, span: Span) -> Result<(), CheckedFailure> {
        let code = self.integer(span)?;
        self.control.charge_work(4, Some(span))?;
        let character = u32::try_from(code)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| {
                CheckedFailure::runtime(RuntimeError::InvalidCharCode {
                    function: STRING_FROM_CHAR_NAME,
                    found: code,
                    span,
                })
            })?;
        let mut buffer = [0u8; 4];
        self.new_string(character.encode_utf8(&mut buffer), span)
    }

    fn char_replace(&mut self, span: Span) -> Result<(), CheckedFailure> {
        let code = self.integer(span)?;
        let index = self.integer(span)?;
        let value = self.pop(span)?;
        let text = self.string(&value, span)?;
        self.char_scan_work(text.len(), span)?;
        let Ok(position) = usize::try_from(index) else {
            return Err(self.index_error(STRING_WITH_CHAR_AT_NAME, index, text, span)?);
        };
        let converted = u32::try_from(code).map_err(|_| {
            CheckedFailure::runtime(RuntimeError::InvalidCharCode {
                function: STRING_WITH_CHAR_AT_NAME,
                found: code,
                span,
            })
        })?;
        // Preserve the legacy distinction: a u32 that is not a Unicode scalar
        // maps to the old index error; an Int outside u32 maps to char-code error.
        let Some(character) = char::from_u32(converted) else {
            return Err(self.index_error(STRING_WITH_CHAR_AT_NAME, index, text, span)?);
        };
        let Some((offset, old)) = text.char_indices().nth(position) else {
            return Err(self.index_error(STRING_WITH_CHAR_AT_NAME, index, text, span)?);
        };
        let end = sum(offset, old.len_utf8(), Some(span))?;
        let bytes = text
            .len()
            .checked_sub(old.len_utf8())
            .and_then(|length| length.checked_add(character.len_utf8()))
            .ok_or_else(|| overflow(Some(span)))?;
        let mut updated = self.temporary(bytes, span)?;
        updated.push_str(text.get(..offset).ok_or_else(|| invalid(Some(span)))?);
        updated.push(character);
        updated.push_str(text.get(end..).ok_or_else(|| invalid(Some(span)))?);
        self.new_string(&updated, span)
    }

    fn aggregate_members(
        &mut self,
        ty: &SchemaTypeId,
        variant: Option<usize>,
        span: Span,
    ) -> Result<usize, CheckedFailure> {
        self.control.charge_work(1, Some(span))?;
        let declaration = self
            .program
            .schema()
            .ok_or_else(|| invalid(Some(span)))?
            .declaration(ty)
            .map_err(|_| invalid(Some(span)))?;
        match (&declaration.kind, variant) {
            (RawDeclKind::Struct(fields), None) => Ok(fields.len()),
            (RawDeclKind::Enum(variants), Some(index)) => variants
                .get(index)
                .map(|item| item.payloads.len())
                .ok_or_else(|| invalid(Some(span))),
            _ => Err(invalid(Some(span))),
        }
    }

    fn construct_aggregate(
        &mut self,
        ty: &SchemaTypeId,
        variant: Option<usize>,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        let count = self.aggregate_members(ty, variant, span)?;
        let start = self
            .operands
            .len()
            .checked_sub(count)
            .ok_or_else(|| invalid(Some(span)))?;
        let base = self
            .frames
            .last()
            .ok_or_else(|| invalid(Some(span)))?
            .stack_base;
        if start < base {
            return Err(invalid(Some(span)));
        }
        let total = sum(start, 1, Some(span))?;
        self.control.ensure_operands(total, Some(span))?;
        if count == 0 {
            self.control.reserve(&mut self.operands, 1, Some(span))?;
        }
        self.control
            .charge_work(to_u64(sum(count, 1, Some(span))?, Some(span))?, Some(span))?;
        // The value context charges member validation and owned reference copies.
        // VM capacity and all slot moves are prepaid before that construction.
        let members = &self.operands[start..];
        let value = match variant {
            Some(index) => self.values.enumeration(ty, index, members),
            None => self.values.structure(ty, members),
        }
        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        self.operands.truncate(start);
        self.push_ready(value);
        Ok(())
    }

    fn nominal(
        &mut self,
        value: &CheckedValue,
        ty: &SchemaTypeId,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        self.control.charge_work(1, Some(span))?;
        if value.nominal_type() != Some(ty) {
            return Err(invalid(Some(span)));
        }
        Ok(())
    }

    fn decompose(
        &mut self,
        ty: &SchemaTypeId,
        variant: usize,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        let count = self.aggregate_members(ty, Some(variant), span)?;
        let value = self.pop(span)?;
        self.nominal(&value, ty, span)?;
        let actual = self
            .values
            .variant(&value)
            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        self.control.charge_work(1, Some(span))?;
        if actual != variant {
            return Err(invalid(Some(span)));
        }
        let total = sum(self.operands.len(), count, Some(span))?;
        self.control.ensure_operands(total, Some(span))?;
        self.control
            .reserve(&mut self.operands, count, Some(span))?;
        self.control
            .charge_work(to_u64(count, Some(span))?, Some(span))?;
        // Validate the full parent first, then precheck the complete immutable
        // payload batch. No child handle is copied before all copies fit.
        let count = to_u64(count, Some(span))?;
        let usage = self.values.usage();
        let references = usage
            .reference_copies
            .checked_add(count)
            .ok_or_else(|| overflow(Some(span)))?;
        if references > self.limits.values.max_reference_copies {
            return Err(CheckedFailure::value(
                ValueError::LimitExceeded {
                    kind: ValueLimitKind::ReferenceCopies,
                },
                Some(span),
            ));
        }
        let work = count
            .checked_mul(6)
            .and_then(|n| usage.work.checked_add(n))
            .ok_or_else(|| overflow(Some(span)))?;
        if work > self.limits.values.max_work {
            return Err(CheckedFailure::value(
                ValueError::LimitExceeded {
                    kind: ValueLimitKind::Work,
                },
                Some(span),
            ));
        }
        for index in 0..count as usize {
            let child = self
                .values
                .payload(&value, index)
                .map_err(|error| CheckedFailure::value(error, Some(span)))?;
            self.push_ready(child);
        }
        Ok(())
    }

    fn execute(&mut self) -> Result<(String, Option<CheckedValue>), CheckedFailure> {
        let program = self.program;
        let has_observer = self.observer.is_some();
        loop {
            let frame_index = self
                .frames
                .len()
                .checked_sub(1)
                .ok_or_else(|| invalid(None))?;
            let (function, pc) = {
                let frame = &self.frames[frame_index];
                (frame.function, frame.pc)
            };
            let bytecode = program.function(function).ok_or_else(|| invalid(None))?;
            let instruction = bytecode
                .instructions
                .get(pc)
                .ok_or_else(|| invalid(Some(bytecode.span)))?;
            let span = instruction.span();
            if has_observer {
                self.control.check_before_instruction(span)?;
                if let Some(observer) = self.observer.as_deref_mut() {
                    let frames = self
                        .frames
                        .iter()
                        .map(|frame| DebugFrame {
                            function: frame.function,
                            pc: frame.pc,
                            parameters: &self.param_storage
                                [frame.param_base..frame.param_base + frame.param_len],
                            locals: &self.local_storage
                                [frame.local_base..frame.local_base + frame.local_len],
                        })
                        .collect::<Vec<_>>();
                    let state = DebugState {
                        frames: &frames,
                        span,
                        schema: self.program.schema(),
                        limits: self.limits,
                    };
                    if observer.before_instruction(&state) == DebugAction::Cancel {
                        return Err(CheckedFailure::new(
                            CheckedRuntimeErrorKind::Cancelled,
                            Some(span),
                        ));
                    }
                }
            }
            self.control.before_instruction(span)?;
            self.frames[frame_index].pc = pc.checked_add(1).ok_or_else(|| overflow(Some(span)))?;
            match instruction {
                Instruction::ListFindKey { ty, field, .. } => {
                    let key = self.pop(span)?;
                    let value = self.pop(span)?;
                    if value.list_type() != Some(ty) {
                        return Err(invalid(Some(span)));
                    }
                    let index = self
                        .values
                        .list_find_key(&value, *field, &key)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.produce(span, |values| values.integer(index))?;
                }
                Instruction::MakeClosure {
                    ty,
                    target,
                    capture_count,
                    ..
                } => self.make_closure(ty, *target, *capture_count, span)?,
                Instruction::CallIndirect { ty, argc, .. } => {
                    self.call_indirect(ty, *argc, span)?
                }
                Instruction::ListSet { ty, .. } => {
                    let item = self.pop(span)?;
                    let index = self.integer(span)?;
                    let value = self.pop(span)?;
                    if value.list_type() != Some(ty) {
                        return Err(invalid(Some(span)));
                    }
                    self.prepare_push(span)?;
                    let result = self
                        .values
                        .list_set(&value, index, &item)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(result);
                }
                Instruction::ListRemove { ty, .. } => {
                    let index = self.integer(span)?;
                    let value = self.pop(span)?;
                    if value.list_type() != Some(ty) {
                        return Err(invalid(Some(span)));
                    }
                    self.prepare_push(span)?;
                    let result = self
                        .values
                        .list_remove(&value, index)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(result);
                }
                Instruction::ListNew { ty, .. } => {
                    self.produce(span, |values| values.empty_list(ty))?;
                }
                Instruction::ListLength { ty, .. } => {
                    let value = self.pop(span)?;
                    if value.list_type() != Some(ty) {
                        return Err(invalid(Some(span)));
                    }
                    let length = self
                        .values
                        .list_length(&value)
                        .map_err(|e| CheckedFailure::value(e, Some(span)))?;
                    self.produce(span, |values| values.integer(length))?;
                }
                Instruction::ListGet { ty, .. } => {
                    let index = self.integer(span)?;
                    let value = self.pop(span)?;
                    if value.list_type() != Some(ty) {
                        return Err(invalid(Some(span)));
                    }
                    self.prepare_push(span)?;
                    let item = self
                        .values
                        .list_get(&value, index)
                        .map_err(|e| CheckedFailure::value(e, Some(span)))?;
                    self.push_ready(item);
                }
                Instruction::ListAppend { ty, .. } => {
                    let item = self.pop(span)?;
                    let value = self.pop(span)?;
                    if value.list_type() != Some(ty) {
                        return Err(invalid(Some(span)));
                    }
                    self.prepare_push(span)?;
                    let result = self
                        .values
                        .list_append(&value, &item)
                        .map_err(|e| CheckedFailure::value(e, Some(span)))?;
                    self.push_ready(result);
                }
                Instruction::SystemCall {
                    operation,
                    result_type,
                    ..
                } => {
                    let count = match operation {
                        lyi_hir::SystemOperation::ReadUtf8
                        | lyi_hir::SystemOperation::StringUtf8Length => 1,
                        lyi_hir::SystemOperation::StringSlice => 3,
                        lyi_hir::SystemOperation::NowMillis => 0,
                        lyi_hir::SystemOperation::JsonGet => 2,
                        lyi_hir::SystemOperation::HttpGet => 1,
                        lyi_hir::SystemOperation::DbQuery => 3,
                        _ => 2,
                    };
                    self.control.workspace::<CheckedValue>(count, Some(span))?;
                    self.control.charge_work(count as u64, Some(span))?;
                    let mut arguments = Vec::with_capacity(count);
                    for _ in 0..count {
                        arguments.push(self.pop(span)?);
                    }
                    arguments.reverse();
                    self.prepare_push(span)?;
                    let system = self
                        .system
                        .as_deref_mut()
                        .ok_or_else(|| invalid(Some(span)))?;
                    let result =
                        system
                            .call(*operation, &arguments, self.values)
                            .map_err(|failure| {
                                CheckedFailure::new(
                                    CheckedRuntimeErrorKind::Application(failure),
                                    Some(span),
                                )
                            })?;
                    self.values
                        .validate_type(&result, result_type)
                        .map_err(|e| CheckedFailure::value(e, Some(span)))?;
                    self.push_ready(result);
                }
                Instruction::ConstructStruct { ty, .. } => {
                    self.construct_aggregate(ty, None, span)?;
                }
                Instruction::ConstructEnum { ty, variant, .. } => {
                    self.construct_aggregate(ty, Some(*variant), span)?;
                }
                Instruction::ReadField { ty, index, .. } => {
                    let value = self.pop(span)?;
                    self.nominal(&value, ty, span)?;
                    self.prepare_push(span)?;
                    let child = self
                        .values
                        .field(&value, *index)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(child);
                }
                Instruction::TestVariant { ty, variant, .. } => {
                    let value = self.pop(span)?;
                    self.nominal(&value, ty, span)?;
                    let actual = self
                        .values
                        .variant(&value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.control.charge_work(1, Some(span))?;
                    self.produce(span, |values| values.boolean(actual == *variant))?;
                }
                Instruction::DecomposeVariant { ty, variant, .. } => {
                    self.decompose(ty, *variant, span)?;
                }
                Instruction::ConstFloat { value, .. } => {
                    self.produce(span, |values| values.float(*value))?
                }
                Instruction::FloatNeg { .. } => {
                    let value = self.float(span)?.checked_neg().map_err(|error| {
                        CheckedFailure::runtime(RuntimeError::FloatingPoint { error, span })
                    })?;
                    self.produce(span, |values| values.float(value))?;
                }
                Instruction::IntToFloat { .. } => {
                    let value = lyi_stdlib::int_to_float(self.integer(span)?);
                    self.produce(span, |values| values.float(value))?;
                }
                Instruction::FloatToInt { .. } => {
                    let value = lyi_stdlib::float_to_int(self.float(span)?).map_err(|error| {
                        CheckedFailure::runtime(RuntimeError::FloatingPoint { error, span })
                    })?;
                    self.produce(span, |values| values.integer(value))?;
                }
                Instruction::FloatFromString { .. } => {
                    let value = self.pop(span)?;
                    let text = self.string(&value, span)?;
                    self.text_work(text.len(), span)?;
                    let number = lyi_stdlib::float_from_string(text).map_err(|error| {
                        CheckedFailure::runtime(RuntimeError::FloatingPoint { error, span })
                    })?;
                    self.produce(span, |values| values.float(number))?;
                }
                Instruction::FloatToString { .. } => {
                    let value = self.float(span)?;
                    let text = self.float_text(value, span)?;
                    self.new_string(&text, span)?;
                }
                Instruction::FloatMultiply { .. } => {
                    self.float_arithmetic(span, lyi_hir::FiniteFloat::checked_mul)?
                }
                Instruction::FloatDivide { .. } => {
                    self.float_arithmetic(span, lyi_hir::FiniteFloat::checked_div)?
                }
                Instruction::FloatAdd { .. } => {
                    self.float_arithmetic(span, lyi_hir::FiniteFloat::checked_add)?
                }
                Instruction::FloatSubtract { .. } => {
                    self.float_arithmetic(span, lyi_hir::FiniteFloat::checked_sub)?
                }
                Instruction::FloatLess { .. } => {
                    self.float_compare(span, |left, right| left < right)?
                }
                Instruction::FloatLessOrEqual { .. } => {
                    self.float_compare(span, |left, right| left <= right)?
                }
                Instruction::FloatGreater { .. } => {
                    self.float_compare(span, |left, right| left > right)?
                }
                Instruction::FloatGreaterOrEqual { .. } => {
                    self.float_compare(span, |left, right| left >= right)?
                }
                Instruction::FloatEqual { .. } => {
                    self.float_compare(span, |left, right| left == right)?
                }
                Instruction::FloatNotEqual { .. } => {
                    self.float_compare(span, |left, right| left != right)?
                }
                Instruction::ConstString { value, .. } => self.new_string(value, span)?,
                Instruction::ConstBool { value, .. } => {
                    self.produce(span, |values| values.boolean(*value))?
                }
                Instruction::ConstInt { value, .. } => {
                    self.produce(span, |values| values.integer(*value))?
                }
                Instruction::StringIsEmpty { .. } => {
                    let value = self.pop(span)?;
                    let text = self.string(&value, span)?;
                    self.control.charge_work(1, Some(span))?;
                    let empty = lyi_stdlib::string_is_empty(text);
                    self.produce(span, |values| values.boolean(empty))?;
                }
                Instruction::PathIsAbsolute { .. } => {
                    let value = self.pop(span)?;
                    let text = self.string(&value, span)?;
                    self.control.charge_work(4, Some(span))?;
                    let absolute = lyi_stdlib::path_is_absolute(text);
                    self.produce(span, |values| values.boolean(absolute))?;
                }
                Instruction::StringConcat { .. } => {
                    let right = self.pop(span)?;
                    let left = self.pop(span)?;
                    let right_text = self.string(&right, span)?;
                    let left_text = self.string(&left, span)?;
                    let bytes = sum(left_text.len(), right_text.len(), Some(span))?;
                    let mut joined = self.temporary(bytes, span)?;
                    joined.push_str(left_text);
                    joined.push_str(right_text);
                    self.new_string(&joined, span)?;
                }
                Instruction::StringContains { .. } => {
                    let needle = self.pop(span)?;
                    let haystack = self.pop(span)?;
                    let needle_text = self.string(&needle, span)?;
                    let haystack_text = self.string(&haystack, span)?;
                    let bound = sum(haystack_text.len(), 1, Some(span))?
                        .checked_mul(sum(needle_text.len(), 1, Some(span))?)
                        .ok_or_else(|| overflow(Some(span)))?;
                    self.text_work(bound, span)?;
                    let contains = lyi_stdlib::string_contains(haystack_text, needle_text);
                    self.produce(span, |values| values.boolean(contains))?;
                }
                Instruction::IntNeg { .. } => {
                    let value = self.integer(span)?;
                    self.control.charge_work(1, Some(span))?;
                    let negated = value.checked_neg().ok_or_else(|| {
                        CheckedFailure::runtime(RuntimeError::IntegerArithmetic {
                            operation: "unary -",
                            reason: "overflow",
                            span,
                        })
                    })?;
                    self.produce(span, |values| values.integer(negated))?;
                }
                Instruction::IntMultiply { .. } => self.arithmetic("*", span, i64::checked_mul)?,
                Instruction::IntDivide { .. } => self.arithmetic("/", span, i64::checked_div)?,
                Instruction::IntAdd { .. } => self.arithmetic("+", span, i64::checked_add)?,
                Instruction::IntSubtract { .. } => self.arithmetic("-", span, i64::checked_sub)?,
                Instruction::IntBitAnd { .. } => {
                    let (left, right) = self.integers(span)?;
                    self.control.charge_work(1, Some(span))?;
                    self.produce(span, |values| values.integer(left & right))?;
                }
                Instruction::IntBitOr { .. } => {
                    let (left, right) = self.integers(span)?;
                    self.control.charge_work(1, Some(span))?;
                    self.produce(span, |values| values.integer(left | right))?;
                }
                Instruction::IntBitXor { .. } => {
                    let (left, right) = self.integers(span)?;
                    self.control.charge_work(1, Some(span))?;
                    self.produce(span, |values| values.integer(left ^ right))?;
                }
                Instruction::IntShiftLeft { .. } => {
                    self.shift("<<", span, |left, shift| {
                        ((left as u64) << shift) as i64
                    })?;
                }
                Instruction::IntShiftRight { .. } => {
                    self.shift(">>", span, |left, shift| left >> shift)?;
                }
                Instruction::CryptoSha256 { .. } => {
                    let value = self.pop(span)?;
                    let hex = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        let digest = lyi_stdlib::sha256_bytes_checked(text.as_bytes(), || {
                            control.charge_work(lyi_stdlib::SHA256_BLOCK_WORK, Some(span))
                        })?;
                        lyi_stdlib::digest_to_hex(&digest)
                    };
                    self.new_string(&hex, span)?;
                }
                Instruction::CryptoHmacSha256 { .. } => {
                    let message = self.pop(span)?;
                    let key = self.pop(span)?;
                    let hex = {
                        let key_text = self
                            .values
                            .as_string(&key)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let msg_text = self
                            .values
                            .as_string(&message)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        let digest = lyi_stdlib::hmac_sha256_bytes_checked(
                            key_text.as_bytes(),
                            msg_text.as_bytes(),
                            || control.charge_work(lyi_stdlib::SHA256_BLOCK_WORK, Some(span)),
                        )?;
                        lyi_stdlib::digest_to_hex(&digest)
                    };
                    self.new_string(&hex, span)?;
                }
                Instruction::CryptoConstantTimeEq { .. } => {
                    let right = self.pop(span)?;
                    let left = self.pop(span)?;
                    let equal = {
                        let left_text = self
                            .values
                            .as_string(&left)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let right_text = self
                            .values
                            .as_string(&right)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::constant_time_eq_checked(left_text, right_text, |chunk| {
                            control.charge_work(to_u64(chunk, Some(span))?, Some(span))
                        })?
                    };
                    self.produce(span, |values| values.boolean(equal))?;
                }
                Instruction::StringSliceChars { .. } => {
                    let end = self.integer(span)?;
                    let start = self.integer(span)?;
                    let value = self.pop(span)?;
                    let sliced = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let first = if start <= 0 {
                            0usize
                        } else {
                            usize::try_from(start).unwrap_or(usize::MAX)
                        };
                        let est_out = if end <= 0 {
                            0usize
                        } else {
                            let last = usize::try_from(end).unwrap_or(usize::MAX);
                            last.saturating_sub(first)
                                .saturating_mul(4)
                                .min(text.len())
                        };
                        self.control.workspace::<u8>(est_out, Some(span))?;
                        let control = &mut self.control;
                        lyi_stdlib::string_slice_chars_checked(text, start, end, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&sliced, span)?;
                }
                Instruction::StringIndexOf { .. } => {
                    let from = self.integer(span)?;
                    let needle = self.pop(span)?;
                    let haystack = self.pop(span)?;
                    let index = {
                        let hay_text = self
                            .values
                            .as_string(&haystack)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let needle_text = self
                            .values
                            .as_string(&needle)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::string_index_of_checked(hay_text, needle_text, from, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.produce(span, |values| values.integer(index))?;
                }
                Instruction::CodecBase64UrlEncode { .. } => {
                    let value = self.pop(span)?;
                    let out_len = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let n = text.len();
                        (n / 3)
                            .checked_mul(4)
                            .and_then(|v| {
                                v.checked_add(match n % 3 {
                                    0 => 0,
                                    1 => 2,
                                    _ => 3,
                                })
                            })
                            .ok_or_else(|| overflow(Some(span)))?
                    };
                    self.string_limit(out_len, span)?;
                    self.control.workspace::<u8>(out_len, Some(span))?;
                    let encoded = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::codec_base64url_encode_checked(text, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&encoded, span)?;
                }
                Instruction::CodecBase64UrlDecode { .. } => {
                    let value = self.pop(span)?;
                    let est_out = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        (text.len() / 4)
                            .checked_mul(3)
                            .and_then(|v| v.checked_add(3))
                            .ok_or_else(|| overflow(Some(span)))?
                    };
                    self.control.workspace::<u8>(est_out, Some(span))?;
                    let decoded = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::codec_base64url_decode_checked(text, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&decoded, span)?;
                }
                Instruction::CodecHexToBase64Url { .. } => {
                    let value = self.pop(span)?;
                    let (is_even, out_len) = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let n = text.len();
                        let raw_bytes = n / 2;
                        let b64_len = (raw_bytes / 3)
                            .checked_mul(4)
                            .and_then(|v| {
                                v.checked_add(match raw_bytes % 3 {
                                    0 => 0,
                                    1 => 2,
                                    _ => 3,
                                })
                            })
                            .and_then(|v| v.checked_add(1))
                            .ok_or_else(|| overflow(Some(span)))?;
                        (n % 2 == 0, b64_len)
                    };
                    if is_even {
                        self.string_limit(out_len, span)?;
                        self.control.workspace::<u8>(out_len, Some(span))?;
                    }
                    let encoded = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::codec_hex_to_base64url_checked(text, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&encoded, span)?;
                }
                Instruction::IntLess { .. } => self.compare(span, |left, right| left < right)?,
                Instruction::IntLessOrEqual { .. } => {
                    self.compare(span, |left, right| left <= right)?
                }
                Instruction::IntGreater { .. } => self.compare(span, |left, right| left > right)?,
                Instruction::IntGreaterOrEqual { .. } => {
                    self.compare(span, |left, right| left >= right)?
                }
                Instruction::IntEqual { .. } => self.compare(span, |left, right| left == right)?,
                Instruction::IntNotEqual { .. } => {
                    self.compare(span, |left, right| left != right)?
                }
                Instruction::OptionSomeInt { .. } => {
                    let value = self.integer(span)?;
                    self.produce(span, |values| values.option_int(Some(value)))?;
                }
                Instruction::OptionNoneInt { .. } => {
                    self.produce(span, |values| values.option_int(None))?
                }
                Instruction::OptionUnwrapOrInt { .. } => {
                    let fallback = self.integer(span)?;
                    let container = self.pop(span)?;
                    let value = self
                        .values
                        .as_option_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .unwrap_or(fallback);
                    self.produce(span, |values| values.integer(value))?;
                }
                Instruction::OptionIsSomeInt { .. } => {
                    let container = self.pop(span)?;
                    let value = self
                        .values
                        .as_option_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .is_some();
                    self.produce(span, |values| values.boolean(value))?;
                }
                Instruction::ResultOkInt { .. } => {
                    let value = self.integer(span)?;
                    self.produce(span, |values| values.result_ok_int(value))?;
                }
                Instruction::ResultErrInt { .. } => {
                    let message = self.pop(span)?;
                    let text = self.string(&message, span)?;
                    self.result_error(text, span, span)?;
                }
                Instruction::ResultUnwrapOrInt { .. } => {
                    let fallback = self.integer(span)?;
                    let container = self.pop(span)?;
                    let value = self
                        .values
                        .as_result_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .unwrap_or(fallback);
                    self.produce(span, |values| values.integer(value))?;
                }
                Instruction::ResultIsOkInt { .. } => {
                    let container = self.pop(span)?;
                    let value = self
                        .values
                        .as_result_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .is_ok();
                    self.produce(span, |values| values.boolean(value))?;
                }
                Instruction::ResultErrorOrInt { .. } => {
                    let fallback = self.pop(span)?;
                    self.string(&fallback, span)?;
                    let container = self.pop(span)?;
                    let result = self
                        .values
                        .as_result_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    match result {
                        Ok(_) => self.push(fallback, span)?,
                        Err((message, _)) => self.new_string(message, span)?,
                    }
                }
                Instruction::IntCheckedDivide { .. } => {
                    let (left, right) = self.integers(span)?;
                    self.control.charge_work(1, Some(span))?;
                    if right == 0 {
                        self.result_error("integer division by zero", span, span)?;
                    } else if let Some(value) = left.checked_div(right) {
                        self.produce(span, |values| values.result_ok_int(value))?;
                    } else {
                        self.result_error("integer division overflow", span, span)?;
                    }
                }
                Instruction::TryOptionInt { .. } => {
                    let container = self.pop(span)?;
                    match self
                        .values
                        .as_option_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                    {
                        Some(value) => self.produce(span, |values| values.integer(value))?,
                        None => {
                            if let Some(value) = self.finish(Some(container), span)? {
                                return Ok((std::mem::take(&mut self.stdout), value));
                            }
                        }
                    }
                }
                Instruction::TryResultInt { .. } => {
                    let container = self.pop(span)?;
                    let result = self
                        .values
                        .as_result_int(&container)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    match result {
                        Ok(value) => self.produce(span, |values| values.integer(value))?,
                        Err(_) => {
                            if let Some(value) = self.finish(Some(container), span)? {
                                return Ok((std::mem::take(&mut self.stdout), value));
                            }
                        }
                    }
                }
                Instruction::StringLength { .. } => {
                    let value = self.pop(span)?;
                    let text = self.string(&value, span)?;
                    self.text_work(text.len(), span)?;
                    let length = i64::try_from(lyi_stdlib::string_length(text))
                        .map_err(|_| overflow(Some(span)))?;
                    self.produce(span, |values| values.integer(length))?;
                }
                Instruction::StringCharAt { .. } => self.char_at(span)?,
                Instruction::StringFromChar { .. } => self.char_from(span)?,
                Instruction::StringWithCharAt { .. } => self.char_replace(span)?,
                Instruction::IntFromString { .. } => {
                    let value = self.pop(span)?;
                    let text = self.string(&value, span)?;
                    self.text_work(text.len(), span)?;
                    match lyi_stdlib::int_from_string(text) {
                        Some(value) => self.produce(span, |values| values.result_ok_int(value))?,
                        None => self.result_error("string is not a valid integer", span, span)?,
                    }
                }
                Instruction::StringEquals { .. } => {
                    let right = self.pop(span)?;
                    let left = self.pop(span)?;
                    let right_text = self.string(&right, span)?;
                    let left_text = self.string(&left, span)?;
                    self.text_work(sum(left_text.len(), right_text.len(), Some(span))?, span)?;
                    let equal = lyi_stdlib::string_equals(left_text, right_text);
                    self.produce(span, |values| values.boolean(equal))?;
                }
                Instruction::IntToString { .. } => {
                    let value = self.integer(span)?;
                    self.control.charge_work(40, Some(span))?;
                    let mut buffer = [0u8; 20];
                    let text = decimal(value, &mut buffer).ok_or_else(|| invalid(Some(span)))?;
                    self.new_string(text, span)?;
                }
                Instruction::InputLine { .. } => {
                    return Err(CheckedFailure::new(
                        CheckedRuntimeErrorKind::InputDisabled,
                        Some(span),
                    ))
                }
                Instruction::LoadParam { index, .. } => {
                    self.control.charge_work_fast(1, Some(span))?;
                    self.prepare_push(span)?;
                    let frame = &self.frames[frame_index];
                    if *index >= frame.param_len {
                        return Err(invalid(Some(span)));
                    }
                    let value = &self.param_storage[frame.param_base + *index];
                    let copy = self
                        .values
                        .copy(value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(copy);
                }
                Instruction::StoreLocal { index, .. } => {
                    let expected = signature(program, function, Some(span))?
                        .local_types
                        .get(*index)
                        .ok_or_else(|| invalid(Some(span)))?;
                    let value = self.pop(span)?;
                    self.values
                        .validate_type(&value, expected)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.control.charge_work_fast(1, Some(span))?;
                    let frame = &self.frames[frame_index];
                    if *index >= frame.local_len {
                        return Err(invalid(Some(span)));
                    }
                    self.local_storage[frame.local_base + *index] = Some(value);
                }
                Instruction::LoadLocal { index, .. } => {
                    self.control.charge_work_fast(1, Some(span))?;
                    self.prepare_push(span)?;
                    let frame = &self.frames[frame_index];
                    if *index >= frame.local_len {
                        return Err(invalid(Some(span)));
                    }
                    let value = self.local_storage[frame.local_base + *index]
                        .as_ref()
                        .ok_or_else(|| invalid(Some(span)))?;
                    let copy = self
                        .values
                        .copy(value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(copy);
                }
                Instruction::JumpIfFalse { target, .. } => {
                    if !self.boolean(span)? {
                        self.control.charge_work_fast(1, Some(span))?;
                        self.frames[frame_index].pc = *target;
                    }
                }
                Instruction::Jump { target, .. } => {
                    self.control.charge_work_fast(1, Some(span))?;
                    self.frames[frame_index].pc = *target;
                }
                Instruction::Call { target, argc, .. } => self.call(*target, *argc, span)?,
                Instruction::Print { .. } => self.print(false, span)?,
                Instruction::Println { .. } => self.print(true, span)?,
                Instruction::Assert { .. } => {
                    if !self.boolean(span)? {
                        return Err(CheckedFailure::runtime(RuntimeError::AssertionFailed {
                            span,
                        }));
                    }
                }
                Instruction::Pop { .. } => {
                    self.pop(span)?;
                }
                Instruction::Return { .. } => {
                    if self.operands.len() != self.frames[frame_index].stack_base {
                        return Err(invalid(Some(span)));
                    }
                    if let Some(value) = self.finish(None, span)? {
                        return Ok((std::mem::take(&mut self.stdout), value));
                    }
                }
                Instruction::ReturnValue { .. } => {
                    let value = self.pop(span)?;
                    if self.operands.len() != self.frames[frame_index].stack_base {
                        return Err(invalid(Some(span)));
                    }
                    if let Some(value) = self.finish(Some(value), span)? {
                        return Ok((std::mem::take(&mut self.stdout), value));
                    }
                }
            }
        }
    }
}

/// Plain signed decimal with no allocation, including i64::MIN. Callers prepay
/// forty units covering at most twenty digit writes and twenty UTF-8 checks.
fn decimal<'a>(value: i64, buffer: &'a mut [u8; 20]) -> Option<&'a str> {
    let mut remaining = value.unsigned_abs();
    let mut index = buffer.len();
    loop {
        index = index.checked_sub(1)?;
        buffer[index] = b'0' + (remaining % 10) as u8;
        remaining /= 10;
        if remaining == 0 {
            break;
        }
    }
    if value < 0 {
        index = index.checked_sub(1)?;
        buffer[index] = b'-';
    }
    std::str::from_utf8(&buffer[index..]).ok()
}
