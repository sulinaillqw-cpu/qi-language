using System.Buffers.Binary;
using System.Collections;
using System.Text;

namespace QiRuntimeSdk;

/// <summary>
/// Zero-dependency .NET encoder/decoder for Qi Binary Value Wire ABI (`QI_BIN_ABI_V1`).
/// </summary>
public static class QiWire
{
    public const byte Version = 1;
    public const byte StatusOk = 0;

    public const byte TagUnit = 0x00;
    public const byte TagFalse = 0x01;
    public const byte TagTrue = 0x02;
    public const byte TagInt = 0x03;
    public const byte TagFloat = 0x04;
    public const byte TagString = 0x05;
    public const byte TagList = 0x06;
    public const byte TagStructPos = 0x07;
    public const byte TagStructNamed = 0x08;
    public const byte TagEnum = 0x09;
    public const byte TagMap = 0x0A;
    public const byte TagNone = 0x0B;
    public const byte TagSome = 0x0C;

    public static byte[] EncodeArgs(object?[]? args)
    {
        var items = args ?? Array.Empty<object?>();
        using var ms = new MemoryStream(128);
        ms.WriteByte(Version);
        WriteU32(ms, (uint)items.Length);
        foreach (var item in items)
        {
            WriteValue(ms, item);
        }
        return ms.ToArray();
    }

    public static object? DecodeResponse(byte[] raw)
    {
        if (raw.Length < 2)
            throw new QiRuntimeException("invalid_input", "run", "TruncatedWire", "Truncated QI_BIN_ABI_V1 response");
        if (raw[0] != Version)
            throw new QiRuntimeException("invalid_input", "run", "BadWireVersion", $"Unsupported QI_BIN version {raw[0]}");
        var status = raw[1];
        var pos = 2;
        if (status == StatusOk)
        {
            return ReadValue(raw, ref pos);
        }
        var code = ReadString(raw, ref pos);
        var msg = ReadString(raw, ref pos);
        var outcome = status switch
        {
            1 => "invalid_handle",
            2 or 3 => "invalid_input",
            4 => "limit_exceeded",
            5 => "cancelled",
            _ => "source_failure"
        };
        throw new QiRuntimeException(outcome, "run", code, msg);
    }

    private static void WriteU32(MemoryStream ms, uint v)
    {
        Span<byte> buf = stackalloc byte[4];
        BinaryPrimitives.WriteUInt32LittleEndian(buf, v);
        ms.Write(buf);
    }

    private static void WriteI64(MemoryStream ms, long v)
    {
        Span<byte> buf = stackalloc byte[8];
        BinaryPrimitives.WriteInt64LittleEndian(buf, v);
        ms.Write(buf);
    }

    private static void WriteF64(MemoryStream ms, double v)
    {
        if (!double.IsFinite(v))
            throw new ArgumentException("Non-finite Float cannot be encoded in QI_BIN_ABI_V1");
        Span<byte> buf = stackalloc byte[8];
        BinaryPrimitives.WriteDoubleLittleEndian(buf, v);
        ms.Write(buf);
    }

    private static void WriteRawString(MemoryStream ms, string s)
    {
        var bytes = Encoding.UTF8.GetBytes(s);
        WriteU32(ms, (uint)bytes.Length);
        ms.Write(bytes, 0, bytes.Length);
    }

    private static void WriteValue(MemoryStream ms, object? val)
    {
        switch (val)
        {
            case null:
                ms.WriteByte(TagNone);
                return;
            case bool b:
                ms.WriteByte(b ? TagTrue : TagFalse);
                return;
            case sbyte or byte or short or ushort or int or uint or long:
                ms.WriteByte(TagInt);
                WriteI64(ms, Convert.ToInt64(val));
                return;
            case float f:
                ms.WriteByte(TagFloat);
                WriteF64(ms, f);
                return;
            case double d:
                ms.WriteByte(TagFloat);
                WriteF64(ms, d);
                return;
            case string s:
                ms.WriteByte(TagString);
                WriteRawString(ms, s);
                return;
            case IDictionary<string, object?> strDict:
                ms.WriteByte(TagStructNamed);
                WriteU32(ms, (uint)strDict.Count);
                foreach (var kv in strDict)
                {
                    WriteRawString(ms, kv.Key);
                    WriteValue(ms, kv.Value);
                }
                return;
            case IDictionary dict:
                ms.WriteByte(TagMap);
                WriteU32(ms, (uint)dict.Count);
                foreach (DictionaryEntry entry in dict)
                {
                    WriteValue(ms, entry.Key);
                    WriteValue(ms, entry.Value);
                }
                return;
            case IList list:
                ms.WriteByte(TagList);
                WriteU32(ms, (uint)list.Count);
                foreach (var item in list)
                {
                    WriteValue(ms, item);
                }
                return;
            default:
                throw new NotSupportedException($"Unsupported QI_BIN_ABI_V1 value type: {val.GetType().Name}");
        }
    }

    private static uint ReadU32(byte[] buf, ref int pos)
    {
        var v = BinaryPrimitives.ReadUInt32LittleEndian(buf.AsSpan(pos, 4));
        pos += 4;
        return v;
    }

    private static string ReadString(byte[] buf, ref int pos)
    {
        var len = (int)ReadU32(buf, ref pos);
        var s = Encoding.UTF8.GetString(buf, pos, len);
        pos += len;
        return s;
    }

    private static object? ReadValue(byte[] buf, ref int pos)
    {
        var tag = buf[pos++];
        switch (tag)
        {
            case TagUnit:
            case TagNone:
                return null;
            case TagFalse:
                return false;
            case TagTrue:
                return true;
            case TagInt:
            {
                var v = BinaryPrimitives.ReadInt64LittleEndian(buf.AsSpan(pos, 8));
                pos += 8;
                return v;
            }
            case TagFloat:
            {
                var v = BinaryPrimitives.ReadDoubleLittleEndian(buf.AsSpan(pos, 8));
                pos += 8;
                return v;
            }
            case TagString:
                return ReadString(buf, ref pos);
            case TagList:
            case TagStructPos:
            {
                var count = (int)ReadU32(buf, ref pos);
                var list = new List<object?>(count);
                for (int i = 0; i < count; i++) list.Add(ReadValue(buf, ref pos));
                return list;
            }
            case TagStructNamed:
            {
                var count = (int)ReadU32(buf, ref pos);
                var dict = new Dictionary<string, object?>(count);
                for (int i = 0; i < count; i++)
                {
                    var key = ReadString(buf, ref pos);
                    dict[key] = ReadValue(buf, ref pos);
                }
                return dict;
            }
            case TagEnum:
            {
                var vname = ReadString(buf, ref pos);
                var pcount = (int)ReadU32(buf, ref pos);
                if (pcount == 0) return vname;
                if (pcount == 1) return new Dictionary<string, object?> { [vname] = ReadValue(buf, ref pos) };
                var list = new List<object?>(pcount);
                for (int i = 0; i < pcount; i++) list.Add(ReadValue(buf, ref pos));
                return new Dictionary<string, object?> { [vname] = list };
            }
            case TagMap:
            {
                var count = (int)ReadU32(buf, ref pos);
                var map = new Dictionary<object, object?>(count);
                for (int i = 0; i < count; i++)
                {
                    var k = ReadValue(buf, ref pos) ?? "";
                    map[k] = ReadValue(buf, ref pos);
                }
                return map;
            }
            case TagSome:
                return ReadValue(buf, ref pos);
            default:
                throw new InvalidOperationException($"Unknown QI_BIN_ABI_V1 tag 0x{tag:x2}");
        }
    }
}
