#![forbid(unsafe_code)]

//! Zero-JSON, `#![forbid(unsafe_code)]` Qi Binary Value Wire Codec (`QI_BIN_ABI_V1`).
//!
//! Complements `QI_JIN_POD_ABI_V1` (fixed C99 structs) by covering Qi's full
//! variable-length type system (`Unit`, `Bool`, `Int`, `Float`, `String`,
//! `List<T>`, `Map<K, V>`, `Struct`, `Enum`, `OptionInt`, `ResultInt`) directly
//! between raw little-endian bytes and `lyi_vm::CheckedValue` — eliminating all
//! JSON text escaping, `serde_json::Value` tree allocation, and text parsing.
//!
//! Request frame:
//!   `[u8 version=1][u32 arg_count_le][tagged_value_0]...[tagged_value_N]`
//!
//! Response frame:
//!   Success: `[u8 version=1][u8 status=0][tagged_return_value]`
//!   Error:   `[u8 version=1][u8 status=1..=6][u32 code_len_le][code_utf8][u32 msg_len_le][msg_utf8]`

use std::collections::HashSet;
use std::fmt;

use lyi_diagnostics::{SourceId, Span};
use lyi_hir::{
    schema::{RawDecl, RawDeclKind, RawListElement, RawType, Schema, SchemaTypeId},
    FiniteFloat, Type,
};
use lyi_vm::{CheckedValue, ValueContext, ValueError};

use crate::limits::{checkpoint, OperationLimits};

pub const QI_BIN_VERSION: u8 = 1;

pub const QI_BIN_OK: u8 = 0;
pub const QI_BIN_ERR_INVALID_HANDLE: u8 = 1;
pub const QI_BIN_ERR_WIRE_FORMAT: u8 = 2;
pub const QI_BIN_ERR_INVALID_VALUE: u8 = 3;
pub const QI_BIN_ERR_LIMIT_EXCEEDED: u8 = 4;
pub const QI_BIN_ERR_CANCELLED: u8 = 5;
pub const QI_BIN_ERR_RUNTIME: u8 = 6;

pub const TAG_UNIT: u8 = 0x00;
pub const TAG_FALSE: u8 = 0x01;
pub const TAG_TRUE: u8 = 0x02;
pub const TAG_INT: u8 = 0x03;
pub const TAG_FLOAT: u8 = 0x04;
pub const TAG_STRING: u8 = 0x05;
pub const TAG_LIST: u8 = 0x06;
pub const TAG_STRUCT_POS: u8 = 0x07;
pub const TAG_STRUCT_NAMED: u8 = 0x08;
pub const TAG_ENUM: u8 = 0x09;
pub const TAG_MAP: u8 = 0x0A;
pub const TAG_NONE: u8 = 0x0B;
pub const TAG_SOME: u8 = 0x0C;
pub const TAG_BYTES: u8 = 0x0D;

const MAX_WIRE_DEPTH: usize = 64;
const MAX_WIRE_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireError {
    Format(String),
    NonFiniteFloat { offset: usize },
    Value(ValueError),
}

impl WireError {
    pub fn abi_status(&self) -> u8 {
        match self {
            WireError::Format(_) => QI_BIN_ERR_WIRE_FORMAT,
            WireError::NonFiniteFloat { .. } => QI_BIN_ERR_INVALID_VALUE,
            WireError::Value(ValueError::Cancelled) => QI_BIN_ERR_CANCELLED,
            WireError::Value(
                ValueError::DeadlineExceeded
                | ValueError::LimitExceeded { .. }
                | ValueError::ListElementsExceeded
                | ValueError::ArrayRequestBytesExceeded,
            ) => QI_BIN_ERR_LIMIT_EXCEEDED,
            WireError::Value(_) => QI_BIN_ERR_RUNTIME,
        }
    }
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::Format(msg) => write!(f, "QI_BIN_ABI_V1 format error: {msg}"),
            WireError::NonFiniteFloat { offset } => {
                write!(f, "non-finite Float (NaN/Inf) in wire frame at byte offset {offset}")
            }
            WireError::Value(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for WireError {}

impl From<ValueError> for WireError {
    fn from(err: ValueError) -> Self {
        WireError::Value(err)
    }
}

/// Encodes a framed binary error response (`[1, status, code_len, code, msg_len, msg]`).
pub fn encode_error_frame(status: u8, code: &str, message: &str) -> Vec<u8> {
    let code_b = code.as_bytes();
    let msg_b = message.as_bytes();
    let mut out = Vec::with_capacity(2 + 4 + code_b.len() + 4 + msg_b.len());
    out.push(QI_BIN_VERSION);
    out.push(status);
    out.extend_from_slice(&(code_b.len() as u32).to_le_bytes());
    out.extend_from_slice(code_b);
    out.extend_from_slice(&(msg_b.len() as u32).to_le_bytes());
    out.extend_from_slice(msg_b);
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn read_u8(&mut self) -> Result<u8, WireError> {
        let Some(&b) = self.bytes.get(self.pos) else {
            return Err(WireError::Format(format!(
                "unexpected EOF reading u8 at offset {}",
                self.pos
            )));
        };
        self.pos += 1;
        Ok(b)
    }

    fn read_u32(&mut self) -> Result<u32, WireError> {
        let end = self
            .pos
            .checked_add(4)
            .ok_or_else(|| WireError::Format("offset overflow".into()))?;
        let slice = self.bytes.get(self.pos..end).ok_or_else(|| {
            WireError::Format(format!("unexpected EOF reading u32 at offset {}", self.pos))
        })?;
        self.pos = end;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    }

    fn read_i64(&mut self) -> Result<i64, WireError> {
        let end = self
            .pos
            .checked_add(8)
            .ok_or_else(|| WireError::Format("offset overflow".into()))?;
        let slice = self.bytes.get(self.pos..end).ok_or_else(|| {
            WireError::Format(format!("unexpected EOF reading i64 at offset {}", self.pos))
        })?;
        self.pos = end;
        Ok(i64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]))
    }

    fn read_f64(&mut self) -> Result<f64, WireError> {
        let start = self.pos;
        let end = start
            .checked_add(8)
            .ok_or_else(|| WireError::Format("offset overflow".into()))?;
        let slice = self.bytes.get(start..end).ok_or_else(|| {
            WireError::Format(format!("unexpected EOF reading f64 at offset {start}"))
        })?;
        self.pos = end;
        let val = f64::from_le_bytes([
            slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
        ]);
        if !val.is_finite() {
            return Err(WireError::NonFiniteFloat { offset: start });
        }
        Ok(val)
    }

    fn read_bytes(&mut self) -> Result<&'a [u8], WireError> {
        let start = self.pos;
        let len = self.read_u32()? as usize;
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| WireError::Format("bytes length overflow".into()))?;
        let raw = self.bytes.get(self.pos..end).ok_or_else(|| {
            WireError::Format(format!(
                "truncated bytes of {len} byte(s) at offset {start}"
            ))
        })?;
        self.pos = end;
        Ok(raw)
    }

    fn read_str(&mut self) -> Result<&'a str, WireError> {
        let start = self.pos;
        let len = self.read_u32()? as usize;
        let end = self
            .pos
            .checked_add(len)
            .ok_or_else(|| WireError::Format("string length overflow".into()))?;
        let raw = self.bytes.get(self.pos..end).ok_or_else(|| {
            WireError::Format(format!(
                "truncated string of {len} byte(s) at offset {start}"
            ))
        })?;
        self.pos = end;
        std::str::from_utf8(raw)
            .map_err(|_| WireError::Format(format!("invalid UTF-8 string at offset {start}")))
    }
}

fn is_map_decl_name(name: &str) -> bool {
    name.starts_with("_qi_generic_type_map_")
}

fn map_entry_types(schema: &Schema, decl: &RawDecl) -> Option<(RawType, RawType)> {
    let RawDeclKind::Struct(fields) = &decl.kind else {
        return None;
    };
    if fields.len() != 1 || fields[0].name != "entries" {
        return None;
    }
    let RawType::List(RawListElement::Named(entry_raw_id)) = fields[0].ty else {
        return None;
    };
    let entry_type_id = schema.type_id(entry_raw_id)?;
    let entry_decl = schema.declaration(&entry_type_id).ok()?;
    let RawDeclKind::Struct(entry_fields) = &entry_decl.kind else {
        return None;
    };
    if entry_fields.len() != 2 || entry_fields[0].name != "key" || entry_fields[1].name != "value" {
        return None;
    }
    Some((entry_fields[0].ty, entry_fields[1].ty))
}

fn raw_list_element_to_type(schema: &Schema, elem: RawListElement) -> Option<Type> {
    Some(match elem {
        RawListElement::String => Type::String,
        RawListElement::Bool => Type::Bool,
        RawListElement::Int => Type::Int,
        RawListElement::Float => Type::Float,
        RawListElement::OptionInt => Type::OptionInt,
        RawListElement::ResultInt => Type::ResultInt,
        RawListElement::Named(id) => Type::Named(schema.type_id(id)?),
        RawListElement::Function(id) => Type::Function(schema.type_id(id)?),
    })
}

fn raw_type_to_type(schema: &Schema, raw: RawType) -> Option<Type> {
    Some(match raw {
        RawType::String => Type::String,
        RawType::Bool => Type::Bool,
        RawType::Int => Type::Int,
        RawType::Float => Type::Float,
        RawType::OptionInt => Type::OptionInt,
        RawType::ResultInt => Type::ResultInt,
        RawType::Named(id) => Type::Named(schema.type_id(id)?),
        RawType::Function(id) => Type::Function(schema.type_id(id)?),
        RawType::List(elem) => Type::List(schema.list_type(elem)?),
    })
}

/// Decodes a `QI_BIN_ABI_V1` argument frame directly into `CheckedValue`s.
pub fn decode_bin_args(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    param_types: &[Type],
    frame: &[u8],
    limits: &OperationLimits,
) -> Result<Vec<CheckedValue>, WireError> {
    checkpoint(limits)?;
    let mut reader = Reader::new(frame);
    let version = reader.read_u8()?;
    if version != QI_BIN_VERSION {
        return Err(WireError::Format(format!(
            "unsupported QI_BIN version {version} (expected {QI_BIN_VERSION})"
        )));
    }
    let count = reader.read_u32()? as usize;
    if count != param_types.len() {
        return Err(WireError::Format(format!(
            "argument count mismatch: expected {}, got {count}",
            param_types.len()
        )));
    }
    let mut out = Vec::with_capacity(count);
    for (idx, ty) in param_types.iter().enumerate() {
        checkpoint(limits)?;
        out.push(decode_value(
            &mut reader,
            context,
            schema,
            ty,
            limits,
            0,
            idx,
        )?);
    }
    if reader.remaining() != 0 {
        return Err(WireError::Format(format!(
            "trailing {} byte(s) after decoded arguments",
            reader.remaining()
        )));
    }
    Ok(out)
}

fn decode_value(
    reader: &mut Reader<'_>,
    context: &mut ValueContext,
    schema: Option<&Schema>,
    expected: &Type,
    limits: &OperationLimits,
    depth: usize,
    arg_idx: usize,
) -> Result<CheckedValue, WireError> {
    checkpoint(limits)?;
    if depth > MAX_WIRE_DEPTH {
        return Err(WireError::Format(format!(
            "wire nesting depth exceeds {MAX_WIRE_DEPTH} at arg[{arg_idx}]"
        )));
    }
    let tag_offset = reader.pos;
    let tag = reader.read_u8()?;
    match expected {
        Type::Unit => Err(WireError::Format(
            "Unit cannot be encoded as a parameter".into(),
        )),
        Type::Bool => match tag {
            TAG_FALSE => Ok(context.boolean(false)?),
            TAG_TRUE => Ok(context.boolean(true)?),
            other => Err(WireError::Format(format!(
                "expected Bool tag (0x01/0x02), got 0x{other:02x} at offset {tag_offset}"
            ))),
        },
        Type::Int => {
            if tag != TAG_INT {
                return Err(WireError::Format(format!(
                    "expected Int tag (0x03), got 0x{tag:02x} at offset {tag_offset}"
                )));
            }
            let v = reader.read_i64()?;
            Ok(context.integer(v)?)
        }
        Type::Float => {
            if tag != TAG_FLOAT {
                return Err(WireError::Format(format!(
                    "expected Float tag (0x04), got 0x{tag:02x} at offset {tag_offset}"
                )));
            }
            let v = reader.read_f64()?;
            let finite = FiniteFloat::new(v)
                .map_err(|_| WireError::NonFiniteFloat { offset: tag_offset + 1 })?;
            Ok(context.float(finite)?)
        }
        Type::String => {
            if tag != TAG_STRING {
                return Err(WireError::Format(format!(
                    "expected String tag (0x05), got 0x{tag:02x} at offset {tag_offset}"
                )));
            }
            let s = reader.read_str()?;
            Ok(context.string(s)?)
        }
        Type::BytesView => {
            if tag != TAG_BYTES && tag != TAG_STRING {
                return Err(WireError::Format(format!(
                    "expected BytesView tag (0x0D or 0x05), got 0x{tag:02x} at offset {tag_offset}"
                )));
            }
            let raw = reader.read_bytes()?;
            Ok(context.bytes_view(raw)?)
        }
        Type::OptionInt => match tag {
            TAG_NONE | TAG_UNIT => Ok(context.option_int(None)?),
            TAG_SOME => {
                let inner_tag = reader.read_u8()?;
                if inner_tag != TAG_INT {
                    return Err(WireError::Format(format!(
                        "expected Int inside OptionInt::Some, got 0x{inner_tag:02x}"
                    )));
                }
                let v = reader.read_i64()?;
                Ok(context.option_int(Some(v))?)
            }
            TAG_INT => {
                let v = reader.read_i64()?;
                Ok(context.option_int(Some(v))?)
            }
            other => Err(WireError::Format(format!(
                "expected OptionInt tag, got 0x{other:02x} at offset {tag_offset}"
            ))),
        },
        Type::ResultInt => match tag {
            TAG_ENUM => {
                let vname = reader.read_str()?;
                let pcount = reader.read_u32()?;
                if pcount != 1 {
                    return Err(WireError::Format(format!(
                        "ResultInt::{vname} expects 1 payload, got {pcount}"
                    )));
                }
                match vname {
                    "Ok" => {
                        let pt = reader.read_u8()?;
                        if pt != TAG_INT {
                            return Err(WireError::Format("ResultInt::Ok expects Int".into()));
                        }
                        Ok(context.result_ok_int(reader.read_i64()?)?)
                    }
                    "Err" => {
                        let pt = reader.read_u8()?;
                        if pt != TAG_STRING {
                            return Err(WireError::Format("ResultInt::Err expects String".into()));
                        }
                        let msg = reader.read_str()?;
                        Ok(context.result_err_int(msg, Span::empty(SourceId::new(0), 0))?)
                    }
                    other => Err(WireError::Format(format!(
                        "unknown ResultInt variant `{other}`"
                    ))),
                }
            }
            TAG_STRUCT_NAMED => {
                let count = reader.read_u32()?;
                if count != 1 {
                    return Err(WireError::Format(
                        "ResultInt named form expects 1 field (`Ok` or `Err`)".into(),
                    ));
                }
                let k = reader.read_str()?;
                match k {
                    "Ok" => {
                        let pt = reader.read_u8()?;
                        if pt != TAG_INT {
                            return Err(WireError::Format("ResultInt::Ok expects Int".into()));
                        }
                        Ok(context.result_ok_int(reader.read_i64()?)?)
                    }
                    "Err" => {
                        let pt = reader.read_u8()?;
                        if pt != TAG_STRING {
                            return Err(WireError::Format("ResultInt::Err expects String".into()));
                        }
                        let msg = reader.read_str()?;
                        Ok(context.result_err_int(msg, Span::empty(SourceId::new(0), 0))?)
                    }
                    other => Err(WireError::Format(format!(
                        "unknown ResultInt key `{other}`"
                    ))),
                }
            }
            other => Err(WireError::Format(format!(
                "expected ResultInt enum/named tag, got 0x{other:02x} at offset {tag_offset}"
            ))),
        },
        Type::List(list_id) => {
            if tag != TAG_LIST {
                return Err(WireError::Format(format!(
                    "expected List tag (0x06), got 0x{tag:02x} at offset {tag_offset}"
                )));
            }
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            let elem_raw = schema
                .list_element(list_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            let elem_ty = raw_list_element_to_type(schema, elem_raw)
                .ok_or(ValueError::ForeignSchema)?;
            let count = reader.read_u32()? as usize;
            if count > limits.lists.max_list_elements {
                return Err(WireError::Value(ValueError::ListElementsExceeded));
            }
            let mut items = Vec::with_capacity(count);
            for i in 0..count {
                if i % limits.lists.checkpoint_batch_elements.max(1) == 0 {
                    checkpoint(limits)?;
                }
                items.push(decode_value(
                    reader,
                    context,
                    Some(schema),
                    &elem_ty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?);
            }
            Ok(context.list_from_values(list_id, &items)?)
        }
        Type::Function(_) => Err(WireError::Format(
            "Function values cannot be transmitted over QI_BIN_ABI_V1".into(),
        )),
        Type::Named(type_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            if is_map_decl_name(&decl.name) {
                return decode_map(reader, context, schema, type_id, decl, tag, limits, depth, arg_idx);
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    decode_struct(reader, context, schema, type_id, &decl.name, fields, tag, limits, depth, arg_idx)
                }
                RawDeclKind::Enum(variants) => {
                    decode_enum(reader, context, schema, type_id, &decl.name, variants, tag, limits, depth, arg_idx)
                }
                RawDeclKind::Function { .. } => Err(WireError::Format(
                    "Function declarations cannot be transmitted over QI_BIN_ABI_V1".into(),
                )),
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_struct(
    reader: &mut Reader<'_>,
    context: &mut ValueContext,
    schema: &Schema,
    type_id: &SchemaTypeId,
    struct_name: &str,
    fields: &[lyi_hir::schema::RawField],
    tag: u8,
    limits: &OperationLimits,
    depth: usize,
    arg_idx: usize,
) -> Result<CheckedValue, WireError> {
    match tag {
        TAG_STRUCT_POS => {
            let count = reader.read_u32()? as usize;
            if count != fields.len() {
                return Err(WireError::Format(format!(
                    "struct `{struct_name}` expects {} field(s), got {count}",
                    fields.len()
                )));
            }
            let mut vals = Vec::with_capacity(count);
            for field in fields {
                let fty = raw_type_to_type(schema, field.ty).ok_or(ValueError::ForeignSchema)?;
                vals.push(decode_value(
                    reader,
                    context,
                    Some(schema),
                    &fty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?);
            }
            Ok(context.structure(type_id, &vals)?)
        }
        TAG_STRUCT_NAMED => {
            let count = reader.read_u32()? as usize;
            if count != fields.len() {
                return Err(WireError::Format(format!(
                    "struct `{struct_name}` expects {} named field(s), got {count}",
                    fields.len()
                )));
            }
            let mut slots: Vec<Option<CheckedValue>> = vec![None; fields.len()];
            let mut seen: HashSet<&str> = HashSet::with_capacity(count);
            for _ in 0..count {
                let name = reader.read_str()?;
                if !seen.insert(name) {
                    return Err(WireError::Format(format!(
                        "duplicate field `{name}` in struct `{struct_name}`"
                    )));
                }
                let Some(idx) = fields.iter().position(|f| f.name == name) else {
                    return Err(WireError::Format(format!(
                        "unknown field `{name}` on struct `{struct_name}`"
                    )));
                };
                let fty =
                    raw_type_to_type(schema, fields[idx].ty).ok_or(ValueError::ForeignSchema)?;
                let val = decode_value(
                    reader,
                    context,
                    Some(schema),
                    &fty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?;
                slots[idx] = Some(val);
            }
            let mut ordered = Vec::with_capacity(fields.len());
            for (idx, slot) in slots.into_iter().enumerate() {
                let Some(val) = slot else {
                    return Err(WireError::Format(format!(
                        "missing field `{}` on struct `{struct_name}`",
                        fields[idx].name
                    )));
                };
                ordered.push(val);
            }
            Ok(context.structure(type_id, &ordered)?)
        }
        other => Err(WireError::Format(format!(
            "expected struct tag (0x07/0x08) for `{struct_name}`, got 0x{other:02x}"
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_enum(
    reader: &mut Reader<'_>,
    context: &mut ValueContext,
    schema: &Schema,
    type_id: &SchemaTypeId,
    enum_name: &str,
    variants: &[lyi_hir::schema::RawVariant],
    tag: u8,
    limits: &OperationLimits,
    depth: usize,
    arg_idx: usize,
) -> Result<CheckedValue, WireError> {
    match tag {
        TAG_ENUM => {
            let vname = reader.read_str()?;
            let pcount = reader.read_u32()? as usize;
            let Some((vidx, variant)) = variants.iter().enumerate().find(|(_, v)| v.name == vname)
            else {
                return Err(WireError::Format(format!(
                    "unknown variant `{vname}` on enum `{enum_name}`"
                )));
            };
            if pcount != variant.payloads.len() {
                return Err(WireError::Format(format!(
                    "variant `{enum_name}::{vname}` expects {} payload(s), got {pcount}",
                    variant.payloads.len()
                )));
            }
            let mut payloads = Vec::with_capacity(pcount);
            for raw_ty in &variant.payloads {
                let pty = raw_type_to_type(schema, *raw_ty).ok_or(ValueError::ForeignSchema)?;
                payloads.push(decode_value(
                    reader,
                    context,
                    Some(schema),
                    &pty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?);
            }
            Ok(context.enumeration(type_id, vidx, &payloads)?)
        }
        TAG_STRING => {
            let vname = reader.read_str()?;
            let Some((vidx, variant)) = variants.iter().enumerate().find(|(_, v)| v.name == vname)
            else {
                return Err(WireError::Format(format!(
                    "unknown unit variant `{vname}` on enum `{enum_name}`"
                )));
            };
            if !variant.payloads.is_empty() {
                return Err(WireError::Format(format!(
                    "variant `{enum_name}::{vname}` requires {} payload(s)",
                    variant.payloads.len()
                )));
            }
            Ok(context.enumeration(type_id, vidx, &[])?)
        }
        TAG_NONE | TAG_UNIT => {
            let Some((vidx, variant)) = variants.iter().enumerate().find(|(_, v)| v.name == "None")
            else {
                return Err(WireError::Format(format!(
                    "enum `{enum_name}` has no `None` variant"
                )));
            };
            if !variant.payloads.is_empty() {
                return Err(WireError::Format(format!(
                    "`{enum_name}::None` expects 0 payloads"
                )));
            }
            Ok(context.enumeration(type_id, vidx, &[])?)
        }
        TAG_SOME => {
            let Some((vidx, variant)) = variants.iter().enumerate().find(|(_, v)| v.name == "Some")
            else {
                return Err(WireError::Format(format!(
                    "enum `{enum_name}` has no `Some` variant"
                )));
            };
            if variant.payloads.len() != 1 {
                return Err(WireError::Format(format!(
                    "`{enum_name}::Some` does not take 1 payload"
                )));
            }
            let pty =
                raw_type_to_type(schema, variant.payloads[0]).ok_or(ValueError::ForeignSchema)?;
            let val = decode_value(
                reader,
                context,
                Some(schema),
                &pty,
                limits,
                depth + 1,
                arg_idx,
            )?;
            Ok(context.enumeration(type_id, vidx, &[val])?)
        }
        TAG_STRUCT_NAMED => {
            let count = reader.read_u32()? as usize;
            if count != 1 {
                return Err(WireError::Format(format!(
                    "named enum encoding for `{enum_name}` requires exactly 1 key"
                )));
            }
            let vname = reader.read_str()?;
            let Some((vidx, variant)) = variants.iter().enumerate().find(|(_, v)| v.name == vname)
            else {
                return Err(WireError::Format(format!(
                    "unknown variant `{vname}` on enum `{enum_name}`"
                )));
            };
            match variant.payloads.len() {
                0 => {
                    let pt = reader.read_u8()?;
                    if pt != TAG_UNIT {
                        return Err(WireError::Format(format!(
                            "unit variant `{enum_name}::{vname}` expects Unit payload"
                        )));
                    }
                    Ok(context.enumeration(type_id, vidx, &[])?)
                }
                1 => {
                    let pty = raw_type_to_type(schema, variant.payloads[0])
                        .ok_or(ValueError::ForeignSchema)?;
                    let val = decode_value(
                        reader,
                        context,
                        Some(schema),
                        &pty,
                        limits,
                        depth + 1,
                        arg_idx,
                    )?;
                    Ok(context.enumeration(type_id, vidx, &[val])?)
                }
                n => {
                    let pt = reader.read_u8()?;
                    if pt != TAG_LIST {
                        return Err(WireError::Format(format!(
                            "multi-payload variant `{enum_name}::{vname}` expects List({n})"
                        )));
                    }
                    let lcount = reader.read_u32()? as usize;
                    if lcount != n {
                        return Err(WireError::Format(format!(
                            "variant `{enum_name}::{vname}` expects {n} payloads, got {lcount}"
                        )));
                    }
                    let mut payloads = Vec::with_capacity(n);
                    for raw_ty in &variant.payloads {
                        let pty =
                            raw_type_to_type(schema, *raw_ty).ok_or(ValueError::ForeignSchema)?;
                        payloads.push(decode_value(
                            reader,
                            context,
                            Some(schema),
                            &pty,
                            limits,
                            depth + 1,
                            arg_idx,
                        )?);
                    }
                    Ok(context.enumeration(type_id, vidx, &payloads)?)
                }
            }
        }
        other => Err(WireError::Format(format!(
            "expected enum tag for `{enum_name}`, got 0x{other:02x}"
        ))),
    }
}

#[allow(clippy::too_many_arguments)]
fn decode_map(
    reader: &mut Reader<'_>,
    context: &mut ValueContext,
    schema: &Schema,
    type_id: &SchemaTypeId,
    decl: &RawDecl,
    tag: u8,
    limits: &OperationLimits,
    depth: usize,
    arg_idx: usize,
) -> Result<CheckedValue, WireError> {
    let RawDeclKind::Struct(fields) = &decl.kind else {
        return Err(WireError::Value(ValueError::ExpectedTypeMismatch));
    };
    let RawType::List(RawListElement::Named(entry_raw_id)) = fields[0].ty else {
        return Err(WireError::Value(ValueError::ExpectedTypeMismatch));
    };
    let list_id = schema
        .list_type(RawListElement::Named(entry_raw_id))
        .ok_or(ValueError::ForeignSchema)?;
    let entry_type_id = schema
        .type_id(entry_raw_id)
        .ok_or(ValueError::ForeignSchema)?;
    let (key_raw, val_raw) =
        map_entry_types(schema, decl).ok_or(ValueError::ExpectedTypeMismatch)?;
    let key_ty = raw_type_to_type(schema, key_raw).ok_or(ValueError::ForeignSchema)?;
    let val_ty = raw_type_to_type(schema, val_raw).ok_or(ValueError::ForeignSchema)?;

    let count = reader.read_u32()? as usize;
    if count > limits.lists.max_list_elements {
        return Err(WireError::Value(ValueError::ListElementsExceeded));
    }
    let mut entries = Vec::with_capacity(count);
    match tag {
        TAG_MAP => {
            for i in 0..count {
                if i % limits.lists.checkpoint_batch_elements.max(1) == 0 {
                    checkpoint(limits)?;
                }
                let k = decode_value(
                    reader,
                    context,
                    Some(schema),
                    &key_ty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?;
                let v = decode_value(
                    reader,
                    context,
                    Some(schema),
                    &val_ty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?;
                entries.push(context.structure(&entry_type_id, &[k, v])?);
            }
        }
        TAG_STRUCT_NAMED if key_raw == RawType::String => {
            let mut seen: HashSet<&str> = HashSet::with_capacity(count);
            for i in 0..count {
                if i % limits.lists.checkpoint_batch_elements.max(1) == 0 {
                    checkpoint(limits)?;
                }
                let k_str = reader.read_str()?;
                if !seen.insert(k_str) {
                    return Err(WireError::Format(format!(
                        "duplicate string map key `{k_str}`"
                    )));
                }
                let k = context.string(k_str)?;
                let v = decode_value(
                    reader,
                    context,
                    Some(schema),
                    &val_ty,
                    limits,
                    depth + 1,
                    arg_idx,
                )?;
                entries.push(context.structure(&entry_type_id, &[k, v])?);
            }
        }
        other => {
            return Err(WireError::Format(format!(
                "expected Map tag (0x0A) or String-keyed named struct (0x08), got 0x{other:02x}"
            )));
        }
    }
    let list_val = context.list_from_values(&list_id, &entries)?;
    Ok(context.structure(type_id, &[list_val])?)
}

/// Encodes a return `CheckedValue` into a complete `QI_BIN_ABI_V1` OK response frame:
/// `[u8 version=1][u8 status=0][tagged_value]`.
pub fn encode_bin_ok_response(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    ty: &Type,
    value: &CheckedValue,
    limits: &OperationLimits,
) -> Result<Vec<u8>, WireError> {
    let mut out = Vec::with_capacity(128);
    out.push(QI_BIN_VERSION);
    out.push(QI_BIN_OK);
    encode_value(context, schema, ty, value, limits, 0, &mut out)?;
    Ok(out)
}

fn check_out_cap(out: &[u8], extra: usize) -> Result<(), WireError> {
    if out.len().saturating_add(extra) > MAX_WIRE_OUTPUT_BYTES {
        return Err(WireError::Value(ValueError::ArrayRequestBytesExceeded));
    }
    Ok(())
}

fn write_str(out: &mut Vec<u8>, s: &str) -> Result<(), WireError> {
    let b = s.as_bytes();
    check_out_cap(out, 4 + b.len())?;
    out.extend_from_slice(&(b.len() as u32).to_le_bytes());
    out.extend_from_slice(b);
    Ok(())
}

fn encode_value(
    context: &mut ValueContext,
    schema: Option<&Schema>,
    expected: &Type,
    value: &CheckedValue,
    limits: &OperationLimits,
    depth: usize,
    out: &mut Vec<u8>,
) -> Result<(), WireError> {
    checkpoint(limits)?;
    if depth > MAX_WIRE_DEPTH {
        return Err(WireError::Format(format!(
            "output wire nesting depth exceeds {MAX_WIRE_DEPTH}"
        )));
    }
    match expected {
        Type::Unit => {
            check_out_cap(out, 1)?;
            out.push(TAG_UNIT);
            Ok(())
        }
        Type::Bool => {
            check_out_cap(out, 1)?;
            out.push(if context.as_bool(value)? { TAG_TRUE } else { TAG_FALSE });
            Ok(())
        }
        Type::Int => {
            check_out_cap(out, 9)?;
            out.push(TAG_INT);
            out.extend_from_slice(&context.as_int(value)?.to_le_bytes());
            Ok(())
        }
        Type::Float => {
            let f = context.as_float(value)?.get();
            if !f.is_finite() {
                return Err(WireError::NonFiniteFloat { offset: out.len() });
            }
            check_out_cap(out, 9)?;
            out.push(TAG_FLOAT);
            out.extend_from_slice(&f.to_le_bytes());
            Ok(())
        }
        Type::String => {
            let s = context.as_string(value)?;
            check_out_cap(out, 5 + s.len())?;
            out.push(TAG_STRING);
            write_str(out, s)
        }
        Type::BytesView => Err(WireError::Format(
            "BytesView cannot escape as an output over QI_BIN_ABI_V1".into(),
        )),
        Type::OptionInt => match context.as_option_int(value)? {
            None => {
                check_out_cap(out, 1)?;
                out.push(TAG_NONE);
                Ok(())
            }
            Some(v) => {
                check_out_cap(out, 10)?;
                out.push(TAG_SOME);
                out.push(TAG_INT);
                out.extend_from_slice(&v.to_le_bytes());
                Ok(())
            }
        },
        Type::ResultInt => match context.as_result_int(value)? {
            Ok(v) => {
                check_out_cap(out, 1 + 4 + 2 + 4 + 9)?;
                out.push(TAG_ENUM);
                write_str(out, "Ok")?;
                out.extend_from_slice(&1u32.to_le_bytes());
                out.push(TAG_INT);
                out.extend_from_slice(&v.to_le_bytes());
                Ok(())
            }
            Err((msg, _)) => {
                let msg_owned = msg.to_owned();
                check_out_cap(out, 1 + 4 + 3 + 4 + 5 + msg_owned.len())?;
                out.push(TAG_ENUM);
                write_str(out, "Err")?;
                out.extend_from_slice(&1u32.to_le_bytes());
                out.push(TAG_STRING);
                write_str(out, &msg_owned)
            }
        },
        Type::List(list_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            context.validate_type(value, expected)?;
            let elem_raw = schema
                .list_element(list_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            let elem_ty = raw_list_element_to_type(schema, elem_raw)
                .ok_or(ValueError::ForeignSchema)?;
            let len = context.list_length(value)?;
            let count = len.max(0) as usize;
            check_out_cap(out, 5)?;
            out.push(TAG_LIST);
            out.extend_from_slice(&(count as u32).to_le_bytes());
            for i in 0..len {
                if (i as usize) % limits.lists.checkpoint_batch_elements.max(1) == 0 {
                    checkpoint(limits)?;
                }
                let child = context.list_get(value, i)?;
                encode_value(context, Some(schema), &elem_ty, &child, limits, depth + 1, out)?;
            }
            Ok(())
        }
        Type::Function(_) => Err(WireError::Format(
            "Function outputs cannot be serialized over QI_BIN_ABI_V1".into(),
        )),
        Type::Named(type_id) => {
            let schema = schema.ok_or(ValueError::MissingSchema)?;
            context.validate_type(value, expected)?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| ValueError::ForeignSchema)?;
            if is_map_decl_name(&decl.name) {
                let (key_raw, val_raw) =
                    map_entry_types(schema, decl).ok_or(ValueError::ExpectedTypeMismatch)?;
                let key_ty = raw_type_to_type(schema, key_raw).ok_or(ValueError::ForeignSchema)?;
                let val_ty = raw_type_to_type(schema, val_raw).ok_or(ValueError::ForeignSchema)?;
                let list_val = context.field(value, 0)?;
                let len = context.list_length(&list_val)?;
                let count = len.max(0) as usize;
                check_out_cap(out, 5)?;
                out.push(TAG_MAP);
                out.extend_from_slice(&(count as u32).to_le_bytes());
                for i in 0..len {
                    if (i as usize) % limits.lists.checkpoint_batch_elements.max(1) == 0 {
                        checkpoint(limits)?;
                    }
                    let entry = context.list_get(&list_val, i)?;
                    let k = context.field(&entry, 0)?;
                    let v = context.field(&entry, 1)?;
                    encode_value(context, Some(schema), &key_ty, &k, limits, depth + 1, out)?;
                    encode_value(context, Some(schema), &val_ty, &v, limits, depth + 1, out)?;
                }
                return Ok(());
            }
            match &decl.kind {
                RawDeclKind::Struct(fields) => {
                    check_out_cap(out, 5)?;
                    out.push(TAG_STRUCT_NAMED);
                    out.extend_from_slice(&(fields.len() as u32).to_le_bytes());
                    for (idx, field) in fields.iter().enumerate() {
                        write_str(out, &field.name)?;
                        let child = context.field(value, idx)?;
                        let child_ty = raw_type_to_type(schema, field.ty)
                            .ok_or(ValueError::ForeignSchema)?;
                        encode_value(
                            context,
                            Some(schema),
                            &child_ty,
                            &child,
                            limits,
                            depth + 1,
                            out,
                        )?;
                    }
                    Ok(())
                }
                RawDeclKind::Enum(variants) => {
                    let tag_idx = context.variant(value)?;
                    let variant = variants
                        .get(tag_idx)
                        .ok_or(ValueError::VariantOutOfBounds { index: tag_idx })?;
                    check_out_cap(out, 1)?;
                    out.push(TAG_ENUM);
                    write_str(out, &variant.name)?;
                    check_out_cap(out, 4)?;
                    out.extend_from_slice(&(variant.payloads.len() as u32).to_le_bytes());
                    for (pidx, raw_ty) in variant.payloads.iter().enumerate() {
                        let pval = context.payload(value, pidx)?;
                        let pty =
                            raw_type_to_type(schema, *raw_ty).ok_or(ValueError::ForeignSchema)?;
                        encode_value(context, Some(schema), &pty, &pval, limits, depth + 1, out)?;
                    }
                    Ok(())
                }
                RawDeclKind::Function { .. } => Err(WireError::Format(
                    "Function outputs cannot be serialized over QI_BIN_ABI_V1".into(),
                )),
            }
        }
    }
}
