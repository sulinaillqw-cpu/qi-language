# 需求394交付与验证记录

2026-11-15。变更事件392、账本393、确认394；范围见[本轮计划](CONTINUATION_394_PLAN.md)。本轮交付候选Windows客户包、双ABI Android Debug APK、成套源码、Java系统I/O观测与[当前缺口清单](STABLE_RELEASE_GAPS_394.md)。托管CI状态以本文远程接入段落和实际服务收据为准。

## 候选发行物

| 交付 | 文件与身份 | 实际结果 |
| --- | --- | --- |
| Windows x64客户包 | [qi-inspection-394.zip](../dist/qi-inspection-394.zip)，6753173字节，SHA256 `18a6537a010d0ecb6753a4cc71cf838f068b5fcc9a9df8b064c32ed7c1210a68` | 全新中文与空格目录接收，通用12阶段、规则8阶段、CLI11命令通过 |
| Android Debug APK | [qi-inspection-android-394.apk](../dist/qi-inspection-android-394.apk)，11111335字节，SHA256 `3394cecaba548e0c29afa19346d97234d458a3015c3ed986baeb61c00f6e3f83` | 包含arm64-v8a和x86_64；API35 x86_64模拟器九阶段通过 |
| 开发者源码r2 | [qi-language-source-394-r2.zip](../dist/qi-language-source-394-r2.zip)，2292205字节，SHA256 `f3b3058b5708045d47fde678cfc97e38e6a1415f746be245df7217534ba15aa2` | 1327个清单文件及SOURCES.json，ZIP和全新解压均逐项核验通过 |
| 开发者源码r3（最新） | [qi-language-source-394-r3.zip](../dist/qi-language-source-394-r3.zip)，2292899字节，SHA256 `8011db7c16b88cde90851b1f26af89cbfb15bab1f8219fd1f5f8a2ed64ad5b5f` | 在r2上仅修测试临时目录和增加托管路径观察，生产代码及客户程序保持；1327份文件与Git blob逐项绑定 |

Windows客户包含52个负载文件及BUILD_INFO，包含当前CLI、桌面程序、由当前编辑器源码生成的VSIX、本地标准库、规则说明、391兼容/恢复政策、四个固定制品和四个冻结调用方。[外部打包收据](../dist/qi-inspection-394.package-receipt.json)锚定整个包和manifest。开发者源码按相邻Qi/shared布局交付；shared精确62文件，snapshot为`e4ce4212268eaada59ab026078ee6746ec0f3ea62aaaff823a963930096b9734`。

Windows桌面EXE为11616768字节、SHA256 `47cadc1fb327c1042eb5d29eeaa6d2ea4bcaf853d8b1cc2351b6e0c83b4d9d0f`；CLI为3241984字节、SHA256 `6ae758bba6d960ea0967c5fb5a3b7478191e7cdef2e7e5466b1864c29aa2e48f`。两者PE导入检查未发现动态CRT依赖，[工具链收据](../target/verification/continuation-394-build-windows-second/toolchain-receipt.json)按两份程序的精确SHA绑定观察。这不替代未安装运行库的独立Windows环境运行。

Windows实际接收位于`F:\Qi候选接收 394\Windows 客户包\qi-inspection-394`，[20阶段收据](../target/verification/continuation-394-windows-receiver-first/result.json)明确标记development_machine。[CLI11命令](../target/verification/continuation-394-windows-receiver-cli-first/result.json)包含示例、标准库3项、公共消费者、v10至v13固定制品、未知版本14和截断的预期拒绝，包前后摘要保持。预检结果单独标记passed=false、UI未运行，不与实际20阶段混计。385独立云电脑的历史验收保留，本轮没有新增云电脑接收结果。

Android实际九阶段为新增、编辑、筛选匹配、筛选空结果、重启、picker横屏、导出旋转、导出进程重建和取消清理，见[第二次UI收据](../target/verification/continuation-394-android-ui-second/result.json)。本轮只读AVD overlay按自有PID、完整启动ticks、映像和参数确认后关闭，[关闭记录](../target/verification/continuation-394-emulator/cleanup.json)通过。Debug签名、ELF的16KiB静态对齐和双ABI存在不能代替物理arm64或实际16KiB页设备运行；手机按用户安排暂缓。

## 源码接收与CI

源码r2清单SHA256为`eb2809bd754ca14740e14e9a0c0175d57698d009afe02ff1d5cb6af46ade7060`，CI输入461条，聚合身份`33f07971986d72581ea4f07ff274d945d5840879f85e4c938478ad1c510a5778`。原d947输入与r2仅有checkout attributes变化，见[精确对比](../target/verification/continuation-394-ci-attributes-final/result.json)；所有产品Rust代码及8个CI入口文件保持。Windows客户包的provenance保留其实际打包时d947输入身份，不回写旧包；其程序和政策字节与r2对应源一致。

[r2 ZIP审计](../target/verification/continuation-394-source-zip-audit-r2/result.json)核对1328个精确条目、逐项大小/SHA、相邻shared快照与排除项。会话英文简报、CODEX_CONTEXT、AGENTS、本机环境盘点、Git、缓存及私有配置未入包。第一份源码ZIP保留，r2用新文件名交付。

首版冻结源码的第二次七包CI实际336通过、0失败、10项登记ignored，兼容政策103项通过，见[首版成功收据](../target/verification/continuation-394-source-receiver/qi/target/verification/ci-394-clean-second/result.json)。r2在`F:\Qi候选接收 394\开发者源码 r2\qi`全新ZIP解压目录完成最终七包CI，同样336通过、0失败、10项登记ignored，政策103项通过，源码身份前后均为33f079。原始结果及日志有[111份等字节规范副本](../target/verification/continuation-394-clean-source-r2-final/copy-receipt.json)，[最终核心结果](../target/verification/continuation-394-clean-source-r2-final/result.json)保留实际运行路径。[单独公共SDK接收](../target/verification/continuation-394-sdk-zip-receiver/result.json)1项通过，实际编译、绑定返回42、重编译后拒绝旧绑定、重新绑定再返回42。

CI基础设施控制包含准备33/33、inventory10/10、PowerShell AST13/13、YAML31/31、workflow run AST8/8，以及真实共享62文件VerifyOnly，见[CI审查](../target/verification/continuation-394-ci-static-freshfinal/result.json)。加入配置业务、夹具及for-semantics输入，修复父路径含target时错误排除输入，排除内部上下文文件，workflow显式使用394并保留通用入口默认391。Hosted只运行核心七包；需要交互桌面的Windows job和模拟器Android job保持显式选择。

## 远程接入

候选Git commit为`aea0b441ce6e9c5afc416406f8bbce5a0fc6ccf6`，tree为`83a8018b70be352e64a476f2af1f397dca041b95`。1264份Qi仓内文件的Git blob与r2清单逐字节匹配；shared以显式bundle进入Qi仓。候选使用无parent的root commit，防止原本地历史中的内部上下文被带上远程。原master HEAD、HEAD文件和live index摘要保持，见[候选提交收据](../target/verification/continuation-394-git-candidate-third/result.json)。

私有仓库[sulinaillqw-cpu/qi-language](https://github.com/sulinaillqw-cpu/qi-language)已实际建立，origin已配置。首次服务推送因OAuth缺workflow scope被拒，见[服务收据](../target/verification/continuation-394-hosted-second/result.json)。后续[授权回传](../target/verification/continuation-394-auth-recovery/result.json)和[首次真实推送](../target/verification/continuation-394-hosted-third/result.json)成功。没有向CI secrets写入用户广域凭据。

首次真实[run 43715983149](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43715983149)失败，兼容政策103、shared准备62及461条源码前后身份通过，七包未完成；`application_runner`的七个Windows测试失败。原始job日志、run日志ZIP、服务artifact及API摘要核对见[首次托管收据](../target/verification/continuation-394-hosted-receipts/result.json)。首次日志没有实际TEMP值，不能直接断定其环境路径。

随后使用Win32实际8.3短名`C:\Windows\Temp\QI-HOS~1`在本机运行相同14测试，原fixture复现同七项失败。仅把测试创建的目录解析成长路径、移除Windows磁盘verbatim前缀，并保留自有目录清理断言；同短TEMP和普通TEMP各14项通过、0忽略、0过滤，[前后对照](../target/verification/continuation-394-hosted-path-fix/result.json)保留。生产路径策略不变。

r3仅包含上述fixture修改及workflow打印实际TEMP两项差异，CI输入461条聚合为`ad5dedbc355f7ad1d4f1ad4d52c1274285d2a271ee4514dcbafcdf8cbdc450e3`，清单SHA256 `501a7dc77eda0bc941dc90ff0e1dfbf2a2ee57a48255e10f8c609ef5317c080e`。新commit `99de5bb54b4b60655a2862ef3d168d7779c1d68b`以aea候选为唯一parent，tree `f869dbe14494adf006965848bdac939e9e5f67bc`，1264个Git blob与r3清单精确匹配，[源码与提交收据](../target/verification/continuation-394-source-r3-finalization/result.json)及[常规fast-forward推送](../target/verification/continuation-394-hosted-fix-push-3/result.json)通过。原本地master/HEAD/index保持。固定IP重连两次被reset，改回系统DNS后成功；失败收据保留，没有改全局网络配置。

修复后的真实[run 43717567532](https://github.com/sulinaillqw-cpu/qi-language/actions/runs/43717567532)，attempt 1，commit `99de5bb54b4b60655a2862ef3d168d7779c1d68b`，已完成success：完整七包336通过、0失败、10项登记ignored，政策103项、shared准备62文件通过。461条源码逐key字节数与SHA同r3输入匹配，运行前后聚合均为ad5dedbc。原始job日志、run日志ZIP和下载artifact按GitHub API摘要核对，见[最终托管收据](../target/verification/continuation-394-hosted-fixed-receipts/result.json)。新增日志观察的是.NET的GetTempPath长路径，没有直接打印Rust的temp_dir；首次失败环境的具体路径条件仍未直接记录，不把本机短TEMP复现写成已证实首次云端根因。

Windows与Android托管UI job按push配置均为skipped，未冒充托管平台验收；当前客户包的本机20阶段、CLI11命令和模拟器9阶段仍按各自收据登记。

本轮四项交付已完成：真实远程CI、三类候选分发、Java系统I/O观测与当前缺口表。本轮完成不等于全部语言生态缺口关闭。物理arm64、新候选独立Windows接收、生产签名和Java历史物理原因保持本文与缺口清单的实际状态。

## Java系统I/O诊断

[新诊断报告](../verification/inspection-records/comparisons/java-system-io/JAVA_SYSTEM_IO_394.md)和[完成收据](../target/verification/continuation-394-java-system-io-recovered-first/completion-receipt.json)记录11个新JVM、13轮、367项断言全部通过，342个静态expected数据库与4个存储专项数据库只读核验。4份JFR及Windows自有进程I/O、PDH原始观察已归档。本批最长COMMIT为6.9696ms，历史约75秒和391的718ms尖峰均未复现。首次连接/本地DLL提取和GC观察仅解释本批可见阶段，历史物理原因仍未定，人工有效工时为null。

上次中断发生在采样完成后的归档阶段，原停止原因无记录。本轮从保留的C盘临时目录恢复11个exit0进程和完整JFR，归档452文件并核对身份，没有重采后替换原记录。JFR Java事件不代表SQLite JNI物理flush，进程逻辑I/O与PDH全盘指标不提供单次物理写入因果。

## 失败、恢复与范围

| 观察到的失败 | 处理及保留证据 |
| --- | --- |
| Windows首次构建虽成功，PE仍含动态CRT | 不将请求值当结果；以最高优先级encoded flags重新构建，第二次PE检查通过，首次[失败观察](../target/verification/continuation-394-build-windows-first/crt-validation.json)保留。参数优先级参考[Cargo官方文档](https://doc.rust-lang.org/cargo/reference/config.html#buildrustflags) |
| Android aapt不能打开中文绝对APK路径 | 原生和Gradle均成功后，仅检查失败。以等SHA的ASCII副本复核包、ABI和ELF，原失败收据及[恢复收据](../target/verification/continuation-394-build-android-first/apk-inspection-recovery/result.json)分列 |
| Android首次UI时settings服务未就绪 | 0阶段失败保留；确认boot_completed=1及rotation服务可读后，新目录运行九阶段通过 |
| 首次干净CI存储证据路径在接收工程外 | 11个父测试的安全guard拒绝，无产品源变更；改用该接收工程自己的target/verification，新目录重跑336通过 |
| Git第一次隔离暂存混入测试生成文件 | 精确清单门禁在commit前拒绝4017项；改为manifest逐个literal pathspec，新index只含1264项 |
| Git第二次把policy换行归一化 | blob SHA门禁在commit前拒绝；显式-text保留注册输入原始字节，新r2与第三次提交通过 |
| 首次hosted的七个测试fixture失败 | 真实短TEMP本机重现同七失败，修后同组14通过；r3新child commit另触发真实云端完整门禁，首次失败原件保留 |

388的十一项缺口逐行保留，391已有能力与394候选交付分别登记。注册SDK/标准库兼容、本地包接收与实际软件测试有对应证据；registry、更多编辑器语义、容量profile、其他平台、生产签名和长期外部运行仍按缺口清单的验收条件推进。本轮没有把这些后续能力写成已实现。

2150份历史保护文件、1127份391源码胶囊与67663字节日志原前缀的最终保全结果，以及本轮全部重要制品/收据，统一归入需求394总索引。源码包中的进度文档按冻结时点保留；本文为后续收尾记录，不回写已冻结包。

最终证据按[本地冻结检查点](../target/verification/continuation-394-evidence-local.json)与[本地独立审计](../target/verification/continuation-394-local-index-audit/result.json)、[r3独立审计](../target/verification/continuation-394-source-r3-independent-audit/result.json)和[394总索引](../target/verification/continuation-394-evidence.json)归集。旧检查点的8份进度文档按冻结副本核对，当前报告单列后续实际云端结果，已冻结包及旧收据不回写。
