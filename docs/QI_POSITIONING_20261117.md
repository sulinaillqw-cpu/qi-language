# Qi 的三条产品定位

2026-11-17，需求438。Qi 面向由宿主嵌入的业务函数与规则执行，适合需要掌握语言源码、运行契约和平台接入方式的团队。

## 可控制和计量的嵌入业务规则

**Qi 让宿主为业务规则设置执行额度、传递取消和期限，并取得分阶段用量与错误。**

适用于表单校验、导入审核和可配置业务策略。宿主需要知道一次调用在哪个阶段被拒绝，以及拒绝前消耗了哪些受检资源。

Rust SDK 将输入构造、Run 和输出解码分别纳入预算与记账，三个阶段共用一次调用的取消 token 和绝对 deadline。额度涵盖指令、值操作、引用复制、深度和工作量，错误保留阶段、可得源码位置及失败前用量。巡检引擎通过同一接口调用真实 Qi 业务。[SDK 调用实现](../crates/qi_host_sdk/src/program.rs) · [额度和用量结构](../crates/qi_host_sdk/src/limits.rs)

控制依赖执行过程中的协作式检查点，响应时机受检查位置影响。普通源码编译采用受信输入边界，文件、网络和数据库等宿主操作仍需各自配置超时、权限与事务。[SDK 控制边界](host-sdk/README.md)

## 类型与 Program 身份明确的规则接口

**Qi 通过受检函数签名、值类型和 Program 身份连接宿主与规则，并允许在同一 Program 内复用和替换捕获闭包。**

适用于业务接口稳定、规则配置需要切换，且失败时要继续使用原规则的软件。宿主可预先编译与绑定，再在多次调用间保留规则函数。

SDK 绑定时检查完整参数与返回签名，调用时核对绑定所属 Program。巡检规则工厂捕获“已处理记录必须填写备注”配置，后续新增、编辑和导入复用该闭包。成功构造新闭包后才替换，配置遭取消或额度拒绝时保留旧捕获，成功切换后旧导入预览失效。[SDK 身份回归](../crates/qi_host_sdk/tests/sdk.rs) · [实际规则与回归依据](inspection-records/RULE_CALLBACKS_385.md)

当前产品验证的是固定规则工厂与布尔配置。任意用户脚本编辑、授权发布和热更新治理需要相应产品机制。重新编译后，普通数据须按新 Program/schema 重建。[函数值契约](language-reference/FUNCTION_VALUES.md) · [引擎实现](../crates/qi_inspection_core/src/engine.rs)

## 同一业务源码连接 Windows 与 Android 宿主

**Qi 将巡检业务规则放在同一份源码中，通过 Rust SDK 和共享核心接入 Windows 与 Android。**

适用于需要两端保持字段校验、编号、筛选和规则判断一致，并能分别维护平台界面与桥接层的业务应用。

现有巡检产品由 Qi 承担业务，Rust core 组织受检调用、会话与 SQLite 存储，Windows 原生界面及 Android JNI/Kotlin 宿主完成平台接入。Windows 巡检界面已有实际保存、重开与规则开关验收，Android 模拟器通过 16 阶段业务 UI 验收。[共享业务源码](../apps/inspection-records/src/main.qi) · [共享核心](../crates/qi_inspection_core/src/lib.rs) · [Windows 385 证据](CONTINUATION_385_RESULTS.md) · [Android 431 证据](CONTINUATION_431_RESULTS.md)

当前实测环境覆盖 Windows x64 与 API 35 x86_64 Android 模拟器，上述业务 UI 证据分别对应 385 与 431。平台 UI、生命周期、文件交互、事务和发行由宿主及平台工程承担，arm64 实体手机、实际 16 KiB 页设备和 Apple 平台留待各自验收。跨语言性能和人工开发成本按共同业务方案另行采集。[平台实测范围](CONTINUATION_431_RESULTS.md) · [公平测量方案](QI_GO_CSHARP_MEASUREMENT_PLAN_20261117.md)

本轮两个独立进程以原始业务源码调用 Engine/Store 公共接口，64 指令预算在 Run 阶段精确耗尽，取消分别在已执行 595、880 条指令时被观察，1000 条导入随后按正常 profile 重试成功。候选计算失败时宿主保留旧状态与数据库，仅提交成功候选，界面交互见前述历史验收。[首轮演示收据](../target/verification/advantage-evidence-20261117/demo-first/result.json) · [独立重跑收据](../target/verification/advantage-evidence-20261117/demo-repeat/result.json)
