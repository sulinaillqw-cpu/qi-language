# Qi 需求 431 交付结果

本轮交付包含 Windows 工具链与真实编辑器验收、语义引用与跨文件重命名、包签名密钥自动轮换及撤销，以及实际完成的 Android 托管 16 阶段验收。Windows 独立审计通过 864 项，Android 独立制品核验通过 928 项。

当前代码提交为 `24995371d8810866c215f2196e45b4b9210f3e07`。最终本地核心 CI 通过 401 项、失败 0 项，另有 10 项已逐项说明用途的忽略项。共享 VM 通过 15 项，编辑器 Node 协议通过 3 项，兼容性策略检查通过 103 项，CI 日志解析器检查通过 5 项。运行前后 499 个源码文件的总摘要均为 `97d5c57cc1685c9de6760cbe4182edb4bd99be7eb9f40f09002fa2fc3a557d05`。[本地 CI 收据](../target/verification/continuation-431-core-ci-third/result.json)

| 工作 | 当前可确认结果 |
| --- | --- |
| Windows CLI 与 VSIX | CLI 11 项通过，真实 VS Code 6 阶段通过，独立审计 864 项通过、0 项失败 |
| 引用与跨文件重命名 | 语义绑定、候选重分析、版本失效和项目变化回归通过 |
| 发布密钥自动轮换与撤销 | 发布者管理、根签目录、回滚保护、离线快照和安装竞态回归通过 |
| Android 自动 UI CI | 自动 push 工作流实际 16 阶段通过，完整制品独立核验 928 项通过、0 项失败 |

## Windows 工具链与真实编辑器

最终交付目录为 `dist/qi-toolchain-431-r2`，包含 54 个文件。ZIP 为 2,685,005 字节，SHA256 为 `da64d6fb8cf29d5a643f9dfcdbba245813e284eeabc6aa1168c49510d009bdd3`。其中 `qi.exe` 为 6,051,840 字节，SHA256 为 `f8a346350fb5872ac7a48031c9afb5191825378c62f6e467ec95e4eb337480fa`。VSIX 版本为 `0.1.431`，文件为 11,432 字节，SHA256 为 `8cdfedb9596da5352605fcf8ffb48ce81c0a1553ee39b31dd460404e3fb0fe87`。[交付 ZIP](../dist/qi-toolchain-431-r2.zip) · [打包收据](../dist/qi-toolchain-431-r2.package-receipt.json)

打包、CLI 和编辑器分别保存收据，组装及运行时点的文件身份可相互核对。11 个真实 CLI 命令覆盖 Hello 检查与运行、3 个标准库测试、消费项目检查与运行、冻结的 v10 至 v13 制品，以及不支持版本和截断输入的负向控制。验收前后逐文件核对同一交付内容的摘要。[CLI 验收](../target/verification/continuation-431-windows-cli-second/result.json)

真实 GUI 验收使用带 Microsoft 签名的便携版 VS Code `1.146.0`，在本轮独立的用户数据和扩展目录中安装 VSIX，再把实际安装目录作为 `--extensionDevelopmentPath` 交给真实扩展宿主。六个阶段均已通过，覆盖安装身份、未保存源码导航与 UTF-16、精确诊断、两文件三处修改的引用与重命名、后台分析期间的真实输入，以及保存后调用交付包中的 `qi check`。50,000 个函数、3,027,828 字节的源码在导航尚未结束时执行真实 `type` 命令，输入耗时约 360.672 毫秒。[真实 VS Code 收据](../target/verification/continuation-431-vscode-fifth/run/result.json)

最终截图取自本轮最大化的 Code 窗口，展示两份已重命名源码。扩展宿主六阶段结果、保存后的 CLI 检查和窗口截图共同记录实际编辑过程。[编辑器截图](../target/verification/continuation-431-vscode-fifth/run/editor-window.png) · [窗口捕获元数据](../target/verification/continuation-431-vscode-fifth/run/window-capture.json)

普通安装模式还使用独立用户目录直接打开同一已保存项目，扩展通过 `onLanguage:qi` 自动激活并启动包内 `qi.exe lsp`。实际按 F12 从调用处跳转到 `model.qi` 的 `calculate` 声明，进程祖先链核对到本轮 Code 窗口，关闭窗口后捕获原生退出码 0。该模式的启动参数和窗口截图有独立回执。[普通安装窗口验收](../target/verification/continuation-431-vscode-normal/result.json) · [F12 跳转截图](../target/verification/continuation-431-vscode-normal/definition.png)

独立审计通过 864 项、失败 0 项，复核 54 个包文件、6 个扩展源码文件、499 个 CI 源码、7 个 DLL 导入、静态 CRT、CLI 11 项、真实编辑器 6 阶段与 5 个历史保护制品。构建收据绑定相同源码摘要。静态 CRT 结论来自 PE 导入检查，本轮验收使用当前 Windows x64 环境。[独立审计](../target/verification/continuation-431-windows-independent-audit/result.json) · [Windows 构建](../target/verification/continuation-431-build-windows-second/result.json) · [工具链与 PE 导入](../target/verification/continuation-431-build-windows-second/toolchain-receipt.json)

## 语义引用与跨文件重命名

引用与重命名以 `SourceId` 和源码声明 token 范围识别符号，覆盖局部变量、参数、闭包捕获、循环与 match 绑定、名义类型字段、函数、类型、枚举变体、导入别名和泛型类型参数。查询采用已打开文件的最新未保存内容，使用 UTF-16 位置及实际依赖文件 URI。显式导入别名会连同使用处更新，隐式别名通过在导入路径后插入 `as 新名` 并更新限定前缀实现。[功能与边界说明](language-toolchain/RENAME_431.md)

服务器返回带版本的 `documentChanges`，客户端核验所有受影响的已打开文档。候选修改在内存中重新编译，并比较全部声明绑定边，拒绝重复声明、类型错误及编译仍能通过的名称捕获。请求前后核对完整加载图、源码集合、清单和锁文件，覆盖外部新增关闭文件、新路径依赖及依赖文件变化。变化使请求返回 `-32801` 并自动重新分析。后台查询共用 64 项、1 MiB 队列上限，并支持取消、版本失效与关闭。[功能与边界说明](language-toolchain/RENAME_431.md)

依赖源码可以查询引用，涉及依赖声明或依赖文件的重命名会整次拒绝。泛型成员缺少可确定的所属类型时，受影响字段的引用与重命名会拒绝。尚未实例化、没有已检查绑定的泛型局部变量和参数没有可准备的重命名结果。定向回归为导航 6 项、LSP 19 项和 Node 协议 3 项，另有上述真实编辑器应用修改的验收。[本地 CI 收据](../target/verification/continuation-431-core-ci-third/result.json) · [真实编辑器收据](../target/verification/continuation-431-vscode-fifth/run/result.json)

## 发布密钥生命周期

新增 `qi deps publisher init|rotate|revoke|renew|export`。正常 `deps bundle --publisher DIR --out NEW` 会检查签名密钥年龄，达到轮换时间后生成新密钥、撤销旧密钥，并输出绑定源地址的根签名 `keys.json`。接收端通过本地 `--trust-root` 自动接受有效的新签名者，持久保存每个源的最高目录版本、根绑定与累计撤销项，同时检查有效期。[命令与信任边界](language-toolchain/REMOTE_KEY_LIFECYCLE_431.md)

接收端先持久保存已验证的新目录与撤销状态，再下载包。下载失败后仍保留回滚保护，当前元数据失败时不会回退使用旧授权。显式离线安装需要源地址、信任根和未过期的快照，并受本地最高版本约束。离线期间发生的新撤销须经新快照送达。发布者状态和消费者安装采用操作系统锁，消费者锁覆盖认证安装与清理过程。[命令与信任边界](language-toolchain/REMOTE_KEY_LIFECYCLE_431.md)

在线与签名离线安装都消费同一份已验证的内存 `OfflineInstall` 依赖图，关闭签名验证后暂存目录被替换的竞态。32 项定向测试由 CLI 单元 6 项、依赖 9 项和远程依赖 17 项组成，包含真实 TCP 传输、轮换、撤销、失败重试，以及旧可信公钥和根信任两条路径的目录替换负向控制。密钥生命周期复用 `ring`、`ureq` 和既有锁定版本。由于使用标准库 `File::try_lock`，CLI 最低 Rust 版本由 1.70 调整到 1.89，本轮实际工具链为 1.95.0。[本地 CI 收据](../target/verification/continuation-431-core-ci-third/result.json) · [生命周期说明](language-toolchain/REMOTE_KEY_LIFECYCLE_431.md)

## 托管 CI 与 Android 状态

首个代码提交 `ddc98c87b9507abdece96248df36c2c7dbe69c06` 的核心托管运行 `43863812875` 已通过 401 项、失败 0 项、忽略 10 项。该轮 499 文件摘要为 `adf8a5f306e723244a66a7746554ba15d9cdcdda4dca0c64779ecf145a78a193`。最终代码的核心运行 `43867930004` 已通过 401 项、失败 0 项、忽略 10 项，VM 15 项和 Node 3 项通过，499 个输入与最终本地 CI 逐项一致。下载制品 SHA256 为 `4eefe31f9bc47d52e76e11d73feef09965263945cb5fa56b44514eb0c59cf9be`。独立捕获验证通过 141 项、失败 0 项。[最终核心收据](../target/verification/continuation-431-hosted/second-retry/run-43867930004/verification.json) [首轮核心证据](../target/verification/continuation-431-hosted/first/run-43863812875/verification.json) · [最终核心运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43867930004)

首轮 Android 运行 `43863812860` 已完成 arm64-v8a 与 x86_64 native 构建、Gradle、aapt、16 KiB zipalign 和 apksigner 检查。启动模拟器版本命令时因缺少 `libpulse.so.0` 退出 127，UI 阶段为 0，状态为 `not_run`。失败制品仍已上传，独立取回后验证 79 项 Android 源码与首轮核心源码一致，双 ABI 的 ELF 对齐与 APK 内库字节一致。[首轮失败证据](../target/verification/continuation-431-android-monitor/failure-verification.json) · [首轮 Android 运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43863812860)

最终代码已发布最小修复，在 Ubuntu 24.04 安装 `libpulse0`，并将 apt 日志及实际包版本纳入始终上传的制品。独立 Android 工作流使用 KVM 和本轮独占的 API 35 x86_64 模拟器，实际完成 16 阶段巡检业务 UI 验收。核心工作流记录两个 self-hosted UI 作业为 skipped，独立 Android 工作流记录 hosted UI 作业 success。[工作流](../.github/workflows/qi-android-ui.yml) · [CI helper](../scripts/ci-android.py) · [验收范围](../verification/inspection-records/ANDROID_CI.md)

最终 Android 自动 push 运行 `43867930002` 已成功，单个 Ubuntu hosted 作业和始终上传步骤均完成。制品为 24,317,807 字节，SHA256 为 `7c0198295de023c36049325765a4c9a26d2f0ec694d3515845da711460c06108`，与 GitHub API 精确一致。独立核验 928 项通过、0 项失败，覆盖 16 阶段、606 条实际命令、原始 PNG/XML、11 份 SQLite、3 份导出、安装 APK、双 ABI 和实际运行中的 4 个 PT_LOAD 映射。79 项 Android 输入逐项匹配最终 499 项核心清单，其 Android 摘要为 `3da79fa0a50cd0df39b9d367d789794d83383c40561aadb82cfa6db4a7377434`。[最终 Android 收据](../target/verification/continuation-431-hosted-android/second/run-43867930002/verification.json) · [自动运行](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43867930002)

交付 APK 为 `dist/qi-inspection-android-431.apk`，11,198,075 字节，SHA256 为 `946af79d0d424cb0503d5f7e97c04d8603775403384f20cb7c11645c97e22398`。双 ABI native 均具有 4 个 16 KiB 对齐的 PT_LOAD；实际模拟器为 API 35、x86_64、4096 字节页。权限已恢复为 771，旋转设置恢复，待清理导出为空。取消和存储失败保持 revision 2，确认删除后为 3，随后新增 ID 2 后为 4 且 next_id 为 3。实际 `libpulse0` 版本为 `1:16.1+dfsg1-2ubuntu10.1`。[交付 APK](../dist/qi-inspection-android-431.apk) · [交付身份](../target/verification/continuation-431-android-delivery.json)

| 最终证据 | 收据位置 |
| --- | --- |
| 最终核心 hosted 与源码身份 | [核心收据](../target/verification/continuation-431-hosted/second-retry/run-43867930004/verification.json) |
| 完整 Android hosted 核验 | [Android 收据](../target/verification/continuation-431-hosted-android/second/run-43867930002/verification.json) |
| 最终证据主索引 | [证据索引](../target/verification/continuation-431-evidence.json) |
| 最终独立审计 | [审计回执](../target/verification/continuation-431-final-independent-audit/result.json) |

Android 交付采用 Debug 签名，验收运行于 API 35 x86_64 模拟器。实体 arm64 手机和实际 16 KiB 页设备按既定安排列入后续设备验收。Apple 支持处于移植准备阶段，Rust 提供 macOS 与 iOS 编译目标。Qi 的 macOS 工具链、iPhone 和 iPad 宿主接入及其构建、运行验收待完成。[Rust macOS 目标](https://doc.rust-lang.org/rustc/platform-support/apple-darwin.html) · [Rust iOS 目标](https://doc.rust-lang.org/rustc/platform-support/apple-ios.html)

## 中断、修复与原始证据

早期测试中发现 `.unwrap` 需要 `CliError` 实现 `Debug`，以及夹具误用结构体逗号、预期换行不符、Windows 读取已被操作系统锁定的文件等问题，已修正测试写法与夹具。独立代码检查还发现签名安装重复读盘和外部新增 `.qi` 文件未纳入旧分析的问题，均已修复并增加回归。大型项目的超时源于反复规范化路径，采用声明身份路径缓存及取消观察点修复，保留原有时间限制。

首次完整 CI 因 F 盘短暂不可读中断，恢复后核对全部 499 个源码摘要，并在新证据目录重新运行。原中断记录保留。[CI 中断记录](../target/verification/continuation-431-core-ci-first/interruption.json)

真实 VS Code 验收先后修正了安装器为 `package.json` 添加顶层 `__metadata`、命令枚举不包含全部可调用命令等 harness 假设。安装身份检查保留原打包描述文件严格摘要，实际安装描述只移除顶层 `__metadata` 后做完整解析比较，其余源码逐字节比较。后续通过实际执行命令断言功能结果。第三轮已通过六阶段，但可选截图确认等待超时，第四、第五轮采用延长的确认等待及按显示器 DPI 捕获的系统窗口截图，最终截图和收据另存，原失败记录保留。

五份历史 394、417、424 交付均按各自冻结摘要复核。[保护制品清单](../target/verification/continuation-431-protected-deliverables.json)

最终核心制品取证首轮遇到 TLS 握手超时，第二次独立捕获已完整通过。Android 制品使用分块 Range 恢复传输，组装后的 24,317,807 字节与 API 摘要精确匹配，取证原始失败及传输回执均保留。最终源码和结果文档分别经私有仓库隔离索引发布，结果文档使用单独的说明提交。
