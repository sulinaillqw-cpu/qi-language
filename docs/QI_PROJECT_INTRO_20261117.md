# Qi 项目介绍

2026-11-17

Qi 是一门使用 `.qi` 源码的高级语言，拥有独立语法前端，复用共享的受检字节码与虚拟机，并提供 Rust 宿主 SDK，让应用调用有类型的业务函数与规则。现有巡检记录应用把新增、编辑、筛选和导入校验写在 Qi 中，宿主取得计算结果后决定是否保存。[语言参考](F:/qi语言/docs/language-reference/REFERENCE.md) · [宿主 SDK](F:/qi语言/docs/host-sdk/README.md)

Qi 适合需要掌握规则源码、执行契约和平台接入方式的团队，例如表单校验、数据导入审核和可配置业务策略。团队可以把共同业务集中维护，同时分别建设各平台的界面与交互。[三条产品定位](F:/qi语言/docs/QI_POSITIONING_20261117.md)

三项已有实现与实证支持的特点如下。

- **可控制并计量一次规则调用。** 宿主可设置执行额度、传递取消与期限，取得输入构造、运行和输出解码的分阶段用量与错误。真实巡检代码已演示预算耗尽、执行中取消及正常配置重试。候选计算失败时，宿主保留旧状态与数据库，只提交成功候选，演示核对了数据库字节。[438 业务演示与证据](F:/qi语言/docs/QI_ADVANTAGE_EVIDENCE_20261117.md)
- **函数接口与程序身份明确。** SDK 检查完整参数及返回签名，拒绝混用其他 Program 的函数绑定。同一 Program 内可保留捕获配置的闭包，巡检规则替换失败后继续使用旧规则，成功切换后旧导入预览失效。[规则回调实现与验收](F:/qi语言/docs/inspection-records/RULE_CALLBACKS_385.md) · [函数值契约](F:/qi语言/docs/language-reference/FUNCTION_VALUES.md)
- **同一份业务源码连接两个平台。** 巡检应用通过 Rust SDK 与共享核心接入 Windows 和 Android，两端已有真实界面业务验收。Windows 工具链还完成实际编辑器安装升级、导航、重命名与关闭验收。[Windows 业务验收](F:/qi语言/docs/CONTINUATION_385_RESULTS.md) · [431 平台与工具链证据](F:/qi语言/docs/CONTINUATION_431_RESULTS.md)

Qi 承担字段校验、编号、筛选与规则计算。Rust 核心组织受检调用、会话和 SQLite 存储，Windows 原生界面及 Android JNI/Kotlin 宿主承担平台接入、生命周期与文件交互。事务、权限、外部操作超时和发行也需要宿主工程负责。[业务源码](F:/qi语言/apps/inspection-records/src/main.qi) · [共享核心](F:/qi语言/crates/qi_inspection_core/src/lib.rs)

当前实测覆盖 Windows x64 与 API 35 x86_64 Android 模拟器。arm64 实体手机、实际 16 KiB 页设备及 Apple 平台仍需各自验收。执行控制依赖协作式检查点，普通源码编译采用受信输入边界。三语言巡检先导各通过99个共同用例，本轮Qi新增、编辑、筛选与导入耗时高于Go/C#，具体开销与计时差异已有记录。[平台范围](F:/qi语言/docs/CONTINUATION_431_RESULTS.md) · [SDK 控制边界](F:/qi语言/docs/host-sdk/README.md) · [三语言实测](F:/qi语言/docs/QI_COMPARISON_PILOT_20261117.md)
