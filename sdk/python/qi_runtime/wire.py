"""Zero-dependency Python codec for Qi Binary Value Wire ABI (`QI_BIN_ABI_V1`)."""

from __future__ import annotations

import math
import struct
from typing import Any, Dict, List, Sequence, Tuple

QI_BIN_VERSION = 1

QI_BIN_OK = 0
QI_BIN_ERR_INVALID_HANDLE = 1
QI_BIN_ERR_WIRE_FORMAT = 2
QI_BIN_ERR_INVALID_VALUE = 3
QI_BIN_ERR_LIMIT_EXCEEDED = 4
QI_BIN_ERR_CANCELLED = 5
QI_BIN_ERR_RUNTIME = 6

TAG_UNIT = 0x00
TAG_FALSE = 0x01
TAG_TRUE = 0x02
TAG_INT = 0x03
TAG_FLOAT = 0x04
TAG_STRING = 0x05
TAG_LIST = 0x06
TAG_STRUCT_POS = 0x07
TAG_STRUCT_NAMED = 0x08
TAG_ENUM = 0x09
TAG_MAP = 0x0A
TAG_NONE = 0x0B
TAG_SOME = 0x0C

_PACK_U32 = struct.Struct("<I").pack
_PACK_I64 = struct.Struct("<q").pack
_PACK_F64 = struct.Struct("<d").pack
_PACK_HDR = struct.Struct("<BI").pack
_UNPACK_U32 = struct.Struct("<I").unpack_from
_UNPACK_I64 = struct.Struct("<q").unpack_from
_UNPACK_F64 = struct.Struct("<d").unpack_from

STATUS_TO_OUTCOME = {
    QI_BIN_ERR_INVALID_HANDLE: "invalid_handle",
    QI_BIN_ERR_WIRE_FORMAT: "invalid_input",
    QI_BIN_ERR_INVALID_VALUE: "invalid_input",
    QI_BIN_ERR_LIMIT_EXCEEDED: "limit_exceeded",
    QI_BIN_ERR_CANCELLED: "cancelled",
    QI_BIN_ERR_RUNTIME: "source_failure",
}


class QiPosStruct:
    """Marks a positional struct tuple encoded with TAG_STRUCT_POS (zero field-name overhead)."""

    __slots__ = ("fields",)

    def __init__(self, fields: Sequence[Any]):
        self.fields = fields


class QiEnum:
    """Explicit enum value `(variant, *payloads)` encoded with TAG_ENUM."""

    __slots__ = ("variant", "payloads")

    def __init__(self, variant: str, *payloads: Any):
        self.variant = variant
        self.payloads = payloads


class QiMap:
    """Explicit ordered map encoded with TAG_MAP for arbitrary key types."""

    __slots__ = ("items",)

    def __init__(self, items: Sequence[Tuple[Any, Any]] | Dict[Any, Any]):
        self.items = list(items.items()) if isinstance(items, dict) else list(items)


class QiSome:
    """Explicit Option::Some wrapper encoded with TAG_SOME."""

    __slots__ = ("value",)

    def __init__(self, value: Any):
        self.value = value


def _encode_value(buf: bytearray, val: Any) -> None:
    if val is None:
        buf.append(TAG_NONE)
        return
    t = type(val)
    if t is bool:
        buf.append(TAG_TRUE if val else TAG_FALSE)
        return
    if t is int:
        buf.append(TAG_INT)
        buf.extend(_PACK_I64(val))
        return
    if t is float:
        if not math.isfinite(val):
            raise ValueError("non-finite Float (NaN/Inf) cannot be encoded in QI_BIN_ABI_V1")
        buf.append(TAG_FLOAT)
        buf.extend(_PACK_F64(val))
        return
    if t is str:
        raw = val.encode("utf-8")
        buf.append(TAG_STRING)
        buf.extend(_PACK_U32(len(raw)))
        buf.extend(raw)
        return
    if t is list or t is tuple:
        buf.append(TAG_LIST)
        buf.extend(_PACK_U32(len(val)))
        for item in val:
            _encode_value(buf, item)
        return
    if t is dict:
        if all(type(k) is str for k in val):
            buf.append(TAG_STRUCT_NAMED)
            buf.extend(_PACK_U32(len(val)))
            for k, v in val.items():
                kb = k.encode("utf-8")
                buf.extend(_PACK_U32(len(kb)))
                buf.extend(kb)
                _encode_value(buf, v)
        else:
            buf.append(TAG_MAP)
            buf.extend(_PACK_U32(len(val)))
            for k, v in val.items():
                _encode_value(buf, k)
                _encode_value(buf, v)
        return
    if isinstance(val, QiPosStruct):
        buf.append(TAG_STRUCT_POS)
        buf.extend(_PACK_U32(len(val.fields)))
        for f in val.fields:
            _encode_value(buf, f)
        return
    if isinstance(val, QiEnum):
        vb = val.variant.encode("utf-8")
        buf.append(TAG_ENUM)
        buf.extend(_PACK_U32(len(vb)))
        buf.extend(vb)
        buf.extend(_PACK_U32(len(val.payloads)))
        for p in val.payloads:
            _encode_value(buf, p)
        return
    if isinstance(val, QiMap):
        buf.append(TAG_MAP)
        buf.extend(_PACK_U32(len(val.items)))
        for k, v in val.items:
            _encode_value(buf, k)
            _encode_value(buf, v)
        return
    if isinstance(val, QiSome):
        buf.append(TAG_SOME)
        _encode_value(buf, val.value)
        return
    # Fallback for subclasses of int/float/str/list/dict
    if isinstance(val, bool):
        buf.append(TAG_TRUE if val else TAG_FALSE)
    elif isinstance(val, int):
        buf.append(TAG_INT)
        buf.extend(_PACK_I64(int(val)))
    elif isinstance(val, float):
        if not math.isfinite(val):
            raise ValueError("non-finite Float (NaN/Inf) cannot be encoded in QI_BIN_ABI_V1")
        buf.append(TAG_FLOAT)
        buf.extend(_PACK_F64(float(val)))
    elif isinstance(val, str):
        raw = str(val).encode("utf-8")
        buf.append(TAG_STRING)
        buf.extend(_PACK_U32(len(raw)))
        buf.extend(raw)
    else:
        raise TypeError(f"unsupported value type for QI_BIN_ABI_V1: {type(val).__name__}")


def encode_bin_args(args: Any) -> bytes:
    """Encodes a list/sequence of arguments into a `QI_BIN_ABI_V1` request frame."""
    if args is None:
        seq: Sequence[Any] = ()
    elif isinstance(args, (list, tuple)):
        seq = args
    else:
        seq = (args,)
    buf = bytearray(_PACK_HDR(QI_BIN_VERSION, len(seq)))
    for item in seq:
        _encode_value(buf, item)
    return bytes(buf)


def _decode_str(mv: memoryview, pos: int) -> Tuple[str, int]:
    (slen,) = _UNPACK_U32(mv, pos)
    pos += 4
    end = pos + slen
    return bytes(mv[pos:end]).decode("utf-8"), end


def _decode_value(mv: memoryview, pos: int) -> Tuple[Any, int]:
    tag = mv[pos]
    pos += 1
    if tag == TAG_UNIT or tag == TAG_NONE:
        return None, pos
    if tag == TAG_FALSE:
        return False, pos
    if tag == TAG_TRUE:
        return True, pos
    if tag == TAG_INT:
        (v,) = _UNPACK_I64(mv, pos)
        return v, pos + 8
    if tag == TAG_FLOAT:
        (v,) = _UNPACK_F64(mv, pos)
        return v, pos + 8
    if tag == TAG_STRING:
        return _decode_str(mv, pos)
    if tag == TAG_LIST:
        (count,) = _UNPACK_U32(mv, pos)
        pos += 4
        out: List[Any] = []
        for _ in range(count):
            item, pos = _decode_value(mv, pos)
            out.append(item)
        return out, pos
    if tag == TAG_STRUCT_NAMED:
        (count,) = _UNPACK_U32(mv, pos)
        pos += 4
        obj: Dict[str, Any] = {}
        for _ in range(count):
            key, pos = _decode_str(mv, pos)
            val, pos = _decode_value(mv, pos)
            obj[key] = val
        return obj, pos
    if tag == TAG_STRUCT_POS:
        (count,) = _UNPACK_U32(mv, pos)
        pos += 4
        out_p: List[Any] = []
        for _ in range(count):
            val, pos = _decode_value(mv, pos)
            out_p.append(val)
        return out_p, pos
    if tag == TAG_ENUM:
        vname, pos = _decode_str(mv, pos)
        (pcount,) = _UNPACK_U32(mv, pos)
        pos += 4
        if pcount == 0:
            return vname, pos
        if pcount == 1:
            pval, pos = _decode_value(mv, pos)
            return {vname: pval}, pos
        plist: List[Any] = []
        for _ in range(pcount):
            pval, pos = _decode_value(mv, pos)
            plist.append(pval)
        return {vname: plist}, pos
    if tag == TAG_MAP:
        (count,) = _UNPACK_U32(mv, pos)
        pos += 4
        m: Dict[Any, Any] = {}
        for _ in range(count):
            k, pos = _decode_value(mv, pos)
            v, pos = _decode_value(mv, pos)
            m[k] = v
        return m, pos
    if tag == TAG_SOME:
        return _decode_value(mv, pos)
    raise ValueError(f"unknown QI_BIN_ABI_V1 value tag 0x{tag:02x}")


def decode_bin_response(raw: bytes) -> Tuple[int, Any]:
    """Decodes a `QI_BIN_ABI_V1` response frame -> `(status, value_or_error_dict)`."""
    if len(raw) < 2:
        raise ValueError("truncated QI_BIN_ABI_V1 response frame")
    mv = memoryview(raw)
    if mv[0] != QI_BIN_VERSION:
        raise ValueError(f"unsupported QI_BIN_ABI_V1 version {mv[0]}")
    status = int(mv[1])
    if status == QI_BIN_OK:
        val, _ = _decode_value(mv, 2)
        return 0, val
    code, pos = _decode_str(mv, 2)
    msg, _ = _decode_str(mv, pos)
    return status, {
        "ok": False,
        "status": status,
        "outcome": STATUS_TO_OUTCOME.get(status, "source_failure"),
        "stage": "run",
        "code": code,
        "message": msg,
    }
