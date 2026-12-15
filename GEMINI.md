# GEMINI.md — Qi Language Project Rules

## Workspace Topology & Strategic Positioning
- **Formal name**: Qi Language / 奇语言（奇怪的奇，`qi` CLI, `qi_*` crates, `.qi` source files, `qi.toml` manifests）.
- **Two-language division of labor**:
  - **Qi（奇语言）** is a full-fledged programming language for developers building software, tools, interaction layers, business/AI-guardrail systems, and applications that bridge **human/user intent ↔ computing systems（人语言/用户语言 ↔ 计算语言）**. Current policy/guardrail/MCP/cartridge packs are a verified first domain subset of this larger mission, not its ceiling.
  - **Jin（金语言，`F:\lianyi编程语言`）** focuses on **computing language ↔ machine/hardware（计算语言 ↔ 机器语言）** (low-level native kernels, SIMD, region memory/VRAM, GPU/CUDA, codecs, OS primitives).
  - **Shared VM dependency & synergy**: Adjacent workspace `F:\lianyi编程语言` provides `lyi_diagnostics`, `lyi_stdlib`, `lyi_hir`, `lyi_bytecode`, `lyi_vm`, and `lyi_build` via local path dependencies. Never move or rename `F:\lianyi编程语言` without updating the crate `Cargo.toml` paths. Improvements to the shared VM/bytecode (v10–v16, VM-1/VM-2) lift both Qi and Jin together.
- **Namespace boundary**: Keep Qi frontend/tooling (`qi_*`) decoupled from Jin's `lyi` frontend while sharing Typed IR, checked bytecode (v10–v16), and the checked VM (`lyi_vm`).

## Engineering, Safety & Non-Regression Invariants
- **Preserve existing advantages while scaling up**: Every new language feature, data structure, capability ecosystem addition, or Qi↔Jin interop channel MUST be verified against existing moats so scaling Qi never erodes what already makes it strong:
  1. Pure core remains `#![forbid(unsafe_code)]`, deterministic, and resource-bounded; external I/O/network/storage/model calls go only through explicit metered capability gateways sharing the same `CancellationToken` and absolute `deadline`.
  2. Re-run exact limit/cancellation/zero-leak gates (`live_handles = 0`) and pure-VM / JIT / replay / concurrency benchmarks after major additions to catch regressions early.
- **Cooperative resource control**: All checked VM (`lyi_vm`), JIT (`qi_jit` x86-64 & AArch64), and SDK invocations must enforce instruction, value-work, slot, depth, cancellation, and deadline limits without leaking partial outputs or corrupting committed state on failure.
- **Storage safety (`qi_inspection_core`)**: SQLite uses `journal_mode=DELETE`, `synchronous=FULL`, `foreign_keys=ON`, `trusted_schema=OFF`. Reject orphaned non-empty `-wal` sidecars before opening. Schema v1 → v2 migrations (`migration.rs`) must create a SHA-256 verified cold backup, validate data through the Qi business engine, upgrade inside `BEGIN IMMEDIATE`, and roll back atomically on any failure.
- **Zero-unsafe core (`qi_cli`, `qi_frontend`, `qi_host_sdk`, `qi_inspection_core`, `lyi_vm`)**: Preserve `#![forbid(unsafe_code)]` across these crates; confine W^X executable-memory emission strictly to `crates/qi_jit`. Package distribution, HTTP Registry serving, and release verification use Ed25519 root-signed `keys.json` with anti-rollback and revocation lists.
- **No fabricated verification**: Never report untested platforms (physical arm64 / 16 KiB Android devices, macOS/iOS Xcode runs, or external cloud hosts) as verified; separate compile checks from live runtime evidence clearly.

## Zero-Rust Native Qi v2.0 Primary Toolchain & Option A Rust Archive Policy
- **Primary daily stack (0% Rust, 0% CRT)**:
  - Pure-Qi self-hosted bilingual compiler: `native_bootstrap/qi_compiler/src/*.qi` → `native_bootstrap/out/qic_v2.lybc` (`C2 == C3` SHA-256 fixpoint, native Chinese + English `.lybc v16/v17`).
  - Pure-Jin zero-Rust native runtime & CLI: `native_bootstrap/jin_runtime/*.lyi` → `native_bootstrap/out/qi-native.exe` & `native_bootstrap/out/qi_runtime_jin.dll` (PE IAT strictly `['kernel32.dll', 'shell32.dll']`, lock-free 64-slot TLS pools, strict W^X x86-64 JIT, official `hanzi5` Projected-SoA/SWAR + 5th-State `SenseSpan`).
  - Official Chinese Five-State package: `libraries/qi_ext/hanzi5/`.
- **Option A Frozen Rust Oracle Archive (`v1.9-rust-final` tag on `b857bb0`)**:
  - Do NOT delete `crates/*.rs` — keep them untouched on disk as the frozen verification oracle / historical reference.
  - Do NOT add new features to Rust `crates/*.rs` in routine development; build new compiler/runtime features directly in Pure-Qi (`native_bootstrap/qi_compiler/src/`) and Pure-Jin (`native_bootstrap/jin_runtime/`).
- **Jin `0.42.0+` build notes**: When invoking `F:\lianyi编程语言\bin\lyi.exe` (`build` or `library`), run from `F:\lianyi编程语言` and remove any existing output file first (`D_OUTPUT_EXISTS`). The legacy `0.41.0` `ctx[464]` `.reloc` collision workaround (`--arena-cap-mb 262144`) is fixed in Jin `0.42.0+` (`ctx[7944]`); only `qi_bootstrap_runner.exe` passes `--arena-cap-mb 4096` for its >1 GiB self-compile runtime heap.

## Standard Commands (Windows PowerShell)
```powershell
# Primary Zero-Rust Zero-Python Native Qi v2.4 end-to-end verification (strips cargo/rustc & python from PATH!)
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1

# Reproducible 0%-Rust 0%-Python Oracle Parity, 6-Category H2H Benchmark & 8-Dimension Audit
native_bootstrap/out/qi_verify_native.exe all

# --- Frozen Rust Oracle (Option A Archive, tag v1.9-rust-final — reference / cross-check only) ---
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH

# Shared VM tests
cargo test --manifest-path ..\lianyi编程语言\Cargo.toml -p lyi_vm --offline

# Qi workspace full tests
cargo test --workspace --offline

# 20-gate enterprise verification suite (static CRT)
$env:RUSTFLAGS = '-C target-feature=+crt-static'
pwsh -NoProfile -File scripts/verify-enterprise-suite.ps1 -Offline

# Automated moat non-regression gate & reproducible benchmarks (cold-start + hot-path + Jin Tier-2 interop)
python scripts/verify-no-regression.py --qi-bin target/release/qi.exe --with-release-perf
pwsh -NoProfile -File scripts/bench/cold-start.ps1
pwsh -NoProfile -File scripts/bench/run-all.ps1
pwsh -NoProfile -File scripts/verify-jin-tier2-interop.ps1

# Unix / macOS / Android cross-compile checks
cargo check -p qi_app_runner --target x86_64-linux-android --offline
cargo check -p qi_app_runner --target aarch64-linux-android --offline
cargo check -p qi_jit --target aarch64-linux-android --offline
cargo build -p qi_wasm --target wasm32-unknown-unknown --release --offline

# Android APK 16 KiB ELF alignment offline check
python verification/inspection-records/android-device-16kib-check.py --apk dist/qi-inspection-android-431-r2.apk --offline-only
```

## Git Hygiene
- Preserve historical `candidate/*` branches and frozen evidence artifacts under `dist/` and `verification/releases/`.
- Never force-push or push to `origin` without explicit user instruction.
