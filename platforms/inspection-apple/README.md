# Qi Inspection Apple Bridge (macOS / iOS / iPadOS)

This directory contains the Swift Package and XCFramework build script connecting Apple hosts to the shared `qi_inspection_core` business and SQLite session engine via [`crates/qi_inspection_apple`](../../crates/qi_inspection_apple/src/lib.rs).

## Architecture
- **Shared Qi business rules**: `apps/inspection-records/src/main.qi`
- **Shared Rust session & SQLite core**: `crates/qi_inspection_core`
- **C ABI static/dynamic library**: `crates/qi_inspection_apple` + `include/qi_inspection_apple.h`
- **Swift wrapper**: `Sources/QiInspectionBridge/InspectionBridge.swift`

## Verification Scope
- **Verified on Windows**: Rust C ABI session lifecycle (`qi_inspection_create` / `submit` / `poll` / `cancel` / `close` / `buffer_free`), error guards, and memory ownership via `cargo test -p qi_inspection_apple`.
- **Requires macOS + Xcode**: Running `scripts/build-xcframework.sh`, `swift test`, Xcode archiving, code signing, and on-device macOS/iOS/iPadOS UI verification.
