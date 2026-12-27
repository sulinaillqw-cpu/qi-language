# Qi 4.1.0-native

Qi is a self-hosted bilingual programming language built as the deterministic bridge between **human / AI intent and computing systems** — spanning natural Chinese sentences, checked `.lybc v17` policy tables, and **Qi v4.1's 5D Intent / Bulk Anchor / Relational (`COL op COL` + linear sum) Green-Curl prover (`QI4901`–`QI4905`), 4D Full-Statement Bounded Flow (zero-alloc pipes across `let`/`return`/`assign`/`if`/`else if`/`while`/`assert` with `take_while`/`sum`/`min`/`max`, O(1) streaming cursors with `_steps`/`_reset`, deterministic parallel collapse), Five-Family Standard Library (`sense`/`units`/`green`/`flow`/`lower`), bare-metal Ring-0 `green_5d`/`phys_guard` AOT (`x64 == arm64`), and live Jin 2.0 `contract import "*.qicart"` POD twin fusion**.

The compiler is written in Qi (`C2 == C3` SHA-256 fixpoint). The native CLI, W^X JIT, AVX-512F `DLUT1`, and R3 lock-free runtime use Jin. Building and verifying this Windows x64 (`38/38` gates + `177` correctness + `37/37` `qi_std` + `19/19` `qi_ext`) and WSL2 Ubuntu 6.6 x86_64 toolchain is **0% Rust, 0% Python, 0% CRT** (requiring only PowerShell 7 plus the pinned Jin toolchain; bare-metal non-WSL Linux and ARM64 Linux remain unverified). Native hosts integrate via pure-Jin bridges (`qi-native bindgen --lang jin-bridge`), Jin 2.0 `contract import "*.qicart"`, bare-metal AOT (`--target baremetal-x64|baremetal-arm64`), or C ABI (`qi_runtime_jin.h`, `127` exports); legacy v1.9 Rust C ABI bindings are archived under `archive/legacy-sdk-v1.9-readonly/`.

`.qicart v3` / `.qicart v4` binary zero-copy cartridge verification/loading is **fail-closed**: empty trusted keys are rejected (`rc=8`), comma-separated key rotation and `--revoked-key-ids` (`rc=9`) are enforced; v3 (320B header) rejects `--allow-permission` (`rc=10`), while **v4 (384B header)** enforces signed 64-bit `cap_mask` (auto-inherited from v4.0 `intent`/`bulk_anchor` `budget`/`caps` or passed via `--allow-cap-mask`/`--allow-permission`, rejecting unauthorized bits with `rc=11`) and `--min-revocation-epoch` (`rc=12`). Native-first `qi-native media inspect|verify <file>` verifies native `WXLYR1`/`WXPRG1`/`WXV1`/`WYF1`/`WYF2` containers (CRC-32C + SHA-256) and identifies interop `PNG`/`MP4`. AI-native tooling includes `@range(lo..=hi)` / `@范围` (`qi.manifest/1` + `QI4803`), compile-time `AC_FLAG_ASCII_CI=2`, `qi-native fix --apply --json`, `qi-native explain QI4801..QI4905`, `qi-native new <dir> --v4` + `qi.toml` directory `check`/`build`/`run`, and a 10-tool `qi-native mcp` sandbox.

Set `JIN_ROOT` to your authorized Jin installation and run `./native_bootstrap/build-native.ps1 -Verify`. Try `./native_bootstrap/out/qi-native.exe new my_v4_app --v4 && ./native_bootstrap/out/qi-native.exe run my_v4_app` or `./native_bootstrap/out/qi-native.exe run examples/中文购物.qi`. The prebuilt Windows package uses `bin/qi.exe`. See [build instructions](native_bootstrap/README.md), [Chinese sentence grammar](docs/QUICKSTART.md), and [HZDC1 & replay guide](docs/HZDOC.md).

<details>
<summary>Archived releases and historical benchmarks. These instructions predate the current native toolchain.</summary>

# Qi (奇语言 / 鳍) v1.9.0

**Qi** is a **deterministic, zero-`unsafe`, bounded-resource policy, rule, and controlled-application programming language** designed for bridging **human intent / business rules / AI guardrails ↔ computing systems** — paired with **Jin** (low-level computing ↔ hardware / native OS I/O & kernels) over a shared Typed IR, checked bytecode (`v10–v17`), and high-performance VM.

> **Honest Scope**: Qi excels as an embedded policy/rule/AI-guardrail engine, deterministic business validator, and microsecond control plane coupled to Jin native kernels. Qi deliberately omits implicit filesystem, socket, and wall-clock side effects; for unconstrained OS/network backends, use metered host `CapabilityGateway` bridges or Jin.

[中文文档](README.md) · [Language Reference](docs/language-reference/REFERENCE.md) · [Repo & Doc Index](docs/REPO_INDEX.md) · [Dist Bundles](dist/README.md) · [Reproducible Benchmarks](scripts/bench/README.md) · [AI Reference (`llms.txt`)](llms.txt) · [Quickstart](docs/QUICKSTART.md) · [Browser WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/)

---

## Why Qi?

Embedding Python/JavaScript inside production services or AI agent gateways risks infinite loops, ReDoS regex stalls, accidental filesystem/network side effects, and unsafe rule rollouts. Qi solves all of these by design:

1. **Hard Cooperative Bounds (Unified in v1.6.1)**: Every execution enforces instruction, `value_work`, memory slot, call depth, cancellation token, and wall-clock deadline limits. Default `qi run` applies a uniform **50,000,000 instructions / 10,000 ms** limit across both scalar and v13–v16 bytecode (eliminating the hidden 100k cliff and automatically halting `while true {}`), while `qi run --bounded` defaults to **100,000 instructions / 1,000 ms** — both tunable via `--max-instructions N` and `--timeout-ms M`.
2. **584 MIPS Pure Interpreter (`lyi_vm`, Exact-Accounting Superinstructions + Zero-`unsafe` TLS Value Pool) + Zero-Hash Dual-Arch Unboxed Frame JIT & `.qiaot` Native AOT (`qi_jit`)**: `#![forbid(unsafe_code)]` across CLI, frontend, host SDK, `lyi_stdlib`, and `lyi_vm` (8-byte `CompactOp` stream, 32-instruction register-batched accounting, register-cached `peak_ops`, 6 jump-target-safe exact-accounting superinstructions incl. zero-`Arc`-clone struct field reads, bounded TLS slab reuse, and Bytecode `v16` SWAR `tzcnt` + 2-byte L1-filtered AC/JSON/SSRF primitives — lifting pure-interpreter `lcg_10k` to **`584.5 MIPS` 1T / `7,873.0 MIPS` 32T** and `interface` 32T to **`113,781 RPS`**). Paired with isolated zero-dependency **x86-64 & AArch64 Unboxed Frame/POD JIT (dense O(1) `FunctionId` dispatch tables, zero SipHash: `policy table` `44–49 ns` / `347.75M RPS`, `80B+32B→80B` `57 ns` / `248.37M RPS`) + Host Call Trampoline + SHA-256-sealed `.qiaot` Native AOT** under a bounded **16 MiB / 128-program LRU resident cache**.
3. **Zero-Glue Host Contracts, Unified `.qicart` v2 Cartridges, Embeddable `AgentLoop` (`v2.0-M1`) & Cold-Start / Math Bus Evolution (`v1.6.1–v1.9.0`)**:
   - **`v2.0-M2` + RFC-QI-01 / 02 / 03 (W^X JIT Zero-Copy `BytesView` + Auto-AC, Dual-Track Zero-Drift Jin Bridge, Hardware-Agnostic `compute_policy`, Generic `rust-bridge` & Pure-Jin Zero-Rust Ed25519)**:
     - **RFC-QI-01 (True `.lybc v17`, First-Class Non-Escaping `BytesView`, Compile-Time Section 5 `.rodata_tbl` Auto-AC & Dual-Arch W^X JIT)**: Preserves 100% `.lybc v10–v16` wire compatibility (`qi build --artifact-version 16|17`), `#![forbid(unsafe_code)]` across `lyi_stdlib`/`lyi_vm`/`qi_host_sdk`/`qi_cli`, and never exposes raw pointers in `.qi`; introduces first-class opaque read-only **`BytesView`** (`.len()`, `.is_empty()`, `.byte_at(i)`, `.contains(...)`, raw non-UTF-8 binary slices; statically non-escaping across returns/structs/enums/lists/maps/closures via `QI4603` + bytecode verifier), `.lybc v17` Section 5 `.rodata_tbl` (`U32Array` & `AcDfaV1`), and 4 checked read-only opcodes (`LoadViewU8 (102)`, `LoadRodataU32 (103)`, `ViewLen (104)`, `ScanRodataAc (105)`). x86-64 W^X JIT emits pre-scaled direct byte-offset **`AcDfaFast16`** (single 4-cycle `[rax+rdx]` L1 step + 4× unrolled root-skip + 256B cooperative fuel/cancel checks), while AArch64 W^X JIT reaches full emitter/unit-test/`aarch64-linux-android` cross-compile parity with ±4 GiB `ADRP+ADD` `.rodata` relocations (live ARM64 execution pending ARM64 hardware/CI). Static-CRT Release 50-rule Auto-AC × 128B × 1M calls: **`BytesView` 1T `117.6 ns` (`8.50M RPS` ↑↑)**, **`String` 1T `118.4 ns` (`8.45M RPS` ↑↑)**, **32T `131.26M RPS` (`15.54×` ↑↑↑)**, unified mixed POD+View gateway (`16B cfg + 128B view -> 32B POD`) **`175.2 ns` (`5.71M RPS` ↑↑)**, `0 B` drift, 100% JIT ⇄ `lyi_vm` parity including raw non-UTF-8 and OOB (`LYI5027`/`status=6`, `live_handles = 0`);
     - **RFC-QI-02 (Production `qi bindgen --lang jin-bridge` Dual-Track Zero-Drift)**: Defaults to Jin v35 official `std/` imports (`--stdlib-prefix std/` overrideable), pre-allocates reusable workspace + `wb`/`cb` slots, and exports both Track A (`@layout(c)` POD W^X JIT) and Track B (`QI_BIN_ABI_V1`/`BytesView`). Verified live in an external directory via `lyi.exe build --opt=2` verbatim (0 edits): **1M x64 W^X JIT + 1M forced VM fallback + Track B SSRF (`400 ms`, `0 B` Arena drift on both tracks)**;
     - **RFC-QI-03 (Canonical 128B `MachineProfileFrame` + `libraries/qi_ext/compute_policy/`)**: Byte-exact 128B `MachineProfileFrame` (`MP10` v1) across `qi_std.jin_abi`, `qi_host_sdk::pod`, and `qi_runtime_capi.h`, paired with hardware-agnostic external library `libraries/qi_ext/compute_policy/` (0 bytes embedded in `qi.exe`/`qi_wasm`) using first-class `policy table` (`select_memory_tier`, `assign_hetero_pipeline`) — verified **`20/20` profiles matched, `P50 = 2 µs`, `P95 = 8 µs`** via Release `qi replay`;
     - **`v2.0-M2` Generic `rust-bridge`, Pure-Jin Zero-Rust `.qicart` v2 Ed25519 Verifier & Drop-In Kits**: `qi bindgen --lang rust-bridge` maps generic `Option<T>`, `Result<T, E>`, and `Map<K, V>` (`Vec<(K, V)>`) natively over `QI_BIN_ABI_V1`, accompanied by ready-to-drop [`examples/psr_typed_workflow_v2/psr_liucheng_dropin.qi`](examples/psr_typed_workflow_v2/psr_liucheng_dropin.qi) (replaces RGBA/param bit-packing in PSR-Ziyan) and [`examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi`](examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi); `native_bootstrap/out/qi-native.exe` (`kernel32.dll + shell32.dll` only, 0% Rust / 0% OpenSSL) embeds pure-Jin RFC 8032 Ed25519 `verify-qicart` / `run-qicart` (8/8 adversarial crypto tests PASS, live-verified real production `wuma_v45_policy.qicart` `version_seq=4500` in **`5.36 ms`**).
   - **`v2.0-M1` Real-World Host Pain-Point Overhaul (Proven on PSR-Ziyan & Wuma v44)**:
     - **Zero-Glue Typed Host Bridges (`qi bindgen --lang rust-bridge | jin-bridge`)**: `--lang rust-bridge` generates `#![forbid(unsafe_code)]` Rust host bridges unifying **both** `QI_BIN_ABI_V1` (native Rust `struct`/`enum`/`Vec<T>`/`Option`/`Result`/`Map`/`String`, zero JSON string assembly) and `QI_JIN_POD_ABI_V1` (`@layout(c)` unboxed Frame JIT) plus `.qicart` v2 loading — proven live on [`examples/psr_typed_workflow_v2/`](examples/psr_typed_workflow_v2/) (static-CRT Release `plan_scene` **`5.13 µs` / `195,080 RPS`**, `1.13×` over pre-built JSON `5.78 µs` with zero schema drift; coexisting `eval_brush_pod` **`124.9 ns` / `8.01M RPS` ↑↑**); `--lang jin-bridge` emits pure-Jin in-process W^X x86-64 JIT + ARM64 VM typed `.lyi` wrappers — proven live on [`examples/wuma_v44_unified_v2/`](examples/wuma_v44_unified_v2/) compiled verbatim by real Jin v35 (`lyi.exe build --opt=2`) into a **0%-Rust native `.exe`** executing single-source `route_math` (64B→32B) + `eval_organism_step` (40B→32B) on W^X JIT;
     - **Unified Commercial `.qicart` v2 Standard (`qi cartridge pack | inspect | verify` + `qi_host_sdk::cartridge_v2` + C ABI)**: Deterministic binary canonical signing bytes verifiable by both Rust `ring` and pure-Jin `qicart_v2.lyi`, enforcing least-privilege `permissions`, anti-rollback `version_seq`, key revocation, and host/cartridge limit clamping — static-CRT Release Ed25519+SHA-256 verify **`68.31 µs`**, verify+load **`1.23 ms`** (zero source compile), with C ABI exports (`qi_runtime_pack_qicart_v2_json` / `qi_runtime_verify_qicart_v2_json` / `qi_runtime_load_qicart_v2_file`, `live_handles = 0`);
     - **Official Embeddable AI-to-Qi Closed Loop (`qi_host_sdk::agent_loop` + C ABI) & Reusable `JQN1` IPC Client (`qi_host_sdk::jqn_client`)**: Single live `QI_AI_SPEC_CARD` (`llms.txt`, `qi_runtime_agent_spec_card`), bounded LLM reflex auto-heal + Shadow dry-run (with optional baseline diff) + one-call Ed25519 `.qicart` v2 sealing in **`5.46 ms` end-to-end** (`qi_runtime_agent_heal_and_pack_json`), plus reusable `#![forbid(unsafe_code)]` `JqnKeepAliveClient` & `jqn_dispatch_udp_or_stream`.
   - **v1.9.0 Real Cold-Start Overhaul, Ergonomics & SDK Parity, and Pre-v2.0 Zero-Rust Self-Hosting Milestone**:
     - **Reachable-Function Tree-Shaking DCE + Process-Wide `qi_std` AST Parse Cache**: `qi_frontend` lazily type-checks and lowers only reachable stdlib functions (`--no-dce` / `QI_NO_DCE=1` opts out), shrinking `dec.lybc` by **70.3%** (`63.7 KB → 18.9 KB`, `3.37×`) and the 6-domain `ai_sec.lybc` by **60.9%** (`307.0 KB → 119.9 KB`, `2.56×`), cutting pure cold `--no-cache` runs by `1.42×–1.57×`;
     - **Default Content-Addressed SHA-256 `.qi-cache` + ThinLTO Binary Slimming**: Disk cache enabled by default in the OS local cache dir (`--no-cache` / `QI_NO_CACHE=1` disables; tamper-self-healing), slashing same-clock `qi run ai_agent_security_pack.qi` from `52.7 ms → 11.5 ms` (**`4.57×`**) and 29-file `qi test libraries/qi_std` from `1,428.0 ms → 79.4 ms` (**`17.99×`**); `[profile.release] lto = "thin"` + `strip = "symbols"` slims `qi.exe` to **`10.33 MiB` (-10.4%)** and `qi_wasm.wasm` to **`2.38 MiB` (-4.6%)**, dropping OS spawn floor below 10 ms (**`9.9 ms`**);
     - **Opt-In `qi daemon` (Disabled by Default, 300s Idle Auto-Exit, Jin `JQN1` Binary IPC + Wave-Particle Hot Cache)**: Explicit `qi daemon start` / `qi --daemon run|check|build|test|replay|audit` runs a zero-`unsafe`, constant-time 256-bit-token loopback worker speaking Jin's exact **24-byte `JQN1` binary protocol (IEEE CRC-32)** over **UDP 6G Zero-Copy Datagrams** (0 TCP handshakes, 0 `TIME_WAIT`, automatic >60 KiB stream fallback) and **Persistent Keep-Alive Binary Streams** (`AF_UNIX` on Unix), paired with a Jin `jind`-style **Wave-Particle In-Memory Hot-Slot Cache** (50 ms racy-clean SHA-256 guard): pure `ping` **`27.9–37.9 µs` (`14.6×–15.4×` vs legacy TCP+JSON)**, full 6-domain AI Security Pack **`0.079–0.114 ms` (`9.6×–13.8×` vs old `1.09 ms` TCP)**, `qi check --json dec.qi` **`0.101–0.143 ms` (`22×–31.5×` vs old `3.18 ms` TCP)**, and all 29 `qi_std` tests **`20.4–20.8 ms` (`2.1×` vs old `43.8 ms`)** with **0/20,000 errors, `+0.00 MiB` steady-state RSS drift, and 0 UDP `TIME_WAIT` sockets**;
     - **Ergonomics & Multi-Language SDK Parity**: `qi_std.decimal` adds `from_cents`/`from_whole`/`format`/`is_ok`/`unwrap_or`/`add_or`/`sub_or` + `Decimal` methods; `qi_std.math` adds `Point3D` vector ops, `Motor3D::from_rotation_{x,y,z}`, and `Ball64::from_interval/lower/upper/contains`; Python `ctypes` and Node.js `N-API` gain `route_math_op`/`math_route_frame` and `JinLibrary`/`JinBoundSymbol` (verified live against `jin_tier2_math.dll` with `live_handles = 0`);
     - **Pre-v2.0 Zero-Rust Pure-Jin + Pure-Qi Self-Hosting Milestone (6/6 PASS)**: Pure-Qi self-hosted compiler `native_bootstrap/qi_compiler/qic.qi` adds `enum`/`match`/`Float`/`const`/`@layout(c, size = N)`/hex literals, proves byte-identical fixpoint `SHA-256(qic_c2.lybc) == SHA-256(qic_c3.lybc)` in a `cargo`/`rustc`-stripped cleanroom, and compiles & executes the real `policies/packs/jin_snap_guard.qi` (6 ms, 6/6 POD cases, 0% Rust, all 4 artifacts verified by `lyi_bytecode`).
   - **v1.8.0 Unified `qi_std.math`, Markov-2 + Semantic Vault Linkage & Live 5-Library Jin Tier-2 Interop**:
     - **Embedded `qi_std.math` Dispatch Layer** (CLI, `qi_host_sdk`, and `qi_wasm`): `@layout(c)` `64B → 32B` hardware-calibrated heterogeneous router `route_math_op` compiled via Unboxed Frame JIT (**`82 ns` / `12.13M RPS` 1T, `190.07M RPS` 32T**), routing across all 11 modern math families while hard-rejecting high-D FMM (`dim != 3` → `-101`), un-reranked 1-bit HDC (`-102`), probabilistic Bloom on exact security (`-103`), naive BF16 on exact/ill-conditioned solvers (`-104`), and forced CPU PCIe offload of dense GPU batches > 16 KiB (`-105`); plus high-level `Motor3D`, `Ball64`, `Point3D`, `SpectralOp`/`fwht_small`, `SparseGraph`, `TtMpo4`, `SymplecticOrbit`, and validated `TensorView128` constructors;
     - **`NodeVault` Bounded 2nd-Order Markov Prefetch + Nanosecond 2-Tier `SemanticVaultRouter`**: 2-way associative bounded Markov-2 transition table disambiguating branching chains (`A→B→C` vs `D→B→E`), linked with a zero-lock L1 TLS exact hot-tier probe (`query_and_execute_tiered`) and interleaved 4-bit-plane SWAR `HadamardBitPlaneVault` (exact 16× compression + exact FP32 Top-K rerank): `1,024×64D` **Hot L1 Hit runs in `377 ns` (`2.65M RPS` 1T / `34.53M RPS` 32T, `peak = 33/64` hard-cap enforced)**, while full cold-index scan runs in **`3.19 µs` (`4.28M RPS` 32T)**;
     - **Live Qi v1.8.0 ↔ Jin v30.1 All 5 Tier-2 Math Libraries Zero-JSON Interop + 100% Offline SHA-256 Replay**: New `lyi-cabi/1.0` dynamic loader, bidirectional 32B SHA-256 contract verification, and zero-alloc pre-bound symbol fast path in `qi_runtime_capi` (`qi_runtime_jin_load_library`, `qi_runtime_jin_bind_pod_v1`, `qi_runtime_jin_invoke_bound_pod_v1`, `qi_runtime_jin_free_symbol`, preserving `#![forbid(unsafe_code)]` in `qi_host_sdk` and `live_handles = 0`); verified live via `scripts/verify-jin-tier2-interop.ps1` against a real `lyi.exe library`-compiled `jin_tier2_math.dll` covering `pga3d` (**`360 ns` warm / `0.00e0` 0-ULP Qi↔Jin parity**), `spectral_ops` (**`3.55e-15`** / **`417.1 ns/pt`**), `tensor_net` (**`3,115 ns`** / `2.22e-16`), **4th-order Yoshida $O(\Delta t^4)$** `symplectic_lie` (**`9.60e-12`** drift / `1.11e-16` SO(3) / **`189.5 ns/step`**), and `ball_linalg` (**`4.52 µs` warm** on Hilbert 6×6, `-2` singular rejection), followed by **6/6 bit-exact offline SHA-256 replay after unloading the Jin DLL**.
   - **v1.7.0 Language-Native Algorithms, Zero-`unsafe` TLS Value Pool & Frame JIT Leap**:
     - **First-Class `policy table`**: Contextual `policy table` / `when` / `default` syntax (supporting `,` and `&&` compound predicates + `const` bounds) with compile-time static auditing (`QI4801` empty/invalid intervals, `QI4802` single- and multi-rule-union dead/shadowed rules, `QI4803` missing `default`), automatically lowered to an $O(\log R)$ balanced BSP tree compiled straight through Unboxed Frame JIT (**`79 ns` / `12.60M RPS` 1T, `160.94M RPS` 32T** on 64 rules × 2 dims);
     - **Compiler Auto-AC Fusion + SWAR/L1 Root-Skip AC**: Contiguous `>= 4` `.contains("...")` / `string_contains` `||` chains on the same pure `String` expression automatically fuse into a single linear Byte-Class DFA scan (`1.93 µs` / `6.26M RPS` 32T on 8 literals × 2 KB); `lyi_stdlib` adds zero-`unsafe` 8B SWAR prefiltering and 4× unrolled 512B L1d `root_next` skip, cutting resident `3,200 × 2 KB` AC DFA latency **6.31×** (`3.72 µs → 0.59 µs`, **`24.75M RPS` 32T**);
     - **Zero-`unsafe` TLS Slab Reuse & Lock-Free IDs in `lyi_vm`**: Eliminates cross-core `Arc` atomic cache-line bouncing on `ProgramIdentity`/`SchemaIdentity` and recycles `Node`/`List` chunks via bounded TLS pools under exact `workspace_bytes`/`work` accounting — boosting 32T **`Pure-VM W3` +314% (`4,360 → 18,053 RPS`, `12.11×`)**, **`Pure-VM interface` +245% (`27,193 → 93,804 RPS`, `11.12×`)**, and scalar **`Pure-VM lcg_10k` to `409.0 MIPS` 1T / `5,942.8 MIPS` 32T**;
     - **Complete Unboxed Frame JIT (x86-64 Live + AArch64 Emitter Parity)**: Adds POD-to-POD calls (including `&&`/`||` synthetic helpers and struct returns) plus direct-to-local `[T; N]` array materialization — accelerating **`qi_ext/curriculum` (`216B→160B` `[Int; 16]` + `Decimal`) 56.6×** (`15.84 µs → 0.28 µs` 1T / `37.93M RPS` 32T). AArch64 Frame/POD emission has full unit-test & `aarch64-linux-android` cross-compile parity (live ARM64 execution pending macOS ARM64 CI/hardware run).
   - **v1.6.2 Contracts, Batch Frames & Non-Matrix Math Bus**: Module-level compile-time **`[pub | priv] const NAME [: Type] = EXPR`** (checked arithmetic/bitwise/cross-module folding, cycle detection `QI4702`, zero runtime cost), **`@layout(c)` / `@layout(c, size = N)`** (100% compatible alias of `@repr(c)` establishing Qi's **Frame + View (`JTP-1`) + Wire (`QI_BIN_ABI_V1`)** model), **`qi_runtime_invoke_frame_batch`** across C ABI / Python (`0.130 µs` / `7.72M RPS`, **17.55×** over single-call ctypes) / Node N-API (`0.129 µs` / `7.74M RPS`, **3.46×**), full **`qi_runtime_math_*`** C ABI exports for all 5 verified zero-`unsafe` non-matrix math engines (`ButterflyOrthogonal`, `HadamardBitPlaneVault`, `SpatialMultipole3D`, `SparseSemiringGraph`, 0-ULP `SplitBf16Codec`, `route_hetero_op`), and **Jin v30.1** standard contracts (`qi_std.jin_abi`: `TensorView128`, `SnapGuardPod64`/`SnapGuardDecision32`, `Motor64` PGA3D, `BallF64` certified ball + `lyi-cabi/1.0` contract digest & `JIN_STATUS_BUSY=7` cooperative retry).
   - **Ergonomics & Out-of-Box Templates (v1.6.1)**: Optional `let x: Type = expr` variable type annotations (including interface auto-boxing), zero-import chainable methods on `String`, `List<T>`, and `Map<K, V>`, deterministic `for k in map` iteration, standalone `qi build FILE.qi [--out FILE]`, and automatic embedded `qi_std` attachment for all `qi.toml` projects (`crm` / `cmdb` / `guardrail`) and `qi test`.
   - **OOP & Compact Bytes**: Zero-overhead inherent methods & associated functions (`impl Type { ... }`, `Type::new()`), zero-`unsafe` runtime-polymorphic **`interface Name` + `impl Interface for Type`** (`List<Rule>` dynamic dispatch + `QI4701`–`QI4705` conformance checks), plus 8×-denser compact byte buffers **`qi_std.bytes`**.
4. **Register-Unboxed `@repr(c)` POD JIT, Algorithm-Native Engines & Uncapped Multi-Core Scaling (v1.6.0–v1.6.1)**:
   - Compiles `@repr(c)` POD structs (including 16-byte `qi_std.decimal.Decimal` and fixed-size scalar arrays `[Float; 8]` / `[Int; 16]` / `[Bool; N]`) straight to register-unboxed x86-64 machine code with zero boxing and full cooperative limits. Combined with RCU pre-bound multi-tenant routing, zero-`Arc` TLS handle caching, and work-stealing `qi replay`.
   - **Algorithm-Native Primitives (`#![forbid(unsafe_code)]`)**: Byte-Class Compressed DFA **Aho-Corasick** (resident `lyi_stdlib` engine zero-copy vs sandboxed `qi_std.pattern.ac_first` — both benchmarked separately below), O(1) zero-copy **`BytesView`**, `AdaptiveGuardChain` (A+B1 Smith's Rule + AC auto-fusion), static conflict/dead-rule auditing **`DecisionTableCompiler`** + 3-state 32B **`SecurityDecisionPod`** (`Allow`/`Deny`/`EscalateGrayZone`), Regime-Adaptive bounded **`NodeVault`** hot-rotation engine, direct C ABI loaders for Ed25519-signed cartridges / `.qiaot` / offline SHA-256 transcripts, and **Official External Libraries (`libraries/qi_ext/`: `code_lint`, `curriculum`, `guardrails` — 0 bytes embedded into `qi` / `qi_wasm`)**.
5. **Dual Zero-JSON Binary ABIs (`QI_JIN_POD_ABI_V1` + `QI_BIN_ABI_V1`), `qi bindgen` & Metered Capability Gateway**:
   - **Fixed-Layout POD (`QI_JIN_POD_ABI_V1`)**: Declarative `@repr(c)` / `@repr(c, size = N)` structs (`QI4601`/`QI4602`, zero `unsafe` in `.qi`), single-source **`qi bindgen`** (C99 `_Static_assert` + Rust `#[repr(C)]` + Jin `.lyi`), **`qi_runtime_invoke_pod`** (**`194,203 RPS`** single-thread / **`1.91M RPS`** 32-thread multi-tenant registry in C ABI; **`151,168 RPS`**, P50 `6.50 µs` in-place V8 Buffer in Node.js).
   - **Full Variable-Length Binary Wire (`QI_BIN_ABI_V1`)**: Zero-dependency `#![forbid(unsafe_code)]` direct `&[u8] ⇄ CheckedValue` wire codec for `String`, `List<T>`, `Map<K, V>`, `Struct`, `Enum`, `Option`, and `Result` — shipped across **Python, Node.js N-API, C#/.NET 9, Java JNI, Go cgo, and Rust** (`1.71×–1.97×` faster end-to-end on real AI guardrails with zero JSON escaping, while preserving full JSON/HTTP/MCP compatibility).
   - **Metered Gateways**: `CapabilityGateway`, `JinBridge`, and zero-JSON `JinBinaryBridge` sharing Qi's exact `CancellationToken`, `deadline`, budgets, and SHA-256 offline replay.
6. **Zero-Environment Install**: Static CRT on Windows (zero VC++ DLLs), static `musl` on Linux, Apple system libs on macOS, with the entire `qi_std` library (including `qi_std.set` and `qi_std.bytes`) embedded inside the single `qi` binary.
7. **AI-Native Coding, Guardrails & Governance**: Built-in `llms.txt`, `qi spec --ai`, self-healing `qi check --json` + `qi fix`, one-command **`qi audit`** (static check + golden replay + adversarial fuzz), 7-tool native **`qi mcp`** coding server (with `qi_audit`), **6 modular AI guardrail packs** (including `prompt_injection.qi` and Luhn-validated `pii_redaction.qi`), Ed25519 root-trust hot-swap, Shadow dual-run diff, and automated moat non-regression checks (`scripts/verify-no-regression.py`).

---

## 30-Second Zero-Dependency Install

**Windows (PowerShell):**
```powershell
irm https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.ps1 | iex
```

**Linux x64 / macOS arm64:**
```bash
curl -fsSL https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.sh | sh
```

**Try immediately (no `qi.toml` required):**
```bash
qi eval 'crypto_sha256("abc")'
qi eval '((0xAB & 0x0F) << 4) | (~0 & 0x05)'
qi repl
qi playground
```

---

## Reproducible Benchmarks (v1.9.0, Windows x64 Release, AMD Ryzen 9 9955HX 16C/32T)

Reproduce every number below locally with one command:
```powershell
pwsh -NoProfile -File scripts/bench/cold-start.ps1             # OS-process cold-start / DCE / .qi-cache / qi daemon
pwsh -NoProfile -File scripts/bench/run-all.ps1                # in-process resident moats + CLI 10k replay + Pure-Jin VM
pwsh -NoProfile -File scripts/verify-jin-tier2-interop.ps1     # requires sibling Jin compiler bin/lyi.exe
```
See [`scripts/bench/README.md`](scripts/bench/README.md) for methodology details. All runs use static-CRT Release binaries and verify `live_handles = 0`.

### Part 0 — Real OS-Process Cold-Start / DCE / `.qi-cache` / `qi daemon` (Exact Same-Clock A/B: `v1.8.0` vs `v1.9.0`)

| Cold-Start Workload (same-clock median) | `v1.8.0` | `v1.9.0` Cold (`--no-cache`) | `v1.9.0` Default (`.qi-cache`) | Opt-In `qi daemon`: Old TCP → **New `JQN1` + Wave-Particle** |
| --- | ---: | ---: | ---: | ---: |
| **Binary sizes (`qi.exe` / `qi_wasm.wasm`)** | `11.53 MiB` / `2.50 MiB` | **`10.43 MiB` (-9.5% ↑)** / **`2.38 MiB` (-4.6% ↑)** | — | — |
| **`.lybc` DCE shrink (`dec` / `ai_sec`)** | `63.7 KB` / `307.0 KB` | **`18.9 KB` (-70.3% ↑↑↑)** / **`119.9 KB` (-60.9% ↑↑↑)** | — | — |
| **`qi --version`** (OS spawn floor) | `10.9 ms` | **`9.9 ms` (1.11× ↑)** | — | — |
| **`qi run dec.qi`** (`qi_std.decimal`) | `18.4 ms` | **`16.7 ms` (1.11× ↑)** | **`12.2 ms` (1.51× ↑↑)** | `1.70 ms` → **`0.131–0.164 ms` (10.4×–13.0× ↑↑↑)** |
| **`qi run math_only.qi`** (`qi_std.math`) | `23.1 ms` | **`19.8 ms` (1.17× ↑)** | **`13.4 ms` (1.73× ↑↑)** | **`0.142–0.178 ms` (130×–163× vs cold ↑↑↑)** |
| **`qi run guardrail`** (`qi.toml` project) | `35.2 ms` | **`24.8 ms` (1.42× ↑↑)** | **`13.8 ms` (2.55× ↑↑↑)** | — |
| **`qi run policies/ai_agent_security_pack.qi`** | `52.7 ms` | **`33.5 ms` (1.57× ↑↑)** | **`11.5 ms` (4.57× ↑↑↑)** | `1.09 ms` → **`0.079–0.114 ms` (9.6×–13.8× ↑↑↑)** |
| **`qi check --json dec.qi`** | `15.9 ms` | **`15.5 ms` (1.02× ↑)** | — | `3.18 ms` → **`0.101–0.143 ms` (22.2×–31.5× ↑↑↑)** |
| **`qi audit ai_agent_security_pack.qi`** | `90.3 ms` | **`52.8 ms` (1.71× ↑↑↑)** | — | — |
| **`qi replay` 26 golden (`--source`)** | `54.5 ms` | **`37.0 ms` (1.47× ↑↑)** | **`18.5 ms` (2.95× ↑↑↑)** | — |
| **`qi test libraries/qi_std`** (29 test files) | `1,428.0 ms` | **`979.9 ms` (1.46× ↑↑)** | **`79.4 ms` (17.99× ↑↑↑)** | `43.8 ms` → **`20.4–20.8 ms` (2.1× ↑↑↑)** |

### Part A — In-Process Resident (`bench_repro`, `bench_capi_pod` & SDK Frame Batch, Zero Regression in v1.9.0)

| Workload | 1 Thread | **32 Threads** | Scaling & Delta vs v1.7.0 |
| --- | ---: | ---: | --- |
| **`CompiledDecisionTree`** (64 rules × 4 dims) | **14.4 ns** · 69.65M RPS | **1,023.52M RPS** | **14.70×** (zero-`unsafe` L1 array tree, crosses **1B RPS ↑↑**) |
| **First-Class `policy table`** (64 rules × 2 dims, BSP → JIT) | **44–49 ns** · 22.66M RPS | **347.75M RPS** | **16.97×** (1T **1.80×** / 32T **+116% ↑↑↑**) |
| **Unboxed Frame/POD JIT `80B+32B→80B`** (Rust direct) | **57 ns** · 17.68M RPS | **248.37M RPS** | **14.17×** (1T **1.63×** / 32T **+42.2% ↑↑↑**) |
| **`qi_std.math.route_math_op`** (`64B→32B` 11-family math router JIT) | **51–62 ns** · 19.51M RPS | **282.72M RPS** | **17.65×** (new in v1.8.0; zero-hash dense dispatch ↑↑↑) |
| **`qi_runtime_invoke_pod`** (C ABI DLL) | **147 ns** · 6.79M RPS | **109.67M RPS** | **16.15×** (1T **+28.6%** / 32T **+49.0% ↑↑↑**, `live_handles = 0`) |
| **`qi_runtime_registry_invoke_pod`** (C ABI RCU) | **270 ns** · 3.71M RPS | **68.68M RPS** | **18.52×** (1T **+8.5%** / 32T **+19.1% ↑↑**, `live_handles = 0`) |
| **`qi_ext/curriculum` `216B→160B`** (`[Int; 16]` + `Decimal`) | **240 ns** · 4.12M RPS | **42.73M RPS** | **10.36×** (1T **+16.7%** / 32T **+12.7% ↑↑**, **66×** vs v1.6.2) |
| **Python `invoke_frame_batch`** (`ctypes`, N=10,000) | **130 ns** · **7.72M RPS** | — | **17.55×** over single `2.275 µs` (`live_handles = 0`) |
| **Node.js `invokeFrameBatch`** (`N-API`, N=10,000) | **129 ns** · **7.74M RPS** | — | **3.46×** over single `0.447 µs` (`live_handles = 0`) |
| **`NodeVault` Regime A** (cap 64, 95/5) | **45 ns** · 22.19M RPS | **250.37M RPS** | **11.28×** (64B cache-line isolated, 32T **+205% ↑↑↑**) |
| **`SemanticVaultRouter` Hot L1 Hit** (`1,024×64D` L1 exact tier) | **358 ns** · **2.79M RPS** | **37.38M RPS** | **13.38×** (new in v1.8.0; nanosecond tier, `peak=33/64` ↑↑↑) |
| **`SemanticVaultRouter` Cold Scan** (`1,024×64D` 2-bit SWAR + FP32) | **3.02 µs** · 331.5k RPS | **4.72M RPS** | **14.24×** (new in v1.8.0; full cold scan + exact FP32 + Markov-2 ↑↑) |
| **`AdaptiveGuardChain`** (300 rules + SWAR/L1 AC) | **170 ns** · 5.89M RPS | **91.61M RPS** | **15.54×** (1T **1.78×** / 32T **2.36× ↑↑↑**) |
| **RFC-QI-01 `.lybc v17` W^X JIT `BytesView` + 50-Rule Auto-AC** (128B × 1M) | **117.6–118.4 ns** · **8.45–8.50M RPS** | **131.26M RPS** | **15.54×** (`v2.0-M2b` v17 `AcDfaFast16` ↑↑↑: 0 B drift; mixed 16B POD+View gateway **`175.2 ns` / `5.71M RPS`**) |
| **Resident Byte-Class AC DFA** (`lyi_stdlib`, 3,200 × 2 KB, 0-copy) | **240 ns** · 4,212.2k RPS | **70.14M RPS** | **16.65×** (SWAR `tzcnt` + 2B filter, 1T **2.46×** / 32T **2.83× ↑↑↑**) |
| **Compiler Auto-AC Fusion** (8 `.contains \|\|` × 2 KB, pure `.qi`) | **1.97 µs** · 507.9k RPS | **6.57M RPS** | **12.94×** (32T **+5.0% ↑**) |
| **`qi_std.pattern.ac_first`** (sandboxed, 3,200 × 2 KB) | **76.63 µs** · 13.0k RPS | **0.34M RPS** | **25.91×** (32T **+9.7% ↑**, incl. 80 KB pattern copy per call) |
| **Scalar JIT `lcg_10k`** (170,010 exact checked ins) | **11.19 µs** · **15.19 BIPS** | **201.64 BIPS** | **13.28×** (1T breaks 12 µs **+12.3% ↑↑**) |
| **Pure-VM `lyi_vm` `lcg_10k`** (0% JIT, zero-`unsafe`) | **290.9 µs** · **584.5 MIPS** | **7,873.0 MIPS** | **13.47×** (exact superinstructions, 1T **+42.9%** / 32T **+32.5% ↑↑↑**) |
| **Pure-VM `lyi_vm` `W3`** (0% JIT, 1,000× 10-field Struct+Enum) | **633.1 µs** · 1,580 RPS | **21,440 RPS** | **14.28×** (1T **+6.0%** / 32T **+18.8% ↑↑**) |
| **Pure-VM `lyi_vm` `interface`** (0% JIT, 300 vtable calls) | **118.7 µs** · 8,427 RPS | **113,781 RPS** | **14.10×** (1T **+12.6%** / 32T **+27.9% ↑↑**) |

### Part B — Live Qi v1.9.0 ↔ Jin v30.1 All 5 Tier-2 Math Libraries Zero-JSON Interop (`lyi-cabi/1.0` + `JTP-1`)

| Live Jin Tier-2 Kernel (`jin_tier2_math.dll` 220 KB via `lyi.exe library`) | Accuracy / Verification | Pre-Bound Warm Latency | Offline Replay |
| --- | --- | ---: | --- |
| **`pga3d.lyi`** (`jin_pod_v1_pga3d_step`, `280B→96B`) | Qi `Motor3D` ↔ Jin diff **`0.00e0` (0-ULP exact!)**, Study `0.00e0` | **`360–399 ns`** (`2.50–2.78M RPS`) | Bit-exact SHA-256 |
| **`spectral_ops.lyi`** (`jin_pod_v1_spectral_conv`, `N=256` 1/8-wave FFT) | vs exact $O(N^2)$ conv **`3.55e-15`** (f64 hardware floor) | **`99.20 µs` (`387.5 ns/pt` ↑)** | Bit-exact SHA-256 |
| **`tensor_net.lyi`** (`jin_pod_v1_tensor_tt_mpo4`, 4-mode `d=2, r=2`) | vs dense contraction **`2.22e-16`** (1-ULP floor) | **`3,052 ns`** (`3.05 µs` / `328k RPS` ↑) | Bit-exact SHA-256 |
| **`symplectic_lie.lyi`** (10,000-step **4th-order Yoshida $O(\Delta t^4)$** + `SO(3)`) | Energy drift **`9.60e-12`**, `\|\|R^T R - I\|\| = 1.11e-16` | **`185.6 ns/step` ↑** (`1.86 ms` / 10k) | Bit-exact SHA-256 |
| **`ball_linalg.lyi`** (Hilbert 6×6 LU + singular 4×4 reject) | True `x` enclosed (`max_rad=1.67e-5`); singular **`-2`** | **`4.19 µs`** (`238.7k RPS` ↑) | **6/6 replayed offline** (DLL unloaded, `live_handles = 0`) |

### Part C — CLI End-to-End Wall Clock (incl. OS Process Cold-Start & JSONL I/O)

| CLI Command | Measured Result | Notes & Delta vs v1.8.0 |
| --- | ---: | --- |
| **`qi bench`** (`lcg_10k`, 500 iters + 20 warmup) | **P50 `13 µs`** (boost) / **`20 µs`** (balanced vs `19 µs`) | `170,010` exact ins/iter (same-clock flat →) |
| **`qi replay`** 10,010 rows — 6-Domain AI Security Pack (`--artifact --jobs auto`) | **`69.6 ms` (`143,902 RPS`)** | `10,010/10,010` matched, 0 errors (**`+12.9%` ↑↑** via DCE) |
| **`qi replay`** 10,000 rows — Lightweight Guardrail (`--artifact --jobs auto`) | **`18.3–21.6 ms` (`463k–546k RPS`)** | `10,000/10,000` matched, 0 errors |
| **Pure-Jin Zero-Rust VM** (`qi-native.exe bench-lybc lcg_10k 500 42`) | **`206.4 MIPS`** (boost, `kernel32+shell32` only) | `arena_drift=0`, `live_handles=0`, 6/6 v1.9 self-hosting green |

> Scope note: `qi_wasm.wasm` (`wasm32-unknown-unknown --release`) builds cleanly at **`2.38 MiB` (`2,495,892 B`, -4.6% vs v1.8.0 ↑)** with embedded `qi_std.jin_abi` and `qi_std.math`. On x86-64 Windows, all `v1.9.0` cold-start, `.qi-cache`, `qi daemon`, Frame/POD JIT, and Jin Tier-2 DLL interop numbers above are live hardware measurements; AArch64 Unboxed Frame/POD codegen is verified via unit tests and `aarch64-linux-android` cross-compilation (live ARM64 execution runs on macOS ARM64 CI).

### Historical Milestones (v1.1–v1.5 Baselines)
- **Historical v1.5.0 Baseline (1 → 32 threads, 3.84M total calls, `live_handles = 0`)**:
  - `qi_runtime_invoke_bin` (`QI_BIN_ABI_V1` variable-length guardrail): 1T **`352,379 RPS`** → 8T **`1,951,141 RPS`** → 16T **`2,719,502 RPS`** → 32T **`3,476,948 RPS`** (**9.87×**).
  - `qi_runtime_registry_invoke_pod` (64-stripe padded counters + 64-shard `HandleTable`, 80B+32B→80B): 1T **`186,763 RPS`** (+18% vs v1.3.0) → 16T **`1,571,727 RPS`** → 32T **`1,905,874 RPS`** (**10.20×**).
  - `qi_runtime_invoke_pod` (direct 80B+32B→80B POD): 1T **`194,203 RPS`** (+15% vs v1.3.0) → 32T **`1,039,199 RPS`** (**5.35×**).
  - `qi_jit::ResidentCodeCache` (`lcg_10k`, 4-slot lock-free TLS hot cache): 1T **`53,553 RPS`** → 16T **`621,567 RPS`** → 32T **`929,622 RPS`** (**17.36×**).
  - Adaptive `qi replay --jobs auto` (10,000 real 6-domain AI Agent Security Pack cases end-to-end incl. startup/JSONL/compile): 1T `0.850s` (`11,762 RPS`) → 32T **`0.265s` (`37,717 RPS`, 3.21×, 10k/10k exact order)**.
  - Pure-VM `W3_struct_enum_list` (0% JIT, 1,000 10-field Struct constructs + field reads + List ops): **`745.60 µs`** (**1.34M checked object iterations/s**).
- **Zero-JSON Variable-Length Binary Wire (`QI_BIN_ABI_V1`, 10k iters on real AI guardrails)**:
  - **Python SDK**: 6-domain `ai_agent_security_pack.qi` **`30,105 RPS`** / P50 **`34.2 µs`** / P99 **`74.7 µs`** (**1.86×** faster than JSON `16,225 RPS` / P50 `55.6 µs` / P99 `261.9 µs`); multi-tenant registry `prompt_injection.qi` **`21,504 RPS`** / P50 **`38.2 µs`** (**1.97×** faster than JSON `10,930 RPS` / P50 `68.6 µs`).
  - **Node.js N-API**: `ai_agent_security_pack.qi` **`30,714 RPS`** / P50 **`30.6–32.2 µs`** (**1.71×** vs JSON `17,911 RPS`); `prompt_injection.qi` **`30,879 RPS`** / P50 **`31.9 µs`** (**1.59×** vs JSON `19,390 RPS`); in-place V8 Buffer POD **`151,168 RPS`** / P50 **`6.50 µs`** (**4.61×** vs JSON `32,808 RPS`, **`live_handles = 0`**).
- **Zero-JSON Binary POD C ABI (`80B ParticleAnchor + 32B HostTelemetry -> 80B`, 20k iters)**:
  - `qi_runtime_invoke_pod`: **`169,059.0 RPS`** · P50 **`5.70 µs`** · P95 **`5.80 µs`** · P99 **`7.30 µs`** (**5.46× faster** than end-to-end JSON `30,962.9 RPS` / P50 `27.90 µs` / P99 `137.80 µs`; **3.19× faster** than pre-serialized JSON `52,976.7 RPS` / P50 `17.90 µs`).
  - `qi_runtime_registry_invoke_pod` (multi-tenant Arc hot-swap): **`158,162.8 RPS`** · P50 **`6.10 µs`** · P95 **`6.30 µs`** (**3.73× faster** than pre-serialized JSON registry `42,367.8 RPS` / P50 `23.20 µs`, **`live_handles = 0`**).
- **10k Golden Replay (`REPLAY_10K`)**: **`25,396.7 RPS`** (`0.394 s`, P50 **`17 µs`**, 10k/10k zero drift).
- **40k 8-Thread C ABI Soak (`SOAK_20K`)**: **`21,836.6 RPS`** (P50 **`288.6 µs`**, 80 signed hot-swaps, 120 circuit breaks, **`live_handles = 0`**).
- **Native AOT `.qiaot` (`fib(20)`)**: `1,254 B` machine code, **`28 µs`** SHA-256 verify + W^X map, **`53 µs`** execution, exact instruction-limit traps & tamper rejection.
- **New Guardrail Packs**: `prompt_injection.qi` (7 cases) P50 **`13–14 µs`** (`119` avg instr); `pii_redaction.qi` (6 cases incl. Luhn card + SSN + email + secret) P50 **`181–191 µs`**.
- **2-Probe O(1) `Map<Int, Int>`**: 512 inserts + 2,000 lookups in **`2,035 µs`** (64 inserts + 2,000 lookups in **`905 µs`**).

| Workload | Qi v1.0.2 | **Qi v1.1.0 / v1.2.0** | Speedup vs v1.0.2 | Python 3.12 | Node.js v24 (V8) | Rust 1.95 `-O` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| `lcg_100k` — **Pure VM (NO JIT)** | 43,237.8 µs | **8,203.2 µs** (280.4 MIPS) | **5.27×** | 9,509.3 µs (**Pure VM 1.16× faster**) | — | — |
| `lcg_100k` — **C ABI + Native JIT** | 515.0 µs | **521.6 µs** (in-proc **168–183 µs**) | **105×+** vs v1.0.1 | 8,584.3 µs (**16.5×** slower) | 1,517.2 µs (**2.9×** slower) | 314.1 µs |
| `fib_24` — **Pure VM (NO JIT)** | 30,823.9 µs | **6,946.3 µs** (216.0 MIPS) | **4.44×** | 3,740.6 µs | — | — |
| `fib_24` — **C ABI + Native JIT** | 321.1 µs | **344.0 µs** (in-proc **267–337 µs**) | **103×+** vs v1.0.1 | 4,043.8 µs (**11.8×** slower) | 312.8 µs | 86.6 µs |
| Cold sandbox compile + invoke | 41.6 µs | **45.4 µs** (warm **15.1 µs**) | sub-50 µs | 23,217.8 µs (subproc) | 544.0 µs (`vm.Context`) | — |
| `jwt.verify_hs256` (verify + JSON, pure VM) | 303 µs (`10,414` instr) | **28 µs** (`1,428` instr, P95 30) | **10.8×** (**38.0×** vs v1.0.1) | 5.8 µs (C ext) | 3.0 µs (C++) | — |
| `ssrf_ipv6_imds` (SSRF check, pure VM) | 218 µs (`9,710` instr) | **10 µs** (`358` instr, P95 11) | **21.8×** (**29.6×** vs v1.0.1) | 6.9 µs | — | — |
| `guardrail_policy` (AI guardrail, pure VM) | 101 µs (`4,593` instr) | **10 µs** (`411` instr, P95 11) | **10.1×** (**13.5×** vs v1.0.1) | 3.3 µs | 0.5 µs | — |
| **26-Case AI Security Policy Pack** | P50 2,653 µs (`2.06M` instr) | **P50 28 µs** (`16,304` instr) | **94.8×** (-126× instr) | — | — | — |
| **10k Golden Replay** (`qi replay`) | 2,900 RPS · P50 369 µs | **23,771.6 RPS** · P50 **17 µs** | **8.17× RPS / 21.7× P50** | — | — | 10k/10k zero drift |
| **40k 8-Thread C ABI Soak** | 10,418 RPS · P50 759.8 µs | **19,785.0 RPS** · P50 **322.8 µs** | **1.90× RPS** | — | — | **`live_handles = 0`** |
| **500k 16-Thread C ABI Soak** + 50 Hot-Swaps | 20,462 RPS · P50 618.8 µs | **26,740.4 RPS** · P50 **414.6 µs** | **+30.7% RPS** · RSS **36.68 MiB** | — | — | **`live_handles = 0`** |

> Scope note: Native CPU JIT (`qi_jit`) accelerates scalar/loop/recursion and Host-Trampoline mixed functions on **x86-64 (Windows/Linux/macOS)** and **ARM64 (Apple Silicon macOS / Linux / Android)**; WASM falls back seamlessly to the upgraded `lyi_vm` (VM-1/VM-2 + Bytecode v16).

---

## Multi-Language Host SDKs & MCP Guardrails

- **Python**: `qi_runtime` ctypes SDK + prebuilt zero-Rust `.whl`
- **Node.js / TypeScript**: `@qi-lang/runtime` N-API addon + `qi-mcp-guardrail` CLI (wraps Claude Desktop / Cursor MCP tools in 60 seconds)
- **Go / C# (.NET 9) / Java (JNI) / Rust (`qi_host_sdk`)**: Native bindings with per-call timeouts, instruction caps, Ed25519 hot-swap, and Shadow dual-run diff
- **Coding Agents (`qi mcp`)**: Native Stdio MCP server exposing `qi_spec`, `qi_check`, `qi_fix_and_format`, `qi_run`, `qi_bench`, `qi_shadow_diff`, and `qi_audit`

---

## Build From Source (Standalone Open-Source Clone)

```bash
git clone https://github.com/sulinaillqw-cpu/qi-language.git
cd qi-language
python3 scripts/bootstrap-source-build.py
cargo build --release -p qi_cli
cargo test --workspace
```

License: [MIT](LICENSE)

</details>
