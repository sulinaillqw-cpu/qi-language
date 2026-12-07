# 五子棋退出监测启动器

这是确认 158 的独立退出取证工具，不修改五子棋二进制、共享源码、VM、运行参数或默认后端环境。固定启动 `F:\qi语言\五子棋.exe`，启动前检查 SHA256 为 `F3F5E6EB546AECC5162AB8C301AB687001E422A2BC9B46094AC9A5A5B63754F1`。

在 Windows PowerShell 7 中运行：

```powershell
& 'F:\qi语言\scripts\start-gomoku-monitored.ps1'
```

默认立即返回此次 GUID 记录目录和 helper PID。独立的隐藏 `pwsh` helper 启动正常显示的五子棋窗口，并一直监测到进程退出；没有自动停止时限。监测器从不主动关闭或杀死应用。应用 stdout/stderr 使用 `Start-Process` 原有的继承行为，不重定向、不捕获、不写入记录；后台方式的父进程是隐藏 helper，因此不会把输出转发到启动命令的终端。需要从当前终端等待时使用：

```powershell
& 'F:\qi语言\scripts\start-gomoku-monitored.ps1' -Foreground
```

前台模式需要保持当前 PowerShell 会话运行。后台 helper 不依赖调用脚本继续等待，但注销、系统关机、外部 Job/进程管理工具或 helper 自身异常仍可能中断监测；不承诺脱离所有宿主生命周期限制。两种模式均不修改环境变量，不设置 `WGPU_BACKEND`，不改变应用 flags。不要为等待监测结果而给启动器附带自动终止子进程的超时工具。

每次运行只向 `F:\qi语言\verification\gomoku-monitor\runs\<GUID>\` 写入文件，所有文件使用 `CreateNew`，不覆盖历史记录，拒绝目录越界和 reparse point。主要记录：

- `launch.json`：启动请求；`helper-start.json`：后台 helper PID 和启动时间。它们不代表应用已经启动。
- `worker-claim.json`：该 GUID 的独占启动声明；重复 worker 在启动应用前失败。
- `monitor-start.json`：helper 身份和准备启动状态；`start.json`：已持有应用进程 Handle、PID、进程启动 UTC、固定路径/hash 和监测身份。
- `heartbeat.jsonl`：约每 5 秒写入一次观察状态，`window_seen` 在 100 ms 轮询曾见主窗口后保持 true；窗口存在不足一个采样周期可能漏记。没有窗口标题或截图。
- `exit.json`：首先持久化的应用退出 UTC、观察 UTC、PID/启动身份、`window_seen`、有符号十进制退出码和 `0x` 开头的八位十六进制码。退出码 0 **不能推断为用户主动关闭**，其他退出码也不能单独确定根因。
- `events.json`：退出记录落盘后，最多额外等待 2 秒，再查询启动前 2 秒至退出后 2 秒的 Application 1000/1001/1002，最多 256 条候选。只保存严格匹配本进程的白名单字段。日志无权限或不可用时保留 `unavailable` 和异常类型/HResult，应用退出记录仍有效。
- `complete.json`：退出记录与事件查询流程已完成；`monitor-error.json` / `launcher-error.json`：只保存异常类型/HResult 和观察缺口，不保存原始消息。

先查 `exit.json`。没有它可能表示应用仍运行，也可能是 helper 未启动、异常中断、写盘失败或其他观察缺口，**不能据此判断应用崩溃**。即使已有退出记录，缺少 `complete.json` 也可能只是事件读取阶段中断。心跳停止应结合 helper PID **和启动 UTC** 查询身份；PID 单独可能被复用。关闭监测器会丢失后续观察，它不会主动终止应用，但外部宿主/控制台/Job 的行为不在此工具保证范围内。

事件先要求 EventData 中应用 PID、进程创建时间（容差 1 秒）和可执行文件路径或名称相符；不把事件 System.Execution 的 provider PID 当作应用 PID。缺少足够身份的事件不保存。1001 可通过与已严格匹配事件相同的 ReportId 关联。仅保存 event/record ID、UTC、已知应用身份、匹配方法、合法 GUID ReportId 和规范化的八位 exception code；不保存 Message、XML、任意字段、模块路径、环境变量、原始 stdout/stderr 或无关应用信息。日志延迟超过 2 秒、超过候选上限、字段格式不同或身份不足会漏匹配；没有匹配事件不证明正常退出。原 PID 78144 的历史退出根因仍未知，本工具不追溯补造退出码。

隔离验证只启动隐藏的无 GUI `pwsh` 子进程，记录保存在本目录的独立 GUID 测试目录，不运行五子棋：

```powershell
& 'F:\qi语言\verification\gomoku-monitor\isolated-tests.ps1'
```

覆盖快速/延迟退出、0/7/负数异常退出码、独立隐藏 helper、先退出记录后日志读取、日志拒绝、监测写入失败后子进程仍自行退出、事件身份/时间/ReportId 过滤、脱敏、路径边界、reparse point、CreateNew 不覆盖和源码禁止主动 close/kill。独立测试目录保留 `reparse-fixture` junction 夹具，仅指向本次测试目录自己的 `junction-target`；归档时应按项目既有规则排除 reparse point。真实五子棋启动与人工关闭由 root 单独验收；合成结果不等于已验证真实 GUI 生命周期。
