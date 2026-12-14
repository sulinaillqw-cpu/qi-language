#![forbid(unsafe_code)]

//! Typed high-level IR shared by semantic analysis and bytecode lowering.
//!
//! This crate deliberately depends only on source spans. It keeps resolved
//! identities and expression types after parsing, so bytecode and VM layers do
//! not need AST ownership or name-resolution state. It is publicly
//! constructible for semantic producers (the Jin frontend and the qi
//! frontend); lowering validates the structural contract before emitting
//! instructions.

pub mod schema;
pub use lyi_stdlib::{
    FiniteFloat, FloatError, CODEC_BASE64URL_DECODE_NAME, CODEC_BASE64URL_ENCODE_NAME,
    CODEC_HEX_TO_BASE64URL_NAME, CRYPTO_CONSTANT_TIME_EQ_NAME, CRYPTO_HMAC_SHA256_NAME,
    CRYPTO_SHA256_NAME, FLOAT_FROM_STRING_NAME, FLOAT_TO_INT_NAME, FLOAT_TO_STRING_NAME,
    INT_TO_FLOAT_NAME, JSON_QUERY_NATIVE_NAME, NET_INSPECT_NATIVE_NAME, PATTERN_EXEC_NATIVE_NAME,
    STRING_INDEX_OF_NAME, STRING_SLICE_CHARS_NAME, STRING_TO_LOWER_ASCII_NAME,
    STRING_TO_UPPER_ASCII_NAME, STRING_TRIM_ASCII_NAME,
};

use std::fmt;

pub use lyi_diagnostics::Span;
use lyi_stdlib::{
    INT_FROM_STRING_NAME, INT_TO_STRING_NAME, PATH_IS_ABSOLUTE_NAME, STRING_CHAR_AT_NAME,
    STRING_CONCAT_NAME, STRING_CONTAINS_NAME, STRING_EQUALS_NAME, STRING_FROM_CHAR_NAME,
    STRING_IS_EMPTY_NAME, STRING_LENGTH_NAME, STRING_WITH_CHAR_AT_NAME,
};
use schema::{ListTypeId, Schema, SchemaTypeId};

// The error-propagation surface stays monomorphic by design. These names live
// with Typed IR (rather than a generic user-defined enum registry) so sema
// and lowering share one closed, auditable contract.
pub const OPTION_SOME_INT_NAME: &str = "option_some_int";
pub const OPTION_NONE_INT_NAME: &str = "option_none_int";
pub const OPTION_UNWRAP_OR_INT_NAME: &str = "option_unwrap_or_int";
pub const OPTION_IS_SOME_INT_NAME: &str = "option_is_some_int";
pub const RESULT_OK_INT_NAME: &str = "result_ok_int";
pub const RESULT_ERR_INT_NAME: &str = "result_err_int";
pub const RESULT_UNWRAP_OR_INT_NAME: &str = "result_unwrap_or_int";
pub const RESULT_IS_OK_INT_NAME: &str = "result_is_ok_int";
pub const RESULT_ERROR_OR_INT_NAME: &str = "result_error_or_int";
pub const INT_CHECKED_DIVIDE_NAME: &str = "int_checked_divide";
/// Source-level name for the single host-input operation. Unlike the pure
/// prelude functions, `read_line` consumes process state, so its behavior is
/// documented as an explicit effect at the VM instruction, never in
/// `lyi_stdlib` itself.
pub const INPUT_LINE_NAME: &str = "read_line";

/// Stable semantic identity for one project module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ModuleId(u32);

impl ModuleId {
    /// Creates an ID at the semantic-analysis storage boundary.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the opaque numeric identity for diagnostics or serialization.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Stable semantic identity for one resolved function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FunctionId(u32);

impl FunctionId {
    /// Creates an ID at the semantic-analysis storage boundary.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the opaque numeric identity for diagnostics or serialization.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for FunctionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Stable function-local identity for one parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParameterId(u32);

impl ParameterId {
    /// Creates an ID at the semantic-analysis storage boundary.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the opaque numeric identity for bytecode local-slot lowering.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for ParameterId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Stable function-local identity for one immutable `let` binding.
///
/// This identity is deliberately separate from [`ParameterId`]. Backends may
/// map parameters and local bindings to one contiguous frame, but typed HIR
/// retains their source-level roles until lowering validates that mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalId(u32);

impl LocalId {
    /// Creates an ID at the semantic-analysis local-binding boundary.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the opaque function-local identity for bytecode slot lowering.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

impl fmt::Display for LocalId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Minimal statically known value type.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Type {
    /// No value; function and builtin call result.
    Unit,
    /// Immutable UTF-8 text value.
    String,
    /// Boolean truth value.
    Bool,
    /// Signed fixed-width 64-bit integer value.
    Int,
    /// Finite IEEE-754 binary64 numeric value.
    Float,
    /// Fixed first-order optional signed 64-bit integer value.
    ///
    /// This is deliberately not a generic `Option<T>` language type. The
    /// public source contract stays closed while preserving a clear extension
    /// point for a later algebraic-data-type design.
    OptionInt,
    /// Fixed first-order checked integer result value.
    ///
    /// `ResultInt` carries either an `Int` or a String error with construction
    /// provenance. It is likewise deliberately not generic.
    ResultInt,
    /// A nominal declaration belonging to one validated schema instance.
    Named(SchemaTypeId),
    /// A schema-bound callable signature with an immutable capture environment.
    Function(SchemaTypeId),
    /// An immutable List identity belonging to one validated schema.
    List(ListTypeId),
    /// Shared v17: opaque read-only non-escaping byte slice view (`BytesView`).
    /// Never exposes raw pointers in source or bytecode, cannot be stored in
    /// structs/enums/lists/closures, and cannot be returned from functions.
    BytesView,
}

impl Type {
    /// Stable lower-case type name used by diagnostics and future metadata.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Unit => "Unit",
            Self::String => "String",
            Self::Bool => "Bool",
            Self::Int => "Int",
            Self::Float => "Float",
            Self::OptionInt => "OptionInt",
            Self::ResultInt => "ResultInt",
            Self::Named(_) => "Named",
            Self::Function(_) => "Function",
            Self::List(_) => "List",
            Self::BytesView => "BytesView",
        }
    }
}

/// Shared v17: typed kind tag for one entry in Section 5 (`.rodata_tbl`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum RodataTableKind {
    /// Generic little-endian `u32` constant table (`kind = 1`).
    U32Array = 1,
    /// Compile-time built & verified Byte-Class Compressed Aho-Corasick DFA (`kind = 2`).
    ///
    /// Exact little-endian byte layout (`len == 784 + 2 * (num_states << stride_shift)`):
    /// - `[0..4)`     `num_states: u32` (`1..=32767`)
    /// - `[4..8)`     `stride_shift: u32` (`0..=8`, `stride = 1 << stride_shift`)
    /// - `[8..12)`    `flags: u32` (`bit 0 = root_accept`; bits `1..31` must be `0`)
    /// - `[12..16)`   `reserved: u32` (must be `0`)
    /// - `[16..272)`  `byte_classes: [u8; 256]` (each entry `< (1 << stride_shift)`)
    /// - `[272..784)` `root_next: [u16; 256]` (LE `u16`; bit 15 `0x8000` = accept, low 15 bits `< num_states`)
    /// - `[784..)`    `trans: [u16; num_states << stride_shift]` (LE `u16`; bit 15 = accept, low 15 bits `< num_states`)
    AcDfaV1 = 2,
}

impl RodataTableKind {
    pub const fn from_tag(tag: u8) -> Option<Self> {
        match tag {
            1 => Some(Self::U32Array),
            2 => Some(Self::AcDfaV1),
            _ => None,
        }
    }
}

/// Validation failure for one `.rodata_tbl` constant table entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RodataValidationError {
    MisalignedLength,
    TooLarge,
    InvalidAcHeader,
    AcLengthMismatch,
    AcByteClassOutOfRange,
    AcStateOutOfRange,
}

/// Maximum byte size of a single `.rodata_tbl` entry (4 MiB).
pub const MAX_RODATA_TABLE_BYTES: usize = 4 * 1024 * 1024;
/// Byte offset of `[byte_classes; 256]` inside an `AcDfaV1` `.rodata_tbl` payload.
pub const AC_DFA_V1_HEADER_BYTES: usize = 16;
/// Byte offset of `[root_next; 256]` inside an `AcDfaV1` `.rodata_tbl` payload.
pub const AC_DFA_V1_ROOT_NEXT_OFFSET: usize = 16 + 256;
/// Byte offset of `trans` inside an `AcDfaV1` `.rodata_tbl` payload.
pub const AC_DFA_V1_TRANS_OFFSET: usize = 16 + 256 + 512;

/// One immutable constant table stored in `.lybc v17` Section 5 (`.rodata_tbl`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RodataTable {
    pub kind: RodataTableKind,
    /// Little-endian payload bytes (length is always a multiple of 4).
    pub data: Vec<u8>,
}

impl RodataTable {
    /// Builds a generic `U32Array` `.rodata_tbl` entry from `u32` words.
    pub fn from_u32_slice(words: &[u32]) -> Self {
        let mut data = Vec::with_capacity(words.len() * 4);
        for &w in words {
            data.extend_from_slice(&w.to_le_bytes());
        }
        Self {
            kind: RodataTableKind::U32Array,
            data,
        }
    }

    /// Builds an `AcDfaV1` `.rodata_tbl` entry from a compiled `lyi_stdlib::CompactAcDfa`.
    pub fn from_compact_ac_dfa(dfa: &lyi_stdlib::CompactAcDfa) -> Self {
        let body = dfa.to_rodata_bytes();
        let mut data = Vec::with_capacity(AC_DFA_V1_HEADER_BYTES + body.len() + 2);
        data.extend_from_slice(&(dfa.num_states as u32).to_le_bytes());
        data.extend_from_slice(&(dfa.stride_shift as u32).to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&body);
        debug_assert!(body.len() % 2 == 0);
        if data.len() % 4 != 0 {
            data.extend_from_slice(&[0u8; 2]);
        }
        Self {
            kind: RodataTableKind::AcDfaV1,
            data,
        }
    }

    /// Compiles UTF-8 literal patterns into a validated `AcDfaV1` `.rodata_tbl` entry.
    pub fn compile_ac_dfa(patterns: &[&str], ignore_case: bool) -> Result<Self, String> {
        let ac = lyi_stdlib::ByteClassAhoCorasick::compile(patterns, ignore_case)?;
        let compact = ac
            .export_compact_dfa(MAX_RODATA_TABLE_BYTES - AC_DFA_V1_HEADER_BYTES)
            .ok_or_else(|| "Aho-Corasick DFA exceeds compact 15-bit state/size limit".to_owned())?;
        let table = Self::from_compact_ac_dfa(&compact);
        table
            .validate()
            .map_err(|err| format!("invalid compiled AcDfaV1 table: {err:?}"))?;
        Ok(table)
    }

    /// Number of little-endian `u32` words readable via `LoadRodataU32`.
    #[inline]
    pub fn u32_len(&self) -> usize {
        self.data.len() / 4
    }

    /// Checked read of one little-endian `u32` word.
    #[inline]
    pub fn read_u32(&self, index: usize) -> Option<u32> {
        let off = index.checked_mul(4)?;
        let slice = self.data.get(off..off + 4)?;
        Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    /// Parses the 16-byte header of an `AcDfaV1` table:
    /// `(num_states, stride_shift, root_accept)`.
    #[inline]
    pub fn ac_dfa_header(&self) -> Option<(usize, u32, bool)> {
        if self.kind != RodataTableKind::AcDfaV1 || self.data.len() < AC_DFA_V1_TRANS_OFFSET {
            return None;
        }
        let num_states = u32::from_le_bytes(self.data[0..4].try_into().ok()?) as usize;
        let stride_shift = u32::from_le_bytes(self.data[4..8].try_into().ok()?);
        let flags = u32::from_le_bytes(self.data[8..12].try_into().ok()?);
        let reserved = u32::from_le_bytes(self.data[12..16].try_into().ok()?);
        if num_states == 0 || num_states > 32_767 || stride_shift > 8 || (flags & !1) != 0 || reserved != 0 {
            return None;
        }
        Some((num_states, stride_shift, (flags & 1) != 0))
    }

    /// Raw `[byte_classes: 256B][root_next: 512B][trans: u16 << stride_shift]` bytes
    /// suitable for 64B-aligned copy directly into W^X `RX` JIT `.rodata`.
    #[inline]
    pub fn ac_dfa_body(&self) -> Option<&[u8]> {
        let (num_states, stride_shift, _) = self.ac_dfa_header()?;
        let body_len = 256usize
            .checked_add(512)?
            .checked_add(num_states.checked_shl(stride_shift)?.checked_mul(2)?)?;
        self.data.get(AC_DFA_V1_HEADER_BYTES..AC_DFA_V1_HEADER_BYTES + body_len)
    }

    /// Validates all structural and state-bound invariants so neither `lyi_vm`
    /// nor `qi_jit` can ever observe an out-of-range DFA state transition.
    pub fn validate(&self) -> Result<(), RodataValidationError> {
        if self.data.len() > MAX_RODATA_TABLE_BYTES {
            return Err(RodataValidationError::TooLarge);
        }
        if self.data.len() % 4 != 0 {
            return Err(RodataValidationError::MisalignedLength);
        }
        match self.kind {
            RodataTableKind::U32Array => Ok(()),
            RodataTableKind::AcDfaV1 => {
                let (num_states, stride_shift, _) = self
                    .ac_dfa_header()
                    .ok_or(RodataValidationError::InvalidAcHeader)?;
                let trans_entries = num_states
                    .checked_shl(stride_shift)
                    .ok_or(RodataValidationError::InvalidAcHeader)?;
                let raw_len = AC_DFA_V1_TRANS_OFFSET
                    .checked_add(
                        trans_entries
                            .checked_mul(2)
                            .ok_or(RodataValidationError::InvalidAcHeader)?,
                    )
                    .ok_or(RodataValidationError::InvalidAcHeader)?;
                let padded_len = (raw_len + 3) & !3;
                if self.data.len() != padded_len {
                    return Err(RodataValidationError::AcLengthMismatch);
                }
                if padded_len > raw_len
                    && self.data[raw_len..padded_len].iter().any(|&b| b != 0)
                {
                    return Err(RodataValidationError::AcLengthMismatch);
                }
                let stride = 1usize << stride_shift;
                for &cls in &self.data[AC_DFA_V1_HEADER_BYTES..AC_DFA_V1_ROOT_NEXT_OFFSET] {
                    if (cls as usize) >= stride {
                        return Err(RodataValidationError::AcByteClassOutOfRange);
                    }
                }
                for chunk in self.data[AC_DFA_V1_ROOT_NEXT_OFFSET..raw_len].chunks_exact(2) {
                    let entry = u16::from_le_bytes([chunk[0], chunk[1]]);
                    if ((entry & 0x7FFF) as usize) >= num_states {
                        return Err(RodataValidationError::AcStateOutOfRange);
                    }
                }
                Ok(())
            }
        }
    }
}

impl fmt::Display for Type {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// Runtime builtin functions admitted by the semantic boundary.
///
/// These operations are implemented directly by the VM and are intentionally
/// distinct from the host-independent standard-library prelude below.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Builtin {
    /// Writes a value without a trailing line break.
    Print,
    /// Writes a value followed by one line break.
    Println,
    /// Stops execution when its boolean argument is false.
    Assert,
}

impl Builtin {
    /// Stable source-level builtin name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Print => "print",
            Self::Println => "println",
            Self::Assert => "assert",
        }
    }

    /// Builtins accept exactly one argument.
    pub const fn arity(self) -> usize {
        1
    }

    /// Returns whether this builtin accepts a statically known argument type.
    ///
    /// Semantic analysis and bytecode lowering share this rule so malformed
    /// manually-constructed typed IR cannot weaken the source-level contract.
    pub const fn accepts_argument_type(self, ty: &Type) -> bool {
        match self {
            Self::Print | Self::Println => {
                matches!(ty, Type::String | Type::Bool | Type::Int | Type::Float)
            }
            Self::Assert => matches!(ty, Type::Bool),
        }
    }

    /// Stable human-readable argument requirement used by diagnostics.
    pub const fn expected_argument_types(self) -> &'static str {
        match self {
            Self::Print | Self::Println => "String, Bool, or Int",
            Self::Assert => "Bool",
        }
    }
}

/// One unary operation whose source operand and result are statically known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnaryOperator {
    /// Checked signed integer negation.
    Negate,
    FloatNegate,
}

impl UnaryOperator {
    /// Source-facing spelling retained for stable semantic diagnostics.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Negate | Self::FloatNegate => "-",
        }
    }

    /// Static type required by the sole operand.
    pub const fn operand_type(self) -> Type {
        match self {
            Self::Negate => Type::Int,
            Self::FloatNegate => Type::Float,
        }
    }

    /// Static result type after the operation succeeds.
    pub const fn result_type(self) -> Type {
        match self {
            Self::Negate => Type::Int,
            Self::FloatNegate => Type::Float,
        }
    }
}

/// One binary operation whose source operands and result are statically known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BinaryOperator {
    FloatMultiply,
    FloatDivide,
    FloatAdd,
    FloatSubtract,
    FloatLessThan,
    FloatLessOrEqual,
    FloatGreaterThan,
    FloatGreaterOrEqual,
    FloatEqual,
    FloatNotEqual,
    /// Checked signed integer multiplication.
    Multiply,
    /// Checked signed integer division.
    Divide,
    /// Checked signed integer addition.
    Add,
    /// Checked signed integer subtraction.
    Subtract,
    /// Bitwise signed 64-bit AND (`&`).
    BitAnd,
    /// Bitwise signed 64-bit OR (`|`).
    BitOr,
    /// Bitwise signed 64-bit XOR (`^`).
    BitXor,
    /// Checked signed 64-bit shift left (`<<`, shift count in `0..64`).
    ShiftLeft,
    /// Checked signed 64-bit arithmetic shift right (`>>`, shift count in `0..64`).
    ShiftRight,
    /// Signed integer less-than comparison.
    LessThan,
    /// Signed integer less-than-or-equal comparison.
    LessOrEqual,
    /// Signed integer greater-than comparison.
    GreaterThan,
    /// Signed integer greater-than-or-equal comparison.
    GreaterOrEqual,
    /// Signed integer equality comparison.
    Equal,
    /// Signed integer inequality comparison.
    NotEqual,
}

impl BinaryOperator {
    /// Source-facing spelling retained for stable semantic diagnostics.
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::Multiply | Self::FloatMultiply => "*",
            Self::Divide | Self::FloatDivide => "/",
            Self::Add | Self::FloatAdd => "+",
            Self::Subtract | Self::FloatSubtract => "-",
            Self::BitAnd => "&",
            Self::BitOr => "|",
            Self::BitXor => "^",
            Self::ShiftLeft => "<<",
            Self::ShiftRight => ">>",
            Self::LessThan | Self::FloatLessThan => "<",
            Self::LessOrEqual | Self::FloatLessOrEqual => "<=",
            Self::GreaterThan | Self::FloatGreaterThan => ">",
            Self::GreaterOrEqual | Self::FloatGreaterOrEqual => ">=",
            Self::Equal | Self::FloatEqual => "==",
            Self::NotEqual | Self::FloatNotEqual => "!=",
        }
    }

    /// Static type required by both source-ordered operands.
    pub const fn operand_type(self) -> Type {
        match self {
            Self::FloatMultiply
            | Self::FloatDivide
            | Self::FloatAdd
            | Self::FloatSubtract
            | Self::FloatLessThan
            | Self::FloatLessOrEqual
            | Self::FloatGreaterThan
            | Self::FloatGreaterOrEqual
            | Self::FloatEqual
            | Self::FloatNotEqual => Type::Float,
            Self::Multiply
            | Self::Divide
            | Self::Add
            | Self::Subtract
            | Self::BitAnd
            | Self::BitOr
            | Self::BitXor
            | Self::ShiftLeft
            | Self::ShiftRight
            | Self::LessThan
            | Self::LessOrEqual
            | Self::GreaterThan
            | Self::GreaterOrEqual
            | Self::Equal
            | Self::NotEqual => Type::Int,
        }
    }

    /// Static type produced by the operation.
    pub const fn result_type(self) -> Type {
        match self {
            Self::FloatMultiply | Self::FloatDivide | Self::FloatAdd | Self::FloatSubtract => {
                Type::Float
            }
            Self::FloatLessThan
            | Self::FloatLessOrEqual
            | Self::FloatGreaterThan
            | Self::FloatGreaterOrEqual
            | Self::FloatEqual
            | Self::FloatNotEqual => Type::Bool,
            Self::Multiply
            | Self::Divide
            | Self::Add
            | Self::Subtract
            | Self::BitAnd
            | Self::BitOr
            | Self::BitXor
            | Self::ShiftLeft
            | Self::ShiftRight => Type::Int,
            Self::LessThan
            | Self::LessOrEqual
            | Self::GreaterThan
            | Self::GreaterOrEqual
            | Self::Equal
            | Self::NotEqual => Type::Bool,
        }
    }
}

/// Pre-imported host-independent standard-library and core-prelude functions.
///
/// The enum is a typed semantic identity, not a bytecode encoding. Bytecode
/// lowers each case to an explicit operation while the VM delegates its pure
/// behavior to the dependency-free `lyi_stdlib` crate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum StdlibFunction {
    FloatFromString,
    FloatToString,
    IntToFloat,
    FloatToInt,
    /// `string_is_empty(String) -> Bool`.
    StringIsEmpty,
    /// `path_is_absolute(String) -> Bool`.
    PathIsAbsolute,
    /// `string_concat(String, String) -> String`.
    StringConcat,
    /// `string_contains(String, String) -> Bool`.
    StringContains,
    /// `option_some_int(Int) -> OptionInt`.
    OptionSomeInt,
    /// `option_none_int() -> OptionInt`.
    OptionNoneInt,
    /// `option_unwrap_or_int(OptionInt, Int) -> Int`.
    OptionUnwrapOrInt,
    /// `option_is_some_int(OptionInt) -> Bool`.
    OptionIsSomeInt,
    /// `result_ok_int(Int) -> ResultInt`.
    ResultOkInt,
    /// `result_err_int(String) -> ResultInt`.
    ResultErrInt,
    /// `result_unwrap_or_int(ResultInt, Int) -> Int`.
    ResultUnwrapOrInt,
    /// `result_is_ok_int(ResultInt) -> Bool`.
    ResultIsOkInt,
    /// `result_error_or_int(ResultInt, String) -> String`.
    ResultErrorOrInt,
    /// `int_checked_divide(Int, Int) -> ResultInt`.
    IntCheckedDivide,
    /// `string_length(String) -> Int` (character count).
    StringLength,
    /// `string_char_at(String, Int) -> Int` (Unicode scalar value at a
    /// zero-based character index; bounds-checked at runtime).
    StringCharAt,
    /// `string_from_char(Int) -> String` (one-character string from a Unicode
    /// scalar value; validity-checked at runtime).
    StringFromChar,
    /// `string_with_char_at(String, Int, Int) -> String` (replace the
    /// character at a zero-based index; bounds- and validity-checked).
    StringWithCharAt,
    /// `int_from_string(String) -> ResultInt` (strict signed decimal parse).
    IntFromString,
    /// `string_equals(String, String) -> Bool` (exact byte equality).
    StringEquals,
    /// `int_to_string(Int) -> String` (plain decimal rendering).
    IntToString,
    /// `read_line() -> String`. The single host-input prelude entry: it
    /// consumes one line of process stdin and is therefore an effect, not a
    /// pure value operation. EOF yields the empty string.
    InputLine,
    /// `crypto_sha256(String) -> String` (NIST FIPS 180-4 lowercase hex).
    CryptoSha256,
    /// `crypto_hmac_sha256(String, String) -> String` (RFC 2104 lowercase hex).
    CryptoHmacSha256,
    /// `crypto_constant_time_eq(String, String) -> Bool` (fixed-iteration UTF-8 byte equality).
    CryptoConstantTimeEq,
    /// `string_slice_chars(String, Int, Int) -> String` (v15 clamped char slice).
    StringSliceChars,
    /// `string_index_of(String, String, Int) -> Int` (v15 char index search from offset).
    StringIndexOf,
    /// `codec_base64url_encode(String) -> String` (v15 unpadded RFC 4648 Base64URL).
    CodecBase64UrlEncode,
    /// `codec_base64url_decode(String) -> String` (v15 `+<utf8>` / `-<err>` Base64URL decode).
    CodecBase64UrlDecode,
    /// `codec_hex_to_base64url(String) -> String` (v15 `+<b64url>` / `-<err>` hex->Base64URL).
    CodecHexToBase64Url,
    /// `string_to_lower_ascii(String) -> String` (v16 ASCII lowercase).
    StringToLowerAscii,
    /// `string_to_upper_ascii(String) -> String` (v16 ASCII uppercase).
    StringToUpperAscii,
    /// `string_trim_ascii(String) -> String` (v16 ASCII whitespace trim).
    StringTrimAscii,
    /// `pattern_exec_native(String, String, Int) -> String` (v16 cached Thompson NFA regex).
    PatternExecNative,
    /// `json_query_native(String, String, Int, Int) -> String` (v16 strict RFC 8259 JSON query).
    JsonQueryNative,
    /// `net_inspect_native(String, Int) -> String` (v16 strict URL & SSRF egress classifier).
    NetInspectNative,
}

impl StdlibFunction {
    /// Resolves one stable pre-imported source-level name without consulting
    /// filesystem, package, or module state.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            FLOAT_FROM_STRING_NAME => Some(Self::FloatFromString),
            FLOAT_TO_STRING_NAME => Some(Self::FloatToString),
            INT_TO_FLOAT_NAME => Some(Self::IntToFloat),
            FLOAT_TO_INT_NAME => Some(Self::FloatToInt),
            STRING_IS_EMPTY_NAME => Some(Self::StringIsEmpty),
            PATH_IS_ABSOLUTE_NAME => Some(Self::PathIsAbsolute),
            STRING_CONCAT_NAME => Some(Self::StringConcat),
            STRING_CONTAINS_NAME => Some(Self::StringContains),
            OPTION_SOME_INT_NAME => Some(Self::OptionSomeInt),
            OPTION_NONE_INT_NAME => Some(Self::OptionNoneInt),
            OPTION_UNWRAP_OR_INT_NAME => Some(Self::OptionUnwrapOrInt),
            OPTION_IS_SOME_INT_NAME => Some(Self::OptionIsSomeInt),
            RESULT_OK_INT_NAME => Some(Self::ResultOkInt),
            RESULT_ERR_INT_NAME => Some(Self::ResultErrInt),
            RESULT_UNWRAP_OR_INT_NAME => Some(Self::ResultUnwrapOrInt),
            RESULT_IS_OK_INT_NAME => Some(Self::ResultIsOkInt),
            RESULT_ERROR_OR_INT_NAME => Some(Self::ResultErrorOrInt),
            INT_CHECKED_DIVIDE_NAME => Some(Self::IntCheckedDivide),
            STRING_LENGTH_NAME => Some(Self::StringLength),
            STRING_CHAR_AT_NAME => Some(Self::StringCharAt),
            STRING_FROM_CHAR_NAME => Some(Self::StringFromChar),
            STRING_WITH_CHAR_AT_NAME => Some(Self::StringWithCharAt),
            INT_FROM_STRING_NAME => Some(Self::IntFromString),
            STRING_EQUALS_NAME => Some(Self::StringEquals),
            INT_TO_STRING_NAME => Some(Self::IntToString),
            INPUT_LINE_NAME => Some(Self::InputLine),
            CRYPTO_SHA256_NAME => Some(Self::CryptoSha256),
            CRYPTO_HMAC_SHA256_NAME => Some(Self::CryptoHmacSha256),
            CRYPTO_CONSTANT_TIME_EQ_NAME => Some(Self::CryptoConstantTimeEq),
            STRING_SLICE_CHARS_NAME => Some(Self::StringSliceChars),
            STRING_INDEX_OF_NAME => Some(Self::StringIndexOf),
            CODEC_BASE64URL_ENCODE_NAME => Some(Self::CodecBase64UrlEncode),
            CODEC_BASE64URL_DECODE_NAME => Some(Self::CodecBase64UrlDecode),
            CODEC_HEX_TO_BASE64URL_NAME => Some(Self::CodecHexToBase64Url),
            STRING_TO_LOWER_ASCII_NAME => Some(Self::StringToLowerAscii),
            STRING_TO_UPPER_ASCII_NAME => Some(Self::StringToUpperAscii),
            STRING_TRIM_ASCII_NAME => Some(Self::StringTrimAscii),
            PATTERN_EXEC_NATIVE_NAME => Some(Self::PatternExecNative),
            JSON_QUERY_NATIVE_NAME => Some(Self::JsonQueryNative),
            NET_INSPECT_NATIVE_NAME => Some(Self::NetInspectNative),
            _ => None,
        }
    }

    /// Stable pre-imported source-level name.
    pub const fn name(self) -> &'static str {
        match self {
            Self::FloatFromString => FLOAT_FROM_STRING_NAME,
            Self::FloatToString => FLOAT_TO_STRING_NAME,
            Self::IntToFloat => INT_TO_FLOAT_NAME,
            Self::FloatToInt => FLOAT_TO_INT_NAME,
            Self::StringIsEmpty => STRING_IS_EMPTY_NAME,
            Self::PathIsAbsolute => PATH_IS_ABSOLUTE_NAME,
            Self::StringConcat => STRING_CONCAT_NAME,
            Self::StringContains => STRING_CONTAINS_NAME,
            Self::OptionSomeInt => OPTION_SOME_INT_NAME,
            Self::OptionNoneInt => OPTION_NONE_INT_NAME,
            Self::OptionUnwrapOrInt => OPTION_UNWRAP_OR_INT_NAME,
            Self::OptionIsSomeInt => OPTION_IS_SOME_INT_NAME,
            Self::ResultOkInt => RESULT_OK_INT_NAME,
            Self::ResultErrInt => RESULT_ERR_INT_NAME,
            Self::ResultUnwrapOrInt => RESULT_UNWRAP_OR_INT_NAME,
            Self::ResultIsOkInt => RESULT_IS_OK_INT_NAME,
            Self::ResultErrorOrInt => RESULT_ERROR_OR_INT_NAME,
            Self::IntCheckedDivide => INT_CHECKED_DIVIDE_NAME,
            Self::StringLength => STRING_LENGTH_NAME,
            Self::StringCharAt => STRING_CHAR_AT_NAME,
            Self::StringFromChar => STRING_FROM_CHAR_NAME,
            Self::StringWithCharAt => STRING_WITH_CHAR_AT_NAME,
            Self::IntFromString => INT_FROM_STRING_NAME,
            Self::StringEquals => STRING_EQUALS_NAME,
            Self::IntToString => INT_TO_STRING_NAME,
            Self::InputLine => INPUT_LINE_NAME,
            Self::CryptoSha256 => CRYPTO_SHA256_NAME,
            Self::CryptoHmacSha256 => CRYPTO_HMAC_SHA256_NAME,
            Self::CryptoConstantTimeEq => CRYPTO_CONSTANT_TIME_EQ_NAME,
            Self::StringSliceChars => STRING_SLICE_CHARS_NAME,
            Self::StringIndexOf => STRING_INDEX_OF_NAME,
            Self::CodecBase64UrlEncode => CODEC_BASE64URL_ENCODE_NAME,
            Self::CodecBase64UrlDecode => CODEC_BASE64URL_DECODE_NAME,
            Self::CodecHexToBase64Url => CODEC_HEX_TO_BASE64URL_NAME,
            Self::StringToLowerAscii => STRING_TO_LOWER_ASCII_NAME,
            Self::StringToUpperAscii => STRING_TO_UPPER_ASCII_NAME,
            Self::StringTrimAscii => STRING_TRIM_ASCII_NAME,
            Self::PatternExecNative => PATTERN_EXEC_NATIVE_NAME,
            Self::JsonQueryNative => JSON_QUERY_NATIVE_NAME,
            Self::NetInspectNative => NET_INSPECT_NATIVE_NAME,
        }
    }

    /// Number of positional input values required by this prelude function.
    pub const fn arity(self) -> usize {
        match self {
            Self::FloatFromString | Self::FloatToString | Self::IntToFloat | Self::FloatToInt => 1,
            Self::StringIsEmpty | Self::PathIsAbsolute => 1,
            Self::StringConcat | Self::StringContains => 2,
            Self::OptionSomeInt
            | Self::OptionIsSomeInt
            | Self::ResultOkInt
            | Self::ResultErrInt
            | Self::ResultIsOkInt => 1,
            Self::OptionNoneInt | Self::InputLine => 0,
            Self::OptionUnwrapOrInt
            | Self::ResultUnwrapOrInt
            | Self::ResultErrorOrInt
            | Self::IntCheckedDivide => 2,
            Self::StringLength => 1,
            Self::StringCharAt => 2,
            Self::StringFromChar => 1,
            Self::StringWithCharAt => 3,
            Self::IntFromString => 1,
            Self::StringEquals => 2,
            Self::IntToString => 1,
            Self::CryptoSha256
            | Self::CodecBase64UrlEncode
            | Self::CodecBase64UrlDecode
            | Self::CodecHexToBase64Url
            | Self::StringToLowerAscii
            | Self::StringToUpperAscii
            | Self::StringTrimAscii => 1,
            Self::CryptoHmacSha256 | Self::CryptoConstantTimeEq | Self::NetInspectNative => 2,
            Self::StringSliceChars | Self::StringIndexOf | Self::PatternExecNative => 3,
            Self::JsonQueryNative => 4,
        }
    }

    /// Statically known result type for this host-independent prelude call.
    pub const fn return_type(self) -> Type {
        match self {
            Self::FloatFromString | Self::IntToFloat => Type::Float,
            Self::FloatToString => Type::String,
            Self::FloatToInt => Type::Int,
            Self::StringConcat
            | Self::StringFromChar
            | Self::StringWithCharAt
            | Self::InputLine => Type::String,
            Self::StringIsEmpty
            | Self::PathIsAbsolute
            | Self::StringContains
            | Self::OptionIsSomeInt
            | Self::ResultIsOkInt => Type::Bool,
            Self::OptionSomeInt | Self::OptionNoneInt => Type::OptionInt,
            Self::ResultOkInt
            | Self::ResultErrInt
            | Self::IntCheckedDivide
            | Self::IntFromString => Type::ResultInt,
            Self::OptionUnwrapOrInt | Self::ResultUnwrapOrInt => Type::Int,
            Self::ResultErrorOrInt => Type::String,
            Self::StringLength | Self::StringCharAt | Self::StringIndexOf => Type::Int,
            Self::StringEquals => Type::Bool,
            Self::IntToString
            | Self::CryptoSha256
            | Self::CryptoHmacSha256
            | Self::StringSliceChars
            | Self::CodecBase64UrlEncode
            | Self::CodecBase64UrlDecode
            | Self::CodecHexToBase64Url
            | Self::StringToLowerAscii
            | Self::StringToUpperAscii
            | Self::StringTrimAscii
            | Self::PatternExecNative
            | Self::JsonQueryNative
            | Self::NetInspectNative => Type::String,
            Self::CryptoConstantTimeEq => Type::Bool,
        }
    }

    /// Returns the exact type expected at one positional input, when the
    /// index is inside this function's closed signature.
    pub const fn argument_type(self, index: usize) -> Option<Type> {
        match self {
            Self::FloatFromString => {
                if index == 0 {
                    Some(Type::String)
                } else {
                    None
                }
            }
            Self::IntToFloat => {
                if index == 0 {
                    Some(Type::Int)
                } else {
                    None
                }
            }
            Self::FloatToString | Self::FloatToInt => {
                if index == 0 {
                    Some(Type::Float)
                } else {
                    None
                }
            }
            Self::StringIsEmpty | Self::PathIsAbsolute => match index {
                0 => Some(Type::String),
                _ => None,
            },
            Self::StringLength => match index {
                0 => Some(Type::String),
                _ => None,
            },
            Self::StringCharAt => match index {
                0 => Some(Type::String),
                1 => Some(Type::Int),
                _ => None,
            },
            Self::StringFromChar => match index {
                0 => Some(Type::Int),
                _ => None,
            },
            Self::StringWithCharAt => match index {
                0 => Some(Type::String),
                1 => Some(Type::Int),
                2 => Some(Type::Int),
                _ => None,
            },
            Self::IntFromString => match index {
                0 => Some(Type::String),
                _ => None,
            },
            Self::StringEquals => match index {
                0 | 1 => Some(Type::String),
                _ => None,
            },
            Self::IntToString => match index {
                0 => Some(Type::Int),
                _ => None,
            },
            Self::InputLine => None,
            Self::StringConcat | Self::StringContains => match index {
                0 | 1 => Some(Type::String),
                _ => None,
            },
            Self::OptionSomeInt | Self::ResultOkInt => match index {
                0 => Some(Type::Int),
                _ => None,
            },
            Self::OptionNoneInt => None,
            Self::OptionUnwrapOrInt => match index {
                0 => Some(Type::OptionInt),
                1 => Some(Type::Int),
                _ => None,
            },
            Self::OptionIsSomeInt => match index {
                0 => Some(Type::OptionInt),
                _ => None,
            },
            Self::ResultErrInt => match index {
                0 => Some(Type::String),
                _ => None,
            },
            Self::ResultUnwrapOrInt => match index {
                0 => Some(Type::ResultInt),
                1 => Some(Type::Int),
                _ => None,
            },
            Self::ResultIsOkInt => match index {
                0 => Some(Type::ResultInt),
                _ => None,
            },
            Self::ResultErrorOrInt => match index {
                0 => Some(Type::ResultInt),
                1 => Some(Type::String),
                _ => None,
            },
            Self::IntCheckedDivide => match index {
                0 | 1 => Some(Type::Int),
                _ => None,
            },
            Self::CryptoSha256
            | Self::CodecBase64UrlEncode
            | Self::CodecBase64UrlDecode
            | Self::CodecHexToBase64Url
            | Self::StringToLowerAscii
            | Self::StringToUpperAscii
            | Self::StringTrimAscii => match index {
                0 => Some(Type::String),
                _ => None,
            },
            Self::CryptoHmacSha256 | Self::CryptoConstantTimeEq => match index {
                0 | 1 => Some(Type::String),
                _ => None,
            },
            Self::NetInspectNative => match index {
                0 => Some(Type::String),
                1 => Some(Type::Int),
                _ => None,
            },
            Self::StringSliceChars => match index {
                0 => Some(Type::String),
                1 | 2 => Some(Type::Int),
                _ => None,
            },
            Self::StringIndexOf | Self::PatternExecNative => match index {
                0 | 1 => Some(Type::String),
                2 => Some(Type::Int),
                _ => None,
            },
            Self::JsonQueryNative => match index {
                0 | 1 => Some(Type::String),
                2 | 3 => Some(Type::Int),
                _ => None,
            },
        }
    }

    /// Returns whether a particular positional argument matches the fixed
    /// signature. New sema/lowering callers must use this index-aware form;
    /// the prelude has heterogeneous two-argument signatures.
    pub fn accepts_argument_at(self, index: usize, ty: &Type) -> bool {
        matches!(self.argument_type(index), Some(expected) if &expected == ty)
    }

    /// Compatibility helper for the older all-String prelude callers.
    ///
    /// It remains meaningful only for the legacy String-only functions. Newer
    /// producers must call [`Self::accepts_argument_at`] so they cannot accept
    /// a correct type in the wrong argument position.
    pub const fn accepts_argument_type(self, ty: &Type) -> bool {
        matches!(
            self,
            Self::StringIsEmpty | Self::PathIsAbsolute | Self::StringConcat | Self::StringContains
        ) && matches!(ty, Type::String)
    }

    /// Stable human-readable requirement for semantic diagnostics.
    pub const fn expected_argument_types(self) -> &'static str {
        match self {
            Self::FloatFromString => "String",
            Self::IntToFloat => "Int",
            Self::FloatToString | Self::FloatToInt => "Float",
            Self::StringIsEmpty | Self::PathIsAbsolute => "String",
            // Preserve the original diagnostic spelling for historical
            // String-only functions. Their per-position detail remains
            // available through `argument_type`.
            Self::StringConcat | Self::StringContains => "String",
            Self::OptionSomeInt | Self::ResultOkInt => "Int",
            Self::OptionNoneInt => "no arguments",
            Self::OptionUnwrapOrInt => "OptionInt, Int",
            Self::OptionIsSomeInt => "OptionInt",
            Self::ResultErrInt => "String",
            Self::ResultUnwrapOrInt => "ResultInt, Int",
            Self::ResultIsOkInt => "ResultInt",
            Self::ResultErrorOrInt => "ResultInt, String",
            Self::IntCheckedDivide => "Int, Int",
            Self::StringLength => "String",
            Self::StringCharAt => "String, Int",
            Self::StringFromChar => "Int",
            Self::StringWithCharAt => "String, Int, Int",
            Self::IntFromString => "String",
            Self::StringEquals => "String, String",
            Self::IntToString => "Int",
            Self::InputLine => "no arguments",
            Self::CryptoSha256
            | Self::CodecBase64UrlEncode
            | Self::CodecBase64UrlDecode
            | Self::CodecHexToBase64Url
            | Self::StringToLowerAscii
            | Self::StringToUpperAscii
            | Self::StringTrimAscii => "String",
            Self::CryptoHmacSha256 | Self::CryptoConstantTimeEq => "String, String",
            Self::NetInspectNative => "String, Int",
            Self::StringSliceChars => "String, Int, Int",
            Self::StringIndexOf | Self::PatternExecNative => "String, String, Int",
            Self::JsonQueryNative => "String, String, Int, Int",
        }
    }
}

/// Fully resolved target of a typed call expression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CallTarget {
    /// Statically resolved local or imported function.
    Function(FunctionId),
    /// Statically resolved VM runtime builtin operation.
    Builtin(Builtin),
    /// Statically resolved host-independent standard-library prelude operation.
    Stdlib(StdlibFunction),
}

/// Executable, fully typed program used as bytecode input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedProgram {
    /// Required zero-parameter `main` entry function.
    pub entry: FunctionId,
    /// Modules in semantic-analysis order.
    pub modules: Vec<TypedModule>,
    /// Functions in semantic-analysis order.
    pub functions: Vec<TypedFunction>,
    schema: Option<Schema>,
    /// Shared v17: compile-time built read-only constant tables (`.rodata_tbl`).
    rodata_tables: Vec<RodataTable>,
}

impl TypedProgram {
    /// Creates a complete typed program after semantic analysis succeeds.
    pub fn new(
        entry: FunctionId,
        modules: Vec<TypedModule>,
        functions: Vec<TypedFunction>,
    ) -> Self {
        Self {
            entry,
            modules,
            functions,
            schema: None,
            rodata_tables: Vec::new(),
        }
    }

    /// Attaches a validated schema without claiming the editable HIR is valid.
    pub fn with_schema(
        entry: FunctionId,
        modules: Vec<TypedModule>,
        functions: Vec<TypedFunction>,
        schema: Schema,
    ) -> Self {
        Self {
            entry,
            modules,
            functions,
            schema: Some(schema),
            rodata_tables: Vec::new(),
        }
    }

    /// Attaches compile-time read-only constant tables (`.rodata_tbl`, `.lybc v17`).
    pub fn with_rodata_tables(mut self, tables: Vec<RodataTable>) -> Self {
        self.rodata_tables = tables;
        self
    }

    /// Returns the attached read-only constant tables (`.rodata_tbl`).
    pub fn rodata_tables(&self) -> &[RodataTable] {
        &self.rodata_tables
    }

    /// Returns only immutable access to the bound schema.
    pub fn schema(&self) -> Option<&Schema> {
        self.schema.as_ref()
    }

    /// Resolves a real nominal name only through this program's schema.
    pub fn type_name(&self, ty: &Type) -> Result<&str, TypeBindingError> {
        match ty {
            Type::Function(id) => self
                .schema
                .as_ref()
                .ok_or(TypeBindingError::MissingSchema)?
                .function_signature(id)
                .map(|_| "Function")
                .map_err(|_| TypeBindingError::ForeignSchema),
            Type::List(id) => self
                .schema
                .as_ref()
                .ok_or(TypeBindingError::MissingSchema)?
                .list_element(id)
                .map(|_| "List")
                .map_err(|_| TypeBindingError::ForeignSchema),
            Type::Named(id) => self
                .schema
                .as_ref()
                .ok_or(TypeBindingError::MissingSchema)?
                .declaration(id)
                .map(|declaration| declaration.name.as_str())
                .map_err(|_| TypeBindingError::ForeignSchema),
            _ => Ok(ty.name()),
        }
    }

    /// Finds a function by its stable semantic identity.
    pub fn function(&self, id: FunctionId) -> Option<&TypedFunction> {
        self.functions.iter().find(|function| function.id == id)
    }

    /// Finds a module by its stable semantic identity.
    pub fn module(&self, id: ModuleId) -> Option<&TypedModule> {
        self.modules.iter().find(|module| module.id == id)
    }

    /// Returns the typed entry function when the program was built consistently.
    pub fn entry_function(&self) -> Option<&TypedFunction> {
        self.function(self.entry)
    }

    /// Checks the cross-table identities required before a backend consumes
    /// this IR.
    ///
    /// Checks cross-table identities and all nominal type bindings, including
    /// unused metadata and unreachable expressions. Semantic analysis still
    /// owns expression/type correctness. This compatibility entry uses numeric
    /// representational maxima, not a finite resource policy or sandbox.
    pub fn validate(&self) -> Result<(), TypedProgramValidationError> {
        self.validate_with_type_limits(&TypeBindingLimits {
            max_work: u64::MAX,
            max_pending_nodes: usize::MAX,
        })
    }

    /// Adds explicit limits for the iterative type-binding traversal only.
    /// Existing cross-table checks run first and are outside these limits.
    pub fn validate_with_type_limits(
        &self,
        limits: &TypeBindingLimits,
    ) -> Result<(), TypedProgramValidationError> {
        self.validate_structure()?;
        self.validate_type_bindings(limits)
    }

    fn validate_structure(&self) -> Result<(), TypedProgramValidationError> {
        for (index, module) in self.modules.iter().enumerate() {
            if self.modules[..index]
                .iter()
                .any(|candidate| candidate.id == module.id)
            {
                return Err(TypedProgramValidationError::DuplicateModuleId { module: module.id });
            }
        }

        for (index, function) in self.functions.iter().enumerate() {
            if self.functions[..index]
                .iter()
                .any(|candidate| candidate.id == function.id)
            {
                return Err(TypedProgramValidationError::DuplicateFunctionId {
                    function: function.id,
                });
            }
        }

        if self.entry_function().is_none() {
            return Err(TypedProgramValidationError::MissingEntry { entry: self.entry });
        }

        for module in &self.modules {
            for (index, function_id) in module.functions.iter().enumerate() {
                if module.functions[..index].contains(function_id) {
                    return Err(TypedProgramValidationError::DuplicateModuleFunctionId {
                        module: module.id,
                        function: *function_id,
                    });
                }

                let function = self.function(*function_id).ok_or(
                    TypedProgramValidationError::MissingModuleFunction {
                        module: module.id,
                        function: *function_id,
                    },
                )?;
                if function.module != module.id {
                    return Err(TypedProgramValidationError::ModuleFunctionMismatch {
                        module: module.id,
                        function: function.id,
                        declared_module: function.module,
                    });
                }
            }
        }

        for function in &self.functions {
            let module = self.module(function.module).ok_or(
                TypedProgramValidationError::MissingFunctionModule {
                    function: function.id,
                    module: function.module,
                },
            )?;
            if !module.functions.contains(&function.id) {
                return Err(TypedProgramValidationError::FunctionMissingFromModule {
                    function: function.id,
                    module: module.id,
                });
            }
        }

        Ok(())
    }

    fn check_type_binding(
        &self,
        ty: &Type,
        function: FunctionId,
        span: Span,
        traversal: &mut TypeBindingTraversal<'_, '_>,
    ) -> Result<(), TypedProgramValidationError> {
        traversal.charge(1)?;
        self.type_name(ty)
            .map(|_| ())
            .map_err(|error| TypedProgramValidationError::TypeBinding {
                function,
                span,
                error,
            })
    }

    fn validate_type_bindings(
        &self,
        limits: &TypeBindingLimits,
    ) -> Result<(), TypedProgramValidationError> {
        let mut traversal = TypeBindingTraversal::new(limits);
        for function in &self.functions {
            traversal.charge(1)?;
            self.check_type_binding(
                &function.return_type,
                function.id,
                function.span,
                &mut traversal,
            )?;
            for parameter in &function.parameters {
                traversal.charge(1)?;
                self.check_type_binding(
                    &parameter.ty,
                    function.id,
                    parameter.span,
                    &mut traversal,
                )?;
            }
            for local in &function.locals {
                traversal.charge(1)?;
                self.check_type_binding(&local.ty, function.id, local.span, &mut traversal)?;
                if let LocalBindingKind::Pattern { ty, .. } = &local.kind {
                    traversal.charge(1)?;
                    self.check_type_binding(
                        &Type::Named(ty.clone()),
                        function.id,
                        local.span,
                        &mut traversal,
                    )?;
                }
            }
            traversal.push_statements(&function.body)?;
            while let Some(node) = traversal.pop()? {
                traversal.charge(1)?;
                match node {
                    TypeBindingNode::Statement(statement) => match &statement.kind {
                        TypedStmtKind::Expression(expression)
                        | TypedStmtKind::Return(expression)
                        | TypedStmtKind::Let {
                            initializer: expression,
                            ..
                        } => traversal.push(TypeBindingNode::Expression(expression))?,
                        TypedStmtKind::Conditional {
                            condition,
                            then_block,
                            else_block,
                        } => {
                            if let Some(block) = else_block {
                                traversal.push_statements(&block.statements)?;
                            }
                            traversal.push_statements(&then_block.statements)?;
                            traversal.push(TypeBindingNode::Expression(condition))?;
                        }
                        TypedStmtKind::Loop { condition, body } => {
                            traversal.push_statements(&body.statements)?;
                            traversal.push(TypeBindingNode::Expression(condition))?;
                        }
                        TypedStmtKind::Match { scrutinee, arms } => {
                            for arm in arms.iter().rev() {
                                traversal.charge(1)?;
                                traversal.push_statements(&arm.body.statements)?;
                            }
                            traversal.push(TypeBindingNode::Expression(scrutinee))?;
                        }
                        TypedStmtKind::Break
                        | TypedStmtKind::Continue
                        | TypedStmtKind::ReturnUnit => {}
                    },
                    TypeBindingNode::Expression(expression) => {
                        self.check_type_binding(
                            &expression.ty,
                            function.id,
                            expression.span,
                            &mut traversal,
                        )?;
                        match &expression.kind {
                            TypedExprKind::ListFindKey { ty, value, key, .. } => {
                                self.check_type_binding(
                                    &Type::List(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                traversal.push(TypeBindingNode::Expression(key))?;
                                traversal.push(TypeBindingNode::Expression(value))?;
                            }
                            TypedExprKind::Closure { ty, captures, .. } => {
                                self.check_type_binding(
                                    &Type::Function(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                for capture in captures.iter().rev() {
                                    traversal.push(TypeBindingNode::Expression(capture))?;
                                }
                            }
                            TypedExprKind::CallIndirect { callee, arguments } => {
                                for argument in arguments.iter().rev() {
                                    traversal.push(TypeBindingNode::Expression(argument))?;
                                }
                                traversal.push(TypeBindingNode::Expression(callee))?;
                            }
                            TypedExprKind::ListSet {
                                ty,
                                value,
                                index,
                                item,
                            } => {
                                self.check_type_binding(
                                    &Type::List(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                traversal.push(TypeBindingNode::Expression(item))?;
                                traversal.push(TypeBindingNode::Expression(index))?;
                                traversal.push(TypeBindingNode::Expression(value))?;
                            }
                            TypedExprKind::ListRemove { ty, value, index } => {
                                self.check_type_binding(
                                    &Type::List(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                traversal.push(TypeBindingNode::Expression(index))?;
                                traversal.push(TypeBindingNode::Expression(value))?;
                            }
                            TypedExprKind::ListNew { ty }
                            | TypedExprKind::ListLength { ty, .. }
                            | TypedExprKind::ListGet { ty, .. }
                            | TypedExprKind::ListAppend { ty, .. } => {
                                traversal.charge(1)?;
                                self.check_type_binding(
                                    &Type::List(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                match &expression.kind {
                                    TypedExprKind::ListNew { .. } => {}
                                    TypedExprKind::ListLength { value, .. } => {
                                        traversal.push(TypeBindingNode::Expression(value))?
                                    }
                                    TypedExprKind::ListGet { value, index, .. } => {
                                        traversal.push(TypeBindingNode::Expression(index))?;
                                        traversal.push(TypeBindingNode::Expression(value))?;
                                    }
                                    TypedExprKind::ListAppend { value, item, .. } => {
                                        traversal.push(TypeBindingNode::Expression(item))?;
                                        traversal.push(TypeBindingNode::Expression(value))?;
                                    }
                                    _ => unreachable!("matched List operation"),
                                }
                            }
                            TypedExprKind::SystemCall {
                                arguments,
                                result_type,
                                ..
                            } => {
                                self.check_type_binding(
                                    result_type,
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                for argument in arguments.iter().rev() {
                                    traversal.push(TypeBindingNode::Expression(argument))?;
                                }
                            }
                            TypedExprKind::Call { arguments, .. } => {
                                for argument in arguments.iter().rev() {
                                    traversal.push(TypeBindingNode::Expression(argument))?;
                                }
                            }
                            TypedExprKind::Unary { operand, .. } => {
                                traversal.push(TypeBindingNode::Expression(operand))?;
                            }
                            TypedExprKind::Binary { left, right, .. } => {
                                traversal.push(TypeBindingNode::Expression(right))?;
                                traversal.push(TypeBindingNode::Expression(left))?;
                            }
                            TypedExprKind::Try { container } => {
                                traversal.push(TypeBindingNode::Expression(container))?;
                            }
                            TypedExprKind::StructConstruct { ty, fields } => {
                                traversal.charge(1)?;
                                self.check_type_binding(
                                    &Type::Named(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                for field in fields.iter().rev() {
                                    traversal.push(TypeBindingNode::Expression(&field.value))?;
                                }
                            }
                            TypedExprKind::EnumConstruct { ty, payloads, .. } => {
                                traversal.charge(1)?;
                                self.check_type_binding(
                                    &Type::Named(ty.clone()),
                                    function.id,
                                    expression.span,
                                    &mut traversal,
                                )?;
                                for payload in payloads.iter().rev() {
                                    traversal.push(TypeBindingNode::Expression(payload))?;
                                }
                            }
                            TypedExprKind::FieldRead { value, .. } => {
                                traversal.push(TypeBindingNode::Expression(value))?;
                            }
                            TypedExprKind::ViewLen { view }
                            | TypedExprKind::ScanRodataAc { view, .. } => {
                                traversal.push(TypeBindingNode::Expression(view))?;
                            }
                            TypedExprKind::LoadViewU8 { view, index } => {
                                traversal.push(TypeBindingNode::Expression(index))?;
                                traversal.push(TypeBindingNode::Expression(view))?;
                            }
                            TypedExprKind::LoadRodataU32 { index, .. } => {
                                traversal.push(TypeBindingNode::Expression(index))?;
                            }
                            TypedExprKind::String(_)
                            | TypedExprKind::Bool(_)
                            | TypedExprKind::Int(_)
                            | TypedExprKind::Float(_)
                            | TypedExprKind::Parameter(_)
                            | TypedExprKind::Local(_) => {}
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

/// Local errors for resolving a nominal type through a program's schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeBindingError {
    MissingSchema,
    ForeignSchema,
}

impl fmt::Display for TypeBindingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingSchema => "nominal type requires a bound schema",
            Self::ForeignSchema => "nominal type belongs to another schema",
        })
    }
}

impl std::error::Error for TypeBindingError {}

/// Explicit limits for type-binding traversal; no production default is implied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TypeBindingLimits {
    pub max_work: u64,
    pub max_pending_nodes: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeBindingLimitKind {
    Work,
    PendingNodes,
}

/// Structural typed-IR producer errors caught before bytecode ID remapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypedProgramValidationError {
    /// Two module records share one opaque identity.
    DuplicateModuleId {
        module: ModuleId,
    },
    /// Two function records share one opaque identity.
    DuplicateFunctionId {
        function: FunctionId,
    },
    /// The declared entry does not name a function in this program.
    MissingEntry {
        entry: FunctionId,
    },
    /// One module lists the same function identity more than once.
    DuplicateModuleFunctionId {
        module: ModuleId,
        function: FunctionId,
    },
    /// One module lists a function identity absent from the function table.
    MissingModuleFunction {
        module: ModuleId,
        function: FunctionId,
    },
    /// A module lists a function that declares a different owning module.
    ModuleFunctionMismatch {
        module: ModuleId,
        function: FunctionId,
        declared_module: ModuleId,
    },
    /// A function names a module absent from the module table.
    MissingFunctionModule {
        function: FunctionId,
        module: ModuleId,
    },
    /// A function is not listed by its declared module.
    FunctionMissingFromModule {
        function: FunctionId,
        module: ModuleId,
    },
    /// A type annotation has no matching schema at its actual declaration/use.
    TypeBinding {
        function: FunctionId,
        span: Span,
        error: TypeBindingError,
    },
    TypeBindingLimitExceeded {
        kind: TypeBindingLimitKind,
    },
    TypeBindingArithmeticOverflow,
}

impl fmt::Display for TypedProgramValidationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateModuleId { module } => {
                write!(
                    formatter,
                    "typed program duplicates module identity {module}"
                )
            }
            Self::DuplicateFunctionId { function } => {
                write!(
                    formatter,
                    "typed program duplicates function identity {function}"
                )
            }
            Self::MissingEntry { entry } => {
                write!(formatter, "typed entry function {entry} is not present")
            }
            Self::DuplicateModuleFunctionId { module, function } => write!(
                formatter,
                "module {module} lists function identity {function} more than once"
            ),
            Self::MissingModuleFunction { module, function } => write!(
                formatter,
                "module {module} lists missing function identity {function}"
            ),
            Self::ModuleFunctionMismatch {
                module,
                function,
                declared_module,
            } => write!(
                formatter,
                "module {module} lists function {function}, declared by module {declared_module}"
            ),
            Self::MissingFunctionModule { function, module } => write!(
                formatter,
                "function {function} declares missing module {module}"
            ),
            Self::FunctionMissingFromModule { function, module } => write!(
                formatter,
                "function {function} is not listed by declared module {module}"
            ),
            Self::TypeBinding {
                function, error, ..
            } => write!(
                formatter,
                "function {function} has invalid type binding: {error}"
            ),
            Self::TypeBindingLimitExceeded { kind } => {
                write!(
                    formatter,
                    "typed program type-binding {kind:?} limit exceeded"
                )
            }
            Self::TypeBindingArithmeticOverflow => {
                formatter.write_str("typed program type-binding arithmetic overflow")
            }
        }
    }
}

impl std::error::Error for TypedProgramValidationError {}

enum TypeBindingNode<'a> {
    Statement(&'a TypedStmt),
    Expression(&'a TypedExpr),
}

struct TypeBindingTraversal<'program, 'limits> {
    pending: Vec<TypeBindingNode<'program>>,
    work: u64,
    limits: &'limits TypeBindingLimits,
}

impl<'program, 'limits> TypeBindingTraversal<'program, 'limits> {
    fn new(limits: &'limits TypeBindingLimits) -> Self {
        Self {
            pending: Vec::new(),
            work: 0,
            limits,
        }
    }

    fn charge(&mut self, amount: u64) -> Result<(), TypedProgramValidationError> {
        let next = self
            .work
            .checked_add(amount)
            .ok_or(TypedProgramValidationError::TypeBindingArithmeticOverflow)?;
        if next > self.limits.max_work {
            return Err(TypedProgramValidationError::TypeBindingLimitExceeded {
                kind: TypeBindingLimitKind::Work,
            });
        }
        self.work = next;
        Ok(())
    }

    fn push(&mut self, node: TypeBindingNode<'program>) -> Result<(), TypedProgramValidationError> {
        self.charge(1)?;
        let next_len = self
            .pending
            .len()
            .checked_add(1)
            .ok_or(TypedProgramValidationError::TypeBindingArithmeticOverflow)?;
        if next_len > self.limits.max_pending_nodes {
            return Err(TypedProgramValidationError::TypeBindingLimitExceeded {
                kind: TypeBindingLimitKind::PendingNodes,
            });
        }
        if self.pending.len() == self.pending.capacity() {
            let capacity = self.pending.capacity();
            let target = if capacity == 0 {
                1
            } else {
                capacity
                    .checked_mul(2)
                    .ok_or(TypedProgramValidationError::TypeBindingArithmeticOverflow)?
            }
            .min(self.limits.max_pending_nodes);
            check_type_binding_allocation(target)?;
            // reserve_exact may move every existing slot; charge before it can
            // allocate or copy. PendingNodes bounds logical occupied slots.
            let moved = u64::try_from(self.pending.len())
                .map_err(|_| TypedProgramValidationError::TypeBindingArithmeticOverflow)?;
            self.charge(moved)?;
            self.charge(1)?;
            let additional = target
                .checked_sub(self.pending.len())
                .ok_or(TypedProgramValidationError::TypeBindingArithmeticOverflow)?;
            self.pending.reserve_exact(additional);
        }
        self.pending.push(node);
        Ok(())
    }

    fn push_statements(
        &mut self,
        statements: &'program [TypedStmt],
    ) -> Result<(), TypedProgramValidationError> {
        for statement in statements.iter().rev() {
            self.push(TypeBindingNode::Statement(statement))?;
        }
        Ok(())
    }

    fn pop(&mut self) -> Result<Option<TypeBindingNode<'program>>, TypedProgramValidationError> {
        if self.pending.is_empty() {
            return Ok(None);
        }
        self.charge(1)?;
        Ok(self.pending.pop())
    }
}

fn check_type_binding_allocation(count: usize) -> Result<(), TypedProgramValidationError> {
    let bytes = count
        .checked_mul(std::mem::size_of::<TypeBindingNode<'_>>())
        .ok_or(TypedProgramValidationError::TypeBindingArithmeticOverflow)?;
    if bytes > isize::MAX as usize {
        return Err(TypedProgramValidationError::TypeBindingArithmeticOverflow);
    }
    Ok(())
}

/// One resolved source module in a typed program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedModule {
    /// Module identity used by functions and import resolution.
    pub id: ModuleId,
    /// Source-level module name derived from its `src/*.lyi` path.
    pub name: String,
    /// Normalized project-relative source path.
    pub path: String,
    /// Functions declared in this module.
    pub functions: Vec<FunctionId>,
    /// Default exported function for non-main modules when exactly one exists.
    pub default_export: Option<FunctionId>,
}

impl TypedModule {
    /// Creates a typed module with semantic-analysis-resolved function IDs.
    pub fn new(
        id: ModuleId,
        name: impl Into<String>,
        path: impl Into<String>,
        functions: Vec<FunctionId>,
        default_export: Option<FunctionId>,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            path: path.into(),
            functions,
            default_export,
        }
    }
}

/// Resolved function with inferred parameters, return type, and body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedFunction {
    /// Function identity used by call targets.
    pub id: FunctionId,
    /// Module that declares this function.
    pub module: ModuleId,
    /// Declared source-level function name.
    pub name: String,
    /// Complete declaration source span.
    pub span: Span,
    /// Inferred parameter types in declaration order.
    pub parameters: Vec<TypedParameter>,
    /// Immutable local bindings in successful source declaration order.
    ///
    /// Every [`TypedStmtKind::Let`] references one record here. The separate
    /// table lets a backend allocate deterministic function-local slots without
    /// repeating source names or inferred types in each statement.
    pub locals: Vec<TypedLocal>,
    /// Inferred result type. Functions without explicit returns use Unit.
    pub return_type: Type,
    /// Typed statements in source order. Conditional branch bodies remain
    /// nested [`TypedBlock`] values so lowerers can preserve lexical scope.
    pub body: Vec<TypedStmt>,
}

impl TypedFunction {
    /// Creates a typed function after semantic type inference.
    pub fn new(
        id: FunctionId,
        module: ModuleId,
        name: impl Into<String>,
        span: Span,
        parameters: Vec<TypedParameter>,
        return_type: Type,
        body: Vec<TypedStmt>,
    ) -> Self {
        Self::with_locals(
            id,
            module,
            name,
            span,
            parameters,
            Vec::new(),
            return_type,
            body,
        )
    }

    /// Creates a typed function with immutable local-binding metadata.
    #[allow(
        clippy::too_many_arguments,
        reason = "this preserves the established typed-function constructor order"
    )]
    pub fn with_locals(
        id: FunctionId,
        module: ModuleId,
        name: impl Into<String>,
        span: Span,
        parameters: Vec<TypedParameter>,
        locals: Vec<TypedLocal>,
        return_type: Type,
        body: Vec<TypedStmt>,
    ) -> Self {
        Self {
            id,
            module,
            name: name.into(),
            span,
            parameters,
            locals,
            return_type,
            body,
        }
    }

    /// Finds one immutable local-binding declaration by its stable identity.
    pub fn local(&self, id: LocalId) -> Option<&TypedLocal> {
        self.locals.iter().find(|local| local.id == id)
    }
}

/// One resolved and inferred function parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedParameter {
    /// Function-local parameter identity.
    pub id: ParameterId,
    /// Declared parameter text.
    pub name: String,
    /// Parameter token source span.
    pub span: Span,
    /// Inferred static type.
    pub ty: Type,
}

impl TypedParameter {
    /// Creates one semantically inferred parameter.
    pub fn new(id: ParameterId, name: impl Into<String>, span: Span, ty: Type) -> Self {
        Self {
            id,
            name: name.into(),
            span,
            ty,
        }
    }
}

/// Semantic provenance of a source local or a read-only match payload binding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalBindingKind {
    /// An ordinary frontend-owned binding.
    Source,
    /// A payload introduced only within the matching variant arm.
    Pattern {
        /// Exact owning enum identity.
        ty: SchemaTypeId,
        /// Owning variant declaration index.
        variant: usize,
        /// Payload declaration index.
        payload: usize,
    },
}

/// One function-local binding with its fully inferred static type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedLocal {
    /// Function-local binding identity.
    pub id: LocalId,
    /// Declared source-level name.
    pub name: String,
    /// Binding name token source span.
    pub span: Span,
    /// Proven String, Bool, or Int binding type.
    pub ty: Type,
    /// Source binding or immutable match-payload provenance.
    pub kind: LocalBindingKind,
}

impl TypedLocal {
    /// Creates one semantically checked immutable local binding.
    pub fn new(id: LocalId, name: impl Into<String>, span: Span, ty: Type) -> Self {
        Self {
            id,
            name: name.into(),
            span,
            ty,
            kind: LocalBindingKind::Source,
        }
    }

    /// Creates a read-only, arm-scoped binding for one enum payload.
    pub fn pattern(
        id: LocalId,
        name: impl Into<String>,
        span: Span,
        ty: Type,
        enum_ty: SchemaTypeId,
        variant: usize,
        payload: usize,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            span,
            ty,
            kind: LocalBindingKind::Pattern {
                ty: enum_ty,
                variant,
                payload,
            },
        }
    }
}

/// A typed lexical block nested inside a conditional or loop statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedBlock {
    /// Range including both brace delimiters.
    pub span: Span,
    /// Typed statements in source order inside this lexical block.
    pub statements: Vec<TypedStmt>,
}

impl TypedBlock {
    /// Creates a nested typed block after semantic scope resolution.
    pub fn new(span: Span, statements: Vec<TypedStmt>) -> Self {
        Self { span, statements }
    }
}

/// Typed statement retaining its original source range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedStmt {
    /// Complete statement range, including any separator recovered by the parser.
    pub span: Span,
    /// Statement operation.
    pub kind: TypedStmtKind,
}

impl TypedStmt {
    /// Wraps a typed expression as a statement.
    pub fn expression(expression: TypedExpr) -> Self {
        Self {
            span: expression.span,
            kind: TypedStmtKind::Expression(expression),
        }
    }

    /// Wraps an explicit value return using the complete AST statement span.
    pub fn return_value(span: Span, expression: TypedExpr) -> Self {
        Self {
            span,
            kind: TypedStmtKind::Return(expression),
        }
    }

    /// Wraps a bare early `return` from a `Unit`-returning function.
    pub fn return_unit(span: Span) -> Self {
        Self {
            span,
            kind: TypedStmtKind::ReturnUnit,
        }
    }

    /// Creates one immutable local binding with its source-complete statement
    /// span and separately spanned initializer expression.
    ///
    /// Since the shared v9 evolution this statement also carries assignment
    /// semantics: re-storing an existing local is legal, and immutability is
    /// each frontend's semantic contract rather than a lowering guard.
    pub fn let_binding(span: Span, local: LocalId, initializer: TypedExpr) -> Self {
        Self {
            span,
            kind: TypedStmtKind::Let { local, initializer },
        }
    }

    /// Creates a Boolean conditional with independently scoped branch blocks.
    pub fn conditional(
        span: Span,
        condition: TypedExpr,
        then_block: TypedBlock,
        else_block: Option<TypedBlock>,
    ) -> Self {
        Self {
            span,
            kind: TypedStmtKind::Conditional {
                condition,
                then_block,
                else_block,
            },
        }
    }

    /// Creates a condition-controlled loop with an independently scoped body
    /// block. The condition is re-evaluated before every iteration; a false
    /// condition leaves the loop. Shared v9 addition.
    pub fn loop_stmt(span: Span, condition: TypedExpr, body: TypedBlock) -> Self {
        Self {
            span,
            kind: TypedStmtKind::Loop { condition, body },
        }
    }

    /// Leaves the innermost enclosing loop. Shared v10 addition; legality
    /// ("inside a loop") is each frontend's contract and lowering rejects
    /// stray occurrences.
    pub fn break_stmt(span: Span) -> Self {
        Self {
            span,
            kind: TypedStmtKind::Break,
        }
    }

    /// Skips to the innermost enclosing loop's next condition re-evaluation.
    pub fn continue_stmt(span: Span) -> Self {
        Self {
            span,
            kind: TypedStmtKind::Continue,
        }
    }
}

/// Typed statement variants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedStmtKind {
    /// Expression evaluated for its unit side effect.
    Expression(TypedExpr),
    /// Explicit return of a value expression from the current function.
    Return(TypedExpr),
    /// Explicit bare early return from a `Unit`-returning function.
    ReturnUnit,
    /// Initializes (or, since shared v9, re-stores) one local binding
    /// declared by the enclosing function.
    Let {
        /// Stable identity of the declaration stored in [`TypedFunction::locals`].
        local: LocalId,
        /// Typed initializer evaluated before the binding becomes readable.
        initializer: TypedExpr,
    },
    /// Chooses one lexical block using a semantically proven Boolean value.
    Conditional {
        /// Boolean expression evaluated before either branch executes.
        condition: TypedExpr,
        /// Statements reachable when the condition is true.
        then_block: TypedBlock,
        /// Statements reachable when the condition is false, when present.
        else_block: Option<TypedBlock>,
    },
    /// Re-evaluates a Boolean condition and executes one lexical block while
    /// it holds. Shared v9 addition; body bindings stay block-local exactly
    /// like conditional branches.
    Loop {
        /// Boolean expression evaluated before every iteration.
        condition: TypedExpr,
        /// Statements executed on every passing iteration.
        body: TypedBlock,
    },
    /// Exhaustively dispatches an enum value, evaluating it exactly once.
    Match {
        /// Enum expression evaluated before choosing an arm.
        scrutinee: TypedExpr,
        /// Non-overlapping source-order arms, optionally ending in a wildcard.
        arms: Vec<TypedMatchArm>,
    },
    /// Leaves the innermost enclosing loop. Shared v10 addition.
    Break,
    /// Jumps to the innermost enclosing loop's next condition evaluation.
    Continue,
}

/// One source-spanned, independently scoped match arm.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedMatchArm {
    /// Complete arm source range.
    pub span: Span,
    /// Resolved flat variant pattern or final wildcard.
    pub pattern: TypedMatchPattern,
    /// Statements executed only for this arm.
    pub body: TypedBlock,
}

/// Resolved enum patterns admitted to statement matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedMatchPattern {
    /// One variant with positionally resolved binding or discard slots.
    Variant {
        /// Variant declaration index.
        variant: usize,
        /// Payload-order locals; `None` discards that payload.
        bindings: Vec<Option<LocalId>>,
    },
    /// A final arm covering all remaining variants without binding payloads.
    Wildcard,
}

/// One named struct argument, retained in source evaluation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedFieldInitializer {
    /// Resolved field declaration index.
    pub field: usize,
    /// Source range of the named initializer.
    pub span: Span,
    /// Expression evaluated once at its source position.
    pub value: TypedExpr,
}

/// Source-spanned expression with a proven static type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypedExpr {
    /// Complete expression source span.
    pub span: Span,
    /// Static type proven by semantic analysis.
    pub ty: Type,
    /// Resolved expression operation/value.
    pub kind: TypedExprKind,
}

impl TypedExpr {
    /// Creates a unit-valued resolved call expression.
    pub fn call(span: Span, target: CallTarget, arguments: Vec<TypedExpr>) -> Self {
        Self::call_with_type(span, Type::Unit, target, arguments)
    }

    /// Creates a resolved call expression with its callee-proven result type.
    ///
    /// Builtins continue to use [`Type::Unit`]; user calls carry the inferred
    /// return type so later lowering can preserve values across call frames.
    pub fn call_with_type(
        span: Span,
        ty: Type,
        target: CallTarget,
        arguments: Vec<TypedExpr>,
    ) -> Self {
        Self {
            span,
            ty,
            kind: TypedExprKind::Call { target, arguments },
        }
    }

    /// Creates an immutable string literal expression.
    pub fn string(span: Span, value: impl Into<String>) -> Self {
        Self {
            span,
            ty: Type::String,
            kind: TypedExprKind::String(value.into()),
        }
    }

    /// Creates a boolean literal expression.
    pub const fn boolean(span: Span, value: bool) -> Self {
        Self {
            span,
            ty: Type::Bool,
            kind: TypedExprKind::Bool(value),
        }
    }

    /// Creates a signed fixed-width integer literal expression.
    pub const fn integer(span: Span, value: i64) -> Self {
        Self {
            span,
            ty: Type::Int,
            kind: TypedExprKind::Int(value),
        }
    }

    pub const fn float(span: Span, value: FiniteFloat) -> Self {
        Self {
            span,
            ty: Type::Float,
            kind: TypedExprKind::Float(value),
        }
    }

    /// Creates a semantically typed unary integer operation.
    pub fn unary(span: Span, operator: UnaryOperator, operand: TypedExpr) -> Self {
        Self {
            span,
            ty: operator.result_type(),
            kind: TypedExprKind::Unary {
                operator,
                operand: Box::new(operand),
            },
        }
    }

    /// Creates a semantically typed binary integer arithmetic or comparison operation.
    pub fn binary(span: Span, operator: BinaryOperator, left: TypedExpr, right: TypedExpr) -> Self {
        Self {
            span,
            ty: operator.result_type(),
            kind: TypedExprKind::Binary {
                operator,
                left: Box::new(left),
                right: Box::new(right),
            },
        }
    }

    /// Creates a propagation expression after sema proves its container type
    /// and the enclosing function's matching return-container context.
    ///
    /// The successful branch always exposes the fixed inner `Int`; lowering
    /// uses `container.ty` to select `TryOptionInt` or `TryResultInt`, whose
    /// empty/error branch returns that exact existing container from the
    /// current VM frame.
    pub fn try_unwrap(span: Span, container: TypedExpr) -> Self {
        Self {
            span,
            ty: Type::Int,
            kind: TypedExprKind::Try {
                container: Box::new(container),
            },
        }
    }

    /// Creates a typed read of a resolved function parameter.
    pub const fn parameter(span: Span, id: ParameterId, ty: Type) -> Self {
        Self {
            span,
            ty,
            kind: TypedExprKind::Parameter(id),
        }
    }

    /// Creates a typed read of a resolved immutable local binding.
    pub const fn local(span: Span, id: LocalId, ty: Type) -> Self {
        Self {
            span,
            ty,
            kind: TypedExprKind::Local(id),
        }
    }

    /// Shared v17: byte length of an opaque `BytesView` or UTF-8 `String`.
    pub fn view_len(span: Span, view: TypedExpr) -> Self {
        Self {
            span,
            ty: Type::Int,
            kind: TypedExprKind::ViewLen {
                view: Box::new(view),
            },
        }
    }

    /// Shared v17: bounds-checked unsigned byte load from `BytesView` or `String`.
    pub fn load_view_u8(span: Span, view: TypedExpr, index: TypedExpr) -> Self {
        Self {
            span,
            ty: Type::Int,
            kind: TypedExprKind::LoadViewU8 {
                view: Box::new(view),
                index: Box::new(index),
            },
        }
    }

    /// Shared v17: bounds-checked `u32` constant load from `.rodata_tbl[table_id]`.
    pub fn load_rodata_u32(span: Span, table_id: u32, index: TypedExpr) -> Self {
        Self {
            span,
            ty: Type::Int,
            kind: TypedExprKind::LoadRodataU32 {
                table_id,
                index: Box::new(index),
            },
        }
    }

    /// Shared v17: linear-time Byte-Class DFA Auto-AC scan over `.rodata_tbl[table_id]`.
    pub fn scan_rodata_ac(span: Span, table_id: u32, view: TypedExpr) -> Self {
        Self {
            span,
            ty: Type::Bool,
            kind: TypedExprKind::ScanRodataAc {
                table_id,
                view: Box::new(view),
            },
        }
    }
}

/// Typed expression variants admitted to bytecode lowering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SystemOperation {
    NowMillis,
    JsonGet,
    HttpGet,
    DbQuery,
    ReadUtf8,
    PreflightNewUtf8,
    StringSplit,
    StringUtf8Length,
    StringSlice,
}
impl SystemOperation {
    pub const fn requires_v12(self) -> bool {
        matches!(
            self,
            Self::NowMillis | Self::JsonGet | Self::HttpGet | Self::DbQuery
        )
    }
}

/// Typed expression variants admitted to bytecode lowering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TypedExprKind {
    ListFindKey {
        ty: ListTypeId,
        field: usize,
        value: Box<TypedExpr>,
        key: Box<TypedExpr>,
    },
    Closure {
        ty: SchemaTypeId,
        target: FunctionId,
        captures: Vec<TypedExpr>,
    },
    CallIndirect {
        callee: Box<TypedExpr>,
        arguments: Vec<TypedExpr>,
    },
    ListSet {
        ty: ListTypeId,
        value: Box<TypedExpr>,
        index: Box<TypedExpr>,
        item: Box<TypedExpr>,
    },
    ListRemove {
        ty: ListTypeId,
        value: Box<TypedExpr>,
        index: Box<TypedExpr>,
    },
    ListNew {
        ty: ListTypeId,
    },
    ListLength {
        ty: ListTypeId,
        value: Box<TypedExpr>,
    },
    ListGet {
        ty: ListTypeId,
        value: Box<TypedExpr>,
        index: Box<TypedExpr>,
    },
    ListAppend {
        ty: ListTypeId,
        value: Box<TypedExpr>,
        item: Box<TypedExpr>,
    },
    SystemCall {
        operation: SystemOperation,
        arguments: Vec<TypedExpr>,
        result_type: Type,
    },
    /// Statically resolved user-function or builtin call.
    Call {
        /// Resolved operation target.
        target: CallTarget,
        /// Typed arguments in source order.
        arguments: Vec<TypedExpr>,
    },
    /// Constructs a struct from complete, unique source-order named fields.
    StructConstruct {
        /// Exact struct identity.
        ty: SchemaTypeId,
        /// Named initializers in source evaluation order.
        fields: Vec<TypedFieldInitializer>,
    },
    /// Reads one immutable struct field.
    FieldRead {
        /// Struct value evaluated once.
        value: Box<TypedExpr>,
        /// Field declaration index.
        field: usize,
        /// Field-name token span.
        field_span: Span,
    },
    /// Constructs one enum variant from declaration-order payloads.
    EnumConstruct {
        /// Exact enum identity.
        ty: SchemaTypeId,
        /// Variant declaration index.
        variant: usize,
        /// Payload expressions in source and declaration order.
        payloads: Vec<TypedExpr>,
        /// Variant-name token span.
        variant_span: Span,
    },
    /// UTF-8 string literal value.
    String(String),
    /// Boolean literal value.
    Bool(bool),
    /// Signed fixed-width integer literal value.
    Int(i64),
    Float(FiniteFloat),
    /// Checked integer unary operation.
    Unary {
        /// Semantic operator independent of source token spelling.
        operator: UnaryOperator,
        /// Proven source operand.
        operand: Box<TypedExpr>,
    },
    /// Checked integer arithmetic or comparison operation.
    Binary {
        /// Semantic operator independent of source precedence spelling.
        operator: BinaryOperator,
        /// Proven left source operand.
        left: Box<TypedExpr>,
        /// Proven right source operand.
        right: Box<TypedExpr>,
    },
    /// Fixed-container propagation. A successful container yields its
    /// inner Int; an empty/error container returns unchanged from the current
    /// function through an explicit bytecode propagation instruction.
    Try {
        /// Resolved `OptionInt` or `ResultInt` source operand.
        container: Box<TypedExpr>,
    },
    /// Read of a function-local parameter slot.
    Parameter(ParameterId),
    /// Read of an immutable function-local binding slot.
    Local(LocalId),
    /// Shared v17: byte length of a `BytesView` or `String` (`-> Int`).
    ViewLen {
        view: Box<TypedExpr>,
    },
    /// Shared v17: bounds-checked unsigned byte load from `BytesView` or `String` (`-> Int 0..=255`).
    LoadViewU8 {
        view: Box<TypedExpr>,
        index: Box<TypedExpr>,
    },
    /// Shared v17: bounds-checked `u32` load from `.rodata_tbl[table_id]` (`-> Int 0..=u32::MAX`).
    LoadRodataU32 {
        table_id: u32,
        index: Box<TypedExpr>,
    },
    /// Shared v17: compile-time verified `AcDfaV1` `.rodata_tbl[table_id]` scan (`-> Bool`).
    ScanRodataAc {
        table_id: u32,
        view: Box<TypedExpr>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_diagnostics::SourceId;

    fn span(start: u32, end: u32) -> Span {
        Span::new(SourceId::new(0), start, end)
    }

    #[test]
    fn builtin_contracts_keep_assert_boolean_only() {
        assert_eq!(Builtin::Assert.name(), "assert");
        assert_eq!(Builtin::Assert.arity(), 1);
        assert!(Builtin::Assert.accepts_argument_type(&Type::Bool));
        assert!(!Builtin::Assert.accepts_argument_type(&Type::String));
        assert!(!Builtin::Assert.accepts_argument_type(&Type::Int));
        assert!(!Builtin::Assert.accepts_argument_type(&Type::Unit));
        assert_eq!(Builtin::Assert.expected_argument_types(), "Bool");
    }

    #[test]
    fn integer_types_operations_and_builtin_print_contracts_are_explicit() {
        assert_eq!(Type::Int.name(), "Int");
        assert!(Builtin::Print.accepts_argument_type(&Type::Int));
        assert!(Builtin::Println.accepts_argument_type(&Type::Int));
        assert_eq!(
            Builtin::Print.expected_argument_types(),
            "String, Bool, or Int"
        );

        let literal = TypedExpr::integer(span(1, 3), 42);
        assert_eq!(literal.ty, Type::Int);
        assert!(matches!(literal.kind, TypedExprKind::Int(42)));

        let negated = TypedExpr::unary(
            span(1, 4),
            UnaryOperator::Negate,
            TypedExpr::integer(span(2, 4), 42),
        );
        assert_eq!(negated.ty, Type::Int);
        assert!(matches!(
            negated.kind,
            TypedExprKind::Unary {
                operator: UnaryOperator::Negate,
                ..
            }
        ));

        for (operator, result) in [
            (BinaryOperator::Multiply, Type::Int),
            (BinaryOperator::Divide, Type::Int),
            (BinaryOperator::Add, Type::Int),
            (BinaryOperator::Subtract, Type::Int),
            (BinaryOperator::LessThan, Type::Bool),
            (BinaryOperator::LessOrEqual, Type::Bool),
            (BinaryOperator::GreaterThan, Type::Bool),
            (BinaryOperator::GreaterOrEqual, Type::Bool),
            (BinaryOperator::Equal, Type::Bool),
            (BinaryOperator::NotEqual, Type::Bool),
        ] {
            assert_eq!(operator.operand_type(), Type::Int);
            assert_eq!(operator.result_type(), result);
            let expression = TypedExpr::binary(
                span(1, 5),
                operator,
                TypedExpr::integer(span(1, 2), 1),
                TypedExpr::integer(span(4, 5), 2),
            );
            assert_eq!(expression.ty, result);
        }
    }

    #[test]
    fn stdlib_contracts_cover_the_full_closed_surface() {
        for (function, name, arity, return_type) in [
            (
                StdlibFunction::StringIsEmpty,
                "string_is_empty",
                1,
                Type::Bool,
            ),
            (
                StdlibFunction::PathIsAbsolute,
                "path_is_absolute",
                1,
                Type::Bool,
            ),
            (
                StdlibFunction::StringConcat,
                "string_concat",
                2,
                Type::String,
            ),
            (
                StdlibFunction::StringContains,
                "string_contains",
                2,
                Type::Bool,
            ),
            (StdlibFunction::StringLength, "string_length", 1, Type::Int),
            (StdlibFunction::StringCharAt, "string_char_at", 2, Type::Int),
            (
                StdlibFunction::StringFromChar,
                "string_from_char",
                1,
                Type::String,
            ),
            (
                StdlibFunction::StringWithCharAt,
                "string_with_char_at",
                3,
                Type::String,
            ),
            (
                StdlibFunction::IntFromString,
                "int_from_string",
                1,
                Type::ResultInt,
            ),
            (StdlibFunction::StringEquals, "string_equals", 2, Type::Bool),
            (
                StdlibFunction::IntToString,
                "int_to_string",
                1,
                Type::String,
            ),
            (StdlibFunction::InputLine, "read_line", 0, Type::String),
            (
                StdlibFunction::OptionSomeInt,
                "option_some_int",
                1,
                Type::OptionInt,
            ),
            (
                StdlibFunction::OptionNoneInt,
                "option_none_int",
                0,
                Type::OptionInt,
            ),
            (
                StdlibFunction::IntCheckedDivide,
                "int_checked_divide",
                2,
                Type::ResultInt,
            ),
        ] {
            assert_eq!(function.name(), name, "{function:?}");
            assert_eq!(function.arity(), arity, "{function:?}");
            assert_eq!(function.return_type(), return_type, "{function:?}");
            assert_eq!(
                StdlibFunction::from_name(name),
                Some(function),
                "from_name must resolve {name}"
            );
        }
        assert_eq!(StdlibFunction::from_name("missing"), None);
    }

    #[test]
    fn index_aware_argument_checks_reject_wrong_position_types() {
        assert!(StdlibFunction::StringCharAt.accepts_argument_at(0, &Type::String));
        assert!(StdlibFunction::StringCharAt.accepts_argument_at(1, &Type::Int));
        assert!(!StdlibFunction::StringCharAt.accepts_argument_at(0, &Type::Int));
        assert!(!StdlibFunction::StringCharAt.accepts_argument_at(2, &Type::Int));
        assert!(StdlibFunction::OptionUnwrapOrInt.accepts_argument_at(0, &Type::OptionInt));
        assert!(!StdlibFunction::OptionUnwrapOrInt.accepts_argument_at(0, &Type::Int));
        assert_eq!(
            StdlibFunction::OptionNoneInt.argument_type(0),
            None,
            "zero-arity constructors must not accept a phantom argument"
        );
    }

    #[test]
    fn typed_program_looks_up_ids_without_storage_assumptions() {
        let module = TypedModule::new(
            ModuleId::new(9),
            "main",
            "src/main.lyi",
            vec![FunctionId::new(42)],
            None,
        );
        let function = TypedFunction::new(
            FunctionId::new(42),
            ModuleId::new(9),
            "main",
            span(0, 9),
            Vec::new(),
            Type::Unit,
            Vec::new(),
        );
        let program = TypedProgram::new(FunctionId::new(42), vec![module], vec![function]);

        assert_eq!(
            program
                .entry_function()
                .map(|function| function.name.as_str()),
            Some("main")
        );
        assert_eq!(
            program
                .module(ModuleId::new(9))
                .map(|module| module.path.as_str()),
            Some("src/main.lyi")
        );
        assert!(program.function(FunctionId::new(0)).is_none());
        assert!(program.validate().is_ok());
    }

    #[test]
    fn typed_program_validation_rejects_bad_entry_and_module_function_ids() {
        let function = TypedFunction::new(
            FunctionId::new(42),
            ModuleId::new(9),
            "main",
            span(0, 9),
            Vec::new(),
            Type::Unit,
            Vec::new(),
        );

        let missing_entry = TypedProgram::new(
            FunctionId::new(7),
            vec![TypedModule::new(
                ModuleId::new(9),
                "main",
                "src/main.lyi",
                vec![FunctionId::new(42)],
                None,
            )],
            vec![function.clone()],
        );
        assert!(matches!(
            missing_entry.validate(),
            Err(TypedProgramValidationError::MissingEntry { .. })
        ));

        let mismatched_module_table = TypedProgram::new(
            FunctionId::new(42),
            vec![TypedModule::new(
                ModuleId::new(9),
                "main",
                "src/main.lyi",
                vec![FunctionId::new(7)],
                None,
            )],
            vec![function],
        );
        assert!(matches!(
            mismatched_module_table.validate(),
            Err(TypedProgramValidationError::MissingModuleFunction { .. })
        ));
    }

    #[test]
    fn expression_constructors_fix_types_and_spans() {
        let text = TypedExpr::string(span(1, 5), "hello");
        let boolean = TypedExpr::boolean(span(6, 10), true);
        let parameter = TypedExpr::parameter(span(11, 12), ParameterId::new(0), Type::String);
        let local = TypedExpr::local(span(13, 18), LocalId::new(2), Type::Bool);
        let call = TypedExpr::call(
            span(0, 19),
            CallTarget::Builtin(Builtin::Println),
            vec![parameter.clone()],
        );
        let returned_call = TypedExpr::call_with_type(
            span(20, 26),
            Type::String,
            CallTarget::Function(FunctionId::new(9)),
            vec![text.clone()],
        );
        let returned = TypedStmt::return_value(span(19, 27), returned_call.clone());
        let binding = TypedStmt::let_binding(span(28, 35), LocalId::new(2), boolean.clone());

        assert_eq!(text.ty, Type::String);
        assert_eq!(boolean.ty, Type::Bool);
        assert_eq!(parameter.ty, Type::String);
        assert_eq!(local.ty, Type::Bool);
        assert!(matches!(
            local.kind,
            TypedExprKind::Local(id) if id == LocalId::new(2)
        ));
        assert_eq!(call.ty, Type::Unit);
        assert_eq!(call.span, span(0, 19));
        assert_eq!(returned_call.ty, Type::String);
        assert!(matches!(returned.kind, TypedStmtKind::Return(_)));
        assert_eq!(returned.span, span(19, 27));
        assert!(matches!(
            binding.kind,
            TypedStmtKind::Let { local, .. } if local == LocalId::new(2)
        ));
        assert_eq!(Builtin::Println.arity(), 1);
    }

    #[test]
    fn conditional_and_loop_statements_keep_nested_blocks() {
        let condition = TypedExpr::boolean(span(1, 5), true);
        let then_block = TypedBlock::new(
            span(6, 17),
            vec![TypedStmt::let_binding(
                span(8, 15),
                LocalId::new(0),
                TypedExpr::string(span(12, 14), "yes"),
            )],
        );
        let else_block = TypedBlock::new(
            span(18, 29),
            vec![TypedStmt::return_value(
                span(20, 27),
                TypedExpr::string(span(27, 29), "no"),
            )],
        );
        let conditional =
            TypedStmt::conditional(span(0, 29), condition, then_block, Some(else_block));
        assert!(matches!(
            conditional.kind,
            TypedStmtKind::Conditional { .. }
        ));

        let loop_stmt = TypedStmt::loop_stmt(
            span(0, 10),
            TypedExpr::boolean(span(1, 5), true),
            TypedBlock::new(span(6, 10), vec![]),
        );
        assert!(matches!(loop_stmt.kind, TypedStmtKind::Loop { .. }));
        assert!(matches!(
            TypedStmt::break_stmt(span(0, 5)).kind,
            TypedStmtKind::Break
        ));
        assert!(matches!(
            TypedStmt::continue_stmt(span(0, 8)).kind,
            TypedStmtKind::Continue
        ));
    }

    #[test]
    fn typed_function_keeps_locals_in_source_declaration_order() {
        let first = TypedLocal::new(LocalId::new(0), "first", span(10, 15), Type::String);
        let second = TypedLocal::new(LocalId::new(1), "second", span(16, 22), Type::Bool);
        let function = TypedFunction::with_locals(
            FunctionId::new(4),
            ModuleId::new(2),
            "main",
            span(0, 24),
            Vec::new(),
            vec![first.clone(), second.clone()],
            Type::Unit,
            Vec::new(),
        );

        assert_eq!(function.locals, vec![first, second]);
        assert_eq!(
            function.local(LocalId::new(1)).map(|local| &local.name),
            Some(&"second".to_owned())
        );
        assert!(function.local(LocalId::new(9)).is_none());
    }

    #[test]
    fn type_binding_work_counter_rejects_overflow_without_wrapping() {
        let limits = TypeBindingLimits {
            max_work: u64::MAX,
            max_pending_nodes: usize::MAX,
        };
        let mut traversal = TypeBindingTraversal::new(&limits);
        assert_eq!(traversal.charge(u64::MAX), Ok(()));
        assert_eq!(
            traversal.charge(1),
            Err(TypedProgramValidationError::TypeBindingArithmeticOverflow)
        );
        assert_eq!(traversal.work, u64::MAX);
    }

    #[test]
    fn type_binding_allocation_size_rejects_overflow_before_reserving() {
        assert_eq!(check_type_binding_allocation(0), Ok(()));
        assert_eq!(
            check_type_binding_allocation(usize::MAX),
            Err(TypedProgramValidationError::TypeBindingArithmeticOverflow)
        );
    }

    #[test]
    fn type_binding_growth_movement_is_charged_before_allocation() {
        let expression = TypedExpr::integer(span(0, 1), 1);
        let mut pending = Vec::with_capacity(3);
        let capacity = pending.capacity();
        for _ in 0..capacity {
            pending.push(TypeBindingNode::Expression(&expression));
        }
        let limits = TypeBindingLimits {
            max_work: u64::try_from(capacity).unwrap(),
            max_pending_nodes: capacity.checked_mul(2).unwrap(),
        };
        let mut traversal = TypeBindingTraversal {
            pending,
            work: 0,
            limits: &limits,
        };
        // A push alone fits, but the potential relocation of every existing
        // slot does not. Neither capacity nor length may change on that error.
        assert_eq!(
            traversal.push(TypeBindingNode::Expression(&expression)),
            Err(TypedProgramValidationError::TypeBindingLimitExceeded {
                kind: TypeBindingLimitKind::Work,
            })
        );
        assert_eq!(traversal.pending.len(), capacity);
        assert_eq!(traversal.pending.capacity(), capacity);
    }
}
