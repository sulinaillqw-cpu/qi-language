# Qi需求385实施与验收结果

2026-11-15。正式需求版本为385，变更事件为384。本批完成巡检规则回调、Map复合键与长字符串预算观测，以及Go/C#真实SQLite对照。Windows本机、用户提供的独立云电脑、Android模拟器和便携包结果已登记。

## 交付制品

| 制品 | 字节数 | SHA256 |
| --- | --- | --- |
| [Windows产品ZIP](F:/qi语言/dist/qi-inspection-385.zip) | 6716086 | `a963937e2636351d69d5735dbcdf258e37931a030bbacb94cb52cbf3f53cf047` |
| [Windows独立机验收ZIP r2](F:/qi语言/dist/qi-inspection-windows-acceptance-385-r2.zip) | 6739297 | `99fe9dcd64150cebcb3c4887d074d91a2f6ec0ef7f9243c1efbc73d677010aa3` |
| [Android APK](F:/qi语言/dist/qi-inspection-android-385.apk) | 16124440 | `c1de8cd3f84c583c4391c1a3717ce4bfc8bcc00c685c82154d3fcd718d708075` |

Windows产品包含巡检软件、CLI、本地库、示例、文档和VSIX。GUI采用Windows x64静态CRT发布构建，SHA256为`7db6b281306b172770a6c577d3af6d288c4fd72ca7e045aef495fa05f3872d90`。CLI与VSIX沿用需求382的已验身份，制品读取格式为10、11、12、13，生产格式为13。

独立机验收ZIP r2携带同一产品、通用UI脚本、规则专项脚本、可复制入口、Android交换夹具和MANIFEST。三份脚本与源文件、夹具与原Android导出均逐字节一致，通用helper采用云端第五轮实际执行并通过的版本。验收包内40个产品文件与产品ZIP一致。使用说明列出运行前提，PowerShell与Python工具由root另行从官方来源按固定SHA256下载和传输，并由云bootstrap复核。[r2最终包审计](F:/qi语言/target/verification/continuation-385-acceptance-r2-audit.json)

首版`qi-inspection-windows-acceptance-385.zip`及临时r2快照按各自身份保留，原始云端失败记录也保留在对应轮次。首版包身份见[初始包审计](F:/qi语言/target/verification/windows-bundle-385-first/acceptance-package-audit.json)，成功helper的源码提升见[提升记录](F:/qi语言/target/verification/continuation-385-cloud-helper-promotion.json)。

## 巡检规则回调

Windows提供“已处理记录必须填写备注（本次会话）”开关，默认关闭，经后台会话确认后生效。Qi工厂返回捕获配置的函数值，后续编辑与导入通过受检间接调用执行规则。规则切换使原导入预览失效，业务拒绝保留草稿和已提交库。重新打开软件恢复默认关闭，历史记录继续可加载、查看和导出。

独立审查发现派生JSON结构会接收位置数组，状态枚举会接收对象形式。修复后，交换根、记录、请求根、草稿、查询和规则配置采用对象限定转换，继续校验重复键、未知字段和必需字段，状态限定为open/resolved字符串。合法查询null形式保留。最终交付按修复后的源码重新构建。

Windows发布版在开发机通过8阶段实际UIA规则验收，覆盖开关确认、空备注与空白备注拒绝、完整草稿和旧库保持、补备注后只提交一次、关闭规则允许空备注，以及重开恢复默认关闭。SQLite通过独立只读连接核对字段、revision和quick_check。[规则专题](F:/qi语言/docs/inspection-records/RULE_CALLBACKS_385.md)、[本机8阶段结果](F:/qi语言/target/verification/windows-rules-385-strict-final/result.json)

## Map键预算观测

冻结需求382发布CLI及原完整受限配置，测量两类复合struct键、三种ASCII字符串长度和一种中文字符串，共六类键。每类覆盖累计插入、重复命中与缺键查询、更新、删除四种完整工作负载，形成24组相邻成功与预算失败观测。

正式批次运行813个CLI进程，464次成功、349次预期预算失败，原始stdout/stderr、源码哈希、资源计数与重复端点均已核对。复合键先触及100000指令额度，长字符串样本先触及10000000 value work额度。每个程序同时包含构造、后续操作和结果断言，其规模描述该完整工作负载。固定profile和具体源码下的观测范围详见[Map键专题](F:/qi语言/docs/language-reference/MAP_KEY_BOUNDARIES.md)与[独立审计](F:/qi语言/target/verification/continuation-385-map-complete/audit.json)。

Map保留顺序查找及不可变更新，单次查找最多比较n个键，键内容参与比较成本，连续插入累计复制O(n²)个句柄。复合键比较位置、公共字符串前缀和操作顺序都会影响用量，容量以相应profile和实际工作负载评估。

## Go/C# SQLite对照

两份独立业务实现使用原74个快照、25步操作和静态expected，真实写入SQLite单行快照表，执行revision条件更新及COMMIT失败后的独立连接核对。各交替运行三轮，每轮增加真实Busy失败与重试、双实例冲突、未知存储版本、损坏JSON四项边界，共618项通过、0失败。

另有6次独立新进程重开通过，Python只读审计核对468份数据库与原静态expected的内容、revision和quick_check。既有内存fixtures入口各99项通过。原夹具和本轮源码、二进制在采集期间身份一致。[三轮结果](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/result.json)、[数据库独立审计](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/independent-database-audit.json)

Go使用modernc.org/sqlite1.40.1与SQLite3.50.4，C#使用Microsoft.Data.Sqlite9.0.13与SQLite3.46.1。依赖锁、官方元数据、下载、冷构建及各轮进程耗时已保存。原生busy_timeout均为250ms，Microsoft provider另有1秒命令重试配置，完整样本包含故意等待Busy失败的时间。比较范围为业务与SQLite存储，宿主、UI和平台成本按后续实施采集，活跃人工工时留空。详细配置与复现入口见[SQLite对照专题](F:/qi语言/verification/inspection-records/comparisons/README.md)，实测成本见[新成本表](F:/qi语言/target/verification/continuation-385-sqlite-comparison-first/sqlite-cost-record.csv)。

## 本机与模拟器验收

| 范围 | 本轮实际结果 |
| --- | --- |
| Qi七包完整默认回归 | 317通过、0失败、9个默认ignored |
| Windows本机规则专项 | 8阶段通过 |
| Windows本机中文路径兼容 | 最终helper完整12步通过 |
| 独立Windows云电脑通用流程 | 第五轮12步通过，exit0 |
| 独立Windows云电脑规则专项 | 首轮8阶段通过 |
| Map键预算观测 | 813进程，464成功、349预期预算失败，24组邻界观测 |
| Go/C#存储夹具 | 618通过、0失败，6次独立进程重开通过 |
| Go/C#数据库只读审计 | 468份实际数据库通过 |
| Windows便携包 | 40个文件身份通过，Windows系统目录PATH下6个CLI进程通过 |
| Windows独立机验收包 | 外层46个文件、内层产品与脚本及夹具身份通过 |
| Android最终APK模拟器 | API35 x86_64九阶段通过，378条ADB命令 |
| Android双ABI静态检查 | arm64-v8a/x86_64原生库身份、ELF/ZIP 16KiB对齐及v2签名通过 |

Qi回归保留9个默认ignored状态，原始计数为[最终测试摘要](F:/qi语言/target/verification/continuation-385-qi-test-summary-final.json)，完整输出见[回归日志](F:/qi语言/target/verification/continuation-385-qi-all-final.log)。

便携包实际执行version、check、run --bounded、fmt --check、build和从System32运行run-artifact。子进程PATH仅含Windows系统目录，返回闭包与Float示例断言通过，源执行与新v13制品的stdout逐字节一致。[六进程结果](F:/qi语言/target/verification/windows-bundle-385-first/result.json)

Android最终APK使用minSdk26、targetSdk35和Android Debug证书。九阶段覆盖新增、编辑、组合筛选、应用重启、选择器旋转、进程重建导出和取消清理，应用PID从4992变为6176，cleanup_errors为空。Android页面沿用默认关闭规则配置。[最终UI结果](F:/qi语言/target/verification/android-ui-385-final/result.json)、[独立身份核验](F:/qi语言/target/verification/android-ui-385-final/identity-verification.json)、[双ABI及签名元数据](F:/qi语言/dist/qi-inspection-android-385.build.json)

## 独立云电脑与本机入口兼容

用户提供的既有UU远程云电脑实际运行目标为CLOUDCOMPUTER、Windows10 10.0.19045 x64。UI入口采用PowerShell7.6.9、Python3.14.3，目标Python的SQLite为3.50.4，运行于交互Console会话。GUI SHA256与本页产品身份一致。

规则专项在云端首轮完成8/8阶段。通用流程在第五轮完成12/12步，外层及UI进程均退出0。第五轮回收44份文件，独立核验的18项身份比对全部吻合。三次原生对话框均completed，各主按钮Invoke一次，覆盖初次导出、Android文件打开和恢复后再次导出。[第五轮原始结果](F:/qi语言/target/verification/cloud-windows-385-fifth-return/evidence/result.json)、[第五轮最终独立核验](F:/qi语言/target/verification/continuation-385-cloud-final-independent-audit.json)、[首轮规则结果](F:/qi语言/target/verification/cloud-windows-385-return/evidence/rules-first/result.json)

| 云端导出文件 | 字节数 | SHA256 |
| --- | --- | --- |
| window-export.json | 151 | `213166bea676a8876c91821e508dea20dd0b5457f00243b453dc4a51338554ce` |
| window-imported-export.json | 167 | `5b6ebaddb36c02805d033c90d202fb4dd1c0c023952550bbd80e6dd4bbe0ee2b` |

两份导出的全部字段、中文、emoji和精确CRLF核对通过。最终SQLite只读quick_check为ok，快照表一行、slot=1、storage_version=1、revision=4，payload与恢复后的167字节导出一致。真实读锁造成COMMIT失败时旧revision及payload保持，释放锁后同一草稿只提交一次。

通过云端验收的通用helper为46403字节，SHA256为`3f4b1b34c53ab392e57598cd48bfee541f8c3771557df2988548dbd36df4324e`，已纳入r2。相同helper在本机中文路径`F:\qi语言`再次执行完整12步通过，三次对话框及导入导出均完成。本机目标为Windows10.0.26300 x64，该兼容结果单独记录，两份导出和最终revision4数据库亦通过独立审核。[本机中文路径12步结果](F:/qi语言/target/verification/windows-entry-385-unicode-final/result.json)、[本机独立审核](F:/qi语言/target/verification/continuation-385-unicode-local-independent-audit.json)

云端首、二、三轮通用流程各完成8步，随后在native-export停止。第三轮UIA显示请求路径正确，原生对话框仍保留旧默认文件名并出现覆盖询问，该询问未确认。第四轮实际键入后导出成功，完成9步，后续Open对话框采用1148文件名控件布局，脚本因缺少该结构分支而停止。第五轮补齐后完成全部12步。各轮原始失败状态、窗口树、对话框轨迹和重试记录保留。[首轮原始UI结果](F:/qi语言/target/verification/cloud-windows-385-return/evidence/generic-first/ui/result.json)、[第二轮原始UI结果](F:/qi语言/target/verification/cloud-windows-385-recheck-return/evidence/generic-second/ui/result.json)、[第三轮独立核验](F:/qi语言/target/verification/continuation-385-cloud-third-independent-audit.json)、[第四轮独立核验](F:/qi语言/target/verification/continuation-385-cloud-fourth-independent-audit.json)

## 交付范围与历史保全

手机arm64真机验收由用户暂缓，Android运行结果来自上述API35 x86_64模拟器。泛型推断、本地path依赖与调试接口沿用各自当前文档范围。

379与382各六类历史制品共12份文件的当前字节数和SHA256全部匹配原交付证据，382记录的六份379历史引用一致。最终保全审核还包含385产品ZIP和首版385验收ZIP，共14件身份保持。旧阶段结果与失败尝试继续保留。[最终保全审计](F:/qi语言/target/verification/continuation-385-historical-artifact-final-audit.json)
