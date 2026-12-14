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
    ViewCountMismatch {
        expected: usize,
        actual: usize,
    },
    InvalidView {
        index: usize,
        reason: &'static str,
    },
    ViewLengthExceeded {
        index: usize,
        len: usize,
        max_bytes: usize,
    },
    Value(ValueError),
}

impl PodError {
    pub fn abi_status(&self) -> i32 {
        match self {
            PodError::NotPod(_)
            | PodError::SizeMismatch { .. }
            | PodError::ViewCountMismatch { .. } => QI_POD_ERR_LAYOUT_MISMATCH,
            PodError::NonFiniteFloat { .. }
            | PodError::InvalidBool { .. }
            | PodError::InvalidView { .. } => QI_POD_ERR_INVALID_VALUE,
            PodError::ViewLengthExceeded { .. } => QI_POD_ERR_LIMIT_EXCEEDED,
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
            PodError::ViewCountMismatch { expected, actual } => {
                write!(f, "BytesView argument count mismatch: expected {expected}, got {actual}")
            }
            PodError::InvalidView { index, reason } => {
                write!(f, "invalid BytesView at index {index}: {reason}")
            }
            PodError::ViewLengthExceeded {
                index,
                len,
                max_bytes,
            } => {
                write!(
                    f,
                    "BytesView at index {index} length {len} exceeds max_view_bytes limit {max_bytes}"
                )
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

/// One parameter slot in a mixed Read-Only `BytesView`/`String` + POD function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViewPodParam {
    Pod { offset: usize, layout: PodLayout },
    View { index: usize, is_raw_bytes: bool },
}

/// Complete binary C-ABI layout for a read-only View + POD Qi function.
/// Return value is strictly pure POD/scalar (non-escaping!).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewPodFunctionLayout {
    pub params: Vec<ViewPodParam>,
    pub pod_in_bytes: usize,
    pub view_count: usize,
    pub ret: PodLayout,
    pub out_bytes: usize,
}

/// Computes the binary layout of a function accepting any mix of POD structs/scalars
/// and read-only `String`/`BytesView` parameters, returning a non-escaping POD/scalar.
pub fn function_view_pod_layout(
    schema: Option<&Schema>,
    param_types: &[Type],
    return_type: &Type,
) -> Result<ViewPodFunctionLayout, PodError> {
    let mut params = Vec::with_capacity(param_types.len());
    let mut pod_off = 0usize;
    let mut max_align = 1usize;
    let mut view_idx = 0usize;
    for ty in param_types {
        if matches!(ty, Type::String | Type::BytesView) {
            params.push(ViewPodParam::View {
                index: view_idx,
                is_raw_bytes: matches!(ty, Type::BytesView),
            });
            view_idx += 1;
            continue;
        }
        let layout = layout_for_type(schema, ty, 0)?;
        let align = layout.align();
        let size = layout.size();
        pod_off = align_up(pod_off, align)?;
        params.push(ViewPodParam::Pod {
            offset: pod_off,
            layout,
        });
        pod_off = pod_off
            .checked_add(size)
            .ok_or_else(|| PodError::NotPod("parameter block size overflow".to_owned()))?;
        max_align = max_align.max(align);
    }
    let pod_in_bytes = if pod_off == 0 {
        0
    } else {
        align_up(pod_off, max_align)?
    };
    let ret = layout_for_type(schema, return_type, 0)?;
    let out_bytes = ret.size();
    Ok(ViewPodFunctionLayout {
        params,
        pod_in_bytes,
        view_count: view_idx,
        ret,
        out_bytes,
    })
}

/// Encodes mixed POD bytes + read-only byte slices into `CheckedValue`s for the
/// zero-`unsafe` `lyi_vm` fallback path (100% parity with W^X JIT).
pub fn encode_view_pod_args(
    ctx: &mut ValueContext,
    layout: &ViewPodFunctionLayout,
    pod_in_bytes: &[u8],
    views: &[&[u8]],
    max_view_bytes: usize,
) -> Result<Vec<CheckedValue>, PodError> {
    if pod_in_bytes.len() != layout.pod_in_bytes {
        return Err(PodError::SizeMismatch {
            direction: "input",
            expected: layout.pod_in_bytes,
            actual: pod_in_bytes.len(),
        });
    }
    if views.len() != layout.view_count {
        return Err(PodError::ViewCountMismatch {
            expected: layout.view_count,
            actual: views.len(),
        });
    }
    let limit = if max_view_bytes == 0 {
        qi_jit::DEFAULT_MAX_VIEW_BYTES
    } else {
        max_view_bytes
    };
    for (idx, v) in views.iter().enumerate() {
        if v.len() > limit {
            return Err(PodError::ViewLengthExceeded {
                index: idx,
                len: v.len(),
                max_bytes: limit,
            });
        }
    }
    let mut out = Vec::with_capacity(layout.params.len());
    for param in &layout.params {
        match param {
            ViewPodParam::Pod {
                offset,
                layout: pl,
            } => out.push(encode_pod_value(ctx, pl, pod_in_bytes, *offset)?),
            ViewPodParam::View {
                index,
                is_raw_bytes,
            } => {
                if *is_raw_bytes {
                    out.push(ctx.bytes_view(views[*index])?);
                } else {
                    let text = std::str::from_utf8(views[*index]).map_err(|_| {
                        PodError::InvalidView {
                            index: *index,
                            reason: "String view is not valid UTF-8 for VM fallback",
                        }
                    })?;
                    out.push(ctx.string(text)?);
                }
            }
        }
    }
    Ok(out)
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

// ============================================================================
// Canonical Qi <-> Jin v30.1 Shared Zero-JSON Binary POD Contracts
// ============================================================================

/// Little-endian ASCII `"JTP1"` (`0x3150544A` = `827348042`).
pub const JTP1_MAGIC: u32 = 0x3150_544A;
pub const JTP1_VERSION: u16 = 1;

pub const JTP1_DTYPE_F64: u8 = 1;
pub const JTP1_DTYPE_F32: u8 = 2;
pub const JTP1_DTYPE_F16: u8 = 3;
pub const JTP1_DTYPE_BF16: u8 = 4;
pub const JTP1_DTYPE_FP8_E4M3: u8 = 5;
pub const JTP1_DTYPE_I64: u8 = 6;
pub const JTP1_DTYPE_I32: u8 = 7;
pub const JTP1_DTYPE_I8: u8 = 8;
pub const JTP1_DTYPE_U8: u8 = 9;
pub const JTP1_DTYPE_Q8_64: u8 = 10;
pub const JTP1_DTYPE_Q4_0: u8 = 11;
pub const JTP1_DTYPE_Q2_32: u8 = 12;
pub const JTP1_DTYPE_BITNET_158: u8 = 13;
pub const JTP1_DTYPE_PGA3D_MOTOR: u8 = 14;
pub const JTP1_DTYPE_BALL_F64: u8 = 15;

pub const JTP1_DEV_CPU_FLAT: u8 = 0;
pub const JTP1_DEV_CPU_RESIDENT: u8 = 1;
pub const JTP1_DEV_CPU_PINNED: u8 = 2;
pub const JTP1_DEV_CUDA_VRAM: u8 = 3;
pub const JTP1_DEV_VULKAN_VRAM: u8 = 4;
pub const JTP1_DEV_METAL_SHARED: u8 = 5;

pub const JTP1_FLAG_CONTIGUOUS: u16 = 1;
pub const JTP1_FLAG_QUANT_BLOCK: u16 = 2;
pub const JTP1_FLAG_READONLY: u16 = 4;
pub const JTP1_FLAG_HAS_CRC32: u16 = 8;

/// Little-endian ASCII `"SGP1"` (`0x31504753` = `827344723`).
pub const SGP1_MAGIC: u32 = 0x3150_4753;
pub const SGP1_VERSION: u16 = 1;

pub const SNAP_REASON_OK: i64 = 0;
pub const SNAP_REASON_MISSING_LICENSE: i64 = 1;
pub const SNAP_REASON_MONOLITH_LINES: i64 = 2;
pub const SNAP_REASON_TOO_MANY_LARGE_ARTIFACTS: i64 = 3;
pub const SNAP_REASON_TOTAL_LARGE_MB_EXCEEDED: i64 = 4;
pub const SNAP_REASON_BAD_MAGIC: i64 = 5;

/// Canonical 128-byte (16 x `i64`, 0 padding holes) zero-copy JTP-1 tensor descriptor
/// matching Qi `qi_std.jin_abi.TensorView128`, Jin v30.1 `jin_tensor_pod.lyi`, and C99 `QiTensorView128`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TensorView128 {
    pub magic_ver_flags: i64,
    pub dtype_ndim_dev: i64,
    pub data_ref: i64,
    pub byte_len: i64,
    pub shape_0: i64,
    pub shape_1: i64,
    pub shape_2: i64,
    pub shape_3: i64,
    pub stride_0: i64,
    pub stride_1: i64,
    pub stride_2: i64,
    pub stride_3: i64,
    pub scale_ref: i64,
    pub aux_ref: i64,
    pub epoch_gen: i64,
    pub meta_hash: i64,
}

/// Canonical 64-byte (8 x `i64`, 0 padding holes) binary input POD for `jin snap --guard-qi-dll`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SnapGuardPod64 {
    pub magic_ver: i64,
    pub has_license: i64,
    pub src_files: i64,
    pub changed_files: i64,
    pub large_artifacts: i64,
    pub src_bytes: i64,
    pub max_file_lines: i64,
    pub total_large_mb: i64,
}

/// Canonical 32-byte (4 x `i64`, 0 padding holes) binary decision POD returned by `guard_snap`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SnapGuardDecision32 {
    pub allowed: i64,
    pub reason_code: i64,
    pub max_lines_seen: i64,
    pub policy_ver: i64,
}

/// Canonical 64-byte (8 x `f64`, 0 padding holes) 3D Projective Geometric Algebra
/// `Cl(3,0,1)` rigid-body Motor matching Jin v30.1 `stdlib/pga3d.lyi` (`DTYPE_PGA3D_MOTOR = 14`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Motor64 {
    pub s: f64,
    pub qx: f64,
    pub qy: f64,
    pub qz: f64,
    pub dx: f64,
    pub dy: f64,
    pub dz: f64,
    pub dp: f64,
}

/// Canonical 16-byte (2 x `f64`, 0 padding holes) certified IEEE-754 Ball Arithmetic
/// element `[mid +/- rad]` matching Jin v30.1 `stdlib/ball_linalg.lyi` (`DTYPE_BALL_F64 = 15`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BallF64 {
    pub mid: f64,
    pub rad: f64,
}

// Compile-time ABI layout & zero-padding-hole proofs.
const _: () = {
    assert!(std::mem::size_of::<TensorView128>() == 128);
    assert!(std::mem::align_of::<TensorView128>() == 8);
    assert!(std::mem::offset_of!(TensorView128, magic_ver_flags) == 0);
    assert!(std::mem::offset_of!(TensorView128, dtype_ndim_dev) == 8);
    assert!(std::mem::offset_of!(TensorView128, data_ref) == 16);
    assert!(std::mem::offset_of!(TensorView128, byte_len) == 24);
    assert!(std::mem::offset_of!(TensorView128, shape_0) == 32);
    assert!(std::mem::offset_of!(TensorView128, stride_0) == 64);
    assert!(std::mem::offset_of!(TensorView128, scale_ref) == 96);
    assert!(std::mem::offset_of!(TensorView128, aux_ref) == 104);
    assert!(std::mem::offset_of!(TensorView128, epoch_gen) == 112);
    assert!(std::mem::offset_of!(TensorView128, meta_hash) == 120);

    assert!(std::mem::size_of::<SnapGuardPod64>() == 64);
    assert!(std::mem::align_of::<SnapGuardPod64>() == 8);
    assert!(std::mem::offset_of!(SnapGuardPod64, magic_ver) == 0);
    assert!(std::mem::offset_of!(SnapGuardPod64, has_license) == 8);
    assert!(std::mem::offset_of!(SnapGuardPod64, max_file_lines) == 48);
    assert!(std::mem::offset_of!(SnapGuardPod64, total_large_mb) == 56);

    assert!(std::mem::size_of::<SnapGuardDecision32>() == 32);
    assert!(std::mem::align_of::<SnapGuardDecision32>() == 8);
    assert!(std::mem::offset_of!(SnapGuardDecision32, allowed) == 0);
    assert!(std::mem::offset_of!(SnapGuardDecision32, reason_code) == 8);
    assert!(std::mem::offset_of!(SnapGuardDecision32, max_lines_seen) == 16);
    assert!(std::mem::offset_of!(SnapGuardDecision32, policy_ver) == 24);

    assert!(std::mem::size_of::<Motor64>() == 64);
    assert!(std::mem::align_of::<Motor64>() == 8);
    assert!(std::mem::offset_of!(Motor64, s) == 0);
    assert!(std::mem::offset_of!(Motor64, qx) == 8);
    assert!(std::mem::offset_of!(Motor64, qy) == 16);
    assert!(std::mem::offset_of!(Motor64, qz) == 24);
    assert!(std::mem::offset_of!(Motor64, dx) == 32);
    assert!(std::mem::offset_of!(Motor64, dy) == 40);
    assert!(std::mem::offset_of!(Motor64, dz) == 48);
    assert!(std::mem::offset_of!(Motor64, dp) == 56);

    assert!(std::mem::size_of::<BallF64>() == 16);
    assert!(std::mem::align_of::<BallF64>() == 8);
    assert!(std::mem::offset_of!(BallF64, mid) == 0);
    assert!(std::mem::offset_of!(BallF64, rad) == 8);

    assert!(std::mem::size_of::<MachineProfileFrame128>() == 128);
    assert!(std::mem::align_of::<MachineProfileFrame128>() == 8);
    assert!(std::mem::offset_of!(MachineProfileFrame128, magic_ver) == 0);
    assert!(std::mem::offset_of!(MachineProfileFrame128, logical_cores) == 8);
    assert!(std::mem::offset_of!(MachineProfileFrame128, physical_cores) == 16);
    assert!(std::mem::offset_of!(MachineProfileFrame128, cuda_devices) == 56);
    assert!(std::mem::offset_of!(MachineProfileFrame128, cuda_vram_mb) == 64);
    assert!(std::mem::offset_of!(MachineProfileFrame128, cold_free_gb) == 120);
};

pub const MP10_MAGIC: u32 = 0x3031_504D; // "MP10" LE
pub const MP10_VERSION: u16 = 1;
pub const MP10_BUS_UNKNOWN: i64 = 0;
pub const MP10_BUS_USB: i64 = 7;
pub const MP10_BUS_RAID: i64 = 8;
pub const MP10_BUS_SAS: i64 = 10;
pub const MP10_BUS_SATA: i64 = 11;
pub const MP10_BUS_VIRTUAL: i64 = 14;
pub const MP10_BUS_NVME: i64 = 17;

/// Canonical 128-byte hardware profile matching Jin `stdlib/machine_auto_profile.lyi`
/// (`MachineProfilePod128`) and Qi `qi_std.jin_abi.MachineProfileFrame`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MachineProfileFrame128 {
    pub magic_ver: i64,
    pub logical_cores: i64,
    pub physical_cores: i64,
    pub l3_groups: i64,
    pub l3_size_bytes: i64,
    pub ram_total_mb: i64,
    pub ram_avail_mb: i64,
    pub cuda_devices: i64,
    pub cuda_vram_mb: i64,
    pub has_vulkan: i64,
    pub volume_count: i64,
    pub hot_vol_idx: i64,
    pub hot_vol_bus: i64,
    pub hot_free_gb: i64,
    pub cold_vol_idx: i64,
    pub cold_free_gb: i64,
}

impl MachineProfileFrame128 {
    #[inline]
    pub const fn pack_magic_ver(version: u16) -> i64 {
        ((MP10_MAGIC as u64) | ((version as u64) << 32)) as i64
    }

    pub fn to_pod_bytes(&self) -> [u8; 128] {
        let mut out = [0u8; 128];
        put_i64_le(&mut out, 0, self.magic_ver);
        put_i64_le(&mut out, 8, self.logical_cores);
        put_i64_le(&mut out, 16, self.physical_cores);
        put_i64_le(&mut out, 24, self.l3_groups);
        put_i64_le(&mut out, 32, self.l3_size_bytes);
        put_i64_le(&mut out, 40, self.ram_total_mb);
        put_i64_le(&mut out, 48, self.ram_avail_mb);
        put_i64_le(&mut out, 56, self.cuda_devices);
        put_i64_le(&mut out, 64, self.cuda_vram_mb);
        put_i64_le(&mut out, 72, self.has_vulkan);
        put_i64_le(&mut out, 80, self.volume_count);
        put_i64_le(&mut out, 88, self.hot_vol_idx);
        put_i64_le(&mut out, 96, self.hot_vol_bus);
        put_i64_le(&mut out, 104, self.hot_free_gb);
        put_i64_le(&mut out, 112, self.cold_vol_idx);
        put_i64_le(&mut out, 120, self.cold_free_gb);
        out
    }

    pub fn from_pod_bytes(buf: &[u8]) -> Result<Self, PodError> {
        if buf.len() != 128 {
            return Err(PodError::SizeMismatch {
                direction: "input",
                expected: 128,
                actual: buf.len(),
            });
        }
        Ok(Self {
            magic_ver: get_i64_le(buf, 0),
            logical_cores: get_i64_le(buf, 8),
            physical_cores: get_i64_le(buf, 16),
            l3_groups: get_i64_le(buf, 24),
            l3_size_bytes: get_i64_le(buf, 32),
            ram_total_mb: get_i64_le(buf, 40),
            ram_avail_mb: get_i64_le(buf, 48),
            cuda_devices: get_i64_le(buf, 56),
            cuda_vram_mb: get_i64_le(buf, 64),
            has_vulkan: get_i64_le(buf, 72),
            volume_count: get_i64_le(buf, 80),
            hot_vol_idx: get_i64_le(buf, 88),
            hot_vol_bus: get_i64_le(buf, 96),
            hot_free_gb: get_i64_le(buf, 104),
            cold_vol_idx: get_i64_le(buf, 112),
            cold_free_gb: get_i64_le(buf, 120),
        })
    }
}

#[inline]
fn put_f64_le(buf: &mut [u8], off: usize, v: f64) -> Result<(), PodError> {
    if !v.is_finite() {
        return Err(PodError::NonFiniteFloat { offset: off });
    }
    buf[off..off + 8].copy_from_slice(&v.to_bits().to_le_bytes());
    Ok(())
}

#[inline]
fn get_f64_le(buf: &[u8], off: usize) -> Result<f64, PodError> {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[off..off + 8]);
    let v = f64::from_bits(u64::from_le_bytes(b));
    if !v.is_finite() {
        return Err(PodError::NonFiniteFloat { offset: off });
    }
    Ok(v)
}

#[inline]
fn put_i64_le(buf: &mut [u8], off: usize, v: i64) {
    buf[off..off + 8].copy_from_slice(&v.to_le_bytes());
}

#[inline]
fn get_i64_le(buf: &[u8], off: usize) -> i64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&buf[off..off + 8]);
    i64::from_le_bytes(b)
}

impl TensorView128 {
    #[inline]
    pub const fn pack_magic_ver_flags(version: u16, flags: u16) -> i64 {
        ((JTP1_MAGIC as u64) | ((version as u64) << 32) | ((flags as u64) << 48)) as i64
    }

    #[inline]
    pub const fn pack_dtype_ndim_dev(
        dtype: u8,
        ndim: u8,
        device: u8,
        align_log2: u8,
        crc32: u32,
    ) -> i64 {
        ((dtype as u64)
            | ((ndim as u64) << 8)
            | ((device as u64) << 16)
            | ((align_log2 as u64) << 24)
            | ((crc32 as u64) << 32)) as i64
    }

    #[inline]
    pub const fn magic(&self) -> u32 {
        (self.magic_ver_flags as u64 & 0xFFFF_FFFF) as u32
    }
    #[inline]
    pub const fn version(&self) -> u16 {
        (((self.magic_ver_flags as u64) >> 32) & 0xFFFF) as u16
    }
    #[inline]
    pub const fn flags(&self) -> u16 {
        (((self.magic_ver_flags as u64) >> 48) & 0xFFFF) as u16
    }
    #[inline]
    pub const fn dtype(&self) -> u8 {
        (self.dtype_ndim_dev as u64 & 0xFF) as u8
    }
    #[inline]
    pub const fn ndim(&self) -> u8 {
        (((self.dtype_ndim_dev as u64) >> 8) & 0xFF) as u8
    }
    #[inline]
    pub const fn device(&self) -> u8 {
        (((self.dtype_ndim_dev as u64) >> 16) & 0xFF) as u8
    }
    #[inline]
    pub const fn align_log2(&self) -> u8 {
        (((self.dtype_ndim_dev as u64) >> 24) & 0xFF) as u8
    }
    #[inline]
    pub const fn crc32(&self) -> u32 {
        (((self.dtype_ndim_dev as u64) >> 32) & 0xFFFF_FFFF) as u32
    }

    /// O(1) structural validation matching `qi_std.jin_abi.validate_tensor_view`.
    /// Returns `0` when valid, or `-1`/`-2`/`-3` matching the Qi/Jin contract.
    pub fn validate(&self, flat_backing_len: usize) -> i32 {
        if self.magic() != JTP1_MAGIC || self.version() != JTP1_VERSION {
            return -1;
        }
        let dt = self.dtype();
        let nd = self.ndim();
        let dev = self.device();
        let al2 = self.align_log2();
        if !(JTP1_DTYPE_F64..=JTP1_DTYPE_BALL_F64).contains(&dt)
            || !(1..=4).contains(&nd)
            || dev > JTP1_DEV_METAL_SHARED
            || !(3..=12).contains(&al2)
        {
            return -2;
        }
        if self.shape_0 <= 0 || self.byte_len <= 0 {
            return -3;
        }
        if nd >= 2 && self.shape_1 <= 0 {
            return -3;
        }
        if dev == JTP1_DEV_CPU_FLAT {
            let mask = (1i64 << al2) - 1;
            if self.data_ref < 0 || (self.data_ref & mask) != 0 {
                return -2;
            }
            if flat_backing_len > 0 {
                let end = self.data_ref.saturating_add(self.byte_len);
                if end < 0 || (end as usize) > flat_backing_len {
                    return -3;
                }
            }
        }
        0
    }

    /// Safe zero-`unsafe` serialization to exact 128 little-endian POD bytes.
    pub fn to_pod_bytes(&self) -> [u8; 128] {
        let mut out = [0u8; 128];
        put_i64_le(&mut out, 0, self.magic_ver_flags);
        put_i64_le(&mut out, 8, self.dtype_ndim_dev);
        put_i64_le(&mut out, 16, self.data_ref);
        put_i64_le(&mut out, 24, self.byte_len);
        put_i64_le(&mut out, 32, self.shape_0);
        put_i64_le(&mut out, 40, self.shape_1);
        put_i64_le(&mut out, 48, self.shape_2);
        put_i64_le(&mut out, 56, self.shape_3);
        put_i64_le(&mut out, 64, self.stride_0);
        put_i64_le(&mut out, 72, self.stride_1);
        put_i64_le(&mut out, 80, self.stride_2);
        put_i64_le(&mut out, 88, self.stride_3);
        put_i64_le(&mut out, 96, self.scale_ref);
        put_i64_le(&mut out, 104, self.aux_ref);
        put_i64_le(&mut out, 112, self.epoch_gen);
        put_i64_le(&mut out, 120, self.meta_hash);
        out
    }

    /// Safe zero-`unsafe` deserialization from exact 128 little-endian POD bytes.
    pub fn from_pod_bytes(buf: &[u8]) -> Result<Self, PodError> {
        if buf.len() != 128 {
            return Err(PodError::SizeMismatch {
                direction: "input",
                expected: 128,
                actual: buf.len(),
            });
        }
        Ok(Self {
            magic_ver_flags: get_i64_le(buf, 0),
            dtype_ndim_dev: get_i64_le(buf, 8),
            data_ref: get_i64_le(buf, 16),
            byte_len: get_i64_le(buf, 24),
            shape_0: get_i64_le(buf, 32),
            shape_1: get_i64_le(buf, 40),
            shape_2: get_i64_le(buf, 48),
            shape_3: get_i64_le(buf, 56),
            stride_0: get_i64_le(buf, 64),
            stride_1: get_i64_le(buf, 72),
            stride_2: get_i64_le(buf, 80),
            stride_3: get_i64_le(buf, 88),
            scale_ref: get_i64_le(buf, 96),
            aux_ref: get_i64_le(buf, 104),
            epoch_gen: get_i64_le(buf, 112),
            meta_hash: get_i64_le(buf, 120),
        })
    }
}

impl SnapGuardPod64 {
    #[inline]
    pub const fn pack_magic_ver(version: u16) -> i64 {
        ((SGP1_MAGIC as u64) | ((version as u64) << 32)) as i64
    }

    pub fn to_pod_bytes(&self) -> [u8; 64] {
        let mut out = [0u8; 64];
        put_i64_le(&mut out, 0, self.magic_ver);
        put_i64_le(&mut out, 8, self.has_license);
        put_i64_le(&mut out, 16, self.src_files);
        put_i64_le(&mut out, 24, self.changed_files);
        put_i64_le(&mut out, 32, self.large_artifacts);
        put_i64_le(&mut out, 40, self.src_bytes);
        put_i64_le(&mut out, 48, self.max_file_lines);
        put_i64_le(&mut out, 56, self.total_large_mb);
        out
    }

    pub fn from_pod_bytes(buf: &[u8]) -> Result<Self, PodError> {
        if buf.len() != 64 {
            return Err(PodError::SizeMismatch {
                direction: "input",
                expected: 64,
                actual: buf.len(),
            });
        }
        Ok(Self {
            magic_ver: get_i64_le(buf, 0),
            has_license: get_i64_le(buf, 8),
            src_files: get_i64_le(buf, 16),
            changed_files: get_i64_le(buf, 24),
            large_artifacts: get_i64_le(buf, 32),
            src_bytes: get_i64_le(buf, 40),
            max_file_lines: get_i64_le(buf, 48),
            total_large_mb: get_i64_le(buf, 56),
        })
    }
}

impl SnapGuardDecision32 {
    pub fn to_pod_bytes(&self) -> [u8; 32] {
        let mut out = [0u8; 32];
        put_i64_le(&mut out, 0, self.allowed);
        put_i64_le(&mut out, 8, self.reason_code);
        put_i64_le(&mut out, 16, self.max_lines_seen);
        put_i64_le(&mut out, 24, self.policy_ver);
        out
    }

    pub fn from_pod_bytes(buf: &[u8]) -> Result<Self, PodError> {
        if buf.len() != 32 {
            return Err(PodError::SizeMismatch {
                direction: "output",
                expected: 32,
                actual: buf.len(),
            });
        }
        Ok(Self {
            allowed: get_i64_le(buf, 0),
            reason_code: get_i64_le(buf, 8),
            max_lines_seen: get_i64_le(buf, 16),
            policy_ver: get_i64_le(buf, 24),
        })
    }
}

impl Motor64 {
    pub const fn identity() -> Self {
        Self {
            s: 1.0,
            qx: 0.0,
            qy: 0.0,
            qz: 0.0,
            dx: 0.0,
            dy: 0.0,
            dz: 0.0,
            dp: 0.0,
        }
    }

    pub fn to_pod_bytes(&self) -> Result<[u8; 64], PodError> {
        let mut out = [0u8; 64];
        put_f64_le(&mut out, 0, self.s)?;
        put_f64_le(&mut out, 8, self.qx)?;
        put_f64_le(&mut out, 16, self.qy)?;
        put_f64_le(&mut out, 24, self.qz)?;
        put_f64_le(&mut out, 32, self.dx)?;
        put_f64_le(&mut out, 40, self.dy)?;
        put_f64_le(&mut out, 48, self.dz)?;
        put_f64_le(&mut out, 56, self.dp)?;
        Ok(out)
    }

    pub fn from_pod_bytes(buf: &[u8]) -> Result<Self, PodError> {
        if buf.len() != 64 {
            return Err(PodError::SizeMismatch {
                direction: "input",
                expected: 64,
                actual: buf.len(),
            });
        }
        Ok(Self {
            s: get_f64_le(buf, 0)?,
            qx: get_f64_le(buf, 8)?,
            qy: get_f64_le(buf, 16)?,
            qz: get_f64_le(buf, 24)?,
            dx: get_f64_le(buf, 32)?,
            dy: get_f64_le(buf, 40)?,
            dz: get_f64_le(buf, 48)?,
            dp: get_f64_le(buf, 56)?,
        })
    }
}

impl BallF64 {
    pub const fn exact(mid: f64) -> Self {
        Self { mid, rad: 0.0 }
    }

    pub fn to_pod_bytes(&self) -> Result<[u8; 16], PodError> {
        let mut out = [0u8; 16];
        put_f64_le(&mut out, 0, self.mid)?;
        put_f64_le(&mut out, 8, self.rad)?;
        Ok(out)
    }

    pub fn from_pod_bytes(buf: &[u8]) -> Result<Self, PodError> {
        if buf.len() != 16 {
            return Err(PodError::SizeMismatch {
                direction: "input",
                expected: 16,
                actual: buf.len(),
            });
        }
        Ok(Self {
            mid: get_f64_le(buf, 0)?,
            rad: get_f64_le(buf, 8)?,
        })
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    use crate::{OperationLimits, Program, StdAttachmentMode};
    use qi_frontend::QiSourceFile;

    #[test]
    fn jtp1_tensor_view_128_and_snap_guard_64_to_32_pod_roundtrip() {
        let src = r#"
import qi_std.jin_abi as j

pub fun jtp_transpose(t: j.TensorView128) -> j.TensorView128 {
    return j.transpose_2d(t)
}

pub fun jtp_slice(t: j.TensorView128, row_start: Int, row_count: Int) -> j.TensorView128 {
    return j.slice_rows_flat(t, row_start, row_count)
}

pub fun jtp_validate(t: j.TensorView128, backing: Int) -> Int {
    return j.validate_tensor_view(t, backing)
}

pub fun guard_snap(p: j.SnapGuardPod64) -> j.SnapGuardDecision32 {
    return j.guard_snap(p)
}

pub fun pga_compose(a: j.Motor64, b: j.Motor64) -> j.Motor64 {
    return j.motor_mul(a, b)
}

pub fun ball_prod(a: j.BallF64, b: j.BallF64) -> j.BallF64 {
    return j.ball_mul(a, b)
}

fun main() {}
"#;
        let prog = Program::compile_with_std(
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: src.to_owned(),
            }],
            StdAttachmentMode::Auto,
        )
        .expect("compile jin_abi POD contract");

        let limits = OperationLimits::default();

        // 1. JTP-1 TensorView128 (128B -> 128B) zero-copy transpose & slice
        let f_tr = prog.bind_any("jtp_transpose").unwrap();
        let tr_layout = f_tr.cached_pod_layout().unwrap();
        assert_eq!(tr_layout.in_bytes, 128);
        assert_eq!(tr_layout.out_bytes, 128);

        let tv = TensorView128 {
            magic_ver_flags: TensorView128::pack_magic_ver_flags(
                JTP1_VERSION,
                JTP1_FLAG_CONTIGUOUS | JTP1_FLAG_READONLY,
            ),
            dtype_ndim_dev: TensorView128::pack_dtype_ndim_dev(
                JTP1_DTYPE_Q2_32,
                2,
                JTP1_DEV_CPU_FLAT,
                6,
                0xCAFE_BABE,
            ),
            data_ref: 512,
            byte_len: 1024 * 64,
            shape_0: 1024,
            shape_1: 256,
            shape_2: 1,
            shape_3: 1,
            stride_0: 64,
            stride_1: 0,
            stride_2: 0,
            stride_3: 0,
            scale_ref: 66048,
            aux_ref: 0,
            epoch_gen: 9,
            meta_hash: 1024 * 256,
        };
        let tv_bytes = tv.to_pod_bytes();
        let mut out128 = [0u8; 128];
        let m_tr = prog.invoke_pod(&f_tr, &tv_bytes, &mut out128, &limits).unwrap();
        assert_eq!(m_tr.bytes_written, 128);
        let tr = TensorView128::from_pod_bytes(&out128).unwrap();
        assert_eq!(tr.magic(), JTP1_MAGIC);
        assert_eq!(tr.version(), 1);
        assert_eq!(tr.flags(), JTP1_FLAG_READONLY); // contiguous bit cleared
        assert_eq!(tr.dtype(), JTP1_DTYPE_Q2_32);
        assert_eq!(tr.crc32(), 0xCAFE_BABE);
        assert_eq!(tr.shape_0, 256);
        assert_eq!(tr.shape_1, 1024);
        assert_eq!(tr.stride_0, 0);
        assert_eq!(tr.stride_1, 64);
        assert_eq!(tr.scale_ref, 66048);
        assert_eq!(tr.epoch_gen, 9);

        // Zero-copy row slice (128B + 8B + 8B = 144B -> 128B)
        let f_sl = prog.bind_any("jtp_slice").unwrap();
        assert_eq!(f_sl.cached_pod_layout().unwrap().in_bytes, 144);
        assert_eq!(f_sl.cached_pod_layout().unwrap().out_bytes, 128);
        let mut sl_in = [0u8; 144];
        sl_in[..128].copy_from_slice(&tv_bytes);
        sl_in[128..136].copy_from_slice(&16i64.to_le_bytes());
        sl_in[136..144].copy_from_slice(&64i64.to_le_bytes());
        let mut sl_out = [0u8; 128];
        let m_sl = prog.invoke_pod(&f_sl, &sl_in, &mut sl_out, &limits).unwrap();
        assert_eq!(m_sl.bytes_written, 128);
        let sl = TensorView128::from_pod_bytes(&sl_out).unwrap();
        assert_eq!(sl.data_ref, 512 + 16 * 64);
        assert_eq!(sl.byte_len, 64 * 64);
        assert_eq!(sl.shape_0, 64);
        assert_eq!(sl.shape_1, 256);
        assert_eq!(sl.meta_hash, 64 * 256);

        // Validate (128B + 8B = 136B -> 8B)
        let f_val = prog.bind_any("jtp_validate").unwrap();
        let mut v_in = [0u8; 136];
        v_in[..128].copy_from_slice(&sl_out);
        v_in[128..136].copy_from_slice(&262_144i64.to_le_bytes());
        let mut v_out = [0u8; 8];
        prog.invoke_pod(&f_val, &v_in, &mut v_out, &limits).unwrap();
        assert_eq!(i64::from_le_bytes(v_out), 0);

        // 2. SnapGuardPod64 (64B) -> SnapGuardDecision32 (32B)
        let f_sg = prog.bind_any("guard_snap").unwrap();
        let sg_layout = f_sg.cached_pod_layout().unwrap();
        assert_eq!(sg_layout.in_bytes, 64);
        assert_eq!(sg_layout.out_bytes, 32);

        let cases = [
            (SnapGuardPod64::pack_magic_ver(1), 1, 500, 2, 32, 1, SNAP_REASON_OK),
            (SnapGuardPod64::pack_magic_ver(1), 0, 500, 0, 0, 0, SNAP_REASON_MISSING_LICENSE),
            (SnapGuardPod64::pack_magic_ver(1), 1, 2501, 0, 0, 0, SNAP_REASON_MONOLITH_LINES),
            (SnapGuardPod64::pack_magic_ver(1), 1, 400, 9, 10, 0, SNAP_REASON_TOO_MANY_LARGE_ARTIFACTS),
            (SnapGuardPod64::pack_magic_ver(1), 1, 400, 2, 300, 0, SNAP_REASON_TOTAL_LARGE_MB_EXCEEDED),
            (0, 1, 100, 0, 0, 0, SNAP_REASON_BAD_MAGIC),
        ];
        for (mv, lic, lines, arts, mb, exp_allow, exp_reason) in cases {
            let pod = SnapGuardPod64 {
                magic_ver: mv,
                has_license: lic,
                src_files: 40,
                changed_files: 3,
                large_artifacts: arts,
                src_bytes: 80_000,
                max_file_lines: lines,
                total_large_mb: mb,
            };
            let mut out32 = [0u8; 32];
            let m = prog
                .invoke_pod(&f_sg, &pod.to_pod_bytes(), &mut out32, &limits)
                .unwrap();
            assert_eq!(m.bytes_written, 32);
            let dec = SnapGuardDecision32::from_pod_bytes(&out32).unwrap();
            assert_eq!(dec.allowed, exp_allow);
            assert_eq!(dec.reason_code, exp_reason);
            assert_eq!(dec.max_lines_seen, lines);
            assert_eq!(dec.policy_ver, 1);
        }

        // 3. Motor64 (64B + 64B -> 64B) zero-JSON geometric product
        let f_mot = prog.bind_any("pga_compose").unwrap();
        assert_eq!(f_mot.cached_pod_layout().unwrap().in_bytes, 128);
        assert_eq!(f_mot.cached_pod_layout().unwrap().out_bytes, 64);
        let m_a = Motor64 {
            s: 1.0,
            dx: 1.0,
            dy: -2.0,
            dz: 3.0,
            ..Motor64::identity()
        };
        let m_b = Motor64 {
            s: 1.0,
            dx: 0.5,
            dy: 2.5,
            dz: -1.0,
            ..Motor64::identity()
        };
        let mut m_in = [0u8; 128];
        m_in[..64].copy_from_slice(&m_a.to_pod_bytes().unwrap());
        m_in[64..128].copy_from_slice(&m_b.to_pod_bytes().unwrap());
        let mut m_out = [0u8; 64];
        prog.invoke_pod(&f_mot, &m_in, &mut m_out, &limits).unwrap();
        let m_c = Motor64::from_pod_bytes(&m_out).unwrap();
        assert!((m_c.s - 1.0).abs() < 1e-12);
        assert!((m_c.dx - 1.5).abs() < 1e-12);
        assert!((m_c.dy - 0.5).abs() < 1e-12);
        assert!((m_c.dz - 2.0).abs() < 1e-12);
        assert!(m_c.dp.abs() < 1e-12);

        // 4. BallF64 (16B + 16B -> 16B) certified rounding product
        let f_ball = prog.bind_any("ball_prod").unwrap();
        assert_eq!(f_ball.cached_pod_layout().unwrap().in_bytes, 32);
        assert_eq!(f_ball.cached_pod_layout().unwrap().out_bytes, 16);
        let mut b_in = [0u8; 32];
        b_in[..16].copy_from_slice(&BallF64::exact(3.0).to_pod_bytes().unwrap());
        b_in[16..32].copy_from_slice(&BallF64::exact(4.5).to_pod_bytes().unwrap());
        let mut b_out = [0u8; 16];
        prog.invoke_pod(&f_ball, &b_in, &mut b_out, &limits).unwrap();
        let b_res = BallF64::from_pod_bytes(&b_out).unwrap();
        assert!((b_res.mid - 13.5).abs() < 1e-12);
        assert!(b_res.rad > 0.0 && b_res.rad < 1e-14);
    }
}
