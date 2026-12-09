//! Independent immutable values; these are not accepted by the legacy VM.
//!
//! Reuse one `ValueContext` for one constrained construction task. A new context
//! has a new budget. Host `Clone`, constant-time observations, and destruction
//! are outside that budget; in particular, final Arc destruction may follow a
//! deep child chain. This module does not provide a heap sandbox, cancellation,
//! controlled destruction, execution, or a bytecode preparation proof.
//!
//! Successful work costs are: boolean/integer/OptionInt/ResultInt::Ok 4;
//! string/ResultInt::Err 5 + UTF-8 bytes;
//! struct/enum 7 + 3 * direct members; copy 4; field/payload 6;
//! variant/scalar/fixed reads and validate_type 3. Fees are conservative
//! operation units, not CPU time. Fixed containers are inline scalar nodes;
//! their payloads are not separately allocated CheckedValue children.
//! They include entry (1), each input/output metadata check (1), shape/index
//! checks (1), each member's type/metric merge (1), cumulative candidate check
//! (1), each buffer/node preparation (1), each copied UTF-8 byte/value handle
//! (1), and saved nominal-tag metadata (1). Copies/allocations are prepaid.

use std::{
    cell::Cell,
    collections::HashMap,
    fmt,
    mem::size_of,
    sync::{
        atomic::{AtomicU8, Ordering},
        Arc, OnceLock,
    },
};

use lyi_bytecode::{FunctionId, ProgramIdentity, VerifiedProgram};
use lyi_diagnostics::Span;
use lyi_hir::{
    schema::{ListTypeId, RawDeclKind, RawListElement, RawType, Schema, SchemaTypeId},
    Type,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckedValueKind {
    Function,
    String,
    Bool,
    Int,
    Float,
    Struct,
    Enum,
    OptionInt,
    ResultInt,
    List,
}

/// Explicit opt-in. Array requests are cumulative; destruction never refunds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListPolicy {
    pub max_list_elements: usize,
    pub max_array_request_bytes: u64,
    pub checkpoint_batch_elements: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListUsage {
    pub array_request_bytes: u64,
    pub checkpoints: u64,
}

struct ListState {
    policy: ListPolicy,
    control: crate::ExecutionLimits,
    usage: ListUsage,
    deadline_countdown: Cell<u32>,
}

/// Logical occurrences, not the number of unique shared allocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueMetrics {
    pub logical_nodes: usize,
    pub logical_slots: usize,
    pub logical_string_bytes: usize,
    pub depth: usize,
    pub largest_string_bytes: usize,
}

/// Explicit independent policy; intentionally has no Default implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueLimits {
    pub max_string_bytes: usize,
    pub max_logical_nodes: usize,
    pub max_logical_slots: usize,
    pub max_logical_string_bytes: usize,
    pub max_depth: usize,
    pub max_stored_nodes: u64,
    pub max_stored_slots: u64,
    pub max_stored_string_bytes: u64,
    pub max_reference_copies: u64,
    pub max_work: u64,
}

/// Monotonic usage, not live memory. Host Clone and metadata Arc copies are
/// excluded from reference_copies, which counts CheckedValue handles only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueUsage {
    pub stored_nodes: u64,
    pub stored_slots: u64,
    pub stored_string_bytes: u64,
    pub reference_copies: u64,
    pub work: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueLimitKind {
    StringBytes,
    LogicalNodes,
    LogicalSlots,
    LogicalStringBytes,
    Depth,
    StoredNodes,
    StoredSlots,
    StoredStringBytes,
    ReferenceCopies,
    Work,
}

/// Local errors, without global Qi/LYI diagnostic numbers or user contents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueError {
    ListPolicyRequired,
    InvalidListPolicy,
    ListElementsExceeded,
    ArrayRequestBytesExceeded,
    ListIndexOutOfBounds {
        index: i64,
        length: usize,
    },
    Cancelled,
    DeadlineExceeded,
    ForeignSchema,
    ForeignProgram,
    InvalidFunction,
    FunctionSignatureMismatch,
    MissingSchema,
    ExpectedTypeMismatch,
    WrongKind {
        expected: CheckedValueKind,
        actual: CheckedValueKind,
    },
    FieldCount {
        expected: usize,
        actual: usize,
    },
    PayloadCount {
        expected: usize,
        actual: usize,
    },
    TypeMismatch {
        index: usize,
    },
    VariantOutOfBounds {
        index: usize,
    },
    FieldOutOfBounds {
        index: usize,
    },
    PayloadOutOfBounds {
        index: usize,
    },
    LimitExceeded {
        kind: ValueLimitKind,
    },
    ArithmeticOverflow,
}

impl fmt::Display for ValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ListPolicyRequired => f.write_str("explicit List policy required"),
            Self::InvalidListPolicy => f.write_str("invalid List policy"),
            Self::ListElementsExceeded => f.write_str("List element limit exceeded"),
            Self::ArrayRequestBytesExceeded => f.write_str("List array request limit exceeded"),
            Self::ListIndexOutOfBounds { index, length } => {
                write!(f, "List index {index} outside length {length}")
            }
            Self::Cancelled => f.write_str("value operation cancelled"),
            Self::DeadlineExceeded => f.write_str("value operation deadline exceeded"),
            Self::ForeignProgram => {
                f.write_str("function value belongs to another prepared program")
            }
            Self::InvalidFunction => f.write_str("invalid function target"),
            Self::FunctionSignatureMismatch => f.write_str("function signature mismatch"),
            Self::ForeignSchema => f.write_str("value belongs to another schema"),
            Self::MissingSchema => f.write_str("nominal value requires a schema"),
            Self::ExpectedTypeMismatch => f.write_str("value does not match the expected type"),
            Self::WrongKind { expected, actual } => {
                write!(f, "expected {expected:?}, got {actual:?}")
            }
            Self::FieldCount { expected, actual } => {
                write!(f, "expected {expected} fields, got {actual}")
            }
            Self::PayloadCount { expected, actual } => {
                write!(f, "expected {expected} payloads, got {actual}")
            }
            Self::TypeMismatch { index } => write!(f, "member {index} has the wrong type"),
            Self::VariantOutOfBounds { index } => {
                write!(f, "variant index {index} is out of bounds")
            }
            Self::FieldOutOfBounds { index } => write!(f, "field index {index} is out of bounds"),
            Self::PayloadOutOfBounds { index } => {
                write!(f, "payload index {index} is out of bounds")
            }
            Self::LimitExceeded { kind } => write!(f, "checked value {kind:?} limit exceeded"),
            Self::ArithmeticOverflow => f.write_str("checked value arithmetic overflow"),
        }
    }
}

impl std::error::Error for ValueError {}

const LIST_CHUNK_SHIFT: usize = 5;
const LIST_CHUNK_SIZE: usize = 1 << LIST_CHUNK_SHIFT;
const LIST_CHUNK_MASK: usize = LIST_CHUNK_SIZE - 1;

const SCALAR_ZERO_METRICS: ValueMetrics = ValueMetrics {
    logical_nodes: 1,
    logical_slots: 0,
    logical_string_bytes: 0,
    depth: 1,
    largest_string_bytes: 0,
};

#[derive(Clone)]
struct PersistentList {
    len: usize,
    chunks: Vec<Arc<Vec<CheckedValue>>>,
}

impl PersistentList {
    fn empty() -> Self {
        Self {
            len: 0,
            chunks: Vec::new(),
        }
    }

    fn from_slice(items: &[CheckedValue]) -> Self {
        if items.is_empty() {
            return Self::empty();
        }
        let chunks = items
            .chunks(LIST_CHUNK_SIZE)
            .map(|chunk| Arc::new(chunk.to_vec()))
            .collect();
        Self {
            len: items.len(),
            chunks,
        }
    }

    #[inline(always)]
    fn len(&self) -> usize {
        self.len
    }

    #[inline(always)]
    fn get(&self, index: usize) -> Option<&CheckedValue> {
        if index >= self.len {
            return None;
        }
        Some(&self.chunks[index >> LIST_CHUNK_SHIFT][index & LIST_CHUNK_MASK])
    }

    fn iter(&self) -> impl Iterator<Item = &CheckedValue> {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }

    fn append(&self, item: CheckedValue) -> Self {
        let mut chunks = self.chunks.clone();
        if self.len & LIST_CHUNK_MASK == 0 {
            let mut tail = Vec::with_capacity(1);
            tail.push(item);
            chunks.push(Arc::new(tail));
        } else {
            let last = chunks.last_mut().expect("non-empty list has tail chunk");
            let mut tail = Vec::with_capacity(last.len() + 1);
            tail.extend_from_slice(last);
            tail.push(item);
            *last = Arc::new(tail);
        }
        Self {
            len: self.len + 1,
            chunks,
        }
    }

    fn set(&self, index: usize, item: CheckedValue) -> Self {
        let chunk_index = index >> LIST_CHUNK_SHIFT;
        let offset = index & LIST_CHUNK_MASK;
        let mut chunks = self.chunks.clone();
        let mut chunk = chunks[chunk_index].as_ref().clone();
        chunk[offset] = item;
        chunks[chunk_index] = Arc::new(chunk);
        Self {
            len: self.len,
            chunks,
        }
    }

    fn remove(&self, index: usize) -> Self {
        let chunk_index = index >> LIST_CHUNK_SHIFT;
        let offset = index & LIST_CHUNK_MASK;
        let new_len = self.len - 1;
        if new_len == 0 {
            return Self::empty();
        }
        if chunk_index + 1 == self.chunks.len() {
            let mut chunks = self.chunks.clone();
            let last = chunks.last().expect("non-empty list has tail chunk");
            if last.len() == 1 {
                chunks.pop();
            } else {
                let mut tail = Vec::with_capacity(last.len() - 1);
                tail.extend_from_slice(&last[..offset]);
                tail.extend_from_slice(&last[offset + 1..]);
                *chunks.last_mut().expect("tail chunk exists") = Arc::new(tail);
            }
            return Self {
                len: new_len,
                chunks,
            };
        }
        let mut chunks = Vec::with_capacity((new_len + LIST_CHUNK_MASK) >> LIST_CHUNK_SHIFT);
        chunks.extend_from_slice(&self.chunks[..chunk_index]);
        let mut current = Vec::with_capacity(LIST_CHUNK_SIZE);
        for (idx, item) in self.chunks[chunk_index].iter().enumerate() {
            if idx != offset {
                current.push(item.clone());
            }
        }
        for chunk in &self.chunks[chunk_index + 1..] {
            for item in chunk.iter() {
                if current.len() == LIST_CHUNK_SIZE {
                    chunks.push(Arc::new(current));
                    current = Vec::with_capacity(LIST_CHUNK_SIZE);
                }
                current.push(item.clone());
            }
        }
        if !current.is_empty() {
            chunks.push(Arc::new(current));
        }
        Self {
            len: new_len,
            chunks,
        }
    }
}

struct FixedResultError {
    message: String,
    origin: Span,
}

#[derive(PartialEq, Eq, Hash)]
enum PrimitiveKey {
    Int(i64),
    Bool(bool),
    Float(u64),
    String(String),
}

impl PrimitiveKey {
    fn from_value(value: &CheckedValue) -> Option<Self> {
        match &value.repr {
            ValueRepr::Int(v) => Some(Self::Int(*v)),
            ValueRepr::Bool(v) => Some(Self::Bool(*v)),
            ValueRepr::Float(v) => {
                // Normalize -0.0 and +0.0 so hash matches FiniteFloat PartialEq.
                let bits = if v.get() == 0.0 { 0u64 } else { v.get().to_bits() };
                Some(Self::Float(bits))
            }
            ValueRepr::Heap(node) => match &node.payload {
                Payload::String(s) => Some(Self::String(s.clone())),
                _ => None,
            },
            _ => None,
        }
    }

    fn key_work(value: &CheckedValue) -> u64 {
        match &value.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::String(s) => (s.len() as u64).saturating_add(1),
                _ => 1,
            },
            _ => 1,
        }
    }
}

const LIST_KEY_INDEX_THRESHOLD: usize = 16;

enum Payload {
    Function {
        ty: SchemaTypeId,
        program: ProgramIdentity,
        target: FunctionId,
        captures: Vec<CheckedValue>,
        origin: Span,
    },
    List {
        ty: ListTypeId,
        items: PersistentList,
        key_probes: AtomicU8,
        key_index: OnceLock<Box<HashMap<PrimitiveKey, usize>>>,
    },
    String(String),
    ResultErrInt(FixedResultError),
    Struct {
        ty: SchemaTypeId,
        fields: Vec<CheckedValue>,
    },
    Enum {
        ty: SchemaTypeId,
        variant: usize,
        payloads: Vec<CheckedValue>,
    },
}

struct Node {
    program: Option<ProgramIdentity>,
    payload: Payload,
    metrics: ValueMetrics,
    largest_list_length: Option<usize>,
}

#[derive(Clone)]
enum ValueRepr {
    Int(i64),
    Bool(bool),
    Float(lyi_hir::FiniteFloat),
    OptionSomeInt(i64),
    OptionNoneInt,
    ResultOkInt(i64),
    Heap(Arc<Node>),
}

pub(crate) const FAST_TY_COMPLEX: u8 = 0;
pub(crate) const FAST_TY_INT: u8 = 1;
pub(crate) const FAST_TY_BOOL: u8 = 2;
pub(crate) const FAST_TY_FLOAT: u8 = 3;
pub(crate) const FAST_TY_STRING: u8 = 4;
pub(crate) const FAST_TY_OPTION_INT: u8 = 5;
pub(crate) const FAST_TY_RESULT_INT: u8 = 6;
pub(crate) const FAST_TY_UNIT: u8 = 7;

#[inline(always)]
pub(crate) fn type_to_fast_tag(ty: &Type) -> u8 {
    match ty {
        Type::Int => FAST_TY_INT,
        Type::Bool => FAST_TY_BOOL,
        Type::Float => FAST_TY_FLOAT,
        Type::String => FAST_TY_STRING,
        Type::OptionInt => FAST_TY_OPTION_INT,
        Type::ResultInt => FAST_TY_RESULT_INT,
        Type::Unit => FAST_TY_UNIT,
        Type::Named(_) | Type::List(_) | Type::Function(_) => FAST_TY_COMPLEX,
    }
}

/// Only validated immutable storage is reachable from this handle.
/// Ordinary Clone copies inline scalars directly or shares an Arc in O(1)
/// outside any context's metering.
#[derive(Clone)]
pub struct CheckedValue {
    repr: ValueRepr,
}

impl CheckedValue {
    #[inline(always)]
    pub(crate) fn peek_int(&self) -> Option<i64> {
        match self.repr {
            ValueRepr::Int(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn peek_bool(&self) -> Option<bool> {
        match self.repr {
            ValueRepr::Bool(v) => Some(v),
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn is_inline_scalar(&self) -> bool {
        !matches!(self.repr, ValueRepr::Heap(_))
    }

    #[inline(always)]
    pub(crate) fn matches_inline_fast_type(&self, fast_ty: u8) -> bool {
        matches!(
            (fast_ty, &self.repr),
            (FAST_TY_INT, ValueRepr::Int(_))
                | (FAST_TY_BOOL, ValueRepr::Bool(_))
                | (FAST_TY_FLOAT, ValueRepr::Float(_))
                | (
                    FAST_TY_OPTION_INT,
                    ValueRepr::OptionSomeInt(_) | ValueRepr::OptionNoneInt,
                )
                | (FAST_TY_RESULT_INT, ValueRepr::ResultOkInt(_))
        )
    }

    #[inline(always)]
    pub(crate) fn set_int_in_place(&mut self, value: i64) {
        if let ValueRepr::Int(slot) = &mut self.repr {
            *slot = value;
        } else {
            self.repr = ValueRepr::Int(value);
        }
    }

    #[inline(always)]
    pub(crate) fn set_bool_in_place(&mut self, value: bool) {
        if let ValueRepr::Bool(slot) = &mut self.repr {
            *slot = value;
        } else {
            self.repr = ValueRepr::Bool(value);
        }
    }

    #[inline(always)]
    pub(crate) fn peek_str(&self) -> Option<&str> {
        match &self.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::String(text) => Some(text.as_str()),
                _ => None,
            },
            _ => None,
        }
    }

    #[inline(always)]
    pub(crate) fn from_int_metered(value: i64) -> Self {
        Self {
            repr: ValueRepr::Int(value),
        }
    }

    #[inline(always)]
    pub(crate) fn from_bool_metered(value: bool) -> Self {
        Self {
            repr: ValueRepr::Bool(value),
        }
    }
    #[inline(always)]
    pub fn kind(&self) -> CheckedValueKind {
        match &self.repr {
            ValueRepr::Int(_) => CheckedValueKind::Int,
            ValueRepr::Bool(_) => CheckedValueKind::Bool,
            ValueRepr::Float(_) => CheckedValueKind::Float,
            ValueRepr::OptionSomeInt(_) | ValueRepr::OptionNoneInt => CheckedValueKind::OptionInt,
            ValueRepr::ResultOkInt(_) => CheckedValueKind::ResultInt,
            ValueRepr::Heap(node) => match &node.payload {
                Payload::Function { .. } => CheckedValueKind::Function,
                Payload::List { .. } => CheckedValueKind::List,
                Payload::String(_) => CheckedValueKind::String,
                Payload::ResultErrInt(_) => CheckedValueKind::ResultInt,
                Payload::Struct { .. } => CheckedValueKind::Struct,
                Payload::Enum { .. } => CheckedValueKind::Enum,
            },
        }
    }

    /// A constant-time, host-only snapshot; no child traversal or copying.
    #[inline(always)]
    pub fn metrics(&self) -> ValueMetrics {
        match &self.repr {
            ValueRepr::Heap(node) => node.metrics,
            _ => SCALAR_ZERO_METRICS,
        }
    }

    #[inline(always)]
    fn largest_list_length(&self) -> Option<usize> {
        match &self.repr {
            ValueRepr::Heap(node) => node.largest_list_length,
            _ => None,
        }
    }

    #[inline(always)]
    pub fn nominal_type(&self) -> Option<&SchemaTypeId> {
        match &self.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::Struct { ty, .. } | Payload::Enum { ty, .. } => Some(ty),
                _ => None,
            },
            _ => None,
        }
    }

    #[inline(always)]
    pub fn function_type(&self) -> Option<&SchemaTypeId> {
        match &self.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::Function { ty, .. } => Some(ty),
                _ => None,
            },
            _ => None,
        }
    }

    #[inline(always)]
    pub fn program_identity(&self) -> Option<&ProgramIdentity> {
        match &self.repr {
            ValueRepr::Heap(node) => node.program.as_ref(),
            _ => None,
        }
    }

    #[inline(always)]
    pub fn list_type(&self) -> Option<&ListTypeId> {
        match &self.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::List { ty, .. } => Some(ty),
                _ => None,
            },
            _ => None,
        }
    }
}

impl fmt::Debug for CheckedValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CheckedValue")
            .field("kind", &self.kind())
            .field("metrics", &self.metrics())
            .field("nominal_type", &self.nominal_type())
            .finish_non_exhaustive()
    }
}

/// An optional schema and one lifetime of cumulative construction/access budgets.
/// There is no Clone, Default, reset, or mutable value/schema access.
pub struct ValueContext {
    program: Option<ProgramIdentity>,
    execution: Option<crate::ExecutionLimits>,
    schema: Option<Schema>,
    meter: Meter,
    list: Option<ListState>,
}

impl ValueContext {
    pub fn new_with_lists(
        schema: Schema,
        limits: ValueLimits,
        policy: ListPolicy,
        control: &crate::ExecutionLimits,
    ) -> Result<Self, ValueError> {
        if policy.checkpoint_batch_elements == 0
            || policy.checkpoint_batch_elements > 4096
            || policy.max_list_elements > i64::MAX as usize
        {
            return Err(ValueError::InvalidListPolicy);
        }
        let mut result = Self::with_schema(Some(schema), limits);
        result.execution = Some(control.clone());
        result.list = Some(ListState {
            policy,
            control: control.clone(),
            usage: ListUsage {
                array_request_bytes: 0,
                checkpoints: 0,
            },
            deadline_countdown: Cell::new(0),
        });
        Ok(result)
    }

    pub fn list_usage(&self) -> ListUsage {
        self.list.as_ref().map_or(
            ListUsage {
                array_request_bytes: 0,
                checkpoints: 0,
            },
            |state| state.usage,
        )
    }

    pub fn new(schema: Schema, limits: ValueLimits) -> Self {
        Self::with_schema(Some(schema), limits)
    }

    /// Builtin-only context: all nominal values and expected nominal types fail.
    pub fn scalar_only(limits: ValueLimits) -> Self {
        Self::with_schema(None, limits)
    }

    fn with_schema(schema: Option<Schema>, limits: ValueLimits) -> Self {
        Self {
            program: None,
            execution: None,
            schema,
            list: None,
            meter: Meter {
                limits,
                usage: ValueUsage {
                    stored_nodes: 0,
                    stored_slots: 0,
                    stored_string_bytes: 0,
                    reference_copies: 0,
                    work: 0,
                },
            },
        }
    }

    pub fn usage(&self) -> ValueUsage {
        self.meter.usage
    }

    #[inline(always)]
    fn list_checkpoint(&mut self) -> Result<(), ValueError> {
        let state = self.list.as_mut().ok_or(ValueError::ListPolicyRequired)?;
        crate::checked_control::list_checkpoint_throttled(
            &state.control,
            &state.deadline_countdown,
        )?;
        self.meter.charge(1)?;
        state.usage.checkpoints = state
            .usage
            .checkpoints
            .checked_add(1)
            .ok_or(ValueError::ArithmeticOverflow)?;
        Ok(())
    }

    /// Proves the complete String/list storage, logical, reference, capacity and
    /// work request before the first String buffer in a bulk operation is copied.
    pub(crate) fn preflight_string_list<'a, I>(
        &mut self,
        ty: &ListTypeId,
        strings: I,
    ) -> Result<usize, ValueError>
    where
        I: Iterator<Item = &'a str>,
    {
        self.list_checkpoint()?;
        let schema = self.schema.as_ref().ok_or(ValueError::MissingSchema)?;
        if schema
            .list_element(ty)
            .map_err(|_| ValueError::ForeignSchema)?
            != RawListElement::String
        {
            return Err(ValueError::ExpectedTypeMismatch);
        }
        let policy = self
            .list
            .as_ref()
            .ok_or(ValueError::ListPolicyRequired)?
            .policy;
        let mut count = 0usize;
        let mut bytes = 0usize;
        let mut largest = 0usize;
        for text in strings {
            if count % policy.checkpoint_batch_elements == 0 {
                self.list_checkpoint()?;
            }
            count = checked_add(count, 1)?;
            if count > policy.max_list_elements {
                return Err(ValueError::ListElementsExceeded);
            }
            self.meter.charge(1)?;
            self.meter.check_metrics(scalar_metrics(text.len()))?;
            bytes = checked_add(bytes, text.len())?;
            largest = largest.max(text.len());
        }
        self.meter.check_candidate_metrics(ValueMetrics {
            logical_nodes: checked_add(count, 1)?,
            logical_slots: count,
            logical_string_bytes: bytes,
            depth: if count == 0 { 1 } else { 2 },
            largest_string_bytes: largest,
        })?;
        self.meter.candidate(Storage {
            nodes: to_u64(count)?
                .checked_add(1)
                .ok_or(ValueError::ArithmeticOverflow)?,
            slots: to_u64(count)?,
            string_bytes: to_u64(bytes)?,
            references: to_u64(count)?,
        })?;
        check_allocation::<CheckedValue>(count)?;
        let array_bytes = to_u64(count)?
            .checked_mul(size_of::<CheckedValue>() as u64)
            .ok_or(ValueError::ArithmeticOverflow)?;
        let next = self
            .list_usage()
            .array_request_bytes
            .checked_add(array_bytes)
            .ok_or(ValueError::ArithmeticOverflow)?;
        if next > policy.max_array_request_bytes {
            return Err(ValueError::ArrayRequestBytesExceeded);
        }
        let batches = count
            .checked_add(policy.checkpoint_batch_elements - 1)
            .ok_or(ValueError::ArithmeticOverflow)?
            / policy.checkpoint_batch_elements;
        let future = to_u64(count)?
            .checked_mul(8)
            .and_then(|n| n.checked_add(bytes as u64))
            .and_then(|n| n.checked_add(9))
            .and_then(|n| n.checked_add((batches as u64).checked_mul(2)?))
            .ok_or(ValueError::ArithmeticOverflow)?;
        if self
            .meter
            .usage
            .work
            .checked_add(future)
            .ok_or(ValueError::ArithmeticOverflow)?
            > self.meter.limits.max_work
        {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::Work,
            });
        }
        Ok(count)
    }

    /// Batch construction: 7 + 3n value work, plus explicit internal checkpoints.
    /// The complete batch is checked before the first element handle is copied.
    pub fn list_from_values(
        &mut self,
        ty: &ListTypeId,
        items: &[CheckedValue],
    ) -> Result<CheckedValue, ValueError> {
        self.list_checkpoint()?;
        self.meter.charge(2)?;
        let schema = self.schema.clone().ok_or(ValueError::MissingSchema)?;
        let element = schema
            .list_element(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
        let mut metrics = scalar_metrics(0);
        let mut largest = Some(items.len());
        let mut program = None;
        let batch = self
            .list
            .as_ref()
            .ok_or(ValueError::ListPolicyRequired)?
            .policy
            .checkpoint_batch_elements;
        for (index, item) in items.iter().enumerate() {
            if index % batch == 0 {
                self.list_checkpoint()?;
            }
            check_input(
                Some(&schema),
                self.list.as_ref(),
                self.program.as_ref(),
                &mut self.meter,
                item,
            )?;
            self.meter.charge(1)?;
            if !matches_list_element(&schema, element, item)? {
                return Err(ValueError::TypeMismatch { index });
            }
            merge_metrics(&mut metrics, item.metrics())?;
            merge_program(&mut program, item.program_identity())?;
            largest = largest.max(item.largest_list_length());
        }
        self.finish_list_slice(ty, items, metrics, largest, program)
    }

    pub fn empty_list(&mut self, ty: &ListTypeId) -> Result<CheckedValue, ValueError> {
        self.list_from_values(ty, &[])
    }

    /// Constant time cached length. Successful value work: 3.
    pub fn list_length(&mut self, value: &CheckedValue) -> Result<i64, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        let ValueRepr::Heap(node) = &value.repr else {
            return Err(wrong_kind(CheckedValueKind::List, value));
        };
        let Payload::List { items, .. } = &node.payload else {
            return Err(wrong_kind(CheckedValueKind::List, value));
        };
        i64::try_from(items.len()).map_err(|_| ValueError::ArithmeticOverflow)
    }

    /// Shares an immutable child, including String. Successful value work: 6.
    #[inline]
    pub fn list_get(
        &mut self,
        value: &CheckedValue,
        index: i64,
    ) -> Result<CheckedValue, ValueError> {
        if let ValueRepr::Heap(node) = &value.repr {
            if node.program.is_none() {
                if let Payload::List { ty, items, .. } = &node.payload {
                    if let Some(i) = usize::try_from(index).ok() {
                        if let (Some(schema), Some(child)) = (self.schema.as_ref(), items.get(i)) {
                            let list_ok = self.fast_list_guard(node.largest_list_length);
                            if list_ok
                                && schema.list_element(ty).is_ok()
                                && self.meter.check_metrics(node.metrics).is_ok()
                                && self.fast_child_valid(child)
                            {
                                let u = &mut self.meter.usage;
                                let l = &self.meter.limits;
                                if let (Some(nw), Some(nr)) = (
                                    u.work.checked_add(6),
                                    u.reference_copies.checked_add(1),
                                ) {
                                    if nw <= l.max_work && nr <= l.max_reference_copies {
                                        u.work = nw;
                                        u.reference_copies = nr;
                                        return Ok(child.clone());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        self.list_get_slow(value, index)
    }

    #[inline(never)]
    fn list_get_slow(
        &mut self,
        value: &CheckedValue,
        index: i64,
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        let ValueRepr::Heap(node) = &value.repr else {
            return Err(wrong_kind(CheckedValueKind::List, value));
        };
        let Payload::List { items, .. } = &node.payload else {
            return Err(wrong_kind(CheckedValueKind::List, value));
        };
        let child = usize::try_from(index)
            .ok()
            .and_then(|i| items.get(i))
            .ok_or(ValueError::ListIndexOutOfBounds {
                index,
                length: items.len(),
            })?;
        self.copy_child(child)
    }

    /// Immutable structural-sharing append.
    /// Small lists (<= 32) keep the exact 10 + 3m fee; larger lists copy only
    /// the tail chunk (<= 32) plus chunk spine handles.
    pub fn list_append(
        &mut self,
        value: &CheckedValue,
        item: &CheckedValue,
    ) -> Result<CheckedValue, ValueError> {
        self.list_checkpoint()?;
        self.meter.charge(2)?;
        let ty = value
            .list_type()
            .ok_or_else(|| wrong_kind(CheckedValueKind::List, value))?;
        self.validate_list_value(value, ty)?;
        let schema = self.schema.as_ref().ok_or(ValueError::MissingSchema)?;
        check_input(
            Some(schema),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            item,
        )?;
        self.meter.charge(1)?;
        let element = schema
            .list_element(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
        if !matches_list_element(schema, element, item)? {
            return Err(ValueError::TypeMismatch { index: 0 });
        }
        let ValueRepr::Heap(node) = &value.repr else {
            unreachable!()
        };
        let Payload::List { items, .. } = &node.payload else {
            unreachable!()
        };
        // Merge only the new occurrence, never traverse the old logical subgraph.
        let mut metrics = value.metrics();
        merge_metrics(&mut metrics, item.metrics())?;
        let old_len = items.len();
        let length = checked_add(old_len, 1)?;
        let copied = if length <= LIST_CHUNK_SIZE {
            self.meter.charge(
                to_u64(old_len)?
                    .checked_mul(2)
                    .ok_or(ValueError::ArithmeticOverflow)?,
            )?;
            length
        } else {
            let tail = old_len & LIST_CHUNK_MASK;
            let tail_copy = if tail == 0 { 1 } else { tail + 1 };
            let spine_copy = (length + LIST_CHUNK_MASK) >> LIST_CHUNK_SHIFT;
            self.meter.charge(to_u64(tail_copy)?)?;
            checked_add(tail_copy, spine_copy)?
        };
        let largest = Some(length)
            .max(value.largest_list_length())
            .max(item.largest_list_length());
        let mut program = value.program_identity().cloned();
        merge_program(&mut program, item.program_identity())?;
        self.commit_persistent_list(
            ty,
            length,
            copied,
            metrics,
            largest,
            program,
            || items.append(item.clone()),
        )
    }

    fn finish_list_slice(
        &mut self,
        ty: &ListTypeId,
        items: &[CheckedValue],
        metrics: ValueMetrics,
        largest: Option<usize>,
        program: Option<ProgramIdentity>,
    ) -> Result<CheckedValue, ValueError> {
        let length = items.len();
        let state = self.list.as_ref().ok_or(ValueError::ListPolicyRequired)?;
        if largest.is_some_and(|n| n > state.policy.max_list_elements) {
            return Err(ValueError::ListElementsExceeded);
        }
        let batch = state.policy.checkpoint_batch_elements;
        i64::try_from(length).map_err(|_| ValueError::ArithmeticOverflow)?;
        check_allocation::<CheckedValue>(length)?;
        let bytes = to_u64(length)?
            .checked_mul(size_of::<CheckedValue>() as u64)
            .ok_or(ValueError::ArithmeticOverflow)?;
        let requested = state
            .usage
            .array_request_bytes
            .checked_add(bytes)
            .ok_or(ValueError::ArithmeticOverflow)?;
        if requested > state.policy.max_array_request_bytes {
            return Err(ValueError::ArrayRequestBytesExceeded);
        }
        self.meter.check_candidate_metrics(metrics)?;
        let count = to_u64(length)?;
        let candidate = self.meter.candidate(Storage {
            nodes: 1,
            slots: count,
            string_bytes: 0,
            references: count,
        })?;
        // Work exhaustion is proved before allocating or copying the first handle.
        // Checkpoints still observe cancellation/deadline during the actual copy.
        let batches = length
            .checked_add(batch - 1)
            .ok_or(ValueError::ArithmeticOverflow)?
            / batch;
        let future = count
            .checked_add(4)
            .and_then(|n| n.checked_add(batches as u64))
            .ok_or(ValueError::ArithmeticOverflow)?;
        let final_work = self
            .meter
            .usage
            .work
            .checked_add(future)
            .ok_or(ValueError::ArithmeticOverflow)?;
        if final_work > self.meter.limits.max_work {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::Work,
            });
        }
        self.meter.charge(1)?; // Array preparation.
        self.meter.charge(count)?; // Actual handle copies, prepaid as one batch.
        self.meter.charge(1)?; // Schema metadata handle.
        self.meter.prepare_node()?;
        // Capacity and work already paid remain visible if a later checkpoint aborts.
        self.list.as_mut().unwrap().usage.array_request_bytes = requested;
        for index in (0..length).step_by(batch) {
            let _ = index;
            self.list_checkpoint()?;
        }
        self.list_checkpoint()?;
        let built = PersistentList::from_slice(items);
        let result = make_aggregate_value(
            Payload::List {
                ty: ty.clone(),
                items: built,
                key_probes: AtomicU8::new(0),
                key_index: OnceLock::new(),
            },
            metrics,
            largest,
            program,
        );
        self.meter.commit(candidate);
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_persistent_list(
        &mut self,
        ty: &ListTypeId,
        length: usize,
        copied: usize,
        metrics: ValueMetrics,
        largest: Option<usize>,
        program: Option<ProgramIdentity>,
        build: impl FnOnce() -> PersistentList,
    ) -> Result<CheckedValue, ValueError> {
        let state = self.list.as_ref().ok_or(ValueError::ListPolicyRequired)?;
        if largest.is_some_and(|n| n > state.policy.max_list_elements) {
            return Err(ValueError::ListElementsExceeded);
        }
        let batch = state.policy.checkpoint_batch_elements;
        i64::try_from(length).map_err(|_| ValueError::ArithmeticOverflow)?;
        check_allocation::<CheckedValue>(copied)?;
        let bytes = to_u64(copied)?
            .checked_mul(size_of::<CheckedValue>() as u64)
            .ok_or(ValueError::ArithmeticOverflow)?;
        let requested = state
            .usage
            .array_request_bytes
            .checked_add(bytes)
            .ok_or(ValueError::ArithmeticOverflow)?;
        if requested > state.policy.max_array_request_bytes {
            return Err(ValueError::ArrayRequestBytesExceeded);
        }
        self.meter.check_candidate_metrics(metrics)?;
        let count = to_u64(copied)?;
        let candidate = self.meter.candidate(Storage {
            nodes: 1,
            slots: count,
            string_bytes: 0,
            references: count,
        })?;
        let batches = copied
            .checked_add(batch - 1)
            .ok_or(ValueError::ArithmeticOverflow)?
            / batch;
        let future = count
            .checked_add(4)
            .and_then(|n| n.checked_add(batches as u64))
            .ok_or(ValueError::ArithmeticOverflow)?;
        let final_work = self
            .meter
            .usage
            .work
            .checked_add(future)
            .ok_or(ValueError::ArithmeticOverflow)?;
        if final_work > self.meter.limits.max_work {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::Work,
            });
        }
        self.meter.charge(1)?; // Array preparation.
        self.meter.charge(count)?; // Actual handle copies, prepaid as one batch.
        self.meter.charge(1)?; // Schema metadata handle.
        self.meter.prepare_node()?;
        self.list.as_mut().unwrap().usage.array_request_bytes = requested;
        for _ in (0..copied).step_by(batch) {
            self.list_checkpoint()?;
        }
        self.list_checkpoint()?;
        let built = build();
        let result = make_aggregate_value(
            Payload::List {
                ty: ty.clone(),
                items: built,
                key_probes: AtomicU8::new(0),
                key_index: OnceLock::new(),
            },
            metrics,
            largest,
            program,
        );
        self.meter.commit(candidate);
        Ok(result)
    }

    pub(crate) fn bind_execution(&mut self, control: &crate::ExecutionLimits) {
        self.execution = Some(control.clone());
    }

    fn checkpoint(&self) -> Result<(), ValueError> {
        match &self.execution {
            Some(control) => crate::checked_control::list_checkpoint(control),
            None => Ok(()),
        }
    }

    pub(crate) fn bind_program(&mut self, program: &ProgramIdentity) -> Result<(), ValueError> {
        if self
            .program
            .as_ref()
            .is_some_and(|existing| existing != program)
        {
            return Err(ValueError::ForeignProgram);
        }
        self.program = Some(program.clone());
        Ok(())
    }

    /// Constructs a callable by copying each captured immutable handle once.
    pub fn closure(
        &mut self,
        verified: &VerifiedProgram,
        ty: &SchemaTypeId,
        target: FunctionId,
        captures: &[CheckedValue],
        origin: Span,
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        if self
            .program
            .as_ref()
            .is_some_and(|identity| identity != verified.identity())
        {
            return Err(ValueError::ForeignProgram);
        }
        let schema = self.schema.clone().ok_or(ValueError::MissingSchema)?;
        let (parameters, result) = schema
            .function_signature(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
        let signature = verified
            .program()
            .signatures()
            .and_then(|signatures| signatures.get(target.index()))
            .ok_or(ValueError::InvalidFunction)?;
        if captures.len().checked_add(parameters.len()) != Some(signature.parameter_types.len()) {
            return Err(ValueError::FunctionSignatureMismatch);
        }
        let program_schema = verified
            .program()
            .schema()
            .ok_or(ValueError::MissingSchema)?;
        program_schema
            .function_signature(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
        for (raw, expected) in parameters
            .iter()
            .zip(&signature.parameter_types[captures.len()..])
        {
            self.meter.charge(to_u64(
                schema
                    .declaration_count()
                    .saturating_add(schema.list_type_count())
                    .saturating_add(1),
            )?)?;
            if schema
                .bind_type(*raw)
                .map_err(|_| ValueError::ForeignSchema)?
                != *expected
            {
                return Err(ValueError::FunctionSignatureMismatch);
            }
        }
        self.meter.charge(to_u64(checked_add(
            checked_add(schema.declaration_count(), schema.list_type_count())?,
            1,
        )?)?)?;
        let expected_result = match result {
            Some(raw) => schema
                .bind_type(raw)
                .map_err(|_| ValueError::ForeignSchema)?,
            None => Type::Unit,
        };
        if expected_result != signature.return_type {
            return Err(ValueError::FunctionSignatureMismatch);
        }
        let mut metrics = scalar_metrics(0);
        let mut largest = None;
        for (index, (capture, expected)) in
            captures.iter().zip(&signature.parameter_types).enumerate()
        {
            if index % 64 == 0 {
                self.checkpoint()?;
            }
            self.validate_type(capture, expected)?;
            if capture
                .program_identity()
                .is_some_and(|program| program != verified.identity())
            {
                return Err(ValueError::ForeignProgram);
            }
            merge_metrics(&mut metrics, capture.metrics())?;
            largest = largest.max(capture.largest_list_length());
        }
        self.meter.check_candidate_metrics(metrics)?;
        check_allocation::<CheckedValue>(captures.len())?;
        let count = to_u64(captures.len())?;
        let candidate = self.meter.candidate(Storage {
            nodes: 1,
            slots: count,
            string_bytes: 0,
            references: count,
        })?;
        self.meter
            .charge(count.checked_add(3).ok_or(ValueError::ArithmeticOverflow)?)?;
        let mut environment = Vec::with_capacity(captures.len());
        for (index, capture) in captures.iter().enumerate() {
            if index % 64 == 0 {
                self.checkpoint()?;
            }
            environment.push(capture.clone());
        }
        self.checkpoint()?;
        let value = make_aggregate_value(
            Payload::Function {
                ty: ty.clone(),
                program: verified.identity().clone(),
                target,
                captures: environment,
                origin,
            },
            metrics,
            largest,
            Some(verified.identity().clone()),
        );
        self.meter.commit(candidate);
        Ok(value)
    }

    /// Reads a callable without copying its environment or invoking its target.
    pub fn function_parts<'a>(
        &mut self,
        value: &'a CheckedValue,
        program: &ProgramIdentity,
    ) -> Result<(FunctionId, &'a [CheckedValue], Span), ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            Some(program),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        let ValueRepr::Heap(node) = &value.repr else {
            return Err(wrong_kind(CheckedValueKind::Function, value));
        };
        match &node.payload {
            Payload::Function {
                program: actual,
                target,
                captures,
                origin,
                ..
            } if actual == program => Ok((*target, captures, *origin)),
            Payload::Function { .. } => Err(ValueError::ForeignProgram),
            _ => Err(wrong_kind(CheckedValueKind::Function, value)),
        }
    }

    /// Bounded first-match lookup for a primitive field of an immutable struct List.
    pub fn list_find_key(
        &mut self,
        value: &CheckedValue,
        field: usize,
        key: &CheckedValue,
    ) -> Result<i64, ValueError> {
        self.list_checkpoint()?;
        let ty = value
            .list_type()
            .ok_or_else(|| wrong_kind(CheckedValueKind::List, value))?;
        self.validate_list_value(value, ty)?;
        let schema = self.schema.as_ref().ok_or(ValueError::MissingSchema)?;
        let RawListElement::Named(raw) = schema
            .list_element(ty)
            .map_err(|_| ValueError::ForeignSchema)?
        else {
            return Err(ValueError::ExpectedTypeMismatch);
        };
        self.meter.charge(
            to_u64(schema.declaration_count())?
                .checked_add(1)
                .ok_or(ValueError::ArithmeticOverflow)?,
        )?;
        let entry = schema.type_id(raw).ok_or(ValueError::ForeignSchema)?;
        let RawDeclKind::Struct(fields) = &schema
            .declaration(&entry)
            .map_err(|_| ValueError::ForeignSchema)?
            .kind
        else {
            return Err(ValueError::ExpectedTypeMismatch);
        };
        let expected = fields
            .get(field)
            .ok_or(ValueError::FieldOutOfBounds { index: field })?
            .ty;
        if !matches!(
            expected,
            RawType::Int | RawType::Float | RawType::Bool | RawType::String
        ) {
            return Err(ValueError::ExpectedTypeMismatch);
        }
        check_input(
            Some(schema),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            key,
        )?;
        if !matches_type(schema, expected, key)? {
            return Err(ValueError::ExpectedTypeMismatch);
        }
        let ValueRepr::Heap(node) = &value.repr else {
            unreachable!()
        };
        let Payload::List {
            items,
            key_probes,
            key_index,
            ..
        } = &node.payload
        else {
            unreachable!()
        };
        // O(1) lazy HashDoS-resistant index for Map<K, V> (field 0) on lists with >= 16 entries.
        // Uses 2nd-probe promotion so single-probe intermediate Lists during `map_put` loops pay
        // zero HashMap allocation overhead, while reused Maps build the index once and serve all
        // subsequent `map_get` / `map_contains` queries in O(1) time.
        if field == 0 && items.len() >= LIST_KEY_INDEX_THRESHOLD {
            if let Some(index_map) = key_index.get() {
                self.meter.charge(PrimitiveKey::key_work(key))?;
                let found = PrimitiveKey::from_value(key)
                    .and_then(|k| index_map.get(&k).copied());
                self.list_checkpoint()?;
                return match found {
                    Some(idx) => i64::try_from(idx).map_err(|_| ValueError::ArithmeticOverflow),
                    None => Ok(-1),
                };
            }
            if key_probes.load(Ordering::Relaxed) == 0 {
                key_probes.store(1, Ordering::Relaxed);
                // Fall through to single zero-allocation linear scan on 1st probe.
            } else {
                let batch = self
                    .list
                    .as_ref()
                    .ok_or(ValueError::ListPolicyRequired)?
                    .policy
                    .checkpoint_batch_elements;
                let mut built = HashMap::with_capacity(items.len());
                for (index, item) in items.iter().enumerate() {
                    if index % batch == 0 {
                        self.list_checkpoint()?;
                    }
                    self.meter.charge(2)?;
                    let ValueRepr::Heap(item_node) = &item.repr else {
                        return Err(ValueError::ExpectedTypeMismatch);
                    };
                    let Payload::Struct { fields, .. } = &item_node.payload else {
                        return Err(ValueError::ExpectedTypeMismatch);
                    };
                    let candidate = fields
                        .get(field)
                        .ok_or(ValueError::FieldOutOfBounds { index: field })?;
                    if let Some(pk) = PrimitiveKey::from_value(candidate) {
                        built.entry(pk).or_insert(index);
                    } else {
                        return Err(ValueError::ExpectedTypeMismatch);
                    }
                }
                let found = PrimitiveKey::from_value(key).and_then(|k| built.get(&k).copied());
                let _ = key_index.set(Box::new(built));
                self.list_checkpoint()?;
                return match found {
                    Some(idx) => i64::try_from(idx).map_err(|_| ValueError::ArithmeticOverflow),
                    None => Ok(-1),
                };
            }
        }
        let batch = self
            .list
            .as_ref()
            .ok_or(ValueError::ListPolicyRequired)?
            .policy
            .checkpoint_batch_elements;
        for (index, item) in items.iter().enumerate() {
            if index % batch == 0 {
                self.list_checkpoint()?;
            }
            self.meter.charge(2)?;
            let ValueRepr::Heap(item_node) = &item.repr else {
                return Err(ValueError::ExpectedTypeMismatch);
            };
            let Payload::Struct { fields, .. } = &item_node.payload else {
                return Err(ValueError::ExpectedTypeMismatch);
            };
            let candidate = fields
                .get(field)
                .ok_or(ValueError::FieldOutOfBounds { index: field })?;
            if self.primitive_key_equals(candidate, key)? {
                return i64::try_from(index).map_err(|_| ValueError::ArithmeticOverflow);
            }
        }
        self.list_checkpoint()?;
        Ok(-1)
    }

    fn primitive_key_equals(
        &mut self,
        left: &CheckedValue,
        right: &CheckedValue,
    ) -> Result<bool, ValueError> {
        self.meter.charge(1)?;
        Ok(match (&left.repr, &right.repr) {
            (ValueRepr::Int(left), ValueRepr::Int(right)) => left == right,
            (ValueRepr::Float(left), ValueRepr::Float(right)) => left == right,
            (ValueRepr::Bool(left), ValueRepr::Bool(right)) => left == right,
            (ValueRepr::Heap(left), ValueRepr::Heap(right)) => {
                match (&left.payload, &right.payload) {
                    (Payload::String(left), Payload::String(right)) => {
                        if left.len() != right.len() {
                            return Ok(false);
                        }
                        for (left, right) in left
                            .as_bytes()
                            .chunks(1024)
                            .zip(right.as_bytes().chunks(1024))
                        {
                            self.list_checkpoint()?;
                            self.meter.charge(to_u64(left.len())?)?;
                            if left != right {
                                return Ok(false);
                            }
                        }
                        true
                    }
                    _ => return Err(ValueError::ExpectedTypeMismatch),
                }
            }
            _ => return Err(ValueError::ExpectedTypeMismatch),
        })
    }

    pub fn list_set(
        &mut self,
        value: &CheckedValue,
        index: i64,
        item: &CheckedValue,
    ) -> Result<CheckedValue, ValueError> {
        self.rebuild_list(value, index, Some(item))
    }

    pub fn list_remove(
        &mut self,
        value: &CheckedValue,
        index: i64,
    ) -> Result<CheckedValue, ValueError> {
        self.rebuild_list(value, index, None)
    }

    fn rebuild_list(
        &mut self,
        value: &CheckedValue,
        index: i64,
        replacement: Option<&CheckedValue>,
    ) -> Result<CheckedValue, ValueError> {
        self.list_checkpoint()?;
        self.meter.charge(1)?;
        let ty = value
            .list_type()
            .ok_or_else(|| wrong_kind(CheckedValueKind::List, value))?;
        self.validate_list_value(value, ty)?;
        let ValueRepr::Heap(node) = &value.repr else {
            unreachable!()
        };
        let Payload::List { items, .. } = &node.payload else {
            unreachable!()
        };
        let old_len = items.len();
        let position = usize::try_from(index)
            .ok()
            .filter(|position| *position < old_len)
            .ok_or(ValueError::ListIndexOutOfBounds {
                index,
                length: old_len,
            })?;
        if let Some(item) = replacement {
            let schema = self.schema.as_ref().ok_or(ValueError::MissingSchema)?;
            check_input(
                Some(schema),
                self.list.as_ref(),
                self.program.as_ref(),
                &mut self.meter,
                item,
            )?;
            let element = schema
                .list_element(ty)
                .map_err(|_| ValueError::ForeignSchema)?;
            if !matches_list_element(schema, element, item)? {
                return Err(ValueError::TypeMismatch { index: position });
            }
        }
        let new_len = if replacement.is_some() {
            old_len
        } else {
            old_len - 1
        };
        let old_item = items.get(position).expect("validated index");
        let old_metrics = value.metrics();
        let old_child = old_item.metrics();

        // Incremental O(1) metrics update when replacing an element that does
        // not uniquely determine the list's max depth, max string, or program.
        if let Some(item) = replacement {
            let new_child = item.metrics();
            let depth_safe = old_child.depth + 1 < old_metrics.depth
                || new_child.depth >= old_child.depth;
            let string_safe = old_child.largest_string_bytes < old_metrics.largest_string_bytes
                || new_child.largest_string_bytes >= old_child.largest_string_bytes;
            let list_len_safe = old_item
                .largest_list_length()
                .is_none_or(|n| n <= new_len || item.largest_list_length().is_some_and(|m| m >= n));
            let program_safe = old_item.program_identity().is_none();
            if depth_safe && string_safe && list_len_safe && program_safe {
                let metrics = ValueMetrics {
                    logical_nodes: checked_add(
                        old_metrics.logical_nodes - old_child.logical_nodes,
                        new_child.logical_nodes,
                    )?,
                    logical_slots: checked_add(
                        old_metrics.logical_slots - old_child.logical_slots,
                        new_child.logical_slots,
                    )?,
                    logical_string_bytes: checked_add(
                        old_metrics.logical_string_bytes - old_child.logical_string_bytes,
                        new_child.logical_string_bytes,
                    )?,
                    depth: old_metrics.depth.max(checked_add(new_child.depth, 1)?),
                    largest_string_bytes: old_metrics
                        .largest_string_bytes
                        .max(new_child.largest_string_bytes),
                };
                let largest = Some(new_len)
                    .max(value.largest_list_length())
                    .max(item.largest_list_length());
                let mut program = value.program_identity().cloned();
                merge_program(&mut program, item.program_identity())?;
                let copied = if new_len <= LIST_CHUNK_SIZE {
                    new_len
                } else {
                    let chunk_len = items.chunks[position >> LIST_CHUNK_SHIFT].len();
                    checked_add(chunk_len, items.chunks.len())?
                };
                self.meter.charge(to_u64(copied)?)?;
                return self.commit_persistent_list(
                    ty,
                    new_len,
                    copied,
                    metrics,
                    largest,
                    program,
                    || items.set(position, item.clone()),
                );
            }
        }

        let mut metrics = scalar_metrics(0);
        let mut largest = Some(new_len);
        let mut program = None;
        let batch = self
            .list
            .as_ref()
            .ok_or(ValueError::ListPolicyRequired)?
            .policy
            .checkpoint_batch_elements;
        let mut seen = 0usize;
        for (idx, child) in items.iter().enumerate() {
            let effective = if idx == position {
                match replacement {
                    Some(item) => item,
                    None => continue,
                }
            } else {
                child
            };
            if seen % batch == 0 {
                self.list_checkpoint()?;
            }
            seen += 1;
            self.meter.charge(1)?;
            merge_metrics(&mut metrics, effective.metrics())?;
            merge_program(&mut program, effective.program_identity())?;
            largest = largest.max(effective.largest_list_length());
        }
        let copied = if let Some(_) = replacement {
            if new_len <= LIST_CHUNK_SIZE {
                new_len
            } else {
                let chunk_len = items.chunks[position >> LIST_CHUNK_SHIFT].len();
                checked_add(chunk_len, items.chunks.len())?
            }
        } else if old_len <= LIST_CHUNK_SIZE {
            new_len
        } else {
            let chunk_index = position >> LIST_CHUNK_SHIFT;
            let suffix_items = new_len.saturating_sub(chunk_index << LIST_CHUNK_SHIFT);
            checked_add(chunk_index, suffix_items)?
        };
        self.commit_persistent_list(
            ty,
            new_len,
            copied,
            metrics,
            largest,
            program,
            || match replacement {
                Some(item) => items.set(position, item.clone()),
                None => items.remove(position),
            },
        )
    }

    /// Copies the original UTF-8 bytes. Successful cost: 5 + byte length.
    pub fn string(&mut self, value: &str) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        let metrics = scalar_metrics(value.len());
        self.meter.check_candidate_metrics(metrics)?;
        let candidate = self.meter.candidate(Storage {
            nodes: 1,
            slots: 0,
            string_bytes: to_u64(value.len())?,
            references: 0,
        })?;
        self.meter.charge(1)?; // String-buffer preparation, including empty.
        check_allocation::<u8>(value.len())?;
        self.meter.charge(to_u64(value.len())?)?;
        self.meter.prepare_node()?;
        let result = make_value(Payload::String(value.to_owned()), metrics);
        self.meter.commit(candidate);
        Ok(result)
    }

    /// Successful cost: 4. Zero heap allocation via inline ValueRepr.
    #[inline(always)]
    pub fn boolean(&mut self, value: bool) -> Result<CheckedValue, ValueError> {
        self.inline_scalar(ValueRepr::Bool(value))
    }

    /// Successful cost: 4. Zero heap allocation via inline ValueRepr.
    #[inline(always)]
    pub fn integer(&mut self, value: i64) -> Result<CheckedValue, ValueError> {
        self.inline_scalar(ValueRepr::Int(value))
    }

    /// Successful cost: 4. Zero heap allocation via inline ValueRepr.
    #[inline(always)]
    pub fn float(&mut self, value: lyi_hir::FiniteFloat) -> Result<CheckedValue, ValueError> {
        self.inline_scalar(ValueRepr::Float(value))
    }

    /// The fixed inline OptionInt representation; successful cost: 4.
    #[inline(always)]
    pub fn option_int(&mut self, value: Option<i64>) -> Result<CheckedValue, ValueError> {
        self.inline_scalar(match value {
            Some(v) => ValueRepr::OptionSomeInt(v),
            None => ValueRepr::OptionNoneInt,
        })
    }

    /// The fixed inline ResultInt::Ok representation; successful cost: 4.
    #[inline(always)]
    pub fn result_ok_int(&mut self, value: i64) -> Result<CheckedValue, ValueError> {
        self.inline_scalar(ValueRepr::ResultOkInt(value))
    }

    /// Copies message bytes and retains the original operation span.
    /// Successful cost: 5 + UTF-8 byte length; the origin is not a child slot.
    pub fn result_err_int(
        &mut self,
        message: &str,
        origin: Span,
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        let metrics = scalar_metrics(message.len());
        self.meter.check_candidate_metrics(metrics)?;
        let candidate = self.meter.candidate(Storage {
            nodes: 1,
            slots: 0,
            string_bytes: to_u64(message.len())?,
            references: 0,
        })?;
        self.meter.charge(1)?; // Message-buffer preparation, including empty.
        check_allocation::<u8>(message.len())?;
        self.meter.charge(to_u64(message.len())?)?;
        self.meter.prepare_node()?;
        let result = make_value(
            Payload::ResultErrInt(FixedResultError {
                message: message.to_owned(),
                origin,
            }),
            metrics,
        );
        self.meter.commit(candidate);
        Ok(result)
    }

    #[inline(always)]
    fn inline_scalar(&mut self, repr: ValueRepr) -> Result<CheckedValue, ValueError> {
        // Fast path: 4 work + 1 stored node, zero overflow/limit breach (99.999% of calls).
        let u = &mut self.meter.usage;
        let l = &self.meter.limits;
        if let (Some(nw), Some(nn)) = (u.work.checked_add(4), u.stored_nodes.checked_add(1)) {
            if nw <= l.max_work
                && nn <= l.max_stored_nodes
                && l.max_logical_nodes >= 1
                && l.max_depth >= 1
            {
                u.work = nw;
                u.stored_nodes = nn;
                return Ok(CheckedValue { repr });
            }
        }
        self.inline_scalar_slow(repr)
    }

    #[cold]
    #[inline(never)]
    fn inline_scalar_slow(&mut self, repr: ValueRepr) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        self.meter.charge(1)?;
        self.meter.check_scalar_zero_metrics()?;
        let candidate = self.meter.candidate(Storage::node())?;
        self.meter.prepare_node()?;
        self.meter.commit(candidate);
        Ok(CheckedValue { repr })
    }

    /// Constructs fields in declaration order; successful cost: 7 + 3m.
    pub fn structure(
        &mut self,
        ty: &SchemaTypeId,
        values: &[CheckedValue],
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        self.meter.charge(1)?; // Root schema/kind/count checks.
        let schema = self.schema.as_ref().ok_or(ValueError::MissingSchema)?;
        let declaration = schema
            .declaration(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
        let RawDeclKind::Struct(fields) = &declaration.kind else {
            return Err(ValueError::WrongKind {
                expected: CheckedValueKind::Struct,
                actual: CheckedValueKind::Enum,
            });
        };
        if fields.len() != values.len() {
            return Err(ValueError::FieldCount {
                expected: fields.len(),
                actual: values.len(),
            });
        }
        let mut metrics = scalar_metrics(0);
        for (index, (field, value)) in fields.iter().zip(values).enumerate() {
            check_input(
                Some(schema),
                self.list.as_ref(),
                self.program.as_ref(),
                &mut self.meter,
                value,
            )?;
            self.meter.charge(1)?; // Expected type and cached metric merge.
            if !matches_type(schema, field.ty, value)? {
                return Err(ValueError::TypeMismatch { index });
            }
            merge_metrics(&mut metrics, value.metrics())?;
        }
        self.aggregate(ty, None, values, metrics)
    }

    /// Constructs a variant with ordered payloads; successful cost: 7 + 3m.
    pub fn enumeration(
        &mut self,
        ty: &SchemaTypeId,
        variant: usize,
        values: &[CheckedValue],
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        self.meter.charge(1)?;
        let schema = self.schema.as_ref().ok_or(ValueError::MissingSchema)?;
        let declaration = schema
            .declaration(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
        let RawDeclKind::Enum(variants) = &declaration.kind else {
            return Err(ValueError::WrongKind {
                expected: CheckedValueKind::Enum,
                actual: CheckedValueKind::Struct,
            });
        };
        let declaration = variants
            .get(variant)
            .ok_or(ValueError::VariantOutOfBounds { index: variant })?;
        if declaration.payloads.len() != values.len() {
            return Err(ValueError::PayloadCount {
                expected: declaration.payloads.len(),
                actual: values.len(),
            });
        }
        let mut metrics = scalar_metrics(0);
        for (index, (expected, value)) in declaration.payloads.iter().zip(values).enumerate() {
            check_input(
                Some(schema),
                self.list.as_ref(),
                self.program.as_ref(),
                &mut self.meter,
                value,
            )?;
            self.meter.charge(1)?;
            if !matches_type(schema, *expected, value)? {
                return Err(ValueError::TypeMismatch { index });
            }
            merge_metrics(&mut metrics, value.metrics())?;
        }
        self.aggregate(ty, Some(variant), values, metrics)
    }

    fn aggregate(
        &mut self,
        ty: &SchemaTypeId,
        variant: Option<usize>,
        values: &[CheckedValue],
        metrics: ValueMetrics,
    ) -> Result<CheckedValue, ValueError> {
        self.meter.check_candidate_metrics(metrics)?;
        let count = to_u64(values.len())?;
        let candidate = self.meter.candidate(Storage {
            nodes: 1,
            slots: count,
            string_bytes: 0,
            references: count,
        })?;
        self.meter.charge(1)?; // Member-buffer preparation, including empty.
        check_allocation::<CheckedValue>(values.len())?;
        self.meter.charge(count)?; // Every cloned child value handle.
        self.meter.charge(1)?; // Nominal metadata Arc copy, not a value copy.
        self.meter.prepare_node()?;
        let mut children = Vec::with_capacity(values.len());
        let mut largest_list_length = None;
        let mut program = None;
        for value in values {
            merge_program(&mut program, value.program_identity())?;
            largest_list_length = largest_list_length.max(value.largest_list_length());
            children.push(value.clone());
        }
        let payload = match variant {
            None => Payload::Struct {
                ty: ty.clone(),
                fields: children,
            },
            Some(variant) => Payload::Enum {
                ty: ty.clone(),
                variant,
                payloads: children,
            },
        };
        let result = make_aggregate_value(payload, metrics, largest_list_length, program);
        self.meter.commit(candidate);
        Ok(result)
    }

    /// Zero-clone move construction for `OP_CONSTRUCT_STRUCT` directly from the
    /// VM operand stack. Validates every field and charges the exact `7 + 3m`
    /// work budget before moving children out of `operands[start..]`; falls back
    /// to the step-by-step path on any failure so exact error ordering and usage
    /// boundaries stay bit-for-bit identical.
    pub(crate) fn structure_from_stack(
        &mut self,
        ty: &SchemaTypeId,
        operands: &mut Vec<CheckedValue>,
        start: usize,
    ) -> Result<CheckedValue, ValueError> {
        if let Some(value) = self.try_construct_owned_fast(ty, None, operands, start) {
            return Ok(value);
        }
        let value = self.structure(ty, &operands[start..])?;
        operands.truncate(start);
        Ok(value)
    }

    /// Zero-clone move construction for `OP_CONSTRUCT_ENUM` directly from the
    /// VM operand stack, preserving exact `7 + 3m` value work and error parity.
    pub(crate) fn enumeration_from_stack(
        &mut self,
        ty: &SchemaTypeId,
        variant: usize,
        operands: &mut Vec<CheckedValue>,
        start: usize,
    ) -> Result<CheckedValue, ValueError> {
        if let Some(value) = self.try_construct_owned_fast(ty, Some(variant), operands, start) {
            return Ok(value);
        }
        let value = self.enumeration(ty, variant, &operands[start..])?;
        operands.truncate(start);
        Ok(value)
    }

    #[inline]
    fn try_construct_owned_fast(
        &mut self,
        ty: &SchemaTypeId,
        variant: Option<usize>,
        operands: &mut Vec<CheckedValue>,
        start: usize,
    ) -> Option<CheckedValue> {
        let slice = operands.get(start..)?;
        let count_usize = slice.len();
        let count = u64::try_from(count_usize).ok()?;
        let work_cost = 7u64.checked_add(count.checked_mul(3)?)?;
        let l = &self.meter.limits;
        let u = &self.meter.usage;
        let nw = u.work.checked_add(work_cost)?;
        let nn = u.stored_nodes.checked_add(1)?;
        let ns = u.stored_slots.checked_add(count)?;
        let nr = u.reference_copies.checked_add(count)?;
        if nw > l.max_work
            || nn > l.max_stored_nodes
            || ns > l.max_stored_slots
            || nr > l.max_reference_copies
        {
            return None;
        }
        check_allocation::<CheckedValue>(count_usize).ok()?;
        check_allocation::<Node>(1).ok()?;
        let schema = self.schema.as_ref()?;
        let declaration = schema.declaration(ty).ok()?;

        let mut metrics = scalar_metrics(0);
        let mut largest_list_length: Option<usize> = None;
        match (variant, &declaration.kind) {
            (None, RawDeclKind::Struct(fields)) if fields.len() == count_usize => {
                for (field, value) in fields.iter().zip(slice) {
                    if !self.fast_child_valid(value) {
                        return None;
                    }
                    if !matches_type(schema, field.ty, value).ok()? {
                        return None;
                    }
                    merge_metrics(&mut metrics, value.metrics()).ok()?;
                    largest_list_length = largest_list_length.max(value.largest_list_length());
                }
            }
            (Some(v_idx), RawDeclKind::Enum(variants)) => {
                let vdecl = variants.get(v_idx)?;
                if vdecl.payloads.len() != count_usize {
                    return None;
                }
                for (expected, value) in vdecl.payloads.iter().zip(slice) {
                    if !self.fast_child_valid(value) {
                        return None;
                    }
                    if !matches_type(schema, *expected, value).ok()? {
                        return None;
                    }
                    merge_metrics(&mut metrics, value.metrics()).ok()?;
                    largest_list_length = largest_list_length.max(value.largest_list_length());
                }
            }
            _ => return None,
        }
        if self.meter.check_metrics(metrics).is_err() {
            return None;
        }

        // All checks succeeded: charge exact 7 + 3m cost in one shot and MOVE
        // children out of `operands` with zero `CheckedValue::clone()` / Arc churn.
        self.meter.usage.work = nw;
        self.meter.usage.stored_nodes = nn;
        self.meter.usage.stored_slots = ns;
        self.meter.usage.reference_copies = nr;
        let children: Vec<CheckedValue> = operands.drain(start..).collect();
        let payload = match variant {
            None => Payload::Struct {
                ty: ty.clone(),
                fields: children,
            },
            Some(v_idx) => Payload::Enum {
                ty: ty.clone(),
                variant: v_idx,
                payloads: children,
            },
        };
        Some(make_aggregate_value(payload, metrics, largest_list_length, None))
    }

    #[inline(always)]
    fn fast_list_guard(&self, largest_list_length: Option<usize>) -> bool {
        let Some(length) = largest_list_length else {
            return true;
        };
        let Some(state) = self.list.as_ref() else {
            return false;
        };
        if length > state.policy.max_list_elements {
            return false;
        }
        crate::checked_control::list_checkpoint_throttled(
            &state.control,
            &state.deadline_countdown,
        )
        .is_ok()
    }

    #[inline(always)]
    fn fast_child_valid(&self, child: &CheckedValue) -> bool {
        let l = &self.meter.limits;
        match &child.repr {
            ValueRepr::Heap(cnode) => {
                if cnode.program.is_some() {
                    return false;
                }
                if !self.fast_list_guard(cnode.largest_list_length) {
                    return false;
                }
                match &cnode.payload {
                    Payload::String(text) => {
                        let n = text.len();
                        n <= l.max_string_bytes
                            && n <= l.max_logical_string_bytes
                            && l.max_logical_nodes >= 1
                            && l.max_depth >= 1
                    }
                    Payload::Struct { ty, .. } | Payload::Enum { ty, .. } => {
                        self.schema
                            .as_ref()
                            .is_some_and(|s| s.declaration(ty).is_ok())
                            && self.meter.check_metrics(cnode.metrics).is_ok()
                    }
                    Payload::List { ty, .. } => {
                        self.schema
                            .as_ref()
                            .is_some_and(|s| s.list_element(ty).is_ok())
                            && self.meter.check_metrics(cnode.metrics).is_ok()
                    }
                    Payload::Function { .. } | Payload::ResultErrInt(_) => false,
                }
            }
            _ => l.max_logical_nodes >= 1 && l.max_depth >= 1,
        }
    }

    #[inline(always)]
    pub(crate) fn commit_fast_batch(&mut self, val_work: u64, stored_nodes: u64, ref_copies: u64) {
        self.meter.usage.work += val_work;
        self.meter.usage.stored_nodes += stored_nodes;
        self.meter.usage.reference_copies += ref_copies;
    }

    #[inline(always)]
    pub(crate) fn fast_window_headroom(&self) -> u64 {
        let l = &self.meter.limits;
        if l.max_logical_nodes < 1 || l.max_depth < 1 {
            return 0;
        }
        let u = &self.meter.usage;
        // Conservative power-of-two shift (/16 <= /12): 1-cycle shr instead of 64-bit div.
        let rem_work = l.max_work.saturating_sub(u.work) >> 4;
        let rem_nodes = l.max_stored_nodes.saturating_sub(u.stored_nodes);
        let rem_refs = l.max_reference_copies.saturating_sub(u.reference_copies);
        rem_work.min(rem_nodes).min(rem_refs)
    }

    #[inline(always)]
    pub(crate) fn string_within_limits(&self, byte_len: usize) -> bool {
        let l = &self.meter.limits;
        byte_len <= l.max_string_bytes && byte_len <= l.max_logical_string_bytes
    }

    #[inline(always)]
    pub(crate) fn try_charge_scalar_const(&mut self) -> bool {
        let u = &mut self.meter.usage;
        let l = &self.meter.limits;
        if let (Some(nw), Some(nn)) = (u.work.checked_add(4), u.stored_nodes.checked_add(1)) {
            if nw <= l.max_work
                && nn <= l.max_stored_nodes
                && l.max_logical_nodes >= 1
                && l.max_depth >= 1
            {
                u.work = nw;
                u.stored_nodes = nn;
                return true;
            }
        }
        false
    }

    #[inline(always)]
    pub(crate) fn try_charge_scalar_binop(&mut self) -> bool {
        let u = &mut self.meter.usage;
        let l = &self.meter.limits;
        if let (Some(nw), Some(nn)) = (u.work.checked_add(10), u.stored_nodes.checked_add(1)) {
            if nw <= l.max_work
                && nn <= l.max_stored_nodes
                && l.max_logical_nodes >= 1
                && l.max_depth >= 1
            {
                u.work = nw;
                u.stored_nodes = nn;
                return true;
            }
        }
        false
    }

    #[inline(always)]
    pub(crate) fn try_charge_scalar_unary(&mut self) -> bool {
        let u = &mut self.meter.usage;
        let l = &self.meter.limits;
        if let (Some(nw), Some(nn)) = (u.work.checked_add(7), u.stored_nodes.checked_add(1)) {
            if nw <= l.max_work
                && nn <= l.max_stored_nodes
                && l.max_logical_nodes >= 1
                && l.max_depth >= 1
            {
                u.work = nw;
                u.stored_nodes = nn;
                return true;
            }
        }
        false
    }

    #[inline(always)]
    pub(crate) fn can_copy_aggregate_in_window(&self, value: &CheckedValue) -> bool {
        let ValueRepr::Heap(node) = &value.repr else {
            return false;
        };
        match &node.payload {
            Payload::Struct { ty, .. } | Payload::Enum { ty, .. } => {
                node.program.is_none()
                    && node.largest_list_length.is_none()
                    && self
                        .schema
                        .as_ref()
                        .is_some_and(|s| s.declaration(ty).is_ok())
                    && self.meter.check_metrics(node.metrics).is_ok()
            }
            _ => false,
        }
    }

    #[inline(always)]
    pub(crate) fn try_charge_as_scalar(&mut self) -> bool {
        let u = &mut self.meter.usage;
        let l = &self.meter.limits;
        if let Some(nw) = u.work.checked_add(3) {
            if nw <= l.max_work && l.max_logical_nodes >= 1 && l.max_depth >= 1 {
                u.work = nw;
                return true;
            }
        }
        false
    }

    /// A metered Arc copy, never a deep copy. Successful cost: 4.
    #[inline(always)]
    pub fn copy(&mut self, value: &CheckedValue) -> Result<CheckedValue, ValueError> {
        let u = &mut self.meter.usage;
        let l = &self.meter.limits;
        match &value.repr {
            ValueRepr::Heap(node) => {
                if let Payload::String(text) = &node.payload {
                    let n = text.len();
                    if let (Some(nw), Some(nr)) = (
                        u.work.checked_add(4),
                        u.reference_copies.checked_add(1),
                    ) {
                        if nw <= l.max_work
                            && nr <= l.max_reference_copies
                            && n <= l.max_string_bytes
                            && n <= l.max_logical_string_bytes
                            && l.max_logical_nodes >= 1
                            && l.max_depth >= 1
                        {
                            u.work = nw;
                            u.reference_copies = nr;
                            return Ok(value.clone());
                        }
                    }
                }
            }
            _ => {
                if let (Some(nw), Some(nr)) = (
                    u.work.checked_add(4),
                    u.reference_copies.checked_add(1),
                ) {
                    if nw <= l.max_work
                        && nr <= l.max_reference_copies
                        && l.max_logical_nodes >= 1
                        && l.max_depth >= 1
                    {
                        u.work = nw;
                        u.reference_copies = nr;
                        return Ok(value.clone());
                    }
                }
            }
        }
        self.copy_slow(value)
    }

    #[inline(never)]
    fn copy_slow(&mut self, value: &CheckedValue) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        let candidate = self.meter.candidate(Storage::reference())?;
        self.meter.charge(1)?;
        let result = value.clone();
        self.meter.commit(candidate);
        Ok(result)
    }

    /// Validates the whole parent before checking/copying its child; cost: 6.
    #[inline]
    pub fn field(
        &mut self,
        value: &CheckedValue,
        index: usize,
    ) -> Result<CheckedValue, ValueError> {
        if let ValueRepr::Heap(node) = &value.repr {
            if node.program.is_none() {
                if let Payload::Struct { ty, fields } = &node.payload {
                    if let (Some(schema), Some(child)) = (self.schema.as_ref(), fields.get(index)) {
                        if self.fast_list_guard(node.largest_list_length)
                            && schema.declaration(ty).is_ok()
                            && self.meter.check_metrics(node.metrics).is_ok()
                            && self.fast_child_valid(child)
                        {
                            let u = &mut self.meter.usage;
                            let l = &self.meter.limits;
                            if let (Some(nw), Some(nr)) = (
                                u.work.checked_add(6),
                                u.reference_copies.checked_add(1),
                            ) {
                                if nw <= l.max_work && nr <= l.max_reference_copies {
                                    u.work = nw;
                                    u.reference_copies = nr;
                                    return Ok(child.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        self.field_slow(value, index)
    }

    #[inline(never)]
    fn field_slow(
        &mut self,
        value: &CheckedValue,
        index: usize,
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        let ValueRepr::Heap(node) = &value.repr else {
            return Err(wrong_kind(CheckedValueKind::Struct, value));
        };
        let Payload::Struct { fields, .. } = &node.payload else {
            return Err(wrong_kind(CheckedValueKind::Struct, value));
        };
        let child = fields
            .get(index)
            .ok_or(ValueError::FieldOutOfBounds { index })?;
        self.copy_child(child)
    }

    #[inline]
    pub fn payload(
        &mut self,
        value: &CheckedValue,
        index: usize,
    ) -> Result<CheckedValue, ValueError> {
        if let ValueRepr::Heap(node) = &value.repr {
            if node.program.is_none() {
                if let Payload::Enum { ty, payloads, .. } = &node.payload {
                    if let (Some(schema), Some(child)) = (self.schema.as_ref(), payloads.get(index))
                    {
                        if self.fast_list_guard(node.largest_list_length)
                            && schema.declaration(ty).is_ok()
                            && self.meter.check_metrics(node.metrics).is_ok()
                            && self.fast_child_valid(child)
                        {
                            let u = &mut self.meter.usage;
                            let l = &self.meter.limits;
                            if let (Some(nw), Some(nr)) = (
                                u.work.checked_add(6),
                                u.reference_copies.checked_add(1),
                            ) {
                                if nw <= l.max_work && nr <= l.max_reference_copies {
                                    u.work = nw;
                                    u.reference_copies = nr;
                                    return Ok(child.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        self.payload_slow(value, index)
    }

    #[inline(never)]
    fn payload_slow(
        &mut self,
        value: &CheckedValue,
        index: usize,
    ) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        let ValueRepr::Heap(node) = &value.repr else {
            return Err(wrong_kind(CheckedValueKind::Enum, value));
        };
        let Payload::Enum { payloads, .. } = &node.payload else {
            return Err(wrong_kind(CheckedValueKind::Enum, value));
        };
        let child = payloads
            .get(index)
            .ok_or(ValueError::PayloadOutOfBounds { index })?;
        self.copy_child(child)
    }

    fn copy_child(&mut self, child: &CheckedValue) -> Result<CheckedValue, ValueError> {
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            child,
        )?;
        let candidate = self.meter.candidate(Storage::reference())?;
        self.meter.charge(1)?;
        let result = child.clone();
        self.meter.commit(candidate);
        Ok(result)
    }

    #[inline]
    pub fn variant(&mut self, value: &CheckedValue) -> Result<usize, ValueError> {
        if let ValueRepr::Heap(node) = &value.repr {
            if node.program.is_none() && node.largest_list_length.is_none() {
                if let Payload::Enum { ty, variant, .. } = &node.payload {
                    if self
                        .schema
                        .as_ref()
                        .is_some_and(|s| s.declaration(ty).is_ok())
                        && self.meter.check_metrics(node.metrics).is_ok()
                    {
                        if let Some(nw) = self.meter.usage.work.checked_add(3) {
                            if nw <= self.meter.limits.max_work {
                                self.meter.usage.work = nw;
                                return Ok(*variant);
                            }
                        }
                    }
                }
            }
        }
        self.variant_slow(value)
    }

    #[inline(never)]
    fn variant_slow(&mut self, value: &CheckedValue) -> Result<usize, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::Enum { variant, .. } => Ok(*variant),
                _ => Err(wrong_kind(CheckedValueKind::Enum, value)),
            },
            _ => Err(wrong_kind(CheckedValueKind::Enum, value)),
        }
    }

    /// Borrows bytes from the value. Copying/scanning them later is host work.
    #[inline(always)]
    pub fn as_string<'a>(&mut self, value: &'a CheckedValue) -> Result<&'a str, ValueError> {
        if let ValueRepr::Heap(node) = &value.repr {
            if let Payload::String(text) = &node.payload {
                let u = &mut self.meter.usage;
                let l = &self.meter.limits;
                let n = text.len();
                if let Some(nw) = u.work.checked_add(3) {
                    if nw <= l.max_work
                        && n <= l.max_string_bytes
                        && n <= l.max_logical_string_bytes
                        && l.max_logical_nodes >= 1
                        && l.max_depth >= 1
                    {
                        u.work = nw;
                        return Ok(text.as_str());
                    }
                }
            }
        }
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::Heap(node) => match &node.payload {
                Payload::String(text) => Ok(text.as_str()),
                _ => Err(wrong_kind(CheckedValueKind::String, value)),
            },
            _ => Err(wrong_kind(CheckedValueKind::String, value)),
        }
    }

    #[inline(always)]
    pub fn as_bool(&mut self, value: &CheckedValue) -> Result<bool, ValueError> {
        if let ValueRepr::Bool(v) = value.repr {
            let u = &mut self.meter.usage;
            let l = &self.meter.limits;
            if let Some(nw) = u.work.checked_add(3) {
                if nw <= l.max_work && l.max_logical_nodes >= 1 && l.max_depth >= 1 {
                    u.work = nw;
                    return Ok(v);
                }
            }
        }
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::Bool(value) => Ok(*value),
            _ => Err(wrong_kind(CheckedValueKind::Bool, value)),
        }
    }

    #[inline(always)]
    pub fn as_int(&mut self, value: &CheckedValue) -> Result<i64, ValueError> {
        if let ValueRepr::Int(v) = value.repr {
            let u = &mut self.meter.usage;
            let l = &self.meter.limits;
            if let Some(nw) = u.work.checked_add(3) {
                if nw <= l.max_work && l.max_logical_nodes >= 1 && l.max_depth >= 1 {
                    u.work = nw;
                    return Ok(v);
                }
            }
        }
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::Int(value) => Ok(*value),
            _ => Err(wrong_kind(CheckedValueKind::Int, value)),
        }
    }

    #[inline(always)]
    pub fn as_float(&mut self, value: &CheckedValue) -> Result<lyi_hir::FiniteFloat, ValueError> {
        if let ValueRepr::Float(v) = value.repr {
            let u = &mut self.meter.usage;
            let l = &self.meter.limits;
            if let Some(nw) = u.work.checked_add(3) {
                if nw <= l.max_work && l.max_logical_nodes >= 1 && l.max_depth >= 1 {
                    u.work = nw;
                    return Ok(v);
                }
            }
        }
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::Float(value) => Ok(*value),
            _ => Err(wrong_kind(CheckedValueKind::Float, value)),
        }
    }

    /// Reads an inline fixed option without allocating or copying a handle.
    #[inline(always)]
    pub fn as_option_int(&mut self, value: &CheckedValue) -> Result<Option<i64>, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::OptionSomeInt(value) => Ok(Some(*value)),
            ValueRepr::OptionNoneInt => Ok(None),
            _ => Err(wrong_kind(CheckedValueKind::OptionInt, value)),
        }
    }

    /// Borrows Err bytes from the value, preserving their original span.
    /// Scanning or copying the borrowed bytes later is separate host/VM work.
    pub fn as_result_int<'a>(
        &mut self,
        value: &'a CheckedValue,
    ) -> Result<Result<i64, (&'a str, Span)>, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.repr {
            ValueRepr::ResultOkInt(value) => Ok(Ok(*value)),
            ValueRepr::Heap(node) => match &node.payload {
                Payload::ResultErrInt(error) => Ok(Err((error.message.as_str(), error.origin))),
                _ => Err(wrong_kind(CheckedValueKind::ResultInt, value)),
            },
            _ => Err(wrong_kind(CheckedValueKind::ResultInt, value)),
        }
    }

    /// Signature preflight only: checks cached limits and exact nominal identity
    /// without copying a handle, allocating, or growing storage/reference usage.
    /// Successful cost: 3. Unit has no value representation and never matches.
    #[inline(always)]
    pub fn validate_type(
        &mut self,
        value: &CheckedValue,
        expected: &Type,
    ) -> Result<(), ValueError> {
        let l = &self.meter.limits;
        let fast_ok = match (&value.repr, expected) {
            (ValueRepr::Int(_), Type::Int)
            | (ValueRepr::Bool(_), Type::Bool)
            | (ValueRepr::Float(_), Type::Float)
            | (
                ValueRepr::OptionSomeInt(_) | ValueRepr::OptionNoneInt,
                Type::OptionInt,
            )
            | (ValueRepr::ResultOkInt(_), Type::ResultInt) => {
                l.max_logical_nodes >= 1 && l.max_depth >= 1
            }
            (ValueRepr::Heap(node), Type::String) => match &node.payload {
                Payload::String(text) => {
                    let n = text.len();
                    n <= l.max_string_bytes
                        && n <= l.max_logical_string_bytes
                        && l.max_logical_nodes >= 1
                        && l.max_depth >= 1
                }
                _ => false,
            },
            (ValueRepr::Heap(node), Type::Named(expected)) => match &node.payload {
                Payload::Struct { ty, .. } | Payload::Enum { ty, .. } => {
                    ty == expected
                        && node.program.is_none()
                        && self.fast_list_guard(node.largest_list_length)
                        && self
                            .schema
                            .as_ref()
                            .is_some_and(|s| s.declaration(expected).is_ok())
                        && self.meter.check_metrics(node.metrics).is_ok()
                }
                _ => false,
            },
            (ValueRepr::Heap(node), Type::List(expected)) => match &node.payload {
                Payload::List { ty, .. } => {
                    ty == expected
                        && node.program.is_none()
                        && self.fast_list_guard(node.largest_list_length)
                        && self
                            .schema
                            .as_ref()
                            .is_some_and(|s| s.list_element(expected).is_ok())
                        && self.meter.check_metrics(node.metrics).is_ok()
                }
                _ => false,
            },
            _ => false,
        };
        if fast_ok {
            if let Some(nw) = self.meter.usage.work.checked_add(3) {
                if nw <= l.max_work {
                    self.meter.usage.work = nw;
                    return Ok(());
                }
            }
        }
        self.validate_type_slow(value, expected)
    }

    /// Validates a `List` value against `expected` without cloning `ListTypeId`.
    #[inline]
    fn validate_list_value(
        &mut self,
        value: &CheckedValue,
        expected: &ListTypeId,
    ) -> Result<(), ValueError> {
        if let ValueRepr::Heap(node) = &value.repr {
            if let Payload::List { ty, .. } = &node.payload {
                if ty == expected
                    && node.program.is_none()
                    && self.fast_list_guard(node.largest_list_length)
                    && self
                        .schema
                        .as_ref()
                        .is_some_and(|s| s.list_element(expected).is_ok())
                    && self.meter.check_metrics(node.metrics).is_ok()
                {
                    if let Some(nw) = self.meter.usage.work.checked_add(3) {
                        if nw <= self.meter.limits.max_work {
                            self.meter.usage.work = nw;
                            return Ok(());
                        }
                    }
                }
            }
        }
        self.validate_type_slow(value, &Type::List(expected.clone()))
    }

    #[inline(never)]
    fn validate_type_slow(
        &mut self,
        value: &CheckedValue,
        expected: &Type,
    ) -> Result<(), ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        let matches = match expected {
            Type::Unit => false,
            Type::String => value.kind() == CheckedValueKind::String,
            Type::Bool => value.kind() == CheckedValueKind::Bool,
            Type::Int => value.kind() == CheckedValueKind::Int,
            Type::Float => value.kind() == CheckedValueKind::Float,
            Type::OptionInt => value.kind() == CheckedValueKind::OptionInt,
            Type::ResultInt => value.kind() == CheckedValueKind::ResultInt,
            Type::List(expected) => {
                self.schema
                    .as_ref()
                    .ok_or(ValueError::MissingSchema)?
                    .list_element(expected)
                    .map_err(|_| ValueError::ForeignSchema)?;
                value.list_type() == Some(expected)
            }
            Type::Function(expected) => {
                self.schema
                    .as_ref()
                    .ok_or(ValueError::MissingSchema)?
                    .function_signature(expected)
                    .map_err(|_| ValueError::ForeignSchema)?;
                value.function_type() == Some(expected)
            }
            Type::Named(expected) => {
                self.schema
                    .as_ref()
                    .ok_or(ValueError::MissingSchema)?
                    .declaration(expected)
                    .map_err(|_| ValueError::ForeignSchema)?;
                value.nominal_type() == Some(expected)
            }
        };
        if matches {
            Ok(())
        } else {
            Err(ValueError::ExpectedTypeMismatch)
        }
    }
}

fn merge_program(
    result: &mut Option<ProgramIdentity>,
    child: Option<&ProgramIdentity>,
) -> Result<(), ValueError> {
    if let Some(child) = child {
        match result {
            Some(existing) if existing != child => return Err(ValueError::ForeignProgram),
            Some(_) => {}
            None => *result = Some(child.clone()),
        }
    }
    Ok(())
}

fn wrong_kind(expected: CheckedValueKind, value: &CheckedValue) -> ValueError {
    ValueError::WrongKind {
        expected,
        actual: value.kind(),
    }
}

fn scalar_metrics(bytes: usize) -> ValueMetrics {
    ValueMetrics {
        logical_nodes: 1,
        logical_slots: 0,
        logical_string_bytes: bytes,
        depth: 1,
        largest_string_bytes: bytes,
    }
}

fn checked_add(a: usize, b: usize) -> Result<usize, ValueError> {
    a.checked_add(b).ok_or(ValueError::ArithmeticOverflow)
}

fn merge_metrics(result: &mut ValueMetrics, child: ValueMetrics) -> Result<(), ValueError> {
    result.logical_nodes = checked_add(result.logical_nodes, child.logical_nodes)?;
    result.logical_slots = checked_add(checked_add(result.logical_slots, child.logical_slots)?, 1)?;
    result.logical_string_bytes =
        checked_add(result.logical_string_bytes, child.logical_string_bytes)?;
    result.depth = result.depth.max(checked_add(child.depth, 1)?);
    result.largest_string_bytes = result.largest_string_bytes.max(child.largest_string_bytes);
    Ok(())
}

fn to_u64(value: usize) -> Result<u64, ValueError> {
    u64::try_from(value).map_err(|_| ValueError::ArithmeticOverflow)
}

fn check_allocation<T>(count: usize) -> Result<(), ValueError> {
    let bytes = count
        .checked_mul(size_of::<T>())
        .ok_or(ValueError::ArithmeticOverflow)?;
    if bytes > isize::MAX as usize {
        return Err(ValueError::ArithmeticOverflow);
    }
    Ok(())
}

fn make_value(payload: Payload, metrics: ValueMetrics) -> CheckedValue {
    make_aggregate_value(payload, metrics, None, None)
}

fn make_aggregate_value(
    payload: Payload,
    metrics: ValueMetrics,
    largest_list_length: Option<usize>,
    program: Option<ProgramIdentity>,
) -> CheckedValue {
    CheckedValue {
        repr: ValueRepr::Heap(Arc::new(Node {
            program,
            payload,
            metrics,
            largest_list_length,
        })),
    }
}

fn matches_type(
    schema: &Schema,
    expected: RawType,
    value: &CheckedValue,
) -> Result<bool, ValueError> {
    Ok(match (expected, &value.repr) {
        (RawType::Bool, ValueRepr::Bool(_))
        | (RawType::Int, ValueRepr::Int(_))
        | (RawType::Float, ValueRepr::Float(_))
        | (RawType::OptionInt, ValueRepr::OptionSomeInt(_) | ValueRepr::OptionNoneInt)
        | (RawType::ResultInt, ValueRepr::ResultOkInt(_)) => true,
        (expected, ValueRepr::Heap(node)) => match (expected, &node.payload) {
            (RawType::String, Payload::String(_))
            | (RawType::ResultInt, Payload::ResultErrInt(_)) => true,
            (RawType::Function(expected), Payload::Function { ty, .. }) => {
                schema
                    .declaration(ty)
                    .map_err(|_| ValueError::ForeignSchema)?
                    .id
                    == expected
            }
            (RawType::Named(expected), Payload::Struct { ty, .. } | Payload::Enum { ty, .. }) => {
                schema
                    .declaration(ty)
                    .map_err(|_| ValueError::ForeignSchema)?
                    .id
                    == expected
            }
            (RawType::List(element), Payload::List { ty, .. }) => {
                schema
                    .list_element(ty)
                    .map_err(|_| ValueError::ForeignSchema)?
                    == element
            }
            _ => false,
        },
        _ => false,
    })
}

fn matches_list_element(
    schema: &Schema,
    element: RawListElement,
    value: &CheckedValue,
) -> Result<bool, ValueError> {
    let raw = match element {
        RawListElement::String => RawType::String,
        RawListElement::Bool => RawType::Bool,
        RawListElement::Int => RawType::Int,
        RawListElement::Float => RawType::Float,
        RawListElement::OptionInt => RawType::OptionInt,
        RawListElement::ResultInt => RawType::ResultInt,
        RawListElement::Function(id) => RawType::Function(id),
        RawListElement::Named(id) => RawType::Named(id),
    };
    matches_type(schema, raw, value)
}

#[inline(always)]
fn check_input(
    schema: Option<&Schema>,
    list: Option<&ListState>,
    program: Option<&ProgramIdentity>,
    meter: &mut Meter,
    value: &CheckedValue,
) -> Result<(), ValueError> {
    meter.charge(1)?;
    let ValueRepr::Heap(node) = &value.repr else {
        return meter.check_scalar_zero_metrics();
    };
    if let (Some(expected), Some(actual)) = (program, node.program.as_ref()) {
        if expected != actual {
            return Err(ValueError::ForeignProgram);
        }
    }
    if let Some(length) = node.largest_list_length {
        let state = list.ok_or(ValueError::ListPolicyRequired)?;
        crate::checked_control::list_checkpoint_throttled(
            &state.control,
            &state.deadline_countdown,
        )?;
        if length > state.policy.max_list_elements {
            return Err(ValueError::ListElementsExceeded);
        }
    }
    match &node.payload {
        Payload::Function { ty, .. } => {
            schema
                .ok_or(ValueError::MissingSchema)?
                .function_signature(ty)
                .map_err(|_| ValueError::ForeignSchema)?;
        }
        Payload::List { ty, .. } => {
            schema
                .ok_or(ValueError::MissingSchema)?
                .list_element(ty)
                .map_err(|_| ValueError::ForeignSchema)?;
        }
        Payload::Struct { ty, .. } | Payload::Enum { ty, .. } => {
            schema
                .ok_or(ValueError::MissingSchema)?
                .declaration(ty)
                .map_err(|_| ValueError::ForeignSchema)?;
        }
        Payload::String(_) | Payload::ResultErrInt(_) => {}
    }
    meter.check_metrics(node.metrics)
}

#[derive(Clone, Copy)]
struct Storage {
    nodes: u64,
    slots: u64,
    string_bytes: u64,
    references: u64,
}

impl Storage {
    fn node() -> Self {
        Self {
            nodes: 1,
            slots: 0,
            string_bytes: 0,
            references: 0,
        }
    }

    fn reference() -> Self {
        Self {
            nodes: 0,
            slots: 0,
            string_bytes: 0,
            references: 1,
        }
    }
}

struct Meter {
    limits: ValueLimits,
    usage: ValueUsage,
}

impl Meter {
    /// A failed fee leaves the previous amount intact; no fee exceeds max_work.
    #[inline(always)]
    fn charge(&mut self, amount: u64) -> Result<(), ValueError> {
        let work = self
            .usage
            .work
            .checked_add(amount)
            .ok_or(ValueError::ArithmeticOverflow)?;
        if work > self.limits.max_work {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::Work,
            });
        }
        self.usage.work = work;
        Ok(())
    }

    #[inline(always)]
    fn prepare_node(&mut self) -> Result<(), ValueError> {
        self.charge(1)?;
        check_allocation::<Node>(1)
    }

    #[inline(always)]
    fn check_candidate_metrics(&mut self, metrics: ValueMetrics) -> Result<(), ValueError> {
        self.charge(1)?;
        self.check_metrics(metrics)
    }

    #[inline(always)]
    fn check_scalar_zero_metrics(&self) -> Result<(), ValueError> {
        if 1 > self.limits.max_logical_nodes {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::LogicalNodes,
            });
        }
        if 1 > self.limits.max_depth {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::Depth,
            });
        }
        Ok(())
    }

    #[inline(always)]
    fn check_metrics(&self, metrics: ValueMetrics) -> Result<(), ValueError> {
        if metrics.largest_string_bytes > self.limits.max_string_bytes {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::StringBytes,
            });
        }
        if metrics.logical_nodes > self.limits.max_logical_nodes {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::LogicalNodes,
            });
        }
        if metrics.logical_slots > self.limits.max_logical_slots {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::LogicalSlots,
            });
        }
        if metrics.logical_string_bytes > self.limits.max_logical_string_bytes {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::LogicalStringBytes,
            });
        }
        if metrics.depth > self.limits.max_depth {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::Depth,
            });
        }
        Ok(())
    }

    /// Computes all four cumulative candidates without mutating any of them.
    #[inline(always)]
    fn candidate(&mut self, addition: Storage) -> Result<Storage, ValueError> {
        self.charge(1)?;
        let next = Storage {
            nodes: self
                .usage
                .stored_nodes
                .checked_add(addition.nodes)
                .ok_or(ValueError::ArithmeticOverflow)?,
            slots: self
                .usage
                .stored_slots
                .checked_add(addition.slots)
                .ok_or(ValueError::ArithmeticOverflow)?,
            string_bytes: self
                .usage
                .stored_string_bytes
                .checked_add(addition.string_bytes)
                .ok_or(ValueError::ArithmeticOverflow)?,
            references: self
                .usage
                .reference_copies
                .checked_add(addition.references)
                .ok_or(ValueError::ArithmeticOverflow)?,
        };
        if next.nodes > self.limits.max_stored_nodes {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::StoredNodes,
            });
        }
        if next.slots > self.limits.max_stored_slots {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::StoredSlots,
            });
        }
        if next.string_bytes > self.limits.max_stored_string_bytes {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::StoredStringBytes,
            });
        }
        if next.references > self.limits.max_reference_copies {
            return Err(ValueError::LimitExceeded {
                kind: ValueLimitKind::ReferenceCopies,
            });
        }
        Ok(next)
    }

    /// There are no recoverable checks after this logical atomic commit.
    #[inline(always)]
    fn commit(&mut self, candidate: Storage) {
        self.usage.stored_nodes = candidate.nodes;
        self.usage.stored_slots = candidate.slots;
        self.usage.stored_string_bytes = candidate.string_bytes;
        self.usage.reference_copies = candidate.references;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meter() -> Meter {
        Meter {
            limits: ValueLimits {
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
            usage: ValueUsage {
                stored_nodes: 0,
                stored_slots: 0,
                stored_string_bytes: 0,
                reference_copies: 0,
                work: 0,
            },
        }
    }

    #[test]
    fn logical_arithmetic_and_allocation_overflow_are_checked() {
        assert_eq!(
            checked_add(usize::MAX, 1),
            Err(ValueError::ArithmeticOverflow)
        );
        assert_eq!(
            check_allocation::<CheckedValue>(usize::MAX),
            Err(ValueError::ArithmeticOverflow)
        );
        let mut metrics = scalar_metrics(0);
        metrics.logical_slots = usize::MAX;
        assert_eq!(
            merge_metrics(&mut metrics, scalar_metrics(0)),
            Err(ValueError::ArithmeticOverflow)
        );
        let mut metrics = scalar_metrics(0);
        let mut child = scalar_metrics(0);
        child.depth = usize::MAX;
        assert_eq!(
            merge_metrics(&mut metrics, child),
            Err(ValueError::ArithmeticOverflow)
        );
    }

    #[test]
    fn work_overflow_and_failed_fee_preserve_previous_usage() {
        let mut meter = meter();
        assert_eq!(meter.charge(u64::MAX), Ok(()));
        let before = meter.usage;
        assert_eq!(meter.charge(1), Err(ValueError::ArithmeticOverflow));
        assert_eq!(meter.usage, before);
    }

    #[test]
    fn cumulative_overflow_never_partially_commits_storage_or_references() {
        for dimension in 0..4 {
            let mut meter = meter();
            match dimension {
                0 => meter.usage.stored_nodes = u64::MAX,
                1 => meter.usage.stored_slots = u64::MAX,
                2 => meter.usage.stored_string_bytes = u64::MAX,
                _ => meter.usage.reference_copies = u64::MAX,
            }
            let before = meter.usage;
            assert!(matches!(
                meter.candidate(Storage {
                    nodes: 1,
                    slots: 1,
                    string_bytes: 1,
                    references: 1
                }),
                Err(ValueError::ArithmeticOverflow)
            ));
            assert_eq!(meter.usage.stored_nodes, before.stored_nodes);
            assert_eq!(meter.usage.stored_slots, before.stored_slots);
            assert_eq!(meter.usage.stored_string_bytes, before.stored_string_bytes);
            assert_eq!(meter.usage.reference_copies, before.reference_copies);
            assert_eq!(meter.usage.work, before.work + 1);
        }
    }
}
