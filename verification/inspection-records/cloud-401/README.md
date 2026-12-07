# 401 云端接收包

此包转交现有 394 Windows x64 客户候选，候选 ZIP SHA256 为 `18a6537a010d0ecb6753a4cc71cf838f068b5fcc9a9df8b064c32ed7c1210a68`。`source-manifest.json` 记录候选、外部 package receipt、原 394 验证器与原 UI harness 的来源和 SHA256。

UU 云电脑当前余额不足。用户充值并启动后，由操作人在解锁的交互桌面中执行接收脚本。

将 `qi-cloud-receiver-401.zip` 解压至一个新目录，例如 `D:\QiCloudReceiver401`。接收结果目录与返回 ZIP 也需要使用新路径。PowerShell 7、Python 3 与 sqlite3 使用云端已有工具。原环境中的 PowerShell 路径为 `D:\QiAcceptance385\tools\pwsh\pwsh.exe`，Python 可通过参数指定其现有 python.exe 或 py.exe。

```powershell
& 'D:\QiAcceptance385\tools\pwsh\pwsh.exe' -NoProfile -File 'D:\QiCloudReceiver401\receiver.ps1' -ReceiveDirectory 'D:\QiAcceptance401' -ReturnArchive 'D:\qi-cloud-evidence-401.zip' -PythonPath 'D:\QiAcceptance385\tools\python\python.exe'
```

如该环境仅有 Python launcher，将 `-PythonPath` 改为实际 `py.exe` 路径。`-PowerShellPath` 可指定运行原 394 验证器的现有 pwsh.exe，默认采用当前 PowerShell 7。省略 `-PythonPath` 时，脚本依次查找旧云环境 tools/python 与 PATH 中已有的 py.exe/python.exe。

脚本在新接收目录解压原候选，按 `independent_target` 调用原 394 Windows 验证入口执行 20 项 UI，再调用原 CLI 验证器执行 11 条命令。返回 ZIP 内包含 401 外层 `receiver-result.json`、设备/工具/EXE/CLI 身份、两份原验证 receipt、日志和 UI 证据。任一验收失败时仍归集已有证据。

需要先核对文件和现有工具时，使用另一个新接收目录并加 `-Preflight`。

```powershell
& 'D:\QiAcceptance385\tools\pwsh\pwsh.exe' -NoProfile -File 'D:\QiCloudReceiver401\receiver.ps1' -ReceiveDirectory 'D:\QiAcceptance401Preflight' -ReturnArchive 'D:\qi-cloud-preflight-401.zip' -PythonPath 'D:\QiAcceptance385\tools\python\python.exe' -Preflight
```

Preflight 调用原 394 预检，校验候选 payload、receipt、harness 与 Python sqlite3。其 receipt 记录 `mode=preflight`、`target_relation=development_machine`、`acceptance_passed=false`。实际 UI/CLI 验收状态以远程实际运行返回的两份原 receipt 和 401 外层 receipt 为准。
