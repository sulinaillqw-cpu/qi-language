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

## Zero-Rust Native Qi v3.3 Primary Toolchain & Archived Rust Oracle Policy
- **Primary daily stack (0% Rust, 0% Python, 0% CRT)**:
  - Pure-Qi self-hosted bilingual compiler: `native_bootstrap/qi_compiler/src/*.qi` → `native_bootstrap/out/qic_v2.lybc` (`1,252,399 B`, `C2 == C3` SHA-256 `8DD9FE6FA8E17AC819DAF9F5CF1600FF0C2CE44D64FEAC87A2432E464FC234CD`, widened `10000`/`1000000` type ID bases matching `qi_aot_runtime_slim.lyi`, `&`/`%` bitmask/modulo `policy-report` w/ non-zero `!=` + `gcd` + `@modne:` + `overlap_kind` + `lex_entry`, `QI4803` const-expr + `if/else` branch proving, `qi.manifest/1` `missing_value` + fixed-width `min`/`max`, natural-Chinese blocks/loops/elif/`%`/`增加`/`减少`/lists (`建立*清单`/`加入`/`清单长度`/`取出`/`逐项遍历`)/maps (`建立*映射`/`写入`/`映射取值`/`映射包含`/`映射长度`)/functions (`定义`/`返回`/calls)/rules (`规则` -> `pub policy table`)/fullwidth punctuation + self-repairing `QI4802`, structured `check --json` & LSP `code`/`line`/`fix_hint`, enriched `spec --ai --json` with 18 `qi_ext` + 39 CLI commands + `zh_dsl` templates, native Chinese + English `.lybc v16/v17`).
  - Precompiled `QLB1` stdlib package: `native_bootstrap/out/qi_std.qlib` (`14` concrete EN `qi_std/src` modules, `954,465 B`, `TYPEREF_BAD=0`, bound to `qic_v2.lybc` SHA-256 + double CRC-32C + fail-closed fallback + `--no-qlib`; `list`/`set`/`lib` generic templates & `zh/` stay on source fallback while `zh_*` wrappers still pull EN deps via `qi_std.qlib`; `build-qlib` subcommand, `native_bootstrap/jin_runtime/qi_qlib_linker.lyi`).
  - Pure-Jin zero-Rust native runtime & CLI (pinned `jin-0.58.0-self-dev / v54.0` in `native_bootstrap/toolchain.lock.json`, 100% `--strict-unsafe` with zero `--allow-legacy-unsafe` across all 8 Windows binaries + 2 Linux targets; `D_TABLE_LIMIT: token` resolved in Jin `861446d`):
    - Windows x64: `native_bootstrap/out/qi-native.exe` & `native_bootstrap/out/qi_runtime_jin.dll` (PE IAT strictly `['kernel32.dll', 'shell32.dll']`, lock-free 256-slot TLS pools, strict W^X x86-64 JIT, AVX-512F `DLUT1` + `.jinpcc`).
    - Linux x64 (`--target linux-x64 --opt=2`): `native_bootstrap/out/libqi_runtime_jin.so` (`72/72` exports, `ldd` only `libc.so.6`) & `native_bootstrap/out/qi-native-linux` (live-verified on WSL2 Ubuntu 6.6 x86_64 via `native_bootstrap/verify_linux_wsl.ps1`, incl. cross-OS `.qicart v3` verify; non-WSL bare-metal Linux & ARM64 Linux not yet verified).
  - Official libraries: `libraries/qi_std/` (`32/32` tests, 17 EN + 15 ZH modules) and `libraries/qi_ext/` (`18/18` packages in Gate 4, incl. `hanzi5/`, `corpus_contract/`, `crypto_safety/`, `rel_query_guard/`, `prosody_intent/`, `phys_guard/`, and `code_lint/src/gen_stop_guard.qi`).
- **Frozen Rust Oracle Archive (`v1.9-rust-final` tag on `b857bb0`)**:
  - `crates/*.rs` has been removed from the active working tree; only frozen verification binaries (`qi.exe`, `qi_runtime_capi.dll`) remain under `archive/rust-oracle-v1.9-readonly/` for historical reference / cross-checks.
  - Build all new compiler/runtime features directly in Pure-Qi (`native_bootstrap/qi_compiler/src/`) and Pure-Jin (`native_bootstrap/jin_runtime/`).
- **Jin build notes**: When invoking `lyi.exe` (`build` or `library`), run from `$JinRoot` and remove any existing output file first (`D_OUTPUT_EXISTS`). Only `qi_bootstrap_runner.exe` passes `--arena-cap-mb 4096` for its >1 GiB self-compile runtime heap. Jin `0.58.0+` (`861446d`) auto-grows the lexer token table up to `4,194,304` tokens and enforces `--strict-unsafe` by default.

## Standard Commands (Windows PowerShell)
```powershell
# Primary Zero-Rust Zero-Python Native Qi v3.3 build & 26-gate end-to-end verification
pwsh -NoProfile -File native_bootstrap/build-native.ps1 -Verify
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1
pwsh -NoProfile -File native_bootstrap/verify_correctness.ps1

# Reproducible 0%-Rust 0%-Python Oracle Parity, 6-Category H2H Benchmark & 8-Dimension Audit
native_bootstrap/out/qi_verify_native.exe all

# --- Archived Rust Oracle (tag v1.9-rust-final — requires checking out historical tag) ---
# cargo test --manifest-path ..\lianyi编程语言\Cargo.toml -p lyi_vm --offline
# cargo test --workspace --offline
# pwsh -NoProfile -File scripts/verify-enterprise-suite.ps1 -Offline
```

## Git Hygiene
- Preserve historical `candidate/*` branches and frozen evidence artifacts under `dist/` and `verification/releases/`.
- Never force-push or push to `origin` without explicit user instruction.
