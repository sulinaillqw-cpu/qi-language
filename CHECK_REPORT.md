# 奇语言 Qi v3.3 现役实测与验收报告

> 更新日期：2026-12-21 · 引擎版本：`3.2.3-native` · 平台：Windows x64 + WSL2 Ubuntu 6.6 x86_64 · 工具链：Jin `0.59.0-self-dev / v55.11`（`07cf31b`，4 GiB 编译器 Arena + `region`/token 复用，峰值 `484.9 MiB`，100% `--strict-unsafe`，零 `--allow-legacy-unsafe`）
>
> 历史 `3.2.1-native`（2026-12-17）逐轮计时与原始证据保留于 [verification/releases/qi_v321_native/](verification/releases/qi_v321_native/) 与 Git 历史（`git show 022019d:CHECK_REPORT.md`）。

## 现役核心状态

| 项目 | 实测值 |
|---|---|
| 自举编译器 `qic_v2.lybc` | `1,290,954 B`（`261` 函数 / `70,375` 指令，`C2=1,861 ms`、`C3=1,838 ms`，`C2 == C3` SHA-256 `C9BD72F052C1E057226067B69631038B951A35FE7F65A3F713F2FC2F1A57D56E`） |
| 预编译标准库 `qi_std.qlib` | `954,465 B`（`14` 个具体 EN 模块，绑定 `qic_v2.lybc` SHA-256 + 双重 CRC-32C，失配 Fail-Closed 回退源码） |
| 锁定工具链 | [native_bootstrap/toolchain.lock.json](native_bootstrap/toolchain.lock.json)（Jin `0.59.0-self-dev`、`07cf31b`、`lyi.exe` SHA-256 `E00F748C...`、`stdlib.jlib` `F4ACF591...`） |
| Windows 原生二进制纯净度 | `8/8` PE IAT 严格为 `["kernel32.dll", "shell32.dll"]`，0% Rust / 0% Python / 0% CRT |
| WSL2 Linux x64 实测 | `Linux 6.6.87.2-microsoft-standard-WSL2`：`libqi_runtime_jin.so`（`2,122,440 B`，`EXPORTS=72`，`ldd` 仅 `libc.so.6`，`live0=0 live1=0`）+ `qi-native-linux`（`9,814,728 B`）跨 OS `.qicart v3` 验签通过 |
| 官方库测试 | `libraries/qi_std/`：`32/32`；`libraries/qi_ext/`：`18/18` 包（含 `phys_guard`、`prosody_intent`、`rel_query_guard`、`code_lint/gen_stop_guard` 等） |
| 端到端门禁与正确性 | `verify_zero_rust_v20.ps1`：`ALL 26/26 PASS`；`verify_correctness.ps1`：`QI_CORRECTNESS_OK checks=177`；最小联调模板 [examples/qi_jin_minimal_starter/](examples/qi_jin_minimal_starter/)：`STARTER_E2E_OK` |

## 近期关键交付（本地提交，未推送远端）

- **工具链与严格安全对齐（`33bd54f` / `91a3627`）**：升级至 Jin `0.58.0-self-dev`，解除 `D_TABLE_LIMIT: token`，全仓 8 个 Windows + 2 个 Linux 目标零 `--allow-legacy-unsafe`；补齐 `pcc-bench` 每臂必达 `witness` 采样与 `qlib` 回退去双读。
- **业务契约与真实缺陷修复（`57dddf1` / `28f6341` / `4f0f2b7` / `aa2c3fb`）**：交付无声 CV3 `prosody_intent`、涟漪 v61 `rel_query_guard`（修复 `LIMIT` 倒挂与钳制吞脱敏位）与 `gen_stop_guard` 有状态 O(1)/行流式游标 + 首个闭合即停 + `region func`（含误生成修饰词 `region func f64_ fib`）识别（19 断言挂入 Gate 22）。
- **人 + AI 双友好自然中文与一键联调（`5e72265` / `022019d` / `f161902`）**：修复 `import qi_std.zh.*` 解析，新增 `examples/qi_jin_minimal_starter/`；`02c_chinese_sentences.qi` 支持循环、分支、`取余`/`增加`/`减少`、显式类型中文清单、`定义`/`返回`/递归、全角标点归一化与自修复 `QI4802`；`spec --ai --json` 输出 18 个 `qi_ext`、39 条 CLI 子命令及可直跑 `zh_dsl.example`。
- **Phase 3c 生产契约与自修复闭环**：`policy-report` 支持非零 `!=` 掩码、跨除数取余 `gcd` 与 `@modne:` 不相交证明及 `overlap_kind` 分类（`same_var` / `bitmask_priority` / `modulo`），且直接支持自然中文 `规则` 文件（`lex_entry`）；`check --json` 与 LSP `publishDiagnostics` 统一输出结构化 `code` / `line` / `column` / `fix_hint` / `auto_fixable`；`02c_chinese_sentences.qi` 新增显式类型映射（`建立文本整数映射`/`建立文本映射`/`建立整数映射`/`写入`/`映射取值`/`映射包含`/`映射长度`）、0 基 `取出(清单, 下标)` 与直编译为 `pub policy table` 的 `规则 ...：当 ... 则 ... 默认 则 ... 结束`（附 [examples/中文规则与映射.qi](examples/中文规则与映射.qi) 与 Gate 26）。
- **Phase 3d 策略表静态证明引擎升级（零 `lyi.exe` Arena 压力，纯 Qi 编译器）**：在 [02b_desugar_modules.qi](native_bootstrap/qi_compiler/src/02b_desugar_modules.qi) 补齐普通变量/点号路径 `!=` 区间（`@ne:`：`QI4801` 矛盾检出、排除 `== C`/`!= C` 假重叠、`!= C` 覆盖 `> C`/`< C`，`rel_query_guard` 达 `exact=22/22`、`gen_stop_guard` 达 `exact=9/10`）、位掩码/非负取余跨条件死分支证明（`QI4802`）、`pol_eval_const_atom` 位运算与整除/取余（并修复 `-1 + 5` 一元负号优先级 Bug）、`QI4803` 递归 `if/else if/else` 值域与结构体权重和校验（按叶分支计数）及受限变量区间算术（`+`/`-`，防溢出限 `1e12`）；Gate 22 新增 9 项回归断言全过。
- **脏文件清仓与 P0/P1 核心机制重构（`3931041` / `4681c48` / `7b7766f`）**：释放约 **`695 MB`**（`dist/` `580.93 MB`、旧 `target/` `54.46 MB`、`.gitignore` 缓存 `57.6 MB`、零引用 `qi_anticheat_*` 与 8 个陈旧源码/脚本）；新增单一版本/槽位/规格卡源 [qi_meta.lyi](native_bootstrap/jin_runtime/qi_meta.lyi) 与 [qi_bytes_util.lyi](native_bootstrap/jin_runtime/qi_bytes_util.lyi)（接入 `qi_bootstrap_runner` / `qi_lybc_aot_to_jin`）；消除裸 `raw_global(8/11/12)` 魔数；`qi_lybc_aot_to_jin.lyi` 升级为 **256 槽真 OS TID + Win32 `TlsGetValue` / Linux `pthread_getspecific` + 安全死线程回收**；抽离 [qi_cli_diag.lyi](native_bootstrap/jin_runtime/qi_cli_diag.lyi) 并将结构化 `code`/`line`/`column`/`fix_hint` 原生下沉进 `qic_v2`；CLI 内去重 `hz5_find_sub`/`jqcr1_hex_nib`；门禁标题统一 `[1/26]`–`[26/26]`。（注：`qi_native_cli_v2.lyi` 静态打包 7 核导致 `lyi.exe` 默认 1 GiB Arena 接近顶满，已记录并待金侧提至 4 GiB 后再拆 CLI 模块。）

## 复跑命令（Windows PowerShell）

```powershell
pwsh -NoProfile -File native_bootstrap/build-native.ps1 -Verify
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1
pwsh -NoProfile -File native_bootstrap/verify_correctness.ps1
pwsh -NoProfile -File native_bootstrap/verify_linux_wsl.ps1
pwsh -NoProfile -File examples/qi_jin_minimal_starter/run.ps1
```

## 未验证范围与诚实边界

- **未验证平台**：非 WSL 裸机 Linux、ARM64 Linux、物理 ARM64/Android 16 KiB 设备、macOS/iOS Xcode 构建与长期生产线上负载均未实测。
- **未执行外部复测**：`gen_stop_guard` 流式游标修复尚未在 517.50M `wuma_live.ckpt` 上重跑 6 题续写（待涟漪侧复核）。
- **远端状态**：本地分支较 `origin/master` 领先若干提交，未经用户明确指示不执行推送。
