# Qi 持续验证

需求431的默认核心入口要求七Qi包至少401项、共享VM15项和真实CLI扩展协议4项。LSP的19项回归包含后台分析、语义引用和跨文件重命名，远程依赖17项回归使用真实TCP传输和Ed25519签名，包含轮换、撤销和失败后的防回滚状态。源码与原始日志随GitHub Actions核心制品上传，异步测量保存在`async-lsp`子目录。

当前环境需要PowerShell7、Rust1.95.0、Python3.11及以上和Node.js。本机可执行`./scripts/ci.ps1 -RequirementsVersion 431 -OutputDirectory ./target/verification/ci-431-my-run`，可用`-NodePath`指定Node程序。运行时扩展测试明确使用本次编译的`qi.exe`，回执记录程序身份。GitHub默认执行核心回归及独立Ubuntu Android工作流，后者构建两ABI并在API35 x86_64模拟器执行16阶段。既有自托管UI任务继续支持workflow_dispatch参数。[Android托管入口](verification/inspection-records/ANDROID_CI.md)

需求394在391的七包与平台入口上增加同仓共享源码准备和完整输入核对，2026-11-15。`scripts/ci.ps1`执行兼容策略检查和完整七包回归。每个目标的通过数、忽略项、原生退出码、源文件身份及原始日志写入独立证据目录。Windows与Android的实际UI流程有各自平台入口和工作流任务。

## 本机核心检查

使用PowerShell7、Rust1.95.0和Python3.11或更高版本。仓库中的`_ci/shared-source`保留当前共享工程的62个源码、清单和锁文件，`MANIFEST.json`列出完整文件身份。首次克隆后运行准备入口，生成相邻的`lianyi编程语言`目录。

```text
父目录/
  qi语言/
  lianyi编程语言/
```

```powershell
& .\scripts\ci-prepare-shared.ps1 -OutputDirectory .\target\verification\ci-prepare-my-run
& .\scripts\ci.ps1 -RequirementsVersion 431 -OutputDirectory .\target\verification\ci-my-run
```

准备入口验证MANIFEST schema、精确文件集合、相对路径、逐文件字节数和SHA256，以及`source_snapshot`。清单按路径Ordinal升序排列，每条使用UTF8无BOM编码的`path<TAB>bytes<TAB>lowercase_sha256<LF>`，拼接后计算SHA256。当前快照为`197cceb47e9438932a1b92d4ed586ac8bf6f6dc9c1402387cf9aafdc756078ff`。它标识当前共享源码内容。

创建相邻目录时，入口先在本次临时目录复制并验证全部字节，再移动到最终路径。已有相邻源码相同时复用，存在不同源码时返回失败并保留原文件。`-VerifyOnly`可以仅核对现有相邻源码，准备结果写入独立`result.json`。项目中的`.gitattributes`保留共享快照和配置夹具的原始字节，固定兼容调用者与制品继续按各自规则检出。

可以显式传入`-CargoPath`、`-RustcPath`、`-PythonPath`。Python默认先通过`py -3`查找实际解释器，再尝试`python`和`python3`。每次选择新输出目录，省略路径会自动创建GUID目录。入口从脚本位置确定工程根目录，可从其他工作目录调用。

核心与平台入口的`-RequirementsVersion`默认值为391，当前工作流显式传入431。该参数写入外层`result.json`并用于默认输出目录前缀，Android预检与各阶段入口同步接收该参数。

核心入口依次记录工具版本和源码身份，运行`verification/compatibility/check-policy.py --output ...`及共享VM的15项checked_execution_limits回归，再对下列包执行`cargo test -p 包名 --locked --color never -- --test-threads=1`。巡检核心采用`--release`验证产品优化构建和容量时限，其余包使用默认test profile。共享VM计数与七包总数分别登记在结果中。

| 包 | 既有通过数下限 | 当前覆盖 |
| --- | --- | --- |
| qi_app_runner | 79 | Application运行、配置检查、CLI参数、发布与故障路径 |
| qi_cli | 136 | CLI、List、函数值、LSP/DAP、工程工具、密钥生命周期及固定旧制品读取 |
| qi_frontend | 105 | 原有回归、模块、容器、泛型、Float、语义绑定、函数值及受限调用 |
| qi_host_sdk | 21 | SDK调用、HTTP、应用服务、公共API消费者与阶段取消 |
| qi_inspection_core | 60 | 业务、协议、SQLite会话、删除、真实子进程强杀、提交恢复、历史v1与容量边界 |
| qi_inspection_android | 0 | 主机目标编译，当前主机单测为零 |
| qi_inspection_desktop | 0 | 主机目标编译，实际界面交由Windows平台任务 |

当前合同最低总数为401。需求431在424基础上加入23项，早期366、342及336项保留各次历史结果。合同逐目标记录下限，零单测或零doc-test目标也单独列出。入口拒绝缺失、重复、失败、过滤后的摘要，拒绝未登记的ignored项，并在结束时重新核对同一输入集合。七包日志和`result.json`记录实际数量。合同文件中的全部十项ignored有完整名称和用途，其中子进程helper由父测试显式启动，其余大型测量保留显式执行方式。[目标合同](scripts/ci-contract.json)

`source-before.json`和`source-after.json`包括七包源码、巡检与配置检查Qi业务、配置夹具、for语义夹具、标准库、平台源码、CI与兼容脚本、394控制脚本、旧v10黄金完整目录、同仓共享快照及MANIFEST、实际共享crates以及两边的清单和锁文件。该检查记录本次实际输入并检测运行期间的漂移。各层的`CODEX_CONTEXT.txt`、`EXECUTION_BRIEF.en.md`和`AGENTS.md`按文件名排除。生成文件的排除规则相对于每个工程根目录应用，完整源码放在`target/verification`中的验收副本也会被完整记录。旧source baseline及v10黄金工具继续由历史入口使用。

## Windows实际界面

在Windows x64交互桌面运行。桌面保持解锁，当前会话可激活文件选择对话框。PowerShell7、Python3 sqlite3、MSVC与Rust工具链应已可用。CI runner以登录用户的交互进程运行。

```powershell
& .\scripts\ci-platform.ps1 -Platform Windows `
    -RequirementsVersion 394 `
    -OutputDirectory .\target\verification\ci-windows-my-run
```

入口从当前源码构建`qi_inspection_desktop`发布版，在本次证据目录组装通用兼容helper和规则脚本，再执行通用12阶段与规则8阶段。只有全部阶段通过且实际exe SHA256与本次构建一致，平台任务才通过。测试使用本次运行独立的合成数据库。helper内部的历史需求号保持其原始版本，外层平台收据登记传入的需求号和实际构建身份。

## Android模拟器实际界面

Android平台入口使用Windows runner，要求JDK17、Rust1.95.0及`x86_64-linux-android`目标、SDK API35/build-tools35.0.0、NDK27.3.13750724，以及已经启动并支持x86_64的测试模拟器。通过`ANDROID_SDK_ROOT`和可选`ANDROID_NDK_HOME`指定工具。`QI_ANDROID_SERIAL`或`-DeviceSerial`明确选择该模拟器。

```powershell
& .\scripts\ci-platform.ps1 -Platform Android `
    -RequirementsVersion 394 `
    -DeviceSerial emulator-5580 `
    -AndroidSdkRoot 'D:\Android\sdk' `
    -OutputDirectory .\target\verification\ci-android-my-run
```

入口在新证据目录编译native库，复制Android源码到该目录中的Gradle工程，使用带SHA256锁的Gradle8.11.1 wrapper构建包含新x86_64库的Debug APK。安装前先执行只读预检，要求所选`emulator-数字`serial一致、qemu标记为1、API35、x86_64及本次APK身份吻合，随后执行现有Android smoke九阶段。收据核对设备fingerprint、实际APK SHA256和全部阶段。缺少SDK、明确serial、工具或实际阶段时任务失败，并保留`ui_status`及错误。手机arm64验收继续按用户安排暂缓。

## GitHub Actions接入

`qi-regressions.yml`的`push`和`pull_request`运行Windows核心七包任务。手动`workflow_dispatch`可分别选择Windows与Android UI。平台job依赖核心job成功，Windows使用`self-hosted, Windows, X64, qi-interactive`标签，Android使用`self-hosted, Windows, X64, qi-android-emulator`标签。平台job通过独立并发组串行占用测试环境。[工作流](.github/workflows/qi-regressions.yml)

默认将`LYI_REPOSITORY`和`LYI_REVISION`都留空，工作流使用同仓共享快照。每个job在run ID、attempt及job专属目录下检出Qi，然后验证并准备相邻共享目录。准备收据与核心或平台结果一同上传。

使用独立共享仓库时，将`LYI_REPOSITORY`填为真实`owner/repository`，`LYI_REVISION`填为经过验证的完整40位commit SHA。两个变量必须成对设置。工作流检出该固定提交，准备入口再次核对实际HEAD。私有外仓使用仅能读取该仓库的`LYI_READ_TOKEN`。Android任务另使用`QI_ANDROID_SERIAL`变量。工作流使用`contents: read`权限并关闭checkout的持久化凭据。

每项任务通过`always()`上传对应证据目录，包含失败日志与存储恢复夹具。上传名称带run ID与attempt，保留14天。checkout固定为原v6提交，upload-artifact固定为官方v4.6.2提交`ea165f8d65b6e75b540449e92b4886f43607fa02`。配置语法和artifact参数依据官方资料。[GitHub工作流语法](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax)、[upload-artifact固定版本说明](https://raw.githubusercontent.com/actions/upload-artifact/v4.6.2/README.md)

首次托管运行在发布源提交和GitHub仓库接入完成后记录真实run ID、提交SHA、job结果与artifact。本机检查收据按实际执行环境登记。平台任务未选择时显示skipped，核心通过数和平台实际阶段分别呈现在各自收据中。

## 门禁控制检查与历史入口

```powershell
& .\verification\ci-394\self-test.ps1
& .\verification\ci-394\inventory-test.ps1
```

394准备控制使用独立合成源码，覆盖完整快照创建、相同目录复用、只读验证、不同目录保留、内容和清单篡改、路径越界、reparse point、外仓HEAD及原生exit37。另用不存在的Cargo路径调用三个实际入口，核对默认391和显式394的失败回执及输出目录前缀。inventory控制把实际选定输入逐字节复制到包含`target`父目录的新工程，核对完整数量、配置业务漂移、新夹具检测、相对构建目录排除及两仓嵌套内部文件名排除。合成数量用于门禁控制检查，产品结果由正常核心入口生成。

391的`verification/ci-391/self-test.ps1`及其既有运行证据保留为历史记录。该版本验证七包目标解析、零测试、缺失或重复摘要、过滤、失败、ignored名单、原生exit37以及源码漂移，使用对应391源码布局复现。

原`ci.ps1`已按字节保存为`scripts/ci-legacy.ps1`，SHA256为`f588377f9a1261322e37798b8c2a88939e46ab9cd6f285860ec2fd82d04f7b18`。该历史入口保留原source/v10门禁、固定工具版本与旧三目标的调用功能。旧黄金producer记录的绝对路径、初始源码和rlib身份继续约束其复现。历史入口和原`verification/local-ci/self-test.ps1`适用于对应历史输入布局。[旧门禁说明](verification/artifact-v10/README.md)


## 需求431实际托管结果

最终代码 `e94b7117b38e285d9eaa02c4ae74df92f1411734` 的核心自动运行43894474439完成401/0/10、共享VM15、Node4及policy103检查，499个输入逐项匹配本地第六轮，前后摘要均为 `ebf7f1e609e5506f8a72f24e85b60ece85c4bbc8a2c3a29ec75cc909fbeb85b5`。核心制品独立核验141/0通过。同代码的Android托管运行43894474434完成真实16阶段，完整制品与独立核验收据保存在交付报告。核心工作流中的两个self-hosted UI作业为skipped，独立Ubuntu Android作业为success。[最终核心运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43894474439) · [最终Android运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43894474434) · [完整交付结果](docs/CONTINUATION_431_RESULTS.md)

CI将本次调用的构建中间文件放入独占目录，在归档并核对APK、双ABI库及构建收据后释放该目录，并记录实际磁盘空间和6GiB userdata配置。空间仍不足时，仅明确GitHub-hosted Linux临时job且SDK位于同一文件系统，才先归档真实SDK清单，再经sdkmanager有界回收非选定组件。固定NDK、API35、build-tools35.0.0、platform-tools、emulator和运行镜像均受保护。可用空间按SDK实际1.2倍要求检查，启动后再次读取配置与空间事实。[Android入口与范围](verification/inspection-records/ANDROID_CI.md)

最终运行实际经sdkmanager卸载一个未使用的 `ndk;29.0.14206865`，原生退出0，目录移除。可用空间由7676682240增至10196447232字节，受保护SDK组件的身份前后完全一致。使用中的NDK仍为27.3.13750724，资源清单、原生日志、配置原文及启动后的回读均随制品保留。

Windows r3真实构建保留499摘要 `632db70f73d6f424df234e47f177ef5e7a83a4223c66575b15cd89559e6da5ff`。独立组件绑定1274/0通过，核对原135份Windows实物及收据，原499输入与最终清单仅Android CI helper一项变化，其余498项逐条一致。代码556aba4e19dd61ad467557b94fa3026ace19cf80的核心43883893766同样401/0/10、VM15及Node4通过，同代码Android43883894431因userdata空间不足失败。后继c8ab5990ef0ef4a93a22b8abd414fde2987cf69b的核心43889513327通过，Android43889513762归档后回收中间文件仍差约53MiB空间。两次完整失败制品与修复证据均保留在最终报告。

历史候选代码 `24995371d8810866c215f2196e45b4b9210f3e07` 的核心自动运行43867930004完成401/0/10、共享VM15、Node3及policy103检查，独立Android运行43867930002实际完成16阶段，928项制品核验通过。Debug APK、16张原始阶段截图、11份SQLite、3份导出与完整日志保存在本地验收目录。Ubuntu模拟器运行依赖libpulse0由SDK准备步骤安装，实际包版本随apt日志记录。[历史核心运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43867930004) · [历史Android运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43867930002)
