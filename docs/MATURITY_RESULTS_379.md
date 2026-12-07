# Qi 需求379交付与实测结果

2026-11-14。覆盖P1数据与会话、真实共用夹具、语言表达、宿主SDK、开发工具、双平台巡检软件、兼容与容量画像，以及参考文档和本地标准库。

## 本地交付

| 产物 | 用途 |
| --- | --- |
| [Windows便携ZIP](F:/qi语言/dist/qi-inspection-379.zip) | 解压后运行Qi巡检记录.exe，包含静态CRT的CLI、文档、本地库、示例及VSIX |
| [Windows程序](F:/qi语言/dist/qi-inspection-379/Qi巡检记录.exe) | 当前用户本地SQLite记录库，支持--data-dir |
| [Android APK](F:/qi语言/dist/qi-inspection-android-379.apk) | minSdk26、双ABI，优化Rust运行库，Android debug签名 |
| [VS Code扩展](F:/qi语言/dist/qi-language-0.1.0-379.vsix) | .qi识别、诊断、补全、Hover、跳转与源码断点调试 |

Windows便携包6,568,293字节，主程序11,410,944字节。APK10,773,391字节。Gradle增量包中的历史ZIP空洞经clean重建移除，重建前后每个ZIP条目的内容SHA256完全一致。

Android APK SHA256为98162babde7555f7788af2f867807b9010411ee257222c18b21366e65cf9ac3b。Windows程序SHA256为c5140011c91c93894798f39a5d3d373fda37cb9d85aa033cb5da3f5334dd5198。逐文件身份位于Windows包内BUILD_INFO.json，完整交付身份与源码库存位于target/verification/maturity-379-evidence.json。

## 已实现的功能

- 语言提供短路逻辑、Unicode转义、结构相等、模块与名字隔离、泛型、局部按值捕获闭包、Map和有限Float。前端、lowering、verifier、普通VM、checked VM及v12 codec共同接线。
- P1提供严格JSON、SQLite原子提交、revision冲突与重新载入、预览候选绑定、提交门限取消、提交结果核对、generation句柄与真实进程中断恢复。
- SDK提供可复用Typed/Application编译、受检函数绑定和调用、值适配、文件、时间、JSON、HTTP和SQLite。Qi源码可直接调用新增四种Application服务。
- CLI提供build、制品运行、test、fmt、pack、JSON诊断、LSP、DAP及实际执行用量。qi_std 0.1.0提供泛型List与Unicode文本工具。
- Windows与Android共用巡检Qi业务源码，提供表单、状态、筛选、自动保存、恢复替换、导出与重新载入。Android导出支持选择器期间旋转及应用进程重建。

## 验证结果

| 范围 | 最终结果及证据 |
| --- | --- |
| 共享七包 | 471项通过，maturity-shared-all-tests-third.log |
| Qi七包 | 281项通过，maturity-qi-final-tests.log |
| 显式release边界 | 5项通过，maturity-release-capacity-boundaries.log |
| 10000条研究补测 | capacity_resource_profiles通过，maturity-capacity-10000-final.log |
| 共用产品夹具 | 实际Qi执行全部74快照、25操作步，逐字段核对静态期望 |
| CLI | 69项，包含LSP6项、真实DAP3项及工具/语言17项 |
| SDK | 16项，包含实际Qi调用时间/JSON/HTTP/SQL、SQL状态恢复和只读查询约束 |
| VS Code | 真实宿主11项通过，VSIX隔离安装通过，发布CLI客户端测试通过 |
| 本地标准库 | 库test3项、消费者test1项，源码/制品/pack及脱离项目目录运行通过 |
| Windows UI | 发布EXE12步通过，含原生选择器、重启、跨端往返和真实保存失败/草稿重试 |
| Android UI | 最终APK的9阶段完整流程通过，含旋转、后台kill后重建、缓存清理 |
| 交付ZIP | 解压后35个文件身份通过，PATH只含Windows系统目录时check/run/build/fmt及System32制品运行通过 |

Rust独立测试合计757项。10000条补测和单独Map采样复用了既有测试入口。4个标为ignored的辅助入口由父用例调度真实子进程。尝试过程及最终通过日志均有单独路径。

共享v10/v11回归与golden通过，新增v12保存有限Float位模式及新服务operation。历史编码入口拒绝其版本无法表示的新能力。Windows发布EXE的直接导入表只包含Windows系统库。

## 实际跨端流程

~~~mermaid
flowchart LR
    W[Windows窗口导出] --> A[Android恢复和编辑]
    A --> E[Android导出]
    E --> R[Windows窗口预览恢复和再次导出]
    R --> J[独立JSON逐字段核对]
~~~

Windows输入来自windows-ui-379-release-final/output/window-export.json。cross-platform-379-gui-final-second将原文件交给最终APK中的JNI核心，Android修改标题、状态及备注后导出。windows-ui-379-cross-final通过原生打开对话框恢复此Android文件，再原生导出。独立Python解析器确认id、next_id、中文、emoji、resolved和精确CRLF一致。

最终Android UI证据为android-ui-379-release-final-second/result.json。包含364条ADB命令及XML、截图、SQLite副本和两份导出JSON，APK哈希与交付文件一致。后台应用旧PID10455变为11397，文件选择器返回后成功重建并保存。导出完成及取消后私有候选缓存为空。

Windows最终补强为windows-ui-379-storage-retry-final-second/result.json。独立Python SQLite连接以BEGIN及SELECT持有SHARED读锁，使实际GUI编辑的COMMIT发生锁冲突。界面显示保存失败，标题、类别、状态和精确CRLF草稿保留，旧revision与负载字节SHA保持。释放读锁后通过同一保存按钮重试，revision只增加一次，候选完整提交，随后跨端导入导出通过。

## 容量与性能画像

以下为本机单次release内核调用，包含受检值适配，计量范围见SDK。SQLite提交、窗口启动与文件选择器另行验收。

| 数据量与操作 | 本次耗时 | 结果 |
| --- | --- | --- |
| 1000条恢复 | 157166微秒 | 成功，824767条VM指令 |
| 1000条全表筛选 | 17213微秒 | 成功 |
| 1000条编辑 | 50787微秒 | 成功 |
| 10000条恢复尝试 | 10404微秒 | Run阶段RecordLimitExceeded，90条VM指令，完整输入/执行/输出计量 |

首版业务容量为1000条。10000条输入已完成实际扩容研究，本次结果固定了现有容量拒绝行为。

Map使用默认CLI100000指令/1000毫秒配置。10键插入成功，指令1658、执行work5764、值work9134。100与1000键案例均在100000条指令处返回LYI5021，并保留实际用量。原始采样为maturity-map-metrics.log。

## 已确认的边界

- 闭包为局部捕获与静态调用。逃逸、返回、存储及运行时函数参数需要后续函数值表示。
- 泛型使用有限推断和有预算的单态化。Map查询O(n)，更新重建最坏O(n²)，连续不同键插入可达O(n³)。Float采用有限f64。
- 当前依赖为本地path。registry、远程获取、版本求解和独立预编译库链接需要后续实现。
- DAP当前支持普通Typed入口，参数和局部按slot展示。Application网关调试和源码变量名元数据需要后续实现。
- Windows实测目标为本开发机，Android为API35 x86_64模拟器。arm64真机、独立干净Windows机及厂商矩阵需要可用目标。APK采用debug签名，正式签名身份需要发布时确定。
- 资源控制为合作式检查，阻塞IO取消观察受传输超时影响。全面长期负载、OS总堆画像、第三方包采用和跨组织维护需要后续实际记录。

开发文档与完整语义见[语言参考](F:/qi语言/docs/language-reference/REFERENCE.md)、[工具指南](F:/qi语言/docs/language-toolchain/README.md)、[SDK](F:/qi语言/docs/host-sdk/README.md)及[平台交付](F:/qi语言/docs/inspection-records/PLATFORM_DELIVERY_379.md)。Go/C#实测、活跃工时及新增字段成本由成本表后续采集登记。
