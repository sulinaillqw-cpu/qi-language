# 共享 lyi 的本地版本与兼容验证规则

日期：2026-11-12。源指纹和 v10 黄金验证已接入本地 CI，桌面接入使用另存的新源基线；**不改变当前 path 依赖、Cargo 清单、锁文件或相邻共享工程**，不安装 hooks、不要求云端。未来升级按本文准备可核对候选，再在明确范围内采用。

## 1. 版本的三种含义

| 标识 | 当前核对结果 | 能证明什么 |
| --- | --- | --- |
| 共享源码身份 | Git HEAD `d01b37acebf40918f3afff1bf5f6bad3788ffca1` 加实际消费源文件指纹 | 确定本地编译输入；HEAD 单独不能覆盖未提交内容 |
| 内存字节码模型 | `BYTECODE_VERSION = 1` | [BytecodeProgram::validate](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L141)和 VM 执行接受的内部模型版本 |
| 磁盘产物封装 | `ARTIFACT_FORMAT_VERSION = 10`，magic 为 `LYIBC\0` 的六个字节 | [lyi_build](../lianyi编程语言/crates/lyi_build/src/lib.rs#L23)写入的 envelope 和指令编码布局 |

crate 的 `0.1.0`、Qi `0.3.0`、内部版本 1 与 envelope 10 都不等于源内容身份；它们相同也可能存在 Rust API、语义或资源计费变化。不能把 envelope v11 当作将来的内部版本 11。

Qi 的三个 [Cargo 清单](crates/qi_cli/Cargo.toml)通过同级 `lianyi编程语言/crates/...` 取本地路径。**Cargo.lock 与 `--locked` 不会锁住所读 path 源码的字节**，相邻目录改动仍会进入下一次构建。lock 保留注册表依赖解析，不能用它替代共享源版本记录。

## 2. 当前观察与基线规则

2026-11-12 只读观察：Qi HEAD 为 `c3ac8b1ab0dcd1cafcbd7fc0cd245c3bf599813f`，工作区包含本轮与此前尚未提交的更改；共享工程有其他并发工作，当前唯一 tracked diff 为 `.gitignore`，另有未跟踪文档/目录。本轮没有修改或清理这些内容。此观察不是“两个干净提交可以重现全部成果”的证明。

当前 Qi Cargo.lock SHA-256 为 `57DFE4DFD2551FDDF2CB187B2AB420DC04CBC7E0B077C8C388502CA9DF254B39`；共享 Cargo.lock 为 `AB25F3DC15ABCF03ECAF5FF073ED2CDAF9A4B1774FBBA0B698AD466FDFB4B487`。本机核对工具链是 rustc/cargo 1.95.0；这不证明各 crate 声明的最低 Rust 版本已经验证。

本轮已建立的基线及未来升级候选，记录至少包含：

1. Qi 与共享的完整 HEAD、工作区状态摘要，以及允许的未提交变化；不自动 stash、reset、checkout 或提交。
2. 实际消费的共享 `lyi_diagnostics`、`lyi_hir`、`lyi_bytecode`、`lyi_vm`、`lyi_stdlib` 源码、清单、构建脚本与 include 资源的路径和 SHA-256；若验证磁盘编码，再纳入 `lyi_build`。同时记录两工作区根 Cargo.toml 和 Cargo.lock。
3. 对文件清单排序后计算整体清单指纹；重复读取或构建结束时再次核对。期间消费文件变化，整轮结果标记为输入漂移，不能提升为新基线。target、缓存和无关文档不算编译输入，确被 include 的文件不能因未跟踪而漏掉。
4. Rust/Cargo 版本、Windows/目标架构、构建特性与 profile、命令、退出码、实际测试数及日志。只记确实运行的平台，不从本机结果推断跨平台支持。
5. 需要长期重现时，将已明确选择的源码提交或可核验本地快照与上述指纹一并保留；不在并发开发目录偷偷切换版本。当前目录布局保持，不把“建议固定提交”描述为已经改成 Git 依赖。

首个 [消费源清单](verification/shared-inputs/README.md)保留为 baseline.json：38 个文件（共享 20、Qi producer 18），整体 SHA-256 为 `E8F02D51874D6C1CFAF3B657204B9A151DAFA7A12206EEA418A1C48E2506B996`。工具的 14 项隔离自测保留原时点，验证修改/新增/删除、引用与漂移拒绝，verify 不刷新基线、record 不覆盖。

确认版本 128 授权桌面宿主改动后，先另存 [baseline-desktop.json](verification/shared-inputs/baseline-desktop.json)：40 文件（共享 20、Qi 20），整体 SHA-256 为 `1BE0FEF638E66E02F5506094899010800647F8349BAB36222271C606390EC62A`。它保留首个候选时点；随后实际窗口发现首帧绘制消耗初始化期限，修复后再另存最终 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，整体 SHA-256 为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`，仍为 40 文件。双向比较确认 37 个非 GUI 输入全部一致，仅 main.rs 改变、engine.rs 和 engine/tests.rs 新增；共享摘要保持。两次均为新路径初次记录，没有覆盖旧基线。清单仍覆盖根清单/锁文件、本地依赖闭包与明确引用资源；指纹工具自身只用离线元数据，不运行 Cargo build/test。

这份清单记录当前输入身份，**没有建立不可变源码快照**，也不证明任意已有 rlib 已由这些源码构建；实际二进制来源须另外核验。Windows SDK、注册表缓存及全部宿主输入未完整封存，因此不能仅凭此清单承诺整机可重现。

## 3. 升级的四个检查面

| 检查面 | 必须核对的内容 |
| --- | --- |
| Rust API / HIR | TypedProgram 身份表和校验、函数/模块归属、类型与运算契约、降级映射、源码 span；编译通过以外还要验证既有语义 |
| VM 与宿主 | 参数和返回值、调用深度、整数错误、输入/输出、code/span；限额的计数、deadline/token 生命周期和 UTF-8 大小边界 |
| 磁盘编码 | 固定 opcode 含义、字段宽度/字节序、版本拒绝、确定性与旧黄金样本；不能因 VM 能跑内存程序就推定文件互操作通过 |
| Qi / 桌面行为 | 既有类型、D05 for、D06 装载、源函数计数、普通/受限 CLI；共享语义影响 GUI 时另验落子/胜负/重开与后端条件 |

A0 的 Bool `==`/`!=` 和 String `!=` 使用已有函数调用、条件跳转和 StringEquals，不要求新增 opcode 或升级 envelope。但内部 helper 仍增加函数表、帧和指令费用；须检查错误位置、确定性及已有源码的函数身份，不能用“格式号没变”代替回归。

已采纳的 C0 契约要求未来 DataCore 使用新的 envelope 契约，并保留旧格式读入边界。版本 141 已采纳 [C1 九项设计决定](DATACORE_C1_DECISIONS.md)，后续按[登记与实施切片](DATACORE_C1_IMPLEMENTATION_PLAN.md)推进；本轮未改共享实现。**具体号码、C1 读写接口尚未实施或登记**；[C1 详细设计](DATACORE_C1_DESIGN.md)中的 v11、内部版本 2、52–56 和资源上限数值仍是候选，设计确认不自动分配它们。详见 [DATACORE_C0.md](DATACORE_C0.md)。

## 4. 当前能力与未来读写矩阵

已核对 `lyi_build` 目前公开的是 `write_artifact`，没有产物读入/解码器；Qi CLI 只有 new/check/run，没有 build/pack/产物运行子命令。Vm 接收内存 BytecodeProgram，**不会把磁盘 envelope 当成输入**。因此下表将当前可查事实与未来应验要求分开。

| 生产者/输入 | 消费者 | 当前事实或未来验收要求 |
| --- | --- | --- |
| 当前内部版本 1 的有效 BytecodeProgram | 当前 validate / VM | 当前支持；无效入口、参数、索引、分支等仍须拒绝或按既有运行错误失败 |
| 内部版本不为 1 的 BytecodeProgram | 当前 validate / VM | 当前拒绝；VM 报 `LYI5001`，不得因 envelope 的版本相同而放行 |
| 当前有效内存程序 | 当前 write_artifact | 当前写 v10，先结构校验且拒绝覆盖；旧 opcode 不重编号 |
| 现有语法或 A0 程序 | 将来 DataCore 写入器 | 已采纳 C0 的旧格式边界要求：保留纯现有值/指令的 v10 编码路径，实施时验证；不能声称当前 writer 已支持多版本选择 |
| v10 磁盘文件 | 将来新读入器 | 保留明确 v10 解码和校验路径，形成真实文件测试；当前无 reader，未验证互操作 |
| 新 DataCore envelope | 将来支持新格式的读入器 | 检查新类型表、载荷和指令后转为明确内部模型；需 C1 设计与测试 |
| 新 DataCore envelope | 仅支持 v10 的未来/外部旧 reader | 版本入口拒绝，不能静默忽略新类型表或猜 opcode；外部工具须有实际测试，不能假称本仓库已有旧 reader |
| 截断、错误长度/索引/opcode/版本的磁盘文件 | 将来 reader | 明确拒绝且有资源边界；当前结构 validator 不代替字节流解码验证 |

[结构校验](../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L136)不证明合流栈高或类型一致，VM 的运行时检查也不构成对任意磁盘输入的完整解析器。没有 reader 的当前阶段，将相应互操作格标为“未具备/未验”，不能用只检查文件头代替读取执行。

## 5. 黄金样本与确定性

已建立 [v10 黄金验证](verification/artifact-v10/README.md)：六套固定样本包含最小 main、Int 运算/分支/循环、String 相等与输出、跨文件调用、完整 Bool 真值表/Unicode 不等，以及操作数顺序与嵌套 helper。源文本、排序、相对路径 SourceId/字节 span、实际 rlib/工具身份和产物 SHA 均固定记录。

旧源码在相同输入条件下的旧 opcode 编码、函数表与 span 应与批准的黄金字节逐一相同；重复构建写入两个不同的新路径，字节必须相同。`write_artifact` 拒绝覆盖已有路径，不能通过覆盖基准来“修绿”。源码或来源标识变化造成的预期差异，应先解释并显式批准新的基准。

黄金基线首次来自当前 A0 producer，**不是旧编译器的历史产物**。独立 Rust harness 调用 analyze → lower → write_artifact，每个样本核验普通/受限内存执行、两处新路径输出与固定黄金逐字节一致、内存模型版本 1 与磁盘 envelope 10 的分别核验、拒绝覆盖及无效内存模型拒绝。v10 文件头只有 envelope 版本，不另写入内部模型版本。所有样本通过；工具还检查运行前后源指纹、rlib、harness、fixture 集合与黄金身份。正式核验没有刷新黄金或绕过基线的开关。

桌面接入后，正式黄金工具先验证新的完整源基线，再将旧基线清单规范重算并锚定固定初始 producer。仅 GUI crate 的 src/tests 下 `.rs` 宿主文件可与旧清单不同；game.qi、全部根/清单/锁、CLI、frontend 和 shared 的文件集合、长度、SHA 都须相同。实际 rlib、emitter、黄金和初始 provenance 的固定摘要继续核验；fixture 副本的 manifest/producer 也必须匹配主目录批准文件，不能通过自行重封引入新成功基准。

Qi 产品仍未依赖 lyi_build，也没有 qi build 命令。脚本将现有 writer 和 harness 编译到 Qi 的独立 target 验证目录，不修改产品依赖或共享工程。源码/黄金/来源记录篡改、缺失与输出路径越界等隔离负例见工具说明。

[现有写入测试](../lianyi编程语言/crates/lyi_build/src/lib.rs#L384)检查 v10 头和拒绝覆盖，不能将其称为覆盖全部 opcode 的黄金样本套件。格式互操作还需真正的 reader 和旧/新工具版本参与；当前没有这些证据。

## 6. 本地升级步骤与命令

1. 在不覆盖并发工作的前提下准备基线与候选输入，填写下一节记录；明确候选涉及哪些共享文件/API/语义/格式。
2. 对照第三节做差异评估；任何新值类型、新 opcode 或 envelope 变更，先完成独立协议设计，不隐含在一次常规依赖升级中。
3. 在所选候选布局中使用 `--locked` 运行 Qi 回归与全目标构建，再运行受影响共享测试。清单或锁文件需要变更时单列原因和差异，不能让常规验证自动升级依赖。
4. 若影响 GUI，按实际后端条件做桌面验证；若影响编码，执行已建立的黄金样本和真实可用读写矩阵，缺少 reader 的格继续标未验。
5. 复核输入指纹未漂移、旧基线仍可恢复、所有失败已解释，再将完整候选记录提升为日后开发基线。失败时保留日志和旧快照，不能 reset/stash 别人的工作来回滚。

修复首帧初始化后，最终整合本地 CI 通过前后完整指纹、24 前端 + 33 CLI + 19 桌面 = 76 个真实 Rust 测试及 6 套黄金；首个候选的 74 项结果保留历史时点。源指纹核验不会重建基线。可单独运行最终基线与黄金：

```powershell
& .\scripts\shared-inputs.ps1 verify -BaselinePath 'verification/shared-inputs/baseline-desktop-verified.json'
& .\scripts\verify-artifact-v10.ps1 -RustcPath 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe' -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
```

未来升级涉及实现变化时，按受影响面使用以下入口；本轮重跑 Qi CI 和全目标构建，共享独立 Cargo 测试仍保留前次时点。`cargo` 不在 PATH 时使用实际安装路径。

```powershell
Set-Location 'F:\qi语言'
& .\scripts\ci.ps1 -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build --workspace --all-targets --locked
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --manifest-path '..\lianyi编程语言\Cargo.toml' -p lyi_diagnostics -p lyi_hir -p lyi_bytecode -p lyi_vm -p lyi_stdlib -p lyi_build --locked
```

本地入口的最低数与实际结果以 [scripts/ci.ps1](scripts/ci.ps1)、[CI.md](CI.md)和最新[检查报告](CHECK_REPORT.md)为准，独立探针不混入 Cargo 测试数。仅文档变动不要求反复执行所有测试；升级检查须依据实际受影响面，成功后没有新变化则不重复整套构建。无需配置 remote、云端变量、访问凭据或自动 Git 检查。

## 7. 候选升级记录模板

```text
候选编号 / 日期 / 操作者：
范围与升级原因：
Qi HEAD / 允许的工作区更改：
共享旧 HEAD / 新 HEAD / 各自允许的工作区更改：
消费源文件清单位置 / 旧指纹 / 新指纹：
两工作区 Cargo.toml、Cargo.lock 指纹与变更理由：
工具链 / OS / target / profile / features：
Rust API、语义、内部字节码版本、envelope 各自差异：
A0 helper / bounded / D05-D06 / GUI 影响：
命令、退出码、实际测试数、日志路径：
黄金样本结果 / 读写矩阵结果 / 未具备格：
GUI 后端与交互结果（未运行则写未验）：
构建前后消费输入一致性：
旧基线恢复路径（不覆盖并发工作）：
已知限制 / 尚未解决的失败：
采用决定与日期 / 新基线引用：
```

记录文件不包含密钥值；遇到访问配置只记键名与是否具备。本文不代表已经采用新的共享提交，不承诺未来任意升级兼容；已验证的当前 writer 黄金字节不代替待实现的 reader、跨版本读取或 GUI 接入证据。

