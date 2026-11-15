# 巡检软件文件级实施计划

2026-11-14。需求376确认计划，授权首批 P0 实施，以及导入方式比较、Android 精确工具步骤和共用夹具。计划由[SPEC](SPEC.md)、[ARCHITECTURE](ARCHITECTURE.md)和[环境盘点](ENVIRONMENT_AUDIT.md)推导。

## 阶段依赖

~~~mermaid
flowchart TD
    D["规格与公共 API 核对"] --> P0["P0 Qi 业务与宿主最小调用"]
    P0 --> P1["P1 JSON、事务保存与会话"]
    P0 --> P2["P2 Android 核心装载验证"]
    P1 --> P3["P3 Windows 完整流程与交付"]
    P1 --> P4["P4 Android 界面与数据交换"]
    P2 --> P4
    P3 --> P5["P5 双端复用和开发成本测量"]
    P4 --> P5
~~~

关键路径是 P0→P1→P3，以及 P0→P2→P4。Android 工具链补齐后，P2 可与 P1 并行。

## P0 业务与受检调用

目标为使用现有公共 API 完成真实 Qi 记录新增、编辑、筛选及状态往返。需求376已完成本阶段，实现、15项普通测试及1项显式容量测量见[P0结果](P0_RESULTS.md)。

| 建议新增文件 | 责任 |
| --- | --- |
| F:\qi语言\apps\inspection-records\qi.toml | 产品源码项目标记 |
| F:\qi语言\apps\inspection-records\src\main.qi | 业务类型、init/apply/filter/validate 接口与最小流程 |
| F:\qi语言\crates\qi_inspection_core\Cargo.toml | 公共前端/VM 路径依赖与库目标 |
| F:\qi语言\crates\qi_inspection_core\src\lib.rs | 宿主库公开边界 |
| F:\qi语言\crates\qi_inspection_core\src\engine.rs | 启动编译、函数/签名绑定、受检执行、诊断 |
| F:\qi语言\crates\qi_inspection_core\src\dto.rs | 业务数据及请求结果模型 |
| F:\qi语言\crates\qi_inspection_core\src\values.rs | 按名字绑定 schema 及受检值转换 |
| F:\qi语言\crates\qi_inspection_core\src\limits.rs | 每操作配置、用量与控制边界 |
| F:\qi语言\crates\qi_inspection_core\tests\engine_roundtrip.rs | 状态往返、错误、schema、取消与预算回归 |

完成条件包括真实 Qi 源码通过现有前端与 verifier，宿主按名称绑定函数，跨调用保留状态，重编译后重建值，业务错误和资源错误可区分。更换声明顺序后绑定仍正确。100/1000 条的资源使用进入记录。

P0 实施前登记确切公共 API、初始 profile 和文件范围。现有 workspace 的 crates/* 自动包含新增 crate，Cargo.lock 将按实际依赖解析更新。P0 源码细化范围以本节为起点。

## P1 数据协议与可靠保存

依赖 P0。完成全部字段规则、严格 JSON、导入替换、事务提交和恢复状态。

| 建议新增或扩展文件 | 责任 |
| --- | --- |
| F:\qi语言\apps\inspection-records\src\main.qi | 完整业务校验、ImportReplace 和产品上限 |
| F:\qi语言\crates\qi_inspection_core\src\codec.rs | 严格 UTF-8/JSON、重复键与版本、字节界限 |
| F:\qi语言\crates\qi_inspection_core\src\store.rs | SQLite 快照、revision、提交结果核对 |
| F:\qi语言\crates\qi_inspection_core\src\session.rs | 串行请求、候选状态、取消与完成结果 |
| F:\qi语言\crates\qi_inspection_core\tests\protocol.rs | 版本、坏输入、字段、i64、导入预览身份与失效 |
| F:\qi语言\crates\qi_inspection_core\tests\commit_recovery.rs | 回滚、冲突、提交结果待确认和进程中断 |
| F:\qi语言\verification\inspection-records\fixtures\*.json | 三种语言共用的有效/无效输入及预期结果 |

serde_json 的严格重复键、未知字段和整数处理通过具体 DTO/自定义反序列化核实。rusqlite bundled 与 serde_json 在本阶段锁定。将持久化数据升级到新格式的路径按版本显式登记。

完成条件覆盖 IR-01 至 IR-17 的核心与存储部分。SQLite 提交前、中、后进程中断使用真实子进程验证。共享目录多会话测试核对 revision 冲突及重新载入。

## P2 Android 核心装载

依赖 P0 和环境条件。首要验证 arm64 Rust 核心编译、JNI 装载及一次相同业务调用。

| 建议新增文件 | 责任 |
| --- | --- |
| F:\qi语言\crates\qi_inspection_android\Cargo.toml | Android cdylib 与核心依赖 |
| F:\qi语言\crates\qi_inspection_android\src\lib.rs | JNI 最小核心探针与标准 UTF-8 结果数组 |
| F:\qi语言\platforms\inspection-android\settings.gradle.kts | Android 项目定位 |
| F:\qi语言\platforms\inspection-android\build.gradle.kts | 构建插件与版本 |
| F:\qi语言\platforms\inspection-android\app\build.gradle.kts | SDK、ABI、native 库与打包 |
| F:\qi语言\platforms\inspection-android\app\src\main\AndroidManifest.xml | 应用和平台入口 |
| F:\qi语言\platforms\inspection-android\app\src\main\java\dev\qi\inspection\NativeBridge.kt | 最小核心探针 JNI 声明 |

Gradle wrapper、manifest 对应 Activity 最小入口和工具链配置在该批次登记。NDK、JDK、compileSdk、minSdk、Gradle/插件版本按实际环境成组锁定。

P2 直接调用 P0 引擎，以固定内存数据完成新增与筛选，返回可比较的有界结果。完整会话协议、SQLite 与取消接口在 P4 集成。完成条件为 arm64 原生库装入 APK，在登记目标设备完成与 Windows 核心相同的新增和筛选，记录 Qi 源码哈希、编译目标和设备事实。环境不足时先完成可做的 Windows 阶段，并列出具体所需组件。

## P3 Windows 应用与交付

依赖 P1。

| 建议新增文件 | 责任 |
| --- | --- |
| F:\qi语言\crates\qi_inspection_desktop\Cargo.toml | 桌面目标、eframe、文件选择依赖 |
| F:\qi语言\crates\qi_inspection_desktop\src\main.rs | 窗口启动、工作线程、存储位置 |
| F:\qi语言\crates\qi_inspection_desktop\src\ui.rs | 列表、表单、筛选、导入预览、错误与恢复 |
| F:\qi语言\verification\inspection-records\windows-check.ps1 | 安装包身份和真实桌面流程验收 |
| F:\qi语言\verification\inspection-records\package-windows.ps1 | 构建身份、依赖、包和使用说明生成 |

复用 eframe 0.36.2。中文系统字体加载、emoji 可读性及字体分发许可在界面验收登记。worker 管理核心会话，UI 接收带 request_id 的结果。

完成条件为 Windows 用户可以完成 SPEC 全部桌面操作，发布物脱离开发源码目录运行。平台依赖、安装、卸载与用户数据位置有说明。P3 交付方式按最小可用 Windows 包确定。

## P4 Android 产品流程

依赖 P1、P2。

| 建议新增或扩展文件 | 责任 |
| --- | --- |
| F:\qi语言\crates\qi_inspection_android\src\lib.rs | 完整会话、句柄、请求、取消和关闭 JNI 边界 |
| F:\qi语言\platforms\inspection-android\app\src\main\java\dev\qi\inspection\NativeBridge.kt | 完整 JNI 会话协议与回执 |
| F:\qi语言\platforms\inspection-android\app\src\main\java\dev\qi\inspection\MainActivity.kt | 表单、列表与导航 |
| F:\qi语言\platforms\inspection-android\app\src\main\java\dev\qi\inspection\InspectionViewModel.kt | worker、生命周期和回执 |
| F:\qi语言\platforms\inspection-android\app\src\main\java\dev\qi\inspection\DocumentExchange.kt | URI 授权、受限读取、导出及关闭错误 |
| F:\qi语言\platforms\inspection-android\app\src\androidTest\java\dev\qi\inspection\FlowTest.kt | 移动端流程与重启验收 |

完成条件为安装、录入、编辑、筛选、导入导出、重启恢复和提交中生命周期变化通过登记用例。JNI 关闭、取消竞争及重复领取结果有边界覆盖。

## P5 双端复用与比较

依赖 P3、P4。使用共同业务用例核对相同 Qi 源码哈希、两端结果和文件往返。增加“优先级”字段与筛选条件，记录修改文件、活跃工时、适配范围和重新发布成本。

Go/Fyne 与 C#/.NET MAUI 对照实现采用同一份规格和夹具，各自实施文件范围另作登记。三种实现分别呈现首次交付成本与后续修改成本，记录工具/框架准备和可复用成果。

## 验证与依赖管理

实施阶段使用目标包测试，例如在 core crate 创建后执行 cargo test -p qi_inspection_core --locked。GUI、移动及打包检查按阶段运行。必要测试覆盖本计划中具体状态、协议和提交边界。

新增依赖变更写入相应 Cargo.toml、Cargo.lock 或 Android 构建文件。并行批次的 Cargo.lock 由集成者串行归集。共享运行时接口若暴露实际缺口，先登记精确接口和受影响消费者，再落实相关修补。现有公共调用链优先用于 P0。

模块管理、格式化、编辑器支持、扩容和完整通用宿主 SDK，根据两个真实应用暴露的成本排序进入后续语言路线。

## 确认点与下一步

用户已通过选择上一轮第一项确认计划并授权 P0。首批包含本节明确的业务与宿主核心文件、必要回归及依赖锁定。导入方式细化见[导入方案](IMPORT_STRATEGY.md)。P1 至 P5 继续按阶段完成条件推进。

P0 的实际接口和资源结果已记录，P1据此细化版本与额度。移动目标依赖补齐时核对[P2版本组合](ANDROID_TOOLCHAIN.md)。发布前依据实际构建登记目标环境和安装验收。
