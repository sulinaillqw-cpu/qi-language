//! Explicit v11 wire format. Process-local schema identities never cross this boundary.
use lyi_bytecode::{
    prepare_application_controlled, prepare_program_controlled, schema::*, BytecodeFunction,
    BytecodeProfile, BytecodeProgram, FunctionId, FunctionSignature, Instruction,
    PreparationErrorKind, PreparationLimits, RodataTable, RodataTableKind, SystemOperation, Type,
    VerifiedProgram, BYTECODE_VERSION,
};
use lyi_diagnostics::{SourceId, Span};
use std::{fmt, fs, io::Write, mem::size_of, path::Path};

pub const NEW_ARTIFACT_FORMAT_VERSION: u16 = 11;
pub const FLOAT_ARTIFACT_FORMAT_VERSION: u16 = 12;
pub const V13_ARTIFACT_FORMAT_VERSION: u16 = 13;
pub const V14_ARTIFACT_FORMAT_VERSION: u16 = 14;
pub const V15_ARTIFACT_FORMAT_VERSION: u16 = 15;
pub const V16_ARTIFACT_FORMAT_VERSION: u16 = 16;
pub const V17_ARTIFACT_FORMAT_VERSION: u16 = 17;
pub const LATEST_ARTIFACT_FORMAT_VERSION: u16 = 17;
const HEADER: u64 = 128;
const HEADER_V17: u64 = 152;
const MAX_RODATA_TABLES: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecAbort {
    Cancelled,
    DeadlineExceeded,
    WorkExceeded,
    ArithmeticOverflow,
}
pub trait CodecControl {
    fn observe(&self, work: u64) -> Result<(), CodecAbort>;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodecLimits {
    pub max_file_bytes: u64,
    pub max_sources: usize,
    pub max_source_path_bytes: usize,
    pub max_declared_source_bytes: u64,
    pub max_one_text_bytes: usize,
    pub max_text_bytes: u64,
    pub max_named_types: usize,
    pub max_list_types: usize,
    pub max_members: usize,
    pub max_functions: usize,
    pub max_parameters: usize,
    pub max_locals: usize,
    pub max_instructions: usize,
    pub max_workspace_bytes: u64,
    pub max_work: u64,
    pub max_legacy_cells: u64,
    pub checkpoint_bytes: usize,
}
pub struct CodecOptions<'a> {
    pub limits: &'a CodecLimits,
    pub schema: &'a SchemaLimits,
    pub lists: &'a ListSchemaLimits,
    pub preparation: &'a PreparationLimits,
    pub control: &'a dyn CodecControl,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CodecUsage {
    pub input_bytes: u64,
    pub output_bytes: u64,
    pub text_bytes: u64,
    /// Cumulative requests made by the codec, not allocator overhead or peak RSS.
    pub workspace_bytes: u64,
    pub work: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecLimitKind {
    FileBytes,
    Sources,
    SourcePathBytes,
    DeclaredSourceBytes,
    OneTextBytes,
    TextBytes,
    NamedTypes,
    ListTypes,
    Members,
    Functions,
    Parameters,
    Locals,
    Instructions,
    WorkspaceBytes,
    Work,
    LegacyCells,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecErrorKind {
    BadMagic,
    UnsupportedVersion,
    UnsupportedModel,
    UnsupportedProfile,
    InvalidFlags,
    InvalidDirectory,
    Truncated,
    InvalidUtf8,
    InvalidBool,
    InvalidTag,
    InvalidLength,
    InvalidSource,
    InvalidType,
    InvalidMetadata,
    InvalidInstruction,
    TrailingBytes,
    LimitExceeded(CodecLimitKind),
    ArithmeticOverflow,
    ControlAborted(CodecAbort),
    Schema(SchemaError),
    Preparation(PreparationErrorKind),
    LegacyRecovery,
    Io(std::io::ErrorKind),
    ArtifactExists,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodecError {
    pub kind: CodecErrorKind,
    pub offset: u64,
    pub usage: CodecUsage,
}
impl fmt::Display for CodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "artifact {:?} at byte {}", self.kind, self.offset)
    }
}
impl std::error::Error for CodecError {}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactSource {
    pub id: SourceId,
    pub path: String,
    pub utf8_bytes: u32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactMemberSpans {
    pub span: Span,
    pub payloads: Vec<Span>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactTypeSpans {
    pub declaration: Span,
    pub members: Vec<ArtifactMemberSpans>,
}
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArtifactMetadata {
    pub sources: Vec<ArtifactSource>,
    pub types: Vec<ArtifactTypeSpans>,
}
#[derive(Debug)]
pub enum DecodedProgram {
    Legacy(crate::VerifiedLegacyArtifact),
    Typed(VerifiedProgram),
    Application(VerifiedProgram),
}
#[derive(Debug)]
pub struct DecodedArtifact {
    pub program: DecodedProgram,
    pub metadata: ArtifactMetadata,
    pub usage: CodecUsage,
}

struct Meter<'a> {
    version: u16,
    options: &'a CodecOptions<'a>,
    usage: CodecUsage,
}
impl<'a> Meter<'a> {
    fn new(options: &'a CodecOptions<'a>, input: usize) -> Result<Self, CodecError> {
        let mut meter = Self {
            version: NEW_ARTIFACT_FORMAT_VERSION,
            options,
            usage: CodecUsage {
                input_bytes: input as u64,
                ..Default::default()
            },
        };
        if options.limits.checkpoint_bytes == 0 || options.limits.checkpoint_bytes > 65_536 {
            return Err(meter.error(CodecErrorKind::InvalidLength, 0));
        }
        meter.limit(
            input as u64,
            options.limits.max_file_bytes,
            CodecLimitKind::FileBytes,
            0,
        )?;
        meter.charge(1, 0)?;
        Ok(meter)
    }
    fn error(&self, kind: CodecErrorKind, offset: u64) -> CodecError {
        CodecError {
            kind,
            offset,
            usage: self.usage,
        }
    }
    fn limit(&self, value: u64, max: u64, kind: CodecLimitKind, at: u64) -> Result<(), CodecError> {
        if value > max {
            Err(self.error(CodecErrorKind::LimitExceeded(kind), at))
        } else {
            Ok(())
        }
    }
    fn charge(&mut self, amount: u64, at: u64) -> Result<(), CodecError> {
        self.options
            .control
            .observe(amount)
            .map_err(|abort| self.error(CodecErrorKind::ControlAborted(abort), at))?;
        let next = self
            .usage
            .work
            .checked_add(amount)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow, at))?;
        self.limit(next, self.options.limits.max_work, CodecLimitKind::Work, at)?;
        self.usage.work = next;
        Ok(())
    }
    fn scan(&mut self, count: usize, at: u64) -> Result<(), CodecError> {
        let batch = self.options.limits.checkpoint_bytes;
        let mut done = 0;
        while done < count {
            let step = batch.min(count - done);
            self.charge(step as u64, at + done as u64)?;
            done += step;
        }
        Ok(())
    }
    fn reserve<T>(&mut self, count: usize, at: u64) -> Result<(), CodecError> {
        let bytes = count
            .checked_mul(size_of::<T>())
            .filter(|bytes| *bytes <= isize::MAX as usize)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow, at))?
            as u64;
        let next = self
            .usage
            .workspace_bytes
            .checked_add(bytes)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow, at))?;
        self.limit(
            next,
            self.options.limits.max_workspace_bytes,
            CodecLimitKind::WorkspaceBytes,
            at,
        )?;
        self.charge(1, at)?;
        self.usage.workspace_bytes = next;
        Ok(())
    }
    fn text(&mut self, bytes: usize, at: u64) -> Result<(), CodecError> {
        self.limit(
            bytes as u64,
            self.options.limits.max_one_text_bytes as u64,
            CodecLimitKind::OneTextBytes,
            at,
        )?;
        let next = self
            .usage
            .text_bytes
            .checked_add(bytes as u64)
            .ok_or_else(|| self.error(CodecErrorKind::ArithmeticOverflow, at))?;
        self.limit(
            next,
            self.options.limits.max_text_bytes,
            CodecLimitKind::TextBytes,
            at,
        )?;
        self.usage.text_bytes = next;
        Ok(())
    }
}

/// Dispatches once; each selected decoder owns one cumulative decode budget.
/// The result is a preparation proof, never merely a deserialized raw program.
pub fn decode_artifact(
    bytes: &[u8],
    options: &CodecOptions<'_>,
) -> Result<DecodedArtifact, CodecError> {
    let empty = |kind| CodecError {
        kind,
        offset: 0,
        usage: CodecUsage::default(),
    };
    if bytes.get(..6) != Some(crate::ARTIFACT_MAGIC) {
        return Err(empty(CodecErrorKind::BadMagic));
    }
    let version = bytes
        .get(6..8)
        .ok_or_else(|| empty(CodecErrorKind::Truncated))?;
    match u16::from_le_bytes([version[0], version[1]]) {
        10 => crate::legacy_codec::decode_v10(bytes, options),
        11 => decode_version(bytes, options, 11),
        12 => decode_version(bytes, options, 12),
        13 => decode_version(bytes, options, 13),
        14 => decode_version(bytes, options, 14),
        15 => decode_version(bytes, options, 15),
        16 => decode_version(bytes, options, 16),
        17 => decode_version(bytes, options, 17),
        _ => Err(empty(CodecErrorKind::UnsupportedVersion)),
    }
}

/// New-format writing is explicit. The legacy writer remains its v10 API.
pub fn write_new_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        NEW_ARTIFACT_FORMAT_VERSION,
    )
}
pub fn write_latest_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        LATEST_ARTIFACT_FORMAT_VERSION,
    )
}
/// Explicit finite-Float/system-service format, preserved after v13.
pub fn write_v12_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        FLOAT_ARTIFACT_FORMAT_VERSION,
    )
}
/// Explicit v13 closure/list-mutation format, preserved after v14.
pub fn write_v13_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        V13_ARTIFACT_FORMAT_VERSION,
    )
}
/// Explicit v14 crypto/bitwise format, preserved after v15.
pub fn write_v14_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        V14_ARTIFACT_FORMAT_VERSION,
    )
}
/// Explicit v15 fast text/codec format, preserved after v16.
pub fn write_v15_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        V15_ARTIFACT_FORMAT_VERSION,
    )
}
/// Explicit v16 pattern/json/net format, preserved after v17.
pub fn write_v16_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
) -> Result<(), CodecError> {
    write_artifact_version(
        program,
        metadata,
        path,
        options,
        V16_ARTIFACT_FORMAT_VERSION,
    )
}
fn write_artifact_version(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    path: &Path,
    options: &CodecOptions<'_>,
    version: u16,
) -> Result<(), CodecError> {
    let (bytes, usage) = encode_metered_version(program, metadata, options, version)?;
    let mut meter = Meter {
        options,
        usage,
        version,
    };
    meter.charge(1, 0)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|source| meter.error(CodecErrorKind::Io(source.kind()), 0))?;
    }
    meter.charge(1, 0)?;
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|source| {
            meter.error(
                if source.kind() == std::io::ErrorKind::AlreadyExists {
                    CodecErrorKind::ArtifactExists
                } else {
                    CodecErrorKind::Io(source.kind())
                },
                0,
            )
        })?;
    let mut offset = 0usize;
    while offset < bytes.len() {
        let end = offset + options.limits.checkpoint_bytes.min(bytes.len() - offset);
        meter.charge((end - offset) as u64, offset as u64)?;
        file.write_all(&bytes[offset..end])
            .map_err(|source| meter.error(CodecErrorKind::Io(source.kind()), offset as u64))?;
        offset = end;
    }
    meter.charge(1, offset as u64)?;
    file.sync_all()
        .map_err(|source| meter.error(CodecErrorKind::Io(source.kind()), offset as u64))
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    base: u64,
}
impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8], base: u64) -> Self {
        Self {
            bytes,
            pos: 0,
            base,
        }
    }
    fn at(&self) -> u64 {
        self.base + self.pos as u64
    }
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }
    fn take(&mut self, n: usize, meter: &mut Meter<'_>) -> Result<&'a [u8], CodecError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|end| *end <= self.bytes.len())
            .ok_or_else(|| meter.error(CodecErrorKind::Truncated, self.at()))?;
        meter.scan(n, self.at())?;
        let bytes = &self.bytes[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }
    fn u8(&mut self, m: &mut Meter<'_>) -> Result<u8, CodecError> {
        Ok(self.take(1, m)?[0])
    }
    fn u16(&mut self, m: &mut Meter<'_>) -> Result<u16, CodecError> {
        let b = self.take(2, m)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self, m: &mut Meter<'_>) -> Result<u32, CodecError> {
        let b = self.take(4, m)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self, m: &mut Meter<'_>) -> Result<u64, CodecError> {
        let b = self.take(8, m)?;
        Ok(u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn count(
        &mut self,
        max: usize,
        kind: CodecLimitKind,
        minimum: usize,
        m: &mut Meter<'_>,
    ) -> Result<usize, CodecError> {
        let n = usize::try_from(self.u32(m)?)
            .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, self.at()))?;
        m.limit(n as u64, max as u64, kind, self.at())?;
        if n.checked_mul(minimum)
            .filter(|size| *size <= self.remaining())
            .is_none()
        {
            return Err(m.error(CodecErrorKind::Truncated, self.at()));
        }
        Ok(n)
    }
    fn text(&mut self, m: &mut Meter<'_>) -> Result<String, CodecError> {
        let n = self.count(
            m.options.limits.max_one_text_bytes,
            CodecLimitKind::OneTextBytes,
            1,
            m,
        )?;
        m.text(n, self.at())?;
        m.reserve::<u8>(n, self.at())?;
        let at = self.at();
        let bytes = self.take(n, m)?;
        // Validate and copy bounded UTF-8 windows, observing before actual work.
        let batch = m.options.limits.checkpoint_bytes;
        let mut start = 0;
        let mut result = String::with_capacity(n);
        while start < bytes.len() {
            let mut end = start + batch.min(bytes.len() - start);
            for _ in 0..3 {
                if end < bytes.len() && bytes[end] & 0xc0 == 0x80 {
                    end += 1;
                } else {
                    break;
                }
            }
            m.charge((end - start) as u64 + 1, at + start as u64)?;
            let chunk = std::str::from_utf8(&bytes[start..end]).map_err(|error| {
                m.error(
                    CodecErrorKind::InvalidUtf8,
                    at + start as u64 + error.valid_up_to() as u64,
                )
            })?;
            result.push_str(chunk);
            start = end;
        }
        Ok(result)
    }
    fn record(&mut self, m: &mut Meter<'_>) -> Result<Reader<'a>, CodecError> {
        let n = self.u32(m)? as usize;
        let at = self.at();
        let bytes = self.take(n, m)?;
        Ok(Self::new(bytes, at))
    }
    fn finish(&self, m: &Meter<'_>) -> Result<(), CodecError> {
        if self.pos != self.bytes.len() {
            Err(m.error(CodecErrorKind::TrailingBytes, self.at()))
        } else {
            Ok(())
        }
    }
}

fn checked_span(
    source: u32,
    start: u32,
    end: u32,
    sources: &[ArtifactSource],
    m: &mut Meter<'_>,
    at: u64,
) -> Result<Span, CodecError> {
    if start > end {
        return Err(m.error(CodecErrorKind::InvalidSource, at));
    }
    if source == u32::MAX {
        return if start == 0 && end == 0 {
            Ok(Span::new(SourceId::new(u32::MAX), 0, 0))
        } else {
            Err(m.error(CodecErrorKind::InvalidSource, at))
        };
    }
    for entry in sources {
        m.charge(1, at)?;
        if entry.id.raw() == source {
            if end > entry.utf8_bytes {
                return Err(m.error(CodecErrorKind::InvalidSource, at));
            }
            return Ok(Span::new(entry.id, start, end));
        }
    }
    Err(m.error(CodecErrorKind::InvalidSource, at))
}
fn read_span(
    r: &mut Reader<'_>,
    sources: &[ArtifactSource],
    m: &mut Meter<'_>,
) -> Result<Span, CodecError> {
    let at = r.at();
    let source = r.u32(m)?;
    let start = r.u32(m)?;
    let end = r.u32(m)?;
    checked_span(source, start, end, sources, m, at)
}

#[derive(Clone, Copy)]
enum Ref {
    Unit,
    String,
    Bool,
    Int,
    Float,
    OptionInt,
    ResultInt,
    Named(u32),
    Function(u32),
    List(u32),
    BytesView,
}
fn read_ref(r: &mut Reader<'_>, m: &mut Meter<'_>) -> Result<Ref, CodecError> {
    Ok(match r.u8(m)? {
        0 => Ref::Unit,
        1 => Ref::String,
        2 => Ref::Bool,
        3 => Ref::Int,
        8 if m.version >= 12 => Ref::Float,
        9 if m.version >= 13 => Ref::Function(r.u32(m)?),
        10 if m.version >= 17 => Ref::BytesView,
        4 => Ref::OptionInt,
        5 => Ref::ResultInt,
        6 => Ref::Named(r.u32(m)?),
        7 => Ref::List(r.u32(m)?),
        _ => return Err(m.error(CodecErrorKind::InvalidTag, r.at() - 1)),
    })
}
fn element(
    reference: Ref,
    named: usize,
    m: &Meter<'_>,
    at: u64,
) -> Result<RawListElement, CodecError> {
    Ok(match reference {
        Ref::String => RawListElement::String,
        Ref::Bool => RawListElement::Bool,
        Ref::Int => RawListElement::Int,
        Ref::Float => RawListElement::Float,
        Ref::OptionInt if m.version >= 13 => RawListElement::OptionInt,
        Ref::ResultInt if m.version >= 13 => RawListElement::ResultInt,
        Ref::Function(id) if m.version >= 13 && (id as usize) < named => {
            RawListElement::Function(id)
        }
        Ref::Named(id) if (id as usize) < named => RawListElement::Named(id),
        _ => return Err(m.error(CodecErrorKind::InvalidType, at)),
    })
}
fn raw_ref(
    reference: Ref,
    named: usize,
    lists: &[RawList],
    m: &Meter<'_>,
    at: u64,
) -> Result<RawType, CodecError> {
    Ok(match reference {
        Ref::String => RawType::String,
        Ref::Bool => RawType::Bool,
        Ref::Int => RawType::Int,
        Ref::Float => RawType::Float,
        Ref::OptionInt if m.version >= 13 => RawType::OptionInt,
        Ref::ResultInt if m.version >= 13 => RawType::ResultInt,
        Ref::Function(id) if m.version >= 13 && (id as usize) < named => RawType::Function(id),
        Ref::Named(id) if (id as usize) < named => RawType::Named(id),
        Ref::List(id) => RawType::List(
            lists
                .get(id as usize)
                .ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?
                .element,
        ),
        _ => return Err(m.error(CodecErrorKind::InvalidType, at)),
    })
}
fn bound_ref(
    reference: Ref,
    schema: Option<&Schema>,
    lists: &[RawList],
    m: &mut Meter<'_>,
    at: u64,
) -> Result<Type, CodecError> {
    Ok(match reference {
        Ref::Unit => Type::Unit,
        Ref::String => Type::String,
        Ref::Bool => Type::Bool,
        Ref::Int => Type::Int,
        Ref::Float => Type::Float,
        Ref::OptionInt => Type::OptionInt,
        Ref::ResultInt => Type::ResultInt,
        Ref::BytesView => Type::BytesView,
        Ref::Function(id) => {
            let schema = schema.ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?;
            m.charge(schema.declaration_count() as u64, at)?;
            let id = schema
                .type_id(id)
                .ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?;
            schema
                .function_signature(&id)
                .map_err(|_| m.error(CodecErrorKind::InvalidType, at))?;
            Type::Function(id)
        }
        Ref::Named(id) => {
            let schema = schema.ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?;
            m.charge(schema.declaration_count() as u64, at)?;
            Type::Named(
                schema
                    .type_id(id)
                    .ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?,
            )
        }
        Ref::List(id) => {
            let schema = schema.ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?;
            let item = lists
                .get(id as usize)
                .ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?;
            m.charge(schema.list_type_count() as u64, at)?;
            Type::List(
                schema
                    .list_type(item.element)
                    .ok_or_else(|| m.error(CodecErrorKind::InvalidType, at))?,
            )
        }
    })
}

struct Names {
    named: Vec<(SchemaTypeId, u32)>,
    lists: Vec<(ListTypeId, RawListElement)>,
}
impl Names {
    fn new(schema: Option<&Schema>, m: &mut Meter<'_>) -> Result<Self, CodecError> {
        let Some(schema) = schema else {
            return Ok(Self {
                named: Vec::new(),
                lists: Vec::new(),
            });
        };
        let count = schema.declaration_count();
        let lc = schema.list_type_count();
        m.limit(
            count as u64,
            m.options.limits.max_named_types as u64,
            CodecLimitKind::NamedTypes,
            0,
        )?;
        m.limit(
            lc as u64,
            m.options.limits.max_list_types as u64,
            CodecLimitKind::ListTypes,
            0,
        )?;
        m.reserve::<(SchemaTypeId, u32)>(count, 0)?;
        m.reserve::<(ListTypeId, RawListElement)>(lc, 0)?;
        let mut named = Vec::with_capacity(count);
        let mut lists = Vec::with_capacity(lc);
        for index in 0..count {
            m.charge(1, 0)?;
            let (id, decl) = schema.declaration_at(index).unwrap();
            named.push((id, decl.id));
        }
        if m.version < 12 && schema.list_type(RawListElement::Float).is_some() {
            return Err(m.error(CodecErrorKind::InvalidType, 0));
        }
        // The closed vocabulary permits complete enumeration without exposing IDs.
        let version = m.version;
        for candidate in [
            RawListElement::String,
            RawListElement::Bool,
            RawListElement::Int,
        ]
        .into_iter()
        .chain((m.version >= 13).then_some(RawListElement::OptionInt))
        .chain((m.version >= 13).then_some(RawListElement::ResultInt))
        .chain(named.iter().map(|(_, raw)| RawListElement::Named(*raw)))
        .chain((m.version >= 12).then_some(RawListElement::Float))
        .chain(
            named
                .iter()
                .filter_map(|(_, raw)| (version >= 13).then_some(RawListElement::Function(*raw))),
        ) {
            m.charge(lc as u64 + 1, 0)?;
            if let Some(id) = schema.list_type(candidate) {
                lists.push((id, candidate));
            }
        }
        if lists.len() != lc {
            return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
        }
        Ok(Self { named, lists })
    }
    fn named_id(&self, id: &SchemaTypeId, m: &mut Meter<'_>) -> Result<u32, CodecError> {
        for (index, (candidate, _)) in self.named.iter().enumerate() {
            m.charge(1, 0)?;
            if candidate == id {
                return u32::try_from(index)
                    .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, 0));
            }
        }
        Err(m.error(CodecErrorKind::InvalidType, 0))
    }
    fn raw_id(&self, id: u32, m: &mut Meter<'_>) -> Result<u32, CodecError> {
        for (index, (_, candidate)) in self.named.iter().enumerate() {
            m.charge(1, 0)?;
            if *candidate == id {
                return u32::try_from(index)
                    .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, 0));
            }
        }
        Err(m.error(CodecErrorKind::InvalidType, 0))
    }
    fn list_id(&self, id: &ListTypeId, m: &mut Meter<'_>) -> Result<u32, CodecError> {
        for (index, (candidate, _)) in self.lists.iter().enumerate() {
            m.charge(1, 0)?;
            if candidate == id {
                return u32::try_from(index)
                    .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, 0));
            }
        }
        Err(m.error(CodecErrorKind::InvalidType, 0))
    }
    fn element(&self, element: RawListElement, m: &mut Meter<'_>) -> Result<Ref, CodecError> {
        Ok(match element {
            RawListElement::String => Ref::String,
            RawListElement::Bool => Ref::Bool,
            RawListElement::Int => Ref::Int,
            RawListElement::Float => Ref::Float,
            RawListElement::OptionInt if m.version >= 13 => Ref::OptionInt,
            RawListElement::ResultInt if m.version >= 13 => Ref::ResultInt,
            RawListElement::Function(raw) if m.version >= 13 => Ref::Function(self.raw_id(raw, m)?),
            RawListElement::OptionInt | RawListElement::ResultInt | RawListElement::Function(_) => {
                return Err(m.error(CodecErrorKind::InvalidType, 0))
            }
            RawListElement::Named(raw) => Ref::Named(self.raw_id(raw, m)?),
        })
    }
    fn raw_type(&self, raw: RawType, m: &mut Meter<'_>) -> Result<Ref, CodecError> {
        Ok(match raw {
            RawType::String => Ref::String,
            RawType::Bool => Ref::Bool,
            RawType::Int => Ref::Int,
            RawType::Float => Ref::Float,
            RawType::OptionInt if m.version >= 13 => Ref::OptionInt,
            RawType::ResultInt if m.version >= 13 => Ref::ResultInt,
            RawType::Function(raw) if m.version >= 13 => Ref::Function(self.raw_id(raw, m)?),
            RawType::OptionInt | RawType::ResultInt | RawType::Function(_) => {
                return Err(m.error(CodecErrorKind::InvalidType, 0))
            }
            RawType::Named(id) => Ref::Named(self.raw_id(id, m)?),
            RawType::List(element) => {
                let mut found = None;
                for (index, (_, candidate)) in self.lists.iter().enumerate() {
                    m.charge(1, 0)?;
                    if *candidate == element {
                        found = Some(index as u32);
                        break;
                    }
                }
                Ref::List(found.ok_or_else(|| m.error(CodecErrorKind::InvalidType, 0))?)
            }
        })
    }
    fn ty(&self, ty: &Type, m: &mut Meter<'_>) -> Result<Ref, CodecError> {
        Ok(match ty {
            Type::Unit => Ref::Unit,
            Type::String => Ref::String,
            Type::Bool => Ref::Bool,
            Type::Int => Ref::Int,
            Type::Float => Ref::Float,
            Type::OptionInt => Ref::OptionInt,
            Type::ResultInt => Ref::ResultInt,
            Type::Function(id) if m.version >= 13 => Ref::Function(self.named_id(id, m)?),
            Type::Function(_) => return Err(m.error(CodecErrorKind::InvalidType, 0)),
            Type::Named(id) => Ref::Named(self.named_id(id, m)?),
            Type::List(id) => Ref::List(self.list_id(id, m)?),
            Type::BytesView if m.version >= 17 => Ref::BytesView,
            Type::BytesView => return Err(m.error(CodecErrorKind::InvalidType, 0)),
        })
    }
}

struct Output<'a> {
    bytes: Option<&'a mut Vec<u8>>,
    len: u64,
    text: u64,
    track_text: bool,
}
impl<'a> Output<'a> {
    fn counter(track_text: bool) -> Self {
        Self {
            bytes: None,
            len: 0,
            text: 0,
            track_text,
        }
    }
    fn put(&mut self, data: &[u8], m: &mut Meter<'_>) -> Result<(), CodecError> {
        let next = self
            .len
            .checked_add(data.len() as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, self.len))?;
        m.limit(
            next,
            m.options.limits.max_file_bytes,
            CodecLimitKind::FileBytes,
            self.len,
        )?;
        if let Some(bytes) = self.bytes.as_deref_mut() {
            for chunk in data.chunks(m.options.limits.checkpoint_bytes) {
                m.charge(chunk.len() as u64, self.len)?;
                bytes.extend_from_slice(chunk);
                self.len += chunk.len() as u64;
                m.usage.output_bytes = self.len;
            }
        } else {
            m.scan(data.len(), self.len)?;
        }
        self.len = next;
        Ok(())
    }
    fn u8(&mut self, n: u8, m: &mut Meter<'_>) -> Result<(), CodecError> {
        self.put(&[n], m)
    }
    fn u16(&mut self, n: u16, m: &mut Meter<'_>) -> Result<(), CodecError> {
        self.put(&n.to_le_bytes(), m)
    }
    fn u32(&mut self, n: u32, m: &mut Meter<'_>) -> Result<(), CodecError> {
        self.put(&n.to_le_bytes(), m)
    }
    fn len32(&mut self, n: usize, m: &mut Meter<'_>) -> Result<(), CodecError> {
        let n =
            u32::try_from(n).map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, self.len))?;
        self.u32(n, m)
    }
    fn u64(&mut self, n: u64, m: &mut Meter<'_>) -> Result<(), CodecError> {
        self.put(&n.to_le_bytes(), m)
    }
    fn text(&mut self, text: &str, m: &mut Meter<'_>) -> Result<(), CodecError> {
        m.limit(
            text.len() as u64,
            m.options.limits.max_one_text_bytes as u64,
            CodecLimitKind::OneTextBytes,
            self.len,
        )?;
        if self.track_text {
            // Only the canonical section measurement accepts physical Text.
            // Nested record sizing and the output pass have track_text=false.
            // Commit each accepted Text now so every later failure keeps it.
            m.text(text.len(), self.len)?;
            self.text = self
                .text
                .checked_add(text.len() as u64)
                .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, self.len))?;
        }
        self.len32(text.len(), m)?;
        self.put(text.as_bytes(), m)
    }
    fn span(
        &mut self,
        span: Span,
        metadata: &ArtifactMetadata,
        m: &mut Meter<'_>,
    ) -> Result<(), CodecError> {
        checked_span(
            span.source_id().raw(),
            span.start(),
            span.end(),
            &metadata.sources,
            m,
            self.len,
        )?;
        self.u32(span.source_id().raw(), m)?;
        self.u32(span.start(), m)?;
        self.u32(span.end(), m)
    }
    fn reference(&mut self, reference: Ref, m: &mut Meter<'_>) -> Result<(), CodecError> {
        match reference {
            Ref::Unit => self.u8(0, m),
            Ref::String => self.u8(1, m),
            Ref::Bool => self.u8(2, m),
            Ref::Int => self.u8(3, m),
            Ref::Float => {
                if m.version >= 12 {
                    self.u8(8, m)
                } else {
                    Err(m.error(CodecErrorKind::InvalidType, self.len))
                }
            }
            Ref::OptionInt => self.u8(4, m),
            Ref::ResultInt => self.u8(5, m),
            Ref::Function(id) => {
                self.u8(9, m)?;
                self.u32(id, m)
            }
            Ref::Named(id) => {
                self.u8(6, m)?;
                self.u32(id, m)
            }
            Ref::List(id) => {
                self.u8(7, m)?;
                self.u32(id, m)
            }
            Ref::BytesView => {
                if m.version >= 17 {
                    self.u8(10, m)
                } else {
                    Err(m.error(CodecErrorKind::InvalidType, self.len))
                }
            }
        }
    }
}
fn record(
    out: &mut Output<'_>,
    m: &mut Meter<'_>,
    body: impl Fn(&mut Output<'_>, &mut Meter<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let mut counter = Output::counter(false);
    body(&mut counter, m)?;
    let n = u32::try_from(counter.len)
        .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, out.len))?;
    out.u32(n, m)?;
    body(out, m)
}

fn write_instruction(
    out: &mut Output<'_>,
    instruction: &Instruction,
    names: &Names,
    metadata: &ArtifactMetadata,
    m: &mut Meter<'_>,
) -> Result<(), CodecError> {
    let opcode = match instruction {
        Instruction::IntBitAnd { .. } => 83,
        Instruction::IntBitOr { .. } => 84,
        Instruction::IntBitXor { .. } => 85,
        Instruction::IntShiftLeft { .. } => 86,
        Instruction::IntShiftRight { .. } => 87,
        Instruction::CryptoSha256 { .. } => 88,
        Instruction::CryptoHmacSha256 { .. } => 89,
        Instruction::CryptoConstantTimeEq { .. } => 90,
        Instruction::StringSliceChars { .. } => 91,
        Instruction::StringIndexOf { .. } => 92,
        Instruction::CodecBase64UrlEncode { .. } => 93,
        Instruction::CodecBase64UrlDecode { .. } => 94,
        Instruction::CodecHexToBase64Url { .. } => 95,
        Instruction::StringToLowerAscii { .. } => 96,
        Instruction::StringToUpperAscii { .. } => 97,
        Instruction::StringTrimAscii { .. } => 98,
        Instruction::PatternExecNative { .. } => 99,
        Instruction::JsonQueryNative { .. } => 100,
        Instruction::NetInspectNative { .. } => 101,
        Instruction::LoadViewU8 { .. } => 102,
        Instruction::LoadRodataU32 { .. } => 103,
        Instruction::ViewLen { .. } => 104,
        Instruction::ScanRodataAc { .. } => 105,
        Instruction::ListFindKey { .. } => 82,
        Instruction::ListSet { .. } => 78,
        Instruction::ListRemove { .. } => 79,
        Instruction::MakeClosure { .. } => 80,
        Instruction::CallIndirect { .. } => 81,
        Instruction::ConstFloat { .. } => 62,
        Instruction::FloatNeg { .. } => 63,
        Instruction::FloatMultiply { .. } => 64,
        Instruction::FloatDivide { .. } => 65,
        Instruction::FloatAdd { .. } => 66,
        Instruction::FloatSubtract { .. } => 67,
        Instruction::FloatLess { .. } => 68,
        Instruction::FloatLessOrEqual { .. } => 69,
        Instruction::FloatGreater { .. } => 70,
        Instruction::FloatGreaterOrEqual { .. } => 71,
        Instruction::FloatEqual { .. } => 72,
        Instruction::FloatNotEqual { .. } => 73,
        Instruction::FloatFromString { .. } => 74,
        Instruction::FloatToString { .. } => 75,
        Instruction::IntToFloat { .. } => 76,
        Instruction::FloatToInt { .. } => 77,
        Instruction::ConstString { .. } => 1,
        Instruction::ConstBool { .. } => 2,
        Instruction::Print { .. } => 4,
        Instruction::Println { .. } => 5,
        Instruction::Pop { .. } => 6,
        Instruction::Return { .. } => 7,
        Instruction::Assert { .. } => 8,
        Instruction::Call { .. } => 9,
        Instruction::LoadParam { .. } => 10,
        Instruction::ReturnValue { .. } => 11,
        Instruction::StringIsEmpty { .. } => 12,
        Instruction::PathIsAbsolute { .. } => 13,
        Instruction::StoreLocal { .. } => 14,
        Instruction::LoadLocal { .. } => 15,
        Instruction::JumpIfFalse { .. } => 16,
        Instruction::Jump { .. } => 17,
        Instruction::StringConcat { .. } => 18,
        Instruction::StringContains { .. } => 19,
        Instruction::ConstInt { .. } => 20,
        Instruction::IntNeg { .. } => 21,
        Instruction::IntMultiply { .. } => 22,
        Instruction::IntDivide { .. } => 23,
        Instruction::IntAdd { .. } => 24,
        Instruction::IntSubtract { .. } => 25,
        Instruction::IntLess { .. } => 26,
        Instruction::IntLessOrEqual { .. } => 27,
        Instruction::IntGreater { .. } => 28,
        Instruction::IntGreaterOrEqual { .. } => 29,
        Instruction::IntEqual { .. } => 30,
        Instruction::IntNotEqual { .. } => 31,
        Instruction::OptionSomeInt { .. } => 32,
        Instruction::OptionNoneInt { .. } => 33,
        Instruction::OptionUnwrapOrInt { .. } => 34,
        Instruction::OptionIsSomeInt { .. } => 35,
        Instruction::ResultOkInt { .. } => 36,
        Instruction::ResultErrInt { .. } => 37,
        Instruction::ResultUnwrapOrInt { .. } => 38,
        Instruction::ResultIsOkInt { .. } => 39,
        Instruction::ResultErrorOrInt { .. } => 40,
        Instruction::IntCheckedDivide { .. } => 41,
        Instruction::TryOptionInt { .. } => 42,
        Instruction::TryResultInt { .. } => 43,
        Instruction::StringLength { .. } => 44,
        Instruction::StringCharAt { .. } => 45,
        Instruction::StringFromChar { .. } => 46,
        Instruction::StringWithCharAt { .. } => 47,
        Instruction::IntFromString { .. } => 48,
        Instruction::InputLine { .. } => 49,
        Instruction::StringEquals { .. } => 50,
        Instruction::IntToString { .. } => 51,
        Instruction::ConstructStruct { .. } => 52,
        Instruction::ConstructEnum { .. } => 53,
        Instruction::ReadField { .. } => 54,
        Instruction::TestVariant { .. } => 55,
        Instruction::DecomposeVariant { .. } => 56,
        Instruction::ListNew { .. } => 57,
        Instruction::ListLength { .. } => 58,
        Instruction::ListGet { .. } => 59,
        Instruction::ListAppend { .. } => 60,
        Instruction::SystemCall { .. } => 61,
    };
    if instruction.requires_v17() && m.version < 17 {
        return Err(m.error(CodecErrorKind::InvalidInstruction, out.len));
    }
    if instruction.requires_v16() && m.version < 16 {
        return Err(m.error(CodecErrorKind::InvalidInstruction, out.len));
    }
    if instruction.requires_v15() && m.version < 15 {
        return Err(m.error(CodecErrorKind::InvalidInstruction, out.len));
    }
    if instruction.requires_v14() && m.version < 14 {
        return Err(m.error(CodecErrorKind::InvalidInstruction, out.len));
    }
    if instruction.requires_v13() && m.version < 13 {
        return Err(m.error(CodecErrorKind::InvalidInstruction, out.len));
    }
    if instruction.requires_v12() && m.version < 12 {
        return Err(m.error(CodecErrorKind::InvalidInstruction, out.len));
    }
    out.u8(opcode, m)?;
    match instruction {
        Instruction::ConstString { value, .. } => out.text(value, m)?,
        Instruction::ConstBool { value, .. } => out.u8(u8::from(*value), m)?,
        Instruction::ConstInt { value, .. } => out.put(&value.to_le_bytes(), m)?,
        Instruction::ConstFloat { value, .. } => out.put(&value.to_bits().to_le_bytes(), m)?,
        Instruction::Call { target, argc, .. } => {
            out.u32(target.raw(), m)?;
            out.len32(*argc, m)?;
        }
        Instruction::LoadParam { index, .. }
        | Instruction::StoreLocal { index, .. }
        | Instruction::LoadLocal { index, .. } => out.len32(*index, m)?,
        Instruction::LoadRodataU32 { table_id, .. }
        | Instruction::ScanRodataAc { table_id, .. } => out.u32(*table_id, m)?,
        Instruction::Jump { target, .. } | Instruction::JumpIfFalse { target, .. } => {
            out.len32(*target, m)?
        }
        Instruction::ConstructStruct { ty, .. } => out.u32(names.named_id(ty, m)?, m)?,
        Instruction::ConstructEnum { ty, variant, .. }
        | Instruction::TestVariant { ty, variant, .. }
        | Instruction::DecomposeVariant { ty, variant, .. } => {
            out.u32(names.named_id(ty, m)?, m)?;
            out.len32(*variant, m)?;
        }
        Instruction::ReadField { ty, index, .. } => {
            out.u32(names.named_id(ty, m)?, m)?;
            out.len32(*index, m)?;
        }
        Instruction::ListFindKey { ty, field, .. } => {
            out.u32(names.list_id(ty, m)?, m)?;
            out.len32(*field, m)?;
        }
        Instruction::MakeClosure {
            ty,
            target,
            capture_count,
            ..
        } => {
            out.u32(names.named_id(ty, m)?, m)?;
            out.u32(target.raw(), m)?;
            out.len32(*capture_count, m)?;
        }
        Instruction::CallIndirect { ty, argc, .. } => {
            out.u32(names.named_id(ty, m)?, m)?;
            out.len32(*argc, m)?;
        }
        Instruction::ListNew { ty, .. }
        | Instruction::ListLength { ty, .. }
        | Instruction::ListGet { ty, .. }
        | Instruction::ListAppend { ty, .. }
        | Instruction::ListSet { ty, .. }
        | Instruction::ListRemove { ty, .. } => out.u32(names.list_id(ty, m)?, m)?,
        Instruction::SystemCall {
            operation,
            result_type,
            ..
        } => {
            out.u8(
                match operation {
                    SystemOperation::ReadUtf8 => 0,
                    SystemOperation::PreflightNewUtf8 => 1,
                    SystemOperation::StringSplit => 2,
                    SystemOperation::StringUtf8Length => 3,
                    SystemOperation::StringSlice => 4,
                    SystemOperation::NowMillis => 5,
                    SystemOperation::JsonGet => 6,
                    SystemOperation::HttpGet => 7,
                    SystemOperation::DbQuery => 8,
                },
                m,
            )?;
            out.reference(names.ty(result_type, m)?, m)?;
        }
        _ => {}
    }
    out.span(instruction.span(), metadata, m)
}

fn copy_text(text: &str, m: &mut Meter<'_>, at: u64) -> Result<String, CodecError> {
    m.reserve::<u8>(text.len(), at)?;
    let mut owned = String::with_capacity(text.len());
    let mut start = 0;
    while start < text.len() {
        let mut end = start + m.options.limits.checkpoint_bytes.min(text.len() - start);
        while !text.is_char_boundary(end) {
            end += 1;
        }
        m.charge((end - start) as u64, at + start as u64)?;
        owned.push_str(&text[start..end]);
        start = end;
    }
    Ok(owned)
}
fn validate_encoder(
    program: &BytecodeProgram,
    metadata: &ArtifactMetadata,
    names: &Names,
    m: &mut Meter<'_>,
) -> Result<(), CodecError> {
    let limits = m.options.limits;
    m.limit(
        metadata.sources.len() as u64,
        limits.max_sources as u64,
        CodecLimitKind::Sources,
        0,
    )?;
    m.limit(
        program.functions.len() as u64,
        limits.max_functions as u64,
        CodecLimitKind::Functions,
        0,
    )?;
    if program.version != BYTECODE_VERSION {
        return Err(m.error(CodecErrorKind::UnsupportedModel, 0));
    }
    if !matches!(
        program.profile(),
        BytecodeProfile::Typed | BytecodeProfile::Application
    ) {
        return Err(m.error(CodecErrorKind::UnsupportedProfile, 0));
    }
    if !program.rodata_tables().is_empty() && m.version < 17 {
        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
    }
    if program.rodata_tables().len() > MAX_RODATA_TABLES {
        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
    }
    for table in program.rodata_tables() {
        m.charge(1 + (table.data.len() as u64) / 64, 0)?;
        table
            .validate()
            .map_err(|_| m.error(CodecErrorKind::InvalidMetadata, 0))?;
    }
    if metadata.types.len() != names.named.len() {
        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
    }
    let mut declared = 0u64;
    let mut previous = None;
    for source in &metadata.sources {
        m.charge(1, 0)?;
        if source.id.raw() == u32::MAX {
            return Err(m.error(CodecErrorKind::InvalidSource, 0));
        }
        if previous.is_some_and(|id| id >= source.id.raw()) {
            return Err(m.error(CodecErrorKind::InvalidSource, 0));
        }
        previous = Some(source.id.raw());
        m.limit(
            source.path.len() as u64,
            limits.max_source_path_bytes as u64,
            CodecLimitKind::SourcePathBytes,
            0,
        )?;
        declared = declared
            .checked_add(source.utf8_bytes as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
        m.limit(
            declared,
            limits.max_declared_source_bytes,
            CodecLimitKind::DeclaredSourceBytes,
            0,
        )?;
    }
    let mut members = 0u64;
    let mut instructions = 0u64;
    let mut parameters = 0u64;
    let mut locals = 0u64;
    for function in &program.functions {
        m.charge(1, 0)?;
        parameters = parameters
            .checked_add(function.arity as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
        locals = locals
            .checked_add(function.local_count as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
        m.limit(
            parameters,
            limits.max_parameters as u64,
            CodecLimitKind::Parameters,
            0,
        )?;
        m.limit(locals, limits.max_locals as u64, CodecLimitKind::Locals, 0)?;
        instructions = instructions
            .checked_add(function.instructions.len() as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
        m.limit(
            instructions,
            limits.max_instructions as u64,
            CodecLimitKind::Instructions,
            0,
        )?;
    }
    if let Some(schema) = program.schema() {
        m.reserve::<RawDecl>(names.named.len(), 0)?;
        let mut raw = Vec::with_capacity(names.named.len());
        for (index, (id, _)) in names.named.iter().enumerate() {
            m.charge(1, 0)?;
            let declaration = schema
                .declaration(id)
                .map_err(|e| m.error(CodecErrorKind::Schema(e), 0))?;
            let spans = &metadata.types[index];
            let name = copy_text(&declaration.name, m, 0)?;
            let kind = match &declaration.kind {
                RawDeclKind::Function {
                    parameters,
                    return_type,
                } => {
                    if m.version < 13 || !spans.members.is_empty() {
                        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
                    }
                    add_members(
                        &mut members,
                        parameters.len() + usize::from(return_type.is_some()),
                        m,
                        0,
                    )?;
                    m.reserve::<RawType>(parameters.len(), 0)?;
                    m.charge(parameters.len() as u64 + 1, 0)?;
                    RawDeclKind::Function {
                        parameters: parameters.clone(),
                        return_type: *return_type,
                    }
                }
                RawDeclKind::Struct(fields) => {
                    if spans.members.len() != fields.len() {
                        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
                    }
                    members = members
                        .checked_add(fields.len() as u64)
                        .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
                    m.limit(
                        members,
                        limits.max_members as u64,
                        CodecLimitKind::Members,
                        0,
                    )?;
                    m.reserve::<RawField>(fields.len(), 0)?;
                    let mut owned = Vec::with_capacity(fields.len());
                    for (field, span) in fields.iter().zip(&spans.members) {
                        m.charge(1, 0)?;
                        if !span.payloads.is_empty() {
                            return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
                        }
                        owned.push(RawField {
                            name: copy_text(&field.name, m, 0)?,
                            ty: field.ty,
                        });
                    }
                    RawDeclKind::Struct(owned)
                }
                RawDeclKind::Enum(variants) => {
                    if spans.members.len() != variants.len() {
                        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
                    }
                    members = members
                        .checked_add(variants.len() as u64)
                        .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
                    m.limit(
                        members,
                        limits.max_members as u64,
                        CodecLimitKind::Members,
                        0,
                    )?;
                    m.reserve::<RawVariant>(variants.len(), 0)?;
                    let mut owned = Vec::with_capacity(variants.len());
                    for (variant, span) in variants.iter().zip(&spans.members) {
                        m.charge(1, 0)?;
                        if span.payloads.len() != variant.payloads.len() {
                            return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
                        }
                        members = members
                            .checked_add(variant.payloads.len() as u64)
                            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
                        m.limit(
                            members,
                            limits.max_members as u64,
                            CodecLimitKind::Members,
                            0,
                        )?;
                        m.reserve::<RawType>(variant.payloads.len(), 0)?;
                        let mut payloads = Vec::with_capacity(variant.payloads.len());
                        for payload in &variant.payloads {
                            m.charge(1, 0)?;
                            payloads.push(*payload);
                        }
                        owned.push(RawVariant {
                            name: copy_text(&variant.name, m, 0)?,
                            payloads,
                        });
                    }
                    RawDeclKind::Enum(owned)
                }
            };
            m.limit(
                members,
                limits.max_members as u64,
                CodecLimitKind::Members,
                0,
            )?;
            raw.push(RawDecl {
                id: declaration.id,
                name,
                kind,
            });
        }
        m.reserve::<RawList>(names.lists.len(), 0)?;
        let mut lists = Vec::with_capacity(names.lists.len());
        for (_, element) in &names.lists {
            m.charge(1, 0)?;
            lists.push(RawList { element: *element });
        }
        m.charge(1, 0)?;
        Schema::validate_with_lists(&raw, &lists, m.options.schema, m.options.lists)
            .map_err(|e| m.error(CodecErrorKind::Schema(e), 0))?;
        m.charge(1, 0)?;
    }
    Ok(())
}

fn section_body(
    section: usize,
    out: &mut Output<'_>,
    program: &BytecodeProgram,
    metadata: &ArtifactMetadata,
    names: &Names,
    code_lengths: &[u64],
    m: &mut Meter<'_>,
) -> Result<(), CodecError> {
    match section {
        0 => {
            for source in &metadata.sources {
                record(out, m, |out, m| {
                    out.u32(source.id.raw(), m)?;
                    out.text(&source.path, m)?;
                    out.u32(source.utf8_bytes, m)
                })?;
            }
        }
        1 => {
            out.u8(u8::from(program.schema().is_some()), m)?;
            out.put(&[0; 3], m)?;
            out.len32(names.named.len(), m)?;
            out.len32(names.lists.len(), m)?;
            for (index, (id, _)) in names.named.iter().enumerate() {
                let declaration = program
                    .schema()
                    .unwrap()
                    .declaration(id)
                    .map_err(|e| m.error(CodecErrorKind::Schema(e), out.len))?;
                let spans = &metadata.types[index];
                record(out, m, |out, m| {
                    out.text(&declaration.name, m)?;
                    out.span(spans.declaration, metadata, m)?;
                    match &declaration.kind {
                        RawDeclKind::Function {
                            parameters,
                            return_type,
                        } => {
                            if m.version < 13 {
                                return Err(m.error(CodecErrorKind::InvalidType, out.len));
                            }
                            out.u8(3, m)?;
                            out.len32(parameters.len(), m)?;
                            for parameter in parameters {
                                out.reference(names.raw_type(*parameter, m)?, m)?;
                            }
                            let result = match return_type {
                                Some(raw) => names.raw_type(*raw, m)?,
                                None => Ref::Unit,
                            };
                            out.reference(result, m)?;
                        }
                        RawDeclKind::Struct(fields) => {
                            out.u8(1, m)?;
                            out.len32(fields.len(), m)?;
                            for (field, span) in fields.iter().zip(&spans.members) {
                                out.text(&field.name, m)?;
                                out.reference(names.raw_type(field.ty, m)?, m)?;
                                out.span(span.span, metadata, m)?;
                            }
                        }
                        RawDeclKind::Enum(variants) => {
                            out.u8(2, m)?;
                            out.len32(variants.len(), m)?;
                            for (variant, span) in variants.iter().zip(&spans.members) {
                                out.text(&variant.name, m)?;
                                out.span(span.span, metadata, m)?;
                                out.len32(variant.payloads.len(), m)?;
                                for (ty, payload_span) in
                                    variant.payloads.iter().zip(&span.payloads)
                                {
                                    out.reference(names.raw_type(*ty, m)?, m)?;
                                    out.span(*payload_span, metadata, m)?;
                                }
                            }
                        }
                    }
                    Ok(())
                })?;
            }
            for (_, element) in &names.lists {
                record(out, m, |out, m| {
                    out.reference(names.element(*element, m)?, m)
                })?;
            }
        }
        2 => {
            out.u8(
                match program.profile() {
                    BytecodeProfile::Typed => 1,
                    BytecodeProfile::Application => 2,
                    _ => return Err(m.error(CodecErrorKind::UnsupportedProfile, out.len)),
                },
                m,
            )?;
            out.put(&[0; 3], m)?;
            let signatures = program
                .signatures()
                .ok_or_else(|| m.error(CodecErrorKind::InvalidMetadata, out.len))?;
            if signatures.len() != program.functions.len() {
                return Err(m.error(CodecErrorKind::InvalidMetadata, out.len));
            }
            let mut offset = 0u64;
            for (index, (function, signature)) in
                program.functions.iter().zip(signatures).enumerate()
            {
                record(out, m, |out, m| {
                    out.text(&function.name, m)?;
                    out.span(function.span, metadata, m)?;
                    out.len32(signature.parameter_types.len(), m)?;
                    for ty in &signature.parameter_types {
                        out.reference(names.ty(ty, m)?, m)?;
                    }
                    out.reference(names.ty(&signature.return_type, m)?, m)?;
                    out.len32(signature.local_types.len(), m)?;
                    for ty in &signature.local_types {
                        out.reference(names.ty(ty, m)?, m)?;
                    }
                    out.len32(function.instructions.len(), m)?;
                    out.u64(offset, m)?;
                    out.u64(code_lengths[index], m)
                })?;
                offset = offset
                    .checked_add(code_lengths[index])
                    .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, out.len))?;
            }
        }
        3 => {
            for function in &program.functions {
                for instruction in &function.instructions {
                    write_instruction(out, instruction, names, metadata, m)?;
                }
            }
        }
        4 => {
            for table in program.rodata_tables() {
                record(out, m, |out, m| {
                    out.u8(table.kind as u8, m)?;
                    out.len32(table.data.len(), m)?;
                    out.put(&table.data, m)
                })?;
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// Deterministic two-pass encoding, with all lengths and allocations checked.
pub fn encode_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered(program, metadata, options).map(|(bytes, _)| bytes)
}
fn encode_metered(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<(Vec<u8>, CodecUsage), CodecError> {
    encode_metered_version(program, metadata, options, NEW_ARTIFACT_FORMAT_VERSION)
}
pub fn encode_latest_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered_version(program, metadata, options, LATEST_ARTIFACT_FORMAT_VERSION)
        .map(|(bytes, _)| bytes)
}
pub fn encode_v12_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered_version(program, metadata, options, FLOAT_ARTIFACT_FORMAT_VERSION)
        .map(|(bytes, _)| bytes)
}
pub fn encode_v13_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered_version(program, metadata, options, V13_ARTIFACT_FORMAT_VERSION)
        .map(|(bytes, _)| bytes)
}
pub fn encode_v14_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered_version(program, metadata, options, V14_ARTIFACT_FORMAT_VERSION)
        .map(|(bytes, _)| bytes)
}
pub fn encode_v15_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered_version(program, metadata, options, V15_ARTIFACT_FORMAT_VERSION)
        .map(|(bytes, _)| bytes)
}
pub fn encode_v16_artifact(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
) -> Result<Vec<u8>, CodecError> {
    encode_metered_version(program, metadata, options, V16_ARTIFACT_FORMAT_VERSION)
        .map(|(bytes, _)| bytes)
}
fn encode_metered_version(
    program: &VerifiedProgram,
    metadata: &ArtifactMetadata,
    options: &CodecOptions<'_>,
    version: u16,
) -> Result<(Vec<u8>, CodecUsage), CodecError> {
    let mut m = Meter::new(options, 0)?;
    m.version = version;
    let program = program.program();
    let names = Names::new(program.schema(), &mut m)?;
    validate_encoder(program, metadata, &names, &mut m)?;
    m.reserve::<u64>(program.functions.len(), 0)?;
    let mut code_lengths = Vec::with_capacity(program.functions.len());
    let mut instruction_count = 0usize;
    for function in &program.functions {
        let mut counter = Output::counter(false);
        for instruction in &function.instructions {
            write_instruction(&mut counter, instruction, &names, metadata, &mut m)?;
        }
        code_lengths.push(counter.len);
        instruction_count = instruction_count
            .checked_add(function.instructions.len())
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
    }
    let section_count: usize = if version >= 17 { 5 } else { 4 };
    let header_len: u64 = if version >= 17 { HEADER_V17 } else { HEADER };
    let mut lengths = [0u64; 5];
    let mut total = header_len;
    let mut text = 0u64;
    for (section, length) in lengths.iter_mut().take(section_count).enumerate() {
        let mut counter = Output::counter(true);
        section_body(
            section,
            &mut counter,
            program,
            metadata,
            &names,
            &code_lengths,
            &mut m,
        )?;
        *length = counter.len;
        total = total
            .checked_add(*length)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
        text = text
            .checked_add(counter.text)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
    }
    m.limit(
        total,
        options.limits.max_file_bytes,
        CodecLimitKind::FileBytes,
        0,
    )?;
    m.limit(
        text,
        options.limits.max_text_bytes,
        CodecLimitKind::TextBytes,
        0,
    )?;
    if m.usage.text_bytes != text {
        return Err(m.error(CodecErrorKind::InvalidMetadata, 0));
    }
    let total =
        usize::try_from(total).map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, 0))?;
    m.reserve::<u8>(total, 0)?;
    let mut bytes = Vec::with_capacity(total);
    let mut out = Output {
        bytes: Some(&mut bytes),
        len: 0,
        text: 0,
        track_text: false,
    };
    out.put(crate::ARTIFACT_MAGIC, &mut m)?;
    out.u16(version, &mut m)?;
    out.u16(BYTECODE_VERSION, &mut m)?;
    out.u16(0, &mut m)?;
    out.u32(header_len as u32, &mut m)?;
    out.u64(total as u64, &mut m)?;
    out.u32(program.entry.raw(), &mut m)?;
    out.u32(section_count as u32, &mut m)?;
    let counts = [
        metadata.sources.len(),
        names
            .named
            .len()
            .checked_add(names.lists.len())
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, 0))?,
        program.functions.len(),
        instruction_count,
        program.rodata_tables().len(),
    ];
    let mut offset = header_len;
    for section in 0..section_count {
        out.u16((section + 1) as u16, &mut m)?;
        out.u16(0, &mut m)?;
        out.len32(counts[section], &mut m)?;
        out.u64(offset, &mut m)?;
        out.u64(lengths[section], &mut m)?;
        offset += lengths[section];
    }
    for section in 0..section_count {
        section_body(
            section,
            &mut out,
            program,
            metadata,
            &names,
            &code_lengths,
            &mut m,
        )?;
    }
    if out.len != total as u64 {
        return Err(m.error(CodecErrorKind::InvalidLength, out.len));
    }
    Ok((bytes, m.usage))
}

#[derive(Clone, Copy, Default)]
struct Directory {
    count: usize,
    offset: usize,
    length: usize,
}
fn read_sources(
    bytes: &[u8],
    directory: Directory,
    m: &mut Meter<'_>,
) -> Result<Vec<ArtifactSource>, CodecError> {
    let mut r = Reader::new(bytes, directory.offset as u64);
    if directory
        .count
        .checked_mul(16)
        .filter(|n| *n <= bytes.len())
        .is_none()
    {
        return Err(m.error(CodecErrorKind::Truncated, r.at()));
    }
    m.reserve::<ArtifactSource>(directory.count, r.at())?;
    let mut sources = Vec::with_capacity(directory.count);
    let mut previous = None;
    let mut declared = 0u64;
    for _ in 0..directory.count {
        let mut item = r.record(m)?;
        let id = item.u32(m)?;
        if id == u32::MAX || previous.is_some_and(|previous| previous >= id) {
            return Err(m.error(CodecErrorKind::InvalidSource, item.at()));
        }
        previous = Some(id);
        // Apply the path-specific limit before allocating the text.
        let saved = item.pos;
        let n = item.u32(m)? as u64;
        m.limit(
            n,
            m.options.limits.max_source_path_bytes as u64,
            CodecLimitKind::SourcePathBytes,
            item.at(),
        )?;
        item.pos = saved;
        let path = item.text(m)?;
        let utf8_bytes = item.u32(m)?;
        item.finish(m)?;
        declared = declared
            .checked_add(utf8_bytes as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, item.at()))?;
        m.limit(
            declared,
            m.options.limits.max_declared_source_bytes,
            CodecLimitKind::DeclaredSourceBytes,
            item.at(),
        )?;
        sources.push(ArtifactSource {
            id: SourceId::new(id),
            path,
            utf8_bytes,
        });
    }
    r.finish(m)?;
    Ok(sources)
}
fn add_members(total: &mut u64, count: usize, m: &Meter<'_>, at: u64) -> Result<(), CodecError> {
    *total = total
        .checked_add(count as u64)
        .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, at))?;
    m.limit(
        *total,
        m.options.limits.max_members as u64,
        CodecLimitKind::Members,
        at,
    )
}
type DecodedTypes = (Option<Schema>, Vec<RawList>, Vec<ArtifactTypeSpans>);
fn read_types(
    bytes: &[u8],
    directory: Directory,
    sources: &[ArtifactSource],
    m: &mut Meter<'_>,
) -> Result<DecodedTypes, CodecError> {
    let mut r = Reader::new(bytes, directory.offset as u64);
    let present = r.u8(m)?;
    if present > 1 {
        return Err(m.error(CodecErrorKind::InvalidBool, r.at() - 1));
    }
    if r.take(3, m)? != [0; 3] {
        return Err(m.error(CodecErrorKind::InvalidFlags, r.at() - 3));
    }
    let named = r.count(
        m.options.limits.max_named_types,
        CodecLimitKind::NamedTypes,
        4,
        m,
    )?;
    let list_count = r.count(
        m.options.limits.max_list_types,
        CodecLimitKind::ListTypes,
        5,
        m,
    )?;
    if named.checked_add(list_count) != Some(directory.count)
        || present == 0 && (named != 0 || list_count != 0)
    {
        return Err(m.error(CodecErrorKind::InvalidMetadata, r.at()));
    }
    m.reserve::<Reader<'_>>(named, r.at())?;
    let mut declarations = Vec::with_capacity(named);
    for _ in 0..named {
        declarations.push(r.record(m)?);
    }
    m.reserve::<RawList>(list_count, r.at())?;
    let mut lists = Vec::with_capacity(list_count);
    let mut previous = None;
    for _ in 0..list_count {
        let mut item = r.record(m)?;
        let reference = read_ref(&mut item, m)?;
        item.finish(m)?;
        let element = element(reference, named, m, item.at())?;
        let key = match reference {
            Ref::String => (1, 0),
            Ref::Bool => (2, 0),
            Ref::Int => (3, 0),
            Ref::Float => (8, 0),
            Ref::OptionInt => (4, 0),
            Ref::ResultInt => (5, 0),
            Ref::Function(id) => (9, id),
            Ref::Named(id) => (6, id),
            _ => unreachable!(),
        };
        if previous.is_some_and(|previous| previous >= key) {
            return Err(m.error(CodecErrorKind::InvalidType, item.at()));
        }
        previous = Some(key);
        lists.push(RawList { element });
    }
    r.finish(m)?;
    m.reserve::<RawDecl>(named, r.at())?;
    m.reserve::<ArtifactTypeSpans>(named, r.at())?;
    let mut raw = Vec::with_capacity(named);
    let mut spans = Vec::with_capacity(named);
    let mut total = 0u64;
    for (index, mut item) in declarations.into_iter().enumerate() {
        let name = item.text(m)?;
        let declaration = read_span(&mut item, sources, m)?;
        let kind = item.u8(m)?;
        let count = item.count(
            m.options.limits.max_members,
            CodecLimitKind::Members,
            if kind == 1 {
                17
            } else if kind == 3 && m.version >= 13 {
                1
            } else {
                20
            },
            m,
        )?;
        add_members(&mut total, count, m, item.at())?;
        m.reserve::<ArtifactMemberSpans>(count, item.at())?;
        let mut members = Vec::with_capacity(count);
        let kind = match kind {
            3 if m.version >= 13 => {
                m.reserve::<RawType>(count, item.at())?;
                let mut parameters = Vec::with_capacity(count);
                for _ in 0..count {
                    let reference = read_ref(&mut item, m)?;
                    parameters.push(raw_ref(reference, named, &lists, m, item.at())?);
                }
                let reference = read_ref(&mut item, m)?;
                let return_type = match reference {
                    Ref::Unit => None,
                    other => Some(raw_ref(other, named, &lists, m, item.at())?),
                };
                add_members(&mut total, usize::from(return_type.is_some()), m, item.at())?;
                RawDeclKind::Function {
                    parameters,
                    return_type,
                }
            }
            1 => {
                if count > m.options.schema.max_fields_per_struct {
                    return Err(m.error(
                        CodecErrorKind::Schema(SchemaError::LimitExceeded {
                            kind: SchemaLimitKind::FieldsPerStruct,
                        }),
                        item.at(),
                    ));
                }
                m.reserve::<RawField>(count, item.at())?;
                let mut fields = Vec::with_capacity(count);
                for _ in 0..count {
                    let name = item.text(m)?;
                    let reference = read_ref(&mut item, m)?;
                    let ty = raw_ref(reference, named, &lists, m, item.at())?;
                    let span = read_span(&mut item, sources, m)?;
                    fields.push(RawField { name, ty });
                    members.push(ArtifactMemberSpans {
                        span,
                        payloads: Vec::new(),
                    });
                }
                RawDeclKind::Struct(fields)
            }
            2 => {
                if count > m.options.schema.max_variants_per_enum {
                    return Err(m.error(
                        CodecErrorKind::Schema(SchemaError::LimitExceeded {
                            kind: SchemaLimitKind::VariantsPerEnum,
                        }),
                        item.at(),
                    ));
                }
                m.reserve::<RawVariant>(count, item.at())?;
                let mut variants = Vec::with_capacity(count);
                for _ in 0..count {
                    let name = item.text(m)?;
                    let span = read_span(&mut item, sources, m)?;
                    let count =
                        item.count(m.options.limits.max_members, CodecLimitKind::Members, 13, m)?;
                    add_members(&mut total, count, m, item.at())?;
                    if count > m.options.schema.max_payloads_per_variant {
                        return Err(m.error(
                            CodecErrorKind::Schema(SchemaError::LimitExceeded {
                                kind: SchemaLimitKind::PayloadsPerVariant,
                            }),
                            item.at(),
                        ));
                    }
                    m.reserve::<RawType>(count, item.at())?;
                    m.reserve::<Span>(count, item.at())?;
                    let mut payloads = Vec::with_capacity(count);
                    let mut payload_spans = Vec::with_capacity(count);
                    for _ in 0..count {
                        let reference = read_ref(&mut item, m)?;
                        payloads.push(raw_ref(reference, named, &lists, m, item.at())?);
                        payload_spans.push(read_span(&mut item, sources, m)?);
                    }
                    variants.push(RawVariant { name, payloads });
                    members.push(ArtifactMemberSpans {
                        span,
                        payloads: payload_spans,
                    });
                }
                RawDeclKind::Enum(variants)
            }
            _ => return Err(m.error(CodecErrorKind::InvalidTag, item.at())),
        };
        item.finish(m)?;
        raw.push(RawDecl {
            id: index as u32,
            name,
            kind,
        });
        spans.push(ArtifactTypeSpans {
            declaration,
            members,
        });
    }
    let schema = if present == 1 {
        m.charge(1, r.at())?;
        let schema = Schema::validate_with_lists(&raw, &lists, m.options.schema, m.options.lists)
            .map_err(|e| m.error(CodecErrorKind::Schema(e), r.at()))?;
        m.charge(1, r.at())?;
        if schema.list_type_count() != list_count {
            return Err(m.error(CodecErrorKind::InvalidMetadata, r.at()));
        }
        Some(schema)
    } else {
        None
    };
    Ok((schema, lists, spans))
}

fn read_instruction(
    r: &mut Reader<'_>,
    schema: Option<&Schema>,
    lists: &[RawList],
    sources: &[ArtifactSource],
    m: &mut Meter<'_>,
) -> Result<Instruction, CodecError> {
    let opcode = r.u8(m)?;
    // Decode operands before constructing the instruction's checked provenance.
    let mut string = None;
    let mut boolean = false;
    let mut integer = 0i64;
    let mut float = None;
    let mut a = 0u32;
    let mut b = 0u32;
    let mut c = 0u32;
    let mut named = None;
    let mut list = None;
    let mut service = None;
    match opcode {
        1 => string = Some(r.text(m)?),
        2 => {
            boolean = match r.u8(m)? {
                0 => false,
                1 => true,
                _ => return Err(m.error(CodecErrorKind::InvalidBool, r.at() - 1)),
            };
        }
        20 => integer = i64::from_le_bytes(r.take(8, m)?.try_into().unwrap()),
        62 if m.version >= 12 => {
            let bits = u64::from_le_bytes(r.take(8, m)?.try_into().unwrap());
            float = Some(
                lyi_bytecode::FiniteFloat::from_bits(bits)
                    .map_err(|_| m.error(CodecErrorKind::InvalidInstruction, r.at() - 8))?,
            );
        }
        63..=77 if m.version >= 12 => {}
        83..=90 if m.version >= 14 => {}
        91..=95 if m.version >= 15 => {}
        96..=101 if m.version >= 16 => {}
        102 | 104 if m.version >= 17 => {}
        103 | 105 if m.version >= 17 => {
            a = r.u32(m)?;
        }
        82 if m.version >= 13 => {
            a = r.u32(m)?;
            b = r.u32(m)?;
            list = Some(match bound_ref(Ref::List(a), schema, lists, m, r.at())? {
                Type::List(id) => id,
                _ => unreachable!(),
            });
        }
        78..=79 if m.version >= 13 => {
            a = r.u32(m)?;
            list = Some(match bound_ref(Ref::List(a), schema, lists, m, r.at())? {
                Type::List(id) => id,
                _ => unreachable!(),
            });
        }
        80..=81 if m.version >= 13 => {
            a = r.u32(m)?;
            named = Some(
                match bound_ref(Ref::Function(a), schema, lists, m, r.at())? {
                    Type::Function(id) => id,
                    _ => unreachable!(),
                },
            );
            b = r.u32(m)?;
            if opcode == 80 {
                c = r.u32(m)?;
            }
        }
        9 => {
            a = r.u32(m)?;
            b = r.u32(m)?;
        }
        10 | 14 | 15 | 16 | 17 => a = r.u32(m)?,
        52..=56 => {
            a = r.u32(m)?;
            named = Some(match bound_ref(Ref::Named(a), schema, lists, m, r.at())? {
                Type::Named(id) => id,
                _ => unreachable!(),
            });
            if opcode != 52 {
                b = r.u32(m)?;
            }
        }
        57..=60 => {
            a = r.u32(m)?;
            list = Some(match bound_ref(Ref::List(a), schema, lists, m, r.at())? {
                Type::List(id) => id,
                _ => unreachable!(),
            });
        }
        61 => {
            let operation = match r.u8(m)? {
                0 => SystemOperation::ReadUtf8,
                1 => SystemOperation::PreflightNewUtf8,
                2 => SystemOperation::StringSplit,
                3 => SystemOperation::StringUtf8Length,
                4 => SystemOperation::StringSlice,
                5 if m.version >= 12 => SystemOperation::NowMillis,
                6 if m.version >= 12 => SystemOperation::JsonGet,
                7 if m.version >= 12 => SystemOperation::HttpGet,
                8 if m.version >= 12 => SystemOperation::DbQuery,
                _ => return Err(m.error(CodecErrorKind::InvalidInstruction, r.at() - 1)),
            };
            let reference = read_ref(r, m)?;
            let result_type = bound_ref(reference, schema, lists, m, r.at())?;
            service = Some((operation, result_type));
        }
        4..=8 | 11..=13 | 18..=19 | 21..=51 => {}
        _ => return Err(m.error(CodecErrorKind::InvalidInstruction, r.at() - 1)),
    }
    let span = read_span(r, sources, m)?;
    Ok(match opcode {
        83 => Instruction::IntBitAnd { span },
        84 => Instruction::IntBitOr { span },
        85 => Instruction::IntBitXor { span },
        86 => Instruction::IntShiftLeft { span },
        87 => Instruction::IntShiftRight { span },
        88 => Instruction::CryptoSha256 { span },
        89 => Instruction::CryptoHmacSha256 { span },
        90 => Instruction::CryptoConstantTimeEq { span },
        91 => Instruction::StringSliceChars { span },
        92 => Instruction::StringIndexOf { span },
        93 => Instruction::CodecBase64UrlEncode { span },
        94 => Instruction::CodecBase64UrlDecode { span },
        95 => Instruction::CodecHexToBase64Url { span },
        96 => Instruction::StringToLowerAscii { span },
        97 => Instruction::StringToUpperAscii { span },
        98 => Instruction::StringTrimAscii { span },
        99 => Instruction::PatternExecNative { span },
        100 => Instruction::JsonQueryNative { span },
        101 => Instruction::NetInspectNative { span },
        102 => Instruction::LoadViewU8 { span },
        103 => Instruction::LoadRodataU32 { table_id: a, span },
        104 => Instruction::ViewLen { span },
        105 => Instruction::ScanRodataAc { table_id: a, span },
        82 => Instruction::ListFindKey {
            ty: list.unwrap(),
            field: b as usize,
            span,
        },
        78 => Instruction::ListSet {
            ty: list.unwrap(),
            span,
        },
        79 => Instruction::ListRemove {
            ty: list.unwrap(),
            span,
        },
        80 => Instruction::MakeClosure {
            ty: named.unwrap(),
            target: FunctionId::new(b),
            capture_count: c as usize,
            span,
        },
        81 => Instruction::CallIndirect {
            ty: named.unwrap(),
            argc: b as usize,
            span,
        },
        62 => Instruction::ConstFloat {
            value: float.unwrap(),
            span,
        },
        63 => Instruction::FloatNeg { span },
        64 => Instruction::FloatMultiply { span },
        65 => Instruction::FloatDivide { span },
        66 => Instruction::FloatAdd { span },
        67 => Instruction::FloatSubtract { span },
        68 => Instruction::FloatLess { span },
        69 => Instruction::FloatLessOrEqual { span },
        70 => Instruction::FloatGreater { span },
        71 => Instruction::FloatGreaterOrEqual { span },
        72 => Instruction::FloatEqual { span },
        73 => Instruction::FloatNotEqual { span },
        74 => Instruction::FloatFromString { span },
        75 => Instruction::FloatToString { span },
        76 => Instruction::IntToFloat { span },
        77 => Instruction::FloatToInt { span },
        1 => Instruction::ConstString {
            value: string.unwrap(),
            span,
        },
        2 => Instruction::ConstBool {
            value: boolean,
            span,
        },
        4 => Instruction::Print { span },
        5 => Instruction::Println { span },
        6 => Instruction::Pop { span },
        7 => Instruction::Return { span },
        8 => Instruction::Assert { span },
        9 => Instruction::Call {
            target: FunctionId::new(a),
            argc: b as usize,
            span,
        },
        10 => Instruction::LoadParam {
            index: a as usize,
            span,
        },
        11 => Instruction::ReturnValue { span },
        12 => Instruction::StringIsEmpty { span },
        13 => Instruction::PathIsAbsolute { span },
        14 => Instruction::StoreLocal {
            index: a as usize,
            span,
        },
        15 => Instruction::LoadLocal {
            index: a as usize,
            span,
        },
        16 => Instruction::JumpIfFalse {
            target: a as usize,
            span,
        },
        17 => Instruction::Jump {
            target: a as usize,
            span,
        },
        18 => Instruction::StringConcat { span },
        19 => Instruction::StringContains { span },
        20 => Instruction::ConstInt {
            value: integer,
            span,
        },
        21 => Instruction::IntNeg { span },
        22 => Instruction::IntMultiply { span },
        23 => Instruction::IntDivide { span },
        24 => Instruction::IntAdd { span },
        25 => Instruction::IntSubtract { span },
        26 => Instruction::IntLess { span },
        27 => Instruction::IntLessOrEqual { span },
        28 => Instruction::IntGreater { span },
        29 => Instruction::IntGreaterOrEqual { span },
        30 => Instruction::IntEqual { span },
        31 => Instruction::IntNotEqual { span },
        32 => Instruction::OptionSomeInt { span },
        33 => Instruction::OptionNoneInt { span },
        34 => Instruction::OptionUnwrapOrInt { span },
        35 => Instruction::OptionIsSomeInt { span },
        36 => Instruction::ResultOkInt { span },
        37 => Instruction::ResultErrInt { span },
        38 => Instruction::ResultUnwrapOrInt { span },
        39 => Instruction::ResultIsOkInt { span },
        40 => Instruction::ResultErrorOrInt { span },
        41 => Instruction::IntCheckedDivide { span },
        42 => Instruction::TryOptionInt { span },
        43 => Instruction::TryResultInt { span },
        44 => Instruction::StringLength { span },
        45 => Instruction::StringCharAt { span },
        46 => Instruction::StringFromChar { span },
        47 => Instruction::StringWithCharAt { span },
        48 => Instruction::IntFromString { span },
        49 => Instruction::InputLine { span },
        50 => Instruction::StringEquals { span },
        51 => Instruction::IntToString { span },
        52 => Instruction::ConstructStruct {
            ty: named.unwrap(),
            span,
        },
        53 => Instruction::ConstructEnum {
            ty: named.unwrap(),
            variant: b as usize,
            span,
        },
        54 => Instruction::ReadField {
            ty: named.unwrap(),
            index: b as usize,
            span,
        },
        55 => Instruction::TestVariant {
            ty: named.unwrap(),
            variant: b as usize,
            span,
        },
        56 => Instruction::DecomposeVariant {
            ty: named.unwrap(),
            variant: b as usize,
            span,
        },
        57 => Instruction::ListNew {
            ty: list.unwrap(),
            span,
        },
        58 => Instruction::ListLength {
            ty: list.unwrap(),
            span,
        },
        59 => Instruction::ListGet {
            ty: list.unwrap(),
            span,
        },
        60 => Instruction::ListAppend {
            ty: list.unwrap(),
            span,
        },
        61 => {
            let (operation, result_type) = service.unwrap();
            Instruction::SystemCall {
                operation,
                result_type,
                span,
            }
        }
        _ => unreachable!(),
    })
}

fn read_rodata_tables(
    bytes: &[u8],
    directory: Directory,
    m: &mut Meter<'_>,
) -> Result<Vec<RodataTable>, CodecError> {
    let mut r = Reader::new(bytes, directory.offset as u64);
    if directory.count > MAX_RODATA_TABLES {
        return Err(m.error(CodecErrorKind::InvalidMetadata, r.at()));
    }
    if directory
        .count
        .checked_mul(9)
        .filter(|n| *n <= bytes.len())
        .is_none()
    {
        return Err(m.error(CodecErrorKind::Truncated, r.at()));
    }
    m.reserve::<RodataTable>(directory.count, r.at())?;
    let mut tables = Vec::with_capacity(directory.count);
    for _ in 0..directory.count {
        let mut item = r.record(m)?;
        let kind_tag = item.u8(m)?;
        let Some(kind) = RodataTableKind::from_tag(kind_tag) else {
            return Err(m.error(CodecErrorKind::InvalidTag, item.at() - 1));
        };
        let byte_len = item.u32(m)? as usize;
        if byte_len > lyi_bytecode::MAX_RODATA_TABLE_BYTES || byte_len % 4 != 0 {
            return Err(m.error(CodecErrorKind::InvalidLength, item.at() - 4));
        }
        m.reserve::<u8>(byte_len, item.at())?;
        let raw = item.take(byte_len, m)?.to_vec();
        item.finish(m)?;
        let table = RodataTable { kind, data: raw };
        table
            .validate()
            .map_err(|_| m.error(CodecErrorKind::InvalidMetadata, item.at()))?;
        tables.push(table);
    }
    r.finish(m)?;
    Ok(tables)
}

fn decode_version(
    bytes: &[u8],
    options: &CodecOptions<'_>,
    version: u16,
) -> Result<DecodedArtifact, CodecError> {
    let mut m = Meter::new(options, bytes.len())?;
    m.version = version;
    let section_count: usize = if version >= 17 { 5 } else { 4 };
    let expected_header: u64 = if version >= 17 { HEADER_V17 } else { HEADER };
    let mut header = Reader::new(bytes, 0);
    if header.take(6, &mut m)? != crate::ARTIFACT_MAGIC {
        return Err(m.error(CodecErrorKind::BadMagic, 0));
    }
    if header.u16(&mut m)? != version {
        return Err(m.error(CodecErrorKind::UnsupportedVersion, 6));
    }
    if header.u16(&mut m)? != BYTECODE_VERSION {
        return Err(m.error(CodecErrorKind::UnsupportedModel, 8));
    }
    if header.u16(&mut m)? != 0 {
        return Err(m.error(CodecErrorKind::InvalidFlags, 10));
    }
    if header.u32(&mut m)? != expected_header as u32 {
        return Err(m.error(CodecErrorKind::InvalidDirectory, 12));
    }
    if header.u64(&mut m)? != bytes.len() as u64 {
        return Err(m.error(CodecErrorKind::InvalidLength, 16));
    }
    let entry = FunctionId::new(header.u32(&mut m)?);
    if header.u32(&mut m)? != section_count as u32 {
        return Err(m.error(CodecErrorKind::InvalidDirectory, 28));
    }
    let mut directories = [Directory::default(); 5];
    let mut next = expected_header;
    for (index, directory) in directories.iter_mut().take(section_count).enumerate() {
        if header.u16(&mut m)? != (index + 1) as u16 || header.u16(&mut m)? != 0 {
            return Err(m.error(CodecErrorKind::InvalidDirectory, header.at()));
        }
        let count = header.u32(&mut m)? as usize;
        let offset = header.u64(&mut m)?;
        let length = header.u64(&mut m)?;
        let end = offset
            .checked_add(length)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, header.at()))?;
        if offset != next || end > bytes.len() as u64 {
            return Err(m.error(CodecErrorKind::InvalidDirectory, header.at()));
        }
        let (max, kind) = match index {
            0 => (options.limits.max_sources, CodecLimitKind::Sources),
            1 => (
                options
                    .limits
                    .max_named_types
                    .checked_add(options.limits.max_list_types)
                    .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, header.at()))?,
                CodecLimitKind::NamedTypes,
            ),
            2 => (options.limits.max_functions, CodecLimitKind::Functions),
            3 => (
                options.limits.max_instructions,
                CodecLimitKind::Instructions,
            ),
            _ => (MAX_RODATA_TABLES, CodecLimitKind::Members),
        };
        m.limit(count as u64, max as u64, kind, header.at())?;
        *directory = Directory {
            count,
            offset: usize::try_from(offset)
                .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, header.at()))?,
            length: usize::try_from(length)
                .map_err(|_| m.error(CodecErrorKind::ArithmeticOverflow, header.at()))?,
        };
        next = end;
    }
    if next != bytes.len() as u64 || header.at() != expected_header {
        return Err(m.error(CodecErrorKind::InvalidDirectory, header.at()));
    }
    let section =
        |directory: Directory| &bytes[directory.offset..directory.offset + directory.length];
    let sources = read_sources(section(directories[0]), directories[0], &mut m)?;
    let (schema, lists, types) =
        read_types(section(directories[1]), directories[1], &sources, &mut m)?;
    let directory = directories[2];
    let mut r = Reader::new(section(directory), directory.offset as u64);
    let profile = match r.u8(&mut m)? {
        1 => BytecodeProfile::Typed,
        2 => BytecodeProfile::Application,
        _ => return Err(m.error(CodecErrorKind::UnsupportedProfile, r.at() - 1)),
    };
    if r.take(3, &mut m)? != [0; 3] {
        return Err(m.error(CodecErrorKind::InvalidFlags, r.at() - 3));
    }
    if directory
        .count
        .checked_mul(49)
        .filter(|n| *n <= r.remaining())
        .is_none()
    {
        return Err(m.error(CodecErrorKind::Truncated, r.at()));
    }
    m.reserve::<BytecodeFunction>(directory.count, r.at())?;
    m.reserve::<FunctionSignature>(directory.count, r.at())?;
    let mut functions = Vec::with_capacity(directory.count);
    let mut signatures = Vec::with_capacity(directory.count);
    let mut total_instructions = 0u64;
    let mut total_parameters = 0u64;
    let mut total_locals = 0u64;
    let mut next_code = 0u64;
    for _ in 0..directory.count {
        let mut item = r.record(&mut m)?;
        let name = item.text(&mut m)?;
        let span = read_span(&mut item, &sources, &mut m)?;
        let arity = item.count(
            options.limits.max_parameters,
            CodecLimitKind::Parameters,
            1,
            &mut m,
        )?;
        total_parameters = total_parameters
            .checked_add(arity as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, item.at()))?;
        m.limit(
            total_parameters,
            options.limits.max_parameters as u64,
            CodecLimitKind::Parameters,
            item.at(),
        )?;
        m.reserve::<Type>(arity, item.at())?;
        let mut parameters = Vec::with_capacity(arity);
        for _ in 0..arity {
            let reference = read_ref(&mut item, &mut m)?;
            parameters.push(bound_ref(
                reference,
                schema.as_ref(),
                &lists,
                &mut m,
                item.at(),
            )?);
        }
        let reference = read_ref(&mut item, &mut m)?;
        let result = bound_ref(reference, schema.as_ref(), &lists, &mut m, item.at())?;
        let locals = item.count(options.limits.max_locals, CodecLimitKind::Locals, 1, &mut m)?;
        total_locals = total_locals
            .checked_add(locals as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, item.at()))?;
        m.limit(
            total_locals,
            options.limits.max_locals as u64,
            CodecLimitKind::Locals,
            item.at(),
        )?;
        m.reserve::<Type>(locals, item.at())?;
        let mut local_types = Vec::with_capacity(locals);
        for _ in 0..locals {
            let reference = read_ref(&mut item, &mut m)?;
            local_types.push(bound_ref(
                reference,
                schema.as_ref(),
                &lists,
                &mut m,
                item.at(),
            )?);
        }
        let instructions = item.u32(&mut m)? as usize;
        total_instructions = total_instructions
            .checked_add(instructions as u64)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, item.at()))?;
        m.limit(
            total_instructions,
            options.limits.max_instructions as u64,
            CodecLimitKind::Instructions,
            item.at(),
        )?;
        let offset = item.u64(&mut m)?;
        let length = item.u64(&mut m)?;
        item.finish(&m)?;
        let end = offset
            .checked_add(length)
            .ok_or_else(|| m.error(CodecErrorKind::ArithmeticOverflow, item.at()))?;
        if offset != next_code
            || end > directories[3].length as u64
            || instructions
                .checked_mul(13)
                .filter(|n| *n as u64 <= length)
                .is_none()
        {
            return Err(m.error(CodecErrorKind::InvalidDirectory, item.at()));
        }
        next_code = end;
        m.reserve::<Instruction>(instructions, item.at())?;
        let absolute = directories[3].offset as u64 + offset;
        let mut code = Reader::new(
            &bytes[absolute as usize..(directories[3].offset as u64 + end) as usize],
            absolute,
        );
        let mut decoded = Vec::with_capacity(instructions);
        for _ in 0..instructions {
            decoded.push(read_instruction(
                &mut code,
                schema.as_ref(),
                &lists,
                &sources,
                &mut m,
            )?);
        }
        code.finish(&m)?;
        functions.push(BytecodeFunction::with_arity_and_locals(
            name, span, arity, locals, decoded,
        ));
        signatures.push(FunctionSignature::new(parameters, result, local_types));
    }
    r.finish(&m)?;
    if next_code != directories[3].length as u64
        || total_instructions != directories[3].count as u64
    {
        return Err(m.error(CodecErrorKind::InvalidDirectory, r.at()));
    }
    let rodata_tables = if version >= 17 {
        read_rodata_tables(section(directories[4]), directories[4], &mut m)?
    } else {
        Vec::new()
    };
    let program = BytecodeProgram::with_metadata(
        BYTECODE_VERSION,
        entry,
        functions,
        profile,
        schema,
        Some(signatures),
    )
    .with_rodata_tables(rodata_tables);
    // Every preparation visit observes the same codec budget and cancellation source.
    // Schema validation above remains separately bounded, observed at both boundaries.
    let (prepared, failure) = {
        let first = std::cell::RefCell::new(None);
        let meter = std::cell::RefCell::new(&mut m);
        let observe = || match meter.borrow_mut().charge(1, 0) {
            Ok(()) => true,
            Err(error) => {
                let mut first = first.borrow_mut();
                if first.is_none() {
                    *first = Some(error);
                }
                false
            }
        };
        let result = match profile {
            BytecodeProfile::Application => {
                prepare_application_controlled(program, options.preparation, &observe)
            }
            _ => prepare_program_controlled(program, options.preparation, &observe),
        };
        (result, first.into_inner())
    };
    if let Some(error) = failure {
        return Err(error);
    }
    let prepared = prepared.map_err(|error| m.error(CodecErrorKind::Preparation(error.kind), 0))?;
    let program = if profile == BytecodeProfile::Application {
        DecodedProgram::Application(prepared)
    } else {
        DecodedProgram::Typed(prepared)
    };
    Ok(DecodedArtifact {
        program,
        metadata: ArtifactMetadata { sources, types },
        usage: m.usage,
    })
}
