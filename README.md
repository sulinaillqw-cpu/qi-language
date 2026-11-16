# Qi Language

需求431已实现Windows工具链、语义引用与跨文件重命名、签名密钥自动轮换及撤销，以及自动托管Android16阶段。Windows r3与扩展0.1.432已完成真实VSCode安装升级、编辑与关闭验收，最终本地及托管核心CI均401项通过，扩展协议4项通过。Android托管16阶段成功，原始制品与平台范围保存在交付报告。下载[431-r3 Windows工具链](dist/qi-toolchain-431-r3.zip)和[431-r2 Android APK](dist/qi-inspection-android-431-r2.apk)，原始证据见[431交付结果](docs/CONTINUATION_431_RESULTS.md)。

需求424已完成私有源码同步及真实Actions、异步编辑分析、远程签名包下载与恢复、新Android APK和模拟器16阶段验收。本地及托管核心CI七Qi包378项、共享VM15项、扩展协议2项通过。交付和范围见[424结果](docs/CONTINUATION_424_RESULTS.md)，新APK见[424-r3](dist/qi-inspection-android-424-r3.apk)。

需求417已完成新版Windows便携包、巡检删除、精确编辑器跳转和版本锁定/离线包管理。本地CI七Qi包366项及共享VM15项通过，最终发行包实际巡检窗口30个阶段通过。下载[417-r2 Windows包](dist/qi-inspection-417-r2.zip)，结果见[417交付报告](docs/CONTINUATION_417_RESULTS.md)及[417剩余缺口](docs/STABLE_RELEASE_GAPS_417.md)。

需求408已修复备注规则容量并校准巡检产品profile，私有仓库真实云端CI通过七包342项及共享VM15项验收。用户已取消独立云电脑验收。完整结果见[408报告](docs/CONTINUATION_408_RESULTS.md)和[408缺口清单](docs/STABLE_RELEASE_GAPS_408.md)。需求401已完成历史v1数据接收与备份恢复、执行控制矩阵及默认容量验收，详见[401验收报告](docs/CONTINUATION_401_RESULTS.md)。

Qi 使用 `.qi` 源文件，拥有独立语法前端，并复用相邻 Lianyi 工程的受检字节码与虚拟机。394源码交付、托管CI接入和Java系统I/O诊断保留为历史阶段，见[394结果](docs/CONTINUATION_394_RESULTS.md)。CI、兼容政策和SQLite恢复基线见[需求391结果](docs/CONTINUATION_391_RESULTS.md)；独立Windows云电脑的历史验收见[需求385结果](docs/CONTINUATION_385_RESULTS.md)，语言选型比较见[需求388结果](docs/CONTINUATION_388_RESULTS.md)。

实际平台验收覆盖Windows和Android API35 x86_64模拟器。macOS还需补齐应用运行器的本地I/O与工件绑定后端并完成构建运行验收，iPhone与iPad需要原生宿主桥接及Xcode构建验收。苹果平台的具体缺口见[431交付结果](docs/CONTINUATION_431_RESULTS.md)。

- [CI入口、七包数量和平台运行条件](CI.md)
- [版本兼容、升级与回滚政策](docs/RELEASE_COMPATIBILITY_391.md)
- [Java首轮耗时诊断](verification/inspection-records/comparisons/JAVA_LATENCY_391.md)
- [394 Java系统I/O观测](verification/inspection-records/comparisons/java-system-io/JAVA_SYSTEM_IO_394.md)
- [394候选包与接收入口](verification/releases/394/README.md)
- [394交付、源码接收与真实托管CI结果](docs/CONTINUATION_394_RESULTS.md)
- [SQLite强杀、WAL保全和CommitUnknown恢复](docs/inspection-records/STORAGE_RECOVERY_391.md)

- [Qi 与 C、Rust、Go、Java、C#/.NET 的选择对照](docs/LANGUAGE_COMPARISON_388.md)
- [距离稳定发布的剩余缺口与验收条件](docs/STABLE_RELEASE_GAPS_388.md)

- 语言提供 module/import、本地 path 依赖、struct/enum、List/Map、泛型、局部值捕获闭包、有限 Float、短路逻辑与结构相等。具体类型、复杂度和边界见[语言参考](docs/language-reference/REFERENCE.md)。
- 工具提供 new、check、run、build、run-artifact、test、fmt、pack、LSP 与 DAP。安装、项目布局和使用方法见[工具指南](docs/language-toolchain/README.md)。
- qi_host_sdk 提供可复用编译与受检调用，以及文件、时间、严格 JSON、HTTP 和 SQLite 服务。Application 程序可使用有类型的系统服务结果。见[SDK](docs/host-sdk/README.md)与[Float/v12](docs/host-sdk/FLOAT_V12.md)。
- qi_std 0.1.0 提供可导入的 List 与 Unicode 文本工具，并附本地依赖消费者。见[本地库](libraries/qi_std/README.md)与[教程](docs/language-reference/TUTORIAL.md)。
- 巡检记录应用共用 Qi 业务源码、SQLite 会话核心和交换协议，提供 Windows 桌面与 Android 工程。当前交付与真实验证记录见[实施总表](docs/LANGUAGE_MATURITY_PLAN.md)。

## v0.3 历史阶段记录

> Qi Language（Qi 语言）的目标是面向桌面与移动端的高级语言。
> 当前 v0.3 已有 `new -> check -> run` 共享 VM 链路，可表达计算、文本处理和小型规则程序；
> 通用数据结构、文件接口与独立软件分发仍需建设，目标定位不代表这些能力已经可用。
> 当前行为见 [v0.3 规格](SPEC.md)，实际能力与源码依据见[能力审查](QI_CAPABILITY_AUDIT.md)。

本轮设计登记（需求 **301 ready**）：已采纳List V1推荐设计与报告预检B，完成[16现有加12新增测试的实施登记](docs/config-checker/LIST_V1_IMPLEMENTATION_REGISTRY.md)、[精确文件授权/argv与预检](docs/config-checker/LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)、[累计资源预算](docs/config-checker/LIST_V1_RESOURCE_BUDGET.md)。新API细节与实验额度为工程建议；本轮未实施源码，34项产品验收未执行。[示例命令](docs/config-checker/QI_AGGREGATE_QUICKSTART.md)和418项测试属于此前验证，未为本次文稿重跑。下一步顺序见[依赖表](docs/config-checker/POST_V3B_DELIVERY_ORDER.md)。

最近源码交付（需求确认 **277 ready**）：已按[V3b十九路径登记](docs/config-checker/V3B_IMPLEMENTATION_REGISTRY.md)接通真实 `.qi` 的 struct/enum、具名构造、字段读取与穷尽语句 match，带 schema 的原CLI进入受限 lowerer→preparation→checked VM。共享348项与原Qi工程70项共 **418项独立测试通过、0失败**，其中本片新增50项；真实[源码示例](target/verification/v3b-source-demo/src/main.qi)经check及两种run均成功，输出5。精确能力、费用、失败修正及保全证据见[V3b结果](docs/config-checker/V3B_RESULT.md)与[最终核验](target/verification/v3b-final-checks.json)。原标量路径保留，清单和锁未改；List、系统I/O、通用runner、codec/reader、完整C1与配置检查器尚待交付，[34项产品验收](PRACTICAL_TOOL_ACCEPTANCE.md)及独立机器验收仍未执行。下文游戏和既往测试保留历史时点，本轮未运行或构建游戏。

## ⚠️ 重建沿革（2026-10-31）

原工作空间（2026-09 建）在 10 月的磁盘清理中遗失且未进回收站。本仓库依据会话记录重建：
架构与 crate 划分沿用历史记录，金语言共享层按 v10 契约重建。2026-11-12 的规格恢复以
当前实现、测试和用户确认的 D01–D06 为准，不声称逐字恢复原规格。git 历史从重建基线重新开始。

历史阶段已实现可选的 `qi run --bounded`、String/Bool相等比较及桌面受限执行。DataCore C0八项契约和C1九项设计决定已确认；最新聚合源码扩展见[V3b结果](docs/config-checker/V3B_RESULT.md)，根v0.3规格保留原历史版本。新reader与产品交付仍待建设。

## 架构：Kotlin 之于 JVM

Qi 拥有自己独立的语法前端；**字节码与虚拟机直接复用金语言（Jin Language / lyi）**：

```text
src/*.qi ──> qi_frontend（词法/语法/语义，QI#### 诊断）
              │
              ▼ 降级为
        lyi_hir::TypedProgram（共享 Typed IR）
              │
              ├─ 标量工程：lower_typed_program → 原 VM
              │
              └─ 含 schema：受限 typed lowerer → preparation
                                     │
                                     ▼ VerifiedProgram
                                  checked VM
```

Qi 复用共享 VM 能力；共享层升级仍需验证兼容性。Qi 前端独立维护，不修改金语言源文件。

## 快速开始（当前 Windows 开发机）

```powershell
# 从仓库根目录开始
Set-Location 'F:\qi语言'

# 构建 qi CLI（需 F:\lianyi编程语言 存在——路径依赖）
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build -p qi_cli --locked

# 检查并运行仓库自带的 demo（该目录已存在，无需再次 new）
Set-Location .\demo
& ..\target\debug\qi.exe check
& ..\target\debug\qi.exe run
```

预期输出：

```text
Hello, Qi!
1..10 sum = 55
countdown: ---go
```

需要创建新项目时，在仓库根目录执行 `& .\target\debug\qi.exe new my_first_qi`，
并选择尚不存在的目录名；`new` 会拒绝覆盖已有目录。

## 可选受限执行

对不需要控制台输入的项目，可使用：

```powershell
Set-Location 'F:\qi语言\demo'
& ..\target\debug\qi.exe run --bounded
```

每次执行限制为 100,000 条指令、1,000 ms 期限，以及各 65,536 UTF-8 字节的 VM 输出缓冲和单字符串。
`read_line` 会在读取前报 `LYI5024`；超限时退出 1，在 stderr 显示错误码和可得源位置，不打印失败运行的输出缓冲。
成功输出与普通 `run` 相同，保留 CLI 原有的额外末尾换行，该换行不计入 VM 缓冲限额。
普通 `run` 保留交互输入。限制从编译完成后的执行阶段开始，逐指令检查；当前没有可调限额参数。

## 构建与回归测试

在仓库根目录运行：

```powershell
Set-Location 'F:\qi语言'
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build --workspace --all-targets --locked
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --workspace --locked
```

回归测试覆盖 Qi 前端诊断和 CLI 的 `new -> check -> run` 共享 VM 链路。
当前测试数量、运行结果和桌面交互检查证据见 [检查报告](CHECK_REPORT.md)。
这里的 `cargo test` 运行 Rust 测试；Qi CLI 尚无 `test` 子命令。

本地持续验证使用 `scripts/ci.ps1`，运行前端、CLI 与桌面回归目标，检查实际执行数量，并在验证前后核对完整输入指纹、运行固定 v10 黄金验证；
无需云端仓库即可使用，调用方法和本地依赖布局见 [检查说明](CI.md)。

## qi v0.3 语言面

- 无分号、`fun` 关键字、`let` 类型固定且可赋值、函数参数不可变、`if/else`、
  `while` 循环、`for i in a..b` 区间循环、`break`/`continue`、`return <值>`。
- 类型：`String`、`Bool`、`Int`（i64 检查运算）。
- **递归**：直接/互递归可用（返回类型无法推断时要求 `->` 标注）。
- **`+` 双语义**：`Int + Int` 检查加法；`String + String` 自动拼接。
- **相等与不等**：String 与 Bool 均支持同类型 `==` / `!=`，左右各求值一次；不提供 String/Bool 排序或隐式转换。
- 共享预导入：`print`、`println`、`assert`、字符串四件套、v9/v10 字符与解析
  操作（`string_length`/`string_char_at`/`string_from_char`/`string_with_char_at`/
  `int_from_string`/`int_to_string`/`string_equals`）、控制台输入 `read_line`。
- 诊断：`QI3xxx` 词法/语法、`QI4xxx` 语义；错误码与源位置保持兼容，文案不逐字承诺。普通运行期错误保留共享 VM 的 Debug 文本；受限运行使用错误码与可得源位置，详见规格。

## 比较运算示例

三种新增比较可直接用于普通或受限运行：

```qi
fun main() {
    println(false == false)
    println(true != false)
    println("界" != "文")
}
```

上述程序输出三行 `true`，`qi check` 只报告一个源码函数；编译器内部辅助函数不计入该数量。

## 五子棋（里程碑程序）

根目录 `F:\qi语言\五子棋.exe` 已于版本 141 更新为本机 release，可双击运行。桌面源码在 `crates/qi_gomoku_app/`，9×9 棋盘由 Rust 提供窗口与输入，纯 Qi 的 `game.qi` 提供规则。需要开发构建时使用：

```powershell
Set-Location 'F:\qi语言'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build -p qi_gomoku_app --bin qi_gomoku --locked
& .\target\debug\qi_gomoku.exe
```

启动编译一次 Qi 规则并保留源码定位；初始化、落子和重开在单 worker 上通过 `Vm::run_function_with_limits` 执行。各阶段预算为 `cell_empty` 5,000、`place` 5,000、`won` 85,000、`next_player` 5,000、`initial_board` 10,000；每个动作从接受起共用 100 ms 绝对期限和取消 token，单字符串最多 4,096 UTF-8 字节，VM 输出缓冲为 0 字节。

先绘制安全占位帧，下一实际 UI 帧接受自动初始化。初始化待接受和处理中禁止继续落子，允许“取消”、重新开局和关闭。所有阶段的返回值与棋盘通过检查后，整个棋盘、当前玩家、胜者、步数和最后落子位置一次提交；失败、取消、超期和迟到回执保持最后已提交状态。规则错误保留实际 VM 错误码和可得源码位置。实现见 [engine.rs](crates/qi_gomoku_app/src/engine.rs#L153)、[UI](crates/qi_gomoku_app/src/main.rs#L243) 和[桌面执行约定](DESKTOP_BOUNDED_PLAN.md)。

版本 141 的[本机交付记录](verification/releases/20261112T093554Z-6e6a2907/delivery.json)保存了新版和旧版备份身份。默认后端已实测启动、中心黑子与正常关闭；[真实窗口压力](verification/releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)通过 20 次取消、40 个重开输入和 8 次关闭，其中 4 次观察到处理中再关闭。取消用仅针对命名 VM worker 的短暂停顿注入，再对实际 HWND 输入并核对错误文字区域和 81 格空盘像素。没有 GUI 源码修复；旧 PID 78144 缺退出码，提前消失原因仍未明，不宣称已修复或跨平台稳定。

最后一次[功能补验](verification/releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)逐步确认 5 枚首行黑子与 4 枚次行白子，0 重试；黑五连胜、终局空格落子拒绝、胜局重开后 81 格空盘均通过，两个窗口正常关闭 exit 0。补验独立记录，不混入上述压力计数。

控制台版在 `gomoku/`：双人轮流输入行列坐标，约 190 行纯 qi。

## v0.3 边界（诚实声明）

- 无裸 `return`、无可写的 Option/Result 类型标注与 `try`（`OptionInt`/`ResultInt` 可通过共享
  预导入函数可用）。
- Qi 无 struct/enum/match；共享切片已推进至 V3a，完整 C1–C3 尚未完成。
- 无 `fmt`、`test`、`build`、`pack`、`explain`（阶梯 P6）。
- 普通 `run` 可持续执行 `while true { }`；显式 `run --bounded` 会在指令预算或期限到达时终止。
- 仅 Windows 开发机验证；无 Linux、无移动端、无干净机器证据。
- 不宣称"万物通用"或"已支持 AI 开发"——那是阶梯 P7 的目标，不是现状。

## 命名空间

正式名 **Qi Language**；技术命名空间 `qi` CLI、`qi_*` crate、`.qi` 扩展名、`qi.toml` 清单，
与金语言的 `lyi` 家族严格分离、互不迁移。

## 相关文档

- [配置检查器产品规格](docs/config-checker/SPEC.md)：已采纳用途及业务方案，现有语言规格不变。
- [最小序列与系统契约草稿](QI_SYSTEM_CONTRACT_DRAFT.md)：具体拟议接口、兼容及资源行为，尚未实现或确认。
- [配置检查器运行器架构](docs/config-checker/ARCHITECTURE.md)：嵌入 Qi 源码、通用系统边界与 C1 前置。
- [配置检查器开发任务](docs/config-checker/DELIVERY_PLAN.md)：分片、文件所有权、通过条件及一次性确认清单。
- [实际软件开发能力审查](QI_CAPABILITY_AUDIT.md)：区分现有能力、Rust 运行时与应用业务、缺口及历史执行证据。
- [首个实用工具候选](PRACTICAL_TOOL_PROPOSAL.md)：批量配置检查器的用户流程、输入输出和待确认取舍。
- [实用工具验收方案](PRACTICAL_TOOL_ACCEPTANCE.md)：文件、错误、报告、Unicode 与独立机器验收，全部尚未执行。
- [面向实用软件的开发优先级](QI_PRACTICAL_ROADMAP.md)：数据结构、可靠文件接口、Qi 应用和分发的依赖顺序。
- [v0.3 规格](SPEC.md)：当前语言与工具边界、已确认决定、待定契约和历史路线附录。
- [规格恢复资料与决策记录](SPEC_RECOVERY.md)：恢复依据、禁止遮蔽与 D07 首版的确认，以及剩余提案状态。
- [执行方式与阶段记录](DECISION_OPTIONS.md)：已交付的受限 CLI、运算分析及历史路线候选。
- [方案 A 降级路径](OPERATOR_LOWERING.md)：已实现的 A0、逐位置辅助函数、计费与诊断证据，以及未选 A1 路线。
- [P3b C0 已确认契约](DATACORE_C0.md)：字段、变体、match、递归类型和格式兼容的八项决定，新语法尚未实现。
- [P3b C1 已采纳设计](DATACORE_C1_DESIGN.md)：类型、值、验证、准备与布局方向已确认，具体号码及资源数字未登记。
- [P3b C1 九项决定](DATACORE_C1_DECISIONS.md)：版本 141 已采纳取舍，仍未实施共享表示。
- [P3b C1 共享实施计划](DATACORE_C1_IMPLEMENTATION_PLAN.md)：先登记再编码，列明 owner、依赖、API 迁移与接受/拒绝矩阵；C2/C3 未启动。
- [桌面受限执行约定](DESKTOP_BOUNDED_PLAN.md)：版本 128 已采纳并接入动作预算、期限、后台调度与候选一次提交。
- [本地快照方案](LOCAL_SNAPSHOT_PLAN.md)：说明输入与恢复验证范围，尚未执行复制或恢复。
- [快照只读 preview 工具](verification/snapshot-preview/README.md)：输出工作树/index 候选和缺口；不保存源码 payload、不恢复文件。
- [共享版本与兼容规则](SHARED_COMPATIBILITY.md)：本地源码身份、path 依赖边界、升级验证和未来读写矩阵。
- [共享与 Qi 输入指纹](verification/shared-inputs/README.md)：旧 38 文件基线与首候选基线保留；最终 40 文件基线为 [baseline-desktop-verified.json](verification/shared-inputs/baseline-desktop-verified.json)，verify 不刷新基线。
- [v10 黄金产物验证](verification/artifact-v10/README.md)：6 套当前 producer 样本、8 项隔离负例与验证命令；没有 reader，不代表跨版本文件互操作。
- [桌面规则预算测量](verification/gomoku-budget/README.md)：1,650 个案例的返回值及 N/N−1 边界；样本最高值不代表全局最坏上界，采用的桌面限额见执行约定。
- [本地持续验证说明](CI.md)：测试入口、共享依赖布局，以及将来可选的云端参考。
- [for 当前行为的可执行例子](verification/for-semantics/README.md)：终点重复求值、起点副作用和循环变量赋值，配套自动化回归。
- 金语言工程：`F:\lianyi编程语言`（qi 的路径依赖指向该目录；移动目录需同步更新
  三个 crate 的 Cargo.toml）。

版本 128 最终整合 CI 实测 **24 前端 + 33 CLI + 19 桌面 = 76 项通过**，6 套固定黄金通过，验证前后 40 文件指纹一致，全工作区全目标构建通过且无 warnings。首候选的 74 项及首帧问题修复记录保留，最终日志与窗口证据见检查报告第 23 节；此前独立样本与脚本自测继续单独计数。共享源码、`game.qi`、前端、CLI、产品清单、锁文件和根目录已分发 exe 本轮保持。

版本 **141** 的 C1 九项选择已同步为设计决定，不代表新语法或新格式已经可用。正式 envelope/内部版本/opcode/tag/错误码、资源阈值与计量系数及具体 API 迁移，按共享实施计划先单独登记；本次 C1 文档工作未改共享源码。

版本 **158** 已交 [C1-REG 登记草稿](DATACORE_C1_REGISTRY_DRAFT.md)，按当前共享源码核对协议/API/诊断与消费者，列出具体号码、资源 profile、接口迁移和接受/拒绝候选供确认。九项架构沿用 141；草稿未正式占号、未实现共享 C1 或 C2/C3，本轮不重跑 Cargo 或更新根 exe。

本机 release 构建通过且无 warnings，根程序为 14,712,832 字节，SHA-256 `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1`；旧程序备份为 [五子棋.previous.exe](verification/releases/20261112T093554Z-6e6a2907/五子棋.previous.exe)。真实快照 preview 两轮观察稳定，列出 425 个安全工作树候选、42 个安全 index 版本和 18 个恢复缺口，index 字节未变，未保存 payload 或执行恢复；保守键名匹配排除 9 个路径不等于发现 9 份真实凭据。工具 29 项隔离自测通过。当前沿用版本 128 的 76 项 Rust/6 套黄金结果，本轮未重跑；release、压力与 preview 的独立证据见检查报告第 24 节。
