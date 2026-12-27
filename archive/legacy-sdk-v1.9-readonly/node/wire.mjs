// Zero-dependency Node.js codec for Qi Binary Value Wire ABI (`QI_BIN_ABI_V1`).

export const QI_BIN_VERSION = 1;
export const QI_BIN_OK = 0;

export const TAG_UNIT = 0x00;
export const TAG_FALSE = 0x01;
export const TAG_TRUE = 0x02;
export const TAG_INT = 0x03;
export const TAG_FLOAT = 0x04;
export const TAG_STRING = 0x05;
export const TAG_LIST = 0x06;
export const TAG_STRUCT_POS = 0x07;
export const TAG_STRUCT_NAMED = 0x08;
export const TAG_ENUM = 0x09;
export const TAG_MAP = 0x0a;
export const TAG_NONE = 0x0b;
export const TAG_SOME = 0x0c;

const STATUS_TO_OUTCOME = {
  1: "invalid_handle",
  2: "invalid_input",
  3: "invalid_input",
  4: "limit_exceeded",
  5: "cancelled",
  6: "source_failure",
};

export class QiFloat {
  constructor(value) {
    this.value = Number(value);
  }
}

export class QiPosStruct {
  constructor(fields) {
    this.fields = fields;
  }
}

export class QiEnum {
  constructor(variant, ...payloads) {
    this.variant = String(variant);
    this.payloads = payloads;
  }
}

export class QiSome {
  constructor(value) {
    this.value = value;
  }
}

export function qiFloat(v) {
  return new QiFloat(v);
}

export function qiPosStruct(fields) {
  return new QiPosStruct(fields);
}

export function qiEnum(variant, ...payloads) {
  return new QiEnum(variant, ...payloads);
}

export function qiSome(v) {
  return new QiSome(v);
}

class BinWriter {
  constructor(initialCap = 256) {
    this.buf = Buffer.allocUnsafe(initialCap);
    this.pos = 0;
  }
  ensure(extra) {
    const need = this.pos + extra;
    if (need <= this.buf.length) return;
    let next = this.buf.length * 2;
    while (next < need) next *= 2;
    const grown = Buffer.allocUnsafe(next);
    this.buf.copy(grown, 0, 0, this.pos);
    this.buf = grown;
  }
  u8(v) {
    this.ensure(1);
    this.buf[this.pos++] = v & 0xff;
  }
  u32(v) {
    this.ensure(4);
    this.buf.writeUInt32LE(v >>> 0, this.pos);
    this.pos += 4;
  }
  i64(v) {
    this.ensure(8);
    this.buf.writeBigInt64LE(BigInt(v), this.pos);
    this.pos += 8;
  }
  f64(v) {
    if (!Number.isFinite(v)) {
      throw new Error("non-finite Float (NaN/Inf) cannot be encoded in QI_BIN_ABI_V1");
    }
    this.ensure(8);
    this.buf.writeDoubleLE(v, this.pos);
    this.pos += 8;
  }
  strRaw(s) {
    const len = Buffer.byteLength(s, "utf8");
    this.ensure(4 + len);
    this.buf.writeUInt32LE(len >>> 0, this.pos);
    this.pos += 4;
    if (len > 0) {
      this.buf.write(s, this.pos, len, "utf8");
      this.pos += len;
    }
  }
  value(val) {
    if (val === null || val === undefined) {
      this.u8(TAG_NONE);
      return;
    }
    const t = typeof val;
    if (t === "boolean") {
      this.u8(val ? TAG_TRUE : TAG_FALSE);
      return;
    }
    if (t === "bigint") {
      this.u8(TAG_INT);
      this.i64(val);
      return;
    }
    if (t === "number") {
      if (Number.isInteger(val) && Number.isSafeInteger(val)) {
        this.u8(TAG_INT);
        this.i64(val);
      } else {
        this.u8(TAG_FLOAT);
        this.f64(val);
      }
      return;
    }
    if (t === "string") {
      this.u8(TAG_STRING);
      this.strRaw(val);
      return;
    }
    if (val instanceof QiFloat) {
      this.u8(TAG_FLOAT);
      this.f64(val.value);
      return;
    }
    if (val instanceof QiPosStruct) {
      this.u8(TAG_STRUCT_POS);
      this.u32(val.fields.length);
      for (let i = 0; i < val.fields.length; i++) this.value(val.fields[i]);
      return;
    }
    if (val instanceof QiEnum) {
      this.u8(TAG_ENUM);
      this.strRaw(val.variant);
      this.u32(val.payloads.length);
      for (let i = 0; i < val.payloads.length; i++) this.value(val.payloads[i]);
      return;
    }
    if (val instanceof QiSome) {
      this.u8(TAG_SOME);
      this.value(val.value);
      return;
    }
    if (Array.isArray(val)) {
      this.u8(TAG_LIST);
      this.u32(val.length);
      for (let i = 0; i < val.length; i++) this.value(val[i]);
      return;
    }
    if (val instanceof Map) {
      this.u8(TAG_MAP);
      this.u32(val.size);
      for (const [k, v] of val.entries()) {
        this.value(k);
        this.value(v);
      }
      return;
    }
    if (t === "object") {
      const keys = Object.keys(val);
      this.u8(TAG_STRUCT_NAMED);
      this.u32(keys.length);
      for (let i = 0; i < keys.length; i++) {
        const k = keys[i];
        this.strRaw(k);
        this.value(val[k]);
      }
      return;
    }
    throw new TypeError(`unsupported QI_BIN_ABI_V1 value type: ${t}`);
  }
  finish() {
    return this.buf.subarray(0, this.pos);
  }
}

export function encodeBinArgs(args = []) {
  const list = Array.isArray(args) ? args : [args];
  const w = new BinWriter(128);
  w.u8(QI_BIN_VERSION);
  w.u32(list.length);
  for (let i = 0; i < list.length; i++) {
    w.value(list[i]);
  }
  return w.finish();
}

function readStr(buf, state) {
  const len = buf.readUInt32LE(state.pos);
  state.pos += 4;
  const s = buf.toString("utf8", state.pos, state.pos + len);
  state.pos += len;
  return s;
}

function readValue(buf, state) {
  const tag = buf[state.pos++];
  switch (tag) {
    case TAG_UNIT:
    case TAG_NONE:
      return null;
    case TAG_FALSE:
      return false;
    case TAG_TRUE:
      return true;
    case TAG_INT: {
      const v = buf.readBigInt64LE(state.pos);
      state.pos += 8;
      if (v >= BigInt(Number.MIN_SAFE_INTEGER) && v <= BigInt(Number.MAX_SAFE_INTEGER)) {
        return Number(v);
      }
      return v;
    }
    case TAG_FLOAT: {
      const v = buf.readDoubleLE(state.pos);
      state.pos += 8;
      return v;
    }
    case TAG_STRING:
      return readStr(buf, state);
    case TAG_LIST: {
      const count = buf.readUInt32LE(state.pos);
      state.pos += 4;
      const arr = new Array(count);
      for (let i = 0; i < count; i++) arr[i] = readValue(buf, state);
      return arr;
    }
    case TAG_STRUCT_NAMED: {
      const count = buf.readUInt32LE(state.pos);
      state.pos += 4;
      const obj = {};
      for (let i = 0; i < count; i++) {
        const k = readStr(buf, state);
        obj[k] = readValue(buf, state);
      }
      return obj;
    }
    case TAG_STRUCT_POS: {
      const count = buf.readUInt32LE(state.pos);
      state.pos += 4;
      const arr = new Array(count);
      for (let i = 0; i < count; i++) arr[i] = readValue(buf, state);
      return arr;
    }
    case TAG_ENUM: {
      const vname = readStr(buf, state);
      const pcount = buf.readUInt32LE(state.pos);
      state.pos += 4;
      if (pcount === 0) return vname;
      if (pcount === 1) return { [vname]: readValue(buf, state) };
      const payloads = new Array(pcount);
      for (let i = 0; i < pcount; i++) payloads[i] = readValue(buf, state);
      return { [vname]: payloads };
    }
    case TAG_MAP: {
      const count = buf.readUInt32LE(state.pos);
      state.pos += 4;
      const m = new Map();
      for (let i = 0; i < count; i++) {
        const k = readValue(buf, state);
        const v = readValue(buf, state);
        m.set(k, v);
      }
      return m;
    }
    case TAG_SOME:
      return readValue(buf, state);
    default:
      throw new Error(`unknown QI_BIN_ABI_V1 tag 0x${tag.toString(16)}`);
  }
}

export function decodeBinResponse(buf) {
  if (!buf || buf.length < 2) {
    throw new Error("truncated QI_BIN_ABI_V1 response frame");
  }
  if (buf[0] !== QI_BIN_VERSION) {
    throw new Error(`unsupported QI_BIN_ABI_V1 version ${buf[0]}`);
  }
  const status = buf[1];
  const state = { pos: 2 };
  if (status === QI_BIN_OK) {
    return { status: 0, value: readValue(buf, state) };
  }
  const code = readStr(buf, state);
  const message = readStr(buf, state);
  return {
    status,
    error: {
      ok: false,
      status,
      outcome: STATUS_TO_OUTCOME[status] ?? "source_failure",
      stage: "run",
      code,
      message,
    },
  };
}
