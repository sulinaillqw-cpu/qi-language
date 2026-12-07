# Qi Runtime Go SDK (`qi_runtime` / cgo)

Lightweight Go `cgo` binding over `crates/qi_runtime_capi` (`qi_runtime_capi.h`).

> Note: The Windows development host used for the 2026-12-07 build does not have a Go toolchain installed, so this Go package is delivered as source-only and has not yet been compiled or run locally via `go test`.

## Usage (on a host with Go + C compiler)

```bash
cargo build --release -p qi_runtime_capi --offline
go test -v ./sdk/go/qi_runtime/...
```
