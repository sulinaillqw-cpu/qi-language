# Qi 奇语言 · 4.1.0-native

Qi 用于编写**人/AI 意图 ↔ 计算系统**之间的确定性桥梁程序：从中文整句、规则与策略表，到 **Qi v4.0 5D 意图/体锚/格林闭环、4D 有界流演与五族标准原语**，直达零开销硬件与金语言（Jin 2.0）孪生融合。

```qi
单价35，数量3。
总价是单价乘上数量。
如果总价不低于100，就输出“免运费”，否则输出“需付运费”。
```

这个例子输出“免运费”。中文句子直接生成 Qi 词元，保留中文变量名。中文整句按确定的语法编译，不调用模型，也不会猜测未定义的业务规则。支持的句式、边界和完整示例见 [快速入门](docs/QUICKSTART.md) 和 [中文购物.qi](examples/中文购物.qi)。

读写 UTF-8 和 HZDC1、按拼音或五笔查词、校验图片与回放并发设置见[文档和回放指南](docs/HZDOC.md)。另见[金和奇怎样一起工作](docs/JIN_QI_TWINS.md)。

## 运行和构建

Windows x64 的解压包可直接使用 `bin/qi.exe`。在源码仓库中，构建前请安装匹配的 Jin 工具链，默认先找已锁定的本地构建缓存，再查找同级的 `lianyi编程语言` 目录。可用 `JIN_ROOT` 指定其他安装位置。以下命令在 PowerShell 7 中执行。

```powershell
./native_bootstrap/build-native.ps1 -Verify
./native_bootstrap/out/qi-native.exe new my_v4_app --v4                                # 一键生成 Qi v4.0 项目骨架（体锚 + 意图 + 五族标准库）
./native_bootstrap/out/qi-native.exe run my_v4_app                                     # 直接按 qi.toml 项目目录运行 / check / build
./native_bootstrap/out/qi-native.exe run examples/中文购物.qi
./native_bootstrap/out/qi-native.exe run --bounded --print-ret --exit-code <file.qi>   # 支持同时 println 并回读/透传 Int/Bool 返回值
./native_bootstrap/out/qi-native.exe replay --source policies/ai_agent_security_pack.qi --dataset policies/golden_ai_agent_security_pack.jsonl --jobs auto --json
```

- Qi 编译器由 Qi 编写，可以用上一代编译器编译自身（`C2 == C3` SHA-256 固定点）。Jin 提供原生 CLI、运行时、JIT 和生成机器码所需的工具链。
- 本版本原生构建、编译、自举、门禁验证与规则执行 **0% Rust、0% Python、0% CRT**，仅依赖已锁定的 Jin 工具链与 PowerShell。
- [原生构建说明](native_bootstrap/README.md) 包含工具链锁定方式、生成文件、门禁与交付包。当前已实跑验证的目标：**Windows x64**（主栈、`38/38` 门禁 + `177` 正确性 + `37/37` `qi_std` + `19/19` `qi_ext`）、**WSL2 Ubuntu 6.6 x86_64**（`127` 导出 + R3 无锁并发 + Qi v4.0–v4.1 + `qi_std 37/37` + AVX-512F `DLUT1` + `.qicart v3/v4` + `media` + `fix`/`mcp`）、以及 **baremetal AOT** 在 `lianyiOS` `QEMU x86-64 q35` 与 `QEMU ARM64 virt cortex-a72` 双架构的仿真验收（含 `green_5d` / `phys_guard` `x64 == arm64` 零导入校验）。非 WSL 裸机 Linux、ARM64 Linux、物理 ARM64/Android 16 KiB 与 macOS/iOS 尚未在本机实跑验证。
- **Qi v4.1 5D 关系格林证明 × 4D 全语句流演 × 五族标准原语 × Jin 2.0 孪生融合**：
  - **5D 意图、体锚与关系格林证明（`QI4901`–`QI4905`）**：双语 `体锚`/`bulk_anchor` + `锚定`/`anchor` 跨意图预算/权限/定律传播、`意图`/`intent`（`升维`/`降维`/`格林` 无旋守恒/`预算`/`权限`）、开放可扩展 `量纲`/`unit`（内置 `ppm`/`bp`/`pct`、`mW`/`W`、`degC`）、跨列不等式（`COL op COL` 含同族换算）、通用任意项线性求和与符号消去守恒（`a + b + c + d == 100`）、区间减法与优先臂覆盖消去证明；`qi.manifest/1` 实盘直连 Jin 2.0 `contract import "*.qicart"` 零拷贝 POD 融合（`green_5d` + `phys_guard`）与篡改拒载（`D_FUSE_QI`）；
  - **4D 全语句有界流演与必停状态机（`QI4904`）**：单循环零分配集合管道（`| 筛 | 映 | 归约 | 取前 | 取当 | 计数 | 求和 | 最小 | 最大 | 任一 | 全部`）支持在 `let`/`return`/`assign`/`if`/`else if`/`while`/`assert` 与复合表达式中自动提升；O(1) 声明式流式 `游标`/`cursor`（强制正整数 `上限 N 步` + 自动生成 `_已步进`/`_重置`）、确定性 `平行试探`/`explore` 坍缩与 `兜底`/`fallback`；
  - **五族标准原语、5 座实证升级生产库与裸机 Ring-0 AOT**：`标准库.{感知,量纲,格林,流演,降维}`（预编进 `19` 模块 `qi_std.qlib`）、`libraries/qi_ext/green_5d/`（`GreenLoopFrame64 -> GreenVerdict48` + `APW1` 反相账本），以及经 A/B 实证原地升级的 `rel_query_guard`、`gen_stop_guard`（`-32.2%`）、`phys_guard`（`13` 律）、`agent_core`（1 体锚统领 4 意图 `24` 律）与 `guardrails`（`6` 律 + `AC_FLAG_ASCII_CI=2`），全部 `DLUT1` 零字节退化；`green_5d` 与 `phys_guard` 已验通 `baremetal-x64 == baremetal-arm64` 零导入 AOT；
  - **AI-Native 工程闭环**：`@范围(lo..=hi)` / `@range(lo..=hi)` 直通 `qi.manifest/1` 与 `QI4803`；`含任意【...】（忽略大小写）` / `contains_ascii_ci` 直发 `AC_FLAG_ASCII_CI=2`；`qi-native fix --apply --json` 零猜想自修复（含 v4.0 五态/体锚错拼与缺失 `结束` 补齐）；`qi-native explain QI4801..QI4905`；10 工具 `qi-native mcp` 沙箱（含 `green_curl` 报告）。
- `qi_runtime_jin.h` 由 `build-native.ps1` 通过 `lyi.exe header` 自动生成并与 [qi_runtime_jin_rt.h](native_bootstrap/jin_runtime/qi_runtime_jin_rt.h) 强校验，完整覆盖 `127` 导出（`72` 旧导出 + `55` `qi_runtime_rt_*`）。原生宿主直接对接纯金桥接（`qi-native bindgen --lang jin-bridge`）、Jin 2.0 `contract import` 或 C ABI（`qi_runtime_jin.h`）；面向归档 v1.9 Rust C ABI 的历史绑定已迁入 [archive/legacy-sdk-v1.9-readonly/](archive/legacy-sdk-v1.9-readonly/README.md)。
- 严格回放要求每行含 `args` 数组和 `expected`，按名称核对所有对象字段并保留列表顺序。仅测执行时可显式加 `--execute-only`。退出码非零表示命令失败。
- `.qicart v3` / `.qicart v4` 二进制零拷贝卡带验签与加载默认 **fail-closed**：空信任公钥拒收（`rc=8`）、支持逗号分隔多钥轮换与 `--revoked-key-ids` 吊销（`rc=9`）；v3（320B 头）在请求 `--allow-permission` 时拒收（`rc=10`），**v4（384B 头）**支持 64 位 `cap_mask`（含自动继承 `意图`/`体锚` 的 `预算`/`权限`、高位十六进制 `0x...`、`--allow-cap-mask` / `--allow-permission` 累加合并，越权拒收 `rc=11`）与 `--min-revocation-epoch` 吊销纪元门禁（`rc=12`）。
- 原生优先媒体工具 `qi-native media inspect|verify <file>` 优先按 CRC-32C + SHA-256 严格验签无相（`WXLYR1`/`WXPRG1`/`WXV1`）与无影（`WYF1`/`WYF2`）封装（篡改退出 `6`），兼容只读识别外部 `PNG`/`MP4`（`verify` 返回 `3`）。
- [English](README_EN.md) · [语言参考](docs/language-reference/REFERENCE.md) · [3.2.2 联调与实测](verification/releases/qi_v322_native/REPORT.md) · [历史 v3.3 验收报告](CHECK_REPORT.md) · [AI 速查卡](llms.txt)

<details>
<summary>历史版本资料（v2.7 及更早，原有构建命令、平台和基准不适用于当前分支）</summary>

# Qi（奇语言 / 鳍） v2.7 Native（0% Rust · 0% Python · 0% CRT · QIOS v6 声明式桌面工作台 + AI Agent 核心治理 + 波态工具 PTX 掩码桥 + 联网防污染 + 通用 AVX-512F `DLUT1` SIMD / `.jinpcc` + `HZ54-Turbo v5`）

> [English README](README_EN.md) · [零 Rust 原生自举指南 (`native_bootstrap/README.md`)](native_bootstrap/README.md) · [v2.7 涟漪天工原生验收报告](verification/releases/qi_v27_lianyi_code_acceptance.md) · [语言参考 (`REFERENCE.md`)](docs/language-reference/REFERENCE.md) · [仓库与文档索引 (`REPO_INDEX.md`)](docs/REPO_INDEX.md) · [交付包索引 (`dist/README.md`)](dist/README.md) · [可复现压测套件 (`scripts/bench/`)](scripts/bench/README.md) · [AI 速查卡 (`llms.txt`)](llms.txt) · [3 分钟上手](docs/QUICKSTART.md) · [在线 WASM Playground](https://sulinaillqw-cpu.github.io/qi-language/)

**Qi（鳍 / 奇语言）** 是一门面向软件开发者的**安全可控、强确定性规则与受控应用编程语言**——在双语言协同体系中，**奇语言（Qi）主攻「人类意图 / 业务规则 / AI 护栏 / 受控交互层 ↔ 计算系统」**，**金语言（Jin）主攻「计算语言 ↔ 机器硬件 / 操作系统原生 I/O 与算子内核」**，两者共享同一套 Typed IR、受检字节码（`v10–v17`）与高性能虚拟机底座。

> **v3.4 现役基线（`3.4.0-native` 引擎 · Jin `0.59.0-self-dev` 零 `--allow-legacy-unsafe` · `31/31` 零 Rust 零 Python 门禁全绿）**：详见 [`CHECK_REPORT.md`](CHECK_REPORT.md)（含 v3.4 主线 A `@范围`/`@range`→`qi.manifest/1`+`QI4803`、编译期 `AC_FLAG_ASCII_CI=2`、`qi-native fix --apply --json`、10 工具 `qi-native mcp` 沙箱、Phase 3a–3g 自然中文与增强静态证明、`.qicart v4` 64 位能力掩码、`media inspect|verify`、`QLB1` 预编译、`18/18` `qi_ext` 外库、WSL2 Ubuntu 6.6 `127` 导出 + AVX-512F `DLUT1` 及 [`examples/qi_jin_minimal_starter/`](examples/qi_jin_minimal_starter/)）。
>
> **历史里程碑 · v2.7.0-native（面向 `lianyi code` / 涟漪天工 · 当时 11/11 门禁）**：
> - **【P0-1】QIOS v6 确定性声明式桌面 UI 与增量 Diff 外库**（[`libraries/qi_ext/ui_workbench/`](libraries/qi_ext/ui_workbench/)）：纯函数式桌面工作台节点树、虚拟滚动窗口、零 JSON `"QIO6"` 64B `UiPatchOp64` 增量补丁帧与 `policy table guard_ui_mutation`（代际单调 + 跨会话/未保存草稿 `DraftOwner` 强隔离，14/14 黄金回放全过，AVX-512F `DLUT1` 单核 **`512M RPS` / `1.95 ns/op`**）；
> - **【P0-2】中英双语 AI Agent 核心治理外库**（[`libraries/qi_ext/agent_core/`](libraries/qi_ext/agent_core/)）：任务 DAG 环检测 + 并发文件写入冲突拦截 + 11 态生命周期 `transition_task_state`（**`580M RPS` / `1.72 ns`**）、直读 128B `MachineProfileFrame` 的 5 档物理思考强度路由 `route_thinking_tier`（零静默降级，**`358M RPS` / `2.79 ns`**）、任务边界感知动态上下文压缩 `decide_context_compression`（**`693M RPS` / `1.44 ns`**）与 CUA 视觉/语音桌面安全护栏 `guard_cua_action`（重启严禁重放，**`596M RPS` / `1.68 ns`**），20/20 黄金回放全过；
> - **【P1-3】非 Token 波态工具协议 & PTX Logits 掩码桥**（[`libraries/qi_std/src/wave_tool.qi`](libraries/qi_std/src/wave_tool.qi) + [`zh_wave_tool.qi`](libraries/qi_std/zh/zh_wave_tool.qi)）：`(vocab_size + 31) / 32` `u32` 位图精确对齐 Jin Bare PTX 8.7 `jin_v33_apply_logit_mask_f32`、语法 DFA 策略表 `step_grammar_mask`（**`944M RPS` / `1.06 ns/op`**）、Track A `JQN1-Binary` 零 JSON 帧 + Track B 防走私 JSON Function Calling 与双轨 SHA-256 离线复现；
> - **【P1-4】联网检索防污染与纯中文工程校验**（[`libraries/qi_ext/guardrails/src/lib.qi`](libraries/qi_ext/guardrails/src/lib.qi) + [`libraries/qi_std/zh/zh_sandbox.qi`](libraries/qi_std/zh/zh_sandbox.qi)）：`classify_web_source_trust`（**`586M RPS` / `1.71 ns`**，8/8 黄金回放全过）+ 零拷贝 `BytesView` 编译期 `.rodata_tbl AcDfaV1` 自动融合 + 纯中文路径沙箱与 Unified Diff 补丁严格校验；
> - **七核反向合流进金 V46.0（零分叉单核）& 通用 AVX-512F `DLUT1` 列间比较升级**：奇侧 7 枚底层硬件引擎（`qi_sha_jit_x64` / `qi_ed25519_jit_x64` / `qi_hanzi5_soa` / `qi_vm_kernel_fast` / `qi_v17_jit_x64` / `qi_dlut_simd_jit` / `qi_qicart_fast`）已反向合流为金 V46.0（`lyi 0.50.0-self-dev`）`bin/stdlib.jlib` 唯一权威内核，奇侧删除全部 7 份本地副本（净减 **`-21,061` 行**重复代码）并统一 `import from "std/qi_*.lyi"`；`std/qi_dlut_simd_jit.lyi` 新增寄存器对寄存器 `EVEX VPCMPQ`（`COL op COL`），全部 **7/7** 新增策略表达成 **`511/511` 三引擎比特级对等 + `21/21` `.jinpcc` 篡改拒收**；`qi-native bindgen --lang jin-bridge` 零修改直编经 `lyi --opt=2` 实测 100 万次调用 **`43 ns/次`（`0 B` 漂移）**；详情见 [`qi_v27_lianyi_code_acceptance.md`](verification/releases/qi_v27_lianyi_code_acceptance.md)。

> **v2.4–v2.6 Native 底座里程碑（0% Rust / 0% CRT · 现代 x86-64 硬件架构 W^X 密码学 + 零拷贝 `HZ54-Turbo v5` + 通用 AVX-512F `DLUT1` / `.jinpcc` + `QPLN1`）**：
> - **全新现代 x86-64 硬件架构 W^X 密码学引擎（100% 纯金直发原生机器码，严格 W^X `RW→RX`，全量保留非 AVX-512/非 SHA-NI 硬件分级回退，已合流进金 V46.0 `std/qi_sha_jit_x64.lyi` + `std/qi_ed25519_jit_x64.lyi` + `std/qi_qicart_fast.lyi`）**：
>   1. **运行时 `CPUID + XGETBV` 硬件探测与硬件哈希加速（`qi-native crypto-bench` / DLL `qi_runtime_cpu_caps`）**：在主机 Zen 5 自动识别完整能力掩码 `0x1FF`（`BMI1 | BMI2 | ADX | AVX2 | AVX512F | AVX512_IFMA_VL | SHA_NI | SSSE3_SSE41`）；**硬件 `SHA-NI` SHA-256**（`sha256rnds2`/`sha256msg1`/`sha256msg2`，含 W^X 标量回退）20 KB 仅 **`8.59–10.23 µs`（`2.38 GB/s`，较 W^X 标量快 `4.36×–4.79×` ↑↑、较 `std/sha256` 快 `5.74×–5.86×` ↑↑↑）**；**W^X BMI2 `rorx` SHA-512**（含非 BMI2 `ror` 回退）256 B 仅 **`661–923 ns`（较 `std/sha512` `8.24 µs` 快 `8.9×–12.5×` ↑↑↑）**，11 种 NIST 边界长度（77 组摘要）100% 比特精确；
>   2. **三级自适应 Ed25519 W^X 机器码引擎（`qi_runtime_ed25519_tier`）**：`Tier 0` 基线标量 `40.89 µs` → `Tier 1` **`BMI2 (mulx) + ADX (adcx/adox)` 双进位链 `4×64-bit` 连续平方 `36.60 µs`（`1.12×–1.15×` ↑）** → `Tier 2` **Zen 5 原生 256-bit `AVX-512 IFMA + VL`（`ymm0..ymm31` `vpmadd52luq`/`vpmadd52huq`，不降频、寄存器常驻零溢出）+ 2-lane 并行 `ge_frombytes_2x(A, R)` + 零 `fe_inv` 射影恒等检验**，纯单条 Ed25519 验签压至 **`20.16–23.78 µs`（较 v2.3 `41.3 µs` 快 `1.74×–2.05×` ↑↑）**；
>   3. **密码学随机化批量 Ed25519 验签（`qi_runtime_verify_ed25519_batch`）**：采用 128-bit 不可预测 SHA-512 随机乘子 `z_i ∈ [2^127, 2^128-1]`（可靠性误差 `≤ 2^-127`）+ 4-way `AVX-512 IFMA` `ge_frombytes_4x` + 共享倍点 Straus 算法 + 零 `fe_inv` 检验，坏签名可自动二分定位精确索引；实机单核均摊 **`N=16` `14.47 µs/条` / `N=32` `13.81 µs/条` / `N=64` `12.68 µs/条`（单核 `78,864 sigs/s`，DLL C ABI Batch 64 `12.91 µs/条` / `77,437 sigs/s`，较 v2.3 单条快 `3.26×` ↑↑↑）**；
>   4. **`.qicart v2` 端到端冷验签+加载正式反超冻结 Rust**：全链路切入 `SHA-NI` + `AVX-512 IFMA` 后，同机对拍实测 **Native `109.8 µs`（`9,106 RPS`）vs 冻结 Rust AVX2 `156.4 µs`（`6,392 RPS`）——反超冻结 Rust `1.42×` ↑↑**（较 v2.0 `5,023 µs` 快 `45.7×` ↑↑↑，`live_handles == 0`）。
> - **0% Rust 原生 x86-64 AOT 自举编译器 `qic_v2_aot.dll`（进程内 `54 µs` 破百微秒 + 全量 `qi_std` 冷测反超 Rust `3.43×`）**（[`native_bootstrap/jin_runtime/qi_lybc_aot_to_jin.lyi`](native_bootstrap/jin_runtime/qi_lybc_aot_to_jin.lyi) + `native_bootstrap/qi_compiler/src/*.qi`，PE 导入表严格仅有 `['kernel32.dll', 'shell32.dll']`）：3 阶段不动点 **`SHA-256(AOT) == SHA-256(C1) == SHA-256(C2) == SHA-256(C3) == ad8ed4a9e1b44873...`**（168 函数 / 43,684 条指令），进程内纯 AOT 编译 `tiny` **`54–68 µs`**、`tiny check` **`19–21 µs`**、全量 29 文件 `qi_std` 真冷 `--no-cache` **`244.3 ms`（反超冻结 Rust `838.1 ms` 达 `3.43×` ↑↑↑）** / 热缓存 **`49.7 ms`（反超 Rust `73.6 ms` `1.48×` ↑）**。
> - **Unicode 18.0 全量 `103,575` 汉字 + `127,673` 真实词条中文五态库 & 端到端「五态中文用户意图运行架构」**（[`libraries/qi_ext/hanzi5/`](libraries/qi_ext/hanzi5/) + 纯金零 Python 构建器 [`build_hanzi5_hz5.lyi`](libraries/qi_ext/hanzi5/scripts/build_hanzi5_hz5.lyi) → `hanzi5_full.hz5` + [`intent_policy_zh.qi`](libraries/qi_ext/hanzi5/src/intent_policy_zh.qi) + [`qi_hanzi5_soa.lyi`](native_bootstrap/jin_runtime/qi_hanzi5_soa.lyi)）：
>   1. **全量真实中文底座（0% 合成数据，0% Python 离线打包）**：由纯金原生构建器 `qi_build_hanzi5.exe`（`3.15s`、PE IAT 仅 `kernel32.dll + shell32.dll`）直接编译 Unicode 18.0 Unihan 全部 `102,999` 汉字 + 五笔86补充字（L1 BMP `20,992` + L3 Ext A–J 与兼容区 `82,583` = **`103,575` 真实汉字**）与 **`127,673` 条真实 2–8 字词条/成语**（CC-CEDICT `109,643` + Rime 五笔86 `18,030` 独有词条）；4 路 SWAR 扫描达 **Q1 `0.200–0.207 ns/字`（50.0 亿字/秒 ↑↑↑）**、**Q2 `0.776–0.801 ns/字` ↑↑**、16 字热编 **`49–52 ns`**、安全归一化 **`157 ns`**；
>   2. **端到端「五态中文用户意图运行架构」（`qi-native intent` / `intent-bench` / DLL `qi_runtime_hanzi5_intent`）**：打通 **① 安全归一化 → ② 12.7 万词零拷贝分词与语境消歧 → ③ 五态音形容错槽位对齐（0% 幻觉拒猜 `ASK_CLARIFY`）→ ④ 64B `@布局(c, 大小 = 64)` 结构体直入纯中文奇语言 `公开 策略表 裁决中文意图` W^X x86-64 JIT 纳秒裁决**；纯中文 `策略表` W^X JIT 仅 **`18–20 ns`**（五段全链路 **`12.4–13.7 µs`**，`live_handles == 0`）。
> - **100% 纯金零 Rust + 零 Python 原生运行时与验证套件全面碾压冻结 Rust Oracle（Ryzen 9 9955HX 16C/32T，8/8 门禁 + 2×2 对拍 + 6 大类压测 + 8 维审计 23 秒全绿）**：连外围验收门禁、2×2 跨引擎对拍、6 大类压测与 8 维综合审计也已全部用**纯金（`.lyi`）**重写为 [`qi_verify_native.exe`](native_bootstrap/bench/qi_verify_native.lyi) + [`bench_capi_head2head.exe`](native_bootstrap/bench/bench_capi_head2head.lyi) + [`qi_harness_workers.dll`](native_bootstrap/bench/qi_harness_workers.lyi)，全部 **8 个原生二进制** PE 导入表严格仅有 `['kernel32.dll', 'shell32.dll']`，彻底消除 Python `ctypes`/GIL 壳噪音并实测出真实硬件峰值：
>   - **Pure-VM（0% JIT）5/5 全胜 Rust**：`lcg_10k` **`924 MIPS`（`2.26×` ↑↑）**、`W3` **`1.81×` (1T) / `1.98×` (32T) ↑↑**、`interface` **`1.81×` (1T) / `1.86×` (32T) ↑↑**；
>   - **W^X Native JIT 12/12 全胜 Rust**：`lcg_10k` **`1.33×` / `1.95×` ↑↑**、`pod80` 1T 批 **`17.33 ns` (`6.24×` ↑↑↑)** / 32T **`1.59 ns` (`626.5M RPS`, `4.63×` ↑↑↑；4096 批 32T 峰值 `703.45M RPS`, `4.07×` ↑↑↑)**、`policy64` 32T **`1.08 ns` (`921.5M RPS`, `7.74×` ↑↑↑)**、`compute_policy` 32T **`446.5M RPS` (`3.00×` ↑↑↑)**、`curriculum` **`1.05×` / `1.58×` ↑↑**、`v17 Auto-AC` **`191.8 ns` (`1.29×` ↑)**；
>   - **C ABI、卡带与 10K 回放全线领先**：`registry_invoke_pod` **`207.9 ns` (`1.24×` ↑)**、`invoke_bin` **`1,338.6 ns` (`1.05×` ↑)**、`.qicart v2` 冷验签+加载 **`104.5 µs` vs Rust `126.6 µs` (`1.21×` ↑)**、10,010 条 6 大域 AI 护栏 `replay --jobs auto` **`77.89 ms` (`128,507 RPS`, `1.40×` ↑)**、批量 Ed25519 `N=64` **`11.18–11.52 µs/条`（单核 `89k sigs/s` ↑↑↑）**；
>   - **8 维综合审计 8/8 全绿**：`374/374` 比特级 0 损失（`0.0000%`）、`12/12` 对抗陷阱 100% 对等（跨线程取消抢占 **`31.2 µs` 快于 Rust `47.4 µs` ↑**）、`16T 102,400` 混合压测（含在线热回滚）仅 **`7.05 ms`（`14.51M RPS`、`0` 错误）**、`+0.0 KB` 稳态内存漂移、`live_handles == 0`。
> - **历史 Rust 脚手架封存策略（Option A）**：原有 `crates/*.rs` 已在提交 `b857bb0` 打上只读基线标签 **`v1.9-rust-final`** 封存留作对拍标尺，日常开发、验收、压测与词库构建均直接运行 0% Rust / 0% Python 的 `native_bootstrap/out/qi-native.exe`、`qi_runtime_jin.dll`、`qic_v2_aot.dll` 与 `qi_verify_native.exe`（详见 [`native_bootstrap/verify_zero_rust_v20.ps1`](native_bootstrap/verify_zero_rust_v20.ps1) 与 [`native_bootstrap/bench/qi_verify_native.lyi`](native_bootstrap/bench/qi_verify_native.lyi)）。

> **客观适用边界（先说清楚）**：Qi 最适合作为**嵌入式策略/规则/AI Agent 护栏引擎、强确定性业务校验核心、以及 Jin 原生算子的高频控制面**（需要毫秒级死循环熔断、零 `unsafe`、防 ReDoS/JSON 走私、Ed25519 签名热更与离线复现）。Qi 有意不内置隐式文件系统/Socket/系统时钟副作用——如果你需要无约束的通用 Web 后端或任意底层系统编程，请使用宿主的受控 `CapabilityGateway` 或交给 Jin 原生层。

---

## 一、Qi（鳍）是什么？解决什么问题？

在金融定价、风控审批、运维变更门禁以及 **AI Agent 工具调用护栏（MCP / Function Calling）** 场景中，直接把脚本语言（如 Python/JS）嵌入主服务通常面临四大难题：**死循环拖垮宿主、正则表达式 ReDoS 攻击、隐式文件/网络副作用、以及规则热更新难以验证回滚**。

**Qi（鳍）的核心价值：**
1. **绝对可控，不失控不崩宿主**：每次执行均受指令数、工作量、槽位、调用深度、绝对 deadline 与取消令牌的协作式管控；CLI 默认 `qi run` 统一执行 **50,000,000 指令 / 10 秒**上限（`while true {}` 自动熔断，彻底消除新旧指令集之间的 100k 断崖），严格沙箱 `qi run --bounded` 默认 **100,000 指令 / 1 秒**，两者均支持 `--max-instructions N` 与 `--timeout-ms M` 自由调节，且熔断时不泄露中间态、不污染已提交数据。
2. **强确定性与零 `unsafe` 安全内核**：无隐式文件/网络/时钟副作用，内置线性时间防 ReDoS 正则（`qi_std.pattern`）、Byte-Class 压缩 DFA 多模式自动机、精确无漂移定点数（`qi_std.decimal`）、拒收重复键防走私的 JSON 解析器（`qi_std.json`）与 SSRF 出站识别（`qi_std.net`）。
3. **纯解释器 584 MIPS + 32 核对象热路径全面破纪录 + 双架构无箱 Frame JIT & Native AOT 导出**：共享虚拟机 `lyi_vm` 强制 `#![forbid(unsafe_code)]`，采用 **VM-1/VM-2 架构 + 零 `unsafe` TLS 值池 + 6 条精确记账超指令（`OP_INC_LOCAL` / `OP_CMP_LT_LOCAL_PARAM_JIF` / `OP_LOAD_LOCAL_CONST_ADD` / `OP_CONST_INT32_OP` / `OP_LOAD_LOCAL|PARAM_READ_FIELD`）与无锁 `u64` 身份标识**（8 字节 `CompactOp` 紧凑指令流、32 指令寄存器批次计费、寄存器缓存 `peak_ops`、免结构体 `Arc` 克隆直读字段、第 2 次查询惰性晋升 O(1) HashDoS 防护 `Map` 索引、有界 TLS 节点/分块 slab 复用）及字节码 `v16` 原生 SWAR `tzcnt` + 精确 2 字节 L1 过滤 AC/防走私 JSON/SSRF 原语，**进程内纯解释器吞吐跃升至 `571.9–584.5 MIPS`（1T）/ `7,770.1–7,873.0 MIPS`（32T）**，复杂对象 `W3` 达 `21,440 RPS`（`14.28×`）、`interface` 动态派发 32 核突破 `113,781 RPS`（`14.10×`）；原生后端 [`crates/qi_jit`](crates/qi_jit) 采用 **`FunctionId` 零哈希直索引表** 支持 **x86-64 与 AArch64 无箱 Frame/POD JIT（`policy table` `44–49 ns` / `347.75M RPS`、`80B+32B→80B` `57 ns` / `248.37M RPS`、`qi_std.math` `51–62 ns` / `282.72M RPS`）+ 混合宿主调用跳板 + `.qiaot` Native AOT 离线机器码导出**，严格保留 **16 MiB / 128 程序硬上限 LRU 常驻缓存**与精确指令/取消管控。
4. **零胶水宿主契约、统一 `.qicart` v2 商业卡带、`AgentLoop` 闭环引擎（`v2.0-M1`）与冷启动/数学调度全面进化（`v1.6.1–v1.9.0`）**：
   - **`v2.0-M2` + RFC-QI-01 / 02 / 03（W^X JIT 零拷贝 `BytesView` + Auto-AC、双轨零漂移 Jin 桥、硬件无关异构策略外库、泛型 `rust-bridge` 与纯 Jin 零 Rust Ed25519 验签）**：
     - **RFC-QI-01（真 `.lybc v17` + 一等不可逃逸 `BytesView` + 编译期 Section 5 `.rodata_tbl` Auto-AC + 双架构 W^X JIT）**：在保持 `.lybc v10–v16` 100% 向后兼容（支持 `qi build --artifact-version 16|17`）、`lyi_stdlib`/`lyi_vm`/`qi_host_sdk`/`qi_cli` 100% `#![forbid(unsafe_code)]` 且 `.qi` 源码绝不暴露裸指针的前提下，正式落地一等不透明只读值类型 **`BytesView`**（支持 `.len()`/`.is_empty()`/`.byte_at(i)`/`.contains(...)` 与原始非 UTF-8 二进制切片，编译期 `QI4603` 与字节码校验器双重禁止逃逸到返回值/结构体/枚举/容器/闭包）、`.lybc v17` 第 5 段只读常量表 **`.rodata_tbl`**（`U32Array` / `AcDfaV1`）与 4 条受检只读指令（`LoadViewU8 (102)`、`LoadRodataU32 (103)`、`ViewLen (104)`、`ScanRodataAc (105)`）；x86-64 W^X JIT 升级为 **预缩放直址 `AcDfaFast16`（4 周期单 `[rax+rdx]` L1 查表 + 4× 展开根跳 + 256B 协作计费/取消）**，AArch64 W^X JIT 同步完成 ±4 GiB `ADRP+ADD` `.rodata` 重定位与全部 v17 指令编码对等（单元测试 + `aarch64-linux-android` 交叉编译通过，真机待 ARM64 CI 运行）；静态 CRT Release 实测 50 条规则 × 128 B 1,000,000 次调用：**`BytesView` 1T 仅 `117.6 ns`（`8.50M RPS` ↑↑）**、**`String` 1T `118.4 ns`（`8.45M RPS` ↑↑）**、**32T `131.26M RPS`（`15.54×` ↑↑↑）**，含 16B POD 配置 + `is_empty`/`=="health"`/`len` + 50 规则 AC + `char_at(0)` → 32B 决策的一体化混合网关单核 **`175.2 ns`（`5.71M RPS` ↑↑）**，对抗空指针/负长度/10MB/越界（`LYI5027`/`status=6`）/取消/紧预算全量与 `lyi_vm` 100% 一致（`0 B` 漂移、`live_handles = 0`）；
     - **RFC-QI-02（`qi bindgen --lang jin-bridge` 生产化双轨零漂移）**：默认遵循 Jin v35 `std/` 官方模块协议（`--stdlib-prefix std/` 可覆盖），将 VM 工作区与 `wb`/`cb` 槽位预分配复用于生命周期句柄，在外部独立目录实测 `lyi.exe build --opt=2` 零修改直编并跑通 **100 万次 x64 W^X JIT + 100 万次强制 VM 回退 + Track B `QI_BIN_ABI_V1` SSRF（`400 ms`、双轨均 `0 B` Arena 漂移）**；
     - **RFC-QI-03（标准 128B `MachineProfileFrame` + 硬件无关异构算力外库 `libraries/qi_ext/compute_policy/`）**：在 `qi_std.jin_abi` / `qi_host_sdk` / `qi_runtime_capi.h` 沉淀与 Jin `machine_auto_profile.lyi` 逐字节对齐的 128B `MachineProfileFrame`（`MP10` v1），外库提供零核心膨胀的一等 `policy table`（`select_memory_tier`、`assign_hetero_pipeline`），20 组跨端虚拟硬件画像 `qi replay` **`20/20` 命中、`P50 = 2 µs`、`P95 = 8 µs`**；
     - **`v2.0-M2` 泛型 `rust-bridge` + 纯 Jin 零 Rust `.qicart` v2 Ed25519 验签直载 + 双旗舰无痛落地包**：`qi bindgen --lang rust-bridge` 原生映射泛型 `Option<T>` / `Result<T, E>` / `Map<K, V>`（`Vec<(K, V)>`），配套 [`examples/psr_typed_workflow_v2/psr_liucheng_dropin.qi`](examples/psr_typed_workflow_v2/psr_liucheng_dropin.qi) 直接替换 PSR-Ziyan 位打包 hack、[`examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi`](examples/wuma_v44_unified_v2/wuma_v45_dropin_gateway.qi) 一键双轨接入 Wuma v45；`native_bootstrap/out/qi-native.exe`（仅导入 `kernel32.dll + shell32.dll`，0% Rust / 0% OpenSSL）内置纯 Jin RFC 8032 Ed25519 验签与 `verify-qicart` / `run-qicart`（8/8 密码学对抗全绿，并现场 **`5.36 ms` 验签通过 Wuma 生产卡带 `wuma_v45_policy.qicart` `version_seq=4500`**）。
   - **`v2.0-M1` 真实下游宿主痛点攻坚（服务 PSR-Ziyan 与 涟漪大模型 Wuma v44）**：
     - **零胶水强类型宿主桥接生成器（`qi bindgen --lang rust-bridge | jin-bridge`）**：`--lang rust-bridge` 直接从 `.qi` 源码生成零 `unsafe`（`#![forbid(unsafe_code)]`）强类型 Rust 宿主桥，**一套桥接同时覆盖 `QI_BIN_ABI_V1`（`struct`/`enum`/`Vec<T>`/`Option`/`Result`/`Map`/`String`，彻底消灭手写 `f"{{\"version\":1,...}}"` JSON 拼串与位打包 hack）与 `QI_JIN_POD_ABI_V1`（`@layout(c)` 纳秒级无箱 JIT）**，静态 CRT Release 实测 PSR-Ziyan 6 域场景规划器 [`examples/psr_typed_workflow_v2/`](examples/psr_typed_workflow_v2/) `plan_scene` 仅 **`5.13 µs`（`195,080 RPS`，较预编 JSON `5.78 µs` 再快 `1.13×` ↑ 且零 JSON 漂移）**、同模块画笔 POD `eval_brush_pod` **`124.9 ns`（`8.01M RPS` ↑↑）**；`--lang jin-bridge` 直接生成纯 Jin 进程内 W^X x86-64 JIT + ARM64 VM 类型化桥接 `.lyi`，实测 [`examples/wuma_v44_unified_v2/`](examples/wuma_v44_unified_v2/) 零修改被真实 Jin v35（`lyi.exe build --opt=2`）编译为 **0% Rust 原生 `.exe`** 并在 W^X JIT 上一次跑通单源 `route_math`（64B→32B）+ `eval_organism_step`（40B→32B），彻底终结重复写两份数学路由与手写 `call_i64_2/3/4` 胶水；
     - **统一商业卡带标准 `.qicart` v2（`qi cartridge pack | inspect | verify` + `qi_host_sdk::cartridge_v2` + C ABI）**：以确定性二进制待签流（Rust `ring` 与纯 Jin `qicart_v2.lyi` 均可逐字节验签）统一权限清单（`permissions` 最小权限白名单）、防回滚单调号（`version_seq`）、密钥吊销（`revoked_key_ids`）与宿/卡带双向限额钳制（`clamp_limits`），静态 CRT Release 实测 Ed25519+SHA-256 验签仅 **`68.31 µs`**、验签+加载 `.lybc` 仅 **`1.23 ms`**（零源码冷编译），C ABI 暴露 `qi_runtime_pack_qicart_v2_json` / `qi_runtime_verify_qicart_v2_json` / `qi_runtime_load_qicart_v2_file`（严格 `live_handles = 0`）；
     - **官方可嵌入 AI-to-Qi 闭环引擎（`qi_host_sdk::agent_loop` + C ABI）与可复用 `JQN1` 客户端（`qi_host_sdk::jqn_client`）**：单一活体规范源 `QI_AI_SPEC_CARD`（直链 `llms.txt`，`qi_runtime_agent_spec_card`）消灭宿主硬编码过期语法卡；`run_agent_heal_and_pack` / `qi_runtime_agent_heal_and_pack_json` 将脏 LLM 输出去围栏、多轮语法/缺 import 自动修复、受限 Shadow 试跑（含基线 Diff）与一键 Ed25519 `.qicart` v2 封包压进 **`5.46 ms` 端到端**；`qi_host_sdk::jqn_client` 提供零 `unsafe` `JqnKeepAliveClient` 与 `jqn_dispatch_udp_or_stream` 供任意 Rust 宿主直连 `qi daemon`。
   - **v1.9.0 真实冷启动全面优化、工程易用性对齐与零 Rust `v2.0` 自举预演**：
     - **可达函数 Tree-Shaking DCE + 进程级 `qi_std` AST 解析缓存**：`qi_frontend` 在语义阶段仅按可达调用图类型检查并降级真正被用到的标准库函数（`--no-dce` / `QI_NO_DCE=1` 可关闭），`dec.lybc` 从 `63,658 B` 瘦身至 **`18,879 B`（-70.3% / 3.37×）**，6 大域 `ai_sec.lybc` 从 `306,952 B` 瘦身至 **`119,882 B`（-60.9% / 2.56×）**；无缓存纯冷启动 `qi run ai_agent_security_pack.qi` 从 `52.7 ms` 降至 **`33.5 ms`（1.57×）**，`qi audit` 从 `86.4 ms` 降至 **`61.0 ms`（1.42×）**；
     - **默认开启内容寻址 SHA-256 `.qi-cache` + ThinLTO 二进制瘦身**：本地内容寻址磁盘缓存默认开启（`--no-cache` / `QI_NO_CACHE=1` 可关闭，存放于系统本地缓存目录不污染项目仓库，篡改自动自愈）；同频同秒 A/B 实测 `qi run ai_agent_security_pack.qi` 从 `52.7 ms` 降至 **`11.5 ms`（4.57×）**，`qi test libraries/qi_std`（29 个测试文件）从 `1,428.0 ms` 降至 **`79.4 ms`（17.99×）**；配合 `[profile.release] lto = "thin"` + `strip = "symbols"`，`qi.exe` 瘦身至 **`10.33 MiB`（-10.4%）**、`qi_wasm.wasm` 瘦身至 **`2.38 MiB`（-4.6%）**，OS 进程拉起底噪压进 **`9.9 ms`**；
     - **按需显式 `qi daemon`（默认关闭、300 秒空闲自动退出，内置 Jin `JQN1` 二进制协议 + 波粒热槽）**：显式 `qi daemon start` / `qi --daemon run|check|build|test|replay|audit` 提供 256-bit 常量时间鉴权环回工作进程（零 `unsafe`、零后台常驻负担、Windows 零管道继承挂起），原生实现源自 Jin `jqn_transport.lyi` 的 **24 字节 `JQN1` 二进制协议（IEEE CRC-32 校验）+ UDP 6G 零握手数据报（0 `TIME_WAIT`、>60 KiB 无感回退流）+ Keep-Alive 持久二进制流（Unix 同步支持 `AF_UNIX`）**，叠加 Jin `jind` 风格 **Wave-Particle 内存波粒热槽**（50 ms `racy-clean` SHA-256 防竞态），实测纯 `ping` **`27.9–37.9 µs`（较旧 TCP+JSON 快 `14.6×–15.4×`）**、完整 6 大域 AI 护栏 **`0.079–0.114 ms`（较旧 TCP `1.09 ms` 快 `9.6×–13.8×`）**、`qi check --json dec.qi` **`0.101–0.143 ms`（较旧 TCP `3.18 ms` 快 `22×–31.5×`）**、全量 29 文件 `qi test` 仅 **`20.4–20.8 ms`（较旧 TCP `43.8 ms` 快 `2.1×`）**，20,000 次持续压测 **0 错误、`+0.00 MiB` 稳态内存漂移、0 个 UDP `TIME_WAIT` 端口消耗**；
     - **标准库人体工学 + Python/Node SDK 全面齐平**：`qi_std.decimal` 新增 `from_cents`/`from_whole`/`format`/`is_ok`/`unwrap_or`/`add_or`/`sub_or` 与 `Decimal` 实例方法；`qi_std.math` 新增 `Point3D` 算术方法、`Motor3D::from_rotation_{x,y,z}`、`Ball64::from_interval/lower/upper/contains`；Python `ctypes` 与 Node.js `N-API` 同步补齐 `route_math_op` / `math_route_frame` 与 `JinLibrary` / `JinBoundSymbol`（实机调通 Jin v30.1 `jin_tier2_math.dll`，严格 `live_handles = 0`）；
     - **零 Rust 纯 Jin + 纯 Qi 原生主线（`v2.0` → `v2.6.0-native`，10/10 门禁全绿）**：纯 Qi 自举多模块编译器 [`native_bootstrap/qi_compiler/src/`](native_bootstrap/qi_compiler/src/) 经 `qic_v2_aot.dll`（`lyi --opt=2`）原生加速，实现 `C2 == C3` SHA-256 不动点、统一中文五态 `HZ54` 103K、通用无分支 AVX-512F `DLUT1` SIMD + 实时 `.jinpcc` 数学证明、纯奇上下文微推理与 `QPLN1` 208B 签名微计划（历史 v1 `qic.qi` 与旧 `jin_vm/` 已清仓归档于 `v2.6.0-native` 前 tag，日常 0% Rust / 0% Python / 0% CRT，PE IAT 严格 `kernel32.dll + shell32.dll`）。
   - **v1.8.0 统一数学调度层 (`qi_std.math`)、Markov-2 热冷联动与 Qi↔Jin 5 大 Tier-2 实机闭环**：
     - **内置 `qi_std.math` 统一数学调度层**（同步内嵌进 `qi` CLI、`qi_host_sdk` 与 `qi_wasm`）：提供 `@layout(c)` `64B → 32B` 硬件校准异构选核与防误用硬闸门 `route_math_op`（直出无箱 Frame JIT，实测 **`82 ns` / `12.13M RPS` 单核、`190.07M RPS` 32 核**），自动覆盖全部 11 大数学家族并硬拦截高维 FMM（`dim != 3` 报 `-101`）、无重排 1-bit HDC（`-102`）、精确安全场景误用概率布隆过滤（`-103`）、病态求解器误用 Naive BF16（`-104`）与大稠密块强制跨 PCIe 卸载（`-105`）；同步提供高层 `impl` 封装 **`Motor3D`**（64B PGA3D 刚体变换）、**`Ball64`**（16B 认证球算术与奇异除零拒收）、**`TensorView128`** 校验构建器、**`SpectralOp`/`fwht_small`**、**`SparseGraph`**、**`TtMpo4`** 与 **`SymplecticOrbit`**；
     - **`NodeVault` 有界二阶马尔可夫预取 + `SemanticVaultRouter` 双层热冷纳秒路由**：新增固定容量 2-way 组相联 2 阶马尔可夫预测器（区分同前驱分叉链路 `A→B→C` vs `D→B→E`），并打通零锁 L1 TLS 精确热层探针（`query_and_execute_tiered`）与 4-bit 位平面 SWAR 交错冷扫 `HadamardBitPlaneVault`（精确 16× 压缩 + FP32 重排）：`1,024 × 64D` **热层 L1 命中实测 `377 ns`（`2.65M RPS` 1T / `34.53M RPS` 32T，`peak = 33/64` 严守硬上限）**，全新冷查询全库扫描 **`3.19 µs`（`4.28M RPS` 32T）**；
     - **Qi v1.8.0 ↔ Jin v30.1 5 大 Tier-2 数学库全量实机零 JSON 纳秒联调 + 100% 离线 SHA-256 回放**：在 `qi_runtime_capi` 新增 `lyi-cabi/1.0` 动态加载、双向 32B SHA-256 契约验签与零分配预绑定符号快路径（`qi_runtime_jin_load_library` / `qi_runtime_jin_bind_pod_v1` / `qi_runtime_jin_invoke_bound_pod_v1` / `qi_runtime_jin_free_symbol`，保持 `qi_host_sdk` 100% `#![forbid(unsafe_code)]` 与 `live_handles = 0`），通过 `scripts/verify-jin-tier2-interop.ps1` 用真实 `lyi.exe library` 原生编译 5 大 Jin 数学库 DLL 实机联调：热态预绑定 `pga3d_step` **`360 ns`（`2.78M RPS`，Qi↔Jin 误差 `0.00e0` 0-ULP 逐比特一致）**、八分之一波对称直算旋转因子 `spectral_ops`（`N=256` FFT 误差 **`3.55e-15`** / **`417.1 ns/点`**）、4 阶 Yoshida 辛积分 `symplectic_lie`（10,000 步能量漂移 **`9.60e-12`** / **`189.5 ns/步`**）、4 模 `tensor_net` **`3.12 µs`**（误差 `2.22e-16`）、Hilbert 6×6 `ball_linalg` **`4.52 µs`**（奇异矩阵严格拒收 `-2`），卸载 Jin DLL 后 6/6 调用实现 **100% 离线 SHA-256 逐字节确定性回放**。
   - **v1.7.0 语法原生算法、零 `unsafe` TLS 值池与 Frame JIT 跃迁**：
     - **一等声明式决策表 `policy table`**：无保留字冲突的上下文关键字 `policy table` / `when` / `default`（支持 `,` 与 `&&` 复合区间/等值谓词与 `const` 常量引用），编译期静态执行空区间检查（`QI4801`）、单规则及多规则联合死规则/遮蔽审计（`QI4802`）与缺省兜底检查（`QI4803`），自动降级为 $O(\log R)$ 平衡 BSP 二叉决策树并无缝接入无箱 Frame JIT（`64` 规则 × `2` 维实测 **`79 ns` / `12.60M RPS` 单核、`160.94M RPS` 32 线程**）；
     - **编译器自动 AC 融合（Auto-AC）+ SWAR/L1 根跳快路径**：源码中对同一纯 `String` 表达式连续 `>= 4` 条 `.contains("...")` / `string_contains` 的 `||` 逻辑链自动融合为单次线性 Byte-Class DFA 扫描（严格保持短路顺序且跳过 `Map.contains`，`8` 字面量 × `2 KB` 仅 **`1.93 µs` / `6.26M RPS` 32T**）；`lyi_stdlib` 底层新增零 `unsafe` 8B SWAR 前置过滤与 4× 展开 512B L1d `root_next` 根跳，常驻 `3,200 × 2 KB` AC DFA 从 `3.72 µs` 提速 **6.31×** 至 **`0.59 µs`（`24.75M RPS` 32T）**；
     - **`lyi_vm` 零 `unsafe` TLS 值池（`ValueArena`/slab 复用）与无锁 ID**：消除 `ProgramIdentity` / `SchemaIdentity` 跨核 `Arc` 原子缓存行踩踏并复用堆节点与 `List` 分块（精确维持 `workspace_bytes` / `work` 上限与零泄漏），**`Pure-VM W3` 32T 从 `4,360` 飙升至 `18,053 RPS`（`+314%`）**、**`Pure-VM interface` 32T 从 `27,193` 飙升至 `93,804 RPS`（`+245%`）**；
     - **完整无箱 Frame JIT（x86-64 实测 + AArch64 编码对等）**：支持 POD-to-POD 互调（含 `&&`/`||` 合成逻辑助手与结构体返回值直写）和 `[T; N]` 标量数组直接写入局部帧槽融合，真实官方外库 **`qi_ext/curriculum`（`216B→160B` `[Int; 16]` + `Decimal`）从 `15.84 µs` 跃迁至 `0.28 µs`（单核 `56.6×` / 32 核 `37.93M RPS` `45.2×` 提速）**；AArch64 无箱 Frame/POD 后端已完成指令编码对等、单元测试与 `aarch64-linux-android` 交叉编译校验（真机性能待 ARM64 CI/实机运行验证）。
   - **v1.6.2 契约统一、批量零拷贝帧与数学总线打通**：
     - 语言新增 **模块级编译期常量 `[pub | priv] const NAME [: Type] = EXPR`**（支持受检算术/位运算/跨模块引用/循环检测 `QI4702`，零运行期开销）与优雅布局属性 **`@layout(c)` / `@layout(c, size = N)`**（与旧 `@repr(c)` 100% 等价兼容，正式确立 **`Frame` 固定帧 + `View` (`JTP-1`) + `Wire` (`QI_BIN_ABI_V1`)** 三层数据模型）；
     - 新增 **`qi_runtime_invoke_frame_batch`**（兼容别名 `qi_runtime_invoke_pod_batch`）并接入 Python `ctypes` / Node.js `N-API` SDK：v1.7.0 实测 Python 均摊延迟 **`0.130 µs`（772 万 RPS，较单条 `2.275 µs` 提速 17.55× ↑）**，Node.js 均摊延迟 **`0.129 µs`（774 万 RPS，较单条 `0.447 µs` 提速 3.46× ↑）**；
     - 完整暴露经 RTX 5070 Ti + Zen 5 实机校验的 5 大零 `unsafe` 非矩阵数学引擎到 C ABI（**`qi_runtime_math_*`**：`ButterflyOrthogonal` `O(d log d)`、`HadamardBitPlaneVault` 2-bit 位平面+精确 FP32 重排、`SpatialMultipole3D`、`SparseSemiringGraph`、`SplitBf16Codec` 0-ULP 桥与 `route_hetero_op` 路由闸门）；
     - 沉淀并实测对齐 **Jin v30.1** 全套零 JSON 契约：`qi_std.jin_abi`（`TensorView128` 128B `JTP-1`、`SnapGuardPod64`→`SnapGuardDecision32`、`Motor64` 64B PGA3D 刚体运动子、`BallF64` 16B 认证球数）+ `qi_host_sdk::jin_bridge` 完整接入 **`lyi-cabi/1.0`**（`jin_library_contract_v1` 32B SHA-256 双向验签 + `JIN_STATUS_BUSY = 7` 协作式有界重试 + `JTP-1` 离线 SHA-256 录播回放）。
   - **日常语法糖与开箱即用工程体验（v1.6.1）**：支持可选变量类型注解 **`let x: Type = expr`**（含接口自动装箱）、零导入链式内建方法（`String`、`List<T>`、`Map<K, V>`）、确定性插入序 **`for k in map`**、`qi new --template crm|cmdb|guardrail` 及任意 `qi.toml` 工程与 `qi test` 自动挂载内嵌 `qi_std`、`qi build [FILE.qi] [--out FILE]` 单文件编译。
   - **面向对象与字节缓冲**：零闭包开销的固有方法与关联函数（`impl Type { ... }` / `Type::new()`）、零 `unsafe` 运行时多态 **`interface Name` + `impl Interface for Type`**（支持异构 `List<Rule>` 自动协变装箱与 `QI4701`–`QI4705` 校验），以及每 64 位字打包 8 字节的 **`qi_std.bytes`**（内存密度为 `List<Int>` 的 **8×**）。
5. **无箱 `@repr(c)` POD 原生 x86-64 JIT、算法原生引擎与不设核数上限的服务器扩展（v1.6.0–v1.6.1）**：
   - **无箱 POD 原生 JIT + RCU 零锁热路径**：`@repr(c)` POD 函数（含 `qi_std.decimal.Decimal` 16B 定点数与定长标量数组 `[Float; 8]` / `[Int; 16]` / `[Bool; N]`）直接编译为原生 x86-64 机器码（零装箱、零堆分配、精确指令/取消管控）；配合 `MultiTenantRuleRegistry` 纪元 RCU 预绑定路由与 `qi_runtime_capi` 零 `Arc` TLS 句柄缓存，16C/32T 主机一键脚本复现实测 `qi_runtime_invoke_pod` 达 **540 万 RPS（185 ns）单核 / 8,629 万 RPS（15.99×）32 线程**，`qi_runtime_registry_invoke_pod` 达 **367 万 RPS 单核 / 6,217 万 RPS（16.95×）32 线程**，`qi replay` 10,010 条 6 大域 AI 护栏（含完整进程冷启与 JSONL 解析）仅 **72.9 ms（137,400 RPS）**。
   - **算法原生核心原语**：内置 `#![forbid(unsafe_code)]` **Byte-Class 压缩 DFA Aho-Corasick**（常驻引擎零拷贝扫描 3,200 模式 × 2 KB 源码仅 **3.5 µs / 篇**、32 线程 **646 万篇/秒**；经沙箱 `qi_std.pattern.ac_first` 每次重传 80 KB 规则串端到端 **75.8 µs / 篇**）、**`BytesView`** O(1) 零拷贝切片视图、`AdaptiveGuardChain`（A+B1 Smith's Rule 自重排+AC 自动融合）、**编译期冲突/死规则检测决策树编译器**（`DecisionTableCompiler` + 32B 三态 `SecurityDecisionPod`：`Allow` / `Deny` / `EscalateGrayZone`）与**工况自适应 `NodeVault` 有界节点轮换引擎**（`cap <= 256` 统一单池 `S=1` / `cap > 256` 多区 + O(1) L1 TLS 快照 + TinyLFU 频控淘汰，严守硬上限零超标）。
   - **官方外库生态（`libraries/qi_ext/`，0 字节内嵌核心/WASM）**：首批交付 `qi_ext/code_lint`（14 门编程语言语料质检门）、`qi_ext/curriculum`（24/7 训练配比与失衡回滚 POD 大脑）与 `qi_ext/guardrails`（Qi 快筛 → Jin 灰区语义二级协同包），以及 C ABI 直载 Ed25519 签名卡带、`.qiaot` 离线机器码与离线 SHA-256 二进制录播。
6. **双层零 JSON 二进制直通通道（定长 `QI_JIN_POD_ABI_V1` + 变长 `QI_BIN_ABI_V1`）与受控能力网关**：
   - **定长数值 / Qi⇄Jin 高频控制面**：声明式 **`@repr(c)` / `@repr(c, size = N)`** 固定布局 POD 结构体 + **`qi bindgen`**（一键生成 C99/Rust/Jin 绑定）+ **`qi_runtime_invoke_pod`**（单核提升至 **194k RPS**、多租户 32 线程 **1.91M RPS**、Node.js N-API 原地 `Buffer` **151k RPS / P50 6.50 µs**），纯核心零 `unsafe`。
   - **变长字符串 / 列表 / 字典 / 结构体 / 枚举（AI 护栏与多语言 SDK）**：自研零依赖 `#![forbid(unsafe_code)]` 二进制值线协议 **`QI_BIN_ABI_V1`**（`qi_runtime_invoke_bin` / `qi_runtime_registry_invoke_bin`），已全量覆盖 **Python / Node.js N-API / C# .NET 9 / Java JNI / Go cgo / Rust**，彻底跳过 JSON 文本转义与 `serde_json::Value` 中间树分配，实测真实 AI Agent 安全策略包与提示词注入护栏端到端提速 **1.5×–1.97×**（P99 尾延迟压缩至 1/3），同时完整保留外部 JSON/HTTP/MCP 兼容口。
   - **受控能力网关**：[`qi_host_sdk`](crates/qi_host_sdk) 提供统一共享 `CancellationToken`/截止时间/字节预算且支持 **SHA-256 录播 100% 离线确定性回放** 的 `CapabilityGateway`、`JinBridge` 与零 JSON/零 Hex `JinBinaryBridge`。
7. **全新电脑零环境开箱即用**：官方发布包中的 Windows `qi.exe` 采用静态 CRT（无需 VC++ 运行库），Linux `qi` 采用 `musl` 全静态链接（不依赖宿主机 glibc 版本），且整套 `qi_std` 标准库（含 `qi_std.set` / `qi_std.bytes`）已内嵌在可执行文件中——**无需安装 Rust、Python 或 Node**。

---

## 二、全新电脑 30 秒零环境上手（Windows / Linux / macOS）

### 一键自动安装（带 `SHA256SUMS.txt` 强制校验）

**Windows（PowerShell）：**
```powershell
irm https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.ps1 | iex
```

**Linux x64 / macOS arm64（POSIX `sh`）：**
```bash
curl -fsSL https://raw.githubusercontent.com/sulinaillqw-cpu/qi-language/master/install.sh | sh
```

也可前往 **[GitHub Releases（Latest）](https://github.com/sulinaillqw-cpu/qi-language/releases/latest)** 手动下载对应系统压缩包并解压：

- **Windows x64**：`qi-enterprise-<version>-windows-x64.zip`（静态 CRT，无需 Rust 与 VC++ 运行库）
- **Linux x64**：`qi-enterprise-<version>-linux-x64.tar.gz`（`musl` 全静态主程序，任意主流发行版解压即跑）
- **macOS arm64**：`qi-enterprise-<version>-macos-arm64.tar.gz`（仅依赖系统自带基础库）

安装或解压后直接运行（无需任何额外依赖或 `qi.toml` 工程配置）：

```bash
# 1. 5 秒命令行即时求值 & 交互式终端 REPL
./bin/qi eval "[10, 20, 30][1] + 22"                  # -> 42
./bin/qi eval 'f"7 % 3 = {7 % 3}"'                    # -> 7 % 3 = 1
./bin/qi repl                                         # 交互式持久会话（自动挂载 qi_std）

# 2. 直接运行单文件 .qi 规则，或输出函数级指令热点剖析
./bin/qi run policies/packs/sql_readonly.qi
./bin/qi run policies/packs/sql_readonly.qi --profile

# 3. 启动零依赖本地交互式 Web Playground（Shadow 双跑 Diff + 热点条形图，http://127.0.0.1:8788）
./bin/qi playground

# 4. 离线回放与确定性指令预算基准测试（26 条官方 AI Agent 护栏用例）
./bin/qi replay \
  --source policies/ai_agent_security_pack.qi \
  --dataset policies/golden_ai_agent_security_pack.jsonl
./bin/qi bench \
  --source policies/ai_agent_security_pack.qi \
  --dataset policies/golden_ai_agent_security_pack.jsonl --iterations 20
```

> Windows PowerShell 下把 `./bin/qi` 替换为 `.\bin\qi.exe` 即可。想用 **Python 免编译 `.whl`** 或 **Node.js / Claude Desktop / Cursor MCP 安全护栏代理 `.tgz`**，详见 [3 分钟零 Rust 上手指南](docs/QUICKSTART.md)。

---

## 三、发布包内含能力全景

| 能力模块 | 包内对应位置 | 具体作用与适用场景 |
| --- | --- | --- |
| **零依赖单文件 `qi` 工具链** | `bin/qi` / `bin/qi.exe` | 单文件 `check`/`run`/`fmt`（词法等价校验+空格规范化格式化器）、`qi eval`、`qi repl`、`qi run --profile` 热点剖析、`qi run --trace [--json]` 决策调用树与 OTLP Span 导出、`qi test --filter/--metrics/--coverage/--json`、`qi fuzz` 确定性边界/对抗模糊测试、`qi audit` 一站式“静态检查+黄金回放+对抗 Fuzz”审计、`qi build --native` / `qi run-native` 原生 `.qiaot` AOT 导出与零编译延迟执行、**`qi bindgen`** 单源零胶水 C99/Rust/Jin POD ABI 绑定生成、`qi spec --ai`、`qi fix` 自动修复、`qi mcp` 原生零 `unsafe` 编程智能体 MCP Server（7 工具含 `qi_audit`）、`qi bench`、`qi playground`、`qi replay`、`qi cartridge`、`qi hub serve`、`qi lsp`/`qi dap` |
| **内置标准库 `qi_std`** | 已内嵌于 `qi` 与 `libraries/qi_std/` | `decimal`、`pattern`（Thompson NFA 线性防 ReDoS 正则）、`json`（拒收重复键 RFC 8259）、`codec`、`hash`（NIST SHA-256 / HMAC-SHA256 / `constant_time_eq`）、`jwt`（HS256）、`net`（SSRF/CIDR/IPv6）、`datetime`、`text`、`list`（高阶闭包组合子）、**`set`（确定性保序 `Set<T>`，基于 O(1) 惰性索引 `Map<T, Bool>`）**；内置 `Map<K, V>` 新增 `map_keys`/`map_values`/`map_merge`/`map_filter`/`map_map_values` |
| **开箱即用 AI 安全策略包** | `policies/` | 6 大安全域总策略包（SQL / SSRF / DLP / Shell / Finance / CMDB，26 条黄金用例）+ **6 个可独立组合的模块化策略包**（`sql_readonly`、`ssrf_egress`、`dlp_secret`、`finance_spend`、新增 **`prompt_injection.qi`** 提示词注入/越狱/系统提示词防窃取、新增 **`pii_redaction.qi`** SSN/Luhn 信用卡/邮箱/密钥确定性脱敏） |
| **多语言原生 SDK** | `sdk/`、`native/`、独立 `.whl` / `.tgz` | Python (`ctypes` + `QiToolGuard` + 免 Rust 预编译 `.whl`)、Node.js/TS (`N-API` + `qi-mcp-guardrail` 预编译 `.tgz`)、Go (`cgo` 高并发网关)、C#/.NET 9 (`P/Invoke`)、Java (`JNI`) |
| **MCP 代理与 AI 框架集成** | `examples/mcp_guardrail_proxy/`、`examples/integrations/` | 零依赖 Stdio MCP 安全护栏代理、Streamable HTTP/SSE MCP 网关、Cursor / Claude Desktop 配置模板、OpenAI / Anthropic / LangGraph 适配器 |
| **VS Code 编辑器扩展** | `editors/vscode-qi/` | 语法高亮（含 `r"..."`/`f"..."`/`%`）、独立单文件与工程级 LSP、内置 `qi_std` 补全、格式化、跨文件重命名与 DAP 断点调试 |

---

## 四、技术架构与语言特性

```text
src/*.qi ──► qi_frontend（词法 / 语法 / 语义 / 模块 / 泛型单态化 / 拼写纠错 / 导航）
                │
                ▼
          lyi_hir::TypedProgram（共享 Typed IR）
                │
                ▼
          lyi_bytecode::VerifiedProgram（v10–v17 受检字节码 + Section 5 .rodata_tbl）
                │
       ┌────────┴──────────────────────────────────┐
       ▼                                           ▼
 qi_jit（x86-64 & ARM64 原生 JIT + 跳板）    lyi_vm（零 unsafe 8B 紧凑 VM）
 64B 对齐 · W^X/MAP_JIT · 16MiB LRU         VM-1 批次计费 · VM-2 紧凑流 · v16 原语
       └────────┬────────────────────────────┘
                │
        ┌───────┼──────────────────┬──────────────────┬──────────────────┐
        ▼       ▼                  ▼                  ▼                  ▼
     qi_cli  qi_host_sdk    qi_runtime_capi / jni  qi_app_runner  qi_inspection_core
    (LSP/DAP (多租户治理      / napi (Python/Node  (Windows/Unix  (SQLite v1/v2迁移)
     replay   Schema JSON     /Go/C#/Java 原生绑定) 安全本地I/O)         │
     Hub/PG   计量与热切)                                           ┌────┼────┐
     Release)                                                      Win  And Apple
```

- **现代强类型语法**（[语言参考](docs/language-reference/REFERENCE.md)）：`Int`（受检 `i64`，支持 `%`/`%=`、受检 64 位位运算 `&`/`|`/`^`/`<<`/`>>`/`~` 及复合位赋值、`0xFF`/`0b1010`/`0o755`/`1_000_000`）、`Float`（有限 `f64`）、`Bool`、`String`（UTF-8、`r"..."`、`f"hello {name}"`）、`Unit`（支持无值早退 `return`）、内置泛型 `Option<T>` / `Result<T, E>`（自动推导返回类型，支持 `return Result::Ok(v)` / `Result::Err(e)` / `Option::None`）与后缀 `?` 错误传播（跨 `Result<T, E>`、`Option<T>`、`ResultInt`/`OptionInt` 及全部 `qi_std` 结果枚举无缝链式传播）、名义 `struct`/`enum` 与展开更新 `User(role: "admin", ..u)`、值表达式 `if` / `if let` 与穷尽 `match`（标量字面量 / `|` 多模式 / `if` 守卫）、不可变持久化 `List<T>` 与 `Map<K, V>`、`module`/`import` 与 `pub`/`priv` 封装、泛型单态化、闭包与词法等价规范化格式化器。
- **多租户受控治理**（[宿主 SDK](docs/host-sdk/README.md)）：`qi_host_sdk` 对输入构造、VM 执行与输出解码分阶段记账；`MultiTenantRuleRegistry` 支持 Ed25519 根信任 `keys.json` 密钥轮换与防回滚、`Arc` 原子热切、隔离预算 Shadow 双跑与一键 Promote、SIEM JSONL/Webhook 审计与 Prometheus 指标导出。
- **跨端共享业务与安全存储**（`qi_inspection_core`）：同一份 Qi 业务源码（[apps/inspection-records/src/main.qi](apps/inspection-records/src/main.qi)）经 Rust `qi_inspection_core`（SQLite `journal_mode=DELETE`、`synchronous=FULL`、孤儿 WAL 拒开、SHA-256 冷备与 `BEGIN IMMEDIATE` 原子 v1→v2 迁移及故障回滚）接入 Windows 桌面、Android（JNI/Kotlin）与 Apple（C ABI + Swift Package）。

---

## 五、性能优化实测（同口径 445 巡检先导基准）

在保持既有受检资源契约、99 项共同业务用例与全量回归测试 100% 通过的前提下，共享 VM 完成四项核心优化：**标量内联免堆分配**、**32 路结构共享持久化分块 `List`**、**扁平可复用调用帧槽位栈**、以及 **deadline 时钟检查节流（取消标志仍逐指令检查）**。

在 Windows x64 上使用与需求 445 相同的长驻基准控制器（3 进程 × 5 批 × 10 次调用）实测对比：

| 场景（批平均 p50，单位 µs） | 优化前（445 基线） | 优化后（446） | 加速比 |
| --- | ---: | ---: | ---: |
| `add-10` | 487.60 | **103.39** | **4.72×** |
| `edit-10` | 523.52 | **112.70** | **4.65×** |
| `filter-10` | 161.13 | **36.65** | **4.40×** |
| `import_replace-10` | 1,416.24 | **334.77** | **4.23×** |
| `add-100` | 4,348.51 | **1,038.22** | **4.19×** |
| `edit-100` | 4,797.09 | **1,130.33** | **4.24×** |
| `filter-100` | 1,570.13 | **368.25** | **4.26×** |
| `import_replace-100` | 16,570.68 | **4,052.51** | **4.09×** |
| 长驻整轮 CPU（`ready→done`） | 1,781–1,813 ms | **422–438 ms** | **~4.15×** |
| 长驻生命周期峰值内存 | 8.77 MiB | **8.98 MiB** | 持平 |

> 客观边界：字符串/JSON/正则/SSRF 类规则在 `v1.1.0` 中经由共享字节码 `v16` 原生零 `unsafe` 原语 + `lyi_vm` 8 字节紧凑解释器微秒级执行；纯数值循环、递归与混合调用函数在 **x86-64（Windows/Linux/macOS）与 ARM64（macOS Apple Silicon / Linux / Android）** 上走 `qi_jit` 原生机器码，WASM 浏览器端自动回退到 `lyi_vm`。完整早期对照见 [QI_COMPARISON_PILOT_20261117.md](docs/QI_COMPARISON_PILOT_20261117.md)。

### v1.9.0 冷启动 / `.qi-cache` / `qi daemon` 实测 & 一键可复现双口径性能基线（Windows x64 Release，AMD Ryzen 9 9955HX 16C/32T）

> **一键复现命令（仓库内自带完整基准脚本，无需外部依赖）**：
> ```powershell
> pwsh -NoProfile -File scripts/bench/cold-start.ps1             # 全量冷启动 / DCE / .qi-cache / qi daemon
> pwsh -NoProfile -File scripts/bench/run-all.ps1                # 进程内常驻热路径 + CLI 10k 回放 + 纯 Jin VM
> pwsh -NoProfile -File scripts/verify-jin-tier2-interop.ps1     # Qi <-> Jin 5 大 Tier-2 实机联调（需同级 lyi.exe）
> ```
> 详见 [`scripts/bench/README.md`](scripts/bench/README.md)。下表严格区分 **Part 0（真实 OS 进程冷启动同频同秒 A/B 实测）**、**Part A（进程内常驻，零冷启）**、**Part B（Qi ↔ Jin 5 大 Tier-2 实机零 JSON 联调）** 与 **Part C（CLI 10k 端到端墙钟）**。所有数字均为静态 CRT 本机实测（`live_handles = 0`）。

#### Part 0：真实 OS 进程冷启动 / DCE / `.qi-cache` / `qi daemon`（`v1.8.0` vs `v1.9.0` 同频同秒 A/B 实测）

| 真实冷启动命令（同机同频 A/B 中位数） | `v1.8.0` 实测 | `v1.9.0` 纯冷启 (`--no-cache`) | `v1.9.0` 默认 (`.qi-cache`) | `qi daemon` 旧 TCP+JSON → **新 `JQN1`+波粒热槽** |
| --- | ---: | ---: | ---: | ---: |
| **`qi.exe` / `qi_wasm.wasm` 体积** | `11.53 MiB` / `2.50 MiB` | **`10.43 MiB` (`-9.5%` ↑)** / **`2.38 MiB` (`-4.6%` ↑)** | — | — |
| **`.lybc` 产物瘦身（Tree-Shaking DCE）** | `dec` `63.7 KB` / `ai_sec` `307.0 KB` | **`dec` `18.9 KB` (`-70.3%` ↑↑↑)** / **`ai_sec` `119.9 KB` (`-60.9%` ↑↑↑)** | — | — |
| **`qi --version`**（OS 拉起 + PE 加载底噪） | `10.9 ms` | **`9.9 ms` (`1.11×` ↑)** | — | — |
| **`qi run dec.qi`**（引入 `qi_std.decimal`） | `18.4 ms` | **`16.7 ms` (`1.11×` ↑)** | **`12.2 ms` (`1.51×` ↑↑)** | `1.70 ms` → **`0.131–0.164 ms` (`10.4×–13.0×` ↑↑↑)** |
| **`qi run math_only.qi`**（引入 `qi_std.math`） | `23.1 ms` | **`19.8 ms` (`1.17×` ↑)** | **`13.4 ms` (`1.73×` ↑↑)** | **`0.142–0.178 ms` (`130×–163×` vs 冷启 ↑↑↑)** |
| **`qi run guardrail`** 完整 `qi.toml` 工程 | `35.2 ms` | **`24.8 ms` (`1.42×` ↑↑)** | **`13.8 ms` (`2.55×` ↑↑↑)** | — |
| **`qi run policies/ai_agent_security_pack.qi`** | `52.7 ms` | **`33.5 ms` (`1.57×` ↑↑)** | **`11.5 ms` (`4.57×` ↑↑↑)** | `1.09 ms` → **`0.079–0.114 ms` (`9.6×–13.8×` ↑↑↑)** |
| **`qi check --json dec.qi`** | `15.9 ms` | **`15.5 ms` (`1.02×` ↑)** | — | `3.18 ms` → **`0.101–0.143 ms` (`22.2×–31.5×` ↑↑↑)** |
| **`qi audit ai_agent_security_pack.qi`** | `90.3 ms` | **`52.8 ms` (`1.71×` ↑↑↑)** | — | — |
| **`qi replay`** 26 黄金用例（`--source`） | `54.5 ms` | **`37.0 ms` (`1.47×` ↑↑)** | **`18.5 ms` (`2.95×` ↑↑↑)** | — |
| **`qi test libraries/qi_std`**（全量 29 文件） | `1,428.0 ms` | **`979.9 ms` (`1.46×` ↑↑)** | **`79.4 ms` (`17.99×` ↑↑↑)** | `43.8 ms` → **`20.4–20.8 ms` (`2.1×` ↑↑↑)** |

> 补充：同机中性对照组 `python -c "print(1+2)"` 实测 `48.4 ms`、`node -e "console.log(1+2)"` 实测 `68.1 ms`；`v1.9.0` 默认 `.qi-cache` 运行完整 6 大域 AI 护栏（`11.5 ms`）已逼近 Windows `10 ms` 进程创建物理下界，而 `qi replay` 10,010 条 6 大域 AI 护栏在 `v1.9.0` 下受益于 DCE 进一步压缩至 **`69.6 ms`（`143,902 RPS`，较 `v1.8.0` `78.6 ms` 再提速 `+12.9%` ↑↑）**。

#### Part A：进程内常驻（零进程冷启 / 零重复编译，满载睿频基线；`v1.9.0` 全套复验零退化）

| 压测项（`bench_repro` / `bench_capi_pod` / SDK Batch） | 1 线程（延迟 / 吞吐） | **32 线程满核吞吐** | 扩展倍率与较 v1.7.0 变化 |
| --- | ---: | ---: | --- |
| **`CompiledDecisionTree`**（64 条 × 4 维规则，L1 决策树） | **14.4 ns** · 69.65M RPS | **1,023.52M RPS** | **14.70×**（纯零 `unsafe` 数组树，正式冲破 **10 亿 RPS ↑↑**） |
| **一等 `policy table`**（64 规则 × 2 维，BSP → 无箱 JIT，纯 `.qi`） | **44–49 ns** · 22.66M RPS | **347.75M RPS** | **16.97×**（1T 快 **1.80×** / 32T 暴涨 **+116% ↑↑↑**） |
| **无箱 Frame/POD JIT `80B+32B→80B`**（Rust SDK 直调） | **57 ns** · 17.68M RPS | **248.37M RPS** | **14.17×**（1T 快 **1.63×** / 32T **+42.2% ↑↑↑**） |
| **`qi_std.math.route_math_op`**（`64B→32B` 11 大数学族路由 JIT） | **51–62 ns** · 19.51M RPS | **282.72M RPS** | **17.65×**（v1.8.0 新增：防误用硬闸门零哈希直派 ↑↑↑） |
| **`qi_runtime_invoke_pod`**（C ABI DLL `80B+32B→80B`） | **147 ns** · 6.79M RPS | **109.67M RPS** | **16.15×**（1T **+28.6%** / 32T 首次破亿 **+49.0% ↑↑↑**，`live_handles = 0`） |
| **`qi_runtime_registry_invoke_pod`**（C ABI 多租户 RCU） | **270 ns** · 3.71M RPS | **68.68M RPS** | **18.52×**（1T **+8.5%** / 32T **+19.1% ↑↑**，`live_handles = 0`） |
| **`qi_ext/curriculum` `216B→160B`**（`[Int; 16]` + `Decimal` + `&&`） | **240 ns** · 4.12M RPS | **42.73M RPS** | **10.36×**（1T **+16.7%** / 32T **+12.7% ↑↑**，较 v1.6.2 **66×**） |
| **Python `invoke_frame_batch`**（`ctypes`, N=10,000, `@layout(c)`） | **130 ns** · **7.72M RPS** | — | 较单条 `2.275 µs` 提速 **17.55× ↑↑**（`live_handles = 0`） |
| **Node.js `invokeFrameBatch`**（`N-API`, N=10,000, `@layout(c)`） | **129 ns** · **7.74M RPS** | — | 较单条 `0.447 µs` 提速 **3.46× ↑**（`live_handles = 0`） |
| **`NodeVault` Regime A**（cap 64，95/5 热池） | **45 ns** · 22.19M RPS | **250.37M RPS** | **11.28×**（隔离 64B 伪共享+分片旁路，32T 暴涨 **+205% ↑↑↑**） |
| **`SemanticVaultRouter` 热层命中**（`1,024×64D` L1 精确热池） | **358 ns** · **2.79M RPS** | **37.38M RPS** | **13.38×**（v1.8.0 新增：纳秒级热层，`peak=33/64` ↑↑↑） |
| **`SemanticVaultRouter` 冷层全扫**（`1,024×64D` 2-bit SWAR + FP32） | **3.02 µs** · 331.5k RPS | **4.72M RPS** | **14.24×**（v1.8.0 新增：全新冷查询精确重排 + Markov-2 ↑↑） |
| **`AdaptiveGuardChain`**（300 条规则 + SWAR/L1 AC 融合） | **170 ns** · 5.89M RPS | **91.61M RPS** | **15.54×**（1T 快 **1.78×** / 32T 暴涨 **2.36× ↑↑↑**） |
| **RFC-QI-01 `.lybc v17` W^X JIT `BytesView` + 50 规则 Auto-AC**（128B × 1M） | **117.6–118.4 ns** · **8.45–8.50M RPS** | **131.26M RPS** | **15.54×**（`v2.0-M2b` 真 v17 `AcDfaFast16` ↑↑↑：0 B 漂移、混合 16B POD+View 网关 **`175.2 ns` / `5.71M RPS`**） |
| **常驻 Byte-Class AC DFA**（`lyi_stdlib`，3,200 × 2 KB，零拷贝） | **240 ns** · 4,212.2k RPS | **70.14M RPS** | **16.65×**（SWAR `tzcnt` + 2B L1 过滤，1T 快 **2.46×** / 32T **2.83× ↑↑↑**） |
| **编译器 Auto-AC 融合**（纯 `.qi` 8 条 `.contains \|\|` × 2 KB） | **1.97 µs** · 507.9k RPS | **6.57M RPS** | **12.94×**（32T **+5.0% ↑**） |
| **`qi_std.pattern.ac_first`**（沙箱端到端，3,200 × 2 KB） | **76.63 µs** · 13.0k RPS | **0.34M RPS** | **25.91×**（32T **+9.7% ↑**，含每次 80 KB 规则串跨沙箱拷贝） |
| **标量 JIT `lcg_10k`**（170,010 条精确受检指令） | **11.19 µs** · **15.19 BIPS** | **201.64 BIPS** | **13.28×**（单核冲破 12 µs 提速 **+12.3% ↑↑**） |
| **纯解释器 `lyi_vm` `lcg_10k`**（0% JIT，零 `unsafe`） | **290.9 µs** · **584.5 MIPS** | **7,873.0 MIPS** | **13.47×**（超指令精确记账，1T **+42.9%** / 32T **+32.5% ↑↑↑**） |
| **纯解释器 `lyi_vm` `W3`**（0% JIT，1,000× 10 字段 Struct+Enum） | **633.1 µs** · 1,580 RPS | **21,440 RPS** | **14.28×**（1T **+6.0%** / 32T **+18.8% ↑↑**） |
| **纯解释器 `lyi_vm` `interface`**（0% JIT，300 次虚表派发） | **118.7 µs** · 8,427 RPS | **113,781 RPS** | **14.10×**（1T **+12.6%** / 32T 破十万 **+27.9% ↑↑**） |

#### Part B：Qi v1.9.0 ↔ Jin v30.1 5 大 Tier-2 数学库实机零 JSON 纳秒联调（`lyi-cabi/1.0` + `JTP-1` + 离线 SHA-256 回放）

| 实机联调算子（`jin_tier2_math.dll` 220 KB，`lyi.exe library` 原生编译） | 实机精度 / 校验结果 | 预绑定热态延迟（单次 / 单步） | 离线回放与零泄漏 |
| --- | --- | ---: | --- |
| **`pga3d.lyi`**（`jin_pod_v1_pga3d_step`，`280B→96B`） | Qi `Motor3D` ↔ Jin 误差 **`0.00e0`（0-ULP 逐比特一致）**，Study `0.00e0` | **`360–399 ns`**（`2.50–2.78M RPS`） | SHA-256 逐字节复现 |
| **`spectral_ops.lyi`**（`jin_pod_v1_spectral_conv`，`N=256` 八分之一波 FFT） | 对比精确 $O(N^2)$ 卷积误差 **`3.55e-15`**（达 64 位浮点极限） | **`99.20 µs`（`387.5 ns/点` ↑）** | SHA-256 逐字节复现 |
| **`tensor_net.lyi`**（`jin_pod_v1_tensor_tt_mpo4`，4 模 `d=2, r=2`） | 对比稠密矩阵收缩误差 **`2.22e-16`**（1-ULP 硬件极限） | **`3,052 ns`（`3.05 µs` / `328k RPS` ↑）** | SHA-256 逐字节复现 |
| **`symplectic_lie.lyi`**（10,000 步 **4 阶 Yoshida $O(\Delta t^4)$** + `SO(3)`） | 能量漂移 **`9.60e-12`**，`\|\|R^T R - I\|\| = 1.11e-16` | **`185.6 ns/步` ↑**（10k 步共 `1.86 ms`） | SHA-256 逐字节复现 |
| **`ball_linalg.lyi`**（6×6 Hilbert 认证 LU + 奇异 4×4 拒收） | 真解全落入 `[mid±rad]`（`max_rad=1.67e-5`）；奇异返回 **`-2`** | **`4.19 µs`（`238.7k RPS` ↑）** | 卸载 DLL 后 **6/6 零漂移复现**，`live_handles = 0` |

#### Part C：CLI 端到端全墙钟（含操作系统进程启动、磁盘读取与 JSONL 解析）

| CLI 端到端命令（`scripts/bench/run-all.ps1` Part B） | 实测结果 | 口径说明与较 v1.8.0 变化 |
| --- | --- | --- |
| **`qi bench`**（`lcg_10k`，500 次迭代 + 20 预热） | **P50 `13 µs`**（睿频）/ **`20 µs`**（平衡同频 `v1.8.0` `19 µs`） | `170,010` 条精确指令/轮（同频持平 →） |
| **`qi replay`** 10,010 条 6 大域 AI 安全总策略包（`--artifact --jobs auto`） | **`69.6 ms`（`143,902 RPS`）** | `10,010/10,010` 全部匹配，0 误差（DCE 瘦身后再提速 **`+12.9%` ↑↑**） |
| **`qi replay`** 10,000 条轻量字符串护栏（`--artifact --jobs auto`） | **`18.3–21.6 ms`（`463k–546k RPS`）** | `10,000/10,000` 全部匹配，0 误差 |
| **纯 Jin 零 Rust VM**（`native_bootstrap/out/qi-native.exe bench-lybc`） | **`206.4 MIPS`**（睿频，仅 `kernel32+shell32`） | `arena_drift_bytes=0`，`live_handles=0`，`v1.9.0` 零 Rust 6/6 自举全绿 |

> 补充专项数据：`qi_wasm.wasm`（`wasm32-unknown-unknown --release`）在 `v1.9.0` ThinLTO 瘦身后为 **`2.38 MiB`（`2,495,892 B`，较 `v1.8.0` `2.50 MiB` 再降 4.6% ↑）**，已同步内嵌 `qi_std.jin_abi` 与 `qi_std.math`；v1.6.0 历史专项：`24B Decimal` POD JIT 66 ns (1T) / 147M RPS (32T)、`200B→72B` `[Float;8]+[Int;16]` Top-K POD JIT 248 ns (1T) / 44.9M RPS (32T)。

### v1.5.0 不设核数上限多核并发扩展、语言表达力升级与纯 VM 对象热路径实测（Windows x64 Release，AMD Ryzen 9 9955HX 16C/32T）

`v1.5.0` 一次性落地五大核心进化：**① 不设核数上限的多核无锁服务器扩展**（64 分片 `RwLock` 句柄表 + `qi_jit` 4-slot 线程局部热缓存 + 64 槽缓存行对齐租户计数器 + `qi replay`/`fuzz`/`test` `--jobs auto|N` 自适应并行）；**② 原生 `impl` 方法与零 `unsafe` 运行时多态 `interface`**（含自动协变装箱与 `QI4701`–`QI4705` 校验）；**③ 8× 密度紧凑字节缓冲区 `qi_std.bytes`**；**④ 纯 VM `lyi_vm` 零克隆 `Struct`/`Enum`/`List` 对象热路径 + `lyi_bytecode` $O(N)$ 确定性几何扩容降级器**；**⑤ 57→4 测试套件整合 + `line-tables-only` 编译链接大提速**。

实测 1→4→8→16→32 并发线程原生服务器吞吐（全链路开启指令限额、溢出检查与零泄漏校验，384 万次并发调用结束后 `live_handles = 0`）：

| 压测路径（Windows x64 Release，AMD Ryzen 9 9955HX 16C/32T） | 1 线程 | 4 线程 | 8 线程 | 16 线程 | **32 线程（满逻辑核）** | 相对单核加速 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **`qi_runtime_invoke_bin`**（`QI_BIN_ABI_V1` 变长 AI 护栏） | 352,379 RPS | 1,220,660 RPS | 1,951,141 RPS | 2,719,502 RPS | **3,476,948 RPS** | **9.87×** |
| **`qi_runtime_registry_invoke_pod`**（多租户 64 槽对齐计数 POD） | 186,763 RPS *(较 v1.3 +18%)* | 609,933 RPS | 1,016,015 RPS | 1,571,727 RPS | **1,905,874 RPS** | **10.20×** |
| **`qi_runtime_invoke_pod`**（80B+32B→80B 零 JSON POD） | 194,203 RPS *(较 v1.3 +15%)* | 568,613 RPS | 978,603 RPS | 930,080 RPS | **1,039,199 RPS** | **5.35×** |
| **`qi_jit` ResidentCodeCache**（`lcg_10k` 4-slot 无锁 TLS） | 53,553 RPS | 174,055 RPS | 335,844 RPS | 621,567 RPS | **929,622 RPS** | **17.36×** |
| **`qi replay --jobs`**（10,000 条 6 大域 AI 护栏含启动+解析） | 11,762 RPS (0.850s) | 27,323 RPS (0.366s) | 34,081 RPS (0.293s) | 37,129 RPS (0.269s) | **37,717 RPS (0.265s)** | **3.21×**（100% 保序） |

- **纯 VM 对象热路径（0% JIT，`W3_struct_enum_list` 1,000 次 10 字段 Struct 构造 + 字段读 + List 访问）**：单次调用 **`745.60 µs`**（纯零 `unsafe` 解释器达成 **134 万次/秒** 受检复合对象迭代）。
- **构建提速**：57 个独立集成测试二进制合并为 4 个统一测试套件 + `default-members` 排除重型桌面/移动端依赖 + `line-tables-only` 调试表，增量单测重编仅 **3.9–8.5 秒**；同时修复了 `lyi_bytecode` 降级器原先 $O(N^2)$ 线性 `reserve_exact(1)` 扩容缺陷，大幅降低多模块大工程编译耗时与内存占用。

### v1.4.0 端到端零 JSON 二进制直通实测（`QI_BIN_ABI_V1` + 全 SDK POD，Windows x64 Release，AMD Ryzen 9 9955HX）

`v1.4.0` 新增奇语言原生零依赖、零 `unsafe` 变长二进制值线协议 **`QI_BIN_ABI_V1`**（完整支持 `String`/`List<T>`/`Map<K,V>`/`Struct`/`Enum`/`Option`/`Result`/标量，直接 `&[u8] ⇄ CheckedValue`，零 JSON 转义、零 `serde_json::Value` 树分配），并同步在 **Python、Node.js（N-API 原地 `Buffer`）、C#（.NET 9）、Java（JNI）、Go（cgo）** 五大 SDK 全量上线 **`invoke_bin` + `invoke_pod`** 双二进制快车道。实测真实 AI 护栏规则（每项 10,000 次，含完整沙箱与正则/SQL 计算）：

| 宿主语言与真实规则（均含完整沙箱计量） | JSON (`invoke`) | **零 JSON 二进制 (`invoke_bin` / `invoke_pod`)** | 端到端提速 / P50 对比 |
| --- | ---: | ---: | --- |
| **Python** · 6 大域 AI 安全总策略包（9 字段结构体含 SQL） | 16,225 RPS · P50 55.6 µs (P99 261.9) | **30,105 RPS** · **P50 34.2 µs** (P99 **74.7 µs**) | **1.86× RPS**（命名 1.51×，P99 降 **3.5×**） |
| **Python** · 多租户注册表 `prompt_injection.qi`（多行 JSON Prompt） | 10,930 RPS · P50 68.6 µs (P99 712.1) | **21,504 RPS** · **P50 38.2 µs** (P99 **270.0 µs**) | **1.97× RPS**（P99 降 **2.6×**） |
| **Node.js N-API** · 6 大域 AI 安全总策略包（9 字段结构体） | 17,911 RPS · P50 50.8 µs (P99 224.2) | **30,714 RPS** · **P50 30.6–32.2 µs** (P99 **80.8 µs**) | **1.71× RPS**（P99 降 **2.8×**） |
| **Node.js N-API** · `prompt_injection.qi`（多行 JSON Prompt） | 19,390 RPS · P50 48.3 µs (P99 157.1) | **30,879 RPS** · **P50 31.9 µs** (P99 **78.3 µs**) | **1.59× RPS**（P99 降 **2.0×**） |
| **Node.js N-API** · 80B `ParticleAnchor` + 32B 遥测（原地 Buffer POD） | 32,808 RPS · P50 29.7 µs | **151,168 RPS** · **P50 6.50 µs** (P95 **7.60 µs**) | **4.61× RPS**（`live_handles = 0`） |

### v1.3.0 零 JSON 二进制 POD 协同实测 & 全量不退化复验（Windows x64 Release，AMD Ryzen 9 9955HX）

`v1.3.0` 新增声明式 **`@repr(c)` / `@repr(c, size = N)`** 固定布局 POD 结构体、零 JSON/零 Hex **`JinBinaryBridge`**、C ABI **`qi_runtime_invoke_pod` / `qi_runtime_registry_invoke_pod`** 与单源零胶水 **`qi bindgen`**（C99 / Rust / Jin），保持纯核心 `#![forbid(unsafe_code)]` 与零副作用确定性（宿主时钟、GPU 温度、磁盘空间等通过显式 POD 遥测快照传入），实测高频控制面调用（`80B ParticleAnchor + 32B HostTelemetry -> 80B ParticleAnchor`，20,000 次稳定测量）：

| 调用路径（同函数 `step_policy`，含完整沙箱计量） | 吞吐 (RPS) | P50 延迟 | P95 延迟 | P99 延迟 | 相对加速 |
| --- | ---: | ---: | ---: | ---: | ---: |
| `qi_runtime_invoke`（端到端 JSON 序列化 + 解析） | 30,962.9 | 27.90 µs | 47.80 µs | 137.80 µs | 1.00× |
| `qi_runtime_invoke`（预编码 JSON 字节） | 52,976.7 | 17.90 µs | 24.80 µs | 28.30 µs | 1.71× |
| **`qi_runtime_invoke_pod`（零 JSON 二进制 POD）** | **169,059.0** | **5.70 µs** | **5.80 µs** | **7.30 µs** | **5.46×（vs 预编码 JSON 3.19×，P99 降 18.9×）** |
| `qi_runtime_registry_invoke`（多租户预编码 JSON） | 42,367.8 | 23.20 µs | 24.70 µs | 29.10 µs | 1.00× |
| **`qi_runtime_registry_invoke_pod`（多租户零 JSON POD）** | **158,162.8** | **6.10 µs** | **6.30 µs** | **7.80 µs** | **3.73×（`live_handles = 0`）** |

### v1.2.0 性能榜单、新增能力实测与不退化复验（Windows x64 Release，AMD Ryzen 9 9955HX）

`v1.2.0` 在扩展 O(1) `Map<K, V>`、`qi_std.set`、多帧回溯、`CapabilityGateway`/`JinBridge`、`.qiaot` Native AOT 与 AI 护栏包的同时，通过 `scripts/verify-no-regression.py` 与全量压测实测确认**既有核心性能与安全护城河零退化，多项吞吐进一步提升**：

- **10k 黄金回放（`REPLAY_10K`）**：**`25,396.7 RPS`**（`0.394 s`，P50 **`17 µs`**，10,000/10,000 零漂移，较 `v1.1.0` 进一步提升 +6.8%）。
- **40k 8 并发 C ABI 压测（`SOAK_20K`）**：**`21,836.6 RPS`**（P50 **`288.6 µs`**，80 次签名热切 + 120 次死循环熔断，**`live_handles = 0`**，较 `v1.1.0` 提升 +10.4%）。
- **Native AOT `.qiaot`（`fib(20)`）**：仅 `1,254 B` 机器码，**`28 µs`** 完成 SHA-256 验签与 W^X 加载（零 JIT 编译耗时），**`53 µs`** 执行完毕，精确执行指令上限与单字节篡改拒收。
- **2-Probe O(1) 惰性哈希 `Map<Int, Int>`**：`512` 写入 + `2,000` 次查找 P50 **`2,035 µs`**（`64` 写入 + `2,000` 查找 **`905 µs`**，复用 Map 查询均摊 < 0.5 µs，构造期零临时哈希表分配）。
- **新增 AI 护栏包实测**：`prompt_injection.qi` 7 用例 P50 **`13–14 µs`**（均值 `119` 指令）；`pii_redaction.qi` 6 用例（含 Luhn 信用卡 + SSN + Email + Secret 脱敏）P50 **`181–191 µs`**。
- **纯 `lyi_vm` 零退化复验**：`W1_lcg_100k` `8,452.7 µs`（min `8,190 µs`，`272–281 MIPS`，仍快于 CPython 3.12）；`W3_struct_enum_list` `1,302 µs`、`W4_string_scan` `1,557 µs`（`205.7 MIPS`）均优于 `v1.1.0`。

#### A. 纯 `lyi_vm` 解释器（**关闭 JIT**，VM-1 + VM-2 改造前后 vs CPython 3.12.10）

| 纯解释器场景（0% JIT） | 改造前 (`v1.0.2` VM) | **Qi v1.1.0 纯 `lyi_vm`** | 纯 VM 提速 | 吞吐 (MIPS) | CPython 3.12.10 |
| --- | ---: | ---: | ---: | ---: | ---: |
| **10 万次算术循环**（`lcg_100k`，230 万指令） | 43,237.8 µs | **8,203.2 µs**（min 7,871） | **5.27×** | **280.4** | 9,509.3 µs（**纯 VM 反超 1.16×**） |
| **15 万次递归调用**（`fib_24`，150 万指令） | 30,823.9 µs | **6,946.3 µs**（min 6,611） | **4.44×** | **216.0** | 3,740.6 µs |
| **2.5 万次 `String+Int` 调用链**（92.5 万指令） | 18,154.2 µs | **3,815.2 µs**（min 3,743） | **4.76×** | **242.5** | 2,338.8 µs |
| **32 万指令逐字符扫描**（`string_char_at`） | 5,997.9 µs | **1,610.4 µs**（min 1,575） | **3.72×** | **198.9** | 339.0 µs |
| **纯奇 `struct`/`enum`/`List` 业务规则** | 2,422.2 µs | **1,338.0 µs**（min 1,298） | **1.81×** | **70.1** | 183.7 µs（无校验可变对象） |
| **200× 防走私 JSON + 正则 + SSRF 策略** | 761.6 µs | **693.4 µs**（min 648） | **1.10×** | — | 700.4 µs（**纯 VM 反超**） |

#### B. 端到端完整运行时（含 Bytecode v16 + `qi_jit`）跨语言对照

| 测试场景 | Qi v1.0.2 | **Qi v1.1.0（当前）** | 相对 v1.0.2 提速 | Python 3.12 | Node.js v24 (V8) | 原生 Rust 1.95 `-O` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| **10 万次数值循环**（`lcg_100k`，C ABI + JIT） | 515.0 µs | **521.6 µs**（进程内 **168–183 µs**） | 相对 v1.0.1 **105×+** | 8,584.3 µs（慢 **16.5×**） | 1,517.2 µs（慢 **2.9×**） | 314.1 µs（无沙箱） |
| **15 万次递归调用**（`fib_24`，C ABI + JIT） | 321.1 µs | **344.0 µs**（进程内 **267–337 µs**） | 相对 v1.0.1 **103×+** | 4,043.8 µs（慢 **11.8×**） | 312.8 µs | 86.6 µs（无沙箱） |
| **冷启动隔离沙箱编译+执行**（单次） | 41.6 µs | **45.4 µs**（热调用 **15.1 µs**） | 稳态微秒级 | 23,217.8 µs（子进程） | 544.0 µs（`vm.Context`） | — |
| **完整 JWT HS256 签发**（`jwt.sign_hs256`，纯 VM） | 6 µs | **6 µs**（`61` 指令，~16 万次/秒） | 保持 ~3,000× vs v0.7 | — | — | — |
| **完整 JWT HS256 验签 + 防走私 JSON**（纯 VM） | 303 µs（`10,414` 指令） | **28 µs**（`1,428` 指令，P95 30） | **10.8×**（vs v1.0.1 **38.0×**） | 5.8 µs（C 扩展无沙箱） | 3.0 µs（C++ 无沙箱） | — |
| **IPv6/URL SSRF 防护**（`ssrf_ipv6_imds`，纯 VM） | 218 µs（`9,710` 指令） | **10 µs**（`358` 指令，P95 11） | **21.8×**（vs v1.0.1 **29.6×**） | 6.9 µs | — | — |
| **AI 安全护栏策略**（`guardrail_policy`，纯 VM） | 101 µs（`4,593` 指令） | **10 µs**（`411` 指令，P95 11） | **10.1×**（vs v1.0.1 **13.5×**） | 3.3 µs | 0.5 µs | — |
| **26 用例官方 AI 安全策略包**（6 大域） | P50 2,653 µs（`2.06M` 指令） | **P50 28 µs**（`16,304` 指令，P95 59） | **94.8×**（指令降 **126×**） | — | — | — |

### 规模化吞吐、50 万次 16 并发压测与常驻内存实测（v1.1.0）

| 规模化压测项目 | 实测规模与配置 | 确定性指标 | 吞吐 / 延迟（P50 / P95） | 内存与零泄漏结果 |
| --- | --- | --- | --- | --- |
| **50 万次 16 并发 C ABI 长稳压测** | 500,000 次调用 · 16 线程 · 50 次签名热切 · 120 次死循环熔断 | 硬熔断精准隔离 | **26,740.4 RPS**（峰值波 **28,765 RPS**）· **414.6 µs** / **1.72 ms** | RSS `28.58 → 36.68 MiB`（稳态增 `+3.82 MiB`），**`live_handles = 0`** |
| **10k 黄金决策回放**（`qi replay`） | 10,000 条规则用例（单线程） | `18,437,346`（均值 `1,843`） | **23,771.6 RPS** · **17 µs** / **45 µs**（`0.421 s`） | 10,000/10,000 全匹配，跨版本漂移 `±0`（吞吐较 v1.0.2 提升 **8.17×**，P50 降 **21.7×**） |
| **40k 多租户 C ABI 压测** | 40,000 次调用 · 8 并发 · 80 次签名热切 · 120 次死循环熔断 | 26 条护栏包 `16,304` 指令 | **19,785.0 RPS** · **322.8 µs** / **955.3 µs** | 稳态 RSS `~50.9 MiB`，**`live_handles = 0`**（吞吐较 v1.0.2 提升 **1.90×**） |
| **浏览器零安装 WASM Playground** | `wasm32-unknown-unknown`（纯前端无后端） | 同步集成 v16 + VM-1/VM-2 | 毫秒级浏览器沙箱执行 + Shadow 双跑 Diff | 100% 离线无 CDN，Node.js / 浏览器零环境运行 |

---

## 六、平台验证矩阵（归档 `v1.9-rust-final` 历史记录，现役请见顶部与 `CHECK_REPORT.md`）

| 平台 / 目标 | 当前已实现内容 | 已验证范围 | 仍需目标硬件/外部环境的验收项 |
| --- | --- | --- | --- |
| **Windows x64** | 瘦身静态 CRT 零依赖 `qi.exe`（`10.33 MiB`，Tree-Shaking DCE + 默认 SHA-256 `.qi-cache` + 按需 300s 自动退出 `qi daemon`）、x86-64 原生 CPU JIT + 完整无箱 Frame/POD JIT + 宿主跳板（`qi_jit`）、`lyi_vm` VM-1/VM-2 + 零 `unsafe` TLS 值池、Bytecode v16 原语 + SWAR/L1 AC、`qi_std.math`/`decimal` 增强、`NodeVault` Markov-2 预取 + `SemanticVaultRouter`、C ABI `qi_runtime_jin_*` `lyi-cabi/1.0` 动态加载器、JNI / N-API 原生库、Python/Node/.NET 9/Java SDK（含 `route_math_op` + `JinLibrary`）、官方外库 `libraries/qi_ext/`、VS Code 扩展、桌面巡检应用、SQLite v1/v2 迁移 | 全工作区测试（Qi `550+` + 共享 `lyi_vm` `185`，零失败）、127 项兼容契约（v10–v16）、`qi_std` 29/29、`qi_ext` 3/3、不退化 7/7 门禁、Python/Node 零泄漏（含实机 Jin DLL）、**实机 Jin v30.1 5 大 Tier-2 数学库 DLL 零 JSON 联调 + 6/6 离线 SHA-256 回放**、**零 Rust 纯 Jin+Qi 自举 6/6（`C2==C3` + 真实 `jin_snap_guard.qi`）**、纯净沙盒验包与全套冷启动/热路径压测 | Go cgo 本地未装 Go（由 Ubuntu/macOS CI 实测）；商业 EV 代码签名 |
| **Linux x64 & macOS arm64** | Linux `musl` 全静态 `qi` + Ubuntu 22.04 兼容 `.so`、macOS arm64 `qi` + `.dylib`、AArch64 原生 CPU JIT + 无箱 Frame/POD 机器码生成后端（`MAP_JIT` / Linux `mprotect` + 宿主跳板）、Go cgo 网关、Python `.whl` / Node `.tgz`、`qi_inspection_apple` + Swift Package / XCFramework | 本地完成 `qi_jit` AArch64 编码对等单测与 `aarch64-linux-android` 交叉编译零警告校验；GitHub Actions Ubuntu & macOS arm64 CI 负责全量原生构建与 ARM64 实机运行 | 本机 Windows 环境未执行物理 ARM64 真机运行（v1.7.0 AArch64 Frame JIT 待推送后由 macOS ARM64 CI 实跑）；iOS / iPadOS 真机签名与 SwiftUI 界面运行 |
| **Android** | JNI 桥接、Kotlin/Gradle 工程、16 KiB ELF 对齐、Release 签名与 ProGuard 配置、真机核验脚本 | API 35 x86_64 模拟器托管 CI 16 阶段 UI 验收、离线双 ABI 16 KiB 对齐核验 | 物理 arm64 手机与真实 16 KiB 页设备实机运行、正式 Release Keystore 签名归档 |
| **公共生态** | 自建签名 HTTP Registry（`qi deps publish/serve`）、`qi release sign/verify`、`qi self-update --check` | 本地真实 TCP/HTTP 端到端测试、防降级/防篡改测试、v1→v2 迁移与故障回滚测试 | 公网域名托管服务、PyPI/npm 官方源发布、外部长期生产数据 |

---

## 七、开发者源码构建（归档 `v1.9-rust-final` Rust 源码构建命令，需检出历史 tag）

外部开源贡献者克隆本仓库后，只需运行一行跨平台引导脚本即可从仓库内自带的 SHA-256 校验快照（`_ci/shared-source/MANIFEST.json`）初始化同级共享虚拟机目录 `../lianyi编程语言`，无需任何私有仓库权限：

```bash
git clone https://github.com/sulinaillqw-cpu/qi-language.git
cd qi-language

# 1. 跨平台校验并初始化同级共享运行时快照（Windows / Linux / macOS 通用）
python3 scripts/bootstrap-source-build.py

# 2. 直接编译并测试
cargo build --release -p qi_cli
cargo test --workspace
```

在 Windows PowerShell 上打包全套静态 CRT 零环境发布包与运行离线企业回归门禁：

```powershell
$env:PATH = (Join-Path $env:USERPROFILE '.cargo\bin') + ';' + $env:PATH

# 构建 qi CLI 与多语言动态库（静态 CRT 零 VC++ 依赖）
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo build --release -j 2 -p qi_cli -p qi_runtime_capi -p qi_runtime_jni -p qi_runtime_napi --offline

# 运行全套离线企业回归门禁（含 qi_std 29/29、四语言 SDK、MCP 网关、预编译 wheel 验包）
.\scripts\verify-enterprise-suite.ps1 -Offline

# 打包并执行零环境裸机包验证
python scripts\stage-release-archive.py --version 1.9.0 --target windows-x64 --package-sdks --verify-wheel
python scripts\verify-zero-env-package.py --archive target\release-bundle\qi-enterprise-1.9.0-windows-x64.zip --target windows-x64
python scripts\verify-no-regression.py --qi-bin target\release\qi.exe --with-release-perf
```

### 工作区目录与关键文档
- **核心 Crate**：`crates/qi_frontend`（前端）· `crates/qi_jit`（x86-64 & AArch64 原生 CPU JIT + 宿主跳板 + 16 MiB 有界 LRU 缓存）· `crates/qi_cli`（CLI/LSP/DAP/Hub/Playground/MCP）· `crates/qi_host_sdk`（嵌入式治理 SDK）· `crates/qi_wasm`（浏览器 WASM 沙箱）· `crates/qi_runtime_{capi,jni,napi}`（多语言原生桥接）· `crates/qi_app_runner`（受限本地 I/O）· `crates/qi_inspection_{core,desktop,android,apple}`（跨端巡检业务与 SQLite 安全存储）
- **使用文档**：[3 分钟上手指南](docs/QUICKSTART.md) · [语言参考](docs/language-reference/REFERENCE.md) · [仓库与文档索引](docs/REPO_INDEX.md) · [交付包索引](dist/README.md) · [可复现压测套件](scripts/bench/README.md) · [标准库 `qi_std`](libraries/qi_std/README.md) · [工具链指南](docs/language-toolchain/README.md) · [宿主 SDK 文档](docs/host-sdk/README.md) · [官方策略包](policies/README.md) · [AI 框架集成](examples/integrations/README.md) · [开源协议 MIT](LICENSE)

</details>
