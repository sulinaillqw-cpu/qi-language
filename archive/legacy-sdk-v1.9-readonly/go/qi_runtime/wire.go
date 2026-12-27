package qi_runtime

import (
	"encoding/binary"
	"fmt"
	"math"
)

const (
	QiBinVersion        byte = 1
	QiBinStatusOK       byte = 0
	QiBinTagUnit        byte = 0x00
	QiBinTagFalse       byte = 0x01
	QiBinTagTrue        byte = 0x02
	QiBinTagInt         byte = 0x03
	QiBinTagFloat       byte = 0x04
	QiBinTagString      byte = 0x05
	QiBinTagList        byte = 0x06
	QiBinTagStructPos   byte = 0x07
	QiBinTagStructNamed byte = 0x08
	QiBinTagEnum        byte = 0x09
	QiBinTagMap         byte = 0x0A
	QiBinTagNone        byte = 0x0B
	QiBinTagSome        byte = 0x0C
)

// EncodeBinArgs encodes a slice of Go arguments into a QI_BIN_ABI_V1 request frame.
func EncodeBinArgs(args []any) ([]byte, error) {
	buf := make([]byte, 0, 128)
	buf = append(buf, QiBinVersion)
	buf = binary.LittleEndian.AppendUint32(buf, uint32(len(args)))
	for _, item := range args {
		var err error
		buf, err = appendBinValue(buf, item)
		if err != nil {
			return nil, err
		}
	}
	return buf, nil
}

func appendBinStr(buf []byte, s string) []byte {
	buf = binary.LittleEndian.AppendUint32(buf, uint32(len(s)))
	return append(buf, s...)
}

func appendBinValue(buf []byte, val any) ([]byte, error) {
	switch v := val.(type) {
	case nil:
		return append(buf, QiBinTagNone), nil
	case bool:
		if v {
			return append(buf, QiBinTagTrue), nil
		}
		return append(buf, QiBinTagFalse), nil
	case int:
		buf = append(buf, QiBinTagInt)
		return binary.LittleEndian.AppendUint64(buf, uint64(int64(v))), nil
	case int64:
		buf = append(buf, QiBinTagInt)
		return binary.LittleEndian.AppendUint64(buf, uint64(v)), nil
	case int32:
		buf = append(buf, QiBinTagInt)
		return binary.LittleEndian.AppendUint64(buf, uint64(int64(v))), nil
	case float64:
		if math.IsNaN(v) || math.IsInf(v, 0) {
			return nil, fmt.Errorf("non-finite Float cannot be encoded in QI_BIN_ABI_V1")
		}
		buf = append(buf, QiBinTagFloat)
		return binary.LittleEndian.AppendUint64(buf, math.Float64bits(v)), nil
	case string:
		buf = append(buf, QiBinTagString)
		return appendBinStr(buf, v), nil
	case []any:
		buf = append(buf, QiBinTagList)
		buf = binary.LittleEndian.AppendUint32(buf, uint32(len(v)))
		for _, item := range v {
			var err error
			buf, err = appendBinValue(buf, item)
			if err != nil {
				return nil, err
			}
		}
		return buf, nil
	case []string:
		buf = append(buf, QiBinTagList)
		buf = binary.LittleEndian.AppendUint32(buf, uint32(len(v)))
		for _, s := range v {
			buf = append(buf, QiBinTagString)
			buf = appendBinStr(buf, s)
		}
		return buf, nil
	case map[string]any:
		buf = append(buf, QiBinTagStructNamed)
		buf = binary.LittleEndian.AppendUint32(buf, uint32(len(v)))
		for k, elem := range v {
			buf = appendBinStr(buf, k)
			var err error
			buf, err = appendBinValue(buf, elem)
			if err != nil {
				return nil, err
			}
		}
		return buf, nil
	default:
		return nil, fmt.Errorf("unsupported QI_BIN_ABI_V1 value type %T", val)
	}
}

type binReader struct {
	b   []byte
	pos int
}

func (r *binReader) u8() (byte, error) {
	if r.pos >= len(r.b) {
		return 0, fmt.Errorf("unexpected EOF reading u8")
	}
	v := r.b[r.pos]
	r.pos++
	return v, nil
}

func (r *binReader) u32() (uint32, error) {
	if r.pos+4 > len(r.b) {
		return 0, fmt.Errorf("unexpected EOF reading u32")
	}
	v := binary.LittleEndian.Uint32(r.b[r.pos : r.pos+4])
	r.pos += 4
	return v, nil
}

func (r *binReader) str() (string, error) {
	n, err := r.u32()
	if err != nil {
		return "", err
	}
	end := r.pos + int(n)
	if end > len(r.b) {
		return "", fmt.Errorf("unexpected EOF reading string")
	}
	s := string(r.b[r.pos:end])
	r.pos = end
	return s, nil
}

func (r *binReader) value() (any, error) {
	tag, err := r.u8()
	if err != nil {
		return nil, err
	}
	switch tag {
	case QiBinTagUnit, QiBinTagNone:
		return nil, nil
	case QiBinTagFalse:
		return false, nil
	case QiBinTagTrue:
		return true, nil
	case QiBinTagInt:
		if r.pos+8 > len(r.b) {
			return nil, fmt.Errorf("unexpected EOF reading i64")
		}
		v := int64(binary.LittleEndian.Uint64(r.b[r.pos : r.pos+8]))
		r.pos += 8
		return v, nil
	case QiBinTagFloat:
		if r.pos+8 > len(r.b) {
			return nil, fmt.Errorf("unexpected EOF reading f64")
		}
		v := math.Float64frombits(binary.LittleEndian.Uint64(r.b[r.pos : r.pos+8]))
		r.pos += 8
		return v, nil
	case QiBinTagString:
		return r.str()
	case QiBinTagList, QiBinTagStructPos:
		n, err := r.u32()
		if err != nil {
			return nil, err
		}
		out := make([]any, 0, n)
		for i := uint32(0); i < n; i++ {
			item, err := r.value()
			if err != nil {
				return nil, err
			}
			out = append(out, item)
		}
		return out, nil
	case QiBinTagStructNamed:
		n, err := r.u32()
		if err != nil {
			return nil, err
		}
		out := make(map[string]any, n)
		for i := uint32(0); i < n; i++ {
			k, err := r.str()
			if err != nil {
				return nil, err
			}
			v, err := r.value()
			if err != nil {
				return nil, err
			}
			out[k] = v
		}
		return out, nil
	case QiBinTagEnum:
		vname, err := r.str()
		if err != nil {
			return nil, err
		}
		n, err := r.u32()
		if err != nil {
			return nil, err
		}
		if n == 0 {
			return vname, nil
		}
		if n == 1 {
			v, err := r.value()
			if err != nil {
				return nil, err
			}
			return map[string]any{vname: v}, nil
		}
		payloads := make([]any, 0, n)
		for i := uint32(0); i < n; i++ {
			v, err := r.value()
			if err != nil {
				return nil, err
			}
			payloads = append(payloads, v)
		}
		return map[string]any{vname: payloads}, nil
	case QiBinTagMap:
		n, err := r.u32()
		if err != nil {
			return nil, err
		}
		out := make(map[any]any, n)
		for i := uint32(0); i < n; i++ {
			k, err := r.value()
			if err != nil {
				return nil, err
			}
			v, err := r.value()
			if err != nil {
				return nil, err
			}
			out[k] = v
		}
		return out, nil
	case QiBinTagSome:
		return r.value()
	default:
		return nil, fmt.Errorf("unknown QI_BIN_ABI_V1 tag 0x%02x", tag)
	}
}

// DecodeBinResponse decodes a QI_BIN_ABI_V1 response frame.
func DecodeBinResponse(raw []byte) (any, error) {
	if len(raw) < 2 {
		return nil, fmt.Errorf("truncated QI_BIN_ABI_V1 response")
	}
	if raw[0] != QiBinVersion {
		return nil, fmt.Errorf("unsupported QI_BIN_ABI_V1 version %d", raw[0])
	}
	status := raw[1]
	r := &binReader{b: raw, pos: 2}
	if status == QiBinStatusOK {
		return r.value()
	}
	code, _ := r.str()
	msg, _ := r.str()
	outcome := "source_failure"
	switch status {
	case 1:
		outcome = "invalid_handle"
	case 2, 3:
		outcome = "invalid_input"
	case 4:
		outcome = "limit_exceeded"
	case 5:
		outcome = "cancelled"
	}
	return nil, &RuntimeError{Outcome: outcome, Stage: "run", Code: code, Message: msg}
}
