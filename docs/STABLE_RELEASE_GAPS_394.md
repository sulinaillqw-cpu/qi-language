# Qi 当前发布缺口与验收目标

需求394，变更事件392，账本393。核对日期2026-11-15。本清单以391最终交付为基线，逐行更新388列出的十一项缺口。394已完成Windows新客户包的本机接收、CLI验收、Android双ABI Debug APK交付和模拟器九阶段、r2源码ZIP全新目录完整CI与公共SDK消费者接收，以及Java系统I/O诊断。历史约75秒延迟的物理原因仍未确定。workflow授权和私有仓库推送已成功。首次真实托管CI的7项application_runner临时目录测试失败已保留，fixture修复后的r3源码与child commit完成真实托管七包336通过、0失败、10项ignored，policy103通过。

[388历史清单](STABLE_RELEASE_GAPS_388.md)记录当时的判断。[391最终结果](CONTINUATION_391_RESULTS.md)记录已执行的能力和环境。本清单用于安排接下来的交付，语言成熟度继续按支持范围、独立接收、兼容升级、实际工作负载和持续维护证据评定。

本文件为源码包与候选提交冻结后的本地收尾版。[首版源码ZIP](../dist/qi-language-source-394.zip)于UTC 2026-11-15 11:54:54.810522生成SOURCES清单，[r2源码ZIP](../dist/qi-language-source-394-r2.zip)于12:06:45.740420生成清单，[r3源码ZIP](../dist/qi-language-source-394-r3.zip)于13:05:43.044603生成清单，三版均含1327份清单文件及SOURCES.json。首版包内本清单为20424字节，r2/r3包与两次候选Git提交均为24585字节，对应各自冻结时的较早文档版。最终实际验收与托管运行状态在本地收尾版归集。

## 状态与证据范围

| 状态 | 本文含义 |
| --- | --- |
| 已闭合 | 该项明确范围已有实现、约定和对应实际验收，可逐项定位证据 |
| 部分闭合 | 已具备可用能力，表中仍列有具体交付、环境或验收缺口 |
| 仍缺 | 当前交付尚未形成对应机制或实际使用证据 |
| 进行中，待归集 | 394已在执行，最终状态依据本轮收据更新 |
| 用户暂缓 | 用户已暂缓相应设备或操作，继续保留已完成接口和证据 |

391核心CI实际为七包336通过、0失败、10项登记ignored，兼容政策检查103项通过。336项已经包含新增CLI兼容、公共SDK消费者及存储父测试。Android和桌面host零用例目标按编译记录，实际UI有各自平台收据。Java诊断重复执行同一103项契约，结果用于核对该契约和阶段耗时。依据见[391结果](CONTINUATION_391_RESULTS.md)、[核心CI独立审查](../target/verification/continuation-391-core-ci-independent-review.json)和[Java诊断](../verification/inspection-records/comparisons/JAVA_LATENCY_391.md)。

## 391已经闭合的范围

| 能力 | 已完成范围 | 验收依据 |
| --- | --- | --- |
| 当前版本兼容契约 | 源语言、SDK、标准库、磁盘制品、Program绑定身份、JSON/JNI及SQLite版本形成支持表，附升级和回滚步骤。当前CLI读v10至v13，默认写v13 | [兼容政策](RELEASE_COMPATIBILITY_391.md)、[机器契约](../verification/compatibility/policy.json) |
| 固定输入和调用方门禁 | 当前版本专用writer生成的四份制品冻结后由真实CLI读取，另消费原六份v10黄金。未知版本和截断拒绝、标准库消费者、SDK旧绑定拒绝及重新绑定均实际执行。四种破坏对照各触发对应检查 | [CLI调用方](../crates/qi_cli/tests/release_compatibility.rs)、[SDK调用方](../crates/qi_host_sdk/tests/release_consumer_v0.rs)、[独立对照](../target/verification/continuation-391-compatibility-controls-r2/result.json) |
| 本地完整核心CI | 七包完整执行，按target检查数量、过滤、ignored和返回码。341项源码及依赖输入前后核对，包含两份lock和旧v10目录18文件。CI控制检查与真实运行分别留有收据 | [CI入口和范围](../CI.md)、[实际主结果](../target/verification/continuation-391-core-ci-first/result.json)、[独立审查](../target/verification/continuation-391-core-ci-independent-review.json) |
| 平台CI和当前源码运行 | 已建Windows及Android独立job。本机当前Windows x64程序通过通用12阶段和规则8阶段。当前x86_64 Debug APK通过API35模拟器九阶段，制品身份与实际运行绑定 | [平台入口](../scripts/ci-platform.ps1)、[Windows收据](../target/verification/continuation-391-windows-platform-first/result.json)、[Android收据](../target/verification/continuation-391-android-platform-second/result.json) |
| 指定SQLite进程故障恢复 | 覆盖事务四边界、真实COMMIT等待内强杀、提交结果不确定、丢回执后的会话暂停及Reload恢复。15案例、8个自有子进程、11个独立数据库核对完成 | [故障契约](inspection-records/STORAGE_RECOVERY_391.md)、[主CI存储独立审计](../target/verification/continuation-391-storage-independent-core-ci/result.json) |
| 外来WAL的处理边界 | 打开连接和执行PRAGMA前，非空WAL返回UnexpectedWal，非普通文件或属性读取失败返回InspectWalFailed。有效WAL及已提交内容损坏WAL均保全main/WAL/SHM，进入显式恢复流程。正常模式为DELETE/FULL | [生产Store](../crates/qi_inspection_core/src/store.rs)、[存储独立审计](../target/verification/continuation-391-storage-independent-core-ci/result.json) |
| Java阶段诊断能力 | 已有逐case、JDBC、SQL、线程CPU和trace输出耗时证据。新批次完成原业务契约核验，独立读取数据库。历史约75秒异常在新批次中未复现，原始物理原因仍待定位 | [诊断报告](../verification/inspection-records/comparisons/JAVA_LATENCY_391.md)、[最终审计](../target/verification/continuation-391-java-latency-final-audit.json) |

四份新兼容制品的来源是当前明确的版本专用writer。历史编译器发行样本、外部调用方和后续升级试用可以继续扩大兼容证据。存储审计发现损坏WAL副本可能呈现revision0空记录且quick_check为ok，完整副本包含revision1记录，391据此增加连接打开前的拒绝处理。已执行强杀场景对应进程故障恢复范围。依据见[样本清单](../verification/compatibility/fixtures/manifest.json)和[恢复说明](inspection-records/STORAGE_RECOVERY_391.md)。

## 对照388的十一项缺口

下表保持388原来的十一项主题和优先级。优先级服务于拟交付的软件范围，P2扩展根据实际消费者需求选择。

| 388原项 | 当前状态与391/394增量 | 剩余缺口 | 可验证的验收条件 |
| --- | --- | --- | --- |
| P0 兼容与版本策略 | **当前登记范围已闭合。** 支持表、升级回滚政策、固定制品和公共caller门禁已交付，十项ignored逐名归属 | 后续版本、外部调用代码、实际历史发行包和旧数据升级继续需要积累对应输入 | 新版本保持已登记输入与调用方成功，超出reader版本明确拒绝。变更兼容边界时同时交付版本、受影响输入及迁移/回滚验证。当前依据为[政策](RELEASE_COMPATIBILITY_391.md)和[冻结输入](../verification/compatibility/policy.json) |
| P0 完整回归接入 CI | **核心回归本批范围已闭合，平台托管验收部分闭合。** 本机r2七包336/0/10和policy103通过，修复后的真实托管run 43717567532 attempt 1也完成七包336通过、0失败、10项登记ignored及policy103通过。shared62准备和461份CI输入逐项及前后摘要均核对通过，原始job日志和artifact已归集 | Windows交互runner与Android emulator runner的两个可选UI job均为skipped。平台托管验收按实际选择的runner继续完成，既有本机Windows 12+8及Android模拟器九阶段已有独立收据 | 后续按真实run ID和提交身份核对完整七包结果、原始日志和artifact。平台托管结果按实际完成的job登记。依据为[本机r2核心CI](../target/verification/continuation-394-clean-source-r2-final/result.json)、[修复后托管收据](../target/verification/continuation-394-hosted-fixed-receipts/result.json)和[首轮失败记录](../target/verification/continuation-394-hosted-receipts/result.json) |
| P0 可复现源码和依赖交付 | **本批选择范围已闭合。** 已交付相邻Qi/shared源码、两个lock、接收说明和逐文件清单。r2实际ZIP全新目录完成locked七包CI及单独公共SDK消费者接收，r3交付fixture修复与工作流TEMP观察，源码包和child commit身份通过3198项独立核对并完成真实托管核心CI | 第三方依赖与工具链的离线包仍缺。其他工具链、目标环境及后续版本的源码接收按拟承诺范围继续验收 | r3 ZIP精确1328个entry，1327份负载、461份CI输入、1264个Git blob及shared62均通过独立核对，托管执行前后CI输入摘要相同。r2公共消费者已完成返回42、旧绑定拒绝和重绑返回42。依据为[r3源码包](../dist/qi-language-source-394-r3.zip)、[r3清单](../target/verification/continuation-394-source-receiver-r3/SOURCES.json)、[r3独立审计](../target/verification/continuation-394-source-r3-independent-audit/result.json)、[托管CI](../target/verification/continuation-394-hosted-fixed-receipts/result.json)和[SDK接收](../target/verification/continuation-394-sdk-zip-receiver/result.json) |
| P0 执行与输入信任契约 | **部分闭合。** 现有SDK、值、VM及外部服务已有额度和取消控制，391补齐指定存储提交与恢复边界 | compile仍按可信源码使用。编译、降低、准备、执行、codec和外部I/O的控制范围还需形成统一可查表 | 每阶段列出输入、实际额度、取消观察点、可能部分完成的结果和恢复方法，关联成功、超额、取消及失败后复用用例。若以后接收不可信源码，再为该范围交付编译控制或进程隔离验证。依据为[SDK接口](host-sdk/README.md)、[编译入口](../crates/qi_host_sdk/src/program.rs)和[服务契约](host-sdk/APPLICATION_EXTENSIONS.md) |
| P1 业务容量 profile | **部分闭合，沿用既有容量证据。** 产品限制1000条，Map已有固定CLI/profile的整数及复合键、长字符串测量 | 对巡检真实记录长度、完整业务路径和同一产品profile的容量承诺，尚需专门验收 | 固定记录内容和profile，完成声明容量的新增、查询、编辑、删除、导出及重开核对。覆盖1000/1001业务边界，以及标题120、类别40、备注2000个Unicode scalar等已支持字段形状。记录实际成功容量、用量、拒绝原因和失败后状态。依据为[业务校验](../apps/inspection-records/src/main.qi)和[Map观测](language-reference/MAP_KEY_BOUNDARIES.md) |
| P1 包管理与 SDK 分发 | **部分闭合。** 394客户包实际通过标准库3项及消费者check/run；r2双仓源码ZIP在新目录完成单独公共SDK消费者1项通过，返回42、旧绑定拒绝及重绑返回42均已执行 | registry下载、语义版本约束求解、公开SDK发行、第三方接入机制及离线依赖包仍缺 | 本地库和双仓SDK接收已按本批范围验收。若选择公共包生态，再定义来源、锁定、摘要、版本冲突及离线错误并完成正负验收。依据为[CLI接收收据](../target/verification/continuation-394-windows-receiver-cli-first/result.json)、[SDK接收收据](../target/verification/continuation-394-sdk-zip-receiver/result.json)、[本地包契约](language-toolchain/README.md)和[包加载器](../crates/qi_cli/src/project.rs) |
| P1 编辑器精确语义与调试信息 | **部分闭合，391保持既有范围。** 顶层与限定成员LSP、未保存文档、UTF-16及slot调试已有实际回归 | 局部、参数、字段、match绑定精确索引，异步分析与源变量名映射仍待扩展。fmt为缩进格式器 | 按实际选择补齐局部跳转与遮蔽、未保存内容、UTF-16及依赖URI验证。源变量名、rename或references在交付对应实现后逐项验收。依据为[工具范围](language-toolchain/README.md)和[扩展说明](../editors/vscode-qi/README.md) |
| P1 平台发布与运行矩阵 | **部分闭合。** 394新Windows客户包在本机全新中文目录完成12+8阶段及CLI11命令验收，新双ABI Debug APK在API35 x86_64模拟器完成九阶段。385独立云电脑结果继续保留 | 新候选包的独立目标运行、物理arm64及实际16KiB页设备运行，其他OS/架构按产品范围决定 | 对每个拟承诺环境保存制品及设备身份，实际核对启动、存储、权限、文件选择、生命周期和旧数据。物理手机按用户安排恢复。依据为[394 Windows接收](../target/verification/continuation-394-windows-receiver-first/result.json)、[Android交付](../target/verification/continuation-394-android-delivery.json)和[385云环境核验](../target/verification/continuation-385-cloud-final-independent-audit.json) |
| P1 应用发行与数据演进 | **部分闭合。** 391补齐指定强杀、真实提交错误、Unknown恢复和外来WAL保全；394客户包和双ABI Debug APK已有实际本机/模拟器运行收据。当前交换和存储版本均为1 | 旧数据升级专项、升级失败中止及备份回滚验收继续待完成。公开渠道签名、自动更新和未来数据迁移机制按渠道建设 | 候选包以数据副本完成旧v1载入、变更、导出、重开、升级失败中止及备份回滚核对。未来存储版本变化时交付可执行迁移及失败恢复。依据为[恢复边界](inspection-records/STORAGE_RECOVERY_391.md)、[升级政策](RELEASE_COMPATIBILITY_391.md)和本轮候选接收收据 |
| P2 语言边界扩展 | **仍有缺项，391保持语言语义范围。** 现有泛型、函数值和容器可用 | 直接嵌套List、部分固定容器元素、函数相等、Qi源码async/spawn和通用外部C ABI导入语法仍待按需要建设 | 每个实际消费者失败场景单独确定类型、求值、预算、制品版本和错误语义，再交付真实Qi源码及宿主消费者验收。依据为[语言参考](language-reference/REFERENCE.md)和[函数值契约](language-reference/FUNCTION_VALUES.md) |
| P2 长期外部使用证据 | **仍缺外部长期证据。** 已有内部消费者、跨平台巡检及固定公共SDK调用方 | 外部团队独立接入、持续运行、版本升级、故障响应与维护工时记录仍需实际使用积累 | 在选定发布范围安排独立接入与升级试用，记录环境、版本、问题、诊断耗时、有效维护工时及兼容结果，持续更新支持范围。依据为[SDK接入方式](host-sdk/README.md)和[语言选择比较](LANGUAGE_COMPARISON_388.md) |

## 394本轮交付进度

| 本轮工作 | 当前状态 | 最终归集内容 |
| --- | --- | --- |
| Windows当前源码客户包 | 本机新目录接收已完成 | [qi-inspection-394.zip](../dist/qi-inspection-394.zip)解压至`F:\Qi候选接收 394\Windows 客户包\qi-inspection-394`，实际通用12阶段和规则8阶段通过，收据标明development_machine。包内CLI完成11命令验收，含示例、标准库3项、消费者、v10至v13制品、未知版本及截断的预期拒绝。依据为[UI接收](../target/verification/continuation-394-windows-receiver-first/result.json)和[CLI接收](../target/verification/continuation-394-windows-receiver-cli-first/result.json) |
| Android双ABI Debug APK | 交付及模拟器九阶段已完成，物理arm64用户暂缓 | [新APK](../dist/qi-inspection-android-394.apk)包含arm64-v8a和x86_64，SHA256为`3394cecaba548e0c29afa19346d97234d458a3015c3ed986baeb61c00f6e3f83`。API35 x86_64模拟器第二次运行九阶段通过。首次运行因settings服务尚未就绪在0阶段失败，原记录保留。实际16KiB页设备仍未运行。依据为[交付收据](../target/verification/continuation-394-android-delivery.json)、[二次UI](../target/verification/continuation-394-android-ui-second/result.json)和[首次失败](../target/verification/continuation-394-android-ui-first/result.json) |
| 开发者源码候选包 | 本批选择范围已闭合，r3已交付 | [qi-language-source-394-r3.zip](../dist/qi-language-source-394-r3.zip)为2292899字节，SHA256为`8011db7c16b88cde90851b1f26af89cbfb15bab1f8219fd1f5f8a2ed64ad5b5f`，清单SHA256为`501a7dc77eda0bc941dc90ff0e1dfbf2a2ee57a48255e10f8c609ef5317c080e`。r3独立审计3198通过、0失败，核对ZIP、全新接收副本、CI输入、shared与Git blob。r3对应child commit的真实托管七包336/0/10及policy103通过。r2全新中文目录CI与单独SDK消费者接收作为本机记录归档。依据为[r3冻结收据](../target/verification/continuation-394-source-r3-finalization/result.json)、[独立审计](../target/verification/continuation-394-source-r3-independent-audit/result.json)、[托管收据](../target/verification/continuation-394-hosted-fixed-receipts/result.json)、[r2本机CI](../target/verification/continuation-394-clean-source-r2-final/result.json)及[SDK收据](../target/verification/continuation-394-sdk-zip-receiver/result.json) |
| 私有候选仓库与提交 | 仓库已创建，root及child commit均已推送 | [私有qi-language仓库](https://github.com/sulinaillqw-cpu/qi-language)的root commit为`aea0b441ce6e9c5afc416406f8bbce5a0fc6ccf6`，其child commit为`99de5bb54b4b60655a2862ef3d168d7779c1d68b`，tree为`f869dbe14494adf006965848bdac939e9e5f67bc`。child的1264个blob与r3源码清单逐字节匹配，真实push触发main分支成功运行。依据为[root提交核对](../target/verification/continuation-394-git-candidate-third/result.json)、[私有属性核对](../target/verification/continuation-394-hosted-first/repository-verified.stdout.log)、[child冻结收据](../target/verification/continuation-394-source-r3-finalization/result.json)和[实际托管收据](../target/verification/continuation-394-hosted-fixed-receipts/result.json) |
| 托管CI接入与运行 | 修复后的真实托管核心回归已通过，两个可选UI job为skipped | [run 43717567532](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43717567532) attempt 1完成于UTC 13:18:44，绑定child commit `99de5bb54b4b60655a2862ef3d168d7779c1d68b`。七包336通过、0失败、10 ignored，policy103及shared62通过。461份CI输入逐项及执行前后摘要均为`ad5dedbc355f7ad1d4f1ad4d52c1274285d2a271ee4514dcbafcdf8cbdc450e3`。原始API、job日志、run logs及artifact均已归集，artifact 14162314849为120506字节，下载摘要与API匹配，最终捕获核对12通过、0失败。依据为[最终托管收据](../target/verification/continuation-394-hosted-fixed-receipts/result.json)及[首次托管失败](../target/verification/continuation-394-hosted-receipts/result.json) |
| Java系统I/O诊断 | 本轮诊断已完成，历史物理原因未定 | 11个新JVM执行13轮、367项原断言全部通过，342个静态expected数据库及4个存储专项数据库通过只读审计。Windows自有进程I/O、PDH和4份JFR已归档，最长COMMIT为6.9696ms。历史约75秒延迟在本批未复现，人工有效工时为null。依据为[诊断报告](../verification/inspection-records/comparisons/java-system-io/JAVA_SYSTEM_IO_394.md)和[最终机器收据](../target/verification/continuation-394-java-system-io-recovered-first/completion-receipt.json) |
| 当前发布缺口清单 | 本地最终版已回填Windows、Android、r2接收、r3源码、Java及真实托管结果 | 388十一项映射及391固定材料作为基线，源码包、候选提交和本地检查点中的较早文档按各自冻结时间点登记。本轮新增完成范围为源码交付及真实托管核心回归，平台托管UI和表中其余缺口按对应范围继续验收 |

源码干净目录首轮CI在11项存储父测试的证据目录检查处失败，错误设置的输出目录位于接收workspace之外。首轮源码输入摘要前后一致，改用接收工程自身`target/verification`目录后，首版第二轮336通过、0失败、10 ignored。依据见[首轮失败](../target/verification/continuation-394-clean-source-ci/result.json)、[存储原始日志](../target/verification/continuation-394-clean-source-ci/qi_inspection_core.log)和[首版恢复成功](../target/verification/continuation-394-source-receiver/qi/target/verification/ci-394-clean-second/result.json)。

候选Git提交前的blob字节核对另发现checkout属性会归一化冻结policy.json的换行。随后仅修正`.gitattributes`的字节保全属性，8份CI文件及运行时/测试源码身份继续匹配，生成r2源码包。r2从实际ZIP全新解压后再次通过完整CI与SDK接收，CI输入摘要前后均为`33f07971986d72581ea4f07ff274d945d5840879f85e4c938478ad1c510a5778`。首版ZIP及其原始证据保留。依据见[属性修正回执](../target/verification/continuation-394-ci-attributes-final/result.json)、[r2 ZIP审计](../target/verification/continuation-394-source-zip-audit-r2/result.json)和[r2完整CI](../target/verification/continuation-394-clean-source-r2-final/result.json)。

首次推送曾因OAuth缺workflow scope被拒绝，后续授权成功并实际触发[run 43715983149](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43715983149)。该次运行的application_runner共14项测试中7项通过、7项失败，已在本机真实Windows 8.3短TEMP目录复现同7项失败。测试Scratch fixture修复了临时目录创建后的规范化和清理身份检查，修后短TEMP与正常TEMP均14项通过、0 ignored、0 filtered。r3修改该fixture及工作流TEMP打印两份文件，child commit随后完成真实托管七包CI。早期拒绝和首次失败均有原始记录。依据见[推送拒绝](../target/verification/continuation-394-hosted-second/result.json)、[首次托管失败](../target/verification/continuation-394-hosted-receipts/result.json)、[本机前后对照](../target/verification/continuation-394-hosted-path-fix/result.json)和[修复后托管成功](../target/verification/continuation-394-hosted-fixed-receipts/result.json)。

首次失败运行缺少实际TEMP值记录。新成功运行打印的.NET `[IO.Path]::GetTempPath()`值为`C:\Users\runneradmin\AppData\Local\Temp\`，该值各组件均无`~`。Rust `std::env::temp_dir()`的直接观测仍缺，首次托管失败的具体TEMP机制保留待证。真实8.3短TEMP的本机前后对照与修复后的托管成功各有收据。依据见[本机复现范围](../target/verification/continuation-394-hosted-path-fix/result.json)、[新run原始job日志](../target/verification/continuation-394-hosted-fixed-receipts/raw-core-job-132822294887.log)和[托管最终核对](../target/verification/continuation-394-hosted-fixed-receipts/result.json)。

本地证据检查点已独立核对5951份文件、62个artifact身份，129项检查通过、0失败。8份可变文档的当时字节已映射到冻结副本，当前文档属于后续托管收尾时间点。r3源码与child commit另有3198项独立核对通过、0失败。依据见[本地检查点](../target/verification/continuation-394-evidence-local.json)、[本地独立审计](../target/verification/continuation-394-local-index-audit/result.json)、[8份文档冻结映射](../target/verification/continuation-394-local-document-freeze/MANIFEST.json)和[r3独立审计](../target/verification/continuation-394-source-r3-independent-audit/result.json)。

本轮Android自有只读AVD已按原PID、启动ticks及进程身份核对后关闭，收据记录`identity_verified=true`和`exit_observed=true`。[关闭收据](../target/verification/continuation-394-emulator/cleanup.json)

## 下一批可验收交付

394已完成Windows客户包的本机UI/CLI接收及r2源码ZIP的干净目录核心CI/SDK接收。临时目录fixture修复后已完成r3源码交付和真实托管核心CI，后续围绕平台托管UI、独立目标升级、实际容量和消费者反馈安排交付。本表保留对应完成条件，已执行部分复用本轮收据。

| 顺序 | 交付内容 | 验收输入与完成条件 |
| --- | --- | --- |
| 1 | 当前源码Windows候选包与接收说明 | 394客户包已收录桌面程序、CLI、VSIX、标准库、规则和391兼容/存储说明，实际完成中文及空格新目录通用12阶段、规则8阶段和CLI11命令。后续用历史v1数据副本核对升级、载入、变更、导出、重开、revision及备份回滚，记录包与执行文件摘要 |
| 2 | 成套源码与独立SDK消费者 | 本批r2源码包与实际ZIP新目录接收已完成，locked核心CI336通过，单独公共消费者核对返回42、重编译后旧绑定拒绝及重绑返回42。后续版本继续按同一交付身份复验来源、两个lock、清单、编译及消费者兼容，离线依赖包按实际交付范围建设 |
| 3 | 执行输入与宿主服务控制表 | 为compile、lower、prepare、invoke输入/VM/输出、encode/decode和宿主服务登记控制表。选择已声明支持的正例、超额、取消、部分完成和恢复案例，记录错误分类、用量、状态及后续复用，列出仍未覆盖的输入或阶段 |
| 4 | 产品容量profile | 固定巡检记录形状、数据量和当前产品profile，核对完整业务操作及持久化结果。分别报告字段边界、记录数边界与预算边界。保留成功样本和相邻拒绝样本，记录已消耗用量以及失败后重开的一致快照 |
| 5 | 选定接收环境的升级试用 | 在可用的独立Windows目标运行本次候选包，核对旧数据副本、规则开关、导入预览失效、重开及恢复结果。记录接收者准备步骤和实际问题。托管CI按394接入结果继续，物理arm64沿用用户暂缓安排 |

这些交付在现有业务和SDK入口上验收。包生态、编辑器新语义、其他OS和新增语言特性根据真实软件需求进入后续批次。

## 平台和持续使用范围

| 环境或事项 | 当前证据 | 后续条件 |
| --- | --- | --- |
| Windows x64开发机 | 394新客户包在全新中文及空格目录完成通用12阶段、规则8阶段和CLI11命令，[实际入口与身份](../target/verification/continuation-394-windows-receiver-first/result.json)已登记 | 新候选包的独立目标接收与升级试用继续归集 |
| 独立Windows云电脑 | 385包及其独立核验收据保留 | 对新的候选包执行接收和升级验收，环境关系与开发机分别记录 |
| Android API35 x86_64模拟器 | 394新双ABI Debug APK九阶段通过，覆盖新增、编辑、筛选、重启、picker旋转、导出旋转/进程重建及取消清理，[交付身份](../target/verification/continuation-394-android-delivery.json)已登记 | 完成、导入、删除和公开发行分别按实际需求验收 |
| Android物理arm64 | 用户暂缓。394 APK包含arm64-v8a库及对应静态对齐证据 | 用户恢复手机验收后，记录当前制品与实际设备运行 |
| 实际16KiB页设备 | 尚无实际运行收据 | 在目标设备记录页大小、安装、启动、数据和生命周期结果 |
| iOS、Linux、macOS产品发行 | 当前清单尚无对应产品实际验收 | 进入拟支持范围后建立相应构建、运行和升级证据 |
| 公开渠道、签名和更新 | 394 Android候选继续使用Debug签名，Windows候选登记为development_candidate，当前政策列明开发支持范围 | 选择实际渠道后交付签名身份、密钥管理、包验证及升级恢复流程 |
| 长期运行和外部维护 | 已有内部业务与诊断记录 | 通过独立接入、持续使用和升级记录积累问题率、诊断时间及维护工时 |

## 打包入口与本轮内容核对

394构建入口接受`Platform`、`OutputDirectory`和`CargoPath`。Windows分支在新输出目录按`--locked`同时构建CLI与桌面程序，并记录static CRT构建请求。PE导入表检查另由`inspect-windows-imports.py --build-output --readobj`核对实际程序身份和动态CRT导入。本轮客户包清单已记录两程序static CRT检查通过，运行结果关联本机新目录接收收据。入口见[build-candidate.ps1](../verification/releases/394/build-candidate.ps1)和[导入检查](../verification/releases/394/inspect-windows-imports.py)。

394 Windows包装器接受`--build-directory`、`--output-directory`和`--editor-template`，可附`--source-inventory`与`--toolchain-receipt`。它收录本次EXE、CLI、工具/语言/SDK文档、标准库、385规则说明、391兼容与存储政策、v10至v13冻结制品及四个冻结caller，使用当前编辑器显式源码集合重建VSIX，生成新目录、ZIP、BUILD_INFO逐文件清单与外部package-receipt。依据见[候选包装器](../verification/releases/394/package-windows-candidate.py)和[394入口说明](../verification/releases/394/README.md)。

394 Windows接收入口显式接受`BundleDirectory`、`OutputDirectory`和`PythonPath`，可附外部`PackageReceipt`和`TargetRelation`。`Preflight`核对包内容与冻结输入并执行Python探针，收据保留`passed=false`与`ui_status=not_run`。实际验收继承冻结helper的12个通用阶段和8个规则阶段，并核对程序及清单身份。本轮实际接收20阶段通过。入口见[verify-windows-candidate.ps1](../verification/releases/394/verify-windows-candidate.ps1)。

394客户CLI接收入口接受`--bundle`和`--output`，执行hello示例check/run、标准库test、消费者check/run、v10至v13四份冻结制品及未知v14/截断v13两项拒绝检查，共11个命令。每个命令保留实际返回码和输出摘要，标准库另核对实际3项通过，执行前后核对包内容身份。本轮接收收据为passed。入口见[verify-candidate-cli.py](../verification/releases/394/verify-candidate-cli.py)。

394开发者源码入口接受`--output`和`--ci-inventory`，可附`--baseline-inventory`与`--archive`。它按明确文件集合生成相邻Qi/shared源码、两个lock、开发者接收说明和SOURCES逐文件摘要，可输出ZIP。r2实际ZIP解压到全新中文目录后已通过locked七包CI与单独公共SDK消费者，规范副本保留原执行路径，111份收据及日志逐字节复制另有回执。r3进一步交付测试fixture修复和工作流TEMP观察，1327份负载与child commit身份完成独立核对，对应真实托管核心CI通过。入口见[stage-source.py](../verification/releases/394/stage-source.py)、[r2收据复制核验](../target/verification/continuation-394-clean-source-r2-final/copy-receipt.json)、[r3交付核对](../target/verification/continuation-394-source-r3-independent-audit/result.json)和[托管结果](../target/verification/continuation-394-hosted-fixed-receipts/result.json)。

394 Android构建沿用同一`build-candidate.ps1 -Platform Android`入口，显式提供SDK、NDK和JavaHome，在独立staging组装arm64-v8a与x86_64库及Debug APK。`inspect-android-apk.py --build-output --aapt`核对已有APK的包身份、双ABI库摘要和ELF PT_LOAD静态对齐，并单独保留检查收据。本轮已交付新APK并完成API35 x86_64模拟器九阶段，物理arm64继续沿用用户暂缓安排。入口见[Android APK检查](../verification/releases/394/inspect-android-apk.py)。

385/388入口保留其历史身份说明。原Windows包装脚本默认需求号为382，按需求号寻找规则说明；388一键验收包装器固定核对385产品的40文件身份并生成388入口。既有通用验收包装器读取输入包BUILD_INFO，原Android构建脚本包含向工程jniLibs复制库的步骤。历史入口见[原Windows包装器](../verification/inspection-records/package-windows.ps1)、[388一键包装器](../verification/inspection-records/package-windows-acceptance-one-click.ps1)、[原通用验收包装器](../verification/inspection-records/package-windows-acceptance.ps1)和[原Android构建脚本](../verification/inspection-records/build-android.ps1)。
