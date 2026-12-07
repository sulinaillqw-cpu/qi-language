# 巡检 P0 实施结果与当前能力边界

2026-11-14，需求376。已实现并验证本计划 P0 的内存业务与宿主状态往返。执行范围见[计划](DELIVERY_PLAN.md)，数据规则见[SPEC](SPEC.md)。

## 实际交付

- [Qi 业务源码](../../apps/inspection-records/src/main.qi)实现初始化、字段与快照校验、新增、编辑、整库替换候选、排序和组合筛选。
- [宿主核心](../../crates/qi_inspection_core/src/engine.rs)通过现有前端、lowering、preparation 和 checked VM 执行真实 Qi 函数。
- [值适配](../../crates/qi_inspection_core/src/values.rs)按名称绑定类型、字段、variant 和函数契约，构造与提取受检值。
- [公共 DTO](../../crates/qi_inspection_core/src/dto.rs)和不可变 EngineState 支持跨调用保留状态。重新编译后通过 DTO 在新 schema 重建值。
- 结构化失败保留阶段、原始错误 kind、可得源码位置以及输入、VM、输出三组用量。

核心共新增9个文件，现有 Cargo.lock 增加 qi_inspection_core 的本地包记录。

## 验证

| 检查 | 实际结果 |
| --- | --- |
| 目标包 cargo check | 通过 |
| 最终普通测试 | 15通过、0失败，另1项容量测量按设计忽略 |
| 显式 release 容量测量 | 1通过、0失败，100与1000条均执行 |
| 新 Rust 文件格式 | rustfmt --check 通过 |
| 共用参考夹具 | 74快照、4组操作、25步通过独立 Python 校验 |
| Android 命令示例 | 5个 PowerShell 代码块静态解析通过 |

普通测试与容量测量共16项不同测试。参考夹具校验单独记录，三种语言产品的 manifest 驱动验收仍待接入。

实际覆盖字段 scalar 边界、中文与 emoji、空白/CR/LF/U+0000、编辑保号、重复编号、排序、i64 边界、1001/10000条容量拒绝、技术输入上限、源码诊断、运行错误、执行中取消、期限、预算、声明重排及跨 schema 重建。

验证命令使用项目根目录和目标构建目录。

~~~powershell
$env:PATH = 'C:\Users\Xiao Lin\.cargo\bin;' + $env:PATH
$env:CARGO_TARGET_DIR = 'F:\qi语言\target\verification\inspection-p0-build'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_inspection_core --locked --offline
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_inspection_core --release --locked --offline --test engine_roundtrip capacity_resource_profiles -- --ignored --nocapture
py -3 'F:\qi语言\verification\inspection-records\fixtures\validate_fixtures.py'
~~~

原始输出见[最终普通测试](../../target/verification/inspection-p0-tests-final.log)与[最终容量测量](../../target/verification/inspection-p0-capacity-final.log)。[证据元数据](../../target/verification/inspection-p0-evidence.json)关联当前源码、日志与其哈希。

## 本机单次容量诊断

| 记录数 | 恢复候选 | 全表筛选 | 编辑 |
| --- | --- | --- | --- |
| 100 | 12.303 ms | 1.397 ms | 4.891 ms |
| 1000 | 163.672 ms | 18.075 ms | 53.354 ms |

测量使用 release 和短文本代表性记录，包含该次输入构造、VM 与输出转换。启动编译、文件存储和界面在后续阶段测量。每格只有一个样本，本表用于容量诊断。操作日志同时保留完整 VM/value/list 计量，工作区计量和累计数组请求量各自采用其原有单位。

100条新增成功为101条，1000条新增返回 RecordLimitExceeded，保持原状态。单字段上限与代表性1000条分别经过测试，满容量且所有字段取最大长度的组合仍待 P1 配置验收。

## 实验资源 profile

初始配置集中于[limits.rs](../../crates/qi_inspection_core/src/limits.rs)。每操作使用新 token 和60秒绝对期限，VM指令上限5000万，技术 List 容量10000，以便合法编码超业务容量输入并交给 Qi 返回1000条业务限制错误。Input、VM、Output 分别记账，共享取消和期限身份。

输入列表在预分配前检查技术容量，逐记录检查控制状态。恢复候选采用借用编码。源码中的普通 Typed 启动编译沿用现有控制边界，lowering 与 preparation 配置各自有限预算。Rust DTO、分配与平台调用的实际响应按阶段记录。

## 实施中修正

首次运行真实 Qi 编译时发现字符串 CR 转义未支持，改为 string_from_char(13)。布尔逻辑组合使用顺序分支，Status 比较使用 match 辅助函数。业务沿用当前语言能力。

审查后补齐输入技术容量的提前检查、逐记录控制检查、恢复路径借用编码，以及嵌套取消/期限错误分类。最终检查针对修正后的文件执行。

## 其余三项交付

- [导入方式比较](IMPORT_STRATEGY.md)明确首版完整恢复替换、后续追加重新编号和多设备合并需要的身份协议。
- [Android 工具链](ANDROID_TOOLCHAIN.md)给出 AGP8.10.1、Gradle8.11.1、Kotlin2.2.21、历史 NDK r27d 候选及安装和验收步骤，联合构建待实测。
- [共用夹具与成本记录](../../verification/inspection-records/README.md)保存静态期望、独立参考校验及三实现成本模板。真实工时保持待采集。

## 与成熟语言的当前差距

语言表达仍需要模块、依赖体系及更完整的常用类型与运算。库与宿主能力需要形成易用 SDK。开发工具需要统一 build/test/fmt/pack、编辑器支持及调试入口。桌面和移动平台需要完整产品交付。稳定性需要跨版本兼容、容量画像与真实应用回归。公开文档与可复用示例需要跟随实现更新。

当前 P0 已验证内存业务与嵌入接口。P1的数据协议和事务存储、P3的桌面交互、P2/P4的Android运行，以及Go/C#成本对照，继续按计划阶段采集结果。
