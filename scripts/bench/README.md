# Qi 可复现基准测试套件 (`scripts/bench/`)

`README.md` 中引用的所有核心性能数据，均可通过本目录的一键脚本在任意机器上直接复现。

## 一键运行全部基准

```powershell
pwsh -NoProfile -File scripts/bench/run-all.ps1
```

## 单独运行某一项

| 口径 | 命令 | 测量内容 |
| --- | --- | --- |
| **进程内常驻（零冷启）** | `cargo run --release -p qi_host_sdk --example bench_repro --offline` | 纯解释器 `lyi_vm` 精确指令 MIPS（0% JIT）、标量 JIT、无箱 Frame/POD JIT（`80B+32B->80B` 与 `qi_ext/curriculum` `216B->160B` `[Int;16]+Decimal`）、一等 `policy table`（64 规则 BSP -> 无箱 JIT）、编译器自动 AC 融合（8 字面量 × 2 KB）、纯 VM `W3` 对象热路径与 `interface` 动态派发、`CompiledDecisionTree`、`AdaptiveGuardChain`、`NodeVault`、常驻零拷贝 `lyi_stdlib` Byte-Class AC DFA 与沙箱 `qi_std.pattern.ac_first`（3,200 模式 × 2 KB 源码） |
| **进程内 C ABI（零冷启）** | `cargo run --release -p qi_runtime_capi --example bench_capi_pod --offline` | `qi_runtime_invoke_pod` 与多租户 RCU `qi_runtime_registry_invoke_pod`（单核 & 满核，`live_handles = 0`） |
| **CLI 端到端（含进程启动）** | `pwsh -NoProfile -File scripts/bench/run-all.ps1` Part B | `qi bench`、`qi replay --artifact --jobs auto`（10,010 条 6 大域 AI 安全总策略包 + 10,000 条轻量护栏全墙钟）、以及纯 Jin 零 Rust `qi-native.exe bench-lybc` |

## 口径说明（为何必须分开看）

- **进程内常驻口径** 对应服务端嵌入（C/Python/Node/Go/Rust 宿主加载一次后高频调用），不含进程启动与首次编译开销，且纯解释器 MIPS 使用 `lyi_vm` 精确回报的 `instructions_executed` 计数（非估算）。
- **CLI 端到端口径** 计入操作系统拉起 `qi.exe` 进程、磁盘读取与 JSONL 文本解析的全部墙钟时间，通常受 10–30 ms 进程冷启与系统负载波动影响。
