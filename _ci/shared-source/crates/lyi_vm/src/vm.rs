//! Stack-and-frame CPU interpreter for Lianyi bytecode.
//!
//! Every dynamic failure becomes a stable `LYI5xxx` error with the originating
//! bytecode span when one exists. The VM never panics on malformed bytecode.

use crate::ExecutionLimits;
use std::fmt;

use lyi_bytecode::{
    check_legacy_program, BytecodeProgram, FunctionId, Instruction, LegacyProgramError,
    BYTECODE_VERSION,
};
use lyi_diagnostics::Span;
use lyi_stdlib::{
    INT_FROM_STRING_NAME, INT_TO_STRING_NAME, PATH_IS_ABSOLUTE_NAME, STRING_CHAR_AT_NAME,
    STRING_CONCAT_NAME, STRING_CONTAINS_NAME, STRING_EQUALS_NAME, STRING_FROM_CHAR_NAME,
    STRING_IS_EMPTY_NAME, STRING_LENGTH_NAME, STRING_WITH_CHAR_AT_NAME,
};

/// Default cap including the entry frame, preventing unbounded recursion.
pub const DEFAULT_MAX_CALL_DEPTH: usize = 1_024;

const OPTION_SOME_INT_NAME: &str = "option_some_int";
const OPTION_UNWRAP_OR_INT_NAME: &str = "option_unwrap_or_int";
const OPTION_IS_SOME_INT_NAME: &str = "option_is_some_int";
const RESULT_OK_INT_NAME: &str = "result_ok_int";
const RESULT_ERR_INT_NAME: &str = "result_err_int";
const RESULT_UNWRAP_OR_INT_NAME: &str = "result_unwrap_or_int";
const RESULT_IS_OK_INT_NAME: &str = "result_is_ok_int";
const RESULT_ERROR_OR_INT_NAME: &str = "result_error_or_int";
const INT_CHECKED_DIVIDE_NAME: &str = "int_checked_divide";

/// Fixed first-order optional signed-integer runtime value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionInt {
    Some(i64),
    None,
}

/// Source provenance retained by a fixed `ResultInt::Err` value.
///
/// `result_err_int` and checked integer division construct this record at the
/// original source operation. `try` moves the exact value between frames, so
/// propagation never replaces the origin with the propagation-site span.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResultIntError {
    pub message: String,
    pub origin: Span,
}

impl ResultIntError {
    pub fn new(message: impl Into<String>, origin: Span) -> Self {
        Self {
            message: message.into(),
            origin,
        }
    }
}

/// Fixed first-order checked integer result runtime value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResultInt {
    Ok(i64),
    Err(ResultIntError),
}

/// Values supported by the CPU VM operand stack and call frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    String(String),
    Bool(bool),
    Int(i64),
    Float(lyi_hir::FiniteFloat),
    OptionInt(OptionInt),
    ResultInt(ResultInt),
}

impl Value {
    /// Stable kind name for runtime diagnostics.
    pub const fn type_name(&self) -> &'static str {
        match self {
            Self::String(_) => "String",
            Self::Bool(_) => "Bool",
            Self::Int(_) => "Int",
            Self::Float(_) => "Float",
            Self::OptionInt(_) => "OptionInt",
            Self::ResultInt(_) => "ResultInt",
        }
    }
}

impl fmt::Display for Value {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::String(value) => formatter.write_str(value),
            Self::Bool(value) => value.fmt(formatter),
            Self::Int(value) => value.fmt(formatter),
            Self::Float(value) => value.fmt(formatter),
            Self::OptionInt(option) => match option {
                OptionInt::Some(value) => write!(formatter, "some({value})"),
                OptionInt::None => formatter.write_str("none"),
            },
            Self::ResultInt(result) => match result {
                ResultInt::Ok(value) => write!(formatter, "ok({value})"),
                ResultInt::Err(error) => write!(formatter, "err({})", error.message),
            },
        }
    }
}

/// Completed execution output retained for the CLI or embedding layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VmExecution {
    /// Text written by `Print` and `Println` in execution order.
    pub stdout: String,
    /// Optional top-of-frame result returned by the entry function.
    pub return_value: Option<Value>,
}

/// Stable runtime failures for malformed bytecode and dynamic stack/frame use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeError {
    FloatingPoint {
        error: lyi_hir::FloatError,
        span: Span,
    },
    UnsupportedBytecodeVersion {
        found: u16,
    },
    UnsupportedLegacyProgram {
        error: LegacyProgramError,
    },
    InvalidEntry {
        entry: FunctionId,
    },
    InvalidEntryArity {
        entry: FunctionId,
        found: usize,
    },
    InvalidCallTarget {
        caller: FunctionId,
        target: FunctionId,
        span: Span,
    },
    InvalidCallArity {
        caller: FunctionId,
        target: FunctionId,
        expected: usize,
        found: usize,
        span: Span,
    },
    InvalidParameterIndex {
        function: FunctionId,
        index: usize,
        arity: usize,
        span: Span,
    },
    InvalidLocalIndex {
        function: FunctionId,
        index: usize,
        local_count: usize,
        span: Span,
    },
    UninitializedLocal {
        function: FunctionId,
        index: usize,
        span: Span,
    },
    InvalidBranchTarget {
        function: FunctionId,
        instruction: usize,
        target: usize,
        instruction_count: usize,
        span: Span,
    },
    ConditionValueType {
        found: &'static str,
        span: Span,
    },
    /// A malformed numeric instruction consumed a non-Int operand.
    IntegerValueType {
        operation: &'static str,
        found: &'static str,
        span: Span,
    },
    /// Checked integer arithmetic failed without wrapping or panicking.
    IntegerArithmetic {
        operation: &'static str,
        reason: &'static str,
        span: Span,
    },
    StackUnderflow {
        operation: &'static str,
        span: Span,
    },
    MissingReturn {
        function: FunctionId,
        span: Span,
    },
    CallDepthExceeded {
        limit: usize,
        span: Span,
    },
    AssertionFailed {
        span: Span,
    },
    AssertionValueType {
        found: &'static str,
        span: Span,
    },
    StdlibValueType {
        function: &'static str,
        found: &'static str,
        span: Span,
    },
    /// A fixed-container prelude instruction received a value outside its
    /// statically declared monomorphic contract.
    PreludeValueType {
        function: &'static str,
        expected: &'static str,
        found: &'static str,
        span: Span,
    },
    /// A character-index instruction addressed at or past the string's
    /// character count. Indexing is by Unicode character, not byte.
    StringIndexOutOfBounds {
        function: &'static str,
        index: i64,
        length: i64,
        span: Span,
    },
    /// A character-construction instruction received an Int that is not a
    /// Unicode scalar value (surrogate or above U+10FFFF).
    InvalidCharCode {
        function: &'static str,
        found: i64,
        span: Span,
    },
    /// The embedding API addressed a function name absent from the table.
    FunctionNotFound {
        name: String,
    },
    ExecutionBudgetExceeded {
        limit: u64,
        span: Span,
    },
    ExecutionCancelled {
        span: Span,
    },
    ExecutionDeadlineExceeded {
        span: Span,
    },
    CapabilityDenied {
        capability: &'static str,
        span: Span,
    },
    ExecutionSizeExceeded {
        resource: &'static str,
        limit: usize,
        span: Span,
    },
    /// Shared v17: `LoadViewU8` addressed outside `[0, view.len())`.
    ViewIndexOutOfBounds {
        index: i64,
        length: i64,
        span: Span,
    },
    /// Shared v17: `LoadRodataU32` addressed outside `[0, table.u32_len())`.
    RodataIndexOutOfBounds {
        table_id: u32,
        index: i64,
        length: i64,
        span: Span,
    },
}

impl RuntimeError {
    /// Stable automation-facing Lianyi runtime code.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::UnsupportedBytecodeVersion { .. } | Self::UnsupportedLegacyProgram { .. } => {
                "LYI5001"
            }
            Self::InvalidEntry { .. } | Self::InvalidEntryArity { .. } => "LYI5002",
            Self::InvalidCallTarget { .. } => "LYI5003",
            Self::StackUnderflow { .. } => "LYI5004",
            Self::MissingReturn { .. } => "LYI5005",
            Self::CallDepthExceeded { .. } => "LYI5006",
            Self::AssertionFailed { .. } => "LYI5007",
            Self::AssertionValueType { .. } => "LYI5008",
            Self::InvalidCallArity { .. } => "LYI5009",
            Self::InvalidParameterIndex { .. } => "LYI5010",
            Self::StdlibValueType { .. } => "LYI5011",
            Self::InvalidLocalIndex { .. } => "LYI5012",
            Self::UninitializedLocal { .. } => "LYI5013",
            Self::InvalidBranchTarget { .. } => "LYI5014",
            Self::ConditionValueType { .. } => "LYI5015",
            Self::IntegerValueType { .. } => "LYI5016",
            Self::IntegerArithmetic { .. } => "LYI5017",
            Self::FloatingPoint { .. } => "LYI5026",
            Self::PreludeValueType { .. } => "LYI5018",
            Self::StringIndexOutOfBounds { .. } => "LYI5019",
            Self::InvalidCharCode { .. } => "LYI5020",
            Self::FunctionNotFound { .. } => "LYI5003",
            Self::ExecutionBudgetExceeded { .. } => "LYI5021",
            Self::ExecutionCancelled { .. } => "LYI5022",
            Self::ExecutionDeadlineExceeded { .. } => "LYI5023",
            Self::CapabilityDenied { .. } => "LYI5024",
            Self::ExecutionSizeExceeded { .. } => "LYI5025",
            Self::ViewIndexOutOfBounds { .. } => "LYI5027",
            Self::RodataIndexOutOfBounds { .. } => "LYI5028",
        }
    }

    /// Originating frontend span when execution reached one instruction.
    pub const fn span(&self) -> Option<Span> {
        match self {
            Self::UnsupportedBytecodeVersion { .. }
            | Self::UnsupportedLegacyProgram { .. }
            | Self::InvalidEntry { .. }
            | Self::InvalidEntryArity { .. }
            | Self::FunctionNotFound { .. } => None,
            Self::InvalidCallTarget { span, .. }
            | Self::InvalidCallArity { span, .. }
            | Self::InvalidParameterIndex { span, .. }
            | Self::InvalidLocalIndex { span, .. }
            | Self::UninitializedLocal { span, .. }
            | Self::InvalidBranchTarget { span, .. }
            | Self::ConditionValueType { span, .. }
            | Self::IntegerValueType { span, .. }
            | Self::IntegerArithmetic { span, .. }
            | Self::FloatingPoint { span, .. }
            | Self::StackUnderflow { span, .. }
            | Self::MissingReturn { span, .. }
            | Self::CallDepthExceeded { span, .. }
            | Self::AssertionFailed { span }
            | Self::AssertionValueType { span, .. }
            | Self::StdlibValueType { span, .. }
            | Self::PreludeValueType { span, .. }
            | Self::StringIndexOutOfBounds { span, .. }
            | Self::InvalidCharCode { span, .. }
            | Self::ExecutionBudgetExceeded { span, .. }
            | Self::ExecutionCancelled { span }
            | Self::ExecutionDeadlineExceeded { span }
            | Self::CapabilityDenied { span, .. }
            | Self::ExecutionSizeExceeded { span, .. }
            | Self::ViewIndexOutOfBounds { span, .. }
            | Self::RodataIndexOutOfBounds { span, .. } => Some(*span),
        }
    }
}

impl fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedBytecodeVersion { found } => write!(
                formatter,
                "LYI5001: unsupported bytecode version {found}; expected {BYTECODE_VERSION}"
            ),
            Self::UnsupportedLegacyProgram { error } => write!(
                formatter,
                "LYI5001: program is not supported by legacy execution: {error}"
            ),
            Self::InvalidEntry { entry } => {
                write!(formatter, "LYI5002: entry function {entry} is not present")
            }
            Self::InvalidEntryArity { entry, found } => write!(
                formatter,
                "LYI5002: entry function {entry} requires {found} argument(s), but program entry must be zero-parameter"
            ),
            Self::InvalidCallTarget { caller, target, .. } => write!(
                formatter,
                "LYI5003: function {caller} attempted to call missing function {target}"
            ),
            Self::InvalidCallArity {
                caller,
                target,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "LYI5009: function {caller} called {target} with {found} argument(s), expected {expected}"
            ),
            Self::InvalidParameterIndex {
                function, index, arity, ..
            } => write!(
                formatter,
                "LYI5010: function {function} read parameter {index}, but the arity is {arity}"
            ),
            Self::InvalidLocalIndex {
                function,
                index,
                local_count,
                ..
            } => write!(
                formatter,
                "LYI5012: function {function} accessed local {index}, but its local count is {local_count}"
            ),
            Self::UninitializedLocal {
                function, index, ..
            } => write!(
                formatter,
                "LYI5013: function {function} read uninitialized local {index}"
            ),
            Self::InvalidBranchTarget {
                function,
                instruction,
                target,
                instruction_count,
                ..
            } => write!(
                formatter,
                "LYI5014: function {function} instruction {instruction} branches to {target}, but targets must stay within the function's instruction count {instruction_count}"
            ),
            Self::ConditionValueType { found, .. } => write!(
                formatter,
                "LYI5015: branch condition requires Bool, found {found}"
            ),
            Self::IntegerValueType { operation, found, .. } => write!(
                formatter,
                "LYI5016: integer operation {operation} requires Int, found {found}"
            ),
            Self::FloatingPoint {error,..}=>write!(formatter,"LYI5026: floating-point operation failed: {error}"),
            Self::IntegerArithmetic {
                operation,
                reason,
                ..
            } => write!(
                formatter,
                "LYI5017: integer operation {operation} failed: {reason}"
            ),
            Self::StackUnderflow { operation, .. } => write!(
                formatter,
                "LYI5004: operation {operation} consumed more values than its frame segment holds"
            ),
            Self::MissingReturn { function, .. } => write!(
                formatter,
                "LYI5005: function {function} finished without returning a value"
            ),
            Self::CallDepthExceeded { limit, .. } => write!(
                formatter,
                "LYI5006: call depth exceeded the limit of {limit} frames"
            ),
            Self::AssertionFailed { .. } => {
                write!(formatter, "LYI5007: assertion evaluated to false")
            }
            Self::AssertionValueType { found, .. } => write!(
                formatter,
                "LYI5008: assertion requires Bool, found {found}"
            ),
            Self::StdlibValueType {
                function, found, ..
            } => write!(
                formatter,
                "LYI5011: standard-library function {function} requires String, found {found}"
            ),
            Self::PreludeValueType {
                function,
                expected,
                found,
                ..
            } => write!(
                formatter,
                "LYI5018: core prelude function {function} requires {expected}, found {found}"
            ),
            Self::StringIndexOutOfBounds {
                function,
                index,
                length,
                ..
            } => write!(
                formatter,
                "LYI5019: function {function} indexed a string at character {index}, but its character count is {length}"
            ),
            Self::InvalidCharCode { function, found, .. } => write!(
                formatter,
                "LYI5020: function {function} received {found}, which is not a Unicode scalar value"
            ),
            Self::FunctionNotFound { name } => write!(
                formatter,
                "LYI5003: no function named {name} exists in this program"
            ),
            Self::ExecutionBudgetExceeded { limit, .. } => write!(formatter, "LYI5021: instruction budget {limit} exhausted"),
            Self::ExecutionCancelled { .. } => write!(formatter, "LYI5022: execution cancelled"),
            Self::ExecutionDeadlineExceeded { .. } => write!(formatter, "LYI5023: execution deadline exceeded"),
            Self::CapabilityDenied { capability, .. } => write!(formatter, "LYI5024: capability {capability} is disabled in limited execution"),
            Self::ExecutionSizeExceeded { resource, limit, .. } => write!(formatter, "LYI5025: {resource} exceeds byte limit {limit}"),
            Self::ViewIndexOutOfBounds { index, length, .. } => write!(
                formatter,
                "LYI5027: BytesView index {index} is out of bounds for length {length}"
            ),
            Self::RodataIndexOutOfBounds {
                table_id,
                index,
                length,
                ..
            } => write!(
                formatter,
                "LYI5028: rodata table {table_id} index {index} is out of bounds for length {length}"
            ),
        }
    }
}

impl std::error::Error for RuntimeError {}

fn legacy_runtime_error(error: LegacyProgramError) -> RuntimeError {
    match error {
        LegacyProgramError::UnsupportedVersion { found } => {
            RuntimeError::UnsupportedBytecodeVersion { found }
        }
        error => RuntimeError::UnsupportedLegacyProgram { error },
    }
}

/// CPU interpreter configuration. One VM instance can execute many programs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vm {
    max_call_depth: usize,
}

impl Default for Vm {
    fn default() -> Self {
        Self::with_max_call_depth(DEFAULT_MAX_CALL_DEPTH)
    }
}

impl Vm {
    /// Creates a VM with a call-frame limit. The entry frame always needs one slot.
    pub fn with_max_call_depth(max_call_depth: usize) -> Self {
        Self {
            max_call_depth: max_call_depth.max(1),
        }
    }

    /// Executes a versioned program using an owned value stack and buffered stdout.
    pub fn run(&self, program: &BytecodeProgram) -> Result<VmExecution, RuntimeError> {
        self.run_configured(program, None)
    }

    /// Automated execution with instruction, deadline, cancellation and I/O limits.
    pub fn run_with_limits(
        &self,
        program: &BytecodeProgram,
        limits: &ExecutionLimits,
    ) -> Result<VmExecution, RuntimeError> {
        self.run_configured(program, Some(limits))
    }

    fn run_configured(
        &self,
        program: &BytecodeProgram,
        limits: Option<&ExecutionLimits>,
    ) -> Result<VmExecution, RuntimeError> {
        check_legacy_program(program).map_err(legacy_runtime_error)?;
        let Some(entry_function) = program.function(program.entry) else {
            return Err(RuntimeError::InvalidEntry {
                entry: program.entry,
            });
        };
        if entry_function.arity != 0 {
            return Err(RuntimeError::InvalidEntryArity {
                entry: program.entry,
                found: entry_function.arity,
            });
        }

        self.execute(program, program.entry, Vec::new(), limits)
    }

    /// Embedding API: invokes one named program function with positional
    /// arguments and returns its buffered stdout plus return value.
    ///
    /// This lets a host shell (GUI, test harness, REPL) drive language logic
    /// one call at a time. Lookup is by the function's source-level name; like
    /// [`Vm::run`], essential checks repeat at runtime so hand-built or
    /// deserialized bytecode still fails with stable `LYI5xxx` diagnostics.
    pub fn run_function(
        &self,
        program: &BytecodeProgram,
        name: &str,
        arguments: &[Value],
    ) -> Result<VmExecution, RuntimeError> {
        self.run_function_configured(program, name, arguments, None)
    }

    pub fn run_function_with_limits(
        &self,
        program: &BytecodeProgram,
        name: &str,
        arguments: &[Value],
        limits: &ExecutionLimits,
    ) -> Result<VmExecution, RuntimeError> {
        self.run_function_configured(program, name, arguments, Some(limits))
    }

    fn run_function_configured(
        &self,
        program: &BytecodeProgram,
        name: &str,
        arguments: &[Value],
        limits: Option<&ExecutionLimits>,
    ) -> Result<VmExecution, RuntimeError> {
        check_legacy_program(program).map_err(legacy_runtime_error)?;
        let Some((index, target_function)) = program
            .functions
            .iter()
            .enumerate()
            .find(|(_, function)| function.name == name)
        else {
            return Err(RuntimeError::FunctionNotFound {
                name: name.to_string(),
            });
        };
        // Bytecode function identities are table indices; the u32 bound is
        // unreachable for any host-built table but must not truncate silently.
        let raw = match u32::try_from(index) {
            Ok(raw) => raw,
            Err(_) => {
                return Err(RuntimeError::FunctionNotFound {
                    name: name.to_string(),
                })
            }
        };
        let target = FunctionId::new(raw);
        if target_function.arity != arguments.len() {
            return Err(RuntimeError::InvalidCallArity {
                caller: target,
                target,
                expected: target_function.arity,
                found: arguments.len(),
                span: target_function.span,
            });
        }
        if let Some(limits) = limits {
            limits.check(0, target_function.span)?;
            for value in arguments {
                check_value_size(limits, value, target_function.span)?;
            }
        }
        self.execute(program, target, arguments.to_vec(), limits)
    }

    /// Runs the interpreter from one prepared entry frame; both public
    /// entry points funnel through here so behavior stays identical.
    fn execute(
        &self,
        program: &BytecodeProgram,
        entry: FunctionId,
        arguments: Vec<Value>,
        limits: Option<&ExecutionLimits>,
    ) -> Result<VmExecution, RuntimeError> {
        let entry_function = program
            .function(entry)
            .expect("entry is checked before execute");
        let mut values = Vec::new();
        let mut stdout = String::new();
        let mut frames = vec![CallFrame {
            function: entry,
            instruction_pointer: 0,
            stack_base: 0,
            parameters: arguments,
            locals: vec![None; entry_function.local_count],
        }];

        let mut executed = 0u64;
        loop {
            let frame_index = frames.len() - 1;
            let (function, instruction_pointer) = {
                let frame = &frames[frame_index];
                (frame.function, frame.instruction_pointer)
            };
            let bytecode_function = program
                .function(function)
                .expect("entry and call targets are checked before frame creation");
            let instruction_count = bytecode_function.instructions.len();
            let Some(instruction) = bytecode_function.instructions.get(instruction_pointer) else {
                return Err(RuntimeError::MissingReturn {
                    function,
                    span: bytecode_function.span,
                });
            };
            if let Some(limits) = limits {
                limits.check(executed, instruction.span())?;
                if let Instruction::ConstString { value, span } = instruction {
                    limits.check_size("string", value.len(), *span)?;
                }
                executed += 1;
            }
            let instruction_span = instruction.span();
            let instruction = instruction.clone();
            frames[frame_index].instruction_pointer += 1;

            match instruction {
                Instruction::ListFindKey { .. }
                | Instruction::MakeClosure { .. }
                | Instruction::CallIndirect { .. }
                | Instruction::ListSet { .. }
                | Instruction::ListRemove { .. }
                | Instruction::IntBitAnd { .. }
                | Instruction::IntBitOr { .. }
                | Instruction::IntBitXor { .. }
                | Instruction::IntShiftLeft { .. }
                | Instruction::IntShiftRight { .. }
                | Instruction::CryptoSha256 { .. }
                | Instruction::CryptoHmacSha256 { .. }
                | Instruction::CryptoConstantTimeEq { .. }
                | Instruction::StringSliceChars { .. }
                | Instruction::StringIndexOf { .. }
                | Instruction::CodecBase64UrlEncode { .. }
                | Instruction::CodecBase64UrlDecode { .. }
                | Instruction::CodecHexToBase64Url { .. }
                | Instruction::StringToLowerAscii { .. }
                | Instruction::StringToUpperAscii { .. }
                | Instruction::StringTrimAscii { .. }
                | Instruction::PatternExecNative { .. }
                | Instruction::JsonQueryNative { .. }
                | Instruction::NetInspectNative { .. }
                | Instruction::LoadViewU8 { .. }
                | Instruction::LoadRodataU32 { .. }
                | Instruction::ViewLen { .. }
                | Instruction::ScanRodataAc { .. }
                | Instruction::ListNew { .. }
                | Instruction::ListLength { .. }
                | Instruction::ListGet { .. }
                | Instruction::ListAppend { .. }
                | Instruction::SystemCall { .. }
                | Instruction::ConstructStruct { .. }
                | Instruction::ConstructEnum { .. }
                | Instruction::ReadField { .. }
                | Instruction::TestVariant { .. }
                | Instruction::DecomposeVariant { .. } => {
                    return Err(RuntimeError::UnsupportedLegacyProgram {
                        error: LegacyProgramError::UnsupportedInstruction {
                            function,
                            instruction: instruction_pointer,
                        },
                    });
                }
                Instruction::ConstString { value, .. } => values.push(Value::String(value)),
                Instruction::ConstBool { value, .. } => values.push(Value::Bool(value)),
                Instruction::ConstInt { value, .. } => values.push(Value::Int(value)),
                Instruction::ConstFloat { value, .. } => values.push(Value::Float(value)),
                Instruction::FloatNeg { span } => {
                    let value = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Float(
                        value
                            .checked_neg()
                            .map_err(|error| RuntimeError::FloatingPoint { error, span })?,
                    ));
                }
                Instruction::FloatFromString { span } => {
                    let text = pop_stdlib_string(
                        &mut values,
                        &frames,
                        lyi_stdlib::FLOAT_FROM_STRING_NAME,
                        span,
                    )?;
                    values
                        .push(Value::Float(lyi_stdlib::float_from_string(&text).map_err(
                            |error| RuntimeError::FloatingPoint { error, span },
                        )?));
                }
                Instruction::FloatToString { span } => {
                    let value = pop_float(&mut values, &frames, span)?;
                    values.push(Value::String(lyi_stdlib::float_to_string(value)));
                }
                Instruction::IntToFloat { span } => {
                    let value = pop_int(&mut values, &frames, lyi_stdlib::INT_TO_FLOAT_NAME, span)?;
                    values.push(Value::Float(lyi_stdlib::int_to_float(value)));
                }
                Instruction::FloatToInt { span } => {
                    let value = pop_float(&mut values, &frames, span)?;
                    values
                        .push(Value::Int(lyi_stdlib::float_to_int(value).map_err(
                            |error| RuntimeError::FloatingPoint { error, span },
                        )?));
                }
                Instruction::FloatMultiply { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values
                        .push(Value::Float(left.checked_mul(right).map_err(|error| {
                            RuntimeError::FloatingPoint { error, span }
                        })?));
                }
                Instruction::FloatDivide { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values
                        .push(Value::Float(left.checked_div(right).map_err(|error| {
                            RuntimeError::FloatingPoint { error, span }
                        })?));
                }
                Instruction::FloatAdd { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values
                        .push(Value::Float(left.checked_add(right).map_err(|error| {
                            RuntimeError::FloatingPoint { error, span }
                        })?));
                }
                Instruction::FloatSubtract { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values
                        .push(Value::Float(left.checked_sub(right).map_err(|error| {
                            RuntimeError::FloatingPoint { error, span }
                        })?));
                }
                Instruction::FloatLess { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Bool(left < right));
                }
                Instruction::FloatLessOrEqual { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Bool(left <= right));
                }
                Instruction::FloatGreater { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Bool(left > right));
                }
                Instruction::FloatGreaterOrEqual { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Bool(left >= right));
                }
                Instruction::FloatEqual { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Bool(left == right));
                }
                Instruction::FloatNotEqual { span } => {
                    let right = pop_float(&mut values, &frames, span)?;
                    let left = pop_float(&mut values, &frames, span)?;
                    values.push(Value::Bool(left != right));
                }

                Instruction::StringIsEmpty { span } => {
                    let value =
                        pop_stdlib_string(&mut values, &frames, STRING_IS_EMPTY_NAME, span)?;
                    values.push(Value::Bool(lyi_stdlib::string_is_empty(&value)));
                }
                Instruction::PathIsAbsolute { span } => {
                    let value =
                        pop_stdlib_string(&mut values, &frames, PATH_IS_ABSOLUTE_NAME, span)?;
                    // Keep path semantics in the dependency-free standard
                    // library. The VM must not use a host `Path` API here,
                    // otherwise the same bytecode could vary by host OS.
                    values.push(Value::Bool(lyi_stdlib::path_is_absolute(&value)));
                }
                Instruction::StringConcat { span } => {
                    let (left, right) =
                        pop_stdlib_string_pair(&mut values, &frames, STRING_CONCAT_NAME, span)?;
                    if let Some(limits) = limits {
                        limits.check_size(
                            "string",
                            left.len().saturating_add(right.len()),
                            span,
                        )?;
                    }
                    values.push(Value::String(lyi_stdlib::string_concat(&left, &right)));
                }
                Instruction::StringContains { span } => {
                    let (haystack, needle) =
                        pop_stdlib_string_pair(&mut values, &frames, STRING_CONTAINS_NAME, span)?;
                    values.push(Value::Bool(lyi_stdlib::string_contains(&haystack, &needle)));
                }
                // Numeric instructions use only checked `i64` operations.
                // This is a runtime boundary as bytecode can be malformed or
                // deserialized independently of semantic type checking.
                Instruction::IntNeg { span } => {
                    let operand = pop_int(&mut values, &frames, "unary -", span)?;
                    let Some(result) = operand.checked_neg() else {
                        return Err(RuntimeError::IntegerArithmetic {
                            operation: "unary -",
                            reason: "overflow",
                            span,
                        });
                    };
                    values.push(Value::Int(result));
                }
                Instruction::IntMultiply { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "*", span)?;
                    let Some(result) = left.checked_mul(right) else {
                        return Err(RuntimeError::IntegerArithmetic {
                            operation: "*",
                            reason: "overflow",
                            span,
                        });
                    };
                    values.push(Value::Int(result));
                }
                Instruction::IntDivide { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "/", span)?;
                    let Some(result) = left.checked_div(right) else {
                        let reason = if right == 0 {
                            "division by zero"
                        } else {
                            "overflow"
                        };
                        return Err(RuntimeError::IntegerArithmetic {
                            operation: "/",
                            reason,
                            span,
                        });
                    };
                    values.push(Value::Int(result));
                }
                Instruction::IntAdd { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "+", span)?;
                    let Some(result) = left.checked_add(right) else {
                        return Err(RuntimeError::IntegerArithmetic {
                            operation: "+",
                            reason: "overflow",
                            span,
                        });
                    };
                    values.push(Value::Int(result));
                }
                Instruction::IntSubtract { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "-", span)?;
                    let Some(result) = left.checked_sub(right) else {
                        return Err(RuntimeError::IntegerArithmetic {
                            operation: "-",
                            reason: "overflow",
                            span,
                        });
                    };
                    values.push(Value::Int(result));
                }
                Instruction::IntLess { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "<", span)?;
                    values.push(Value::Bool(left < right));
                }
                Instruction::IntLessOrEqual { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "<=", span)?;
                    values.push(Value::Bool(left <= right));
                }
                Instruction::IntGreater { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, ">", span)?;
                    values.push(Value::Bool(left > right));
                }
                Instruction::IntGreaterOrEqual { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, ">=", span)?;
                    values.push(Value::Bool(left >= right));
                }
                Instruction::IntEqual { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "==", span)?;
                    values.push(Value::Bool(left == right));
                }
                Instruction::IntNotEqual { span } => {
                    let (left, right) = pop_int_pair(&mut values, &frames, "!=", span)?;
                    values.push(Value::Bool(left != right));
                }
                Instruction::OptionSomeInt { span } => {
                    let value = pop_prelude_int(&mut values, &frames, OPTION_SOME_INT_NAME, span)?;
                    values.push(Value::OptionInt(OptionInt::Some(value)));
                }
                Instruction::OptionNoneInt { .. } => {
                    values.push(Value::OptionInt(OptionInt::None));
                }
                Instruction::OptionUnwrapOrInt { span } => {
                    let fallback =
                        pop_prelude_int(&mut values, &frames, OPTION_UNWRAP_OR_INT_NAME, span)?;
                    let container =
                        pop_prelude_option(&mut values, &frames, OPTION_UNWRAP_OR_INT_NAME, span)?;
                    let value = match container {
                        OptionInt::Some(value) => value,
                        OptionInt::None => fallback,
                    };
                    values.push(Value::Int(value));
                }
                Instruction::OptionIsSomeInt { span } => {
                    let container =
                        pop_prelude_option(&mut values, &frames, OPTION_IS_SOME_INT_NAME, span)?;
                    values.push(Value::Bool(matches!(container, OptionInt::Some(_))));
                }
                Instruction::ResultOkInt { span } => {
                    let value = pop_prelude_int(&mut values, &frames, RESULT_OK_INT_NAME, span)?;
                    values.push(Value::ResultInt(ResultInt::Ok(value)));
                }
                Instruction::ResultErrInt { span } => {
                    let message =
                        pop_stdlib_string(&mut values, &frames, RESULT_ERR_INT_NAME, span)?;
                    values.push(Value::ResultInt(ResultInt::Err(ResultIntError::new(
                        message, span,
                    ))));
                }
                Instruction::ResultUnwrapOrInt { span } => {
                    let fallback =
                        pop_prelude_int(&mut values, &frames, RESULT_UNWRAP_OR_INT_NAME, span)?;
                    let container =
                        pop_prelude_result(&mut values, &frames, RESULT_UNWRAP_OR_INT_NAME, span)?;
                    let value = match container {
                        ResultInt::Ok(value) => value,
                        ResultInt::Err(_) => fallback,
                    };
                    values.push(Value::Int(value));
                }
                Instruction::ResultIsOkInt { span } => {
                    let container =
                        pop_prelude_result(&mut values, &frames, RESULT_IS_OK_INT_NAME, span)?;
                    values.push(Value::Bool(matches!(container, ResultInt::Ok(_))));
                }
                Instruction::ResultErrorOrInt { span } => {
                    let fallback =
                        pop_stdlib_string(&mut values, &frames, RESULT_ERROR_OR_INT_NAME, span)?;
                    let container =
                        pop_prelude_result(&mut values, &frames, RESULT_ERROR_OR_INT_NAME, span)?;
                    let message = match container {
                        ResultInt::Ok(_) => fallback,
                        ResultInt::Err(error) => error.message,
                    };
                    values.push(Value::String(message));
                }
                Instruction::IntCheckedDivide { span } => {
                    let (left, right) =
                        pop_prelude_int_pair(&mut values, &frames, INT_CHECKED_DIVIDE_NAME, span)?;
                    let result = if right == 0 {
                        ResultInt::Err(ResultIntError::new("integer division by zero", span))
                    } else if let Some(value) = left.checked_div(right) {
                        ResultInt::Ok(value)
                    } else {
                        ResultInt::Err(ResultIntError::new("integer division overflow", span))
                    };
                    values.push(Value::ResultInt(result));
                }
                Instruction::TryOptionInt { span } => {
                    let container = pop_current_value(&mut values, &frames, "try OptionInt", span)?;
                    match container {
                        Value::OptionInt(OptionInt::Some(value)) => values.push(Value::Int(value)),
                        Value::OptionInt(OptionInt::None) => {
                            if let Some(return_value) = return_current_value_to_caller(
                                &mut values,
                                &mut frames,
                                Value::OptionInt(OptionInt::None),
                            ) {
                                return Ok(VmExecution {
                                    stdout,
                                    return_value: Some(return_value),
                                });
                            }
                        }
                        invalid => {
                            return Err(RuntimeError::PreludeValueType {
                                function: "try",
                                expected: "OptionInt",
                                found: invalid.type_name(),
                                span,
                            });
                        }
                    }
                }
                Instruction::TryResultInt { span } => {
                    let result = pop_result_int(&mut values, &frames, "try ResultInt", span)?;
                    match result {
                        ResultInt::Ok(value) => values.push(Value::Int(value)),
                        // Move the complete error object. Its construction span
                        // is data, not a VM failure, so propagation preserves it
                        // across any number of nested frames.
                        ResultInt::Err(error) => {
                            if let Some(return_value) = return_current_value_to_caller(
                                &mut values,
                                &mut frames,
                                Value::ResultInt(ResultInt::Err(error)),
                            ) {
                                return Ok(VmExecution {
                                    stdout,
                                    return_value: Some(return_value),
                                });
                            }
                        }
                    }
                }
                // Shared v9 loop-support operations plus the shared v10
                // equality/rendering additions. Pure behavior delegates to
                // `lyi_stdlib`; each out-of-range or invalid operand becomes
                // a stable spanned error instead of a panic.
                Instruction::StringLength { span } => {
                    let value = pop_stdlib_string(&mut values, &frames, STRING_LENGTH_NAME, span)?;
                    values.push(Value::Int(lyi_stdlib::string_length(&value) as i64));
                }
                Instruction::StringCharAt { span } => {
                    let index = pop_int(&mut values, &frames, STRING_CHAR_AT_NAME, span)?;
                    let value = pop_stdlib_string(&mut values, &frames, STRING_CHAR_AT_NAME, span)?;
                    // Arguments were pushed value-then-index, so they pop in
                    // index-then-value order. Negative indexes are out of
                    // bounds by definition; usize conversion stays checked.
                    let index = match usize::try_from(index) {
                        Ok(index) => index,
                        Err(_) => {
                            return Err(RuntimeError::StringIndexOutOfBounds {
                                function: STRING_CHAR_AT_NAME,
                                index,
                                length: lyi_stdlib::string_length(&value) as i64,
                                span,
                            });
                        }
                    };
                    let Some(code) = lyi_stdlib::string_char_at(&value, index) else {
                        return Err(RuntimeError::StringIndexOutOfBounds {
                            function: STRING_CHAR_AT_NAME,
                            index: index as i64,
                            length: lyi_stdlib::string_length(&value) as i64,
                            span,
                        });
                    };
                    values.push(Value::Int(code as i64));
                }
                Instruction::StringFromChar { span } => {
                    let code = pop_int(&mut values, &frames, STRING_FROM_CHAR_NAME, span)?;
                    let Some(code) = u32::try_from(code).ok() else {
                        return Err(RuntimeError::InvalidCharCode {
                            function: STRING_FROM_CHAR_NAME,
                            found: code,
                            span,
                        });
                    };
                    let Some(character) = lyi_stdlib::string_from_char(code) else {
                        return Err(RuntimeError::InvalidCharCode {
                            function: STRING_FROM_CHAR_NAME,
                            found: code as i64,
                            span,
                        });
                    };
                    values.push(Value::String(character));
                }
                Instruction::StringWithCharAt { span } => {
                    let code = pop_int(&mut values, &frames, STRING_WITH_CHAR_AT_NAME, span)?;
                    let index = pop_int(&mut values, &frames, STRING_WITH_CHAR_AT_NAME, span)?;
                    let value =
                        pop_stdlib_string(&mut values, &frames, STRING_WITH_CHAR_AT_NAME, span)?;
                    // Pushed value-index-code, popped code-index-value. The
                    // index must address an existing character and the code
                    // must be a real scalar value.
                    let index = match usize::try_from(index) {
                        Ok(index) => index,
                        Err(_) => {
                            return Err(RuntimeError::StringIndexOutOfBounds {
                                function: STRING_WITH_CHAR_AT_NAME,
                                index,
                                length: lyi_stdlib::string_length(&value) as i64,
                                span,
                            });
                        }
                    };
                    let Some(code) = u32::try_from(code).ok() else {
                        return Err(RuntimeError::InvalidCharCode {
                            function: STRING_WITH_CHAR_AT_NAME,
                            found: code,
                            span,
                        });
                    };
                    let Some(updated) = lyi_stdlib::string_with_char_at(&value, index, code) else {
                        return Err(RuntimeError::StringIndexOutOfBounds {
                            function: STRING_WITH_CHAR_AT_NAME,
                            index: index as i64,
                            length: lyi_stdlib::string_length(&value) as i64,
                            span,
                        });
                    };
                    values.push(Value::String(updated));
                }
                Instruction::IntFromString { span } => {
                    let value =
                        pop_stdlib_string(&mut values, &frames, INT_FROM_STRING_NAME, span)?;
                    let result = match lyi_stdlib::int_from_string(&value) {
                        Some(parsed) => ResultInt::Ok(parsed),
                        None => ResultInt::Err(ResultIntError::new(
                            "string is not a valid integer",
                            span,
                        )),
                    };
                    values.push(Value::ResultInt(result));
                }
                Instruction::StringEquals { span } => {
                    let (left, right) =
                        pop_stdlib_string_pair(&mut values, &frames, STRING_EQUALS_NAME, span)?;
                    values.push(Value::Bool(lyi_stdlib::string_equals(&left, &right)));
                }
                Instruction::IntToString { span } => {
                    let value = pop_int(&mut values, &frames, INT_TO_STRING_NAME, span)?;
                    values.push(Value::String(lyi_stdlib::int_to_string(value)));
                }
                // The single host-input instruction. It consumes one line of
                // process stdin with the trailing newline removed; EOF yields
                // the empty string. This is a documented effect, so bytecode
                // using it is not deterministic across environments.
                Instruction::InputLine { span } => {
                    if limits.is_some() {
                        return Err(RuntimeError::CapabilityDenied {
                            capability: "stdin",
                            span,
                        });
                    }
                    let mut line = String::new();
                    // A stdin read error (closed pipe, non-UTF-8 data) yields
                    // the empty string rather than aborting execution; the
                    // instruction's contract is "one line or nothing".
                    let _ = std::io::stdin().read_line(&mut line);
                    while line.ends_with('\n') || line.ends_with('\r') {
                        line.pop();
                    }
                    values.push(Value::String(line));
                }
                Instruction::LoadParam { index, span } => {
                    // Parameter values live on the frame, not the shared
                    // operand stack. A read clones the immutable source value
                    // so repeated use cannot consume the caller's argument.
                    let frame = &frames[frame_index];
                    let Some(value) = frame.parameters.get(index).cloned() else {
                        return Err(RuntimeError::InvalidParameterIndex {
                            function,
                            index,
                            arity: frame.parameters.len(),
                            span,
                        });
                    };
                    values.push(value);
                }
                Instruction::StoreLocal { index, span } => {
                    // Check the frame-local slot before consuming the operand.
                    // That preserves malformed-bytecode failure ordering and
                    // prevents an invalid store from touching the caller's
                    // value segment.
                    let local_count = frames[frame_index].locals.len();
                    if index >= local_count {
                        return Err(RuntimeError::InvalidLocalIndex {
                            function,
                            index,
                            local_count,
                            span,
                        });
                    }
                    let value = pop_current_value(&mut values, &frames, "StoreLocal", span)?;
                    frames[frame_index].locals[index] = Some(value);
                }
                Instruction::LoadLocal { index, span } => {
                    // Reads clone an immutable slot. The cloned operand can be
                    // consumed by a print, call, or return without modifying
                    // the stored binding or another invocation frame.
                    let frame = &frames[frame_index];
                    let local_count = frame.locals.len();
                    let Some(slot) = frame.locals.get(index) else {
                        return Err(RuntimeError::InvalidLocalIndex {
                            function,
                            index,
                            local_count,
                            span,
                        });
                    };
                    let Some(value) = slot.clone() else {
                        return Err(RuntimeError::UninitializedLocal {
                            function,
                            index,
                            span,
                        });
                    };
                    values.push(value);
                }
                Instruction::JumpIfFalse { target, span } => {
                    validate_branch_target(
                        function,
                        instruction_pointer,
                        target,
                        instruction_count,
                        span,
                    )?;
                    // The condition belongs to the current frame's operand
                    // segment, so malformed callee bytecode cannot consume a
                    // caller value while selecting a branch.
                    match pop_current_value(&mut values, &frames, "JumpIfFalse", span)? {
                        Value::Bool(true) => {}
                        Value::Bool(false) => {
                            frames[frame_index].instruction_pointer = target;
                        }
                        invalid => {
                            return Err(RuntimeError::ConditionValueType {
                                found: invalid.type_name(),
                                span,
                            });
                        }
                    }
                }
                Instruction::Jump { target, span } => {
                    validate_branch_target(
                        function,
                        instruction_pointer,
                        target,
                        instruction_count,
                        span,
                    )?;
                    frames[frame_index].instruction_pointer = target;
                }
                Instruction::Call { target, argc, span } => {
                    let Some(target_function) = program.function(target) else {
                        return Err(RuntimeError::InvalidCallTarget {
                            caller: function,
                            target,
                            span,
                        });
                    };
                    if target_function.arity != argc {
                        return Err(RuntimeError::InvalidCallArity {
                            caller: function,
                            target,
                            expected: target_function.arity,
                            found: argc,
                            span,
                        });
                    }
                    if frames.len() >= self.max_call_depth {
                        return Err(RuntimeError::CallDepthExceeded {
                            limit: self.max_call_depth,
                            span,
                        });
                    }
                    // Arguments sit on the caller's stack in source order; pop
                    // them and reverse so parameter 0 is first again.
                    let mut parameters = Vec::with_capacity(argc);
                    for _ in 0..argc {
                        parameters.push(pop_current_value(&mut values, &frames, "Call", span)?);
                    }
                    parameters.reverse();
                    let stack_base = values.len();
                    frames.push(CallFrame {
                        function: target,
                        instruction_pointer: 0,
                        stack_base,
                        parameters,
                        locals: vec![None; target_function.local_count],
                    });
                }
                Instruction::Print { span } => {
                    let value = pop_current_value(&mut values, &frames, "Print", span)?;
                    if let Some(limits) = limits {
                        limits.check_size(
                            "stdout",
                            stdout.len().saturating_add(value.to_string().len()),
                            span,
                        )?;
                    }
                    stdout.push_str(&value.to_string());
                }
                Instruction::Println { span } => {
                    let value = pop_current_value(&mut values, &frames, "Println", span)?;
                    if let Some(limits) = limits {
                        limits.check_size(
                            "stdout",
                            stdout
                                .len()
                                .saturating_add(value.to_string().len())
                                .saturating_add(1),
                            span,
                        )?;
                    }
                    stdout.push_str(&value.to_string());
                    stdout.push('\n');
                }
                Instruction::Assert { span } => {
                    // Assertions consume their condition. False is a language
                    // failure, while a non-Bool value proves malformed bytecode.
                    match pop_current_value(&mut values, &frames, "Assert", span)? {
                        Value::Bool(true) => {}
                        Value::Bool(false) => {
                            return Err(RuntimeError::AssertionFailed { span });
                        }
                        invalid => {
                            return Err(RuntimeError::AssertionValueType {
                                found: invalid.type_name(),
                                span,
                            });
                        }
                    }
                }
                Instruction::Pop { span } => {
                    pop_current_value(&mut values, &frames, "Pop", span)?;
                }
                Instruction::Return { .. } => {
                    let frame = frames.pop().expect("an executing VM always has one frame");
                    values.truncate(frame.stack_base);

                    if frames.is_empty() {
                        return Ok(VmExecution {
                            stdout,
                            return_value: None,
                        });
                    }
                }
                Instruction::ReturnValue { span } => {
                    let return_value =
                        pop_current_value(&mut values, &frames, "ReturnValue", span)?;
                    if let Some(return_value) =
                        return_current_value_to_caller(&mut values, &mut frames, return_value)
                    {
                        return Ok(VmExecution {
                            stdout,
                            return_value: Some(return_value),
                        });
                    }
                }
            }
            if let (Some(limits), Some(value)) = (limits, values.last()) {
                check_value_size(limits, value, instruction_span)?;
            }
        }
    }
}

fn check_value_size(
    limits: &ExecutionLimits,
    value: &Value,
    span: Span,
) -> Result<(), RuntimeError> {
    match value {
        Value::String(s) => limits.check_size("string", s.len(), span),
        Value::ResultInt(ResultInt::Err(e)) => limits.check_size("string", e.message.len(), span),
        _ => Ok(()),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CallFrame {
    function: FunctionId,
    instruction_pointer: usize,
    /// Values below this boundary belong to the caller and must stay private.
    stack_base: usize,
    /// Immutable positional arguments supplied by the caller at frame creation.
    parameters: Vec<Value>,
    /// Immutable binding values private to this particular call frame.
    locals: Vec<Option<Value>>,
}

/// Pops only values produced by the currently executing frame.
/// This frame boundary is the key guard that stops a malformed callee from
/// consuming a caller's operands.
fn pop_current_value<'v>(
    values: &'v mut Vec<Value>,
    frames: &[CallFrame],
    operation: &'static str,
    span: Span,
) -> Result<Value, RuntimeError> {
    let boundary = frames
        .last()
        .map(|frame| frame.stack_base)
        .unwrap_or_default();
    if values.len() <= boundary {
        return Err(RuntimeError::StackUnderflow { operation, span });
    }
    Ok(values.pop().expect("length checked above"))
}

/// Removes one String from the current frame only (standard-library shape).
fn pop_stdlib_string(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    function: &'static str,
    span: Span,
) -> Result<String, RuntimeError> {
    match pop_current_value(values, frames, function, span)? {
        Value::String(value) => Ok(value),
        invalid => Err(RuntimeError::StdlibValueType {
            function,
            found: invalid.type_name(),
            span,
        }),
    }
}

/// Removes two Strings from the current frame, returning them in source order.
fn pop_stdlib_string_pair(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    function: &'static str,
    span: Span,
) -> Result<(String, String), RuntimeError> {
    let right = pop_stdlib_string(values, frames, function, span)?;
    let left = pop_stdlib_string(values, frames, function, span)?;
    Ok((left, right))
}

/// Removes one signed integer from the current frame only.
///
/// Integer opcodes keep their own malformed-bytecode diagnostic instead of
/// reusing a stdlib or conditional error. That makes producer mistakes and
/// checked-arithmetic failures distinguishable to the CLI while preserving the
/// original instruction span.
fn pop_float(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    span: Span,
) -> Result<lyi_hir::FiniteFloat, RuntimeError> {
    match pop_current_value(values, frames, "Float", span)? {
        Value::Float(value) => Ok(value),
        invalid => Err(RuntimeError::PreludeValueType {
            function: "Float",
            expected: "Float",
            found: invalid.type_name(),
            span,
        }),
    }
}

fn pop_int(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    operation: &'static str,
    span: Span,
) -> Result<i64, RuntimeError> {
    match pop_current_value(values, frames, operation, span)? {
        Value::Int(value) => Ok(value),
        invalid => Err(RuntimeError::IntegerValueType {
            operation,
            found: invalid.type_name(),
            span,
        }),
    }
}

/// Removes two Ints from the current frame, returning them in source order.
fn pop_int_pair(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    operation: &'static str,
    span: Span,
) -> Result<(i64, i64), RuntimeError> {
    let right = pop_int(values, frames, operation, span)?;
    let left = pop_int(values, frames, operation, span)?;
    Ok((left, right))
}

/// Removes one Int for a core-prelude operation (`LYI5018` on mismatch).
fn pop_prelude_int(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    function: &'static str,
    span: Span,
) -> Result<i64, RuntimeError> {
    match pop_current_value(values, frames, function, span)? {
        Value::Int(value) => Ok(value),
        invalid => Err(RuntimeError::PreludeValueType {
            function,
            expected: "Int",
            found: invalid.type_name(),
            span,
        }),
    }
}

/// Removes two Ints for a core-prelude operation, in source order.
fn pop_prelude_int_pair(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    function: &'static str,
    span: Span,
) -> Result<(i64, i64), RuntimeError> {
    let right = pop_prelude_int(values, frames, function, span)?;
    let left = pop_prelude_int(values, frames, function, span)?;
    Ok((left, right))
}

/// Removes one fixed `OptionInt` for a core-prelude operation.
fn pop_prelude_option(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    function: &'static str,
    span: Span,
) -> Result<OptionInt, RuntimeError> {
    match pop_current_value(values, frames, function, span)? {
        Value::OptionInt(container) => Ok(container),
        invalid => Err(RuntimeError::PreludeValueType {
            function,
            expected: "OptionInt",
            found: invalid.type_name(),
            span,
        }),
    }
}

/// Removes one fixed `ResultInt` for a core-prelude operation.
fn pop_prelude_result(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    function: &'static str,
    span: Span,
) -> Result<ResultInt, RuntimeError> {
    match pop_current_value(values, frames, function, span)? {
        Value::ResultInt(result) => Ok(result),
        invalid => Err(RuntimeError::PreludeValueType {
            function,
            expected: "ResultInt",
            found: invalid.type_name(),
            span,
        }),
    }
}

/// Removes one fixed `ResultInt` for the `try` propagation instruction.
fn pop_result_int(
    values: &mut Vec<Value>,
    frames: &[CallFrame],
    operation: &'static str,
    span: Span,
) -> Result<ResultInt, RuntimeError> {
    match pop_current_value(values, frames, operation, span)? {
        Value::ResultInt(result) => Ok(result),
        invalid => Err(RuntimeError::PreludeValueType {
            function: operation,
            expected: "ResultInt",
            found: invalid.type_name(),
            span,
        }),
    }
}

/// Pops the current frame, hands `value` back to the caller's stack, and
/// reports whether the whole program has finished.
fn return_current_value_to_caller(
    values: &mut Vec<Value>,
    frames: &mut Vec<CallFrame>,
    value: Value,
) -> Option<Value> {
    let frame = frames.pop()?;
    values.truncate(frame.stack_base);
    if frames.is_empty() {
        return Some(value);
    }
    values.push(value);
    None
}

/// Enforces the in-function branch-target contract (forward or backward).
fn validate_branch_target(
    function: FunctionId,
    instruction: usize,
    target: usize,
    instruction_count: usize,
    span: Span,
) -> Result<(), RuntimeError> {
    if target < instruction_count {
        // Since the shared v9 evolution a target may sit at or below the
        // current instruction so structured loops can re-run their condition.
        // Bounds stay checked.
        return Ok(());
    }
    Err(RuntimeError::InvalidBranchTarget {
        function,
        instruction,
        target,
        instruction_count,
        span,
    })
}

/// Convenience entry point using the default VM configuration.
pub fn run(program: &BytecodeProgram) -> Result<VmExecution, RuntimeError> {
    Vm::default().run(program)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_bytecode::{BytecodeFunction, FunctionId, Instruction};
    use lyi_diagnostics::SourceId;

    fn span() -> Span {
        Span::empty(SourceId::new(0), 0)
    }

    fn function(name: &str, instructions: Vec<Instruction>) -> BytecodeFunction {
        BytecodeFunction::new(name, span(), instructions)
    }

    fn function_with_arity(
        name: &str,
        arity: usize,
        instructions: Vec<Instruction>,
    ) -> BytecodeFunction {
        BytecodeFunction::with_arity(name, span(), arity, instructions)
    }

    #[test]
    fn prints_hello_world_from_two_frames() {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![
                function(
                    "main",
                    vec![
                        Instruction::ConstString {
                            value: "hello".to_owned(),
                            span: span(),
                        },
                        Instruction::Call {
                            target: FunctionId::new(1),
                            argc: 1,
                            span: span(),
                        },
                        Instruction::Return { span: span() },
                    ],
                ),
                function_with_arity(
                    "append_world",
                    1,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::ConstString {
                            value: " world".to_owned(),
                            span: span(),
                        },
                        Instruction::StringConcat { span: span() },
                        Instruction::Println { span: span() },
                        Instruction::Return { span: span() },
                    ],
                ),
            ],
        );
        assert!(program.validate().is_ok());

        let execution = run(&program).expect("program executes");
        assert_eq!(execution.stdout, "hello world\n");
        assert_eq!(execution.return_value, None);
    }

    #[test]
    fn checked_arithmetic_never_wraps_or_panics() {
        let min_int = Instruction::ConstInt {
            value: i64::MIN,
            span: span(),
        };
        let negate = Instruction::IntNeg { span: span() };
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![min_int, negate, Instruction::Return { span: span() }],
            )],
        );
        let error = run(&program).expect_err("checked negation of i64::MIN fails");
        assert_eq!(error.code(), "LYI5017");
        assert_eq!(error.span(), Some(span()));

        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstInt {
                        value: 1,
                        span: span(),
                    },
                    Instruction::ConstInt {
                        value: 0,
                        span: span(),
                    },
                    Instruction::IntDivide { span: span() },
                    Instruction::Pop { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("division by zero fails");
        assert_eq!(error.code(), "LYI5017");
    }

    #[test]
    fn assertions_stop_execution_with_stable_codes() {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstBool {
                        value: false,
                        span: span(),
                    },
                    Instruction::Assert { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("false assertion fails");
        assert_eq!(error.code(), "LYI5007");

        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstString {
                        value: "not bool".to_owned(),
                        span: span(),
                    },
                    Instruction::Assert { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("non-Bool assertion is malformed");
        assert_eq!(error.code(), "LYI5008");
    }

    #[test]
    fn recursion_is_bounded_by_the_call_depth_limit() {
        // Entry must be zero-parameter; the recursion happens in a callee.
        let recurse_body = vec![
            Instruction::ConstInt {
                value: 0,
                span: span(),
            },
            Instruction::Call {
                target: FunctionId::new(1),
                argc: 1,
                span: span(),
            },
            Instruction::Return { span: span() },
        ];
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![
                function(
                    "main",
                    vec![
                        Instruction::ConstInt {
                            value: 0,
                            span: span(),
                        },
                        Instruction::Call {
                            target: FunctionId::new(1),
                            argc: 1,
                            span: span(),
                        },
                        Instruction::Return { span: span() },
                    ],
                ),
                function_with_arity("recurse", 1, recurse_body),
            ],
        );
        let error = run(&program).expect_err("infinite recursion must stop");
        assert_eq!(error.code(), "LYI5006");
    }

    #[test]
    fn loops_execute_through_backward_branches() {
        // i = 0; total = 0; while i < 3 { total += 1; i += 1 }; print total
        // Slots: 0 = i, 1 = total
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![BytecodeFunction::with_arity_and_locals(
                "count",
                span(),
                0,
                2,
                vec![
                    Instruction::ConstInt {
                        value: 0,
                        span: span(),
                    },
                    Instruction::StoreLocal {
                        index: 0,
                        span: span(),
                    },
                    Instruction::ConstInt {
                        value: 0,
                        span: span(),
                    },
                    Instruction::StoreLocal {
                        index: 1,
                        span: span(),
                    },
                    // loop_start = 4: load i, const 3, less
                    Instruction::LoadLocal {
                        index: 0,
                        span: span(),
                    },
                    Instruction::ConstInt {
                        value: 3,
                        span: span(),
                    },
                    Instruction::IntLess { span: span() },
                    // false_jump = 7; exit lands at instruction 17
                    Instruction::JumpIfFalse {
                        target: 17,
                        span: span(),
                    },
                    // body: total = total + 1
                    Instruction::LoadLocal {
                        index: 1,
                        span: span(),
                    },
                    Instruction::ConstInt {
                        value: 1,
                        span: span(),
                    },
                    Instruction::IntAdd { span: span() },
                    Instruction::StoreLocal {
                        index: 1,
                        span: span(),
                    },
                    // i = i + 1
                    Instruction::LoadLocal {
                        index: 0,
                        span: span(),
                    },
                    Instruction::ConstInt {
                        value: 1,
                        span: span(),
                    },
                    Instruction::IntAdd { span: span() },
                    Instruction::StoreLocal {
                        index: 0,
                        span: span(),
                    },
                    // backward jump to loop_start
                    Instruction::Jump {
                        target: 4,
                        span: span(),
                    },
                    // exit = 18: print total
                    Instruction::LoadLocal {
                        index: 1,
                        span: span(),
                    },
                    Instruction::Println { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let execution = run(&program).expect("loop terminates");
        assert_eq!(execution.stdout, "3\n");
    }

    #[test]
    fn run_function_calls_named_functions_with_arguments() {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![
                function("main", vec![Instruction::Return { span: span() }]),
                function_with_arity(
                    "double",
                    1,
                    vec![
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::LoadParam {
                            index: 0,
                            span: span(),
                        },
                        Instruction::IntAdd { span: span() },
                        Instruction::ReturnValue { span: span() },
                    ],
                ),
            ],
        );
        let vm = Vm::default();

        let doubled = vm
            .run_function(&program, "double", &[Value::Int(21)])
            .expect("named call must execute");
        assert_eq!(doubled.stdout, "");
        assert_eq!(doubled.return_value, Some(Value::Int(42)));

        assert!(matches!(
            vm.run_function(&program, "missing", &[]),
            Err(RuntimeError::FunctionNotFound { .. })
        ));
        assert!(matches!(
            vm.run_function(&program, "double", &[]),
            Err(RuntimeError::InvalidCallArity {
                expected: 1,
                found: 0,
                ..
            })
        ));
    }

    #[test]
    fn reports_stable_branch_target_and_condition_type_failures() {
        let branch_span = Span::new(SourceId::new(15), 4, 18);
        let invalid_target = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![Instruction::Jump {
                    target: 1,
                    span: branch_span,
                }],
            )],
        );
        let target_error = run(&invalid_target).expect_err("out-of-range Jump must fail");
        assert_eq!(target_error.code(), "LYI5014");
        assert_eq!(target_error.span(), Some(branch_span));
        assert_eq!(
            target_error.to_string(),
            "LYI5014: function 0 instruction 0 branches to 1, but targets must stay within the function's instruction count 1"
        );

        // Since the shared v9 evolution a backward branch is the documented
        // loop shape and must execute: this self-targeting JumpIfFalse loops
        // on a false constant, so the program finishes only when the condition
        // stops being false.
        let backward_loop = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstBool {
                        value: true,
                        span: branch_span,
                    },
                    Instruction::JumpIfFalse {
                        target: 0,
                        span: branch_span,
                    },
                    Instruction::ConstString {
                        value: "after loop".to_owned(),
                        span: branch_span,
                    },
                    Instruction::Println { span: branch_span },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let executed = run(&backward_loop).expect("backward branch must execute");
        assert_eq!(executed.stdout, "after loop\n");

        let non_bool_condition = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstString {
                        value: "not bool".to_owned(),
                        span: branch_span,
                    },
                    Instruction::JumpIfFalse {
                        target: 3,
                        span: branch_span,
                    },
                    Instruction::ConstString {
                        value: "then".to_owned(),
                        span: branch_span,
                    },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let condition_error = run(&non_bool_condition).expect_err("String condition fails");
        assert_eq!(condition_error.code(), "LYI5015");
        assert_eq!(condition_error.span(), Some(branch_span));
    }

    #[test]
    fn malformed_operands_yield_spanned_stdlib_and_prelude_codes() {
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstInt {
                        value: 7,
                        span: span(),
                    },
                    Instruction::StringIsEmpty { span: span() },
                    Instruction::Pop { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("Int operand for StringIsEmpty fails");
        assert_eq!(error.code(), "LYI5011");

        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstString {
                        value: "x".to_owned(),
                        span: span(),
                    },
                    Instruction::OptionSomeInt { span: span() },
                    Instruction::Pop { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("String operand for OptionSomeInt fails");
        assert_eq!(error.code(), "LYI5018");
    }

    #[test]
    fn character_operations_respect_bounds_and_scalar_validity() {
        // string_char_at("ab", 5) -> LYI5019
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstString {
                        value: "ab".to_owned(),
                        span: span(),
                    },
                    Instruction::ConstInt {
                        value: 5,
                        span: span(),
                    },
                    Instruction::StringCharAt { span: span() },
                    Instruction::Pop { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("out-of-range index fails");
        assert_eq!(error.code(), "LYI5019");

        // string_from_char(0xD800) -> LYI5020
        let program = BytecodeProgram::new(
            FunctionId::new(0),
            vec![function(
                "main",
                vec![
                    Instruction::ConstInt {
                        value: 0xD800,
                        span: span(),
                    },
                    Instruction::StringFromChar { span: span() },
                    Instruction::Pop { span: span() },
                    Instruction::Return { span: span() },
                ],
            )],
        );
        let error = run(&program).expect_err("surrogate scalar fails");
        assert_eq!(error.code(), "LYI5020");
    }
}
