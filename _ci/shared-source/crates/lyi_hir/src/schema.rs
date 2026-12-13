//! Standalone, validated declarations for the first schema implementation slice.
//!
//! This module does not extend the existing HIR types, values, or instructions.
//! Limits cover validation and the structure saved by `Schema`, not memory the
//! caller already spent constructing the input, allocator failure, or OS limits.
//! Cloned schemas and IDs share immutable storage and its nominal identity; a
//! separate successful validation always creates a different identity.

use std::{
    cmp::Ordering,
    fmt,
    hash::{Hash, Hasher},
    mem::size_of,
    sync::{
        atomic::{AtomicU64, Ordering as AtomicOrdering},
        Arc,
    },
};

static NEXT_SCHEMA_IDENTITY: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SchemaIdentity(u64);

impl fmt::Debug for SchemaIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("()")
    }
}

fn next_schema_identity() -> SchemaIdentity {
    SchemaIdentity(NEXT_SCHEMA_IDENTITY.fetch_add(1, AtomicOrdering::Relaxed))
}

/// The closed set of member types admitted by this schema slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawType {
    String,
    Bool,
    Int,
    Float,
    OptionInt,
    ResultInt,
    Named(u32),
    Function(u32),
    List(RawListElement),
}

/// The closed, non-recursive element vocabulary for a List declaration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RawListElement {
    String,
    Bool,
    Int,
    Float,
    OptionInt,
    ResultInt,
    Named(u32),
    Function(u32),
}

/// An explicit List requirement, including requirements used only by signatures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RawList {
    pub element: RawListElement,
}

/// Independent finite List/schema policy; intentionally has no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListSchemaLimits {
    pub max_raw_list_descriptors: usize,
    pub max_list_descriptors: usize,
    pub max_combined_type_nodes: usize,
    pub max_combined_type_edges: usize,
    pub max_combined_type_depth: usize,
    pub max_list_resolution_work: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListSchemaLimitKind {
    RawListDescriptors,
    ListDescriptors,
    CombinedTypeNodes,
    CombinedTypeEdges,
    CombinedTypeDepth,
    ListResolutionWork,
}

/// A field, in its original declaration order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawField {
    pub name: String,
    pub ty: RawType,
}

/// An enum variant with positionally ordered payloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawVariant {
    pub name: String,
    pub payloads: Vec<RawType>,
}

/// A declaration's ordered members.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RawDeclKind {
    Struct(Vec<RawField>),
    Enum(Vec<RawVariant>),
    /// A canonical function signature. None is a Unit return.
    /// Signature references describe callable types, not captured ownership.
    Function {
        parameters: Vec<RawType>,
        return_type: Option<RawType>,
    },
}

/// Unvalidated input. IDs may be sparse and references may point forward.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDecl {
    pub id: u32,
    pub name: String,
    pub kind: RawDeclKind,
}

/// Explicit policy for one validation; intentionally has no default profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SchemaLimits {
    pub max_declarations: usize,
    pub max_fields_per_struct: usize,
    pub max_variants_per_enum: usize,
    pub max_payloads_per_variant: usize,
    /// Fields, variants, and payload slots, including scalar members.
    pub max_total_members: usize,
    pub max_name_bytes: usize,
    pub max_total_name_bytes: usize,
    /// The number of declarations on a longest Named dependency path.
    pub max_depth: usize,
    /// Includes byte scans/comparisons, searches, graph work, and owned copies.
    pub max_validation_work: u64,
}

/// The independent policy dimension that rejected validation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaLimitKind {
    Declarations,
    FieldsPerStruct,
    VariantsPerEnum,
    PayloadsPerVariant,
    TotalMembers,
    NameBytes,
    TotalNameBytes,
    Depth,
    ValidationWork,
}

/// Local schema errors; these do not allocate global diagnostic codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaError {
    ListPolicyRequired,
    UnknownListElement {
        list_index: usize,
        referenced_id: u32,
    },
    ForeignListSchema,
    InvalidTypeKind {
        referenced_id: u32,
    },
    ListLimitExceeded {
        kind: ListSchemaLimitKind,
    },
    InvalidName {
        type_id: u32,
        /// None denotes the type name; Some denotes a field or variant index.
        member_index: Option<usize>,
    },
    DuplicateTypeId {
        type_id: u32,
    },
    DuplicateTypeName {
        type_id: u32,
    },
    DuplicateField {
        type_id: u32,
        member_index: usize,
    },
    DuplicateVariant {
        type_id: u32,
        member_index: usize,
    },
    EmptyEnum {
        type_id: u32,
    },
    UnknownType {
        type_id: u32,
        member_index: usize,
        payload_index: Option<usize>,
        referenced_id: u32,
    },
    ForeignSchema {
        type_id: u32,
    },
    RecursiveType {
        type_id: u32,
    },
    LimitExceeded {
        kind: SchemaLimitKind,
    },
    ArithmeticOverflow,
}

impl fmt::Display for SchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ListPolicyRequired => f.write_str("List requires an explicit schema policy"),
            Self::UnknownListElement { referenced_id, .. } => {
                write!(f, "unknown List element type {referenced_id}")
            }
            Self::ForeignListSchema => f.write_str("List type belongs to another schema"),
            Self::InvalidTypeKind { referenced_id } => {
                write!(
                    f,
                    "type {referenced_id} has an incompatible declaration kind"
                )
            }
            Self::ListLimitExceeded { kind } => write!(f, "schema List {kind:?} limit exceeded"),
            Self::InvalidName { type_id, .. } => write!(f, "invalid name in type {type_id}"),
            Self::DuplicateTypeId { type_id } => write!(f, "duplicate type ID {type_id}"),
            Self::DuplicateTypeName { type_id } => write!(f, "duplicate name for type {type_id}"),
            Self::DuplicateField { type_id, .. } => write!(f, "duplicate field in type {type_id}"),
            Self::DuplicateVariant { type_id, .. } => {
                write!(f, "duplicate variant in type {type_id}")
            }
            Self::EmptyEnum { type_id } => write!(f, "enum {type_id} has no variants"),
            Self::UnknownType { referenced_id, .. } => write!(f, "unknown type {referenced_id}"),
            Self::ForeignSchema { type_id } => {
                write!(f, "type {type_id} belongs to another schema")
            }
            Self::RecursiveType { type_id } => write!(f, "recursive dependency at type {type_id}"),
            Self::LimitExceeded { kind } => write!(f, "schema {kind:?} limit exceeded"),
            Self::ArithmeticOverflow => f.write_str("schema validation arithmetic overflow"),
        }
    }
}

impl std::error::Error for SchemaError {}

#[derive(Debug)]
struct SchemaData {
    identity: SchemaIdentity,
    declarations: Vec<RawDecl>,
    lists: Vec<RawListElement>,
}

/// An immutable, fully validated table. Cloning only shares its Arc.
#[derive(Debug, Clone)]
pub struct Schema {
    data: Arc<SchemaData>,
}

impl PartialEq for Schema {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        self.data.identity == other.data.identity
    }
}

impl Eq for Schema {}

/// An opaque type identity tied to the particular successful validation.
/// Keeping an ID alive also keeps its immutable declaration table alive.
/// Ordering and hashing use the live allocation and declaration position; they
/// are process-local identities, never stable serialization or file IDs.
#[derive(Clone)]
pub struct SchemaTypeId {
    data: Arc<SchemaData>,
    index: usize,
}

/// A normalized List identity in one immutable schema allocation.
#[derive(Clone)]
pub struct ListTypeId {
    data: Arc<SchemaData>,
    index: usize,
}

impl fmt::Debug for ListTypeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ListTypeId")
            .field("element", &self.data.lists[self.index])
            .finish_non_exhaustive()
    }
}
impl PartialEq for ListTypeId {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        self.data.identity == other.data.identity && self.index == other.index
    }
}
impl Eq for ListTypeId {}
impl PartialOrd for ListTypeId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for ListTypeId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.data
            .identity
            .cmp(&other.data.identity)
            .then_with(|| self.index.cmp(&other.index))
    }
}
impl Hash for ListTypeId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.data.identity.hash(state);
        self.index.hash(state);
    }
}

impl fmt::Debug for SchemaTypeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchemaTypeId")
            .field("raw_id", &self.data.declarations[self.index].id)
            .finish_non_exhaustive()
    }
}

impl PartialEq for SchemaTypeId {
    #[inline(always)]
    fn eq(&self, other: &Self) -> bool {
        self.data.identity == other.data.identity && self.index == other.index
    }
}

impl Eq for SchemaTypeId {}

impl PartialOrd for SchemaTypeId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for SchemaTypeId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.data
            .identity
            .cmp(&other.data.identity)
            .then_with(|| self.index.cmp(&other.index))
    }
}

impl Hash for SchemaTypeId {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.data.identity.hash(state);
        self.index.hash(state);
    }
}

impl Schema {
    /// Validates the complete batch before publishing any schema or identity.
    /// No topological reordering or numeric ID remapping is performed.
    pub fn validate(raw: &[RawDecl], limits: &SchemaLimits) -> Result<Self, SchemaError> {
        let mut work = Work::new(limits.max_validation_work);
        validate_declarations(raw, limits, &mut work)?;
        let edges = resolve_edges(raw, &mut work)?;
        validate_graph(raw, &edges, limits, &mut work)?;
        let declarations = copy_declarations(raw, &mut work)?;
        work.charge(1)?;
        check_allocation::<SchemaData>(1)?;
        Ok(Self {
            data: Arc::new(SchemaData {
                identity: next_schema_identity(),
                declarations,
                lists: Vec::new(),
            }),
        })
    }

    /// Validates all explicit and member List requirements, including unused ones.
    pub fn validate_with_lists(
        raw: &[RawDecl],
        lists: &[RawList],
        limits: &SchemaLimits,
        list_limits: &ListSchemaLimits,
    ) -> Result<Self, SchemaError> {
        validate_list_schema(raw, lists, limits, list_limits)
    }

    /// Constant-time count for callers that prepay a complete lookup bound.
    pub fn list_type_count(&self) -> usize {
        self.data.lists.len()
    }

    pub fn list_type(&self, element: RawListElement) -> Option<ListTypeId> {
        self.data
            .lists
            .iter()
            .position(|candidate| *candidate == element)
            .map(|index| ListTypeId {
                data: Arc::clone(&self.data),
                index,
            })
    }

    #[inline]
    pub fn list_element(&self, id: &ListTypeId) -> Result<RawListElement, SchemaError> {
        if self.data.identity != id.data.identity {
            return Err(SchemaError::ForeignListSchema);
        }
        self.data
            .lists
            .get(id.index)
            .copied()
            .ok_or(SchemaError::ForeignListSchema)
    }

    /// Constant-time declaration count for callers that prepay linear lookups.
    pub fn declaration_count(&self) -> usize {
        self.data.declarations.len()
    }

    /// Constant-time ordered metadata access; raw IDs need not be dense.
    pub fn declaration_at(&self, index: usize) -> Option<(SchemaTypeId, &RawDecl)> {
        self.data.declarations.get(index).map(|declaration| {
            (
                SchemaTypeId {
                    data: Arc::clone(&self.data),
                    index,
                },
                declaration,
            )
        })
    }

    /// Looks up an original raw ID without assuming it is a vector index.
    pub fn type_id(&self, raw_id: u32) -> Option<SchemaTypeId> {
        self.data
            .declarations
            .iter()
            .position(|decl| decl.id == raw_id)
            .map(|index| SchemaTypeId {
                data: Arc::clone(&self.data),
                index,
            })
    }

    /// Returns only an immutable declaration from this same schema instance.
    #[inline]
    pub fn declaration(&self, id: &SchemaTypeId) -> Result<&RawDecl, SchemaError> {
        if self.data.identity != id.data.identity {
            return Err(SchemaError::ForeignSchema {
                type_id: id.data.declarations[id.index].id,
            });
        }
        self.data
            .declarations
            .get(id.index)
            .ok_or(SchemaError::ForeignSchema {
                type_id: id.data.declarations[id.index].id,
            })
    }

    /// Appends a canonical signature while preserving all existing type/list identities.
    /// Earlier snapshots stay immutable and reject IDs beyond their own table.
    pub fn intern_function(
        &mut self,
        parameters: Vec<RawType>,
        return_type: Option<RawType>,
        limits: &SchemaLimits,
        list_limits: &ListSchemaLimits,
    ) -> Result<SchemaTypeId, SchemaError> {
        let mut work = Work::new(limits.max_validation_work);
        let mut existing = None;
        for (index, declaration) in self.data.declarations.iter().enumerate() {
            work.charge(1)?;
            if let RawDeclKind::Function {
                parameters: signature,
                return_type: result,
            } = &declaration.kind
            {
                work.charge_slots(signature.len())?;
                if *result == return_type && *signature == parameters {
                    existing = Some(index);
                    break;
                }
            }
        }
        if let Some(index) = existing {
            let id = self.data.declarations[index].id;
            if self.list_type(RawListElement::Function(id)).is_some() {
                return Ok(SchemaTypeId {
                    data: self.data.clone(),
                    index,
                });
            }
        }
        let id = match existing {
            Some(index) => self.data.declarations[index].id,
            None => self
                .data
                .declarations
                .iter()
                .map(|declaration| declaration.id)
                .max()
                .map_or(Some(0), |id| id.checked_add(1))
                .ok_or(SchemaError::ArithmeticOverflow)?,
        };
        let mut raw = copy_declarations(&self.data.declarations, &mut work)?;
        if existing.is_none() {
            let count = checked_total(raw.len(), 1)?;
            work.check_limit(
                count,
                limits.max_declarations,
                SchemaLimitKind::Declarations,
            )?;
            check_allocation::<RawDecl>(count)?;
            let mut name = format!("_lyi_function_{id}");
            while self
                .data
                .declarations
                .iter()
                .any(|declaration| declaration.name == name)
            {
                work.charge_slots(self.data.declarations.len())?;
                name.push('_');
                work.check_limit(
                    name.len(),
                    limits.max_name_bytes,
                    SchemaLimitKind::NameBytes,
                )?;
            }
            work.charge_slots(raw.len())?;
            raw.reserve_exact(1);
            raw.push(RawDecl {
                id,
                name,
                kind: RawDeclKind::Function {
                    parameters,
                    return_type,
                },
            });
        }
        let mut lists = new_vector(checked_total(self.data.lists.len(), 1)?, &mut work)?;
        for element in &self.data.lists {
            work.charge(1)?;
            lists.push(RawList { element: *element });
        }
        lists.push(RawList {
            element: RawListElement::Function(id),
        });
        let mut validated = Self::validate_with_lists(&raw, &lists, limits, list_limits)?;
        let data = Arc::get_mut(&mut validated.data).ok_or(SchemaError::ArithmeticOverflow)?;
        data.identity = self.data.identity;
        self.data = validated.data;
        self.type_id(id)
            .ok_or(SchemaError::ForeignSchema { type_id: id })
    }

    pub fn function_signature(
        &self,
        id: &SchemaTypeId,
    ) -> Result<(&[RawType], Option<RawType>), SchemaError> {
        let declaration = self.declaration(id)?;
        match &declaration.kind {
            RawDeclKind::Function {
                parameters,
                return_type,
            } => Ok((parameters, *return_type)),
            _ => Err(SchemaError::InvalidTypeKind {
                referenced_id: declaration.id,
            }),
        }
    }

    /// Compares a `RawType` resolved in this schema against `expected` without cloning `Arc<SchemaData>`.
    #[inline]
    pub fn raw_type_equals(&self, raw: RawType, expected: &crate::Type) -> Result<bool, SchemaError> {
        Ok(match raw {
            RawType::String => matches!(expected, crate::Type::String),
            RawType::Bool => matches!(expected, crate::Type::Bool),
            RawType::Int => matches!(expected, crate::Type::Int),
            RawType::Float => matches!(expected, crate::Type::Float),
            RawType::OptionInt => matches!(expected, crate::Type::OptionInt),
            RawType::ResultInt => matches!(expected, crate::Type::ResultInt),
            RawType::Named(raw_id) => {
                let index = self
                    .data
                    .declarations
                    .iter()
                    .position(|decl| decl.id == raw_id)
                    .ok_or(SchemaError::ForeignSchema { type_id: raw_id })?;
                if matches!(
                    self.data.declarations[index].kind,
                    RawDeclKind::Function { .. }
                ) {
                    return Err(SchemaError::InvalidTypeKind {
                        referenced_id: raw_id,
                    });
                }
                matches!(
                    expected,
                    crate::Type::Named(id)
                        if id.data.identity == self.data.identity && id.index == index
                )
            }
            RawType::Function(raw_id) => {
                let index = self
                    .data
                    .declarations
                    .iter()
                    .position(|decl| decl.id == raw_id)
                    .ok_or(SchemaError::ForeignSchema { type_id: raw_id })?;
                if !matches!(
                    self.data.declarations[index].kind,
                    RawDeclKind::Function { .. }
                ) {
                    return Err(SchemaError::InvalidTypeKind {
                        referenced_id: raw_id,
                    });
                }
                matches!(
                    expected,
                    crate::Type::Function(id)
                        if id.data.identity == self.data.identity && id.index == index
                )
            }
            RawType::List(element) => {
                let index = self
                    .data
                    .lists
                    .iter()
                    .position(|candidate| *candidate == element)
                    .ok_or(SchemaError::ForeignListSchema)?;
                matches!(
                    expected,
                    crate::Type::List(id)
                        if id.data.identity == self.data.identity && id.index == index
                )
            }
        })
    }

    /// Resolves a complete member/signature type in this schema identity.
    pub fn bind_type(&self, raw: RawType) -> Result<crate::Type, SchemaError> {
        Ok(match raw {
            RawType::String => crate::Type::String,
            RawType::Bool => crate::Type::Bool,
            RawType::Int => crate::Type::Int,
            RawType::Float => crate::Type::Float,
            RawType::OptionInt => crate::Type::OptionInt,
            RawType::ResultInt => crate::Type::ResultInt,
            RawType::Named(raw) => {
                let id = self
                    .type_id(raw)
                    .ok_or(SchemaError::ForeignSchema { type_id: raw })?;
                if matches!(self.declaration(&id)?.kind, RawDeclKind::Function { .. }) {
                    return Err(SchemaError::InvalidTypeKind { referenced_id: raw });
                }
                crate::Type::Named(id)
            }
            RawType::Function(raw) => {
                let id = self
                    .type_id(raw)
                    .ok_or(SchemaError::ForeignSchema { type_id: raw })?;
                self.function_signature(&id)?;
                crate::Type::Function(id)
            }
            RawType::List(element) => crate::Type::List(
                self.list_type(element)
                    .ok_or(SchemaError::ForeignListSchema)?,
            ),
        })
    }
}

struct Work {
    used: u64,
    maximum: u64,
}

impl Work {
    fn new(maximum: u64) -> Self {
        Self { used: 0, maximum }
    }

    fn charge(&mut self, amount: u64) -> Result<(), SchemaError> {
        let next = self
            .used
            .checked_add(amount)
            .ok_or(SchemaError::ArithmeticOverflow)?;
        if next > self.maximum {
            return Err(SchemaError::LimitExceeded {
                kind: SchemaLimitKind::ValidationWork,
            });
        }
        self.used = next;
        Ok(())
    }

    fn charge_slots(&mut self, amount: usize) -> Result<(), SchemaError> {
        self.charge(u64::try_from(amount).map_err(|_| SchemaError::ArithmeticOverflow)?)
    }

    fn check_limit(
        &mut self,
        count: usize,
        maximum: usize,
        kind: SchemaLimitKind,
    ) -> Result<(), SchemaError> {
        self.charge(1)?;
        if count > maximum {
            return Err(SchemaError::LimitExceeded { kind });
        }
        Ok(())
    }
}

fn checked_total(total: usize, amount: usize) -> Result<usize, SchemaError> {
    total
        .checked_add(amount)
        .ok_or(SchemaError::ArithmeticOverflow)
}

fn check_allocation<T>(count: usize) -> Result<(), SchemaError> {
    let bytes = count
        .checked_mul(size_of::<T>())
        .ok_or(SchemaError::ArithmeticOverflow)?;
    if bytes > isize::MAX as usize {
        return Err(SchemaError::ArithmeticOverflow);
    }
    Ok(())
}

fn new_vector<T>(count: usize, work: &mut Work) -> Result<Vec<T>, SchemaError> {
    work.charge(1)?;
    work.charge_slots(count)?;
    check_allocation::<T>(count)?;
    Ok(Vec::with_capacity(count))
}

fn equal_names(a: &str, b: &str, work: &mut Work) -> Result<bool, SchemaError> {
    work.charge(1)?;
    if a.len() != b.len() {
        return Ok(false);
    }
    for (a, b) in a.bytes().zip(b.bytes()) {
        work.charge(1)?;
        if a != b {
            return Ok(false);
        }
    }
    Ok(true)
}

fn validate_name(
    name: &str,
    type_id: u32,
    member_index: Option<usize>,
    total_names: &mut usize,
    limits: &SchemaLimits,
    work: &mut Work,
) -> Result<(), SchemaError> {
    work.check_limit(
        name.len(),
        limits.max_name_bytes,
        SchemaLimitKind::NameBytes,
    )?;
    work.charge(1)?;
    *total_names = checked_total(*total_names, name.len())?;
    work.check_limit(
        *total_names,
        limits.max_total_name_bytes,
        SchemaLimitKind::TotalNameBytes,
    )?;
    work.charge(1)?;
    if name.is_empty() {
        return Err(SchemaError::InvalidName {
            type_id,
            member_index,
        });
    }
    for (index, byte) in name.bytes().enumerate() {
        work.charge(1)?;
        if !(byte.is_ascii_alphabetic() || byte == b'_' || (index != 0 && byte.is_ascii_digit())) {
            return Err(SchemaError::InvalidName {
                type_id,
                member_index,
            });
        }
    }
    if member_index.is_none() {
        for reserved in ["Unit", "String", "Bool", "Int", "OptionInt", "ResultInt"] {
            if equal_names(name, reserved, work)? {
                return Err(SchemaError::InvalidName {
                    type_id,
                    member_index,
                });
            }
        }
    }
    Ok(())
}

fn add_members(
    total: &mut usize,
    count: usize,
    limits: &SchemaLimits,
    work: &mut Work,
) -> Result<(), SchemaError> {
    work.charge(1)?;
    *total = checked_total(*total, count)?;
    work.check_limit(
        *total,
        limits.max_total_members,
        SchemaLimitKind::TotalMembers,
    )
}

fn validate_declarations(
    raw: &[RawDecl],
    limits: &SchemaLimits,
    work: &mut Work,
) -> Result<(), SchemaError> {
    work.check_limit(
        raw.len(),
        limits.max_declarations,
        SchemaLimitKind::Declarations,
    )?;
    let mut total_members = 0;
    let mut total_names = 0;
    for (index, decl) in raw.iter().enumerate() {
        work.charge(1)?;
        validate_name(&decl.name, decl.id, None, &mut total_names, limits, work)?;
        for previous in &raw[..index] {
            work.charge(1)?;
            if previous.id == decl.id {
                return Err(SchemaError::DuplicateTypeId { type_id: decl.id });
            }
            if equal_names(&previous.name, &decl.name, work)? {
                return Err(SchemaError::DuplicateTypeName { type_id: decl.id });
            }
        }
        match &decl.kind {
            RawDeclKind::Function {
                parameters,
                return_type,
            } => {
                work.check_limit(
                    parameters.len(),
                    limits.max_payloads_per_variant,
                    SchemaLimitKind::PayloadsPerVariant,
                )?;
                add_members(
                    &mut total_members,
                    checked_total(parameters.len(), usize::from(return_type.is_some()))?,
                    limits,
                    work,
                )?;
            }
            RawDeclKind::Struct(fields) => {
                work.check_limit(
                    fields.len(),
                    limits.max_fields_per_struct,
                    SchemaLimitKind::FieldsPerStruct,
                )?;
                add_members(&mut total_members, fields.len(), limits, work)?;
                for (field_index, field) in fields.iter().enumerate() {
                    work.charge(1)?;
                    validate_name(
                        &field.name,
                        decl.id,
                        Some(field_index),
                        &mut total_names,
                        limits,
                        work,
                    )?;
                    for previous in &fields[..field_index] {
                        work.charge(1)?;
                        if equal_names(&previous.name, &field.name, work)? {
                            return Err(SchemaError::DuplicateField {
                                type_id: decl.id,
                                member_index: field_index,
                            });
                        }
                    }
                }
            }
            RawDeclKind::Enum(variants) => {
                work.charge(1)?;
                if variants.is_empty() {
                    return Err(SchemaError::EmptyEnum { type_id: decl.id });
                }
                work.check_limit(
                    variants.len(),
                    limits.max_variants_per_enum,
                    SchemaLimitKind::VariantsPerEnum,
                )?;
                add_members(&mut total_members, variants.len(), limits, work)?;
                for (variant_index, variant) in variants.iter().enumerate() {
                    work.charge(1)?;
                    validate_name(
                        &variant.name,
                        decl.id,
                        Some(variant_index),
                        &mut total_names,
                        limits,
                        work,
                    )?;
                    work.check_limit(
                        variant.payloads.len(),
                        limits.max_payloads_per_variant,
                        SchemaLimitKind::PayloadsPerVariant,
                    )?;
                    add_members(&mut total_members, variant.payloads.len(), limits, work)?;
                    for previous in &variants[..variant_index] {
                        work.charge(1)?;
                        if equal_names(&previous.name, &variant.name, work)? {
                            return Err(SchemaError::DuplicateVariant {
                                type_id: decl.id,
                                member_index: variant_index,
                            });
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn add_edge(
    ty: RawType,
    type_id: u32,
    member_index: usize,
    payload_index: Option<usize>,
    raw: &[RawDecl],
    edges: &mut Vec<usize>,
    work: &mut Work,
) -> Result<(), SchemaError> {
    work.charge(1)?;
    if matches!(ty, RawType::List(_)) {
        return Err(SchemaError::ListPolicyRequired);
    }
    if let RawType::Named(referenced_id) | RawType::Function(referenced_id) = ty {
        for (index, target) in raw.iter().enumerate() {
            work.charge(1)?;
            if target.id == referenced_id {
                if matches!(ty, RawType::Function(_))
                    != matches!(target.kind, RawDeclKind::Function { .. })
                {
                    return Err(SchemaError::InvalidTypeKind { referenced_id });
                }
                if matches!(ty, RawType::Function(_)) {
                    return Ok(());
                }
                work.charge(1)?;
                edges.push(index);
                return Ok(());
            }
        }
        return Err(SchemaError::UnknownType {
            type_id,
            member_index,
            payload_index,
            referenced_id,
        });
    }
    Ok(())
}

fn resolve_edges(raw: &[RawDecl], work: &mut Work) -> Result<Vec<Vec<usize>>, SchemaError> {
    let mut graph = new_vector(raw.len(), work)?;
    for decl in raw {
        work.charge(1)?;
        let capacity = match &decl.kind {
            RawDeclKind::Function {
                parameters,
                return_type,
            } => checked_total(parameters.len(), usize::from(return_type.is_some()))?,
            RawDeclKind::Struct(fields) => fields.len(),
            RawDeclKind::Enum(variants) => {
                let mut count = 0;
                for variant in variants {
                    work.charge(1)?;
                    count = checked_total(count, variant.payloads.len())?;
                }
                count
            }
        };
        let mut edges = new_vector(capacity, work)?;
        match &decl.kind {
            RawDeclKind::Function {
                parameters,
                return_type,
            } => {
                for (index, ty) in parameters.iter().chain(return_type.iter()).enumerate() {
                    add_edge(*ty, decl.id, index, None, raw, &mut edges, work)?;
                }
                // Callable signatures do not own values of their parameter types.
                edges.clear();
            }
            RawDeclKind::Struct(fields) => {
                for (index, field) in fields.iter().enumerate() {
                    add_edge(field.ty, decl.id, index, None, raw, &mut edges, work)?;
                }
            }
            RawDeclKind::Enum(variants) => {
                for (variant_index, variant) in variants.iter().enumerate() {
                    work.charge(1)?;
                    for (payload_index, ty) in variant.payloads.iter().enumerate() {
                        add_edge(
                            *ty,
                            decl.id,
                            variant_index,
                            Some(payload_index),
                            raw,
                            &mut edges,
                            work,
                        )?;
                    }
                }
            }
        }
        work.charge(1)?;
        graph.push(edges);
    }
    Ok(graph)
}

#[derive(Clone, Copy)]
struct Frame {
    node: usize,
    next_edge: usize,
}

fn validate_graph(
    raw: &[RawDecl],
    edges: &[Vec<usize>],
    limits: &SchemaLimits,
    work: &mut Work,
) -> Result<(), SchemaError> {
    let mut states = new_vector(raw.len(), work)?;
    let mut depths = new_vector(raw.len(), work)?;
    let mut stack = new_vector::<Frame>(raw.len(), work)?;
    for _ in raw {
        work.charge(2)?;
        states.push(0_u8);
        depths.push(1_usize);
    }
    for start in 0..raw.len() {
        work.charge(1)?;
        if states[start] != 0 {
            continue;
        }
        work.check_limit(1, limits.max_depth, SchemaLimitKind::Depth)?;
        work.charge(2)?;
        states[start] = 1;
        stack.push(Frame {
            node: start,
            next_edge: 0,
        });
        while let Some(frame) = stack.last().copied() {
            work.charge(1)?;
            if frame.next_edge == edges[frame.node].len() {
                work.charge(2)?;
                states[frame.node] = 2;
                stack.pop();
                continue;
            }
            work.charge(1)?;
            let child = edges[frame.node][frame.next_edge];
            match states[child] {
                0 => {
                    let depth = checked_total(stack.len(), 1)?;
                    work.check_limit(depth, limits.max_depth, SchemaLimitKind::Depth)?;
                    work.charge(2)?;
                    states[child] = 1;
                    stack.push(Frame {
                        node: child,
                        next_edge: 0,
                    });
                }
                1 => {
                    return Err(SchemaError::RecursiveType {
                        type_id: raw[child].id,
                    });
                }
                _ => {
                    work.charge(2)?;
                    let depth = checked_total(depths[child], 1)?;
                    work.check_limit(depth, limits.max_depth, SchemaLimitKind::Depth)?;
                    depths[frame.node] = depths[frame.node].max(depth);
                    let last = stack.last_mut().expect("the current frame is present");
                    last.next_edge = checked_total(last.next_edge, 1)?;
                }
            }
        }
    }
    Ok(())
}

fn copy_name(name: &str, work: &mut Work) -> Result<String, SchemaError> {
    work.charge(1)?;
    work.charge_slots(name.len())?;
    check_allocation::<u8>(name.len())?;
    Ok(name.to_owned())
}

fn copy_declarations(raw: &[RawDecl], work: &mut Work) -> Result<Vec<RawDecl>, SchemaError> {
    let mut declarations = new_vector(raw.len(), work)?;
    for decl in raw {
        work.charge(1)?;
        let name = copy_name(&decl.name, work)?;
        let kind = match &decl.kind {
            RawDeclKind::Function {
                parameters,
                return_type,
            } => {
                let mut copied = new_vector(parameters.len(), work)?;
                for parameter in parameters {
                    work.charge(1)?;
                    copied.push(*parameter);
                }
                work.charge(1)?;
                RawDeclKind::Function {
                    parameters: copied,
                    return_type: *return_type,
                }
            }
            RawDeclKind::Struct(raw_fields) => {
                let mut fields = new_vector(raw_fields.len(), work)?;
                for field in raw_fields {
                    work.charge(1)?;
                    let name = copy_name(&field.name, work)?;
                    fields.push(RawField { name, ty: field.ty });
                }
                RawDeclKind::Struct(fields)
            }
            RawDeclKind::Enum(raw_variants) => {
                let mut variants = new_vector(raw_variants.len(), work)?;
                for variant in raw_variants {
                    work.charge(1)?;
                    let name = copy_name(&variant.name, work)?;
                    let mut payloads = new_vector(variant.payloads.len(), work)?;
                    for ty in &variant.payloads {
                        work.charge(1)?;
                        payloads.push(*ty);
                    }
                    variants.push(RawVariant { name, payloads });
                }
                RawDeclKind::Enum(variants)
            }
        };
        declarations.push(RawDecl {
            id: decl.id,
            name,
            kind,
        });
    }
    Ok(declarations)
}

#[derive(Clone, Copy)]
enum ListOrigin {
    Explicit(usize),
    Member {
        type_id: u32,
        member_index: usize,
        payload_index: Option<usize>,
    },
}

impl ListOrigin {
    fn unknown(self, referenced_id: u32) -> SchemaError {
        match self {
            Self::Explicit(list_index) => SchemaError::UnknownListElement {
                list_index,
                referenced_id,
            },
            Self::Member {
                type_id,
                member_index,
                payload_index,
            } => SchemaError::UnknownType {
                type_id,
                member_index,
                payload_index,
                referenced_id,
            },
        }
    }
}

struct ListValidation<'a> {
    raw: &'a [RawDecl],
    limits: &'a SchemaLimits,
    list_limits: &'a ListSchemaLimits,
    work: Work,
    resolution_work: u64,
    raw_lists: usize,
    elements: Vec<RawListElement>,
    edges: usize,
}

impl ListValidation<'_> {
    fn check(
        &mut self,
        amount: usize,
        maximum: usize,
        kind: ListSchemaLimitKind,
    ) -> Result<(), SchemaError> {
        self.work.charge(1)?;
        if amount > maximum {
            return Err(SchemaError::ListLimitExceeded { kind });
        }
        Ok(())
    }

    fn resolution(&mut self, amount: u64) -> Result<(), SchemaError> {
        self.work.charge(amount)?;
        let next = self
            .resolution_work
            .checked_add(amount)
            .ok_or(SchemaError::ArithmeticOverflow)?;
        if next > self.list_limits.max_list_resolution_work {
            return Err(SchemaError::ListLimitExceeded {
                kind: ListSchemaLimitKind::ListResolutionWork,
            });
        }
        self.resolution_work = next;
        Ok(())
    }

    fn named_index(&mut self, id: u32, origin: ListOrigin) -> Result<usize, SchemaError> {
        let raw = self.raw;
        for (index, declaration) in raw.iter().enumerate() {
            self.resolution(1)?;
            if declaration.id == id {
                return Ok(index);
            }
        }
        Err(origin.unknown(id))
    }

    fn element_index(&mut self, element: RawListElement) -> Result<Option<usize>, SchemaError> {
        for index in 0..self.elements.len() {
            self.resolution(1)?;
            if self.elements[index] == element {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    fn intern(&mut self, element: RawListElement, origin: ListOrigin) -> Result<(), SchemaError> {
        self.resolution(1)?;
        if let RawListElement::Named(id) | RawListElement::Function(id) = element {
            let index = self.named_index(id, origin)?;
            if matches!(element, RawListElement::Function(_))
                != matches!(self.raw[index].kind, RawDeclKind::Function { .. })
            {
                return Err(SchemaError::InvalidTypeKind { referenced_id: id });
            }
        }
        if self.element_index(element)?.is_some() {
            return Ok(());
        }
        let count = checked_total(self.elements.len(), 1)?;
        self.check(
            count,
            self.list_limits.max_list_descriptors,
            ListSchemaLimitKind::ListDescriptors,
        )?;
        check_allocation::<RawListElement>(count)?;
        if self.elements.len() == self.elements.capacity() {
            self.resolution(u64::try_from(count).map_err(|_| SchemaError::ArithmeticOverflow)?)?;
            self.elements.reserve_exact(1);
        }
        self.resolution(1)?;
        self.elements.push(element);
        Ok(())
    }

    fn member(&mut self, ty: RawType, origin: ListOrigin) -> Result<(), SchemaError> {
        self.work.charge(1)?;
        if let RawType::List(element) = ty {
            self.raw_lists = checked_total(self.raw_lists, 1)?;
            self.check(
                self.raw_lists,
                self.list_limits.max_raw_list_descriptors,
                ListSchemaLimitKind::RawListDescriptors,
            )?;
            self.intern(element, origin)?;
        }
        Ok(())
    }

    fn edge(&mut self, edges: &mut Vec<usize>, child: usize) -> Result<(), SchemaError> {
        let count = checked_total(self.edges, 1)?;
        self.check(
            count,
            self.list_limits.max_combined_type_edges,
            ListSchemaLimitKind::CombinedTypeEdges,
        )?;
        let slots = checked_total(edges.len(), 1)?;
        check_allocation::<usize>(slots)?;
        if edges.len() == edges.capacity() {
            self.work.charge_slots(slots)?;
            edges.reserve_exact(1);
        }
        self.work.charge(1)?;
        edges.push(child);
        self.edges = count;
        Ok(())
    }

    fn member_edge(
        &mut self,
        edges: &mut Vec<usize>,
        ty: RawType,
        origin: ListOrigin,
    ) -> Result<(), SchemaError> {
        self.work.charge(1)?;
        let child = match ty {
            RawType::String
            | RawType::Bool
            | RawType::Int
            | RawType::Float
            | RawType::OptionInt
            | RawType::ResultInt => return Ok(()),
            RawType::Function(id) => {
                let index = self.named_index(id, origin)?;
                if !matches!(self.raw[index].kind, RawDeclKind::Function { .. }) {
                    return Err(SchemaError::InvalidTypeKind { referenced_id: id });
                }
                return Ok(());
            }
            RawType::Named(id) => {
                let index = self.named_index(id, origin)?;
                if matches!(self.raw[index].kind, RawDeclKind::Function { .. }) {
                    return Err(SchemaError::InvalidTypeKind { referenced_id: id });
                }
                index
            }
            RawType::List(element) => {
                // Every member was interned during the bounded collection pass.
                let index = self.element_index(element)?.expect("collected List member");
                checked_total(self.raw.len(), index)?
            }
        };
        self.edge(edges, child)
    }

    fn graph(&mut self) -> Result<Vec<Vec<usize>>, SchemaError> {
        let count = checked_total(self.raw.len(), self.elements.len())?;
        self.check(
            count,
            self.list_limits.max_combined_type_nodes,
            ListSchemaLimitKind::CombinedTypeNodes,
        )?;
        let mut graph = new_vector(count, &mut self.work)?;
        let raw = self.raw;
        for declaration in raw {
            self.work.charge(1)?;
            let mut edges = Vec::new();
            match &declaration.kind {
                RawDeclKind::Function {
                    parameters,
                    return_type,
                } => {
                    for (member_index, ty) in
                        parameters.iter().chain(return_type.iter()).enumerate()
                    {
                        self.member_edge(
                            &mut edges,
                            *ty,
                            ListOrigin::Member {
                                type_id: declaration.id,
                                member_index,
                                payload_index: None,
                            },
                        )?;
                    }
                    edges.clear();
                }
                RawDeclKind::Struct(fields) => {
                    for (member_index, field) in fields.iter().enumerate() {
                        self.member_edge(
                            &mut edges,
                            field.ty,
                            ListOrigin::Member {
                                type_id: declaration.id,
                                member_index,
                                payload_index: None,
                            },
                        )?;
                    }
                }
                RawDeclKind::Enum(variants) => {
                    for (member_index, variant) in variants.iter().enumerate() {
                        self.work.charge(1)?;
                        for (payload_index, ty) in variant.payloads.iter().enumerate() {
                            self.member_edge(
                                &mut edges,
                                *ty,
                                ListOrigin::Member {
                                    type_id: declaration.id,
                                    member_index,
                                    payload_index: Some(payload_index),
                                },
                            )?;
                        }
                    }
                }
            }
            self.work.charge(1)?;
            graph.push(edges);
        }
        for index in 0..self.elements.len() {
            self.work.charge(1)?;
            let mut edges = Vec::new();
            if let RawListElement::Named(id) = self.elements[index] {
                let child = self.named_index(id, ListOrigin::Explicit(index))?;
                self.edge(&mut edges, child)?;
            }
            self.work.charge(1)?;
            graph.push(edges);
        }
        Ok(graph)
    }

    fn validate_graph(&mut self, graph: &[Vec<usize>]) -> Result<(), SchemaError> {
        #[derive(Clone, Copy)]
        struct ListFrame {
            node: usize,
            next: usize,
            named_prefix: usize,
        }
        let count = graph.len();
        let mut states = new_vector(count, &mut self.work)?;
        let mut depths = new_vector(count, &mut self.work)?;
        let mut named_depths = new_vector(count, &mut self.work)?;
        let mut stack = new_vector::<ListFrame>(count, &mut self.work)?;
        for node in 0..count {
            self.work.charge(3)?;
            states.push(0_u8);
            depths.push(1_usize);
            named_depths.push(usize::from(node < self.raw.len()));
        }
        for start in 0..count {
            self.work.charge(1)?;
            if states[start] != 0 {
                continue;
            }
            self.check(
                1,
                self.list_limits.max_combined_type_depth,
                ListSchemaLimitKind::CombinedTypeDepth,
            )?;
            let named_prefix = usize::from(start < self.raw.len());
            self.work
                .check_limit(named_prefix, self.limits.max_depth, SchemaLimitKind::Depth)?;
            self.work.charge(2)?;
            states[start] = 1;
            stack.push(ListFrame {
                node: start,
                next: 0,
                named_prefix,
            });
            while let Some(frame) = stack.last().copied() {
                self.work.charge(1)?;
                if frame.next == graph[frame.node].len() {
                    self.work.charge(2)?;
                    states[frame.node] = 2;
                    stack.pop();
                    continue;
                }
                self.work.charge(1)?;
                let child = graph[frame.node][frame.next];
                match states[child] {
                    0 => {
                        let depth = checked_total(stack.len(), 1)?;
                        self.check(
                            depth,
                            self.list_limits.max_combined_type_depth,
                            ListSchemaLimitKind::CombinedTypeDepth,
                        )?;
                        let named_prefix =
                            checked_total(frame.named_prefix, usize::from(child < self.raw.len()))?;
                        self.work.check_limit(
                            named_prefix,
                            self.limits.max_depth,
                            SchemaLimitKind::Depth,
                        )?;
                        self.work.charge(2)?;
                        states[child] = 1;
                        stack.push(ListFrame {
                            node: child,
                            next: 0,
                            named_prefix,
                        });
                    }
                    1 => {
                        let type_id = if child < self.raw.len() {
                            self.raw[child].id
                        } else {
                            match self.elements[child - self.raw.len()] {
                                RawListElement::Named(id) => id,
                                _ => unreachable!("a scalar List has no outgoing edges"),
                            }
                        };
                        return Err(SchemaError::RecursiveType { type_id });
                    }
                    _ => {
                        self.work.charge(3)?;
                        let depth = checked_total(depths[child], 1)?;
                        self.check(
                            depth,
                            self.list_limits.max_combined_type_depth,
                            ListSchemaLimitKind::CombinedTypeDepth,
                        )?;
                        depths[frame.node] = depths[frame.node].max(depth);
                        let named_depth = checked_total(
                            named_depths[child],
                            usize::from(frame.node < self.raw.len()),
                        )?;
                        self.work.check_limit(
                            named_depth,
                            self.limits.max_depth,
                            SchemaLimitKind::Depth,
                        )?;
                        named_depths[frame.node] = named_depths[frame.node].max(named_depth);
                        let parent = stack.last_mut().expect("current frame exists");
                        parent.next = checked_total(parent.next, 1)?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn validate_list_schema(
    raw: &[RawDecl],
    lists: &[RawList],
    limits: &SchemaLimits,
    list_limits: &ListSchemaLimits,
) -> Result<Schema, SchemaError> {
    let mut validation = ListValidation {
        raw,
        limits,
        list_limits,
        work: Work::new(limits.max_validation_work),
        resolution_work: 0,
        raw_lists: lists.len(),
        elements: Vec::new(),
        edges: 0,
    };
    validation.check(
        lists.len(),
        list_limits.max_raw_list_descriptors,
        ListSchemaLimitKind::RawListDescriptors,
    )?;
    validate_declarations(raw, limits, &mut validation.work)?;
    for (index, list) in lists.iter().enumerate() {
        validation.intern(list.element, ListOrigin::Explicit(index))?;
    }
    for declaration in raw {
        validation.work.charge(1)?;
        if equal_names(&declaration.name, "List", &mut validation.work)? {
            return Err(SchemaError::InvalidName {
                type_id: declaration.id,
                member_index: None,
            });
        }
        match &declaration.kind {
            RawDeclKind::Function {
                parameters,
                return_type,
            } => {
                for (member_index, ty) in parameters.iter().chain(return_type.iter()).enumerate() {
                    validation.member(
                        *ty,
                        ListOrigin::Member {
                            type_id: declaration.id,
                            member_index,
                            payload_index: None,
                        },
                    )?;
                }
            }
            RawDeclKind::Struct(fields) => {
                for (member_index, field) in fields.iter().enumerate() {
                    validation.member(
                        field.ty,
                        ListOrigin::Member {
                            type_id: declaration.id,
                            member_index,
                            payload_index: None,
                        },
                    )?;
                }
            }
            RawDeclKind::Enum(variants) => {
                for (member_index, variant) in variants.iter().enumerate() {
                    validation.work.charge(1)?;
                    for (payload_index, ty) in variant.payloads.iter().enumerate() {
                        validation.member(
                            *ty,
                            ListOrigin::Member {
                                type_id: declaration.id,
                                member_index,
                                payload_index: Some(payload_index),
                            },
                        )?;
                    }
                }
            }
        }
    }
    let graph = validation.graph()?;
    validation.validate_graph(&graph)?;
    let declarations = copy_declarations(raw, &mut validation.work)?;
    validation.work.charge(1)?;
    check_allocation::<SchemaData>(1)?;
    Ok(Schema {
        data: Arc::new(SchemaData {
            identity: next_schema_identity(),
            declarations,
            lists: validation.elements,
        }),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_totals_reject_usize_overflow() {
        assert_eq!(checked_total(usize::MAX - 1, 1), Ok(usize::MAX));
        assert_eq!(
            checked_total(usize::MAX, 1),
            Err(SchemaError::ArithmeticOverflow)
        );
    }

    #[test]
    fn work_rejects_u64_overflow_without_wrapping() {
        let mut work = Work::new(u64::MAX);
        assert_eq!(work.charge(u64::MAX), Ok(()));
        assert_eq!(work.charge(1), Err(SchemaError::ArithmeticOverflow));
        assert_eq!(work.used, u64::MAX);
    }

    #[test]
    fn allocation_size_is_checked_before_reserving() {
        assert_eq!(check_allocation::<u8>(0), Ok(()));
        assert_eq!(
            check_allocation::<u64>(usize::MAX),
            Err(SchemaError::ArithmeticOverflow)
        );
        assert_eq!(
            check_allocation::<u8>(usize::MAX),
            Err(SchemaError::ArithmeticOverflow)
        );
    }
}
