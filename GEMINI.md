# GEMINI.md — Qi Language Project Rules

## Workspace Topology & Identity
- **Formal name**: Qi Language / 奇语言（奇怪的奇，`qi` CLI, `qi_*` crates, `.qi` source files, `qi.toml` manifests）.
- **Shared VM dependency**: Adjacent workspace `F:\lianyi编程语言` provides `lyi_diagnostics`, `lyi_hir`, `lyi_bytecode`, `lyi_vm`, and `lyi_build` via local path dependencies. Never move or rename `F:\lianyi编程语言` without updating the crate `Cargo.toml` paths.
- **Namespace boundary**: Keep Qi frontend/tooling (`qi_*`) decoupled from Jin's `lyi` frontend while sharing Typed IR, checked bytecode (v10–v13), and the checked VM.

## Engineering & Safety Invariants
- **Cooperative resource control**: All checked VM and SDK invocations must enforce instruction, value-work, slot, depth, cancellation, and deadline limits without leaking partial outputs or corrupting committed state on failure.
- **Storage safety (`qi_inspection_core`)**: SQLite uses `journal_mode=DELETE`, `synchronous=FULL`, `foreign_keys=ON`, `trusted_schema=OFF`. Reject orphaned non-empty `-wal` sidecars before opening. Schema v1 → v2 migrations (`migration.rs`) must create a SHA-256 verified cold backup, validate data through the Qi business engine, upgrade inside `BEGIN IMMEDIATE`, and roll back atomically on any failure.
- **Zero-unsafe CLI (`qi_cli`)**: Preserve `#![forbid(unsafe_code)]` in `qi_cli` and `qi_inspection_core`. Package distribution, HTTP Registry serving, and release verification use Ed25519 root-signed `keys.json` with anti-rollback and revocation lists.
- **No fabricated verification**: Never report untested platforms (physical arm64 / 16 KiB Android devices, macOS/iOS Xcode runs, or external cloud hosts) as verified; separate compile checks from live runtime evidence clearly.

## Standard Commands (Windows PowerShell)
```powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH

# Shared VM tests
cargo test --manifest-path ..\lianyi编程语言\Cargo.toml -p lyi_vm --offline

# Qi workspace full tests
cargo test --workspace --offline

# Unix / macOS local_io cross-compile check (via installed Unix target)
cargo check -p qi_app_runner --target x86_64-linux-android --offline
cargo check -p qi_app_runner --target aarch64-linux-android --offline

# Android APK 16 KiB ELF alignment offline check
python verification/inspection-records/android-device-16kib-check.py --apk dist/qi-inspection-android-431-r2.apk --offline-only
```

## Git Hygiene
- Preserve historical `candidate/*` branches and frozen evidence artifacts under `dist/` and `verification/releases/`.
- Never force-push or push to `origin` without explicit user instruction.
