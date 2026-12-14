//! Independent execution of an immutable, statically verified Typed program.
//!
//! Every invocation owns one value budget and one execution budget. No legacy
//! instruction clone, unmetered argument clone, process I/O or raw-program
//! execution path is used. Errors expose counters, never partial output.

use std::{cell::RefCell, fmt};

use lyi_bytecode::{
    BytecodeProfile, BytecodeProgram, FunctionId, FunctionSignature, Instruction, Type,
    VerifiedProgram,
};
use lyi_diagnostics::Span;
use lyi_hir::schema::{RawDeclKind, Schema, SchemaTypeId};
use lyi_stdlib::{STRING_CHAR_AT_NAME, STRING_FROM_CHAR_NAME, STRING_WITH_CHAR_AT_NAME};

use crate::checked_control::{CheckedControl, CheckedFailure, MeteredVec};
use crate::checked_value::{FAST_TY_COMPLEX, FAST_TY_UNIT};
use crate::compact_code::{
    CompactOp, CompactProgram, OP_CALL, OP_CMP_LT_LOCAL_PARAM_JIF, OP_COLD, OP_CONST_BOOL,
    OP_CONST_INT32, OP_CONST_INT32_OP, OP_CONST_INT64, OP_CONST_STRING, OP_CONSTRUCT_ENUM,
    OP_CONSTRUCT_STRUCT, OP_DECOMPOSE_VARIANT, OP_INC_LOCAL, OP_INT_ADD, OP_INT_BIT_AND,
    OP_INT_BIT_OR, OP_INT_BIT_XOR, OP_INT_DIV, OP_INT_EQ, OP_INT_GE, OP_INT_GT, OP_INT_LE,
    OP_INT_LT, OP_INT_MUL, OP_INT_NE, OP_INT_NEG, OP_INT_SHL, OP_INT_SHR, OP_INT_SUB, OP_JUMP,
    OP_JUMP_IF_FALSE, OP_LIST_APPEND, OP_LIST_GET, OP_LIST_LENGTH, OP_LOAD_LOCAL,
    OP_LOAD_LOCAL_CONST_ADD, OP_LOAD_LOCAL_READ_FIELD, OP_LOAD_PARAM, OP_LOAD_PARAM_READ_FIELD,
    OP_POP, OP_READ_FIELD, OP_RETURN, OP_RETURN_VALUE, OP_STORE_LOCAL, OP_STRING_CHAR_AT,
    OP_STRING_EQUALS, OP_STRING_LENGTH, OP_TEST_VARIANT,
};
use crate::{
    CheckedExecutionLimits, CheckedExecutionUsage, CheckedRuntimeError, CheckedRuntimeErrorKind,
    CheckedValue, CheckedValueKind, ListPolicy, ListUsage, RuntimeError, RuntimeStackFrame,
    ValueContext, ValueError, ValueLimitKind, ValueUsage,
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
    let result: Result<_, (CheckedFailure, Vec<RuntimeStackFrame>)> = (|| {
        if program.profile() == BytecodeProfile::Application && gateway.is_none() {
            return Err((invalid(None), Vec::new()));
        }
        control.charge_work(1, None).map_err(|f| (f, Vec::new()))?;
        let target = program.function(function).ok_or_else(|| {
            (
                CheckedFailure::new(CheckedRuntimeErrorKind::InvalidFunction { function }, None),
                Vec::new(),
            )
        })?;
        let signature = signature(program, function, Some(target.span)).map_err(|f| (f, Vec::new()))?;
        if target.arity != signature.parameter_types.len()
            || target.local_count != signature.local_types.len()
        {
            return Err((invalid(Some(target.span)), Vec::new()));
        }
        if arguments.len() != signature.parameter_types.len() {
            return Err((
                CheckedFailure::new(
                    CheckedRuntimeErrorKind::HostArity {
                        expected: signature.parameter_types.len(),
                        actual: arguments.len(),
                    },
                    Some(target.span),
                ),
                Vec::new(),
            ));
        }
        // An immutable schema handle is metadata, not a CheckedValue copy.
        control
            .charge_work(1, Some(target.span))
            .map_err(|f| (f, Vec::new()))?;
        if !has_initial {
            if let Some(schema) = program.schema() {
                values = match policy {
                    Some(policy) => ValueContext::new_with_lists(
                        schema.clone(),
                        limits.values,
                        *policy,
                        &limits.execution,
                    )
                    .map_err(|error| (CheckedFailure::value(error, None), Vec::new()))?,
                    None => ValueContext::new(schema.clone(), limits.values),
                };
            }
        }
        values.bind_execution(&limits.execution);
        values
            .bind_program(verified.identity())
            .map_err(|error| (CheckedFailure::value(error, None), Vec::new()))?;
        let scratch = take_vm_scratch();
        let mut engine = Engine {
            verified,
            program,
            limits,
            control: &mut control,
            values: &mut values,
            operands: MeteredVec::from_reused(scratch.operands),
            frames: MeteredVec::from_reused(scratch.frames),
            param_storage: MeteredVec::from_reused(scratch.param_storage),
            local_storage: MeteredVec::from_reused(scratch.local_storage),
            frame_slots: 0,
            stdout: String::new(),
            char_cursor: None,
            system: gateway,
            observer,
        };
        engine.start(function, arguments).map_err(|f| (f, Vec::new()))?;
        match engine.execute() {
            Ok(done) => Ok(done),
            Err(failure) => {
                let bt = engine.capture_backtrace(failure.span);
                Err((failure, bt))
            }
        }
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
        Err((failure, backtrace)) => Err(CheckedRuntimeError {
            kind: failure.kind,
            span: failure.span,
            execution_usage,
            value_usage,
            backtrace,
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

const TLS_MAX_OPERANDS_CAP: usize = 2048;
const TLS_MAX_FRAMES_CAP: usize = 64;
const TLS_MAX_PARAMS_CAP: usize = 512;
const TLS_MAX_LOCALS_CAP: usize = 512;

struct TlsVmScratch {
    operands: Vec<CheckedValue>,
    frames: Vec<Frame>,
    param_storage: Vec<CheckedValue>,
    local_storage: Vec<Option<CheckedValue>>,
}

impl TlsVmScratch {
    const fn empty() -> Self {
        Self {
            operands: Vec::new(),
            frames: Vec::new(),
            param_storage: Vec::new(),
            local_storage: Vec::new(),
        }
    }
}

thread_local! {
    static TLS_VM_SCRATCH: RefCell<Option<TlsVmScratch>> = const { RefCell::new(None) };
}

#[inline]
fn take_vm_scratch() -> TlsVmScratch {
    TLS_VM_SCRATCH
        .try_with(|cell| cell.try_borrow_mut().ok().and_then(|mut slot| slot.take()))
        .ok()
        .flatten()
        .unwrap_or_else(TlsVmScratch::empty)
}

#[inline]
fn return_vm_scratch(mut scratch: TlsVmScratch) {
    // Clear values BEFORE borrowing TLS so dropped CheckedValues never contend with this RefCell.
    scratch.operands.clear();
    scratch.frames.clear();
    scratch.param_storage.clear();
    scratch.local_storage.clear();
    if scratch.operands.capacity() > TLS_MAX_OPERANDS_CAP {
        scratch.operands = Vec::new();
    }
    if scratch.frames.capacity() > TLS_MAX_FRAMES_CAP {
        scratch.frames = Vec::new();
    }
    if scratch.param_storage.capacity() > TLS_MAX_PARAMS_CAP {
        scratch.param_storage = Vec::new();
    }
    if scratch.local_storage.capacity() > TLS_MAX_LOCALS_CAP {
        scratch.local_storage = Vec::new();
    }
    let _ = TLS_VM_SCRATCH.try_with(|cell| {
        if let Ok(mut slot) = cell.try_borrow_mut() {
            if slot.is_none() {
                *slot = Some(scratch);
            }
        }
    });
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
    operands: MeteredVec<CheckedValue>,
    frames: MeteredVec<Frame>,
    param_storage: MeteredVec<CheckedValue>,
    local_storage: MeteredVec<Option<CheckedValue>>,
    frame_slots: usize,
    stdout: String,
    char_cursor: Option<StringCharCursor>,
    system: Option<&'s mut dyn SystemGateway>,
    observer: Option<&'o mut dyn ExecutionObserver>,
}

impl Drop for Engine<'_, '_, '_, '_, '_> {
    fn drop(&mut self) {
        let scratch = TlsVmScratch {
            operands: self.operands.take_inner(),
            frames: self.frames.take_inner(),
            param_storage: self.param_storage.take_inner(),
            local_storage: self.local_storage.take_inner(),
        };
        return_vm_scratch(scratch);
    }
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
            return self.control.ensure_operands_fast(total, Some(span));
        }
        if self.operands.len() == self.operands.capacity() {
            self.control.reserve_fast(&mut self.operands, 1, Some(span))?;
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
        self.control.charge_work_fast(1, Some(span))?;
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
        self.control.charge_work_fast(1, Some(span))?;
        self.produce(span, |values| values.boolean(compare(left, right)))
    }
    fn float_text(
        &mut self,
        value: lyi_hir::FiniteFloat,
        span: Span,
    ) -> Result<String, CheckedFailure> {
        self.control.workspace_fast::<u8>(384, Some(span))?;
        self.control.charge_work_fast(384, Some(span))?;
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

    #[inline]
    fn text_work(&mut self, bytes: usize, span: Span) -> Result<(), CheckedFailure> {
        self.control
            .charge_work_fast(to_u64(bytes, Some(span))?, Some(span))
    }

    #[inline]
    fn string_limit(&mut self, bytes: usize, span: Span) -> Result<(), CheckedFailure> {
        self.control.check_string_len_fast(bytes, Some(span))?;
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
        self.control.workspace_fast::<u8>(bytes, Some(span))?;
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
        self.control.charge_work_fast(1, Some(span))?;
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
            self.control.charge_work_fast(1, Some(span))?;
            self.values
                .validate_type(argument, expected)
                .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        }
        let depth = sum(self.frames.len(), 1, Some(span))?;
        let own_slots = sum(argc, target_function.local_count, Some(span))?;
        let slots = sum(self.frame_slots, own_slots, Some(span))?;
        self.control.ensure_frame_fast(depth, slots, Some(span))?;
        let param_base = self.param_storage.len();
        let local_base = self.local_storage.len();
        self.control.reserve_fast(&mut self.frames, 1, Some(span))?;
        self.control
            .reserve_fast(&mut self.param_storage, argc, Some(span))?;
        self.control.reserve_fast(
            &mut self.local_storage,
            target_function.local_count,
            Some(span),
        )?;
        let moves = sum(sum(own_slots, argc, Some(span))?, 1, Some(span))?;
        self.control
            .charge_work_fast(to_u64(moves, Some(span))?, Some(span))?;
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
            .validate_function_type(&self.operands[start], ty)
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
            if index % 64 == 0 && index > 0 {
                self.control.checkpoint(Some(span))?;
            }
            self.control.charge_work_fast(1, Some(span))?;
            self.values
                .validate_type(argument, expected)
                .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        }
        let depth = sum(self.frames.len(), 1, Some(span))?;
        let own_slots = sum(count, function.local_count, Some(span))?;
        let slots = sum(self.frame_slots, own_slots, Some(span))?;
        self.control.ensure_frame_fast(depth, slots, Some(span))?;
        let param_base = self.param_storage.len();
        let local_base = self.local_storage.len();
        self.control.reserve_fast(&mut self.frames, 1, Some(span))?;
        self.control
            .reserve_fast(&mut self.param_storage, count, Some(span))?;
        self.control
            .reserve_fast(&mut self.local_storage, function.local_count, Some(span))?;
        self.control.charge_work_fast(
            to_u64(
                sum(sum(own_slots, argc, Some(span))?, 2, Some(span))?,
                Some(span),
            )?,
            Some(span),
        )?;
        for (index, capture) in captures.iter().enumerate() {
            if index % 64 == 0 && index > 0 {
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
            .charge_work_fast(to_u64(moves, Some(span))?, Some(span))?;
        if value.is_some() && !final_frame {
            let total = sum(base, 1, Some(span))?;
            self.control.ensure_operands_fast(total, Some(span))?;
            if total > self.operands.len() {
                let additional = total - self.operands.len();
                self.control
                    .reserve_fast(&mut self.operands, additional, Some(span))?;
            }
            self.control.charge_work_fast(1, Some(span))?;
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
        self.control.check_stdout_len_fast(total, Some(span))?;
        self.text_work(added, span)?;
        self.control
            .reserve_string_fast(&mut self.stdout, added, Some(span))?;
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
            | CheckedValueKind::List
            | CheckedValueKind::BytesView => Err(invalid(Some(span))),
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
        // O(1) sequential ASCII fast path (exact 4-work cost, zero UTF-8 iterator overhead).
        if let Some(cursor) = self.char_cursor.as_mut().filter(|cursor| {
            cursor.buffer_address == buffer_address
                && cursor.byte_len == byte_len
                && position == Some(cursor.next_scalar)
                && cursor.next_byte < byte_len
        }) {
            let byte = text.as_bytes()[cursor.next_byte];
            if byte < 0x80 {
                self.control.charge_work_fast(4, Some(span))?;
                cursor.next_scalar += 1;
                cursor.next_byte += 1;
                return self.produce(span, |values| values.integer(i64::from(byte)));
            }
        }
        let (mut next_scalar, mut next_byte) = self
            .char_cursor
            .as_ref()
            .filter(|cursor| {
                cursor.buffer_address == buffer_address
                    && cursor.byte_len == byte_len
                    && position.map_or(true, |position| position >= cursor.next_scalar)
            })
            .map_or((0, 0), |cursor| (cursor.next_scalar, cursor.next_byte));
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
        self.control.charge_work_fast(1, Some(span))?;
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
        self.control.ensure_operands_fast(total, Some(span))?;
        if count == 0 {
            self.control.reserve_fast(&mut self.operands, 1, Some(span))?;
        }
        self.control
            .charge_work_fast(to_u64(sum(count, 1, Some(span))?, Some(span))?, Some(span))?;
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
        self.control.charge_work_fast(1, Some(span))?;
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
        self.control.charge_work_fast(1, Some(span))?;
        if actual != variant {
            return Err(invalid(Some(span)));
        }
        let total = sum(self.operands.len(), count, Some(span))?;
        self.control.ensure_operands_fast(total, Some(span))?;
        self.control
            .reserve_fast(&mut self.operands, count, Some(span))?;
        self.control
            .charge_work_fast(to_u64(count, Some(span))?, Some(span))?;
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

    fn construct_aggregate_counted(
        &mut self,
        ty: &SchemaTypeId,
        variant: Option<usize>,
        count: usize,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        self.control.charge_work_fast(1, Some(span))?;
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
        self.control.ensure_operands_fast(total, Some(span))?;
        if count == 0 {
            self.control.reserve_fast(&mut self.operands, 1, Some(span))?;
        }
        self.control
            .charge_work_fast(to_u64(sum(count, 1, Some(span))?, Some(span))?, Some(span))?;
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

    fn decompose_counted(
        &mut self,
        ty: &SchemaTypeId,
        variant: usize,
        count: usize,
        span: Span,
    ) -> Result<(), CheckedFailure> {
        self.control.charge_work_fast(1, Some(span))?;
        let value = self.pop(span)?;
        self.nominal(&value, ty, span)?;
        let actual = self
            .values
            .variant(&value)
            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
        self.control.charge_work_fast(1, Some(span))?;
        if actual != variant {
            return Err(invalid(Some(span)));
        }
        let total = sum(self.operands.len(), count, Some(span))?;
        self.control.ensure_operands_fast(total, Some(span))?;
        self.control
            .reserve_fast(&mut self.operands, count, Some(span))?;
        self.control
            .charge_work_fast(to_u64(count, Some(span))?, Some(span))?;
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

    #[cold]
    #[inline(never)]
    fn span_at(&self, fn_idx: usize, pc: usize) -> Span {
        self.program
            .functions
            .get(fn_idx)
            .and_then(|f| f.instructions.get(pc).map(Instruction::span).or(Some(f.span)))
            .unwrap_or_else(|| Span::empty(lyi_diagnostics::SourceId::new(0), 0))
    }

    #[cold]
    #[inline(never)]
    fn capture_backtrace(&self, innermost_span: Option<Span>) -> Vec<RuntimeStackFrame> {
        const MAX_BACKTRACE_FRAMES: usize = 64;
        let mut out = Vec::with_capacity(self.frames.len().min(MAX_BACKTRACE_FRAMES));
        for (depth_idx, frame) in self.frames.iter().rev().take(MAX_BACKTRACE_FRAMES).enumerate() {
            let func = self.program.function(frame.function);
            let name = func
                .map(|f| f.name.clone())
                .unwrap_or_else(|| format!("fn#{}", frame.function.raw()));
            // Innermost frame uses the exact faulting span; caller frames use
            // the instruction preceding their saved return `pc` (the `Call` site).
            let span = if depth_idx == 0 {
                innermost_span.or_else(|| {
                    func.and_then(|f| {
                        f.instructions
                            .get(frame.pc)
                            .or_else(|| frame.pc.checked_sub(1).and_then(|p| f.instructions.get(p)))
                            .map(Instruction::span)
                            .or(Some(f.span))
                    })
                })
            } else {
                func.and_then(|f| {
                    frame
                        .pc
                        .checked_sub(1)
                        .and_then(|p| f.instructions.get(p))
                        .map(Instruction::span)
                        .or(Some(f.span))
                })
            };
            let call_pc = if depth_idx == 0 {
                frame.pc
            } else {
                frame.pc.saturating_sub(1)
            };
            out.push(RuntimeStackFrame {
                function: frame.function,
                name,
                pc: call_pc,
                span,
            });
        }
        out
    }

    #[cold]
    #[inline(never)]
    fn error_at(&mut self, fn_idx: usize, pc: usize, kind: CheckedRuntimeErrorKind) -> CheckedFailure {
        if let Some(top) = self.frames.last_mut() {
            top.pc = pc;
        }
        CheckedFailure::new(kind, Some(self.span_at(fn_idx, pc)))
    }

    fn execute(&mut self) -> Result<(String, Option<CheckedValue>), CheckedFailure> {
        if self.observer.is_some() {
            return self.execute_observer();
        }
        let compact = crate::compact_code::get_or_compile(self.verified);
        self.execute_compact(&compact)
    }

    /// Compact 8-byte instruction-stream hot loop (VM-1 + VM-2).
    /// Batches up to 32 guaranteed-safe hot instructions in CPU registers before
    /// flushing to `CheckedControl`/`ValueContext`, checks cancellation/deadline
    /// on instruction #1 and every <=32 instructions, and falls back to exact
    /// step-by-step execution whenever within 20 units of any resource ceiling.
    fn execute_compact(
        &mut self,
        compact: &CompactProgram,
    ) -> Result<(String, Option<CheckedValue>), CheckedFailure> {
        let top = self.frames.last().ok_or_else(|| invalid(None))?;
        let mut cur_fn_idx = top.function.index();
        let mut pc = top.pc;
        let mut stack_base = top.stack_base;
        let mut param_base = top.param_base;
        let mut local_base = top.local_base;
        let mut cur_fn = compact
            .functions
            .get(cur_fn_idx)
            .ok_or_else(|| invalid(None))?;
        let mut ops: &[CompactOp] = &cur_fn.ops;

        // Register-resident batch accounting state (VM-1).
        let mut fast_rem: u32 = 0;
        let mut cancel_rem: u32 = 0;
        let mut p_instr: u64 = 0;
        let mut p_vm_work: u64 = 0;
        let mut p_val_work: u64 = 0;
        let mut p_nodes: u64 = 0;
        let mut p_refs: u64 = 0;
        let mut peak_ops: usize = 0;

        macro_rules! flush_batch {
            () => {{
                if peak_ops != 0 {
                    self.control.record_operands(peak_ops);
                    peak_ops = 0;
                }
                if p_instr != 0 {
                    self.control.commit_fast_batch(p_instr, p_vm_work);
                    self.values.commit_fast_batch(p_val_work, p_nodes, p_refs);
                    cancel_rem = cancel_rem.saturating_sub(p_instr as u32);
                    p_instr = 0;
                    p_vm_work = 0;
                    p_val_work = 0;
                    p_nodes = 0;
                    p_refs = 0;
                }
            }};
        }

        macro_rules! begin_slow_op {
            ($instr_pc:expr) => {{
                p_instr += 1;
                p_vm_work += 1;
                flush_batch!();
                fast_rem = 0;
                self.frames.last_mut().unwrap().pc = $instr_pc;
            }};
        }

        macro_rules! reload_frame {
            () => {{
                let top = self.frames.last().ok_or_else(|| invalid(None))?;
                cur_fn_idx = top.function.index();
                pc = top.pc;
                stack_base = top.stack_base;
                param_base = top.param_base;
                local_base = top.local_base;
                cur_fn = compact
                    .functions
                    .get(cur_fn_idx)
                    .ok_or_else(|| invalid(None))?;
                ops = &cur_fn.ops;
            }};
        }

        macro_rules! fast_int_arith {
            ($instr_pc:expr, $op_str:expr, $calc:expr) => {{
                let op_len = self.operands.len();
                if op_len >= stack_base + 2 {
                    if let (Some(l), Some(r)) = (
                        self.operands[op_len - 2].peek_int(),
                        self.operands[op_len - 1].peek_int(),
                    ) {
                        if let Some(res) = ($calc)(l, r) {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += 5;
                            p_val_work += 10;
                            p_nodes += 1;
                            self.operands.pop();
                            self.operands[op_len - 2].set_int_in_place(res);
                            continue;
                        }
                    }
                }
                begin_slow_op!($instr_pc);
                let span = self.span_at(cur_fn_idx, $instr_pc);
                self.arithmetic($op_str, span, $calc)?;
            }};
        }

        macro_rules! fast_int_bit {
            ($instr_pc:expr, $calc:expr) => {{
                let op_len = self.operands.len();
                if op_len >= stack_base + 2 {
                    if let (Some(l), Some(r)) = (
                        self.operands[op_len - 2].peek_int(),
                        self.operands[op_len - 1].peek_int(),
                    ) {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += 5;
                        p_val_work += 10;
                        p_nodes += 1;
                        self.operands.pop();
                        self.operands[op_len - 2].set_int_in_place(($calc)(l, r));
                        continue;
                    }
                }
                begin_slow_op!($instr_pc);
                let span = self.span_at(cur_fn_idx, $instr_pc);
                let (left, right) = self.integers(span)?;
                self.control.charge_work_fast(1, Some(span))?;
                let res = ($calc)(left, right);
                self.produce(span, |values| values.integer(res))?;
            }};
        }

        macro_rules! fast_int_shift {
            ($instr_pc:expr, $op_str:expr, $calc:expr) => {{
                let op_len = self.operands.len();
                if op_len >= stack_base + 2 {
                    if let (Some(l), Some(r)) = (
                        self.operands[op_len - 2].peek_int(),
                        self.operands[op_len - 1].peek_int(),
                    ) {
                        if (0..64).contains(&r) {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += 5;
                            p_val_work += 10;
                            p_nodes += 1;
                            self.operands.pop();
                            self.operands[op_len - 2].set_int_in_place(($calc)(l, r as u32));
                            continue;
                        }
                    }
                }
                begin_slow_op!($instr_pc);
                let span = self.span_at(cur_fn_idx, $instr_pc);
                self.shift($op_str, span, $calc)?;
            }};
        }

        macro_rules! fast_int_cmp {
            ($instr_pc:expr, $cmp:expr) => {{
                let op_len = self.operands.len();
                if op_len >= stack_base + 2 {
                    if let (Some(l), Some(r)) = (
                        self.operands[op_len - 2].peek_int(),
                        self.operands[op_len - 1].peek_int(),
                    ) {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += 5;
                        p_val_work += 10;
                        p_nodes += 1;
                        self.operands.pop();
                        self.operands[op_len - 2] = CheckedValue::from_bool_metered(($cmp)(l, r));
                        continue;
                    }
                }
                begin_slow_op!($instr_pc);
                let span = self.span_at(cur_fn_idx, $instr_pc);
                self.compare(span, $cmp)?;
            }};
        }

        loop {
            let Some(&op) = ops.get(pc) else {
                if peak_ops != 0 {
                    self.control.record_operands(peak_ops);
                }
                if p_instr != 0 {
                    self.control.commit_fast_batch(p_instr, p_vm_work);
                    self.values.commit_fast_batch(p_val_work, p_nodes, p_refs);
                }
                return Err(invalid(Some(cur_fn.span)));
            };
            let instr_pc = pc;
            if fast_rem == 0 {
                flush_batch!();
                if cancel_rem == 0 {
                    if let Err(kind) = self.control.checkpoint_window() {
                        return Err(self.error_at(cur_fn_idx, instr_pc, kind));
                    }
                    cancel_rem = 32;
                }
                let safe = self
                    .control
                    .fast_window_headroom()
                    .min(self.values.fast_window_headroom())
                    .min(cancel_rem as u64) as u32;
                if safe == 0 {
                    // Within 20 units of a resource ceiling: execute one exact step.
                    if let Err(kind) = self.control.before_instruction_hot() {
                        return Err(self.error_at(cur_fn_idx, instr_pc, kind));
                    }
                    cancel_rem = cancel_rem.saturating_sub(1);
                    pc += 1;
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                    continue;
                }
                fast_rem = safe;
            }
            pc += 1;

            match op.op {
                OP_CONST_INT32 => {
                    let val = (op.b as i32) as i64;
                    let op_len = self.operands.len();
                    if op_len < self.operands.capacity() && op_len < self.limits.max_operand_slots {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += 2;
                        p_val_work += 4;
                        p_nodes += 1;
                        self.operands.push(CheckedValue::from_int_metered(val));
                        let nl = op_len + 1;
                        if nl > peak_ops {
                            peak_ops = nl;
                        }
                    } else {
                        begin_slow_op!(instr_pc);
                        let span = self.span_at(cur_fn_idx, instr_pc);
                        self.produce(span, |values| values.integer(val))?;
                    }
                }
                OP_CONST_INT64 => {
                    let val = compact.const_ints[op.b as usize];
                    let op_len = self.operands.len();
                    if op_len < self.operands.capacity() && op_len < self.limits.max_operand_slots {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += 2;
                        p_val_work += 4;
                        p_nodes += 1;
                        self.operands.push(CheckedValue::from_int_metered(val));
                        let nl = op_len + 1;
                        if nl > peak_ops {
                            peak_ops = nl;
                        }
                    } else {
                        begin_slow_op!(instr_pc);
                        let span = self.span_at(cur_fn_idx, instr_pc);
                        self.produce(span, |values| values.integer(val))?;
                    }
                }
                OP_CONST_BOOL => {
                    let val = op.aux != 0;
                    let op_len = self.operands.len();
                    if op_len < self.operands.capacity() && op_len < self.limits.max_operand_slots {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += 2;
                        p_val_work += 4;
                        p_nodes += 1;
                        self.operands.push(CheckedValue::from_bool_metered(val));
                        let nl = op_len + 1;
                        if nl > peak_ops {
                            peak_ops = nl;
                        }
                    } else {
                        begin_slow_op!(instr_pc);
                        let span = self.span_at(cur_fn_idx, instr_pc);
                        self.produce(span, |values| values.boolean(val))?;
                    }
                }
                OP_LOAD_PARAM => {
                    let idx = op.b as usize;
                    let op_len = self.operands.len();
                    if op_len < self.operands.capacity()
                        && op_len < self.limits.max_operand_slots
                        && idx < cur_fn.arity
                    {
                        let slot = &self.param_storage[param_base + idx];
                        if let Some(v) = slot.peek_int() {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += 3;
                            p_val_work += 4;
                            p_refs += 1;
                            self.operands.push(CheckedValue::from_int_metered(v));
                            let nl = op_len + 1;
                            if nl > peak_ops {
                                peak_ops = nl;
                            }
                            continue;
                        }
                        if slot.is_inline_scalar() {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += 3;
                            p_val_work += 4;
                            p_refs += 1;
                            let copied = slot.clone();
                            self.operands.push(copied);
                            let nl = op_len + 1;
                            if nl > peak_ops {
                                peak_ops = nl;
                            }
                            continue;
                        }
                        if let Some(s) = slot.peek_str() {
                            if self.values.string_within_limits(s.len()) {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 3;
                                p_val_work += 4;
                                p_refs += 1;
                                let copied = slot.clone();
                                self.operands.push(copied);
                                let nl = op_len + 1;
                                if nl > peak_ops {
                                    peak_ops = nl;
                                }
                                continue;
                            }
                        }
                        if self.values.can_copy_aggregate_in_window(slot) {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += 3;
                            p_val_work += 4;
                            p_refs += 1;
                            let copied = slot.clone();
                            self.operands.push(copied);
                            let nl = op_len + 1;
                            if nl > peak_ops {
                                peak_ops = nl;
                            }
                            continue;
                        }
                    }
                    begin_slow_op!(instr_pc);
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    self.control.charge_work_fast(1, Some(span))?;
                    self.prepare_push(span)?;
                    if idx >= cur_fn.arity {
                        return Err(invalid(Some(span)));
                    }
                    let copy = self
                        .values
                        .copy(&self.param_storage[param_base + idx])
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(copy);
                }
                OP_LOAD_LOCAL => {
                    let idx = op.b as usize;
                    let op_len = self.operands.len();
                    if op_len < self.operands.capacity()
                        && op_len < self.limits.max_operand_slots
                        && idx < cur_fn.local_count
                    {
                        if let Some(slot) = self.local_storage[local_base + idx].as_ref() {
                            if let Some(v) = slot.peek_int() {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 3;
                                p_val_work += 4;
                                p_refs += 1;
                                self.operands.push(CheckedValue::from_int_metered(v));
                                let nl = op_len + 1;
                                if nl > peak_ops {
                                    peak_ops = nl;
                                }
                                continue;
                            }
                            if slot.is_inline_scalar() {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 3;
                                p_val_work += 4;
                                p_refs += 1;
                                let copied = slot.clone();
                                self.operands.push(copied);
                                let nl = op_len + 1;
                                if nl > peak_ops {
                                    peak_ops = nl;
                                }
                                continue;
                            }
                            if let Some(s) = slot.peek_str() {
                                if self.values.string_within_limits(s.len()) {
                                    fast_rem -= 1;
                                    p_instr += 1;
                                    p_vm_work += 3;
                                    p_val_work += 4;
                                    p_refs += 1;
                                    let copied = slot.clone();
                                    self.operands.push(copied);
                                    let nl = op_len + 1;
                                    if nl > peak_ops {
                                        peak_ops = nl;
                                    }
                                    continue;
                                }
                            }
                            if self.values.can_copy_aggregate_in_window(slot) {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 3;
                                p_val_work += 4;
                                p_refs += 1;
                                let copied = slot.clone();
                                self.operands.push(copied);
                                let nl = op_len + 1;
                                if nl > peak_ops {
                                    peak_ops = nl;
                                }
                                continue;
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    self.control.charge_work_fast(1, Some(span))?;
                    self.prepare_push(span)?;
                    if idx >= cur_fn.local_count {
                        return Err(invalid(Some(span)));
                    }
                    let value = self.local_storage[local_base + idx]
                        .as_ref()
                        .ok_or_else(|| invalid(Some(span)))?;
                    let copy = self
                        .values
                        .copy(value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.push_ready(copy);
                }
                OP_STORE_LOCAL => {
                    let idx = op.b as usize;
                    let fast_ty = op.aux;
                    let op_len = self.operands.len();
                    if fast_ty != FAST_TY_COMPLEX && op_len > stack_base && idx < cur_fn.local_count
                    {
                        let top_val = &self.operands[op_len - 1];
                        if fast_ty == crate::checked_value::FAST_TY_INT {
                            if let Some(v) = top_val.peek_int() {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 3;
                                p_val_work += 3;
                                self.operands.pop();
                                match &mut self.local_storage[local_base + idx] {
                                    Some(existing) => existing.set_int_in_place(v),
                                    slot @ None => *slot = Some(CheckedValue::from_int_metered(v)),
                                }
                                continue;
                            }
                        } else if fast_ty == crate::checked_value::FAST_TY_BOOL {
                            if let Some(b) = top_val.peek_bool() {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 3;
                                p_val_work += 3;
                                self.operands.pop();
                                match &mut self.local_storage[local_base + idx] {
                                    Some(existing) => existing.set_bool_in_place(b),
                                    slot @ None => *slot = Some(CheckedValue::from_bool_metered(b)),
                                }
                                continue;
                            }
                        } else if top_val.matches_inline_fast_type(fast_ty)
                            || (fast_ty == crate::checked_value::FAST_TY_STRING
                                && top_val
                                    .peek_str()
                                    .is_some_and(|s| self.values.string_within_limits(s.len())))
                        {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += 3;
                            p_val_work += 3;
                            let value = self.operands.pop().unwrap();
                            self.local_storage[local_base + idx] = Some(value);
                            continue;
                        }
                    }
                    begin_slow_op!(instr_pc);
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    let expected =
                        signature(self.program, FunctionId::new(cur_fn_idx as u32), Some(span))?
                            .local_types
                            .get(idx)
                            .ok_or_else(|| invalid(Some(span)))?;
                    let value = self.pop(span)?;
                    self.values
                        .validate_type(&value, expected)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                    self.control.charge_work_fast(1, Some(span))?;
                    if idx >= cur_fn.local_count {
                        return Err(invalid(Some(span)));
                    }
                    self.local_storage[local_base + idx] = Some(value);
                }
                OP_POP => {
                    if self.operands.len() > stack_base {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += 2;
                        self.operands.pop();
                    } else {
                        begin_slow_op!(instr_pc);
                        let span = self.span_at(cur_fn_idx, instr_pc);
                        self.pop(span)?;
                    }
                }
                OP_INT_ADD => fast_int_arith!(instr_pc, "+", i64::checked_add),
                OP_INT_SUB => fast_int_arith!(instr_pc, "-", i64::checked_sub),
                OP_INT_MUL => fast_int_arith!(instr_pc, "*", i64::checked_mul),
                OP_INT_DIV => fast_int_arith!(instr_pc, "/", i64::checked_div),
                OP_INT_NEG => {
                    let op_len = self.operands.len();
                    if op_len > stack_base {
                        if let Some(v) = self.operands[op_len - 1].peek_int() {
                            if let Some(neg) = v.checked_neg() {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += 4;
                                p_val_work += 7;
                                p_nodes += 1;
                                self.operands[op_len - 1].set_int_in_place(neg);
                                continue;
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    let value = self.integer(span)?;
                    self.control.charge_work_fast(1, Some(span))?;
                    let negated = value.checked_neg().ok_or_else(|| {
                        CheckedFailure::runtime(RuntimeError::IntegerArithmetic {
                            operation: "unary -",
                            reason: "overflow",
                            span,
                        })
                    })?;
                    self.produce(span, |values| values.integer(negated))?;
                }
                OP_INT_BIT_AND => fast_int_bit!(instr_pc, |l: i64, r: i64| l & r),
                OP_INT_BIT_OR => fast_int_bit!(instr_pc, |l: i64, r: i64| l | r),
                OP_INT_BIT_XOR => fast_int_bit!(instr_pc, |l: i64, r: i64| l ^ r),
                OP_INT_SHL => {
                    fast_int_shift!(instr_pc, "<<", |l: i64, s: u32| ((l as u64) << s) as i64)
                }
                OP_INT_SHR => fast_int_shift!(instr_pc, ">>", |l: i64, s: u32| l >> s),
                OP_INT_LT => fast_int_cmp!(instr_pc, |l: i64, r: i64| l < r),
                OP_INT_LE => fast_int_cmp!(instr_pc, |l: i64, r: i64| l <= r),
                OP_INT_GT => fast_int_cmp!(instr_pc, |l: i64, r: i64| l > r),
                OP_INT_GE => fast_int_cmp!(instr_pc, |l: i64, r: i64| l >= r),
                OP_INT_EQ => fast_int_cmp!(instr_pc, |l: i64, r: i64| l == r),
                OP_INT_NE => fast_int_cmp!(instr_pc, |l: i64, r: i64| l != r),
                OP_JUMP => {
                    fast_rem -= 1;
                    p_instr += 1;
                    p_vm_work += 2;
                    pc = op.b as usize;
                }
                OP_JUMP_IF_FALSE => {
                    let op_len = self.operands.len();
                    if op_len > stack_base {
                        if let Some(cond) = self.operands[op_len - 1].peek_bool() {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += if cond { 2 } else { 3 };
                            p_val_work += 3;
                            self.operands.pop();
                            if !cond {
                                pc = op.b as usize;
                            }
                            continue;
                        }
                    }
                    begin_slow_op!(instr_pc);
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    if !self.boolean(span)? {
                        self.control.charge_work_fast(1, Some(span))?;
                        pc = op.b as usize;
                    }
                }
                OP_CALL => {
                    let target_idx = op.b as usize;
                    let argc = op.a as usize;
                    if let Some(callee) = compact.functions.get(target_idx) {
                        let local_count = callee.local_count;
                        let depth = self.frames.len() + 1;
                        let own_slots = argc + local_count;
                        let next_slots = self.frame_slots + own_slots;
                        let vm_total = (3 * argc + local_count + 3) as u64;
                        let val_total = (3 * argc) as u64;
                        let op_len = self.operands.len();
                        if callee.all_fast_params
                            && argc == callee.arity
                            && vm_total <= 20
                            && val_total <= 12
                            && op_len >= stack_base + argc
                            && depth <= self.limits.max_call_depth
                            && next_slots <= self.limits.max_frame_slots
                            && self.frames.len() < self.frames.capacity()
                            && self.param_storage.len() + argc <= self.param_storage.capacity()
                            && self.local_storage.len() + local_count
                                <= self.local_storage.capacity()
                        {
                            let start = op_len - argc;
                            let mut args_ok = true;
                            for (val, &ft) in self.operands[start..]
                                .iter()
                                .zip(callee.param_fast_types.iter())
                            {
                                let ok = if ft == crate::checked_value::FAST_TY_STRING {
                                    val.peek_str()
                                        .is_some_and(|s| self.values.string_within_limits(s.len()))
                                } else {
                                    val.matches_inline_fast_type(ft)
                                };
                                if !ok {
                                    args_ok = false;
                                    break;
                                }
                            }
                            if args_ok {
                                fast_rem -= 1;
                                p_instr += 1;
                                p_vm_work += vm_total;
                                p_val_work += val_total;
                                self.frames.last_mut().unwrap().pc = pc;
                                let new_param_base = self.param_storage.len();
                                match argc {
                                    0 => {}
                                    1 => {
                                        let a0 = self.operands.pop().unwrap();
                                        self.param_storage.push(a0);
                                    }
                                    2 => {
                                        let a1 = self.operands.pop().unwrap();
                                        let a0 = self.operands.pop().unwrap();
                                        self.param_storage.push(a0);
                                        self.param_storage.push(a1);
                                    }
                                    3 => {
                                        let a2 = self.operands.pop().unwrap();
                                        let a1 = self.operands.pop().unwrap();
                                        let a0 = self.operands.pop().unwrap();
                                        self.param_storage.push(a0);
                                        self.param_storage.push(a1);
                                        self.param_storage.push(a2);
                                    }
                                    _ => {
                                        self.param_storage.extend(self.operands.drain(start..));
                                    }
                                }
                                let new_local_base = self.local_storage.len();
                                if local_count > 0 {
                                    self.local_storage.resize(new_local_base + local_count, None);
                                }
                                self.frames.push(Frame {
                                    function: FunctionId::new(op.b),
                                    pc: 0,
                                    stack_base: start,
                                    param_base: new_param_base,
                                    param_len: argc,
                                    local_base: new_local_base,
                                    local_len: local_count,
                                });
                                self.frame_slots = next_slots;
                                self.control.record_frame(depth, next_slots);
                                cur_fn_idx = target_idx;
                                cur_fn = callee;
                                ops = &cur_fn.ops;
                                pc = 0;
                                stack_base = start;
                                param_base = new_param_base;
                                local_base = new_local_base;
                                continue;
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    self.call(FunctionId::new(op.b), argc, span)?;
                    reload_frame!();
                }
                OP_RETURN => {
                    let own_slots = cur_fn.arity + cur_fn.local_count;
                    if self.frames.len() > 1
                        && cur_fn.return_fast_type == FAST_TY_UNIT
                        && own_slots <= 18
                        && self.operands.len() == stack_base
                    {
                        fast_rem -= 1;
                        p_instr += 1;
                        p_vm_work += (own_slots + 2) as u64;
                        if cur_fn.arity > 0 {
                            self.param_storage.truncate(param_base);
                        }
                        if cur_fn.local_count > 0 {
                            self.local_storage.truncate(local_base);
                        }
                        self.frames.pop();
                        self.frame_slots -= own_slots;
                        reload_frame!();
                        continue;
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    if self.operands.len() != stack_base {
                        return Err(invalid(Some(span)));
                    }
                    if let Some(value) = self.finish(None, span)? {
                        return Ok((std::mem::take(&mut self.stdout), value));
                    }
                    reload_frame!();
                }
                OP_RETURN_VALUE => {
                    let own_slots = cur_fn.arity + cur_fn.local_count;
                    if self.frames.len() > 1
                        && cur_fn.return_fast_type != FAST_TY_COMPLEX
                        && cur_fn.return_fast_type != FAST_TY_UNIT
                        && own_slots <= 16
                        && self.operands.len() == stack_base + 1
                        && stack_base + 1 <= self.limits.max_operand_slots
                    {
                        let ret_ref = &self.operands[stack_base];
                        let ok = if cur_fn.return_fast_type == crate::checked_value::FAST_TY_STRING
                        {
                            ret_ref
                                .peek_str()
                                .is_some_and(|s| self.values.string_within_limits(s.len()))
                        } else {
                            ret_ref.matches_inline_fast_type(cur_fn.return_fast_type)
                        };
                        if ok {
                            fast_rem -= 1;
                            p_instr += 1;
                            p_vm_work += (own_slots + 4) as u64;
                            p_val_work += 3;
                            self.control.record_operands(stack_base + 1);
                            if cur_fn.arity == 1 {
                                self.param_storage.pop();
                            } else if cur_fn.arity > 1 {
                                self.param_storage.truncate(param_base);
                            }
                            if cur_fn.local_count > 0 {
                                self.local_storage.truncate(local_base);
                            }
                            self.frames.pop();
                            self.frame_slots -= own_slots;
                            reload_frame!();
                            continue;
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    let span = self.span_at(cur_fn_idx, instr_pc);
                    let value = self.pop(span)?;
                    if self.operands.len() != stack_base {
                        return Err(invalid(Some(span)));
                    }
                    if let Some(value) = self.finish(Some(value), span)? {
                        return Ok((std::mem::take(&mut self.stdout), value));
                    }
                    reload_frame!();
                }
                OP_INC_LOCAL => {
                    let idx = op.a as usize;
                    let imm = (op.b as i32) as i64;
                    let op_len = self.operands.len();
                    if fast_rem >= 4
                        && op_len + 2 <= self.operands.capacity()
                        && op_len + 2 <= self.limits.max_operand_slots
                        && idx < cur_fn.local_count
                    {
                        if let Some(existing) = self.local_storage[local_base + idx].as_mut() {
                            if let Some(v) = existing.peek_int() {
                                if let Some(res) = v.checked_add(imm) {
                                    existing.set_int_in_place(res);
                                    fast_rem -= 4;
                                    p_instr += 4;
                                    p_vm_work += 13;
                                    p_val_work += 21;
                                    p_nodes += 2;
                                    p_refs += 1;
                                    let nl = op_len + 2;
                                    if nl > peak_ops {
                                        peak_ops = nl;
                                    }
                                    pc += 3;
                                    continue;
                                }
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
                OP_LOAD_LOCAL_CONST_ADD => {
                    let idx = op.a as usize;
                    let imm = (op.b as i32) as i64;
                    let op_len = self.operands.len();
                    if fast_rem >= 3
                        && op_len + 2 <= self.operands.capacity()
                        && op_len + 2 <= self.limits.max_operand_slots
                        && idx < cur_fn.local_count
                    {
                        if let Some(slot) = self.local_storage[local_base + idx].as_ref() {
                            if let Some(v) = slot.peek_int() {
                                if let Some(res) = v.checked_add(imm) {
                                    self.operands.push(CheckedValue::from_int_metered(res));
                                    fast_rem -= 3;
                                    p_instr += 3;
                                    p_vm_work += 10;
                                    p_val_work += 18;
                                    p_nodes += 2;
                                    p_refs += 1;
                                    let nl = op_len + 2;
                                    if nl > peak_ops {
                                        peak_ops = nl;
                                    }
                                    pc += 2;
                                    continue;
                                }
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
                OP_CMP_LT_LOCAL_PARAM_JIF => {
                    let lidx = op.a as usize;
                    let pidx = op.aux as usize;
                    let op_len = self.operands.len();
                    if fast_rem >= 4
                        && op_len + 2 <= self.operands.capacity()
                        && op_len + 2 <= self.limits.max_operand_slots
                        && lidx < cur_fn.local_count
                        && pidx < cur_fn.arity
                    {
                        if let (Some(l), Some(r)) = (
                            self.local_storage[local_base + lidx]
                                .as_ref()
                                .and_then(CheckedValue::peek_int),
                            self.param_storage[param_base + pidx].peek_int(),
                        ) {
                            let cond = l < r;
                            fast_rem -= 4;
                            p_instr += 4;
                            p_vm_work += if cond { 13 } else { 14 };
                            p_val_work += 21;
                            p_nodes += 1;
                            p_refs += 2;
                            let nl = op_len + 2;
                            if nl > peak_ops {
                                peak_ops = nl;
                            }
                            if cond {
                                pc += 3;
                            } else {
                                pc = op.b as usize;
                            }
                            continue;
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
                OP_CONST_INT32_OP => {
                    let imm = (op.b as i32) as i64;
                    let op_len = self.operands.len();
                    if fast_rem >= 2
                        && op_len > stack_base
                        && op_len < self.operands.capacity()
                        && op_len < self.limits.max_operand_slots
                    {
                        if let Some(l) = self.operands[op_len - 1].peek_int() {
                            let res_opt = match op.aux {
                                0 => l.checked_add(imm),
                                1 => l.checked_sub(imm),
                                2 => l.checked_mul(imm),
                                _ => Some(l & imm),
                            };
                            if let Some(res) = res_opt {
                                self.operands[op_len - 1].set_int_in_place(res);
                                fast_rem -= 2;
                                p_instr += 2;
                                p_vm_work += 7;
                                p_val_work += 14;
                                p_nodes += 2;
                                let nl = op_len + 1;
                                if nl > peak_ops {
                                    peak_ops = nl;
                                }
                                pc += 1;
                                continue;
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
                OP_LOAD_LOCAL_READ_FIELD => {
                    let lidx = op.aux as usize;
                    let op_len = self.operands.len();
                    if fast_rem >= 2
                        && op_len < self.operands.capacity()
                        && op_len < self.limits.max_operand_slots
                        && lidx < cur_fn.local_count
                    {
                        if let Some(slot) = self.local_storage[local_base + lidx].as_ref() {
                            let ty = &compact.schema_types[op.b as usize];
                            if let Some(child) =
                                self.values.field_in_window(slot, ty, op.a as usize)
                            {
                                self.operands.push(child);
                                fast_rem -= 2;
                                p_instr += 2;
                                p_vm_work += 7;
                                p_val_work += 10;
                                p_refs += 2;
                                let nl = op_len + 1;
                                if nl > peak_ops {
                                    peak_ops = nl;
                                }
                                pc += 1;
                                continue;
                            }
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
                OP_LOAD_PARAM_READ_FIELD => {
                    let pidx = op.aux as usize;
                    let op_len = self.operands.len();
                    if fast_rem >= 2
                        && op_len < self.operands.capacity()
                        && op_len < self.limits.max_operand_slots
                        && pidx < cur_fn.arity
                    {
                        let slot = &self.param_storage[param_base + pidx];
                        let ty = &compact.schema_types[op.b as usize];
                        if let Some(child) = self.values.field_in_window(slot, ty, op.a as usize) {
                            self.operands.push(child);
                            fast_rem -= 2;
                            p_instr += 2;
                            p_vm_work += 7;
                            p_val_work += 10;
                            p_refs += 2;
                            let nl = op_len + 1;
                            if nl > peak_ops {
                                peak_ops = nl;
                            }
                            pc += 1;
                            continue;
                        }
                    }
                    begin_slow_op!(instr_pc);
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
                OP_CONST_STRING | OP_STRING_EQUALS..=OP_LIST_APPEND => {
                    // Already passed fast_rem >= 1 (instructions + 1 <= max_instructions,
                    // work + 1 <= max_work, within cancel_rem window): commit 1 instr and
                    // run medium op without re-checking cancellation!
                    p_instr += 1;
                    p_vm_work += 1;
                    flush_batch!();
                    fast_rem = 0;
                    self.frames.last_mut().unwrap().pc = pc;
                    self.exec_medium_op(compact, cur_fn_idx, instr_pc, op, stack_base)?;
                }
                OP_COLD | _ => {
                    p_instr += 1;
                    p_vm_work += 1;
                    flush_batch!();
                    fast_rem = 0;
                    self.frames.last_mut().unwrap().pc = pc;
                    if let Some(ret) = self.exec_cold_op(cur_fn_idx, instr_pc)? {
                        return Ok((std::mem::take(&mut self.stdout), ret));
                    }
                    reload_frame!();
                }
            }
        }
    }

    #[inline(never)]
    fn exec_medium_op(
        &mut self,
        compact: &CompactProgram,
        cur_fn_idx: usize,
        instr_pc: usize,
        op: CompactOp,
        stack_base: usize,
    ) -> Result<(), CheckedFailure> {
        match op.op {
            OP_CONST_STRING => {
                let text = &compact.const_strings[op.b as usize];
                let bytes = text.len();
                let op_len = self.operands.len();
                let vm_cost = (bytes as u64).saturating_add(1);
                if op_len < self.operands.capacity()
                    && op_len < self.limits.max_operand_slots
                    && bytes <= self.limits.execution.max_string_bytes
                    && bytes <= self.limits.values.max_string_bytes
                    && self.control.can_charge_work(vm_cost)
                {
                    self.control.add_work_prechecked(vm_cost);
                    let val = self.values.string(text).map_err(|error| {
                        CheckedFailure::value(error, Some(self.span_at(cur_fn_idx, instr_pc)))
                    })?;
                    self.operands.push(val);
                    self.control.record_operands(op_len + 1);
                    return Ok(());
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                self.new_string(text, span)
            }
            OP_STRING_EQUALS => {
                let op_len = self.operands.len();
                if op_len >= stack_base + 2 {
                    if let (Some(l), Some(r)) = (
                        self.operands[op_len - 2].peek_str(),
                        self.operands[op_len - 1].peek_str(),
                    ) {
                        let bytes = l.len().saturating_add(r.len());
                        let vm_cost = (bytes as u64).saturating_add(3);
                        if self.values.string_within_limits(l.len())
                            && self.values.string_within_limits(r.len())
                            && self.control.can_charge_work(vm_cost)
                            && self.values.try_charge_scalar_binop()
                        {
                            let eq = l == r;
                            self.control.add_work_prechecked(vm_cost);
                            self.operands.pop();
                            self.operands[op_len - 2] = CheckedValue::from_bool_metered(eq);
                            return Ok(());
                        }
                    }
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                let right = self.pop(span)?;
                let left = self.pop(span)?;
                let right_text = self.string(&right, span)?;
                let left_text = self.string(&left, span)?;
                self.text_work(sum(left_text.len(), right_text.len(), Some(span))?, span)?;
                let equal = lyi_stdlib::string_equals(left_text, right_text);
                self.produce(span, |values| values.boolean(equal))
            }
            OP_STRING_LENGTH => {
                let op_len = self.operands.len();
                if op_len > stack_base {
                    if let Some(s) = self.operands[op_len - 1].peek_str() {
                        let bytes = s.len();
                        let vm_cost = (bytes as u64).saturating_add(2);
                        if self.values.string_within_limits(bytes)
                            && self.control.can_charge_work(vm_cost)
                            && self.values.try_charge_scalar_unary()
                        {
                            let char_len = if s.is_ascii() {
                                bytes as i64
                            } else {
                                s.chars().count() as i64
                            };
                            self.control.add_work_prechecked(vm_cost);
                            self.operands[op_len - 1] = CheckedValue::from_int_metered(char_len);
                            return Ok(());
                        }
                    }
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                let value = self.pop(span)?;
                let text = self.string(&value, span)?;
                self.text_work(text.len(), span)?;
                let length = i64::try_from(lyi_stdlib::string_length(text))
                    .map_err(|_| overflow(Some(span)))?;
                self.produce(span, |values| values.integer(length))
            }
            OP_STRING_CHAR_AT => {
                let op_len = self.operands.len();
                if op_len >= stack_base + 2 && self.control.can_charge_work(7) {
                    if let (Some(text), Some(index)) = (
                        self.operands[op_len - 2].peek_str(),
                        self.operands[op_len - 1].peek_int(),
                    ) {
                        let byte_len = text.len();
                        let buffer_address = text.as_ptr() as usize;
                        if let Some(pos) = usize::try_from(index).ok() {
                            if let Some(cursor) = self.char_cursor.as_mut().filter(|c| {
                                c.buffer_address == buffer_address
                                    && c.byte_len == byte_len
                                    && pos == c.next_scalar
                                    && c.next_byte < byte_len
                            }) {
                                let byte = text.as_bytes()[cursor.next_byte];
                                if byte < 0x80
                                    && self.values.string_within_limits(byte_len)
                                    && self.values.try_charge_scalar_binop()
                                {
                                    cursor.next_scalar += 1;
                                    cursor.next_byte += 1;
                                    self.control.add_work_prechecked(7);
                                    self.operands.pop();
                                    self.operands[op_len - 2] =
                                        CheckedValue::from_int_metered(i64::from(byte));
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                self.char_at(span)
            }
            OP_CONSTRUCT_STRUCT => {
                let ty = &compact.schema_types[op.b as usize];
                let count = op.a as usize;
                let op_len = self.operands.len();
                let vm_cost = (count as u64).saturating_add(2);
                if count > 0
                    && op_len >= stack_base + count
                    && self.control.can_charge_work(vm_cost)
                {
                    let start = op_len - count;
                    if start + 1 <= self.limits.max_operand_slots {
                        self.control.add_work_prechecked(vm_cost);
                        let value = self
                            .values
                            .structure_from_stack(ty, &mut self.operands, start)
                            .map_err(|error| {
                                CheckedFailure::value(
                                    error,
                                    Some(self.span_at(cur_fn_idx, instr_pc)),
                                )
                            })?;
                        self.push_ready(value);
                        return Ok(());
                    }
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                self.construct_aggregate_counted(ty, None, count, span)
            }
            OP_CONSTRUCT_ENUM => {
                let meta = &compact.enum_meta[op.b as usize];
                let ty = &compact.schema_types[meta.schema_idx as usize];
                let count = meta.payload_count;
                let op_len = self.operands.len();
                let vm_cost = (count as u64).saturating_add(2);
                if count > 0
                    && op_len >= stack_base + count
                    && self.control.can_charge_work(vm_cost)
                {
                    let start = op_len - count;
                    if start + 1 <= self.limits.max_operand_slots {
                        self.control.add_work_prechecked(vm_cost);
                        let value = self
                            .values
                            .enumeration_from_stack(ty, meta.variant, &mut self.operands, start)
                            .map_err(|error| {
                                CheckedFailure::value(
                                    error,
                                    Some(self.span_at(cur_fn_idx, instr_pc)),
                                )
                            })?;
                        self.push_ready(value);
                        return Ok(());
                    }
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                self.construct_aggregate_counted(ty, Some(meta.variant), count, span)
            }
            OP_READ_FIELD => {
                let ty = &compact.schema_types[op.b as usize];
                let op_len = self.operands.len();
                if op_len > stack_base
                    && self.operands[op_len - 1].nominal_type() == Some(ty)
                    && self.control.can_charge_work(3)
                {
                    self.control.add_work_prechecked(3);
                    let child = self
                        .values
                        .field(&self.operands[op_len - 1], op.a as usize)
                        .map_err(|error| {
                            CheckedFailure::value(error, Some(self.span_at(cur_fn_idx, instr_pc)))
                        })?;
                    self.operands[op_len - 1] = child;
                    return Ok(());
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                let value = self.pop(span)?;
                self.nominal(&value, ty, span)?;
                self.prepare_push(span)?;
                let child = self
                    .values
                    .field(&value, op.a as usize)
                    .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                self.push_ready(child);
                Ok(())
            }
            OP_TEST_VARIANT => {
                let ty = &compact.schema_types[op.b as usize];
                let op_len = self.operands.len();
                if op_len > stack_base
                    && self.operands[op_len - 1].nominal_type() == Some(ty)
                    && self.control.can_charge_work(4)
                    && self.values.fast_window_headroom() >= 1
                {
                    self.control.add_work_prechecked(2);
                    let actual = self.values.variant(&self.operands[op_len - 1]).map_err(
                        |error| {
                            CheckedFailure::value(error, Some(self.span_at(cur_fn_idx, instr_pc)))
                        },
                    )?;
                    let _ = self.values.try_charge_scalar_const();
                    self.control.add_work_prechecked(2);
                    self.operands[op_len - 1] =
                        CheckedValue::from_bool_metered(actual == op.a as usize);
                    return Ok(());
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                let value = self.pop(span)?;
                self.nominal(&value, ty, span)?;
                let actual = self
                    .values
                    .variant(&value)
                    .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                self.control.charge_work_fast(1, Some(span))?;
                self.produce(span, |values| values.boolean(actual == op.a as usize))
            }
            OP_DECOMPOSE_VARIANT => {
                let span = self.span_at(cur_fn_idx, instr_pc);
                let meta = &compact.enum_meta[op.b as usize];
                let ty = &compact.schema_types[meta.schema_idx as usize];
                self.decompose_counted(ty, meta.variant, meta.payload_count, span)
            }
            OP_LIST_LENGTH => {
                let ty = &compact.list_types[op.b as usize];
                let op_len = self.operands.len();
                if op_len > stack_base
                    && self.operands[op_len - 1].list_type() == Some(ty)
                    && self.control.can_charge_work(2)
                    && self.values.fast_window_headroom() >= 1
                {
                    self.control.add_work_prechecked(1);
                    let length = self
                        .values
                        .list_length(&self.operands[op_len - 1])
                        .map_err(|e| {
                            CheckedFailure::value(e, Some(self.span_at(cur_fn_idx, instr_pc)))
                        })?;
                    let _ = self.values.try_charge_scalar_const();
                    self.control.add_work_prechecked(1);
                    self.operands[op_len - 1] = CheckedValue::from_int_metered(length);
                    return Ok(());
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
                let value = self.pop(span)?;
                if value.list_type() != Some(ty) {
                    return Err(invalid(Some(span)));
                }
                let length = self
                    .values
                    .list_length(&value)
                    .map_err(|e| CheckedFailure::value(e, Some(span)))?;
                self.produce(span, |values| values.integer(length))
            }
            OP_LIST_GET => {
                let ty = &compact.list_types[op.b as usize];
                let op_len = self.operands.len();
                if op_len >= stack_base + 2
                    && self.operands[op_len - 2].list_type() == Some(ty)
                    && self.control.can_charge_work(3)
                    && self.values.fast_window_headroom() >= 1
                {
                    if let Some(index) = self.operands[op_len - 1].peek_int() {
                        let _ = self.values.try_charge_as_scalar();
                        self.control.add_work_prechecked(3);
                        let item = self
                            .values
                            .list_get(&self.operands[op_len - 2], index)
                            .map_err(|e| {
                                CheckedFailure::value(e, Some(self.span_at(cur_fn_idx, instr_pc)))
                            })?;
                        self.operands.pop();
                        self.operands[op_len - 2] = item;
                        return Ok(());
                    }
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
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
                Ok(())
            }
            OP_LIST_APPEND => {
                let ty = &compact.list_types[op.b as usize];
                let op_len = self.operands.len();
                if op_len >= stack_base + 2
                    && self.operands[op_len - 2].list_type() == Some(ty)
                    && self.control.can_charge_work(3)
                {
                    self.control.add_work_prechecked(3);
                    let result = self
                        .values
                        .list_append(&self.operands[op_len - 2], &self.operands[op_len - 1])
                        .map_err(|e| {
                            CheckedFailure::value(e, Some(self.span_at(cur_fn_idx, instr_pc)))
                        })?;
                    self.operands.pop();
                    self.operands[op_len - 2] = result;
                    return Ok(());
                }
                let span = self.span_at(cur_fn_idx, instr_pc);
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
                Ok(())
            }
            _ => {
                let span = self.span_at(cur_fn_idx, instr_pc);
                Err(invalid(Some(span)))
            }
        }
    }

    #[inline(never)]
    fn exec_cold_op(
        &mut self,
        cur_fn_idx: usize,
        instr_pc: usize,
    ) -> Result<Option<Option<CheckedValue>>, CheckedFailure> {
        let frame_index = self
            .frames
            .len()
            .checked_sub(1)
            .ok_or_else(|| invalid(None))?;
        let function = FunctionId::new(cur_fn_idx as u32);
        let bytecode = self
            .program
            .functions
            .get(cur_fn_idx)
            .ok_or_else(|| invalid(None))?;
        let instruction = bytecode
            .instructions
            .get(instr_pc)
            .ok_or_else(|| invalid(Some(bytecode.span)))?;
        let span = instruction.span();
        self.exec_instruction(frame_index, function, instruction, span)
    }

    #[inline(never)]
    fn execute_observer(&mut self) -> Result<(String, Option<CheckedValue>), CheckedFailure> {
        let program = self.program;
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
            self.control.before_instruction(span)?;
            self.frames[frame_index].pc = pc.checked_add(1).ok_or_else(|| overflow(Some(span)))?;
            if let Some(value) = self.exec_instruction(frame_index, function, instruction, span)? {
                return Ok((std::mem::take(&mut self.stdout), value));
            }
        }
    }

    fn exec_instruction(
        &mut self,
        frame_index: usize,
        function: FunctionId,
        instruction: &Instruction,
        span: Span,
    ) -> Result<Option<Option<CheckedValue>>, CheckedFailure> {
        let program = self.program;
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
                    self.control.charge_work_fast(1, Some(span))?;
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
                    self.control.charge_work_fast(1, Some(span))?;
                    let empty = lyi_stdlib::string_is_empty(text);
                    self.produce(span, |values| values.boolean(empty))?;
                }
                Instruction::PathIsAbsolute { .. } => {
                    let value = self.pop(span)?;
                    let text = self.string(&value, span)?;
                    self.control.charge_work_fast(4, Some(span))?;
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
                    self.control.charge_work_fast(1, Some(span))?;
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
                    self.control.charge_work_fast(1, Some(span))?;
                    self.produce(span, |values| values.integer(left & right))?;
                }
                Instruction::IntBitOr { .. } => {
                    let (left, right) = self.integers(span)?;
                    self.control.charge_work_fast(1, Some(span))?;
                    self.produce(span, |values| values.integer(left | right))?;
                }
                Instruction::IntBitXor { .. } => {
                    let (left, right) = self.integers(span)?;
                    self.control.charge_work_fast(1, Some(span))?;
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
                Instruction::StringToLowerAscii { .. } => {
                    let value = self.pop(span)?;
                    let len = self
                        .values
                        .as_string(&value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .len();
                    self.string_limit(len, span)?;
                    self.control.workspace::<u8>(len, Some(span))?;
                    let lowered = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::string_to_lower_ascii_checked(text, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&lowered, span)?;
                }
                Instruction::StringToUpperAscii { .. } => {
                    let value = self.pop(span)?;
                    let len = self
                        .values
                        .as_string(&value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .len();
                    self.string_limit(len, span)?;
                    self.control.workspace::<u8>(len, Some(span))?;
                    let uppered = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::string_to_upper_ascii_checked(text, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&uppered, span)?;
                }
                Instruction::StringTrimAscii { .. } => {
                    let value = self.pop(span)?;
                    let len = self
                        .values
                        .as_string(&value)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .len();
                    self.string_limit(len, span)?;
                    let trimmed = {
                        let text = self
                            .values
                            .as_string(&value)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::string_trim_ascii_checked(text, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&trimmed, span)?;
                }
                Instruction::PatternExecNative { .. } => {
                    let mode = self.integer(span)?;
                    let text_val = self.pop(span)?;
                    let regex_val = self.pop(span)?;
                    let result = {
                        let regex_s = self
                            .values
                            .as_string(&regex_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let text_s = self
                            .values
                            .as_string(&text_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::pattern_exec_native_checked(regex_s, text_s, mode, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&result, span)?;
                }
                Instruction::JsonQueryNative { .. } => {
                    let max_nodes = self.integer(span)?;
                    let max_depth = self.integer(span)?;
                    let path_val = self.pop(span)?;
                    let src_val = self.pop(span)?;
                    let src_len = self
                        .values
                        .as_string(&src_val)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .len();
                    self.control.workspace::<u8>(src_len, Some(span))?;
                    let result = {
                        let src_s = self
                            .values
                            .as_string(&src_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let path_s = self
                            .values
                            .as_string(&path_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::json_query_native_checked(
                            src_s,
                            path_s,
                            max_depth,
                            max_nodes,
                            |work| control.charge_work(work, Some(span)),
                        )?
                    };
                    self.new_string(&result, span)?;
                }
                Instruction::NetInspectNative { .. } => {
                    let mode = self.integer(span)?;
                    let input_val = self.pop(span)?;
                    let input_len = self
                        .values
                        .as_string(&input_val)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .len();
                    self.control
                        .workspace::<u8>(input_len.saturating_add(32), Some(span))?;
                    let result = {
                        let input_s = self
                            .values
                            .as_string(&input_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        let control = &mut self.control;
                        lyi_stdlib::net_inspect_native_checked(input_s, mode, |work| {
                            control.charge_work(work, Some(span))
                        })?
                    };
                    self.new_string(&result, span)?;
                }
                Instruction::ViewLen { .. } => {
                    let view_val = self.pop(span)?;
                    let len = self
                        .values
                        .as_view_bytes(&view_val)
                        .map_err(|error| CheckedFailure::value(error, Some(span)))?
                        .len();
                    let len_i64 = i64::try_from(len).map_err(|_| overflow(Some(span)))?;
                    self.produce(span, |values| values.integer(len_i64))?;
                }
                Instruction::LoadViewU8 { .. } => {
                    let idx = self.integer(span)?;
                    let view_val = self.pop(span)?;
                    let byte = {
                        let bytes = self
                            .values
                            .as_view_bytes(&view_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        if idx < 0 || (idx as usize) >= bytes.len() {
                            return Err(CheckedFailure::runtime(
                                RuntimeError::ViewIndexOutOfBounds {
                                    index: idx,
                                    length: bytes.len() as i64,
                                    span,
                                },
                            ));
                        }
                        bytes[idx as usize] as i64
                    };
                    self.produce(span, |values| values.integer(byte))?;
                }
                Instruction::LoadRodataU32 { table_id, .. } => {
                    let idx = self.integer(span)?;
                    let table = self
                        .program
                        .rodata_tables()
                        .get(*table_id as usize)
                        .ok_or_else(|| invalid(Some(span)))?;
                    let word = if idx < 0 {
                        None
                    } else {
                        table.read_u32(idx as usize)
                    };
                    let Some(word) = word else {
                        return Err(CheckedFailure::runtime(
                            RuntimeError::RodataIndexOutOfBounds {
                                table_id: *table_id,
                                index: idx,
                                length: table.u32_len() as i64,
                                span,
                            },
                        ));
                    };
                    self.produce(span, |values| values.integer(word as i64))?;
                }
                Instruction::ScanRodataAc { table_id, .. } => {
                    let view_val = self.pop(span)?;
                    let table = self
                        .program
                        .rodata_tables()
                        .get(*table_id as usize)
                        .ok_or_else(|| invalid(Some(span)))?;
                    let hit = {
                        let bytes = self
                            .values
                            .as_view_bytes(&view_val)
                            .map_err(|error| CheckedFailure::value(error, Some(span)))?;
                        scan_rodata_ac_checked(table, bytes, &mut self.control, span)?
                    };
                    self.produce(span, |values| values.boolean(hit))?;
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
                    self.control.charge_work_fast(1, Some(span))?;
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
                                return Ok(Some(value));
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
                                return Ok(Some(value));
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
                    self.control.charge_work_fast(40, Some(span))?;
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
                        return Ok(Some(value));
                    }
                }
                Instruction::ReturnValue { .. } => {
                    let value = self.pop(span)?;
                    if self.operands.len() != self.frames[frame_index].stack_base {
                        return Err(invalid(Some(span)));
                    }
                    if let Some(value) = self.finish(Some(value), span)? {
                        return Ok(Some(value));
                    }
                }
            }
            Ok(None)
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

/// Shared v17 zero-`unsafe`, zero-allocation 4x-unrolled Byte-Class AC DFA scanner
/// over a statically verified `.rodata_tbl` `AcDfaV1` table.
fn scan_rodata_ac_checked(
    table: &lyi_hir::RodataTable,
    haystack: &[u8],
    control: &mut CheckedControl<'_>,
    span: Span,
) -> Result<bool, CheckedFailure> {
    let Some((_num_states, stride_shift, root_accept)) = table.ac_dfa_header() else {
        return Err(invalid(Some(span)));
    };
    if root_accept {
        control.charge_work(1, Some(span))?;
        return Ok(true);
    }
    let Some(body) = table.ac_dfa_body() else {
        return Err(invalid(Some(span)));
    };
    let byte_classes = &body[0..256];
    let root_next_bytes = &body[256..768];
    let trans_bytes = &body[768..];
    let mut state: usize = 0;
    let mut i: usize = 0;
    let n = haystack.len();
    control.charge_work(1, Some(span))?;
    while i < n {
        let chunk_end = (i + 256).min(n);
        let chunk_len = chunk_end - i;
        control.charge_work(((chunk_len as u64) + 63) / 64, Some(span))?;
        control.checkpoint(Some(span))?;
        while i < chunk_end {
            if state == 0 {
                while i + 4 <= chunk_end {
                    let b0 = (haystack[i] as usize) * 2;
                    let r0 = u16::from_le_bytes([root_next_bytes[b0], root_next_bytes[b0 + 1]]);
                    if r0 != 0 {
                        if (r0 & 0x8000) != 0 {
                            return Ok(true);
                        }
                        state = r0 as usize;
                        i += 1;
                        break;
                    }
                    let b1 = (haystack[i + 1] as usize) * 2;
                    let r1 = u16::from_le_bytes([root_next_bytes[b1], root_next_bytes[b1 + 1]]);
                    if r1 != 0 {
                        if (r1 & 0x8000) != 0 {
                            return Ok(true);
                        }
                        state = r1 as usize;
                        i += 2;
                        break;
                    }
                    let b2 = (haystack[i + 2] as usize) * 2;
                    let r2 = u16::from_le_bytes([root_next_bytes[b2], root_next_bytes[b2 + 1]]);
                    if r2 != 0 {
                        if (r2 & 0x8000) != 0 {
                            return Ok(true);
                        }
                        state = r2 as usize;
                        i += 3;
                        break;
                    }
                    let b3 = (haystack[i + 3] as usize) * 2;
                    let r3 = u16::from_le_bytes([root_next_bytes[b3], root_next_bytes[b3 + 1]]);
                    if r3 != 0 {
                        if (r3 & 0x8000) != 0 {
                            return Ok(true);
                        }
                        state = r3 as usize;
                        i += 4;
                        break;
                    }
                    i += 4;
                }
                if state != 0 || i >= chunk_end {
                    continue;
                }
                let b = (haystack[i] as usize) * 2;
                let r = u16::from_le_bytes([root_next_bytes[b], root_next_bytes[b + 1]]);
                i += 1;
                if (r & 0x8000) != 0 {
                    return Ok(true);
                }
                state = r as usize;
            } else {
                let cls = byte_classes[haystack[i] as usize] as usize;
                let off = ((state << stride_shift) + cls) * 2;
                let next = u16::from_le_bytes([trans_bytes[off], trans_bytes[off + 1]]);
                i += 1;
                if (next & 0x8000) != 0 {
                    return Ok(true);
                }
                state = next as usize;
            }
        }
    }
    Ok(false)
}
