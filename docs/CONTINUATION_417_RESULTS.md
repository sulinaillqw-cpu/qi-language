# 需求417交付结果

2026-11-16，用户选择的四项已完成：新版Windows交付、巡检记录删除、编辑器精确跳转、依赖版本锁定及离线安装。验收使用实际巡检软件和发行包内CLI。

最终交付为 [Windows x64便携ZIP](../dist/qi-inspection-417-r2.zip)，解压后运行 `Qi巡检记录.exe`。大小6,674,255字节，SHA256为 `dd63f1d28772b1b1bbf54af37984b1272be0088d5f98fc313b35e7ba8abac047`。它包含新版桌面程序、`qi.exe`、VSIX、使用说明、标准库和构建来源记录。此包为便携程序，未提供MSI安装器。

四项实现与实测如下。

| 交付项 | 行为与验证 |
| --- | --- |
| 新Windows包 | 纳入408备注修复及本轮源码；静态CRT release构建，两程序PE导入检查通过。最终包实际窗口30个阶段通过。 |
| 记录删除 | 列表“删除”后确认或取消；删除沿Qi命令、Engine、Session、Store事务链提交；失败保留记录并可重试，ID继续递增。核心8项及窗口6阶段通过。 |
| 编辑器跳转 | 依据语义绑定和类型定位局部变量、参数、闭包捕获、循环与match绑定、普通及泛型字段；支持未保存文档、UTF-16和依赖真实URI。语义索引4项、真实LSP子进程9项通过。 |
| 依赖管理 | 本地版本目录支持semver约束、传递回溯、确定性锁文件及内容摘要快照；离线包安装、检查及运行经过实际CLI验证。依赖回归9项通过。 |

删除保留旧命令variant顺序、数据库及交换格式v1，缺失记录返回明确错误。取消、过期预览、并发revision冲突、提交门前后取消和结果丢失后的重载均有核心回归。使用方法见[删除说明](inspection-records/DELETE_417.md)。

包管理命令为 `qi deps lock`、`qi deps update`、`qi deps bundle --out DIR` 和 `qi deps install --offline --from DIR`。普通check/run/build/test/LSP/pack共同校验并直接消费锁定源码字节；安装先完成缓存、最后替换锁文件，失败保留旧锁。范围为本地文件系统catalog和离线目录包；远程下载、公开注册中心及身份签名仍待实现。完整语法和限制见[包管理指南](language-toolchain/PACKAGES_417.md)。

完整本地CI七Qi包 **366通过、0失败、10项登记ignored**，另有共享VM **15项**及兼容政策 **103项**通过。478份输入在CI前后以及最终收尾时一致，摘要 `459b21a144707fdfce88365e4dafc855f833b5ab10829dc25e097d1e2f593bd8`。定向测试已包含在366项内，不重复相加。本轮未执行417托管CI。

实际Windows软件验收全部绑定最终包桌面程序SHA256 `52a1d8e320c8368a21228880b87fd2cd54d7441e86b62c91dee1d8305d300f67`，使用本机全新隔离数据目录。

| 窗口场景 | 结果 | 证据 |
| --- | --- | --- |
| 新增、编辑、取消、筛选、重开、原生导入/导出；真实SQLite COMMIT Busy保留草稿和完整数据库，解除后重试 | 12/12 | [通用GUI](../target/verification/continuation-417-windows-generic-second/result.json) |
| 规则开关、空备注和空白备注拒绝、原草稿修正、关闭规则及重启默认状态 | 8/8 | [规则GUI](../target/verification/continuation-417-windows-rules-first/result.json) |
| 取消删除、真实锁定下删除失败、解除后同一确认重试、导出、两次重开及后续ID | 6/6 | [删除GUI](../target/verification/continuation-417-windows-delete-first/result.json) |
| 启用实际备注规则，原生文件选择器预览并提交1000条已处理记录，每条备注1999个空格加emoji，导出与重开 | 4/4 | [容量GUI](../target/verification/continuation-417-windows-capacity-first/result.json) |

容量验收对只读SQLite中的完整快照和导出文件逐字段核对，1000条全部与输入一致，revision为1、next_id为1001，见[独立比对](../target/verification/continuation-417-windows-capacity-first/independent-check.json)。所有验证均使用合成记录。

发行包内 `qi.exe` 的11条通用接收命令通过，覆盖标准库及冻结v10至v13制品和拒绝用例。离线接收另执行10条命令、33项检查：源catalog及原路径库移走后，同机第二个新目录仍可安装并运行；重复安装字节一致；独立重算摘要通过；篡改缓存被拒绝且原锁保留。见[通用CLI](../target/verification/continuation-417-windows-cli-first/result.json)及[离线接收](../target/verification/continuation-417-offline-receiver/result.json)。这属于同机接收，不代表独立机器验收。

编辑器扩展协议测试启动真实发行CLI并使用VSCode API替身，验证未保存文档同步及查询。原过程收据没有记录QI_TEST_BIN，收尾时显式指定r2并记录CLI前后摘要重跑，1项通过，见[绑定最终CLI的扩展回执](../target/verification/continuation-417-final-package-audit/extension-bound-result.json)。它不等同于重新在VSCode GUI安装VSIX。编辑器分析仍同步执行；存在语义错误时，仅提供错误前已确认的绑定结果。[编辑器回执](../target/verification/continuation-417-editor.json)记录源码及实际回归身份。

Android新增确认删除入口，当前MainActivity通过离线Kotlin编译；本轮没有构建新版APK或进行Android设备操作。物理arm64验收继续按用户决定暂缓，独立云电脑验收已取消。

首轮语义导航和LSP夹具、测试专用SQLite读取方式出现失败，修正后定向及完整CI通过，失败收据保留。通用窗口首轮因前台键盘注入无法激活原生文件对话框而失败；第二轮使用仅针对已核实本程序窗口的UIA ValuePattern路径填写、回读及单次InvokePattern确认，所有真实文件导入/导出通过。修改仅作用于[暂存UIA工具副本](../target/verification/continuation-417-ui-harness-second/MANIFEST.json)，478份CI源码保持一致，生成脚本为[prepare-ui-harness.py](../verification/releases/417/prepare-ui-harness.py)。

初版417包的编辑器说明沿用了379历史安装措辞，现已明确标注历史记录。自动审批拦截了初版包清理操作，没有删除；重新生成并验收 `417-r2` 作为唯一最终交付，旧包保留为历史。原394 Windows、Android及源码包摘要保持原值。本轮未提交、推送或替换Git历史。

独立制品审计790项通过、0失败，核对ZIP内55份文件与解压目录逐字节一致、54项payload清单、478份构建来源以及CLI、离线和扩展证据身份，见[制品审计](../target/verification/continuation-417-final-package-audit/result.json)。审计首轮误以为ZIP没有顶层目录，修正路径模型后通过，原失败收据保留。

总体剩余工作见[417缺口清单](STABLE_RELEASE_GAPS_417.md)。构建、运行验收与历史保全的统一身份记录见[最终证据索引](../target/verification/continuation-417-evidence.json)。
