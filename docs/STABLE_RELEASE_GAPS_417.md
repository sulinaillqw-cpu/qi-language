# Qi 当前发布缺口与验收目标

需求417，核对日期2026-11-16。本清单沿用408的十一项主题，更新本轮Windows新版交付、记录删除、精确语义跳转和依赖版本管理的实际进度。当前源码完整本机CI已通过七Qi包366项、0失败、10项登记ignored，shared VM门禁15项与policy103通过。删除8项、前端navigation4项、真实LSP9项及真实CLI依赖9项均已进入本轮完整回归。新版Windows最终包为417-r2，本机实际通用12、规则8、删除6和1000条长备注4阶段GUI共30阶段通过，包内CLI11命令及同机分离目录离线接收10命令、33项核对通过。[417实施计划](CONTINUATION_417_PLAN.md)、[最终本机CI](../target/verification/continuation-417-core-ci-second/result.json)、[408冻结清单](STABLE_RELEASE_GAPS_408.md)

408的本机与真实托管分别完成七Qi包342/0/10、shared VM15/0及policy103，绑定源码提交`fb28104893e96b7767db896f7d36f947d2938761`与run 43804867466。394 Windows包及其本机20阶段UI、11命令CLI，394 Android双ABI Debug APK及模拟器九阶段均保留原交付身份。417的当前源码、包、运行环境和CI按新收据登记。[408结果](CONTINUATION_408_RESULTS.md)、[408真实托管收据](../target/verification/continuation-408-hosted-receipts/result.json)、[394发行记录](STABLE_RELEASE_GAPS_394.md)

## 417四项工作的当前事实

| 本轮工作 | 当前状态 | 已有证据与待完成范围 |
| --- | --- | --- |
| 新版Windows包及实际软件验收 | 417-r2已交付，本机实际GUI30阶段与CLI11命令通过 | 新包包含408备注规则容量修复和417新增产品能力。实际桌面启动、增改查询、存储失败重试、导入导出、规则、删除及1000条合法长备注均按r2 EXE身份验收。[最终包](../dist/qi-inspection-417-r2.zip)、[通用12阶段](../target/verification/continuation-417-windows-generic-second/result.json)、[规则8阶段](../target/verification/continuation-417-windows-rules-first/result.json)、[删除6阶段](../target/verification/continuation-417-windows-delete-first/result.json)、[长备注4阶段](../target/verification/continuation-417-windows-capacity-first/result.json)、[CLI11命令](../target/verification/continuation-417-windows-cli-first/result.json) |
| 删除记录的事务、导出、重开和失败状态 | 当前源码核心8项与r2实际GUI6阶段通过 | Delete追加到Qi命令并通过Engine、Session和Store保存入口。核心覆盖预览失效、取消边界、并发冲突和丢回执恢复。实际GUI覆盖取消删除、提交busy保持旧库、释放锁重试单次提交、导出重开和后续新增ID。Android确认删除入口完成源码接入与Kotlin编译。[删除说明](inspection-records/DELETE_417.md)、[8项原始日志](../target/verification/continuation-417-delete-second/cargo.log)、[实际删除GUI](../target/verification/continuation-417-windows-delete-first/result.json) |
| 局部、参数、字段的精确跳转 | 当前完整回归中前端navigation4项、真实LSP9项均通过 | 语义分析输出精确标识符及声明token映射，覆盖词法绑定、参数、局部赋值、循环、match、闭包捕获和名义类型字段。首次依赖import fixture失败与遮蔽alias错误fallback已修正并进入第二轮完整回归，旧失败记录保留。[当前完整CI](../target/verification/continuation-417-core-ci-second/result.json)、[当前CLI原始日志](../target/verification/continuation-417-core-ci-second/qi_cli.log)、[首次LSP失败](../target/verification/continuation-417-core-ci-first/qi_cli.log) |
| semver、锁文件和离线安装 | 源码CLI9项及r2包内CLI离线接收10命令、33项核对通过 | 本地catalog与路径来源支持semver、传递约束回溯、`qi.lock`、摘要缓存和离线bundle安装。同一Windows开发机第二新目录实际完成原catalog不可用后的离线安装与运行、重复安装和篡改拒绝。公网registry、远程下载、包签名与公开SDK发行仍属后续范围。[包管理说明](language-toolchain/PACKAGES_417.md)、[9项CLI日志](../target/verification/continuation-417-dependencies-second/cargo.log)、[r2离线接收](../target/verification/continuation-417-offline-receiver/result.json) |

独立Windows云电脑继续按用户决定取消，充值与启动事项已取消。物理Android arm64沿用用户暂缓安排。当前未有417独立云电脑或物理arm64运行收据。[408范围记录](STABLE_RELEASE_GAPS_408.md)

## 最终Windows包与实际运行身份

本轮最终发行物为`qi-inspection-417-r2.zip`，6674255字节，SHA256为`dd63f1d28772b1b1bbf54af37984b1272be0088d5f98fc313b35e7ba8abac047`。包内有54份payload与BUILD_INFO，共55份文件。初版417包的编辑器README沿用旧379安装措辞，r2将该段标明历史来源并重打包。初版417包继续保留，当前交付采用r2。[最终ZIP](../dist/qi-inspection-417-r2.zip)、[打包收据](../dist/qi-inspection-417-r2.package-receipt.json)

| 包内程序或扩展 | 字节 | SHA256 |
| --- | --- | --- |
| Qi巡检记录.exe | 11636224 | `52a1d8e320c8368a21228880b87fd2cd54d7441e86b62c91dee1d8305d300f67` |
| qi.exe | 3526656 | `dfa728c3688a9decbf7c9da0512bf643b67ebf03a58f4203622b6001b68c8966` |
| qi-language-0.1.0-417.vsix | 10578 | `b2cb00a508b6bcdc318f05245f3f498342ec33cfb529693ee67ee16723e0a34d` |

打包收据的`runtime_validation=pending`反映组装时点，实际运行由随后各项GUI和CLI收据记录。四组GUI均绑定上述r2桌面程序摘要，执行环境为本机Windows开发机。规则harness沿用旧385接口标签，运行EXE路径与摘要对应本轮417-r2。[通用GUI](../target/verification/continuation-417-windows-generic-second/result.json)、[规则GUI](../target/verification/continuation-417-windows-rules-first/result.json)、[删除GUI](../target/verification/continuation-417-windows-delete-first/result.json)、[长备注GUI](../target/verification/continuation-417-windows-capacity-first/result.json)

首次通用GUI的native foreground helper失败保留原记录。后续在独立staged harness中使用owned native dialog的ValuePattern及单次InvokePattern完成文件选择，第二轮通用12阶段通过。当前478份CI输入摘要保持`459b21a144707fdfce88365e4dafc855f833b5ab10829dc25e097d1e2f593bd8`。[首轮GUI记录](../target/verification/continuation-417-windows-generic-first/result.json)、[staged harness准备入口](../verification/releases/417/prepare-ui-harness.py)

r2包内CLI实际通过11条命令，含示例、标准库、消费者、v10至v13制品，以及未知版本和截断的预期拒绝。相同CLI在同机第二新目录完成离线接收10条命令与33项核对，返回42，安装与锁文件字节核验、重复安装和篡改拒绝均通过。[CLI接收](../target/verification/continuation-417-windows-cli-first/result.json)、[离线接收](../target/verification/continuation-417-offline-receiver/result.json)

包内扩展客户端补验显式设置`QI_TEST_BIN`为r2的`qi.exe`，记录前后CLI摘要一致。Node实际运行扩展客户端、VS Code API测试替身和包内Qi语言服务，1项通过、0失败、0 skipped，进程退出0。此前一次缺少所选server身份记录的1项通过保留历史，当前结论采用补验收据。[显式绑定补验](../target/verification/continuation-417-final-package-audit/extension-bound-result.json)、[实际Node输出](../target/verification/continuation-417-final-package-audit/extension.stdout.log)

最终制品独立审计790项通过、0失败，核对ZIP的55份文件、54份payload、展开目录、清单、478份CI来源、包内CLI与扩展源码、离线接收及394三份历史发行物身份。首轮审计误按ZIP无顶层目录解释路径，修正为实际`qi-inspection-417-r2`顶层后通过，首轮结果保留。[最终制品审计](../target/verification/continuation-417-final-package-audit/result.json)、[首轮路径假设记录](../target/verification/continuation-417-final-package-audit/result-first-zip-prefix-assumption.json)

实际长备注GUI先启用会话规则，再通过native picker预览并确认1000条记录，完成导出和关闭后重开。独立核验记录数1000、每条备注2000个Unicode scalar、revision1、storage_version1，数据库与导出全部字段与输入fixture相同。[4阶段GUI](../target/verification/continuation-417-windows-capacity-first/result.json)、[完整字段独立核验](../target/verification/continuation-417-windows-capacity-first/independent-check.json)

## 源码实现与已完成的定向验收

### 删除记录

实际Qi业务过滤指定ID，按ID保留其他记录，保留原next_id，未找到记录时返回`RecordNotFound`。Session的`Operation::Delete`进入共用apply与commit链。成功后使旧预览失效，导出和重开核对提交结果，新增继续使用已有next_id。[Qi业务](../apps/inspection-records/src/main.qi)、[命令DTO](../crates/qi_inspection_core/src/dto.rs)、[Session](../crates/qi_inspection_core/src/session.rs)、[删除测试](../crates/qi_inspection_core/tests/delete_operations.rs)

本机release定向运行8项通过、0失败、0 ignored，执行0.40秒。用例包含仅整数ID的协议要求与附加字段拒绝、首尾及全部删除、旧句柄与耗尽next_id处理、实际保存与失败后完整快照一致、提交门前取消、门后取消的真实提交结果、并发冲突及丢回执后的会话暂停与Reload恢复。[定向原始日志](../target/verification/continuation-417-delete-second/cargo.log)、[Windows确认删除源码](../crates/qi_inspection_desktop/src/ui.rs)

r2实际窗口6阶段全部通过。原记录revision1、next_id2，取消删除及提交busy时保持旧快照。释放锁后重试删除仅提交一次，revision升至2、记录为空、next_id仍为2，关闭重开和导出确认该状态。再次新增使用id2，revision为3、next_id为3，并经重开核对。[6阶段GUI收据](../target/verification/continuation-417-windows-delete-first/result.json)

### 精确语义跳转

前端通过`analyze_with_definitions`随真实作用域与类型检查收集`SourceDefinition`，将已解析的出现位置关联到精确声明token。字段按推导出的名义类型定位，闭包捕获保留原声明位置。本轮完整CI中前端navigation4项和真实LSP9项均通过、0失败，覆盖未保存文档、UTF-16位置、依赖物理URI与错误恢复。[前端入口](../crates/qi_frontend/src/lib.rs)、[索引实现](../crates/qi_frontend/src/navigation.rs)、[前端测试](../crates/qi_frontend/tests/navigation.rs)、[真实LSP测试](../crates/qi_cli/tests/lsp_cli.rs)、[最终完整CI](../target/verification/continuation-417-core-ci-second/result.json)

首次完整CI在`field_definition_uses_dependency_physical_uri_and_latest_unsaved_declaration`的诊断断言失败，LSP目标为8通过、1失败。该轮整轮结果为failed，并已保留原始日志。声明token负控、遮蔽alias的错误fallback修复及依赖import fixture修正完成后，第二轮实际完整CI通过。[首轮CI收据](../target/verification/continuation-417-core-ci-first/result.json)、[原始失败](../target/verification/continuation-417-core-ci-first/qi_cli.log)、[修复后CLI日志](../target/verification/continuation-417-core-ci-second/qi_cli.log)、[修复后前端日志](../target/verification/continuation-417-core-ci-second/qi_frontend.log)

### 本地版本解析、锁定与离线接收

`qi deps lock`和`qi deps update`解析本地catalog或路径库并安装内容快照，`qi deps bundle --out DIR`生成可携带目录，`qi deps install --offline --from DIR`校验并安装依赖。普通check、run、build、test、LSP和制品入口共用加载器，核对根清单、版本约束、包清单和实际源码摘要。[CLI命令入口](../crates/qi_cli/src/main.rs)、[依赖实现](../crates/qi_cli/src/dependencies.rs)、[工程加载器](../crates/qi_cli/src/project.rs)

本机真实CLI定向9项通过、0失败，执行0.61秒。包括最高匹配稳定版本和显式update、全局alias的传递回溯、不可满足约束与来源冲突、原catalog不可用后的离线运行、安装包和锁文件篡改拒绝、历史路径alias、预发布与包名对应、循环与清单上限，以及安装中断后原锁保留和完整缓存复用。[真实CLI测试](../crates/qi_cli/tests/dependency_cli.rs)、[9项日志](../target/verification/continuation-417-dependencies-second/cargo.log)

最终r2包的CLI完成同机分离目录接收，原catalog路径不可用后，从转交的bundle安装并实际check/run成功，输出“离线接收 😀”及42。重复安装保持原锁和包源码，篡改缓存后返回checksum mismatch并保留锁与根源码，10条命令及33项检查全部符合预期。[包内CLI离线接收收据](../target/verification/continuation-417-offline-receiver/result.json)

此处离线bundle装载Qi库的清单和源码。第三方Rust依赖与工具链的完整离线分发、网络服务和公共包发行仍需相应交付与验收。[已交付范围与限额](language-toolchain/PACKAGES_417.md)

## 对照408的十一项缺口

下表保持408原来的十一项主题和优先级，当前结果分别对应指定源码、输入与环境。

| 408原项 | 当前状态与417增量 | 剩余缺口 | 可验证的验收条件 |
| --- | --- | --- | --- |
| P0 兼容与版本策略 | **当前登记范围已有417本机完整回归。** 391兼容政策与固定caller、401两份历史v1数据库接收及408真实CI基线已有证据。417 Delete在现有命令后追加，保持既有variant顺序和数据交换格式，当前policy103与既有兼容调用方在完整CI中通过 | 后续版本、外部调用代码、实际历史发行包及未来格式迁移仍需对应输入 | 保持已登记输入与caller成功，超出reader版本明确拒绝。兼容边界变化时交付版本、受影响输入、迁移与回滚验证。[兼容政策](RELEASE_COMPATIBILITY_391.md)、[历史v1验收](inspection-records/UPGRADE_V1_ACCEPTANCE_401.md)、[417最终本机CI](../target/verification/continuation-417-core-ci-second/result.json) |
| P0 完整回归接入 CI | **417当前源码本机核心回归及Windows实际GUI已通过，托管保留408基线。** 417七Qi包366/0/10、shared VM15/0、policy103通过，478份输入前后摘要相同。删除8项、navigation4项、真实LSP9项和依赖9项进入常规CI，r2实际GUI30阶段通过。首轮LSP失败及修复成功均保留 | 417暂无真实托管运行收据。Windows/Android托管UI沿用408的skipped状态 | 对当前源码核对七包逐target、ignored、shared VM、policy及前后输入身份。托管结果按实际run、提交、日志和artifact登记。[417完整CI](../target/verification/continuation-417-core-ci-second/result.json)、[417首轮失败](../target/verification/continuation-417-core-ci-first/result.json)、[408托管基线](../target/verification/continuation-408-hosted-receipts/result.json) |
| P0 可复现源码和依赖交付 | **当前Windows包及本地离线Qi依赖接收已验收，源码生态交付继续部分闭合。** 417-r2 ZIP55份文件与展开副本、54份payload、478份CI来源通过制品审计，实际CLI11命令和同机分离目录离线10命令、33项核对通过。394源码交付与408私有Git按历史身份保留 | 第三方Rust依赖与工具链离线包仍缺，其他工具链与目标环境需实际接收 | 固定新包源码、两个Cargo lock、shared与制品身份；Qi离线依赖核对根清单、`qi.lock`、全部包摘要和离线check/run。[r2包](../dist/qi-inspection-417-r2.zip)、[790项制品审计](../target/verification/continuation-417-final-package-audit/result.json)、[离线接收](../target/verification/continuation-417-offline-receiver/result.json) |
| P0 执行与输入信任契约 | **既有控制表与417删除事务专项部分闭合。** 401登记公开入口控制边界，408产品profile明确有限额度与60秒控制。417核心覆盖提交门前后取消、失败重试、并发冲突和丢回执恢复，r2实际GUI验证busy保持旧状态及重试单次提交 | 普通SDK compile继续按可信源码使用。文件创建后write/sync故障、部分宿主I/O故障及未来不可信源码接收仍需对应专项 | 按真实入口核对错误分类、用量、完整状态和新控制对象下复用，区分提交前取消与已提交结果。[执行矩阵](EXECUTION_CONTROL_MATRIX_401.md)、[417删除回归](../crates/qi_inspection_core/tests/delete_operations.rs)、[8项结果](../target/verification/continuation-417-delete-second/cargo.log)、[实际GUI](../target/verification/continuation-417-windows-delete-first/result.json) |
| P1 业务容量 profile | **现有Windows容量与删除范围已有核心及实际GUI证据。** 408产品profile为100M指令、320M VM work、600M value work、40M stored nodes/reference copies和60秒控制。417完整CI重跑容量测试，r2实际GUI确认规则开启后1000条、每备注2000 scalar的导入、保存、导出与重开，独立核对全部字段；删除核心8项与实际GUI6阶段通过 | 新增操作和其他设备继续按实际输入与profile登记容量 | 保持120/40/2000 scalar与1000/1001业务边界，核对删除后幸存记录、next_id、revision、导出与重开，并保持失败后完整状态。[408容量](STABLE_RELEASE_GAPS_408.md)、[417长备注GUI](../target/verification/continuation-417-windows-capacity-first/result.json)、[完整字段核验](../target/verification/continuation-417-windows-capacity-first/independent-check.json)、[删除GUI](../target/verification/continuation-417-windows-delete-first/result.json) |
| P1 包管理与 SDK 分发 | **本地catalog、semver、锁定与离线安装范围已验收，包生态继续部分闭合。** 417真实CLI9项和r2包内CLI离线接收10命令、33项核对覆盖传递回溯、锁重现、摘要、原catalog不可用后的运行、篡改拒绝与中断重试 | 公网registry、远程下载、包签名、公开SDK发行、第三方接入机制及Rust依赖与工具链离线分发仍缺 | 当前交付按本地catalog与Qi库离线bundle核验。扩大公共分发范围时登记来源、下载、身份、版本冲突、摘要与失败恢复。[417使用说明](language-toolchain/PACKAGES_417.md)、[真实CLI测试](../crates/qi_cli/tests/dependency_cli.rs)、[包内CLI接收](../target/verification/continuation-417-offline-receiver/result.json) |
| P1 编辑器精确语义与调试信息 | **局部、参数、字段精确跳转的当前范围已验收，整体编辑调试仍部分闭合。** 前端navigation4项、真实LSP9项在完整CI中通过，覆盖match、循环、闭包、名义字段、精确声明token、未保存文档、UTF-16、依赖URI与错误恢复。显式绑定r2 server的扩展客户端与VS Code API测试替身补验1项通过 | 异步分析、rename、references和调试源变量名映射仍缺，fmt沿用缩进格式器 | 保持精确声明、作用域身份、未保存内容和错误恢复回归。其他编辑和调试能力逐项随实现验收。[索引实现](../crates/qi_frontend/src/navigation.rs)、[前端测试](../crates/qi_frontend/tests/navigation.rs)、[完整CI](../target/verification/continuation-417-core-ci-second/result.json)、[包内server客户端补验](../target/verification/continuation-417-final-package-audit/extension-bound-result.json) |
| P1 平台发布与运行矩阵 | **417-r2 Windows本机交付与实际GUI范围已验收，跨设备范围部分闭合。** 新r2程序完成GUI30阶段、CLI11命令及同机分离目录离线接收。Android当前源码Kotlin离线编译退出0，394 APK模拟器九阶段按历史制品保留 | 417新增Android删除UI暂无实际运行收据，本轮当前交付为Windows包。独立云电脑用户取消，物理arm64用户暂缓，实际16KiB页设备仍未运行 | 按包与设备身份核对启动、存储、权限、文件选择、规则、删除、生命周期及旧数据。其他目标按真实运行登记。[r2包](../dist/qi-inspection-417-r2.zip)、[本机通用GUI](../target/verification/continuation-417-windows-generic-second/result.json)、[Android编译](../target/verification/continuation-417-android-kotlin-second/process.json)、[394历史交付](STABLE_RELEASE_GAPS_394.md) |
| P1 应用发行与数据演进 | **同格式v1接收、417删除持久化及r2 Windows实际流程已验收，公开发行部分闭合。** 401两份历史库20项与独立19项通过。417删除核心8项及实际GUI6阶段验证保存、失败重试、next_id、导出与重开，通用GUI使用历史交换fixture完成预览、确认及完整字段核对 | 未来版本变化的迁移、迁移失败中止及恢复仍需相应实现，公开渠道签名和自动更新仍缺，当前新包独立目标试用仍缺 | 保持历史输入与备份身份，核对旧字段、revision、next_id和删除前后持久化。未来迁移与渠道发布按实际版本和签名流程验收。[历史升级](inspection-records/UPGRADE_V1_ACCEPTANCE_401.md)、[417删除GUI](../target/verification/continuation-417-windows-delete-first/result.json)、[通用GUI](../target/verification/continuation-417-windows-generic-second/result.json) |
| P2 语言边界扩展 | **仍有缺项，沿用现有语言语义。** 泛型、函数值和容器已有使用，417精确跳转随当前语义记录来源 | 直接嵌套List、部分固定容器元素、函数相等、Qi源码async/spawn和通用外部C ABI导入语法仍待实际消费者推动 | 对每个实际消费者明确类型、求值、预算、制品版本和错误语义，交付真实Qi源码与宿主验收。[语言参考](language-reference/REFERENCE.md)、[函数值契约](language-reference/FUNCTION_VALUES.md) |
| P2 长期外部使用证据 | **仍缺外部长期证据。** 内部消费者、跨平台巡检、固定SDK caller、发行接收与诊断记录继续归档 | 外部团队独立接入、持续运行、版本升级、故障响应及维护工时仍需实际使用积累 | 按实际发布范围记录环境、版本、问题、诊断耗时、有效维护工时和兼容结果。[SDK接入](host-sdk/README.md)、[语言选择比较](LANGUAGE_COMPARISON_388.md) |

## 实际运行记录与后续回填

| 环境及入口 | 当前实际结果 | 证据 |
| --- | --- | --- |
| 417本机删除定向 | release 8通过、0失败，0.40秒，Cargo退出0 | [原始日志](../target/verification/continuation-417-delete-second/cargo.log)、[过程收据](../target/verification/continuation-417-delete-second/process.json) |
| 417本机前端与真实LSP | 最终完整CI中navigation4通过、LSP9通过，0失败 | [前端原始日志](../target/verification/continuation-417-core-ci-second/qi_frontend.log)、[CLI原始日志](../target/verification/continuation-417-core-ci-second/qi_cli.log)、[完整收据](../target/verification/continuation-417-core-ci-second/result.json) |
| 417本机依赖管理定向 | 真实CLI9通过、0失败，0.61秒，Cargo退出0 | [原始日志](../target/verification/continuation-417-dependencies-second/cargo.log)、[过程收据](../target/verification/continuation-417-dependencies-second/process.json) |
| 417本机首次完整CI | failed，在LSP9项中8通过、1失败后中止；shared VM15通过。输入前后摘要均为`d234b66f6ba2f81eee248e10dae3a592e2e8aa7162bea833059203c50265d1e0` | [原始整轮收据](../target/verification/continuation-417-core-ci-first/result.json)、[LSP失败日志](../target/verification/continuation-417-core-ci-first/qi_cli.log) |
| 417当前源码最终完整CI | 本机七Qi366通过、0失败、10项ignored；shared VM15通过、policy103通过。478份输入前后摘要均为`459b21a144707fdfce88365e4dafc855f833b5ab10829dc25e097d1e2f593bd8`，完成于UTC 2026-11-16 05:45:13，hosted_run=false | [完整CI收据](../target/verification/continuation-417-core-ci-second/result.json)、[policy收据](../target/verification/continuation-417-core-ci-second/compatibility-result.json) |
| 417 Android Kotlin编译 | 离线`:app:compileDebugKotlin`退出0，约125.45秒。首轮JAVA_HOME路径问题保留原记录 | [编译过程](../target/verification/continuation-417-android-kotlin-second/process.json)、[实际编译日志](../target/verification/continuation-417-android-kotlin-second/compile.log) |
| 417最终Windows包 | r2 ZIP6674255字节，SHA256为`dd63f1d28772b1b1bbf54af37984b1272be0088d5f98fc313b35e7ba8abac047`，制品独立审计790/0 | [最终包](../dist/qi-inspection-417-r2.zip)、[制品审计](../target/verification/continuation-417-final-package-audit/result.json) |
| 417本机实际Windows GUI | 通用12、规则8、删除6、1000条长备注4，共30阶段passed；四组r2桌面EXE摘要均为`52a1d8e320c8368a21228880b87fd2cd54d7441e86b62c91dee1d8305d300f67` | [通用](../target/verification/continuation-417-windows-generic-second/result.json)、[规则](../target/verification/continuation-417-windows-rules-first/result.json)、[删除](../target/verification/continuation-417-windows-delete-first/result.json)、[容量](../target/verification/continuation-417-windows-capacity-first/result.json)、[完整字段核验](../target/verification/continuation-417-windows-capacity-first/independent-check.json) |
| 417包内CLI与离线接收 | CLI11命令符合预期。同机第二新目录离线接收10命令、33项核对通过，CLI摘要前后保持`dfa728c3688a9decbf7c9da0512bf643b67ebf03a58f4203622b6001b68c8966` | [CLI接收](../target/verification/continuation-417-windows-cli-first/result.json)、[离线接收](../target/verification/continuation-417-offline-receiver/result.json) |
| 417扩展客户端补验 | 显式QI_TEST_BIN指向r2，实际服务加VS Code API测试替身，Node1通过、0失败，CLI前后身份相同 | [来源绑定收据](../target/verification/continuation-417-final-package-audit/extension-bound-result.json)、[Node输出](../target/verification/continuation-417-final-package-audit/extension.stdout.log) |
| 417真实托管 | 当前无本轮运行收据 | 408真实托管按其源码提交保留 |
| 408真实托管基线 | 七Qi342/0/10、shared VM15/0、policy103，run 43804867466 | [冻结托管收据](../target/verification/continuation-408-hosted-receipts/result.json) |
| 独立云电脑与物理arm64 | 云电脑用户取消，物理arm64用户暂缓 | [408范围登记](STABLE_RELEASE_GAPS_408.md) |

本表已归集417当前源码完整本机CI、r2最终Windows包、30阶段实际GUI、包内CLI、离线接收与显式绑定扩展补验。417当前暂无真实托管运行或新Android APK运行收据，独立目标与物理设备范围按表中实际安排登记。原394发行包、408清单及各轮失败记录按原身份保留。

