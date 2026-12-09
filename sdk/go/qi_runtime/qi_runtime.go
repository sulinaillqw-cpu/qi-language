// Package qi_runtime provides Go cgo bindings for Qi's universal C ABI (`qi_runtime_capi`).
package qi_runtime

/*
#cgo CFLAGS: -I${SRCDIR}/../../../crates/qi_runtime_capi/include
#cgo LDFLAGS: -L${SRCDIR}/../../../target/release -L${SRCDIR}/../../../target/debug -lqi_runtime_capi
#include <stdlib.h>
#include "qi_runtime_capi.h"
*/
import "C"
import (
	"encoding/hex"
	"encoding/json"
	"fmt"
	"unsafe"
)

// RuntimeError represents a structured error returned across the Qi C ABI.
type RuntimeError struct {
	Outcome string         `json:"outcome"`
	Stage   string         `json:"stage"`
	Code    string         `json:"code"`
	Message string         `json:"message"`
	Payload map[string]any `json:"-"`
}

func (e *RuntimeError) Error() string {
	return fmt.Sprintf("[%s:%s] %s", e.Stage, e.Code, e.Message)
}

func bytesPtr(b []byte) *C.uint8_t {
	if len(b) == 0 {
		return nil
	}
	return (*C.uint8_t)(unsafe.Pointer(&b[0]))
}

func takeBuffer(buf C.QiByteBuffer) ([]byte, error) {
	defer C.qi_runtime_buffer_free(buf)
	if buf.ptr == nil || buf.len == 0 {
		return []byte("{}"), nil
	}
	return C.GoBytes(unsafe.Pointer(buf.ptr), C.int(buf.len)), nil
}

func parsePayload(raw []byte) (map[string]any, error) {
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, err
	}
	if ok, _ := payload["ok"].(bool); !ok {
		var rerr RuntimeError
		_ = json.Unmarshal(raw, &rerr)
		rerr.Payload = payload
		if rerr.Message == "" {
			rerr.Message = string(raw)
		}
		return nil, &rerr
	}
	return payload, nil
}

func AbiVersion() uint32 {
	return uint32(C.qi_runtime_abi_version())
}

func LiveHandleCount() uint64 {
	return uint64(C.qi_runtime_live_handle_count())
}

type Program struct {
	handle int64
}

type BoundFunction struct {
	programHandle int64
	fnHandle      int64
}

type CancelToken struct {
	handle int64
}

type RuleRegistry struct {
	handle int64
}

func Compile(source string) (*Program, error) {
	req, err := json.Marshal(map[string]any{
		"name":        "src/main.qi",
		"source":      source,
		"include_std": "auto",
	})
	if err != nil {
		return nil, err
	}
	var outHandle C.int64_t
	buf := C.qi_runtime_compile(bytesPtr(req), C.size_t(len(req)), &outHandle)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	if _, err := parsePayload(raw); err != nil {
		return nil, err
	}
	if outHandle <= 0 {
		return nil, fmt.Errorf("compile returned invalid program handle")
	}
	return &Program{handle: int64(outHandle)}, nil
}

func CompileToArtifact(source, name, includeStd string) ([]byte, error) {
	if name == "" {
		name = "src/main.qi"
	}
	if includeStd == "" {
		includeStd = "auto"
	}
	req, err := json.Marshal(map[string]any{
		"name":        name,
		"source":      source,
		"include_std": includeStd,
	})
	if err != nil {
		return nil, err
	}
	buf := C.qi_runtime_compile_to_artifact(bytesPtr(req), C.size_t(len(req)))
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return nil, err
	}
	hexStr, _ := payload["artifact_hex"].(string)
	return hex.DecodeString(hexStr)
}

func LoadArtifact(artifact []byte) (*Program, error) {
	var outHandle C.int64_t
	buf := C.qi_runtime_load_artifact(bytesPtr(artifact), C.size_t(len(artifact)), &outHandle)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	if _, err := parsePayload(raw); err != nil {
		return nil, err
	}
	if outHandle <= 0 {
		return nil, fmt.Errorf("load_artifact returned invalid program handle")
	}
	return &Program{handle: int64(outHandle)}, nil
}

func Keygen() (privatePkcs8Hex string, publicKeyHex string, err error) {
	raw, err := takeBuffer(C.qi_runtime_keygen())
	if err != nil {
		return "", "", err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return "", "", err
	}
	priv, _ := payload["private_pkcs8_hex"].(string)
	pub, _ := payload["public_key_hex"].(string)
	return priv, pub, nil
}

func SignRule(privatePkcs8Hex, tenantID, ruleVersion, payloadKind, payloadUTF8 string) (map[string]any, error) {
	req, err := json.Marshal(map[string]any{
		"private_pkcs8_hex": privatePkcs8Hex,
		"tenant_id":         tenantID,
		"rule_version":      ruleVersion,
		"payload_kind":      payloadKind,
		"payload_utf8":      payloadUTF8,
	})
	if err != nil {
		return nil, err
	}
	raw, err := takeBuffer(C.qi_runtime_sign_rule(bytesPtr(req), C.size_t(len(req))))
	if err != nil {
		return nil, err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return nil, err
	}
	env, _ := payload["envelope"].(map[string]any)
	return env, nil
}

func SignArtifact(privatePkcs8Hex, tenantID, ruleVersion string, artifact []byte) (map[string]any, error) {
	return SignRule(privatePkcs8Hex, tenantID, ruleVersion, "artifact_hex", hex.EncodeToString(artifact))
}

func (p *Program) Bind(name string) (*BoundFunction, error) {
	nameBytes := []byte(name)
	var fnHandle C.int64_t
	buf := C.qi_runtime_bind_function(
		C.int64_t(p.handle),
		bytesPtr(nameBytes),
		C.size_t(len(nameBytes)),
		nil,
		0,
		&fnHandle,
	)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	if _, err := parsePayload(raw); err != nil {
		return nil, err
	}
	if fnHandle <= 0 {
		return nil, fmt.Errorf("bind returned invalid function handle")
	}
	return &BoundFunction{programHandle: p.handle, fnHandle: int64(fnHandle)}, nil
}

func (p *Program) Close() {
	if p.handle > 0 {
		C.qi_runtime_program_free(C.int64_t(p.handle))
		p.handle = 0
	}
}

func (f *BoundFunction) Invoke(args any, timeoutMs int64, maxInstructions uint64, cancel *CancelToken) (map[string]any, error) {
	argsBytes, err := json.Marshal(args)
	if err != nil {
		return nil, err
	}
	lim := map[string]any{}
	if timeoutMs > 0 {
		lim["timeout_ms"] = timeoutMs
	}
	if maxInstructions > 0 {
		lim["max_instructions"] = maxInstructions
	}
	limBytes, err := json.Marshal(lim)
	if err != nil {
		return nil, err
	}
	var cancelH C.int64_t
	if cancel != nil {
		cancelH = C.int64_t(cancel.handle)
	}
	buf := C.qi_runtime_invoke(
		C.int64_t(f.programHandle),
		C.int64_t(f.fnHandle),
		bytesPtr(argsBytes),
		C.size_t(len(argsBytes)),
		bytesPtr(limBytes),
		C.size_t(len(limBytes)),
		cancelH,
	)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	return parsePayload(raw)
}

func (f *BoundFunction) PodLayout() (int, int, error) {
	var inB, outB C.size_t
	rc := int(C.qi_runtime_function_pod_layout(C.int64_t(f.fnHandle), &inB, &outB))
	if rc != 0 {
		return 0, 0, &RuntimeError{Outcome: "invalid_input", Stage: "pod", Code: fmt.Sprintf("QI_POD_%d", rc), Message: fmt.Sprintf("pod layout failed (%d)", rc)}
	}
	return int(inB), int(outB), nil
}

func (f *BoundFunction) InvokePod(inBytes []byte, outCap int, maxInstructions uint64, timeoutMs uint64, cancel *CancelToken) ([]byte, error) {
	outBuf := make([]byte, outCap)
	var written C.size_t
	var cancelH C.int64_t
	if cancel != nil {
		cancelH = C.int64_t(cancel.handle)
	}
	rc := int(C.qi_runtime_invoke_pod(
		C.int64_t(f.fnHandle),
		bytesPtr(inBytes),
		C.size_t(len(inBytes)),
		bytesPtr(outBuf),
		C.size_t(len(outBuf)),
		&written,
		C.uint64_t(maxInstructions),
		C.uint64_t(timeoutMs),
		cancelH,
	))
	if rc != 0 {
		return nil, &RuntimeError{Outcome: "source_failure", Stage: "pod", Code: fmt.Sprintf("QI_POD_%d", rc), Message: fmt.Sprintf("qi_runtime_invoke_pod failed (%d)", rc)}
	}
	return outBuf[:int(written)], nil
}

func (f *BoundFunction) InvokeBin(args []any, maxInstructions uint64, timeoutMs uint64, cancel *CancelToken) (any, error) {
	frame, err := EncodeBinArgs(args)
	if err != nil {
		return nil, err
	}
	var cancelH C.int64_t
	if cancel != nil {
		cancelH = C.int64_t(cancel.handle)
	}
	raw, err := takeBuffer(C.qi_runtime_invoke_bin(
		C.int64_t(f.fnHandle),
		bytesPtr(frame),
		C.size_t(len(frame)),
		C.uint64_t(maxInstructions),
		C.uint64_t(timeoutMs),
		cancelH,
	))
	if err != nil {
		return nil, err
	}
	return DecodeBinResponse(raw)
}

func (f *BoundFunction) Close() {
	if f.fnHandle > 0 {
		C.qi_runtime_function_free(C.int64_t(f.fnHandle))
		f.fnHandle = 0
	}
}

func NewCancelToken() *CancelToken {
	return &CancelToken{handle: int64(C.qi_runtime_cancel_token_create())}
}

func (t *CancelToken) Cancel() {
	if t.handle > 0 {
		C.qi_runtime_cancel_token_cancel(C.int64_t(t.handle))
	}
}

func (t *CancelToken) Close() {
	if t.handle > 0 {
		C.qi_runtime_cancel_token_free(C.int64_t(t.handle))
		t.handle = 0
	}
}

func NewRegistry() (*RuleRegistry, error) {
	h := int64(C.qi_runtime_registry_create())
	if h <= 0 {
		return nil, fmt.Errorf("failed to create multi-tenant registry")
	}
	return &RuleRegistry{handle: h}, nil
}

func (r *RuleRegistry) deployRaw(body map[string]any) (map[string]any, error) {
	req, err := json.Marshal(body)
	if err != nil {
		return nil, err
	}
	raw, err := takeBuffer(C.qi_runtime_registry_deploy(C.int64_t(r.handle), bytesPtr(req), C.size_t(len(req))))
	if err != nil {
		return nil, err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return nil, err
	}
	if dep, ok := payload["deployment"].(map[string]any); ok {
		return dep, nil
	}
	return payload, nil
}

func (r *RuleRegistry) DeploySources(tenantID, ruleVersion, source, includeStd, slot string) (map[string]any, error) {
	if includeStd == "" {
		includeStd = "auto"
	}
	if slot == "" {
		slot = "active"
	}
	return r.deployRaw(map[string]any{
		"mode":         "sources",
		"slot":         slot,
		"tenant_id":    tenantID,
		"rule_version": ruleVersion,
		"source":       source,
		"include_std":  includeStd,
	})
}

func (r *RuleRegistry) DeployArtifact(tenantID, ruleVersion string, artifact []byte, slot string) (map[string]any, error) {
	if slot == "" {
		slot = "active"
	}
	return r.deployRaw(map[string]any{
		"mode":         "artifact_hex",
		"slot":         slot,
		"tenant_id":    tenantID,
		"rule_version": ruleVersion,
		"artifact_hex": hex.EncodeToString(artifact),
	})
}

func (r *RuleRegistry) DeploySignedArtifact(envelope map[string]any, trustedPublicKeyHex, slot string) (map[string]any, error) {
	if slot == "" {
		slot = "active"
	}
	return r.deployRaw(map[string]any{
		"mode":                   "signed_artifact",
		"slot":                   slot,
		"envelope":               envelope,
		"trusted_public_key_hex": trustedPublicKeyHex,
	})
}

func (r *RuleRegistry) PromoteShadow(tenantID string) (map[string]any, error) {
	return r.deployRaw(map[string]any{
		"mode":      "promote_shadow",
		"tenant_id": tenantID,
	})
}

func (r *RuleRegistry) ClearShadow(tenantID string) (bool, error) {
	res, err := r.deployRaw(map[string]any{
		"mode":      "clear_shadow",
		"tenant_id": tenantID,
	})
	if err != nil {
		return false, err
	}
	cleared, _ := res["cleared"].(bool)
	return cleared, nil
}

func (r *RuleRegistry) SetAutoRollback(tenantID string, maxConsecutiveFailures uint64, onLimit, onSource bool) error {
	req, err := json.Marshal(map[string]any{
		"tenant_id":                  tenantID,
		"max_consecutive_failures":   maxConsecutiveFailures,
		"rollback_on_limit_exceeded": onLimit,
		"rollback_on_source_failure": onSource,
	})
	if err != nil {
		return err
	}
	raw, err := takeBuffer(C.qi_runtime_registry_set_policy(C.int64_t(r.handle), bytesPtr(req), C.size_t(len(req))))
	if err != nil {
		return err
	}
	_, err = parsePayload(raw)
	return err
}

func (r *RuleRegistry) SetShadowConfig(tenantID string, samplePercent uint8, maxInstructions, timeoutMs uint64) error {
	shadow := map[string]any{"sample_percent": samplePercent}
	if maxInstructions > 0 {
		shadow["max_instructions"] = maxInstructions
	}
	if timeoutMs > 0 {
		shadow["timeout_ms"] = timeoutMs
	}
	req, err := json.Marshal(map[string]any{
		"tenant_id": tenantID,
		"shadow":    shadow,
	})
	if err != nil {
		return err
	}
	raw, err := takeBuffer(C.qi_runtime_registry_set_policy(C.int64_t(r.handle), bytesPtr(req), C.size_t(len(req))))
	if err != nil {
		return err
	}
	_, err = parsePayload(raw)
	return err
}

func (r *RuleRegistry) Rollback(tenantID string) (map[string]any, error) {
	tb := []byte(tenantID)
	raw, err := takeBuffer(C.qi_runtime_registry_rollback(C.int64_t(r.handle), bytesPtr(tb), C.size_t(len(tb))))
	if err != nil {
		return nil, err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return nil, err
	}
	dep, _ := payload["deployment"].(map[string]any)
	return dep, nil
}

func (r *RuleRegistry) Invoke(tenantID, fnName string, args any, timeoutMs int64, maxInstructions uint64, cancel *CancelToken) (map[string]any, error) {
	lim := map[string]any{}
	if timeoutMs > 0 {
		lim["timeout_ms"] = timeoutMs
	}
	if maxInstructions > 0 {
		lim["max_instructions"] = maxInstructions
	}
	if args == nil {
		args = []any{}
	}
	req, err := json.Marshal(map[string]any{
		"tenant_id": tenantID,
		"function":  fnName,
		"args":      args,
		"limits":    lim,
	})
	if err != nil {
		return nil, err
	}
	var cancelH C.int64_t
	if cancel != nil {
		cancelH = C.int64_t(cancel.handle)
	}
	raw, err := takeBuffer(C.qi_runtime_registry_invoke(C.int64_t(r.handle), bytesPtr(req), C.size_t(len(req)), cancelH))
	if err != nil {
		return nil, err
	}
	return parsePayload(raw)
}

func (r *RuleRegistry) InvokePod(tenantID, fnName string, inBytes []byte, outCap int, maxInstructions uint64, timeoutMs uint64, cancel *CancelToken) ([]byte, error) {
	tBytes := []byte(tenantID)
	fBytes := []byte(fnName)
	outBuf := make([]byte, outCap)
	var written C.size_t
	var cancelH C.int64_t
	if cancel != nil {
		cancelH = C.int64_t(cancel.handle)
	}
	rc := int(C.qi_runtime_registry_invoke_pod(
		C.int64_t(r.handle),
		bytesPtr(tBytes), C.size_t(len(tBytes)),
		bytesPtr(fBytes), C.size_t(len(fBytes)),
		bytesPtr(inBytes), C.size_t(len(inBytes)),
		bytesPtr(outBuf), C.size_t(len(outBuf)),
		&written,
		C.uint64_t(maxInstructions),
		C.uint64_t(timeoutMs),
		cancelH,
	))
	if rc != 0 {
		return nil, &RuntimeError{Outcome: "source_failure", Stage: "pod", Code: fmt.Sprintf("QI_POD_%d", rc), Message: fmt.Sprintf("qi_runtime_registry_invoke_pod failed (%d)", rc)}
	}
	return outBuf[:int(written)], nil
}

func (r *RuleRegistry) InvokeBin(tenantID, fnName string, args []any, maxInstructions uint64, timeoutMs uint64, cancel *CancelToken) (any, error) {
	tBytes := []byte(tenantID)
	fBytes := []byte(fnName)
	frame, err := EncodeBinArgs(args)
	if err != nil {
		return nil, err
	}
	var cancelH C.int64_t
	if cancel != nil {
		cancelH = C.int64_t(cancel.handle)
	}
	raw, err := takeBuffer(C.qi_runtime_registry_invoke_bin(
		C.int64_t(r.handle),
		bytesPtr(tBytes), C.size_t(len(tBytes)),
		bytesPtr(fBytes), C.size_t(len(fBytes)),
		bytesPtr(frame), C.size_t(len(frame)),
		C.uint64_t(maxInstructions),
		C.uint64_t(timeoutMs),
		cancelH,
	))
	if err != nil {
		return nil, err
	}
	return DecodeBinResponse(raw)
}

func (r *RuleRegistry) PrometheusMetrics() (string, error) {
	raw, err := takeBuffer(C.qi_runtime_registry_metrics(C.int64_t(r.handle)))
	if err != nil {
		return "", err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return "", err
	}
	prom, _ := payload["prometheus"].(string)
	return prom, nil
}

func (r *RuleRegistry) RecentAudits(limit int) ([]map[string]any, []map[string]any, error) {
	raw, err := takeBuffer(C.qi_runtime_registry_audits(C.int64_t(r.handle), C.size_t(limit)))
	if err != nil {
		return nil, nil, err
	}
	payload, err := parsePayload(raw)
	if err != nil {
		return nil, nil, err
	}
	return toMapSlice(payload["audits"]), toMapSlice(payload["shadow_diffs"]), nil
}

func toMapSlice(v any) []map[string]any {
	items, ok := v.([]any)
	if !ok {
		return nil
	}
	out := make([]map[string]any, 0, len(items))
	for _, item := range items {
		if m, ok := item.(map[string]any); ok {
			out = append(out, m)
		}
	}
	return out
}

func (r *RuleRegistry) Close() {
	if r.handle > 0 {
		C.qi_runtime_registry_free(C.int64_t(r.handle))
		r.handle = 0
	}
}
