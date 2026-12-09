//! Zero-JSON, `#![forbid(unsafe_code)]` C99 `#[repr(C)]` binary POD codec for
//! high-frequency Qi ⇄ Jin / C / Rust interoperability (`QI_JIN_POD_ABI_V1`).
//!
//! Layout rules (exact match with C99 / Rust `#[repr(C)]` on little-endian x86-64 / AArch64):
//! - `Int` (`int64_t`): 8 bytes, align 8
//! - `Float` (`double`): 8 bytes, align 8 (ingress strictly rejects NaN / Inf via `FiniteFloat`)
//! - `Bool` (`uint8_t`): 1 byte, align 1 (ingress strictly accepts `0` or `1` only)
//! - `Unit`: 0 bytes, align 1
//! - `Struct`: fields laid out in declaration order with natural alignment and zero-filled trailing padding.
//! - Multi-parameter calls pack arguments in declaration order as an anonymous C99 tuple struct.

use std::fmt;

use lyi_hir::{
    schema::{RawDeclKind, RawType, Schema, SchemaTypeId},
    FiniteFloat, Type,
};
use lyi_vm::{CheckedValue, ValueContext, ValueError};

/// Stable C ABI status codes shared by `qi_runtime_invoke_pod`,
/// `qi_runtime_registry_invoke_pod`, and `JinKernelExecV1`.
pub const QI_POD_OK: i32 = 0;
pub const QI_POD_ERR_INVALID_HANDLE: i32 = 1;
pub const QI_POD_ERR_LAYOUT_MISMATCH: i32 = 2;
pub const QI_POD_ERR_INVALID_VALUE: i32 = 3;
pub const QI_POD_ERR_LIMIT_EXCEEDED: i32 = 4;
pub const QI_POD_ERR_CANCELLED: i32 = 5;
pub const QI_POD_ERR_RUNTIME: i32 = 6;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodField {
    pub name: String,
    pub offset: usize,
    pub layout: PodLayout,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PodLayout {
    Unit,
    Int,
    Float,
    Bool,
    Struct {
        name: String,
        type_id: SchemaTypeId,
        size: usize,
        align: usize,
        fields: Vec<PodField>,
    },
}

impl PodLayout {
    pub fn size(&self) -> usize {
        match self {
            PodLayout::Unit => 0,
            PodLayout::Int | PodLayout::Float => 8,
            PodLayout::Bool => 1,
            PodLayout::Struct { size, .. } => *size,
        }
    }

    pub fn align(&self) -> usize {
        match self {
            PodLayout::Unit | PodLayout::Bool => 1,
            PodLayout::Int | PodLayout::Float => 8,
            PodLayout::Struct { align, .. } => *align,
        }
    }
}

/// Complete binary C-ABI input/output layout of a POD-compatible Qi function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PodFunctionLayout {
    pub params: Vec<(usize, PodLayout)>,
    pub in_bytes: usize,
    pub in_align: usize,
    pub ret: PodLayout,
    pub out_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PodError {
    NotPod(String),
    SizeMismatch {
        direction: &'static str,
        expected: usize,
        actual: usize,
    },
    NonFiniteFloat {
        offset: usize,
    },
    InvalidBool {
        offset: usize,
        byte: u8,
    },
    Value(ValueError),
}

impl PodError {
    pub fn abi_status(&self) -> i32 {
        match self {
            PodError::NotPod(_) | PodError::SizeMismatch { .. } => QI_POD_ERR_LAYOUT_MISMATCH,
            PodError::NonFiniteFloat { .. } | PodError::InvalidBool { .. } => {
                QI_POD_ERR_INVALID_VALUE
            }
            PodError::Value(ValueError::Cancelled) => QI_POD_ERR_CANCELLED,
            PodError::Value(
                ValueError::DeadlineExceeded
                | ValueError::LimitExceeded { .. }
                | ValueError::ListElementsExceeded
                | ValueError::ArrayRequestBytesExceeded,
            ) => QI_POD_ERR_LIMIT_EXCEEDED,
            PodError::Value(_) => QI_POD_ERR_RUNTIME,
        }
    }
}

impl fmt::Display for PodError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PodError::NotPod(msg) => write!(f, "non-POD layout: {msg}"),
            PodError::SizeMismatch {
                direction,
                expected,
                actual,
            } => write!(
                f,
                "POD {direction} buffer size mismatch: expected {expected} byte(s), got {actual}"
            ),
            PodError::NonFiniteFloat { offset } => {
                write!(f, "non-finite Float (NaN/Inf) in POD buffer at byte offset {offset}")
            }
            PodError::InvalidBool { offset, byte } => {
                write!(f, "invalid Bool byte 0x{byte:02x} in POD buffer at byte offset {offset} (expected 0 or 1)")
            }
            PodError::Value(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for PodError {}

impl From<ValueError> for PodError {
    fn from(err: ValueError) -> Self {
        PodError::Value(err)
    }
}

fn align_up(offset: usize, align: usize) -> Result<usize, PodError> {
    let rem = offset % align;
    if rem == 0 {
        Ok(offset)
    } else {
        offset
            .checked_add(align - rem)
            .ok_or_else(|| PodError::NotPod("layout byte offset overflow".to_owned()))
    }
}

/// Computes the C99 `#[repr(C)]` POD layout of a single `lyi_hir::Type`.
pub fn layout_for_type(
    schema: Option<&Schema>,
    ty: &Type,
    depth: usize,
) -> Result<PodLayout, PodError> {
    if depth > 32 {
        return Err(PodError::NotPod("POD struct nesting exceeds 32".to_owned()));
    }
    match ty {
        Type::Unit => Ok(PodLayout::Unit),
        Type::Int => Ok(PodLayout::Int),
        Type::Float => Ok(PodLayout::Float),
        Type::Bool => Ok(PodLayout::Bool),
        Type::Named(type_id) => {
            let schema = schema
                .ok_or_else(|| PodError::NotPod("missing schema for named POD type".to_owned()))?;
            let decl = schema
                .declaration(type_id)
                .map_err(|_| PodError::NotPod("unknown schema type id".to_owned()))?;
            let RawDeclKind::Struct(fields) = &decl.kind else {
                return Err(PodError::NotPod(format!(
                    "type `{}` is not a struct",
                    decl.name
                )));
            };
            let mut offset = 0usize;
            let mut max_align = 1usize;
            let mut pod_fields = Vec::with_capacity(fields.len());
            for field in fields {
                let field_ty = match field.ty {
                    RawType::Int => Type::Int,
                    RawType::Float => Type::Float,
                    RawType::Bool => Type::Bool,
                    RawType::Named(nested_raw) => {
                        let nested_id = schema.type_id(nested_raw).ok_or_else(|| {
                            PodError::NotPod(format!("unresolved nested type id {nested_raw}"))
                        })?;
                        Type::Named(nested_id)
                    }
                    other => {
                        return Err(PodError::NotPod(format!(
                            "field `{}.{}` has non-POD type `{other:?}`",
                            decl.name, field.name
                        )));
                    }
                };
                let f_layout = layout_for_type(Some(schema), &field_ty, depth + 1)?;
                let f_align = f_layout.align();
                let f_size = f_layout.size();
                offset = align_up(offset, f_align)?;
                pod_fields.push(PodField {
                    name: field.name.clone(),
                    offset,
                    layout: f_layout,
                });
                offset = offset
                    .checked_add(f_size)
                    .ok_or_else(|| PodError::NotPod("struct byte size overflow".to_owned()))?;
                max_align = max_align.max(f_align);
            }
            let total_size = align_up(offset, max_align)?;
            Ok(PodLayout::Struct {
                name: decl.name.clone(),
                type_id: type_id.clone(),
                size: total_size,
                align: max_align,
                fields: pod_fields,
            })
        }
        other => Err(PodError::NotPod(format!(
            "type `{other:?}` is not a fixed-layout POD type"
        ))),
    }
}

/// Computes the exact binary POD input & output layout of a function signature.
pub fn layout_for_function(
    schema: Option<&Schema>,
    param_types: &[Type],
    return_type: &Type,
) -> Result<PodFunctionLayout, PodError> {
    let mut offset = 0usize;
    let mut max_align = 1usize;
    let mut params = Vec::with_capacity(param_types.len());
    for ty in param_types {
        let layout = layout_for_type(schema, ty, 0)?;
        let align = layout.align();
        let size = layout.size();
        offset = align_up(offset, align)?;
        params.push((offset, layout));
        offset = offset
            .checked_add(size)
            .ok_or_else(|| PodError::NotPod("parameter block size overflow".to_owned()))?;
        max_align = max_align.max(align);
    }
    let in_bytes = if params.is_empty() {
        0
    } else {
        align_up(offset, max_align)?
    };
    let ret = layout_for_type(schema, return_type, 0)?;
    let out_bytes = ret.size();
    Ok(PodFunctionLayout {
        params,
        in_bytes,
        in_align: max_align,
        ret,
        out_bytes,
    })
}

/// Decodes raw C99 little-endian POD argument bytes directly into `CheckedValue`s.
pub fn encode_pod_args(
    ctx: &mut ValueContext,
    layout: &PodFunctionLayout,
    in_bytes: &[u8],
) -> Result<Vec<CheckedValue>, PodError> {
    if in_bytes.len() != layout.in_bytes {
        return Err(PodError::SizeMismatch {
            direction: "input",
            expected: layout.in_bytes,
            actual: in_bytes.len(),
        });
    }
    let mut out = Vec::with_capacity(layout.params.len());
    for (offset, p_layout) in &layout.params {
        out.push(encode_pod_value(ctx, p_layout, in_bytes, *offset)?);
    }
    Ok(out)
}

fn encode_pod_value(
    ctx: &mut ValueContext,
    layout: &PodLayout,
    buf: &[u8],
    base: usize,
) -> Result<CheckedValue, PodError> {
    match layout {
        PodLayout::Unit => Err(PodError::NotPod("Unit cannot be a POD input value".to_owned())),
        PodLayout::Int => {
            let bytes: [u8; 8] = buf[base..base + 8].try_into().unwrap();
            Ok(ctx.integer(i64::from_le_bytes(bytes))?)
        }
        PodLayout::Float => {
            let bytes: [u8; 8] = buf[base..base + 8].try_into().unwrap();
            let raw = f64::from_le_bytes(bytes);
            let finite = FiniteFloat::new(raw).map_err(|_| PodError::NonFiniteFloat {
                offset: base,
            })?;
            Ok(ctx.float(finite)?)
        }
        PodLayout::Bool => {
            let byte = buf[base];
            match byte {
                0 => Ok(ctx.boolean(false)?),
                1 => Ok(ctx.boolean(true)?),
                other => Err(PodError::InvalidBool {
                    offset: base,
                    byte: other,
                }),
            }
        }
        PodLayout::Struct {
            type_id, fields, ..
        } => {
            let mut values = Vec::with_capacity(fields.len());
            for field in fields {
                values.push(encode_pod_value(ctx, &field.layout, buf, base + field.offset)?);
            }
            Ok(ctx.structure(type_id, &values)?)
        }
    }
}

/// Encodes a Qi return `CheckedValue` directly into caller-provided `out_buf`
/// (zero-filling padding bytes for deterministic hashing & replay).
pub fn decode_pod_return(
    ctx: &mut ValueContext,
    layout: &PodLayout,
    value: Option<&CheckedValue>,
    out_buf: &mut [u8],
) -> Result<usize, PodError> {
    let needed = layout.size();
    if out_buf.len() < needed {
        return Err(PodError::SizeMismatch {
            direction: "output",
            expected: needed,
            actual: out_buf.len(),
        });
    }
    if needed == 0 {
        return Ok(0);
    }
    out_buf[..needed].fill(0);
    let val = value.ok_or_else(|| PodError::NotPod("missing return value for POD output".to_owned()))?;
    decode_pod_value(ctx, layout, val, &mut out_buf[..needed], 0)?;
    Ok(needed)
}

fn decode_pod_value(
    ctx: &mut ValueContext,
    layout: &PodLayout,
    value: &CheckedValue,
    buf: &mut [u8],
    base: usize,
) -> Result<(), PodError> {
    match layout {
        PodLayout::Unit => Ok(()),
        PodLayout::Int => {
            let n = ctx.as_int(value)?;
            buf[base..base + 8].copy_from_slice(&n.to_le_bytes());
            Ok(())
        }
        PodLayout::Float => {
            let f = ctx.as_float(value)?.get();
            buf[base..base + 8].copy_from_slice(&f.to_le_bytes());
            Ok(())
        }
        PodLayout::Bool => {
            let b = ctx.as_bool(value)?;
            buf[base] = u8::from(b);
            Ok(())
        }
        PodLayout::Struct { fields, .. } => {
            for (idx, field) in fields.iter().enumerate() {
                let member = ctx.field(value, idx)?;
                decode_pod_value(ctx, &field.layout, &member, buf, base + field.offset)?;
            }
            Ok(())
        }
    }
}
