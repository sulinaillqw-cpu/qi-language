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

use std::{fmt, mem::size_of, sync::Arc};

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

struct FixedResultError {
    message: String,
    origin: Span,
}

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
        items: Vec<CheckedValue>,
    },
    String(String),
    Bool(bool),
    Int(i64),
    Float(lyi_hir::FiniteFloat),
    OptionInt(Option<i64>),
    ResultInt(Result<i64, FixedResultError>),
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

/// Only validated immutable storage is reachable from this handle.
/// Ordinary Clone shares an Arc in O(1) outside any context's metering.
#[derive(Clone)]
pub struct CheckedValue {
    node: Arc<Node>,
}

impl CheckedValue {
    pub fn kind(&self) -> CheckedValueKind {
        match &self.node.payload {
            Payload::Function { .. } => CheckedValueKind::Function,
            Payload::List { .. } => CheckedValueKind::List,
            Payload::String(_) => CheckedValueKind::String,
            Payload::Bool(_) => CheckedValueKind::Bool,
            Payload::Int(_) => CheckedValueKind::Int,
            Payload::Float(_) => CheckedValueKind::Float,
            Payload::OptionInt(_) => CheckedValueKind::OptionInt,
            Payload::ResultInt(_) => CheckedValueKind::ResultInt,
            Payload::Struct { .. } => CheckedValueKind::Struct,
            Payload::Enum { .. } => CheckedValueKind::Enum,
        }
    }

    /// A constant-time, host-only snapshot; no child traversal or copying.
    pub fn metrics(&self) -> ValueMetrics {
        self.node.metrics
    }

    pub fn nominal_type(&self) -> Option<&SchemaTypeId> {
        match &self.node.payload {
            Payload::Struct { ty, .. } | Payload::Enum { ty, .. } => Some(ty),
            _ => None,
        }
    }

    pub fn function_type(&self) -> Option<&SchemaTypeId> {
        match &self.node.payload {
            Payload::Function { ty, .. } => Some(ty),
            _ => None,
        }
    }

    pub fn program_identity(&self) -> Option<&ProgramIdentity> {
        self.node.program.as_ref()
    }

    pub fn list_type(&self) -> Option<&ListTypeId> {
        match &self.node.payload {
            Payload::List { ty, .. } => Some(ty),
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

    fn list_checkpoint(&mut self) -> Result<(), ValueError> {
        let state = self.list.as_mut().ok_or(ValueError::ListPolicyRequired)?;
        crate::checked_control::list_checkpoint(&state.control)?;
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
            largest = largest.max(item.node.largest_list_length);
        }
        self.finish_list(ty, items, None, &[], metrics, largest, program)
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
        let Payload::List { items, .. } = &value.node.payload else {
            return Err(wrong_kind(CheckedValueKind::List, value));
        };
        i64::try_from(items.len()).map_err(|_| ValueError::ArithmeticOverflow)
    }

    /// Shares an immutable child, including String. Successful value work: 6.
    pub fn list_get(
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
        let Payload::List { items, .. } = &value.node.payload else {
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

    /// Immutable O(n) append. Value fee: 10 + 3m, excluding checkpoint work.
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
        self.validate_type(value, &Type::List(ty.clone()))?;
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
        let Payload::List { items, .. } = &value.node.payload else {
            unreachable!()
        };
        // Merge only the new occurrence, never traverse the old logical subgraph.
        let mut metrics = value.metrics();
        merge_metrics(&mut metrics, item.metrics())?;
        self.meter.charge(
            to_u64(items.len())?
                .checked_mul(2)
                .ok_or(ValueError::ArithmeticOverflow)?,
        )?;
        let length = checked_add(items.len(), 1)?;
        let largest = Some(length)
            .max(value.node.largest_list_length)
            .max(item.node.largest_list_length);
        let mut program = value.program_identity().cloned();
        merge_program(&mut program, item.program_identity())?;
        self.finish_list(ty, items, Some(item), &[], metrics, largest, program)
    }

    fn finish_list(
        &mut self,
        ty: &ListTypeId,
        prefix: &[CheckedValue],
        middle: Option<&CheckedValue>,
        suffix: &[CheckedValue],
        metrics: ValueMetrics,
        largest: Option<usize>,
        program: Option<ProgramIdentity>,
    ) -> Result<CheckedValue, ValueError> {
        let length = checked_add(
            checked_add(prefix.len(), suffix.len())?,
            usize::from(middle.is_some()),
        )?;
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
        let mut items = Vec::with_capacity(length);
        for (index, item) in prefix.iter().chain(middle).chain(suffix).enumerate() {
            if index % batch == 0 {
                self.list_checkpoint()?;
            }
            items.push(item.clone());
        }
        self.list_checkpoint()?;
        let result = make_aggregate_value(
            Payload::List {
                ty: ty.clone(),
                items,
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
            largest = largest.max(capture.node.largest_list_length);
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
        match &value.node.payload {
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
        self.validate_type(value, &Type::List(ty.clone()))?;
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
        let Payload::List { items, .. } = &value.node.payload else {
            unreachable!()
        };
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
            let Payload::Struct { fields, .. } = &item.node.payload else {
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
        Ok(match (&left.node.payload, &right.node.payload) {
            (Payload::Int(left), Payload::Int(right)) => left == right,
            (Payload::Float(left), Payload::Float(right)) => left == right,
            (Payload::Bool(left), Payload::Bool(right)) => left == right,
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
        self.validate_type(value, &Type::List(ty.clone()))?;
        let Payload::List { items, .. } = &value.node.payload else {
            unreachable!()
        };
        let position = usize::try_from(index)
            .ok()
            .filter(|position| *position < items.len())
            .ok_or(ValueError::ListIndexOutOfBounds {
                index,
                length: items.len(),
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
        let prefix = &items[..position];
        let suffix = &items[position + 1..];
        let mut metrics = scalar_metrics(0);
        let mut largest = Some(prefix.len() + suffix.len() + usize::from(replacement.is_some()));
        let mut program = None;
        let batch = self
            .list
            .as_ref()
            .ok_or(ValueError::ListPolicyRequired)?
            .policy
            .checkpoint_batch_elements;
        for (index, child) in prefix.iter().chain(replacement).chain(suffix).enumerate() {
            if index % batch == 0 {
                self.list_checkpoint()?;
            }
            self.meter.charge(1)?;
            merge_metrics(&mut metrics, child.metrics())?;
            merge_program(&mut program, child.program_identity())?;
            largest = largest.max(child.node.largest_list_length);
        }
        self.finish_list(ty, prefix, replacement, suffix, metrics, largest, program)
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

    /// Successful cost: 4.
    pub fn boolean(&mut self, value: bool) -> Result<CheckedValue, ValueError> {
        self.scalar(Payload::Bool(value))
    }

    /// Successful cost: 4.
    pub fn integer(&mut self, value: i64) -> Result<CheckedValue, ValueError> {
        self.scalar(Payload::Int(value))
    }

    /// The fixed inline OptionInt representation; successful cost: 4.
    pub fn float(&mut self, value: lyi_hir::FiniteFloat) -> Result<CheckedValue, ValueError> {
        self.scalar(Payload::Float(value))
    }

    pub fn option_int(&mut self, value: Option<i64>) -> Result<CheckedValue, ValueError> {
        self.scalar(Payload::OptionInt(value))
    }

    /// The fixed inline ResultInt::Ok representation; successful cost: 4.
    pub fn result_ok_int(&mut self, value: i64) -> Result<CheckedValue, ValueError> {
        self.scalar(Payload::ResultInt(Ok(value)))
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
            Payload::ResultInt(Err(FixedResultError {
                message: message.to_owned(),
                origin,
            })),
            metrics,
        );
        self.meter.commit(candidate);
        Ok(result)
    }

    fn scalar(&mut self, payload: Payload) -> Result<CheckedValue, ValueError> {
        self.meter.charge(1)?;
        let metrics = scalar_metrics(0);
        self.meter.check_candidate_metrics(metrics)?;
        let candidate = self.meter.candidate(Storage::node())?;
        self.meter.prepare_node()?;
        let result = make_value(payload, metrics);
        self.meter.commit(candidate);
        Ok(result)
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
            largest_list_length = largest_list_length.max(value.node.largest_list_length);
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

    /// A metered Arc copy, never a deep copy. Successful cost: 4.
    pub fn copy(&mut self, value: &CheckedValue) -> Result<CheckedValue, ValueError> {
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
    pub fn field(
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
        let Payload::Struct { fields, .. } = &value.node.payload else {
            return Err(wrong_kind(CheckedValueKind::Struct, value));
        };
        let child = fields
            .get(index)
            .ok_or(ValueError::FieldOutOfBounds { index })?;
        self.copy_child(child)
    }

    pub fn payload(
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
        let Payload::Enum { payloads, .. } = &value.node.payload else {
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

    pub fn variant(&mut self, value: &CheckedValue) -> Result<usize, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.node.payload {
            Payload::Enum { variant, .. } => Ok(*variant),
            _ => Err(wrong_kind(CheckedValueKind::Enum, value)),
        }
    }

    /// Borrows bytes from the value. Copying/scanning them later is host work.
    pub fn as_string<'a>(&mut self, value: &'a CheckedValue) -> Result<&'a str, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.node.payload {
            Payload::String(text) => Ok(text.as_str()),
            _ => Err(wrong_kind(CheckedValueKind::String, value)),
        }
    }

    pub fn as_bool(&mut self, value: &CheckedValue) -> Result<bool, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.node.payload {
            Payload::Bool(value) => Ok(*value),
            _ => Err(wrong_kind(CheckedValueKind::Bool, value)),
        }
    }

    pub fn as_int(&mut self, value: &CheckedValue) -> Result<i64, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.node.payload {
            Payload::Int(value) => Ok(*value),
            _ => Err(wrong_kind(CheckedValueKind::Int, value)),
        }
    }

    pub fn as_float(&mut self, value: &CheckedValue) -> Result<lyi_hir::FiniteFloat, ValueError> {
        self.meter.charge(1)?;
        check_input(
            self.schema.as_ref(),
            self.list.as_ref(),
            self.program.as_ref(),
            &mut self.meter,
            value,
        )?;
        self.meter.charge(1)?;
        match &value.node.payload {
            Payload::Float(value) => Ok(*value),
            _ => Err(wrong_kind(CheckedValueKind::Float, value)),
        }
    }

    /// Reads an inline fixed option without allocating or copying a handle.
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
        match &value.node.payload {
            Payload::OptionInt(value) => Ok(*value),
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
        match &value.node.payload {
            Payload::ResultInt(Ok(value)) => Ok(Ok(*value)),
            Payload::ResultInt(Err(error)) => Ok(Err((error.message.as_str(), error.origin))),
            _ => Err(wrong_kind(CheckedValueKind::ResultInt, value)),
        }
    }

    /// Signature preflight only: checks cached limits and exact nominal identity
    /// without copying a handle, allocating, or growing storage/reference usage.
    /// Successful cost: 3. Unit has no value representation and never matches.
    pub fn validate_type(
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
        node: Arc::new(Node {
            program,
            payload,
            metrics,
            largest_list_length,
        }),
    }
}

fn matches_type(
    schema: &Schema,
    expected: RawType,
    value: &CheckedValue,
) -> Result<bool, ValueError> {
    Ok(match (expected, &value.node.payload) {
        (RawType::String, Payload::String(_))
        | (RawType::Bool, Payload::Bool(_))
        | (RawType::Int, Payload::Int(_))
        | (RawType::Float, Payload::Float(_))
        | (RawType::OptionInt, Payload::OptionInt(_))
        | (RawType::ResultInt, Payload::ResultInt(_)) => true,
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

fn check_input(
    schema: Option<&Schema>,
    list: Option<&ListState>,
    program: Option<&ProgramIdentity>,
    meter: &mut Meter,
    value: &CheckedValue,
) -> Result<(), ValueError> {
    meter.charge(1)?;
    if let (Some(expected), Some(actual)) = (program, value.program_identity()) {
        if expected != actual {
            return Err(ValueError::ForeignProgram);
        }
    }
    if let Some(ty) = value.function_type() {
        schema
            .ok_or(ValueError::MissingSchema)?
            .function_signature(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
    }
    if let Some(length) = value.node.largest_list_length {
        let state = list.ok_or(ValueError::ListPolicyRequired)?;
        crate::checked_control::list_checkpoint(&state.control)?;
        if length > state.policy.max_list_elements {
            return Err(ValueError::ListElementsExceeded);
        }
    }
    if let Some(ty) = value.list_type() {
        schema
            .ok_or(ValueError::MissingSchema)?
            .list_element(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
    }
    if let Some(ty) = value.nominal_type() {
        schema
            .ok_or(ValueError::MissingSchema)?
            .declaration(ty)
            .map_err(|_| ValueError::ForeignSchema)?;
    }
    meter.check_metrics(value.metrics())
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

    fn prepare_node(&mut self) -> Result<(), ValueError> {
        self.charge(1)?;
        check_allocation::<Node>(1)
    }

    fn check_candidate_metrics(&mut self, metrics: ValueMetrics) -> Result<(), ValueError> {
        self.charge(1)?;
        self.check_metrics(metrics)
    }

    fn check_metrics(&self, metrics: ValueMetrics) -> Result<(), ValueError> {
        for (actual, maximum, kind) in [
            (
                metrics.largest_string_bytes,
                self.limits.max_string_bytes,
                ValueLimitKind::StringBytes,
            ),
            (
                metrics.logical_nodes,
                self.limits.max_logical_nodes,
                ValueLimitKind::LogicalNodes,
            ),
            (
                metrics.logical_slots,
                self.limits.max_logical_slots,
                ValueLimitKind::LogicalSlots,
            ),
            (
                metrics.logical_string_bytes,
                self.limits.max_logical_string_bytes,
                ValueLimitKind::LogicalStringBytes,
            ),
            (metrics.depth, self.limits.max_depth, ValueLimitKind::Depth),
        ] {
            if actual > maximum {
                return Err(ValueError::LimitExceeded { kind });
            }
        }
        Ok(())
    }

    /// Computes all four cumulative candidates without mutating any of them.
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
        for (actual, maximum, kind) in [
            (
                next.nodes,
                self.limits.max_stored_nodes,
                ValueLimitKind::StoredNodes,
            ),
            (
                next.slots,
                self.limits.max_stored_slots,
                ValueLimitKind::StoredSlots,
            ),
            (
                next.string_bytes,
                self.limits.max_stored_string_bytes,
                ValueLimitKind::StoredStringBytes,
            ),
            (
                next.references,
                self.limits.max_reference_copies,
                ValueLimitKind::ReferenceCopies,
            ),
        ] {
            if actual > maximum {
                return Err(ValueError::LimitExceeded { kind });
            }
        }
        Ok(next)
    }

    /// There are no recoverable checks after this logical atomic commit.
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
