package dev.qi.runtime;

import java.io.ByteArrayOutputStream;
import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/** Zero-dependency Java encoder/decoder for Qi Binary Value Wire ABI (`QI_BIN_ABI_V1`). */
public final class QiWire {
    public static final int VERSION = 1;
    public static final int STATUS_OK = 0;

    public static final int TAG_UNIT = 0x00;
    public static final int TAG_FALSE = 0x01;
    public static final int TAG_TRUE = 0x02;
    public static final int TAG_INT = 0x03;
    public static final int TAG_FLOAT = 0x04;
    public static final int TAG_STRING = 0x05;
    public static final int TAG_LIST = 0x06;
    public static final int TAG_STRUCT_POS = 0x07;
    public static final int TAG_STRUCT_NAMED = 0x08;
    public static final int TAG_ENUM = 0x09;
    public static final int TAG_MAP = 0x0A;
    public static final int TAG_NONE = 0x0B;
    public static final int TAG_SOME = 0x0C;

    private QiWire() {}

    public static byte[] encodeArgs(List<?> args) {
        ByteArrayOutputStream out = new ByteArrayOutputStream(128);
        out.write(VERSION);
        int count = args == null ? 0 : args.size();
        writeU32(out, count);
        if (args != null) {
            for (Object item : args) {
                writeValue(out, item);
            }
        }
        return out.toByteArray();
    }

    public static Object decodeResponse(byte[] raw) {
        if (raw == null || raw.length < 2) {
            throw new QiRuntime.QiException("invalid_input", "run", "TruncatedWire", "Truncated QI_BIN_ABI_V1 response");
        }
        ByteBuffer buf = ByteBuffer.wrap(raw).order(ByteOrder.LITTLE_ENDIAN);
        int ver = buf.get() & 0xFF;
        if (ver != VERSION) {
            throw new QiRuntime.QiException("invalid_input", "run", "BadWireVersion", "Unsupported QI_BIN version " + ver);
        }
        int status = buf.get() & 0xFF;
        if (status == STATUS_OK) {
            return readValue(buf);
        }
        String code = readString(buf);
        String msg = readString(buf);
        String outcome;
        switch (status) {
            case 1: outcome = "invalid_handle"; break;
            case 2:
            case 3: outcome = "invalid_input"; break;
            case 4: outcome = "limit_exceeded"; break;
            case 5: outcome = "cancelled"; break;
            default: outcome = "source_failure"; break;
        }
        throw new QiRuntime.QiException(outcome, "run", code, msg);
    }

    private static void writeU32(ByteArrayOutputStream out, int v) {
        out.write(v & 0xFF);
        out.write((v >>> 8) & 0xFF);
        out.write((v >>> 16) & 0xFF);
        out.write((v >>> 24) & 0xFF);
    }

    private static void writeI64(ByteArrayOutputStream out, long v) {
        for (int i = 0; i < 8; i++) {
            out.write((int) ((v >>> (i * 8)) & 0xFF));
        }
    }

    private static void writeRawString(ByteArrayOutputStream out, String s) {
        byte[] b = s.getBytes(StandardCharsets.UTF_8);
        writeU32(out, b.length);
        out.write(b, 0, b.length);
    }

    @SuppressWarnings("unchecked")
    private static void writeValue(ByteArrayOutputStream out, Object val) {
        if (val == null) {
            out.write(TAG_NONE);
            return;
        }
        if (val instanceof Boolean) {
            out.write(((Boolean) val) ? TAG_TRUE : TAG_FALSE);
            return;
        }
        if (val instanceof Byte || val instanceof Short || val instanceof Integer || val instanceof Long) {
            out.write(TAG_INT);
            writeI64(out, ((Number) val).longValue());
            return;
        }
        if (val instanceof Float || val instanceof Double) {
            double d = ((Number) val).doubleValue();
            if (!Double.isFinite(d)) {
                throw new IllegalArgumentException("Non-finite Float cannot be encoded in QI_BIN_ABI_V1");
            }
            out.write(TAG_FLOAT);
            writeI64(out, Double.doubleToRawLongBits(d));
            return;
        }
        if (val instanceof String) {
            out.write(TAG_STRING);
            writeRawString(out, (String) val);
            return;
        }
        if (val instanceof List<?>) {
            List<?> list = (List<?>) val;
            out.write(TAG_LIST);
            writeU32(out, list.size());
            for (Object item : list) {
                writeValue(out, item);
            }
            return;
        }
        if (val instanceof Map<?, ?>) {
            Map<?, ?> map = (Map<?, ?>) val;
            boolean allStringKeys = true;
            for (Object k : map.keySet()) {
                if (!(k instanceof String)) {
                    allStringKeys = false;
                    break;
                }
            }
            if (allStringKeys) {
                out.write(TAG_STRUCT_NAMED);
                writeU32(out, map.size());
                for (Map.Entry<?, ?> e : map.entrySet()) {
                    writeRawString(out, (String) e.getKey());
                    writeValue(out, e.getValue());
                }
            } else {
                out.write(TAG_MAP);
                writeU32(out, map.size());
                for (Map.Entry<?, ?> e : map.entrySet()) {
                    writeValue(out, e.getKey());
                    writeValue(out, e.getValue());
                }
            }
            return;
        }
        throw new IllegalArgumentException("Unsupported QI_BIN_ABI_V1 value type: " + val.getClass().getName());
    }

    private static String readString(ByteBuffer buf) {
        int len = buf.getInt();
        byte[] b = new byte[len];
        buf.get(b);
        return new String(b, StandardCharsets.UTF_8);
    }

    private static Object readValue(ByteBuffer buf) {
        int tag = buf.get() & 0xFF;
        switch (tag) {
            case TAG_UNIT:
            case TAG_NONE:
                return null;
            case TAG_FALSE:
                return Boolean.FALSE;
            case TAG_TRUE:
                return Boolean.TRUE;
            case TAG_INT:
                return buf.getLong();
            case TAG_FLOAT:
                return buf.getDouble();
            case TAG_STRING:
                return readString(buf);
            case TAG_LIST:
            case TAG_STRUCT_POS: {
                int count = buf.getInt();
                List<Object> list = new ArrayList<Object>(count);
                for (int i = 0; i < count; i++) list.add(readValue(buf));
                return list;
            }
            case TAG_STRUCT_NAMED: {
                int count = buf.getInt();
                Map<String, Object> map = new LinkedHashMap<String, Object>(count);
                for (int i = 0; i < count; i++) {
                    String k = readString(buf);
                    map.put(k, readValue(buf));
                }
                return map;
            }
            case TAG_ENUM: {
                String vname = readString(buf);
                int pcount = buf.getInt();
                if (pcount == 0) return vname;
                Map<String, Object> out = new LinkedHashMap<String, Object>(1);
                if (pcount == 1) {
                    out.put(vname, readValue(buf));
                    return out;
                }
                List<Object> payloads = new ArrayList<Object>(pcount);
                for (int i = 0; i < pcount; i++) payloads.add(readValue(buf));
                out.put(vname, payloads);
                return out;
            }
            case TAG_MAP: {
                int count = buf.getInt();
                Map<Object, Object> map = new LinkedHashMap<Object, Object>(count);
                for (int i = 0; i < count; i++) {
                    Object k = readValue(buf);
                    Object v = readValue(buf);
                    map.put(k, v);
                }
                return map;
            }
            case TAG_SOME:
                return readValue(buf);
            default:
                throw new IllegalStateException("Unknown QI_BIN_ABI_V1 tag 0x" + Integer.toHexString(tag));
        }
    }
}
