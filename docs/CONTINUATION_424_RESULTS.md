# 需求424交付结果

2026-11-16，四项已完成。417及本轮实现已同步至现有私有GitHub仓库，异步编辑分析和远程签名包通过实际入口回归，包含删除功能的新Android APK已在模拟器完成验收。

| 交付项 | 实际结果 |
| --- | --- |
| 私有源码及Actions | 代码提交`3477ef07bc8dc2d167c16828b2c675eb7d992b7f`，正常后继提交链纳入417、本轮实现及托管夹具修复。真实push运行`43836401973`的七包核心回归成功。 |
| 异步编辑器 | 输入、主事件循环及分析工作线程协作，最多一个活动分析和一个可替换新任务。LSP12项及扩展协议2项通过。 |
| 远程依赖 | Ed25519密钥生成和目录包签名、HTTP(S)下载、可信公钥校验、直接安装及签名离线安装。8项真实TCP回归和1项目录替换回归通过，原依赖9项通过。 |
| Android APK | 最终`qi-inspection-android-424-r3.apk`，调试签名，versionCode424、versionName0.1.424。API35 x86_64模拟器16阶段及7种安全区状态通过。 |

最终APK为11,162,671字节，SHA256为`21f91cb082528a77ef9cf1d87621a0683c8cd8df55e1e8468f76d97732ebeda5`。包含arm64-v8a和x86_64原生库，ELF PT_LOAD及ZIP 16KiB对齐检查和apksigner验证通过。实际装载验证使用模拟器的x86_64库。物理arm64与真实16KiB页设备属于后续设备验证。文件可直接从项目dist取得。[下载APK](../dist/qi-inspection-android-424-r3.apk)

本地最终CI和真实托管CI均为七Qi包378通过、0失败、10项登记ignored，另有共享VM15、兼容政策103、扩展协议2项通过。CI日志解析器5项针对性检查也通过。定向用例已包含于上述数量。492份输入在本地前后及托管制品中逐项一致，摘要为`976573a03e1af14d45b3a335726cecdde8af42f80972e2cd2f0dca28120c40a5`。两个设备UI工作流任务按默认参数为skipped，本轮Android操作在本机模拟器执行。[本地CI](../target/verification/continuation-424-core-ci-fifth/result.json) · [真实Actions](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43836401973) · [下载制品核验](../target/verification/continuation-424-hosted/second/run-43836401973/verification.json)

编辑器测试向真实CLI发送约3.03MB、50,000函数的未保存输入，在分析活动期间继续处理状态请求。本地最终CI最长状态响应为13.45毫秒，随后更新到5000函数版本，诊断和精确定义位置均对应最新文本。旧查询失效、显式取消、关闭文档后的旧诊断过滤、64项及1MiB等待上限、shutdown、EOF和非法帧退出均已回归。大输入的旧任务在更新后取消，最新版本完成语义分析。扩展协议覆盖真实CLI与VSCode API替身。源码和使用说明已同步到仓库。[异步说明](language-toolchain/ASYNC_LSP_424.md) · [测量](../target/verification/continuation-424-core-ci-fifth/async-lsp/latest-version.json)

远程包使用调用者指定的HTTP(S)目录和另行取得的可信公钥。签名清单严格绑定锁文件与完整源码的路径、长度及摘要，下载验证后复用现有原子安装流程。带公钥的离线安装把验签与实际消费绑定到同一内存快照，受控目录替换回归验证了原目录变化后的内容身份。错误公钥、签名、摘要、截断响应、重定向、路径和大小边界、旧目录保护及失败后重试均有真实CLI回归。网络回归使用本机TCP HTTP服务。公网托管、自动密钥分发、轮换和撤销属于后续分发建设。[远程包指南](language-toolchain/REMOTE_PACKAGES_424.md)

Android16阶段覆盖原有新增、编辑、筛选、重启、文件导入导出、旋转导出、后台进程重建与缓存清理，并新增删除确认及取消、受控存储失败、确认删除、重开、真实DocumentsUI导出和后续ID。删除失败时完整记录、revision及next_id保持，成功后只删除目标记录，幸存记录逐字段一致，后续新增继续使用下一个ID。11份SQLite快照通过独立只读核对。最终安装APK与dist摘要一致，实际进程的原生映射偏移与APK内库对应，目录权限和旋转设置已恢复。[16阶段](../target/verification/continuation-424-android-ui-r3/result.json) · [独立postflight](../target/verification/continuation-424-android-ui-r3/postflight.json)

实际界面核对发现API35状态栏遮挡标题及白底图标低对比，现通过WindowInsets合并系统栏、cutout及IME安全区并设置深色系统栏图标修复。横竖屏标题、底部操作、键盘展开收起和旋转恢复均有截图及几何验证。横屏Gboard全屏提取模式按系统实际状态核验关闭后的恢复。[安全区验收](../target/verification/continuation-424-android-r3-insets-third/result.json)

保留的首轮记录包含受控语法API可见性错误、Windows HTTP验收服务非阻塞读取、r2构建helper变量覆盖，以及UI几何验收对系统键盘模式的口径修正。完整CI首轮发现PATH中多个Node被合并的问题，第二轮记录Android输入更新，第三轮暴露Cargo stderr目标名与stdout结果交错时的日志解析缺陷。第四轮本地通过后，首轮托管发现Node夹具把Windows长路径与RUNNER~1短路径判为不同文件。夹具统一使用native真实路径解析后，本地第五轮及最终托管整轮通过。原失败日志和初版APK均保留。[首次托管失败](../target/verification/continuation-424-hosted-failure-first/run-43832423200/verification.json) · [路径修复](../target/verification/continuation-424-node-native-path/result.json)

Git HTTPS读取发生连接重置，发布使用已有认证的Git Data API，通过冻结tree逐字节核对及正常后继ref更新完成。发布采用隔离索引，保留本地开发改动。最终结果文档随后以`[skip ci]`说明提交归档，运行时源码继续对应上述已验收代码提交。历史394三个包、417-r2 Windows包以及417结果和索引按原身份保全。独立云电脑取消和物理手机暂缓安排继续有效。[发布回执](../target/verification/continuation-424-publication/424-code-path-fix/result.json) · [最终证据索引](../target/verification/continuation-424-evidence.json)
