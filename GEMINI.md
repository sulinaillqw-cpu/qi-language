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
  - Pure-Qi self-hosted bilingual compiler: `native_bootstrap/qi_compiler/src/*.qi` → `native_bootstrap/out/qic_v2.lybc` (`1,401,753 B`, `274` fns / `76,353` insts, `C2 == C3` SHA-256 `C183A4B1AD9460409A58333CC3CB07299AECE04F7080E7D226B311A62C73ED02`, version unified to `3.3.0-native`, native structured `check_qi_json` emitting `code`/`line`/`column`/`fix_hint`, widened `10000`/`1000000` type ID bases, `&`/`%` bitmask/modulo `policy-report` w/ non-zero `!=` + `gcd` + `@modne:` + `overlap_kind` + `lex_entry`, Phase 3d `@ne:` + `pol_bound_subsumes` + `QI4803` const-expr + recursive `if/else` & bounded interval branch proving, Phase 3e/3f/3g natural-Chinese records/dotted rules/library imports (`引用`/`导入`)/enums (`枚举`)/`匹配`+`情况`+`默认`/`整数结果`+`成功`/`失败`/`可选整数`+`有值`/`无值`/`fmt --to-qi`/grouping `(...)`/unary `非`/`!`/`-`/block-scoped locals/`fn_ret_tys`/text helpers/list & map set+remove/map params+returns/full `QI4802` `fix_hint` + `explain QI4803`, `qi.manifest/1` `missing_value` + fixed-width `min`/`max`, enriched `spec --ai --json` unified via `qi_meta.lyi`, `qi_cli_diag.lyi`/`qi_cli_crypto_bench.lyi`/`qi_cli_dlut.lyi`/`qi_cli_jqc1.lyi`/`qi_cli_cartridge.lyi`/`qi_cli_hanzi5.lyi`/`qi_cli_hzdoc.lyi`/`qi_cli_media.lyi` split, config-first `find_jin_dir` w/ zero hardcoded sibling path, 256-slot real-TID AOT TLS in `qi_lybc_aot_to_jin.lyi`, native Chinese + English `.lybc v16/v17`).
  - Precompiled `QLB1` stdlib package: `native_bootstrap/out/qi_std.qlib` (`14` concrete EN `qi_std/src` modules, `954,465 B`, `TYPEREF_BAD=0`, bound to `qic_v2.lybc` SHA-256 + double CRC-32C + fail-closed fallback + `--no-qlib`; `list`/`set`/`lib` generic templates & `zh/` stay on source fallback while `zh_*` wrappers still pull EN deps via `qi_std.qlib`; `src_benefits_from_qlib()` gates activation; `build-qlib` subcommand, `native_bootstrap/jin_runtime/qi_qlib_linker.lyi`).
  - Pure-Jin zero-Rust single-core native runtime & CLI (pinned `jin-0.59.0-self-dev / v55.11`, commit `98428e0` incl. `035ab40` strict RFC 3629 `hz5_security_normalize`, `eee9e00` Linux x64 SysV AVX-512F `DLUT1`, `9744f76` `ac_simd` portable fallback/`AC_FLAG_ASCII_CI`, `baremetal-arm64` EL1, `181eb37` `.hz5p v1`, `efb61e5` `HZ5P2`/aligned `VGF64`/`HSV48`, `5a7a1cf`/`57b9d5f` 8-slot open-dict packers, `e717e7f` `vgf1_to_qi_policy_frame64`, `745bf5c` frozen `PERCEPT_*`/`AFF_*`, `5393278` `hz5_lookup_word_idx`/`hz5_id_from_char_cp`, `fc06a23` `ac_simd_free` portable handle guard, `2d2b8cd` streaming SHA-NI/`hz53_l1_pack_off`, `db3eae6` `QICART4` 384B + 64-bit `cap_mask`, `e553db0` `jin_native_media.lyi`, & `98428e0` `hz53_open_mmap` `db[80..312]` fix/`dwDSLoc` sizing doc stdlib in `native_bootstrap/toolchain.lock.json`, 4 GiB compiler Arena + `region`/token reuse, 100% `--strict-unsafe` with zero `--allow-legacy-unsafe` across all 8 Windows binaries + 3 Linux targets; `qi-native` has **0** static `std/qi_*.lyi` imports and dynamically dispatches via `qi_rt_client.lyi` using `raw_global_cas` slot `31` — registered in `qi_meta.lyi` and Jin `docs/RAW_GLOBAL_REGISTRY.md` (`1c9e748`, dual-semantics with `uefi-x64` `target==9` `EFI_SYSTEM_TABLE`); allocate any future new Qi slots from `32..63`):
    - Windows x64: `native_bootstrap/out/qi-native.exe` (`4,771,328 B`), `native_bootstrap/out/qi_runtime_jin.dll` (`2,313,216 B`, `127` exports = `72` untouched legacy + `55` `qi_runtime_rt_*` incl. `QICART4`, required sibling of `qi-native.exe`), & `native_bootstrap/out/qic_v2_aot.dll` (`3,185,152 B`). PE IAT strictly `['kernel32.dll', 'shell32.dll']`, lock-free 256-slot TLS pools, strict W^X x86-64 JIT, AVX-512F `DLUT1` + `.jinpcc`, native-first `media inspect|verify` (`WXLYR1`/`WXPRG1`/`WXV1`/`WYF1`/`WYF2`).
    - Linux x64 (`--target linux-x64 --opt=2`): `native_bootstrap/out/libqi_runtime_jin.so` (`2,294,472 B`, `127` exports = `72` legacy + `55` `qi_runtime_rt_*`, `ldd` only `libc.so.6`), `native_bootstrap/out/qic_v2_aot.so` (`3,191,496 B`, `ldd` only `libc.so.6`), & `native_bootstrap/out/qi-native-linux` (`4,575,944 B`). Live-verified on WSL2 Ubuntu 6.6 x86_64 via hardened `native_bootstrap/verify_linux_wsl.ps1` (strict assertions on `avx512=1`, `.jinpcc`, Phase 3g SHA parity + run, multi-arg `run-artifact` + `rc=2` exit `12`, `jqc1` tamper exit `3`, cross-OS `.qicart v3`/`v4`, `qi_std 32/32`, `policy-report`, `replay 30/30`, `hanzi5`; non-WSL bare-metal Linux & ARM64 Linux not yet verified).
  - Official libraries: `libraries/qi_std/` (`32/32` tests, 17 EN + 15 ZH modules) and `libraries/qi_ext/` (`18/18` packages in Gate 4, incl. `hanzi5/`, `corpus_contract/`, `crypto_safety/`, `rel_query_guard/`, `prosody_intent/`, `phys_guard/`, and `code_lint/src/gen_stop_guard.qi`).
- **Frozen Rust Oracle Archive (`v1.9-rust-final` tag on `b857bb0`)**:
  - `crates/*.rs` has been removed from the active working tree; only frozen verification binaries (`qi.exe`, `qi_runtime_capi.dll`) remain under `archive/rust-oracle-v1.9-readonly/` for historical reference / cross-checks.
  - Build all new compiler/runtime features directly in Pure-Qi (`native_bootstrap/qi_compiler/src/`) and Pure-Jin (`native_bootstrap/jin_runtime/`).
- **Jin build notes**: When invoking `lyi.exe` (`build` or `library`), run from `$JinRoot` and remove any existing output file first (`D_OUTPUT_EXISTS`). Jin `0.59.0+` (`07cf31b`) defaults to `--arena-cap-mb 4096`, auto-grows lexer tokens up to `4,194,304`, enforces `--strict-unsafe` by default, and exempts only `qi_runtime_*` exports from `D_EXPORT_EFFECT` (`85_export_contract.lyi:31`). `qi_bootstrap_runner.exe` still passes `--arena-cap-mb 4096` explicitly for its self-compile runtime heap.

## Standard Commands (Windows PowerShell)
```powershell
# Primary Zero-Rust Zero-Python Native Qi v3.3 build & 29-gate end-to-end verification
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
