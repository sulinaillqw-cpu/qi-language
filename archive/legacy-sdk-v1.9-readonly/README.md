# Archived Legacy v1.9 Rust C ABI SDKs (`node`, `go`, `java`, `dotnet`)

These language bindings were written against the archived `v1.9-rust-final` (`b857bb0`) Rust `qi_runtime_capi.dll` ABI and were moved out of the active root `sdk/` directory in **Qi v4.1 (`4.1.0-native`)**.

For active Zero-Rust Native Qi v4.1+ host integration, use:
- Pure-Jin zero-glue bridge: `qi-native bindgen --lang jin-bridge <file.qi> -o bridge.lyi`
- Jin 2.0 5D twin fusion: `contract import "*.qicart"` (`.qicart v4` + `qi.manifest/1`)
- Native C ABI (`127` exports): `native_bootstrap/out/qi_runtime_jin.h` + `qi_runtime_jin.dll` / `libqi_runtime_jin.so`
- Bare-metal Ring-0 AOT: `qi-native build <file.qi> --target baremetal-x64|baremetal-arm64 --entry <fn> -o out.lyi`
