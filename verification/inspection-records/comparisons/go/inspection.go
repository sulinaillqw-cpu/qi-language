package main

import (
	"bytes"
	"encoding/json"
	"fmt"
	"io"
	"math"
	"os"
	"sort"
	"strconv"
	"strings"
	"unicode/utf8"
)

const maxImportBytes = 16 * 1024 * 1024
const maxRecords = 1000

type ContractError struct {
	Code  string `json:"code"`
	Layer string `json:"layer"`
}

func (e *ContractError) Error() string { return e.Layer + ": " + e.Code }

func invalid(code string) error  { return &ContractError{code, "input"} }
func business(code string) error { return &ContractError{code, "business"} }

type Draft struct {
	Title    string `json:"title"`
	Category string `json:"category"`
	Status   string `json:"status"`
	Notes    string `json:"notes"`
}

type Record struct {
	ID int64 `json:"id"`
	Draft
}

type Snapshot struct {
	FormatVersion int64    `json:"format_version"`
	NextID        int64    `json:"next_id"`
	Records       []Record `json:"records"`
}

// encoding/json replaces lone escaped surrogates. Check escapes before decoding
// so input that cannot represent Unicode scalars is rejected without replacement.
func checkEscapedScalars(raw []byte) error {
	inString := false
	for i := 0; i < len(raw); i++ {
		if raw[i] == '"' {
			inString = !inString
			continue
		}
		if !inString || raw[i] != '\\' {
			continue
		}
		i++
		if raw[i] != 'u' {
			continue
		}
		code, _ := strconv.ParseUint(string(raw[i+1:i+5]), 16, 16)
		i += 4
		if code >= 0xDC00 && code <= 0xDFFF {
			return invalid("InvalidUnicodeScalar")
		}
		if code < 0xD800 || code > 0xDBFF {
			continue
		}
		if i+6 >= len(raw) || raw[i+1] != '\\' || raw[i+2] != 'u' {
			return invalid("InvalidUnicodeScalar")
		}
		low, err := strconv.ParseUint(string(raw[i+3:i+7]), 16, 16)
		if err != nil || low < 0xDC00 || low > 0xDFFF {
			return invalid("InvalidUnicodeScalar")
		}
		i += 6
	}
	return nil
}

func decodeValue(decoder *json.Decoder, depth int) (any, error) {
	if depth > 128 {
		return nil, invalid("InvalidJson")
	}
	token, err := decoder.Token()
	if err != nil {
		return nil, invalid("InvalidJson")
	}
	delimiter, compound := token.(json.Delim)
	if !compound {
		return token, nil
	}
	if delimiter == '{' {
		object := map[string]any{}
		for decoder.More() {
			keyToken, err := decoder.Token()
			if err != nil {
				return nil, invalid("InvalidJson")
			}
			key, ok := keyToken.(string)
			if !ok {
				return nil, invalid("InvalidJson")
			}
			if _, exists := object[key]; exists {
				return nil, invalid("DuplicateJsonKey")
			}
			value, err := decodeValue(decoder, depth+1)
			if err != nil {
				return nil, err
			}
			object[key] = value
		}
		if _, err := decoder.Token(); err != nil {
			return nil, invalid("InvalidJson")
		}
		return object, nil
	}
	if delimiter == '[' {
		array := []any{}
		for decoder.More() {
			value, err := decodeValue(decoder, depth+1)
			if err != nil {
				return nil, err
			}
			array = append(array, value)
		}
		if _, err := decoder.Token(); err != nil {
			return nil, invalid("InvalidJson")
		}
		return array, nil
	}
	return nil, invalid("InvalidJson")
}

func ParseJSON(raw []byte) (any, error) {
	if len(raw) > maxImportBytes {
		return nil, invalid("ImportTooLarge")
	}
	if !utf8.Valid(raw) {
		return nil, invalid("InvalidUtf8")
	}
	if !json.Valid(raw) {
		return nil, invalid("InvalidJson")
	}
	if err := checkEscapedScalars(raw); err != nil {
		return nil, err
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	value, err := decodeValue(decoder, 0)
	if err != nil {
		return nil, err
	}
	if _, err := decoder.Token(); err != io.EOF {
		return nil, invalid("InvalidJson")
	}
	return value, nil
}

func ReadJSON(path string) (any, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	raw, err := io.ReadAll(io.LimitReader(file, maxImportBytes+1))
	if err != nil {
		return nil, err
	}
	return ParseJSON(raw)
}

func requireObject(value any, keys ...string) (map[string]any, error) {
	object, ok := value.(map[string]any)
	if !ok || len(object) != len(keys) {
		return nil, invalid("InvalidShape")
	}
	for _, key := range keys {
		if _, ok := object[key]; !ok {
			return nil, invalid("InvalidShape")
		}
	}
	return object, nil
}

func integer(value any) (int64, error) {
	number, ok := value.(json.Number)
	if !ok {
		return 0, invalid("InvalidInteger")
	}
	result, err := strconv.ParseInt(string(number), 10, 64)
	if err != nil {
		return 0, invalid("InvalidInteger")
	}
	return result, nil
}

func field(value any, name string, limit int, required bool) (string, error) {
	text, ok := value.(string)
	if !ok {
		return "", invalid("InvalidType")
	}
	if !utf8.ValidString(text) {
		return "", invalid("InvalidUnicodeScalar")
	}
	bad := utf8.RuneCountInString(text) > limit || strings.ContainsRune(text, 0)
	if required {
		bad = bad || strings.Trim(text, " \t") == "" || strings.ContainsAny(text, "\r\n")
	}
	if bad {
		return "", business("Invalid" + name)
	}
	return text, nil
}

func parseDraft(object map[string]any) (Draft, error) {
	var draft Draft
	var err error
	if draft.Title, err = field(object["title"], "Title", 120, true); err != nil {
		return draft, err
	}
	if draft.Category, err = field(object["category"], "Category", 40, true); err != nil {
		return draft, err
	}
	if draft.Notes, err = field(object["notes"], "Notes", 2000, false); err != nil {
		return draft, err
	}
	status, ok := object["status"].(string)
	if !ok || (status != "open" && status != "resolved") {
		return draft, invalid("InvalidStatus")
	}
	draft.Status = status
	return draft, nil
}

func Restore(value any) (Snapshot, error) {
	state := Snapshot{Records: []Record{}}
	root, err := requireObject(value, "format_version", "next_id", "records")
	if err != nil {
		return state, err
	}
	if state.FormatVersion, err = integer(root["format_version"]); err != nil {
		return state, err
	}
	if state.FormatVersion != 1 {
		return state, invalid("UnsupportedFormatVersion")
	}
	if state.NextID, err = integer(root["next_id"]); err != nil {
		return state, err
	}
	if state.NextID < 1 {
		return state, business("InvalidNextId")
	}
	rows, ok := root["records"].([]any)
	if !ok {
		return state, invalid("InvalidType")
	}
	if len(rows) > maxRecords {
		return state, business("RecordLimitExceeded")
	}
	seen := map[int64]bool{}
	var largest int64
	for _, row := range rows {
		object, err := requireObject(row, "id", "title", "category", "status", "notes")
		if err != nil {
			return state, err
		}
		id, err := integer(object["id"])
		if err != nil {
			return state, err
		}
		if id < 1 || id == math.MaxInt64 {
			return state, business("InvalidId")
		}
		draft, err := parseDraft(object)
		if err != nil {
			return state, err
		}
		if seen[id] {
			return state, business("DuplicateId")
		}
		seen[id] = true
		if id > largest {
			largest = id
		}
		state.Records = append(state.Records, Record{id, draft})
	}
	if state.NextID <= largest {
		return state, business("InvalidNextId")
	}
	sort.Slice(state.Records, func(i, j int) bool { return state.Records[i].ID < state.Records[j].ID })
	return state, nil
}

func ReadSnapshot(path string) (Snapshot, error) {
	value, err := ReadJSON(path)
	if err != nil {
		return Snapshot{}, err
	}
	return Restore(value)
}

func Apply(state Snapshot, step map[string]any, readSnapshot func(string) (Snapshot, error)) (Snapshot, any, error) {
	operation, _ := step["operation"].(string)
	switch operation {
	case "cancel_draft":
		return state, nil, nil
	case "export":
		return state, state, nil
	case "import_replace":
		path, ok := step["snapshot"].(string)
		if !ok {
			return state, nil, invalid("InvalidType")
		}
		candidate, err := readSnapshot(path)
		if err != nil {
			return state, nil, err
		}
		return candidate, nil, nil
	case "filter":
		query, err := requireObject(step["query"], "title_contains", "category", "status")
		if err != nil {
			return state, nil, err
		}
		title, ok := query["title_contains"].(string)
		if !ok {
			return state, nil, invalid("InvalidType")
		}
		for _, name := range []string{"category", "status"} {
			if query[name] != nil {
				if _, ok := query[name].(string); !ok {
					return state, nil, invalid("InvalidType")
				}
			}
		}
		matches := []Record{}
		for _, record := range state.Records {
			if strings.Contains(record.Title, title) && (query["category"] == nil || query["category"] == record.Category) && (query["status"] == nil || query["status"] == record.Status) {
				matches = append(matches, record)
			}
		}
		return state, matches, nil
	case "add", "edit":
		object, err := requireObject(step["draft"], "title", "category", "status", "notes")
		if err != nil {
			return state, nil, err
		}
		draft, err := parseDraft(object)
		if err != nil {
			return state, nil, err
		}
		candidate := state
		candidate.Records = append([]Record{}, state.Records...)
		if operation == "add" {
			if len(state.Records) >= maxRecords {
				return state, nil, business("RecordLimitExceeded")
			}
			if state.NextID == math.MaxInt64 {
				return state, nil, business("IdExhausted")
			}
			draft.Status = "open"
			candidate.Records = append(candidate.Records, Record{state.NextID, draft})
			candidate.NextID++
			return candidate, nil, nil
		}
		id, err := integer(step["id"])
		if err != nil {
			return state, nil, err
		}
		for index, record := range candidate.Records {
			if record.ID == id {
				candidate.Records[index].Draft = draft
				return candidate, nil, nil
			}
		}
		return state, nil, business("RecordNotFound")
	default:
		return state, nil, fmt.Errorf("unknown operation %q", operation)
	}
}
