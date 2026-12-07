# 五子棋 release 交付与窗口验证

2026-11-12，需求版本 141 已授权本次 release 构建、旧程序备份和根目录更新。共享源码、Qi frontend/CLI、game.qi、清单与锁文件没有因本轮交付改变。

## 已交付程序与回退副本

| 文件 | 字节数 | SHA-256 |
| --- | ---: | --- |
| [五子棋.exe](../../五子棋.exe) / target/release/qi_gomoku.exe | 14,712,832 | `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1` |
| [旧版备份](../releases/20261112T093554Z-6e6a2907/五子棋.previous.exe) | 14,603,776 | `0AC6C4701126C6103B50C1437DF66D2F4B1BBB712AB9BA3D3C8EE32F25B7E0A8` |

[交付记录](../releases/20261112T093554Z-6e6a2907/delivery.json)记录备份与当前程序身份。先核对旧文件备份，再用同卷替换更新根程序，最终根文件与 release 输出一致；已有源基线和黄金没有重录。单文件程序备份不等于两个工作区的源码快照。

构建命令为 `cargo build --release -p qi_gomoku_app --bin qi_gomoku --locked`，退出 0，无 Rust 警告，25.40s；[构建日志](../../target/verification/gomoku-release-build.log)。本轮未重跑产品的 76 项 Rust 回归与 6 套黄金，它们保留版本 128 的执行时点；当前 40 文件源身份仍一致。

需要回退时先关闭当前程序，核对上表旧版 SHA，再将旧版备份复制到 `F:\qi语言\五子棋.exe`。这是回退说明，本轮没有执行回退，也没有恢复源码工作区；备份不应随 target 清理而丢失。

## 实际窗口证据

- [默认后端结果](../releases/20261112T093554Z-6e6a2907/window-evidence/default-result.json)：仅子进程取消 WGPU_BACKEND 设置，实际启动、中心黑子、正常关闭，exit 0。
- [主压力结果](../releases/20261112T093554Z-6e6a2907/window-stress-23259601/result.json)：20/20 次取消，40 个重开输入，8/8 次关闭；其中 4 次观察到处理中再关闭。无意外退出，主动关闭均 exit 0；默认后端与 DX12 分别参与关闭案例。
- [最终补验](../releases/20261112T093554Z-6e6a2907/window-stress-4164d938/result.json)：每步确认棋格颜色后才推进，9 子零重试形成首行五黑、次行四白，终局空格拒绝、胜局重开 81 格为空均通过；[胜局截图](../releases/20261112T093554Z-6e6a2907/window-stress-4164d938/win-terminal.png)。该轮另有 1 次取消与 1 次关闭小样，不混入上述主压力计数。

较早的 `window-stress-69c87be1` 快速胜局输入遗漏了一步，截图实际是未结束的对局；其 [manual-review.json](../releases/20261112T093554Z-6e6a2907/window-stress-69c87be1/manual-review.json)已标明不能用作胜局/终局证据。该轮取消和关闭案例仍有效。最终脚本增加逐步棋格检查，避免把截图文件存在误认为场景通过。

取消压力使用受控故障注入：只短暂停顿本次自有进程中精确命名的规则工作线程，观察真实窗口的取消按钮，再向该 HWND 投递鼠标消息；finally 必定恢复线程。图像检查同时比较“操作已取消”的文本像素和 81 个空格中心，区分取消、期限失败及已提交落子。它不模拟正常用户反应时间，也不证明任何机器的严格 100 ms 墙钟界限。

窗口脚本固定本机 690×870 客户区、字体、缩放和批准的取消图像；仅控制由它启动且程序身份匹配的根 exe。PNG 是未编辑的客户区原始截图。重开记录的是发送的输入数，不推定 40 个动作都被接受或完成。跨平台、其他缩放/字体和长期运行未验。

## 复跑入口

~~~powershell
& .\verification\gomoku-release\window-stress.ps1
~~~

默认运行 20 个取消和 8 个关闭案例；输出新 GUID 目录，不覆盖原证据。`-CancelCycles 1 -CloseCycles 1` 是较小的验证入口。脚本运行期间会聚焦自有窗口，结束后恢复鼠标位置并正常关闭它启动的窗口；不关闭用户已有程序、不使用强制结束进程，也不修改 VM 预算或规则源码。当前交付身份和批准取消图像固定核对，升级后应先评审新记录。

## 原窗口消失调查

版本 158 补充了[八项真实方向/颜色验收](../releases/20261112T093554Z-6e6a2907/win-directions-80d93047/result.json)：黑、白各自完成横向、竖向和两条斜向五连，76 次已确认落子，零重试。每例终局点击空格不增加棋子、重开后 81 格为空均通过；8 张胜局原始客户区截图的获胜标题已[逐一目视核对](../releases/20261112T093554Z-6e6a2907/win-directions-80d93047/visual-review.json)。这不是此前主压力计数的追加混算，也不是新的 Rust 用例。

可运行 `& .\verification\gomoku-release\win-directions.ps1` 复验；它沿用当前进程环境，不强制渲染后端，逐步核对棋格后才推进。固定本机 690×870 客户区；本轮程序 SHA 仍为上表 release 值，未重编译或替换。每个方向均验证两种颜色，实际窗口正常关闭、exit 0。该有限覆盖仍不证明所有棋局、缩放和平台。

旧进程 78144 未保存退出码/关闭时间；当前 main/engine 未发现 reset/cancel/规则错误主动退出窗口的路径。沿用旧启动方式的 debug 进程 43248 跨工具调用存活约 11 分钟，最终主动关闭、exit 0，见[关闭记录](../../target/verification/window-investigation/20261112T092533Z-f48e55a6/intentional-close.json)。

[历史事件查询](../../target/verification/window-historical-events.json)读取原观察时段的 Application 1000/1001/1002 事件，没有匹配的 Qi 记录；这不能证明原来正常退出。本轮压力也未复现提前退出，因此没有宣称根因确定或修改生产源码来“修复”它。程序为 Console PE 子系统、在 Job 中运行只属于环境观察，不能单凭这些信息归因。
