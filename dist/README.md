# `dist/` 发行包与历史归档索引

> 本目录同时存放 **当前最新正式发行包** 与 **历史冻结验收快照**（按项目治理规则保留历史证据，不得删除）。请务必按下方版本表选用，不要误拿旧版快照测试新版特性。

## 1. 当前最新发行包（请用这个）

| 产物 | 版本 | 字节码/制品 | 说明 |
| --- | --- | --- | --- |
| `qi-toolchain-1.9.0-windows-x64.zip` / 目录 `qi-toolchain-1.9.0-windows-x64/` | **`qi 1.9.0`** | `v16`（兼容 `v10–v16`） | 与 `README.md` / `docs/language-reference/REFERENCE.md` 完全对齐：含瘦身静态 CRT `qi.exe`（`10.33 MiB`，新增可达函数 Tree-Shaking DCE、默认 SHA-256 `.qi-cache`、按需 300s 自动退出 `qi daemon`、`qi_std.decimal`/`qi_std.math` 易用性升级）、`qi_runtime_capi.dll`、`qi_runtime_napi.dll`（新增 `mathRouteFrame`/`jinLoadLibrary`/`jinBindPodV1`）、`qi_runtime_jni.dll`、`qi_runtime_capi.h`、完整 `qi_std`、`qi_ext`、一键复现 `scripts/bench/`（含 `cold-start.ps1`）与 `SHA256SUMS.txt` |
| `qi-toolchain-1.8.0-windows-x64.zip` / 目录 `qi-toolchain-1.8.0-windows-x64/` | **`qi 1.8.0`** | `v16` | 上一代 `v1.8.0` 归档包（保留可比对） |
| `qi-toolchain-1.7.0-windows-x64.zip` / 目录 `qi-toolchain-1.7.0-windows-x64/` | **`qi 1.7.0`** | `v16` | 上一代 `v1.7.0` 归档包（保留可比对） |
| `qi-toolchain-1.6.2-windows-x64.zip` / 目录 `qi-toolchain-1.6.2-windows-x64/` | **`qi 1.6.2`** | `v16` | 上一代 `v1.6.2` 归档包（保留可比对） |
| `qi-toolchain-1.6.1-windows-x64.zip` / 目录 `qi-toolchain-1.6.1-windows-x64/` | **`qi 1.6.1`** | `v16` | `v1.6.1` 产品化归档包（保留可比对） |

验证命令：

```powershell
.\dist\qi-toolchain-1.9.0-windows-x64\qi.exe --version
# 预期输出: qi 1.9.0 (shared lyi VM, latest artifact v16, reads v10/v11/v12/v13/v14/v15/v16)
```

---

## 2. 历史冻结验收归档（2026-11-14 ~ 2026-11-17，`v0.3.0` 时期）

以下目录与压缩包为早期 `v0.3.0`（`latest artifact v13`，14 条基础 CLI 命令）阶段的历史验收封存产物，**仅作历史审计与回溯用途，不包含 `v0.6–v1.6.1` 新增特性**：

- `config-checker-312` / `329` / `329-r2`（2026-11-14）
- `qi-inspection-379` / `382` / `385` / `394` / `417` / `417-r2` 与 `qi-inspection-windows-acceptance-385/388`（2026-11-14 ~ 11-16，`cli: 0.3.0`）
- `qi-inspection-android-379` .. `431-r2.apk`（2026-11-14 ~ 11-17，Android 巡检演示 APK，16 KiB ELF 对齐静态校验通过）
- `qi-toolchain-431` / `431-r2` / `431-r3`（2026-11-16，`cli: 0.3.0`）
- `qi-language-0.1.0-379/382.vsix`、`qi-cloud-receiver-401.zip`、`qi-language-source-394*.zip`
