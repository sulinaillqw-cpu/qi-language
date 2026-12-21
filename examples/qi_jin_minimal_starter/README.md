# Qi ↔ Jin 最小联调模板（Turnkey Starter）

本目录展示「奇语言（开源生态/业务/策略层）↔ 金语言（闭源/原生高性能内核层）」的最小闭环：

- [policy.qi](policy.qi)：`@layout(c)` 定长 POD 策略表（可升维 AVX-512F `DLUT1`），同时演示通用语言特性（`Result::Ok/Err` + `?`、`String.upper()`、`qi_std.set.Set<String>`、`interface` 动态派发）。
- [host.lyi](host.lyi)：Jin `0.59.0` **严格 `unsafe`（零 `--allow-legacy-unsafe`）** 宿主，导入 `qi-native bindgen --lang jin-bridge` 自动生成的 `policy_bridge.lyi`，验签加载 `.qicart v3`、走 `QBP1`（CRC-32）封包/解包、通过 W^X JIT 调用策略表并校验全部 4 种裁决。
- [run.ps1](run.ps1)：一键跑通「Qi 自测 → `.qicart v3` 签发/验签 → `bindgen` + `qi.manifest/1` → `DLUT1` 每臂必达对账 → Jin 编译与运行」（所有临时产物生成在 `%TEMP%` 并自动清理）。

## 一键运行

```powershell
pwsh -NoProfile -File examples/qi_jin_minimal_starter/run.ps1
```
