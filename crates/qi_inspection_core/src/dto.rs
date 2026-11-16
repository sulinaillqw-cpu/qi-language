//! Owned transport data. Business decisions are made by the embedded Qi source.
use serde::{Deserialize, Serialize};

/// Optional rules for writes in one session. Existing records remain readable.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct RuleConfig {
    pub require_resolution_notes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Open,
    Resolved,
}

impl<'de> Deserialize<'de> for Status {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StatusVisitor;
        impl serde::de::Visitor<'_> for StatusVisitor {
            type Value = Status;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("the string open or resolved")
            }

            fn visit_str<E: serde::de::Error>(self, value: &str) -> Result<Self::Value, E> {
                match value {
                    "open" => Ok(Status::Open),
                    "resolved" => Ok(Status::Resolved),
                    _ => Err(E::unknown_variant(value, &["open", "resolved"])),
                }
            }
        }
        deserializer.deserialize_str(StatusVisitor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: i64,
    pub title: String,
    pub category: String,
    pub status: Status,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub next_id: i64,
    pub records: Vec<Record>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Draft {
    pub title: String,
    pub category: String,
    pub status: Status,
    pub notes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Add(Draft),
    Edit(i64, Draft),
    ImportReplace(Snapshot),
    Delete(i64),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CategoryFilter {
    #[default]
    Any,
    Exact(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StatusFilter {
    #[default]
    Any,
    Exact(Status),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub title_contains: String,
    pub category: CategoryFilter,
    pub status: StatusFilter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorTarget {
    Document,
    Field(String),
    RecordField(i64, String),
}

impl Serialize for ErrorTarget {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut target = serializer.serialize_map(None)?;
        match self {
            Self::Document => target.serialize_entry("kind", "document")?,
            Self::Field(name) => {
                target.serialize_entry("kind", "field")?;
                target.serialize_entry("name", name)?;
            }
            Self::RecordField(id, name) => {
                target.serialize_entry("kind", "record_field")?;
                target.serialize_entry("id", id)?;
                target.serialize_entry("name", name)?;
            }
        }
        target.end()
    }
}
impl<'de> Deserialize<'de> for ErrorTarget {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
        enum Target {
            Document,
            Field { name: String },
            RecordField { id: i64, name: String },
        }
        Ok(match Target::deserialize(deserializer)? {
            Target::Document => Self::Document,
            Target::Field { name } => Self::Field(name),
            Target::RecordField { id, name } => Self::RecordField(id, name),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusinessError {
    pub code: String,
    pub target: ErrorTarget,
    pub message: String,
}
