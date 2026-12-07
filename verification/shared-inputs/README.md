# 本地共享输入指纹

[`baseline-desktop-verified.json`](baseline-desktop-verified.json) 是 2026-11-12 按本轮明确授权初次记录的最终完整输入身份基线：**40 文件（共享 20、Qi producer 20）**，整体 SHA-256 为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`。最终真实 CI 的前后核验均匹配这份基线，未刷新记录；文件缺失时门禁拒绝执行，不自动建立候选。源指纹记录文件字节，不是源码快照，也不能代替构建和执行结果。`Cargo.lock` 不锁定 path 依赖内容。

共享 20 文件 SHA-256 仍为 `F127F373B6937AC2A9A6C58F93BF9ED26B435F529335E2599EFF8D6AA817B595`。最终整合结果为 **24 前端 + 33 CLI + 19 桌面 = 76 项 Rust 测试，另加 6 个黄金样本**，见[最终 CI 日志](../../target/verification/desktop-ci-final.log)；另行全目标构建通过，无编译警告。

首轮候选 `baseline-desktop.json` **40 文件（共享 20、Qi producer 20）**原样保留，整体 SHA-256 为 `1BE0FEF638E66E02F5506094899010800647F8349BAB36222271C606390EC62A`。该候选通过首轮整合 CI，随后真实 UI 暴露启动阶段提交时点问题，因此修复后的最终来源使用另一个新文件名，不覆盖候选记录。

首个 `baseline.json` **38 文件（共享 20、Qi producer 18）**原样保留，整体 SHA-256 仍为 `E8F02D51874D6C1CFAF3B657204B9A151DAFA7A12206EEA418A1C48E2506B996`，用于固定黄金 producer 的初始来源对照。最终清单与初始清单的 37 个受保护输入（GUI Rust 宿主以外）完全相同；当前只改变 GUI `main.rs`，新增 `engine.rs` 与 `engine/tests.rs`。当前基线没有覆盖旧基线，也没有重封旧黄金或 producer。

在 Qi 根目录执行：

```powershell
& .\scripts\shared-inputs.ps1 verify `
    -BaselinePath 'verification/shared-inputs/baseline-desktop-verified.json' `
    -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' `
    -RustcPath 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe'
& .\verification\shared-inputs\self-test.ps1
```

`verify` 比较当前清单与明确选择的既存基线，输出独立的共享、Qi producer 和整体 SHA-256；修改、新增、删除、缺失引用、输入漂移或工具链不同均失败。命令在前后独立遍历并重新取指纹，不会刷新基线。此独立工具省略 `BaselinePath` 时仍选择旧 `baseline.json`，当前源码应使用上面的显式命令；旧基线核验拒绝桌面变更是预期行为。

[本地 CI](../../CI.md)、[黄金门禁](../artifact-v10/README.md)及规则测量工具均默认显式选择 `baseline-desktop-verified.json`，执行前后强制调用 `verify`；基线缺失或任一核验失败都使该轮失败。黄金门禁另外将当前清单与固定初始来源作双向集合及内容比较，仅允许 GUI `src/tests` 下的 `.rs` 宿主差异，全部共享、前端、CLI、清单、锁与 `game.qi` 保持严格一致。不能把新的源身份直接配给旧二进制结果。

`record` 拒绝覆盖任何既存文件。CI 和黄金门禁不会执行 `record`。只有明确批准新候选输入后，才可用一个尚不存在的新路径记录，保留旧基线，例如：

```powershell
& .\scripts\shared-inputs.ps1 record -BaselinePath 'verification/shared-inputs/candidate-approved.json'
& .\scripts\shared-inputs.ps1 verify -BaselinePath 'verification/shared-inputs/candidate-approved.json'
```

脚本也接受 `-ProjectRoot`、`-SharedRoot`、`-CargoPath`、`-RustcPath`，用于明确选择的本地布局和隔离 fixture。参数不改变产品 Cargo 清单、锁文件或真实共享源码。

## 清单边界

- 使用两个工作区的 `cargo metadata --no-deps --offline --locked` 及其 `dependencies.path` 递归确定本地依赖。保守合并所有清单特性、目标及 dev/build 依赖，不从激活特性猜测漏掉本地输入。没有执行 Cargo build/test，也不下载注册表包。
- Qi workspace 成员作为 producer 身份单独记录；共享闭包显式包含 `lyi_diagnostics`、`lyi_stdlib`、`lyi_hir`、`lyi_bytecode`、`lyi_vm`，以及本轮黄金 writer 使用的 `lyi_build`。两边根 Cargo.toml、Cargo.lock、存在的 rust-toolchain 文件均纳入。
- 每个闭包 crate 保守纳入全部 `.rs`、Cargo.toml、`src` 资源和声明的 target 源。它包含部分未参与当前 profile 编译的 Rust 文件，避免把新增未跟踪源码静默漏掉；target、`.git` 和根无关文档不作为源码清单。
- 额外跟随字面量 `include!` / `include_str!` / `include_bytes!`、`#[path = "..."]` 与外部 `mod`。实际引用的未跟踪文件照常纳入；引用缺失即拒绝。
- reparse point、越出两个声明工作区的本地依赖/引用、无法枚举的动态 include 或 path 属性均拒绝。新 build script 会先被识别，再要求独立审查外部输入策略；当前闭包没有 build script，不会仅散列 build.rs 就宣称涵盖任意生成器输入。
- 文件按 group 和相对路径作 ordinal 排序，逐文件 SHA-256 后，对 UTF-8/LF 清单计算总 hash。HEAD、dirty 状态摘要、Rust/Cargo 版本和 OS/架构作为来源记录；无关 Git 文档变更不会自动改变源码清单。

源码身份与二进制来源是两个检查面：即使 `verify` 通过，旧 rlib 也不能因此自动视为由这些源码构建。测量和黄金工具另外校验其实际消费 rlib、harness、writer 和样本的身份。本工具没有完整枚举 Windows SDK、注册表 crate 缓存、任意宿主配置或外部编译器输入，不能宣称一份 hash 已足够重现整个本机工具链。

## 隔离自测

指纹工具建立轮的 **14 项通过、0 失败**：未变输入与未跟踪 include；源码修改、增加、删除；include 删除/修改；缺失 mod；新增 build script 拒绝；前后采样漂移；越界 include；动态 include；reparse point；record 不覆盖；verify 不刷新。

这些是验证脚本测试，**不计入 Qi 的 Rust 回归数量**。自测仅修改 `target/verification/shared-inputs/fixture-*`，保留 fixture 供审查；创建的 junction 只删除链接本身，不递归进入链接目标。脚本用独占文件句柄加锁，锁竞争立即失败。

建立轮原始输出位于 `target/verification/shared-inputs/self-test-result.json`；当轮初始记录和核验输出分别为 `record-result.json` 与 `verify-result.json`。后续核验按各轮日志单独保存，基线与结果均只记录文件路径、摘要和非密钥工具链信息。

本轮另有[本地 CI 隔离自测](../local-ci/self-test.ps1) **24 项通过、0 失败**，覆盖固定初始来源范围、正式 CI 的失败传播、零/不足数、源码漂移和黄金失败。它与上述 14 项分别记录，不计入 76 项产品 Rust 测试。
