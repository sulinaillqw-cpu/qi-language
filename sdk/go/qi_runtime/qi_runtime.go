// Package qi_runtime provides Go cgo bindings for Qi's universal C ABI (`qi_runtime_capi`).
// Note: Go compiler toolchain was not present on the Windows build host used during initial authoring,
// so Go cgo tests were not compiled/executed locally; the binding maps 1:1 to `qi_runtime_capi.h`.
package qi_runtime

/*
#cgo CFLAGS: -I${SRCDIR}/../../../crates/qi_runtime_capi/include
#cgo LDFLAGS: -L${SRCDIR}/../../../target/release -L${SRCDIR}/../../../target/debug -lqi_runtime_capi
#include <stdlib.h>
#include "qi_runtime_capi.h"
*/
import "C"
import (
	"encoding/json"
	"fmt"
	"unsafe"
)

type RuntimeError struct {
	Outcome string `json:"outcome"`
	Stage   string `json:"stage"`
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *RuntimeError) Error() string {
	return fmt.Sprintf("[%s:%s] %s", e.Stage, e.Code, e.Message)
}

func takeBuffer(buf C.QiByteBuffer) ([]byte, error) {
	defer C.qi_runtime_buffer_free(buf)
	if buf.ptr == nil || buf.len == 0 {
		return []byte("{}"), nil
	}
	return C.GoBytes(unsafe.Pointer(buf.ptr), C.int(buf.len)), nil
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
	buf := C.qi_runtime_compile((*C.uint8_t)(unsafe.Pointer(&req[0])), C.size_t(len(req)), &outHandle)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, err
	}
	if ok, _ := payload["ok"].(bool); !ok || outHandle <= 0 {
		var rerr RuntimeError
		_ = json.Unmarshal(raw, &rerr)
		return nil, &rerr
	}
	return &Program{handle: int64(outHandle)}, nil
}

func (p *Program) Bind(name string) (*BoundFunction, error) {
	nameBytes := []byte(name)
	var fnHandle C.int64_t
	buf := C.qi_runtime_bind_function(
		C.int64_t(p.handle),
		(*C.uint8_t)(unsafe.Pointer(&nameBytes[0])),
		C.size_t(len(nameBytes)),
		nil,
		0,
		&fnHandle,
	)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, err
	}
	if ok, _ := payload["ok"].(bool); !ok || fnHandle <= 0 {
		var rerr RuntimeError
		_ = json.Unmarshal(raw, &rerr)
		return nil, &rerr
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
	limBytes, err := json.Marshal(map[string]any{
		"timeout_ms":       timeoutMs,
		"max_instructions": maxInstructions,
	})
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
		(*C.uint8_t)(unsafe.Pointer(&argsBytes[0])),
		C.size_t(len(argsBytes)),
		(*C.uint8_t)(unsafe.Pointer(&limBytes[0])),
		C.size_t(len(limBytes)),
		cancelH,
	)
	raw, err := takeBuffer(buf)
	if err != nil {
		return nil, err
	}
	var payload map[string]any
	if err := json.Unmarshal(raw, &payload); err != nil {
		return nil, err
	}
	if ok, _ := payload["ok"].(bool); !ok {
		var rerr RuntimeError
		_ = json.Unmarshal(raw, &rerr)
		return nil, &rerr
	}
	return payload, nil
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
