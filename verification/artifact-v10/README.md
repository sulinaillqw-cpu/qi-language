# 现有 Qi 与 A0 的 v10 黄金产物验证

这套固定样本在 2026-11-12 经用户授权首次建立，来源是当前已经通过回归的 Qi A0 producer。**它们不是旧编译器留下的历史黄金文件，也不是磁盘产物读入或跨版本 reader 的互操作证据。**

## 执行方法

先按仓库本地流程完成相应构建，并使用已批准的源指纹基线，再运行：

```powershell
Set-Location 'F:\qi语言'
& .\scripts\verify-artifact-v10.ps1 `
    -RustcPath 'C:\Users\Xiao Lin\.cargo\bin\rustc.exe' `
    -CargoPath 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' `
    -BaselinePath 'verification/shared-inputs/baseline-desktop-verified.json'
```

`BaselinePath` 默认就是最终的 `baseline-desktop-verified.json`，缺失即失败。门禁首先调用 [shared-inputs.ps1](../../scripts/shared-inputs.ps1) 的正式 `verify`，只读检查当前完整 Qi 与共享输入是否符合这份获准基线；**不会替用户建立或刷新基线**。首轮候选 `baseline-desktop.json` 保留为历史证据，不因随后启动时点修复而覆盖。它调用 Cargo 的部分仅属于该指纹工具的离线元数据/版本查询，本门禁不运行 Cargo build/test。[本地 CI](../../CI.md) 也强制执行这套门禁。

2026-11-12 最终真实整合 CI 已通过 **24 前端 + 33 CLI + 19 桌面 = 76 项 Rust 测试及本套 6 个黄金样本**。[最终黄金证据](../../target/verification/artifact-v10/run-20261112T090738574Z-8d44dfb251e94324ac2e656d84f26481/result.json)与[完整 CI 日志](../../target/verification/desktop-ci-final.log)分别保留。前后 40 文件源指纹同为 `54C997FF2E9CF19345EF178381F5FAC3D3449CA8BBEA22E5C8D28C9F1E5F1FF0`，共享输入未变，未刷新基线或黄金。

`InitialBaselinePath` 默认选择原样保留的 `verification/shared-inputs/baseline.json`。门禁重新计算初始 38 文件清单总 hash，要求它与固定初始 producer 的来源指纹一致，再对当前清单作双向集合及内容比较。**仅 `qi_gomoku_app/src` 或 `tests` 下的 `.rs` 宿主文件允许修改、增删**；全部共享输入、前端、CLI、根清单/锁、各 crate 清单和 `game.qi` 均须保持一致，新增受保护输入同样拒绝。当前 37 个受保护输入（GUI Rust 宿主以外）完全一致，只有 GUI main 修改和两个 engine 文件新增。旧基线、golden、manifest 与初始 producer 的 seal 均未改变。

脚本要求 `target/debug/deps` 中 qi_frontend、lyi_bytecode、lyi_diagnostics、lyi_hir、lyi_stdlib、lyi_vm **各恰好一个 rlib**。零个、多匹配、源码/清单时间晚于已选 rlib、或 rlib SHA 不符初始 producer 记录都会失败，不凭修改时间挑一个库继续。若输入发生合法变化，应先明确批准新的 producer 基线和验证范围，不能通过删除检查或重新生成黄金文件消除失败。

实际使用 Rustc 将现有共享 `lyi_build/src/lib.rs` 编译到本项目的 `target/verification/artifact-v10/run-*/liblyi_build.rlib`，再编译 [emit.rs](emit.rs)。emitter 的源码 SHA 必须先匹配初始 producer 记录，不能仅采集当前哈希后继续；篡改验证逻辑会在编译前被拒绝。不修改 Qi 产品依赖或相邻工程，不写共享 target。Rustc 版本、参数、实际 rlib 和 writer 源码 SHA 均写入每轮 `result.json`；源指纹在执行前后分别核验。

## 固定样本

| 样本 | 覆盖 | 预期 VM stdout |
| --- | --- | --- |
| minimal | 无语句入口 | 空 |
| int-controlflow | Int、分支、for/continue、while、整数渲染 | `4\n` |
| string-equality | UTF-8 输出、String 相等、大小写区别、负整数渲染 | `界Qi\ntrue\nfalse\n-9\n` |
| cross-file | 按路径排序的两个源码文件，跨文件 String/Int 调用 | `跨文件\n6\n` |
| a0-truth-unicode | Bool 相等/不等完整真值表、空串/中文/大小写不等、嵌套 | `a0 ok\n` |
| a0-order | Bool/String 操作数各求值一次并保持左右顺序，嵌套比较 | `LRtrue\nABtrue\nLRtrue\n` |

真实源码位于 `fixtures/<name>/src/*.qi`，黄金二进制为 `golden/<name>.lybc`，源码和产物预期 SHA-256 与 stdout 记录在 [manifest.json](golden/manifest.json)。[初始 producer](golden/baseline-producer.json)记录本次建立黄金的来源，文件自身的 SHA 由 manifest 固定。

每个样本从相对名称 `src/<file>.qi` 构造 SourceMap，路径排序后从 0 分配 SourceId；绝对工作区路径不进入样本 span。源码必须保留 UTF-8 LF 字节，目录内的 `.gitattributes` 为 Qi 源文件固定 LF、将 lybc 作为二进制，避免检出时换行转换改变定位或哈希。

## 每轮检查什么

1. 在执行 producer 前，核验当前完整源指纹、固定初始来源的严格范围对照、固定样本源码文件集合、所有源码 SHA、黄金 SHA 和初始 producer 来源。
2. 通过真实 Qi `analyze_with_source_function_count → lower_typed_program` 生成并校验内存程序，再用普通 VM 和受限 VM分别运行并断言 stdout。受限探针保留指令/字节限制，禁用 deadline 以排除机器调度造成的非确定性；这不修改 CLI 的固定期限。
3. 使用共享 **`lyi_build::write_artifact`** 写入两个不同的新路径，逐字节比较两次输出及固定黄金。另核对六字节 `LYIBC\0` magic、封装版本 10 和独立的内存版本 1。
4. 再写已有路径必须返回 `ArtifactExists`，原字节不能变化；将内存版本改为不支持的值后，writer 必须报 `BytecodeValidation` 且不创建产物。
5. 执行结束后重新枚举 fixture 的 `.qi` 文件集合，再核验全部实际 rlib、writer/harness、fixture、黄金、manifest、两份输入清单与当前完整源指纹。运行期间即使只新增一个空 `zzz.qi`，也会因集合变化失败。

每次执行只在新的 GUID 目录写日志和产物，不递归删除旧目录，不覆盖固定黄金。在首次 mkdir 及后续写入前逐祖先拒绝 reparse point，不能通过 target 或 verification 的 junction 向项目外写入。通过路径检查后，失败也保存 `result.json`；早期路径检查失败不创建证据目录。成功显示独立证据目录。

`emit.rs` 的最后一个参数支持 `-`，仅供首次授权建立基线时在隔离目录生成候选；正式 PowerShell 门禁始终传固定黄金路径，并在运行前检查其哈希。**正式门禁没有自动刷新、重新封存、跳过基线或接受新黄金的开关。**

## 证据边界

这套 6 个样本与 Rust 回归数量分开统计。它验证当前 writer 的确定字节、校验/拒绝覆盖行为及内存执行，**不会把黄金文件重新读回 BytecodeProgram**：当前共享层没有 artifact reader，因此没有声称验证 v10 reader、v11 迁移或任意外部宿主。

源码指纹证明输入字节，rlib SHA 证明实际编译输入；二者不等于通用的构建供应链证明。当前 producer 关联建立在本次已有 Cargo 构建证据、固定输入指纹和 rlib 哈希之上。未来换工具链、feature/profile、目标平台或源码时应另行记录验证，不能从本机样本推定跨平台或所有未来 producer 兼容。

前轮隔离负例记录包含源码/黄金篡改、黄金缺失、初始 rlib/source 指纹篡改、emitter 篡改、输出祖先 junction，以及两次集合检查之间新增空源码，共 **8 项通过**。当轮指纹篡改例同步调整副本 manifest 的 producer 摘要以触发来源比较；本轮新增固定 seal 保护后，同类副本会先在 seal 比较处被拒绝，不能把历史执行称为已穿透当前新检查。emitter 篡改保持真实初始 producer 记录不变。junction 使用独立伪项目与哨兵目录，断言首次 mkdir 前拒绝且哨兵未变，只删除隔离链接本身。空源码例直接调用正式前后共用的枚举函数，未声称进行了完整程序的并发注入。

这些负例均须拒绝；正式目录保持，不自动重建缺失文件。`-FixtureRoot` 只选择读取的样本集及其 emitter 副本：其中 manifest 与初始 producer 的 SHA 必须先分别等于项目正式目录的固定记录，emitter 仍须匹配初始 producer 中的固定源码 SHA。重封副本 manifest/producer 无法获得新的来源授权；该参数不改变产品源码、输出根目录或来源基线。

本轮[本地 CI 隔离自测](../local-ci/self-test.ps1) **24 项通过、0 失败**：14 项调用正式源范围比较函数，10 项通过正式 CI 和 gate 的隔离副本检查失败传播。后者只对 Cargo test 输出使用桩，metadata/version 仍调用真实 Cargo，不运行真实 Cargo build/test。最新结果为 `target/verification/local-ci/run-c0d6e253b9924e65b2c09f35bb8b213d/result.json`，明确记录 24/33/19 最低数，脚本测试不加入产品 Rust 数量。首轮候选的 **74 项 Rust 测试与 6 个黄金样本**通过记录继续保留；最终启动时点修复后的实测为上文所列 **76+6**。
