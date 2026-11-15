# 需求391：CI、兼容政策、Java诊断与SQLite恢复

2026-11-15。用户选择388交付后的四项后续；变更事件389、账本390，确认需求391，session-5f67b37e6dc7。[实施范围](CONTINUATION_391_PLAN.md)沿用原巡检应用和语言架构。

## 交付与实际验证

| 项目 | 本轮结果 | 证据 |
| --- | --- | --- |
| 完整核心CI | 七包实际执行，336通过、0失败、10项登记ignored；没有测试过滤；103项兼容政策检查通过 | [主结果](../target/verification/continuation-391-core-ci-first/result.json)、[独立核验](../target/verification/continuation-391-core-ci-independent-review.json) |
| Windows平台CI | 当前源码重新构建x64程序，12通用流程及8规则流程全部通过 | [平台结果](../target/verification/continuation-391-windows-platform-first/result.json) |
| Android平台CI | 当前源码新构建APK，API35 x86_64模拟器九阶段全部通过；使用`-read-only` AVD磁盘模式 | [平台结果](../target/verification/continuation-391-android-platform-second/result.json) |
| 版本兼容政策 | 明确源码、SDK、标准库、磁盘制品、内存绑定、交换协议和存储版本；升级回滚有操作步骤及可执行检查 | [政策](RELEASE_COMPATIBILITY_391.md)、[机器契约](../verification/compatibility/policy.json) |
| Java阶段诊断 | 两批共18个新JVM、24轮，重复执行原103项断言，累计2472通过、0失败；1968个数据库独立核验 | [诊断报告](../verification/inspection-records/comparisons/JAVA_LATENCY_391.md)、[最终审计](../target/verification/continuation-391-java-latency-final-audit.json) |
| SQLite故障恢复 | 新增11项Rust父测试通过；15案例、8个强杀子进程、3组WAL、11个独立数据库核验，96个原始证据输入前后稳定 | [存储说明](inspection-records/STORAGE_RECOVERY_391.md)、[主CI存储独立审计](../target/verification/continuation-391-storage-independent-core-ci/result.json) |

336项包含本轮7项CLI兼容、1项公共SDK消费者和11项存储父测试，不重复相加。Android和桌面host目标各为零用例，只表明host编译成功；界面验收单独计数。Java2472是同一103项契约的重复测量，不能理解为2472种独立功能。

Android九阶段为add、edit、filter-match、filter-empty、restart、picker-landscape、export-rotation、export-process-recreation、export-cancel-cleanup。完成、导入、删除不由这组九项推断。Windows十二项的范围以其步骤清单为准，包含导出字段核对、原379 Android交换输入的导入预览与确认；完成和删除也不由这十二项推断。本轮只读AVD使用专属emulator-5580，运行后按PID、创建时间、路径及命令行核对后关闭；原AVD基盘保留。

## CI入口和保护措施

[scripts/ci.ps1](../scripts/ci.ps1)执行真实七包回归，并按target核对最低数量、忽略名单和实际返回码。零输出、缺失目标、过滤测试、未登记ignored和源码漂移均失败。24项合成门禁控制通过；独立审计另外重新解析51个target汇总，检查130项，0失败。原v10黄金树18文件纳入341项输入的前后核验。

[workflow](../.github/workflows/qi-regressions.yml)分成核心回归、交互Windows、指定Android模拟器三个job。平台入口[scripts/ci-platform.ps1](../scripts/ci-platform.ps1)在全新输出目录构建当前源码，将本次EXE/APK哈希与实际验收绑定。Android安装前只读预检明确serial、qemu标志、API35、x86_64和APK身份，验收后再次核对设备身份。

本机核心、Windows及Android执行和GitHub托管执行分开登记。当前没有配置Git remote，也没有Actions运行回执。仓库工作流和本地实际执行已交付；远程托管运行仍待接入仓库和runner。本轮没有提交、推送或触发外部workflow。原CI以[ci-legacy.ps1](../scripts/ci-legacy.ps1)逐字节保存，原source/v10门禁保留；主入口验证巡检应用和语言消费者。

## 兼容性实际覆盖

当前CLI默认写v13，支持读v10、v11、v12、v13。四份固定制品由当前明确的版本专用writer一次生成后冻结，分别验证标量、List、Float、闭包；它们不冒充旧编译器发行包。另实际读取原六份v10黄金，验证未知版本及截断拒绝，并运行标准库自身断言与固定消费者。

公共SDK消费者验证编译、绑定、调用42，重编译后旧绑定被拒绝，重新绑定后成功。预1.0支持绑定源码、lock、工具链和制品身份，不承诺稳定Rust ABI。103项政策检查只读核对源码常量、reader分派、版本、冻结调用方及输入身份；运行检查由7项CLI和1项SDK测试提供。[四种破坏对照](../target/verification/continuation-391-compatibility-controls-r2/result.json)各只触发对应检查，正常组103/0；46个原始文件保持。

## Java能确认的结论

历史首轮进程75097.5028ms，其中前22个快照用例相对第二轮额外71284.6449ms，占全部case额外时间97.50%。新增逐case、JDBC、SQL、线程CPU和trace输出计时，原388源码与依赖保持。两批均未复现约75秒异常，历史物理原因仍未确定。

最终r2控制进程中位1676.7987ms，插桩新JVM中位1732.4409ms；差额包含计时、诊断入口、trace输出及运行波动。本次捕获过一次718.1619ms的初始建库COMMIT等待，当前线程CPU采样0ms；它只能定位本次尖峰，不能解释历史约73秒额外时间。人工有效工时未测量，保持空值；这些结果不能据以排列语言性能。

## SQLite变更及恢复边界

唯一必要的生产行为修正位于[store.rs](../crates/qi_inspection_core/src/store.rs)：打开SQLite连接及执行任何PRAGMA前，遇相邻非空WAL返回`UnexpectedWal`；非普通文件或属性读取失败返回`InspectWalFailed`。main/WAL/SHM保留。正常支持仍为DELETE/FULL，外部有效WAL也需要显式恢复。

真实故障实验保留了已提交WAL并破坏header或frame。独立SQLite3.50.4读取完整副本可得revision1；损坏副本可能静默返回revision0空记录且`quick_check=ok`。因此不能用quick_check证明最新提交完整，也不能靠删除WAL或重建空库处理。

父进程按自有Child句柄、PID、nonce、Windows创建身份和有界握手执行强杀，涵盖Begun、Updated、Committing、Committed及真实COMMIT等待busy_handler内。Unknown测试使用真实SQLite提交错误，并在仅`cfg(test)`代码中控制独立核对失败；核对恢复后才继续写。会话丢回执分别验证恢复旧或新完整版本、拒绝过期预览及后续一次写入。公共Store签名、业务协议号、共享VM均保持。本轮证明已执行的进程故障恢复，不证明掉电持久性或普遍WAL支持。

## 修正、保全及交付边界

首轮存储测试10通过、1失败、1子进程入口ignored：读锁在Store初始化之前取得，子进程未到COMMIT握手即退出。改成“子进程初始化完成→父进程取得读锁→开始提交→busy_handler握手→强杀”，第二轮11/0，最终主CI再次通过。原失败保留在`target/verification/continuation-391-storage-first.log`。

首轮CLI比较器未计CLI额外展示LF，6项失败；最终只去除精确一个末尾展示LF，保留VM内部换行和空行，不归一化CRLF。随后7项通过，最终主CI再次执行。原固定制品和黄金未重写，失败日志保留。

Android首次原生构建成功，Gradle分发包网络下载耗时约200秒后，由root核对该wrapper进程身份并停止，记录exit -1、ui_status=not_run。已有Gradle8.11.1 ZIP的SHA256与wrapper锁定值一致，补入缓存后在全新second目录重跑通过。源、wrapper配置和工具版本未更改；[恢复记录](../target/verification/continuation-391-gradle-cache-recovery.json)及[首次结果](../target/verification/continuation-391-android-platform-first/result.json)保留。

原546个指定历史制品、388证据、包内文件、Java源码及输入按基线逐字节核对；施工日志保留原60171字节前缀后追加。本轮验证构建放在`target`，既有385/388分发包保持。完整索引为`target/verification/continuation-391-evidence.json`，列出所选源码、程序及规范收据哈希；这是明确选择范围的清单，不是全盘扫描。

本轮Windows验收发生在开发机；385已有独立云电脑验收，本轮未重新运行云电脑。Android物理arm64按用户安排继续暂缓，模拟器结果不替代手机。未产生新的产品发行包。原[388稳定发布缺口](STABLE_RELEASE_GAPS_388.md)保留历史时点，其余成熟生态、外部平台和公开发行建设不由本轮四项自动视为完成。
