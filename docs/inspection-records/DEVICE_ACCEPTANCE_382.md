# 需求382设备验收接入

2026-11-14。用户当前没有Android手机，arm64真机验收暂缓，独立Windows目标待提供。软件已保留设备接入与验收入口。

## 已有结果

| 项目 | 实际范围与证据 |
| --- | --- |
| Android参数化 | 已提供指定serial、adb、aapt、APK、arm64设备检查和只读预检，默认仍为emulator-5580 / API35 |
| 本次入口验证 | 帮助运行成功，指定不存在serial的预检按预期退出1，设备UI状态为not_run |
| 属性判断单元测试 | 10项模拟属性用例通过，覆盖qemu、API、ABI和旧默认目标规则 |
| 本批Android执行 | 新APK在API35 / x86_64模拟器9阶段UI通过，见[阶段报告](../../target/verification/android-ui-382-first/result.json) |
| arm64产物 | 优化原生库已链接并包含在需求382 APK中，ELF与ZIP采用16KiB对齐 |
| 本批Windows执行 | 新发布版在开发机12步UIA通过，见[阶段报告](../../target/verification/windows-ui-382-release-first/result.json) |

新版[预检证据](../../target/verification/device-preflight-382-current-apk/verification.json)记录需求382 APK的SHA256为 `15704c57668153a3a402d9f1375301704378669c8822cec99d666adeab25bf01`，实际minSdk26、ABI为arm64-v8a和x86_64、debuggable。预检使用显式不存在的serial验证设备缺失出口，手机执行状态为用户暂缓。此前379产物的入口验证保存在[历史预检](../../target/verification/device-preflight-382-b968a8c704894b84a8c8295381778a99/verification.json)。

## Android依赖与数据范围

入口为[android-ui-smoke.py](../../verification/inspection-records/android-ui-smoke.py)。宿主需要Python3.10+标准库及sqlite3、Android platform-tools的adb、build-tools的aapt。本次宿主Python为3.14.3。使用现成APK即可运行，重建工具版本见[平台交付记录](PLATFORM_DELIVERY_379.md)。

测试设备需开启并授权USB调试，处于已解锁的测试会话，提供DocumentsUI、Downloads、UIAutomator、shell input/settings和调试包run-as。执行者填入已知serial，所有adb命令都携带该serial。

UI流程使用debuggable主APK，通过run-as读取SQLite与导出候选。另行执行[JNI跨端工具](../../verification/inspection-records/android-roundtrip.py)时，需要匹配的app-debug-androidTest.apk、BridgeInstrumentation与宿主JDK等工具。

完整流程执行 `adb install -r` 安装或更新测试APK，保留同包同签名的既有数据。首次手机运行采用本项目测试安装，后续可复用已有测试库。脚本读取基线后，只新增一个带唯一marker的合成记录，并编辑该记录，逐项核对旧记录保持。合成记录和Download中的测试导出文件保留供复核。

流程保存并恢复旋转设置，操作UI与系统文档选择器，结束并重建该应用进程。退出时清理本次UI XML临时文件，恢复结果记入报告。输出目录每次使用新路径。

## Android调用

以下为PowerShell7命令。填写已授权设备的实际serial和目标电脑路径，先执行仅读取APK元数据与指定设备属性的预检。

```powershell
Set-Location 'F:\qi语言'
$androidSerial = 'YOUR_ADB_SERIAL'
$androidAdb = 'F:\qi语言\target\android-toolchain\sdk\platform-tools\adb.exe'
$androidAapt = 'F:\qi语言\target\android-toolchain\sdk\build-tools\35.0.0\aapt.exe'
$androidApk = 'F:\qi语言\dist\qi-inspection-android-382.apk'
$androidEvidence = Join-Path 'F:\qi语言\target\verification' ('android-device-382-' + [guid]::NewGuid().ToString('N'))

py -3 -B -X utf8 '.\verification\inspection-records\android-ui-smoke.py' `
    --device $androidSerial --adb $androidAdb --aapt $androidAapt --apk $androidApk `
    --physical-arm64 --preflight --output ($androidEvidence + '-preflight')
if ($LASTEXITCODE -ne 0) { throw '检查预检目录中的result.json。' }

# 完整执行安装、UI、旋转、应用进程重建与导出流程
py -3 -B -X utf8 '.\verification\inspection-records\android-ui-smoke.py' `
    --device $androidSerial --adb $androidAdb --aapt $androidAapt --apk $androidApk `
    --physical-arm64 --output ($androidEvidence + '-ui')
if ($LASTEXITCODE -ne 0) { throw '检查UI目录中的result.json与阶段证据。' }
```

旧默认调用为 `py -3 -B -X utf8 verification/inspection-records/android-ui-smoke.py`，使用emulator-5580 / API35和工程debug APK。帮助入口为 `py -3 -B -X utf8 verification/inspection-records/android-ui-smoke.py --help`。

`--physical-arm64` 依据serial与设备属性判定目标，要求serial区别于emulator-*、ro.kernel.qemu和ro.boot.qemu均为空或0、设备与APK均提供arm64-v8a，设备SDK达到所选APK实际minSdk。其他自定义目标也按实际APK检查API与ABI。

报告记录model、fingerprint、API、ABI、原始属性、physical判定、安装前pm path、APK元数据和SHA256。预检成功为 `status=preflight_passed`、`ui_status=not_run`、`passed=false`，完整UI成功才有 `passed=true`。预检失败退出1，保留实际错误与已读取事实。

## Android九阶段覆盖

| 阶段 | 检查内容 |
| --- | --- |
| add / edit | UI新增及编辑合成记录，状态变为resolved，SQLite快照核对全部字段、id、next_id与旧记录 |
| filter-match / filter-empty | 标题、类别、状态组合筛选分别显示1条和0条 |
| restart | force-stop后重开应用，已提交快照恢复一致 |
| picker-landscape | DocumentsUI横屏旋转后，私有导出候选身份与内容保持 |
| export-rotation | 回到竖屏保存至Download，解析文件等于整库快照，候选清理完成 |
| export-process-recreation | 选择器打开期间结束应用进程，返回后PID改变，导出内容完整 |
| export-cancel-cleanup | 取消选择器后候选清理，业务快照保持 |

宿主以只读SQLite连接执行quick_check，保留SQLite文件、解析JSON、逐命令stdout/stderr、UI XML与截图。恢复设置失败记入cleanup_errors，并使整体结果为失败。

合成输入采用adb input支持的ASCII子集。中文、emoji、精确CRLF已有跨端证据见平台交付记录。设备输入法、真实整机重启、断电、Android SQLite Busy故障注入与OEM文档提供器属于后续设备专项。上述restart、rotation和process分别覆盖应用重启、Activity/选择器旋转与应用进程重建。

## 独立Windows入口

复用[windows-check.ps1](../../verification/inspection-records/windows-check.ps1)。目标需要Windows x64交互桌面、PowerShell7、Python3及py -3 launcher，.NET UIAutomationClient、UIAutomationTypes、UIAutomationClientsideProviders和原生文件选择器。EXE采用现有AccessKit/UIA名称及ValuePattern/InvokePattern支持，脚本按自有PID操作。

AndroidImportPath采用真实Android导出的一条resolved记录，字段符合既有跨端fixture约定。以下命令携带已有真实交换文件，可先完成Windows独立执行。

```powershell
Set-Location 'F:\qi语言'
$windowsEvidence = Join-Path 'F:\qi语言\target\verification' ('windows-device-382-' + [guid]::NewGuid().ToString('N'))
pwsh -NoProfile -File '.\verification\inspection-records\windows-check.ps1' `
    -ExePath 'F:\qi语言\dist\qi-inspection-382\Qi巡检记录.exe' `
    -AndroidImportPath 'F:\qi语言\target\verification\cross-platform-379-gui-final-second\android-export.json' `
    -OutputDirectory $windowsEvidence
if ($LASTEXITCODE -ne 0) { throw '检查新目录中的result.json。' }
```

脚本使用新GUID数据目录，12步覆盖空库启动、中文/emoji/CRLF新增、SQLite读锁造成COMMIT失败及完整草稿和旧库保持、释放锁后同一草稿只提交一次、编辑、取消、筛选、应用重启、原生导出、Android导入预览确认及逐字段再次导出、正常退出。独立Python字段核对与SQLite锁握手作用于该隔离目录。

## 设备证据登记

实际执行时保留脚本版本、APK或EXE的SHA256、完整命令、宿主工具版本和新输出目录。Android记录设备属性、9阶段、cleanup_errors和整库导出，Windows记录目标环境、EXE身份、12步与独立存储核验。
