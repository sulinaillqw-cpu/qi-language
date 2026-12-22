# 奇语言 Qi v3.3 现役实测与验收报告

> 更新日期：2026-12-22 · 引擎版本：`3.2.3-native` · 平台：Windows x64 + WSL2 Ubuntu 6.6 x86_64 · 工具链：Jin `0.59.0-self-dev / v55.11`（`035ab40`，基于 `0062d48` 含 `eee9e00` Linux x64 SysV AVX-512F `DLUT1` 与严格 RFC 3629 `hz5_security_normalize`，4 GiB 编译器 Arena + `region`/token 复用，100% `--strict-unsafe`，零 `--allow-legacy-unsafe`）
>
> 历史 `3.2.1-native`（2026-12-17）逐轮计时与原始证据保留于 [verification/releases/qi_v321_native/](verification/releases/qi_v321_native/) 与 Git 历史（`git show 022019d:CHECK_REPORT.md`）。

## 现役核心状态（全仓体检 Batch 1 P0 清零 + Batch 2 核心卫生收官）

| 项目 | 实测值 |
|---|---|
| 自举编译器 `qic_v2.lybc` | `1,401,753 B`（`274` 函数 / `76,353` 指令，`C2=1,299 ms`、`C3=1,376 ms`，`C2 == C3` SHA-256 `E9C17982E4307ACB6EDA5E53572D066142A3073B4C6133BBDDD475F1841058C4`） |
| 原生 AOT 编译器库 `qic_v2_aot.dll/.so` | Win `3,184,640 B` / Linux `3,191,496 B`（`AOT_GEN_OK elapsed_ms=81`；同步 `aot_link_and_merge` 导入别名遮蔽，修复 C7 `AOT_ON` 偏差） |
| 预编译标准库 `qi_std.qlib` | `954,465 B`（`14` 个具体 EN 模块，绑定 `qic_v2.lybc` SHA-256 `e9c17982...` + 双重 CRC-32C，失配 Fail-Closed 回退源码；`-CompilerOnly` 现自动重编/清理过期 `.qlib`） |
| 锁定工具链 | [native_bootstrap/toolchain.lock.json](native_bootstrap/toolchain.lock.json)（Jin `0.59.0-self-dev`、`035ab40`、`lyi.exe` SHA-256 `7CAD1BC4...`、`stdlib.jlib` `97BB6FAE...`） |
| 单核 CLI & 运行时体积（`0` 条 `std/qi_*` 静态依赖） | `qi-native.exe` `4,536,832 B` / `qi-native-linux` `4,350,664 B`；`qi_runtime_jin.dll` `2,285,056 B` / `libqi_runtime_jin.so` `2,269,896 B` |
| 编译峰值 WS（`--opt=2`，Slice 4 收口时历史基线） | `qi-native` Win `351.6 MiB`（较 `484.9 MiB` **-133.3 MiB**）/ Linux `345.1 MiB`（较 `482.1 MiB` **-137.0 MiB**）；`qi_runtime_jin` Win `338.6 MiB` / Linux `333.6 MiB` |
| Windows 原生二进制纯净度 | `8/8` PE IAT 严格为 `["kernel32.dll", "shell32.dll"]`，0% Rust / 0% Python / 0% CRT |
| WSL2 Linux x64 实测 | `Linux 6.6.87.2-microsoft-standard-WSL2`：`libqi_runtime_jin.so` **`EXPORTS=123`（`72` 旧导出零改动 + `51` 个 `qi_runtime_rt_*`）**，`ldd` 仅 `libc.so.6`，`live0=0 live1=0`；硬化版 `verify_linux_wsl.ps1` 硬断言跨 OS `.qicart v3`、`ZH_BUILD_SHA` & `ZH3G_BUILD_SHA` 比特一致 + Phase 3g 运行、多参 `run-artifact` & `rc=2` (exit `12`)、`check --json`/`policy-report`/`replay 30/30` (`rps=2043`)/`qi_std 32/32`/`code_lint 2/2`/`jqc1` pack+verify+tamper (exit `3`)/`hanzi5` (`enc16_ns=64`)/`pcc-bench` **AVX-512F `510M_RPS` (`avx512=1`, `code_bytes=1326`, `--out-pcc` `1,570 B`, `tamper_3of3=PASS`, `73/73+23/23`)** 全绿 |
| 官方库测试 | `libraries/qi_std/`：`32/32`（`169 ms`）；`libraries/qi_ext/`：`18/18` 包（含 `phys_guard`、`prosody_intent`、`rel_query_guard`、`code_lint/gen_stop_guard` 等） |
| 端到端门禁与正确性 | `verify_zero_rust_v20.ps1`：`ALL 29/29 PASS`；`verify_correctness.ps1`：`QI_CORRECTNESS_OK checks=177`；`sdk/python/test_native.py`：`NATIVE_PYTHON_OK ABI=1 live_handles=0`；最小联调模板 [examples/qi_jin_minimal_starter/](examples/qi_jin_minimal_starter/)：`STARTER_E2E_OK`（`4/4`, `qbp1`, `.qicart v3`, `2684M_RPS` / `372 ps/op`） |

## 实测热路径对比（单核收敛前后，诚实记录）

- **`hanzi5 enc16_ns`**（经 `e724184` 零拷贝直调优化）：Win 稳态 **`49–57 ns`**；WSL2 **`49 ns`**。
- **`pcc-bench`**（`rel_query_guard` 2048 × 2000，AVX-512F）：Win **`616M_RPS`**（`1,620 ps/op`）；WSL2 从便携回退 **`18M_RPS`**（`avx512=0`）跃升至 **`613M_RPS`**（`1,629 ps/op`，`avx512=1`, `code_bytes=1,326`）。
- **`jqc1 verify`**（6× `load_int` + `1 MiB` L2 友好分块 + 8B 拷贝打包）：真实生产语料 `parquet_v45_30day.jqcr`（**`1,469,587,555 B` / `1,083,834` 条**，只读实测）：`16 MiB` 分块 `1,308.7 MB/s`（首跑）/ `1,925.6 MB/s`（热跑 `727 ms`）→ **`1 MiB` 分块 `1,909.7 / 2,038.4 / 2,130.2 MB/s`（`657 ms` 热跑，+10.6%）**；Gate 16 已覆盖魔数/版本/保留位/负哈希/截断头/截断载荷及 >1 MiB 跨分块全套负例。
- **`crypto-bench`**：`SHA256_20KB shani=9,785–10,379 ns`、`ED25519 t2=23,757–24,497 ns`、`batch n64=13,688–13,880 ns`、`SHA512_256B jit_bmi2=907–994 ns`（此前低负载 `712 ns`；小载荷跨 DLL 固有下限仍存在，详见 `qi_runtime_jin_v2.lyi:5093`）。
- **`HANZI5_NORM`**（已在 `qi_rt_client.lyi` 落地只读 `HZ5` 表头零拷贝进程内快路径，罕见 L3 扩展字仍回落 `qi_runtime_rt_hz5_lookup_cp_raw`）：Gate 2 **`167–257 ns`**，独立连跑 **`302–341 ns`**（较 `487–524 ns` **-38%**）。

## 近期关键交付（`9cd997e` 及以前已推送 `origin/master`，`f8472c6`/`f5381da` 与本次 Batch 1/2 仅保留本地）

- **全仓审计 Batch 1 P0 修复 + Batch 2 核心卫生（本次提交）**：
  - **官方库 P0（L1–L10）**：修复 `boot_policy` 提权漏洞（`sig_verified != 1` Fail-Closed、安全门槛前移、降级臂改为 `req_cap_mask & 2`，同步修正 `spec_boot_policy.tsv` `bp07`/`bp08`）、`intent_to_ast` 显式否定处理、`corpus_contract` `flags > 63` 全保留位拒绝、`tls13_error_map` `-12..-17`、`cookie_store` 反序列化与 `SameSite`/`HttpOnly`/`Secure` 校验、`http_negotiate` `Referer`/编码位、`dlp_redact` 多 PEM 与 token 边界、`qios_v7` `EVT_INPUT`、`agent_core` 尾斜杠规整、`physics_laws_ext` 溢出保护与 `ke_tol`。
  - **纯奇编译器 P0（C1–C8）+ AOT 链接快路径对齐**：`03d_auto_ac_fusion.qi` 去重枚举变体与局部遮蔽防护、`02b_desugar_modules.qi` 边界/逗号+`&&`/导入别名 `local_shadows`、`02c_chinese_sentences.qi` `策略表`/`异步` 分流、`04_emit_and_tools.qi` `fmt_float_tok` 与紧凑 POD 对齐/窄字节读写；同步修复 [qi_aot_runtime_slim.lyi](native_bootstrap/jin_runtime/qi_aot_runtime_slim.lyi) `aot_link_and_merge` 导入别名遮蔽（C7 `AOT_ON` `let_sh`/`param_sh`/`for_sh`/`no_sh`/`imp_sh` 全过；注：`let bar = bar.mk()` 单遍自遮蔽与 VM 行为一致）。
  - **纯金运行时与 CLI P0（R1, R2, R4–R19）**：修复 `qi_runtime_jin_v2.lyi` UTF-8 越界读/`qic_v2_aot.so`/旧 `compiler_path` 回收/`transcript_flush_json` 转义/`invoke_view` 边界与租户策略钳制、`qi_lybc_aot_to_jin.lyi` Linux `errno` 4 字节安全读与 hex 负校验、`qi_node_vault.lyi` `<=24B` 保护、`qi_rt_client.lyi` 单份 `hdr_map_del` 与严格 UTF-8 解码、`qi_native_cli_v2.lyi` OOM/OS CSPRNG/`jqf1` 防溢出/hex/JSON 转义、`qi_cli_dlut.lyi` `s_jh` 释放、`qi_cli_hzdoc.lyi` POSIX `read`、`qi_qicart_builder.lyi` `/dev/urandom` 与 `LYIBC\0` 版本检测、`qi_qlib_linker.lyi` 4 段越界校验与移除 unsafe Pass B。
  - **Batch 2 卫生**：`sdk/python/` 跨平台库名与测试、`scripts/package-native.ps1` 补齐 `qi_std.qlib`/头文件/中文示例与 starter、`build-native.ps1 -CompilerOnly` 同步重编/删旧 `qi_std.qlib`、`resolve-jin.ps1`、`install.ps1/.sh`、重写 [llms.txt](llms.txt) 与 [docs/QUICKSTART.md](docs/QUICKSTART.md) / [libraries/qi_ext/README.md](libraries/qi_ext/README.md) / [README.md](README.md) / [native_bootstrap/README.md](native_bootstrap/README.md)，并清理过期 `15.08 MB` `target/jin-0.59.0-.../` 缓存。

- **Phase 3g 自然中文完备化 + P1 提速 + P2 拆分（`f8472c6` / `f5381da`）**：
  - [02c_chinese_sentences.qi](native_bootstrap/qi_compiler/src/02c_chinese_sentences.qi) 新增自然中文 `枚举`（`枚举名.变体` / 带载荷）、`匹配`/`情况`/`默认`（支持枚举简写/全限定/文字/数字/布尔/嵌套块作用域）、`整数结果`（`成功`/`失败` -> `ResultInt`）、`可选整数`（`有值`/`无值` -> `OptionInt`）；[04_emit_and_tools.qi](native_bootstrap/qi_compiler/src/04_emit_and_tools.qi) `diag_native_hint` 与 [qi_cli_diag.lyi](native_bootstrap/jin_runtime/qi_cli_diag.lyi) 补齐中文 `fix_hint`；同步 [qi_meta.lyi](native_bootstrap/jin_runtime/qi_meta.lyi) `spec --ai --json`；新增 [examples/中文枚举匹配与结果.qi](examples/中文枚举匹配与结果.qi) 与 Gate 29（含 `fmt --to-qi` 语义一致、5 项 `QI4802` `fix_hint` 与 `check --json → fix → policy-report --strict → build → run-artifact` AI 自修复闭环）。
  - 升级 [toolchain.lock.json](native_bootstrap/toolchain.lock.json) 至 Jin `0062d48`（合入 `eee9e00` Linux x64 SysV AVX-512F `DLUT1`），WSL2 `pcc-bench` 从 `18M_RPS` 升至 **`613M_RPS`**（`avx512=1`, `.jinpcc` `1,570 B`）；`replay 30/30` 亦由 `567` 升至 `2,867–3,288 rps`。
  - [qi_jqc1_codec.lyi](native_bootstrap/jin_runtime/qi_jqc1_codec.lyi) 与 [qi_cli_jqc1.lyi](native_bootstrap/jin_runtime/qi_cli_jqc1.lyi) 改用 6× `load_int` 字读替代 35× `buffer_get`。
  - 抽离 [qi_cli_jqc1.lyi](native_bootstrap/jin_runtime/qi_cli_jqc1.lyi)、[qi_cli_cartridge.lyi](native_bootstrap/jin_runtime/qi_cli_cartridge.lyi)、[qi_cli_hanzi5.lyi](native_bootstrap/jin_runtime/qi_cli_hanzi5.lyi) 与 [qi_cli_hzdoc.lyi](native_bootstrap/jin_runtime/qi_cli_hzdoc.lyi)，[qi_native_cli_v2.lyi](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) 精简至 **`7,810` 总行（`7,605` 非空行，较 `10,047` 累计 `-2,442` 行 / `-24.3%`）**；[qi_meta.lyi](native_bootstrap/jin_runtime/qi_meta.lyi) 版本横幅同步至 `Phase 3c-3g`。

- **工具链与严格安全对齐（`33bd54f` / `91a3627`）**：升级至 Jin `0.58.0-self-dev`，解除 `D_TABLE_LIMIT: token`，全仓 8 个 Windows + 2 个 Linux 目标零 `--allow-legacy-unsafe`；补齐 `pcc-bench` 每臂必达 `witness` 采样与 `qlib` 回退去双读。
- **业务契约与真实缺陷修复（`57dddf1` / `28f6341` / `4f0f2b7` / `aa2c3fb`）**：交付无声 CV3 `prosody_intent`、涟漪 v61 `rel_query_guard`（修复 `LIMIT` 倒挂与钳制吞脱敏位）与 `gen_stop_guard` 有状态 O(1)/行流式游标 + 首个闭合即停 + `region func`（含误生成修饰词 `region func f64_ fib`）识别（19 断言挂入 Gate 22）。
- **人 + AI 双友好自然中文与一键联调（`5e72265` / `022019d` / `f161902`）**：修复 `import qi_std.zh.*` 解析，新增 `examples/qi_jin_minimal_starter/`；`02c_chinese_sentences.qi` 支持循环、分支、`取余`/`增加`/`减少`、显式类型中文清单、`定义`/`返回`/递归、全角标点归一化与自修复 `QI4802`；`spec --ai --json` 输出 18 个 `qi_ext`、39 条 CLI 子命令及可直跑 `zh_dsl.example`。
- **Phase 3c 生产契约与自修复闭环**：`policy-report` 支持非零 `!=` 掩码、跨除数取余 `gcd` 与 `@modne:` 不相交证明及 `overlap_kind` 分类（`same_var` / `bitmask_priority` / `modulo`），且直接支持自然中文 `规则` 文件（`lex_entry`）；`check --json` 与 LSP `publishDiagnostics` 统一输出结构化 `code` / `line` / `column` / `fix_hint` / `auto_fixable`；`02c_chinese_sentences.qi` 新增显式类型映射（`建立文本整数映射`/`建立文本映射`/`建立整数映射`/`写入`/`映射取值`/`映射包含`/`映射长度`）、0 基 `取出(清单, 下标)` 与直编译为 `pub policy table` 的 `规则 ...：当 ... 则 ... 默认 则 ... 结束`（附 [examples/中文规则与映射.qi](examples/中文规则与映射.qi) 与 Gate 26）。
- **Phase 3d 策略表静态证明引擎升级（零 `lyi.exe` Arena 压力，纯 Qi 编译器）**：在 [02b_desugar_modules.qi](native_bootstrap/qi_compiler/src/02b_desugar_modules.qi) 补齐普通变量/点号路径 `!=` 区间（`@ne:`：`QI4801` 矛盾检出、排除 `== C`/`!= C` 假重叠、`!= C` 覆盖 `> C`/`< C`，`rel_query_guard` 达 `exact=22/22`、`gen_stop_guard` 达 `exact=9/10`）、位掩码/非负取余跨条件死分支证明（`QI4802`）、`pol_eval_const_atom` 位运算与整除/取余（并修复 `-1 + 5` 一元负号优先级 Bug）、`QI4803` 递归 `if/else if/else` 值域与结构体权重和校验（按叶分支计数）及受限变量区间算术（`+`/`-`，防溢出限 `1e12`）；Gate 22 新增 9 项回归断言全过。
- **Phase 3f + CLI 拆分 + 热路径快路径 + 诊断完善（`efd0d44` + 本次提交，本地未推送）**：
  - [02b_desugar_modules.qi](native_bootstrap/qi_compiler/src/02b_desugar_modules.qi) 与 [02c_chinese_sentences.qi](native_bootstrap/qi_compiler/src/02c_chinese_sentences.qi) 支持自然中文 `记录 ...：... 结束`、命名构造、点号字段 `单.金额`（直通 `规则`/`policy-report`）、`引用/导入 ... [作为 别名]` 与 `别名.函数(...)`；[qi_bootstrap_runner.lyi](native_bootstrap/jin_runtime/qi_bootstrap_runner.lyi) 扩容至 `vm_full_new_scaled(268435456, 256)` 并补 `chunks`/`dir`/`dyn` 计数；[04_emit_and_tools.qi](native_bootstrap/qi_compiler/src/04_emit_and_tools.qi) 新增 `//@@FMT:qi`（`fmt --to-qi`，英文运算符映射）、`report-json` 截取 `__entry__` 模块支持多模块中文文件、以及 `QI4802` 中文 `fix_hint` 全覆盖（同步 [qi_cli_diag.lyi](native_bootstrap/jin_runtime/qi_cli_diag.lyi) 与 `explain QI4803`）；新增 [examples/中文记录与库引用.qi](examples/中文记录与库引用.qi) 与 Gate 28。
  - CLI 抽离 [qi_cli_crypto_bench.lyi](native_bootstrap/jin_runtime/qi_cli_crypto_bench.lyi) 与 [qi_cli_dlut.lyi](native_bootstrap/jin_runtime/qi_cli_dlut.lyi)（[qi_native_cli_v2.lyi](native_bootstrap/jin_runtime/qi_native_cli_v2.lyi) `10,047 → 9,266` 行，`-781` 行），`find_jin_dir` 消除硬编码兄弟目录 `"\\lianyi编程语言"`（改为 `$JIN_ROOT` → `exe/jin` → `toolchain/jin` → `qi.toml` / `toolchain.lock.json`）。
  - [qi_rt_client.lyi](native_bootstrap/jin_runtime/qi_rt_client.lyi) 落地 `hz5_security_normalize` 零拷贝进程内快路径（`HANZI5_NORM` 独立 `487–524 ns → 302–341 ns` / Gate 2 `257 ns`）及 `sha512_tier_buf_into_ws`（已实测并回退 `qi_runtime_rt_sha512_tier_raw` 慢速 TLS 分支）。
- **Phase 3e 自然中文深度增强（`4fd1878`）**：[02c_chinese_sentences.qi](native_bootstrap/qi_compiler/src/02c_chinese_sentences.qi) 新增括号分组 `(...)`、一元 `非`/`!`/`-`（保护以「非」开头的变量/函数名不被误拆）、`lex_entry` 识别中文变量后接 ASCII `(` / `!`、分支/循环块级局部作用域（`否则如果`/`否则`/`结束` 同步回退 `names`/`lists`/`maps`）、`fn_ret_tys` 追踪函数返回的清单/映射类型、6 个中文文本工具（`文本长度`/`文本包含`/`文本截取`/`查找文本`/`整数转文本`/`小数转文本`）、清单/映射改删语句（`把 L 第 i 项改为 v`、`从 L 中移除第 i 项`、`从 M 中移除 k`）以及映射参数/返回类型（`文本整数映射`/`文本映射`/`整数映射`）；同步更新 [qi_meta.lyi](native_bootstrap/jin_runtime/qi_meta.lyi) `spec --ai --json`，新增 [examples/中文进阶表达式与作用域.qi](examples/中文进阶表达式与作用域.qi) 与 Gate 27（含 6 项 `QI4802` 负例与 `policy-report --strict`）。
- **单核运行时收敛（4 片收官 + 热路径优化：`1bce34b` / `54c5e59` / `39e06c0` / `68954ec` / `e724184`）**：`qi_runtime_jin.dll/.so` 保留全部 72 个旧导出零改动，并新增 51 个 `qi_runtime_rt_*` 内部 C ABI（合计 **`123`** 导出，符合金侧 `85_export_contract.lyi:31` 前缀豁免）；新建 [qi_rt_client.lyi](native_bootstrap/jin_runtime/qi_rt_client.lyi)（`raw_global_cas` 槽位 `31`，已在 [qi_meta.lyi](native_bootstrap/jin_runtime/qi_meta.lyi) 登记），将 `sha`/`ed`/`qc`/`qb`/`dlut`/`kv`/`jit`/`hp`/`replay`/`hz` 全部经共享库动态调度，`qi-native` 全 11 个模块实现 **0 条 `std/qi_*` 静态依赖**；对 `dlut_jit_exec_soa`、`jit_exec_pod_batch` 与 `hz5_encode_soa_4way_all3` 保留零拷贝进程内快路径，并将 `qi_runtime_rt_hz5_security_normalize_raw` 改为 6 标量直传。
- **Linux 对齐与 `qlib` 精准门控（`4150d71` / `93d0b54` / `9a5ae1c`）**：构建并加载 `qic_v2_aot.so`（修复 Linux `qi_std` `R_MEMORY`），在便携标量回退后端跳过 `.jinpcc` 生成（保留 73/73 三方对拍 + 23/23 witness），扩展 [verify_linux_wsl.ps1](native_bootstrap/verify_linux_wsl.ps1) 覆盖 WSL2 全套 CLI 矩阵与 `TMPDIR` 清理；修复 `src_benefits_from_qlib()` 与 Linux `libqi_runtime_jin.so` 路径解析。
- **脏文件清仓与 P0/P1 核心机制重构（`3931041` / `4681c48` / `7b7766f`）**：释放约 **`695 MB`**（`dist/` `580.93 MB`、旧 `target/` `54.46 MB`、`.gitignore` 缓存 `57.6 MB`、零引用 `qi_anticheat_*` 与 8 个陈旧源码/脚本）；新增单一版本/槽位/规格卡源 [qi_meta.lyi](native_bootstrap/jin_runtime/qi_meta.lyi) 与 [qi_bytes_util.lyi](native_bootstrap/jin_runtime/qi_bytes_util.lyi)（接入 `qi_bootstrap_runner` / `qi_lybc_aot_to_jin`）；消除裸 `raw_global(8/11/12)` 魔数；`qi_lybc_aot_to_jin.lyi` 升级为 **256 槽真 OS TID + Win32 `TlsGetValue` / Linux `pthread_getspecific` + 安全死线程回收**；抽离 [qi_cli_diag.lyi](native_bootstrap/jin_runtime/qi_cli_diag.lyi) 并将结构化 `code`/`line`/`column`/`fix_hint` 原生下沉进 `qic_v2`；CLI 内去重 `hz5_find_sub`/`jqcr1_hex_nib`；门禁标题现已扩展至 `[1/29]`–`[29/29]`。

## 复跑命令（Windows PowerShell）

```powershell
pwsh -NoProfile -File native_bootstrap/build-native.ps1 -Verify
pwsh -NoProfile -File native_bootstrap/verify_zero_rust_v20.ps1
pwsh -NoProfile -File native_bootstrap/verify_correctness.ps1
pwsh -NoProfile -File native_bootstrap/verify_linux_wsl.ps1
pwsh -NoProfile -File examples/qi_jin_minimal_starter/run.ps1
```

## 未验证范围与诚实边界

- **部署依赖说明**：`qi-native.exe` 现需与同目录 `qi_runtime_jin.dll`（Linux 为 `libqi_runtime_jin.so`）、`qic_v2_aot.dll/.so`、`qic_v2.lybc` 与 `qi_std.qlib` 配套发布；槽位 `31`（`qi_rt_client.lyi`）已获金侧 `1c9e748` 在 `docs/RAW_GLOBAL_REGISTRY.md` 正式登记（双语义：hosted Qi 调度表页 vs `uefi-x64` `target==9` `EFI_SYSTEM_TABLE`，运行期互斥；奇侧后续新增槽位统一从 `32..63` 分配）。另注：奇侧 `8/9/10/11/12/30/31` 均已切换 `raw_global_cas`；Linux AVX-512F `DLUT1`（金侧 `eee9e00` / `0062d48`）已在 WSL2 Ubuntu 6.6 x86_64 实跑通过（`613M_RPS`）。
- **未验证平台 / 外部复测**：非 WSL 裸机 Linux、ARM64 Linux、物理 ARM64/Android 16 KiB 设备、macOS/iOS Xcode 构建、长期生产线上负载及 517.50M `wuma_live.ckpt` 6 题续写复测均未执行。
- **待排期 Batch 2b/3/4 项**：`native_bootstrap/out/qi_runtime_jin.h`（gitignored）仍缺 51 条 `qi_runtime_rt_*` 声明；`find_jin_dir` 暂只探测 `lyi.exe`；`sdk/{node,go,java,dotnet}` 与部分旧 Rust 脚本待归档/清理；`Bool` 1B/8B 与原生 `i8..u32` `@layout(c)` IR（Batch 3）、R3 并发引用计数/epoch 回收（Batch 4）及单遍 `let bar = bar.mk()` 自遮蔽待后续推进。
- **上游 Jin `035ab40` 核实回执**：`stdlib/qi_hanzi5_soa.lyi:1069-1122`（`hz5_security_normalize`）已修复严格 RFC 3629 UTF-8 解码，奇侧已对齐 `toolchain.lock.json` 并重编 `qi_runtime_jin.dll/.so`；金仓 `bin/qi_runtime_jin.dll`/`.so` 实为金侧独立轻量运行时（`projects/qi_runtime_jin/qi_runtime_jin.lyi`，36 导出，供 `jin_verify` gate 6 8 线程压测），并非奇侧 123 导出库过期副本（下游加载 123 导出收敛库请指向 `F:\qi语言\native_bootstrap\out\{qi_runtime_jin.dll,libqi_runtime_jin.so}`）。
- **远端状态**：`9cd997e` 及此前提交已推送至 `origin/master`；`f8472c6`、`f5381da` 与本次 Batch 1/2 提交仅保留于本地，未经用户明确指示不执行推送。
