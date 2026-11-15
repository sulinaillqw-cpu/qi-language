# V3a受检执行与原Qi工作流验证记录

日期：2026-11-13；需求确认 **266 ready**，同会话英文执行约定检查ready后实施。已完成本轮四项：应用Qi锁补丁并验证原工程、冻结八文件执行接口、实现受检执行与宿主校验、完成指定回归及产品下一依赖登记。精确接口及费用见[V3实施登记](V3_IMPLEMENTATION_REGISTRY.md)。

## 1. 九路径与实际能力

共享F:\lianyi编程语言的VM八个Rust文件，加原Qi Cargo.lock一行；4既有变化、5新增。其余源码、清单和共享锁保持。

| 路径 | 实际行为 |
| --- | --- |
| [checked_value.rs](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs) | scalar_only、固定OptionInt/ResultInt及借用读取、origin、无复制validate_type，增加7个公开方法及各2个kind/error变体；V1既有费用保持 |
| [lib.rs](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs) | 仅新模块和执行/策略/结果/错误导出 |
| [checked_vm.rs](../../../lianyi编程语言/crates/lyi_vm/src/checked_vm.rs)（新增） | VerifiedProgram两入口、独立现有50指令执行、完整宿主预检、调用/返回/Try、缓冲输出，InputLine始终拒绝 |
| [checked_control.rs](../../../lianyi编程语言/crates/lyi_vm/src/checked_control.rs)（新增） | 无Default的新显式策略、累计work/workspace、活跃总帧/槽峰值、旧deadline/cancel复用、失败用量快照 |
| [checked_values.rs](../../../lianyi编程语言/crates/lyi_vm/tests/checked_values.rs) | 原47项保留、增加22项，总69项 |
| [checked_execution.rs](../../../lianyi编程语言/crates/lyi_vm/tests/checked_execution.rs)（新增） | 7项，含44行标量/容器矩阵的字面量与legacy双对照、调用/循环、Try与origin、动态错误与独立stdin子进程拒绝 |
| [host_arguments.rs](../../../lianyi编程语言/crates/lyi_vm/tests/host_arguments.rs)（新增） | 9项，完整拒绝顺序、零复制/零帧快照、同形异ID/foreign、五逻辑策略与整批引用/work/容量预检、Named真实跨调用 |
| [checked_execution_limits.rs](../../../lianyi编程语言/crates/lyi_vm/tests/checked_execution_limits.rs)（新增） | 11项，跨帧累计与N/N−1边界、活跃全局槽、内部文本工作、字符串/输出、递归与协作取消/deadline |
| [原Qi Cargo.lock](../../Cargo.lock) | 仅lyi_vm依赖中加一行lyi_hir；不新增包或版本，不刷新共享锁 |

不接受raw程序或bool凭据，不擦metadata转旧VM。所有宿主参数先不复制地校验类型、schema身份及缓存逻辑策略；整批引用/value work和初始全部帧/容量/VM费用成功后，才copy并提交帧。内部调用移动已有句柄；LoadParam/Local的复制走同一ValueContext，跨帧不重置。Unit无值，成功返回Option<CheckedValue>；错误带用量与Span，不返回部分stdout或值。Try失败丢弃本帧前缀、移动原容器并保留Err origin。

字符串扫描、contains、equals、字符索引/替换、解析、拼接和输出均在动作前计保守内部work；临时字符串容量先计workspace。i64十进制用20字节栈缓冲，字符用4字节。runtime复用原LYI码，新增本地限额/宿主错误没有分配全局诊断编号。StringWithCharAt的旧surrogate错误映射保留。

## 2. 实际编译与测试

Cargo均--locked --offline，只选非游戏的共享bytecode/VM/build和Qi frontend/CLI；构建缓存复用独立的target/verification/v2-build，没有覆盖原交付物。

| 验证 | 实际结果与证据 |
| --- | --- |
| 三生产lib检查 | exit0，[记录](../../target/verification/v3-lib-check.json) |
| 指定共享库及CLI全部目标检查 | exit0，[记录](../../target/verification/v3-check.json)；Named测试增强后已重查 |
| 共享bytecode/VM/build | **229 passed、0 failed**，[JSON](../../target/verification/v3-shared-tests.json)、[日志](../../target/verification/v3-shared-tests.log) |
| 原Qi工作区frontend/CLI | **59 passed、0 failed**，[JSON](../../target/verification/v3-qi-tests.json)、[日志](../../target/verification/v3-qi-tests.log)；使用原清单和原源码，无隔离替代 |
| Named测试增强后host定点复验 | **9 passed、0 failed**，[记录](../../target/verification/v3-host-final-tests.json)，不另加独立测试数 |
| 八Rust文件最终格式 | rustfmt --check exit0，[记录](../../target/verification/v3-format.json) |

本批独立测试合计 **288 passed、0 failed**。共享229由：build单元1+拒绝6；bytecode单元53+preparation34+schema拒绝11；VM单元13（旧12+control边界1）、值69、execution7、host9、新limits11、旧limits9、旧profile拒绝6组成。Qi为前端26+CLI33。新增V3测试 **50**=值22+执行三文件27+control私测1；44行矩阵和50变体覆盖不冒充额外独立测试。

首轮源码编译和共享/原Qi测试均通过。测试owner随后在既有Named测试中增强真实callee传递，故保守地对最终host9项再定点复验并重跑全部目标编译；没有再次跑整个suite或重复累计。静态逐变体核对50个Instruction在新core穷尽，并与测试构造集合一致；InputLine验证拒绝，其余验证运行语义。

## 3. 原锁修复与历史证据

[V2结果](V2_RESULT.md)记录当时原Qi命令exit101且测试未开始，59项来自薄清单原源码验证。该历史日志/记录本轮保持，不能追溯改成当时成功。

本轮明确授权[准备好的补丁](../../target/verification/v2-qi-lock-update.patch)后，先git apply --check，再应用。只增加lyi_vm→lyi_hir依赖行，--locked --offline metadata检查exit0，然后原工作区59项成功；这次可以确认原锁定工作流已修复。没有生成新依赖包、调整版本或使用隔离workspace代替原测试。

## 4. 审阅、计量与保全边界

独立审阅覆盖control的乘法/isize/累加溢出、指令/work提交顺序，以及engine完整宿主预检、全部申请/复制前收费、文本扫描/复制、单context、跨帧槽与Try原容器。root另外完整审阅执行core及关键回归；无剩余实质阻塞。[审阅记录](../../target/verification/v3-review.json)绑定最终九路径身份。

这是协作式预算：内部操作先按有界上界预付，不能把一次指令叫作内部循环预算，也不承诺OS抢占或任意阻塞I/O硬超时。workspace累计请求容量，不退款；宿主构造/普通Clone、新context、schema既有内存、最终Arc递归销毁、allocator额外空间及OOM恢复在边界外。用量测试观察公开计数与拒绝行为，不声称动态观测物理分配或每次Arc操作。

[预检63输入](../../target/verification/v3-preflight.json)与[最终范围/保全记录](../../target/verification/v3-final-checks.json)核对4既有变化、5新增及其他59项源码/清单保持，六项原语言/C1/基线文档、12原产物、10固定证据及V2原锁失败记录保持。历史源基线不刷新，共享既有.gitignore及他人工作保留。没有游戏运行/构建、源码快照、恢复、提交、发布或远程写入。

最终门禁已通过：九路径范围、原产物/证据保全、编译/格式、独立审阅与本地文档检查一致；**49文档、1033链接、0问题**，链接记录路径为target/verification/v3-links.json。

## 5. 与产品完成的距离

本片名义值由宿主构造后可经参数/local/call/return/Pop传递；没有聚合构造/字段/match新指令，也没有Qi表层聚合语法、List、通用容器、系统I/O、codec/reader、业务运行器或配置检查器。产品的34项验收和独立机器验证仍全部未执行。下一真实依赖见[V3b与产品交付链](NEXT_PRODUCT_DEPENDENCY_V3B.md)，不能把288项core/兼容测试称为产品可用性验收。
