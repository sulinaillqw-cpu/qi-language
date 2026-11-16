//! Strict, bounded UTF-8 JSON exchange and host request envelopes.
use std::io::{self, Read, Write};

use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::{
    dto::{CategoryFilter, Draft, Filter, Record, RuleConfig, Snapshot, Status, StatusFilter},
    limits::{checkpoint, OperationLimits},
};

pub const FORMAT_VERSION: i64 = 1;
pub const PROTOCOL_VERSION: i64 = 1;
pub use crate::limits::{MAX_ENVELOPE_BYTES, MAX_IMPORT_BYTES, MAX_RESPONSE_BYTES};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodecError {
    pub code: String,
    pub message: String,
    pub line: Option<usize>,
    pub column: Option<usize>,
}

impl CodecError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            line: None,
            column: None,
        }
    }
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} {}", self.code, self.message)
    }
}
impl std::error::Error for CodecError {}

// Serde struct derives also accept positional sequences. JSON wire objects use
// this visitor before the derived field visitor so duplicate keys stay visible.
struct ObjectOnly<T>(T);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for ObjectOnly<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ObjectVisitor<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for ObjectVisitor<T> {
            type Value = ObjectOnly<T>;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a JSON object")
            }

            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                map: M,
            ) -> Result<Self::Value, M::Error> {
                T::deserialize(serde::de::value::MapAccessDeserializer::new(map)).map(ObjectOnly)
            }
        }
        deserializer.deserialize_map(ObjectVisitor(std::marker::PhantomData))
    }
}

impl<'de> Deserialize<'de> for RuleConfig {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Fields {
            require_resolution_notes: bool,
        }
        let fields = ObjectOnly::<Fields>::deserialize(deserializer)?.0;
        Ok(Self {
            require_resolution_notes: fields.require_resolution_notes,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExchangeSnapshot {
    format_version: i64,
    next_id: i64,
    records: Vec<ObjectOnly<Record>>,
}

#[derive(Serialize)]
struct BorrowedSnapshot<'a> {
    format_version: i64,
    next_id: i64,
    records: &'a [Record],
}

pub fn decode_snapshot(bytes: &[u8], limits: &OperationLimits) -> Result<Snapshot, CodecError> {
    let snapshot: ObjectOnly<ExchangeSnapshot> = decode(bytes, MAX_IMPORT_BYTES, limits)?;
    let snapshot = snapshot.0;
    if snapshot.format_version != FORMAT_VERSION {
        return Err(CodecError::new(
            "UnsupportedFormatVersion",
            "不支持此交换文件版本",
        ));
    }
    Ok(Snapshot {
        next_id: snapshot.next_id,
        records: snapshot
            .records
            .into_iter()
            .map(|record| record.0)
            .collect(),
    })
}

pub fn encode_snapshot(
    snapshot: &Snapshot,
    limits: &OperationLimits,
) -> Result<Vec<u8>, CodecError> {
    encode(
        &BorrowedSnapshot {
            format_version: FORMAT_VERSION,
            next_id: snapshot.next_id,
            records: &snapshot.records,
        },
        MAX_IMPORT_BYTES,
        limits,
    )
}

/// The protocol uses null for an unrestricted category or status.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub title_contains: String,
    pub category: Option<String>,
    pub status: Option<Status>,
}

impl From<Query> for Filter {
    fn from(query: Query) -> Self {
        Self {
            title_contains: query.title_contains,
            category: query
                .category
                .map_or(CategoryFilter::Any, CategoryFilter::Exact),
            status: query.status.map_or(StatusFilter::Any, StatusFilter::Exact),
        }
    }
}

pub fn decode_request(
    envelope: &[u8],
    attachment: &[u8],
    limits: &OperationLimits,
) -> Result<crate::session::Request, CodecError> {
    // A dedicated envelope visitor keeps duplicate and unknown keys visible even
    // for the tagged operation, whose serde flatten representation buffers keys.
    let wire: StrictEnvelope = decode(envelope, MAX_ENVELOPE_BYTES, limits)?;
    if attachment.len() > MAX_IMPORT_BYTES {
        return Err(CodecError::new("LimitExceeded", "导入附件超过16 MiB"));
    }
    if wire.protocol_version != PROTOCOL_VERSION {
        return Err(CodecError::new(
            "UnsupportedProtocolVersion",
            "不支持此协议版本",
        ));
    }
    if wire.request_id <= 0 {
        return Err(CodecError::new("InvalidRequestId", "请求编号必须为正i64"));
    }
    use crate::session::Operation;
    let operation = match wire.operation.as_str() {
        "add" => Operation::Add(wire.draft.ok_or_else(|| missing("draft"))?.add()?),
        "edit" => Operation::Edit {
            id: wire.id.ok_or_else(|| missing("id"))?,
            draft: wire.draft.ok_or_else(|| missing("draft"))?.edit()?,
        },
        "delete" => Operation::Delete {
            id: wire.id.ok_or_else(|| missing("id"))?,
        },
        "query" => Operation::Query(wire.query.ok_or_else(|| missing("query"))?.into()),
        "preview_import" => Operation::PreviewImport(attachment.to_vec()),
        "import_replace" => Operation::ImportReplace {
            preview_id: wire.preview_id.ok_or_else(|| missing("preview_id"))?,
        },
        "export" => Operation::Export,
        "reload" => Operation::Reload,
        "configure_rules" => Operation::ConfigureRules(wire.rules.ok_or_else(|| missing("rules"))?),
        _ => return Err(CodecError::new("InvalidOperation", "未知操作")),
    };
    let expected = match wire.operation.as_str() {
        "add" => (true, false, false, false, false),
        "edit" => (true, true, false, false, false),
        "delete" => (false, true, false, false, false),
        "query" => (false, false, true, false, false),
        "import_replace" => (false, false, false, true, false),
        "configure_rules" => (false, false, false, false, true),
        _ => (false, false, false, false, false),
    };
    if wire.present != expected {
        return Err(CodecError::new("InvalidShape", "操作含有不匹配的字段"));
    }
    if wire.operation != "preview_import" && !attachment.is_empty() {
        return Err(CodecError::new("InvalidAttachment", "该操作不接受附件"));
    }
    Ok(crate::session::Request {
        request_id: wire.request_id,
        operation,
    })
}

fn missing(field: &str) -> CodecError {
    CodecError::new("InvalidShape", format!("缺少字段{field}"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireDraft {
    title: String,
    category: String,
    notes: String,
    #[serde(default)]
    status: Presence<Status>,
}
impl WireDraft {
    fn add(self) -> Result<Draft, CodecError> {
        if self.status.0.is_some() {
            return Err(CodecError::new("InvalidShape", "新增草稿的status由Qi设置"));
        }
        Ok(Draft {
            title: self.title,
            category: self.category,
            notes: self.notes,
            status: Status::Open,
        })
    }
    fn edit(self) -> Result<Draft, CodecError> {
        Ok(Draft {
            title: self.title,
            category: self.category,
            notes: self.notes,
            status: self.status.0.ok_or_else(|| missing("status"))?,
        })
    }
}

// Derive preserves duplicate fields and explicitly records optional field presence.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvelopeFields {
    protocol_version: i64,
    request_id: i64,
    operation: String,
    #[serde(default)]
    draft: Presence<ObjectOnly<WireDraft>>,
    #[serde(default)]
    id: Presence<i64>,
    #[serde(default)]
    query: Presence<ObjectOnly<Query>>,
    #[serde(default)]
    preview_id: Presence<i64>,
    #[serde(default)]
    rules: Presence<RuleConfig>,
}
struct StrictEnvelope {
    protocol_version: i64,
    request_id: i64,
    operation: String,
    draft: Option<WireDraft>,
    id: Option<i64>,
    query: Option<Query>,
    preview_id: Option<i64>,
    rules: Option<RuleConfig>,
    present: (bool, bool, bool, bool, bool),
}
impl<'de> Deserialize<'de> for StrictEnvelope {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = ObjectOnly::<EnvelopeFields>::deserialize(deserializer)?.0;
        let present = (
            fields.draft.0.is_some(),
            fields.id.0.is_some(),
            fields.query.0.is_some(),
            fields.preview_id.0.is_some(),
            fields.rules.0.is_some(),
        );
        Ok(Self {
            protocol_version: fields.protocol_version,
            request_id: fields.request_id,
            operation: fields.operation,
            draft: fields.draft.0.map(|draft| draft.0),
            id: fields.id.0,
            query: fields.query.0.map(|query| query.0),
            preview_id: fields.preview_id.0,
            rules: fields.rules.0,
            present,
        })
    }
}
struct Presence<T>(Option<T>);
impl<T> Default for Presence<T> {
    fn default() -> Self {
        Self(None)
    }
}
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Presence<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        T::deserialize(deserializer).map(|value| Self(Some(value)))
    }
}

pub(crate) fn decode<T: DeserializeOwned>(
    bytes: &[u8],
    maximum: usize,
    limits: &OperationLimits,
) -> Result<T, CodecError> {
    control(limits)?;
    if bytes.len() > maximum {
        return Err(CodecError::new("LimitExceeded", "JSON超过字节上限"));
    }
    std::str::from_utf8(bytes).map_err(|_| CodecError::new("InvalidUtf8", "数据不是严格UTF-8"))?;
    let mut deserializer = serde_json::Deserializer::from_reader(ControlledReader {
        bytes,
        offset: 0,
        limits,
    });
    let result = T::deserialize(&mut deserializer).and_then(|value| {
        deserializer.end()?;
        Ok(value)
    });
    control(limits)?;
    result.map_err(|error| {
        let message = error.to_string();
        let code = if message.contains("duplicate field") {
            "DuplicateJsonKey"
        } else if message.contains("surrogate") || message.contains("unicode") {
            "InvalidUnicodeScalar"
        } else if error.is_data() {
            "InvalidShape"
        } else {
            "InvalidJson"
        };
        CodecError {
            code: code.into(),
            message,
            line: Some(error.line()),
            column: Some(error.column()),
        }
    })
}

pub(crate) fn encode<T: Serialize>(
    value: &T,
    maximum: usize,
    limits: &OperationLimits,
) -> Result<Vec<u8>, CodecError> {
    let mut writer = BoundedWriter {
        bytes: Vec::new(),
        maximum,
        limits,
        exceeded: false,
    };
    let result = serde_json::to_writer(&mut writer, value);
    control(limits)?;
    if writer.exceeded {
        return Err(CodecError::new("LimitExceeded", "JSON超过字节上限"));
    }
    result.map_err(|error| CodecError::new("EncodingFailed", error.to_string()))?;
    Ok(writer.bytes)
}

fn control(limits: &OperationLimits) -> Result<(), CodecError> {
    checkpoint(limits).map_err(|error| {
        CodecError::new(
            if error == lyi_vm::ValueError::Cancelled {
                "Cancelled"
            } else {
                "LimitExceeded"
            },
            error.to_string(),
        )
    })
}

struct ControlledReader<'a> {
    bytes: &'a [u8],
    offset: usize,
    limits: &'a OperationLimits,
}
impl Read for ControlledReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if self.offset % 8192 == 0 {
            control(self.limits).map_err(io::Error::other)?;
        }
        let count = output
            .len()
            .min(self.bytes.len() - self.offset)
            .min(8192 - self.offset % 8192);
        output[..count].copy_from_slice(&self.bytes[self.offset..self.offset + count]);
        self.offset += count;
        Ok(count)
    }
}
struct BoundedWriter<'a> {
    bytes: Vec<u8>,
    maximum: usize,
    limits: &'a OperationLimits,
    exceeded: bool,
}
impl Write for BoundedWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        control(self.limits).map_err(io::Error::other)?;
        if bytes.len() > self.maximum.saturating_sub(self.bytes.len()) {
            self.exceeded = true;
            return Err(io::Error::other("JSON byte limit exceeded"));
        }
        self.bytes.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Encodes a completed response into the bounded protocol-v1 envelope.
/// Export embeds the exchange document as JSON, preserving scalar strings.
pub fn encode_response(
    response: &crate::session::Response,
    limits: &OperationLimits,
) -> Result<Vec<u8>, CodecError> {
    use crate::session::Outcome;
    #[derive(Serialize)]
    #[serde(tag = "outcome", rename_all = "snake_case")]
    enum WireOutcome<'a> {
        Committed {
            snapshot: &'a Snapshot,
        },
        Reloaded {
            snapshot: &'a Snapshot,
        },
        RulesConfigured {
            rules: &'a RuleConfig,
        },
        View {
            records: &'a [Record],
        },
        ImportPreview {
            preview: &'a crate::session::ImportPreview,
        },
        Export {
            snapshot: BorrowedSnapshot<'a>,
        },
        BusinessRejected {
            error: &'a crate::dto::BusinessError,
        },
        InvalidInput {
            error: &'a CodecError,
        },
        Cancelled,
        LimitExceeded {
            message: &'a str,
        },
        SourceFailure {
            error: &'a crate::session::FailureInfo,
        },
        StorageFailed {
            error: &'a crate::store::StoreError,
        },
        Conflict {
            actual_revision: i64,
        },
        StorageUnknown {
            error: &'a crate::store::StoreError,
        },
    }
    #[derive(Serialize)]
    struct Envelope<'a> {
        protocol_version: i64,
        request_id: i64,
        revision: i64,
        late_cancelled: bool,
        #[serde(flatten)]
        result: WireOutcome<'a>,
    }
    let export = match &response.outcome {
        Outcome::Export(bytes) => Some(decode_snapshot(bytes, limits)?),
        _ => None,
    };
    let result = match &response.outcome {
        Outcome::Committed(snapshot) => WireOutcome::Committed { snapshot },
        Outcome::Reloaded(snapshot) => WireOutcome::Reloaded { snapshot },
        Outcome::RulesConfigured(rules) => WireOutcome::RulesConfigured { rules },
        Outcome::View(records) => WireOutcome::View { records },
        Outcome::ImportPreview(preview) => WireOutcome::ImportPreview { preview },
        Outcome::Export(_) => {
            let snapshot = export.as_ref().expect("decoded export");
            WireOutcome::Export {
                snapshot: BorrowedSnapshot {
                    format_version: FORMAT_VERSION,
                    next_id: snapshot.next_id,
                    records: &snapshot.records,
                },
            }
        }
        Outcome::BusinessRejected(error) => WireOutcome::BusinessRejected { error },
        Outcome::InvalidInput(error) => WireOutcome::InvalidInput { error },
        Outcome::Cancelled => WireOutcome::Cancelled,
        Outcome::LimitExceeded(message) => WireOutcome::LimitExceeded { message },
        Outcome::SourceFailure(error) => WireOutcome::SourceFailure { error },
        Outcome::StorageFailed(error) => WireOutcome::StorageFailed { error },
        Outcome::Conflict { actual_revision } => WireOutcome::Conflict {
            actual_revision: *actual_revision,
        },
        Outcome::StorageUnknown(error) => WireOutcome::StorageUnknown { error },
    };
    encode(
        &Envelope {
            protocol_version: PROTOCOL_VERSION,
            request_id: response.request_id,
            revision: response.revision,
            late_cancelled: response.late_cancelled,
            result,
        },
        MAX_RESPONSE_BYTES,
        limits,
    )
}
