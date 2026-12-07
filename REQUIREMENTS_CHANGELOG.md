# Requirements Changelog

- 2026-11-12T04:59:20+00:00: 用户在上次四条明确后续选项之后回复 1.2.3.4。D05已确认：固定递增半开for，终点每次检查求值，循环变量可赋值，continue递增一次。D06已确认：本阶段保留顶层源文件加载和qi.toml存在性检查，暂不引入模块系统。另两项仅授权分析：针对D07比较普通执行与受限执行及其影响，暂不修改实现；整理D08运算扩展与D09历史路线，给出下一阶段具体范围供用户选择。D07-D09的方案、预算数值、交付范围和额外遮蔽规则均未确认。本轮只更新本地项目文档与决策记录，保留现有代码和回归证据。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T05:33:50+00:00: 用户最新回复1.2.3.4：采用方案B首版约定并实现qi run --bounded、补齐回归与本地验证；为方案A验证Bool比较和String不等的降级路径并给最小共享改动方案但暂不实现；为P3b C0给字段、变体、match推荐契约和示例但暂不改语言；确认禁止遮蔽活动作用域绑定并更新规格记录。本轮B只改Qi CLI宿主和相关测试文档，共享工程只读。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T06:16:11+00:00: 用户最新回复1.2.3.4选择紧邻的四项后续：采用A0，仅在Qi实现String!=、Bool==、Bool!=，按运算位置生成内部辅助函数以保留诊断来源，验证指令成本，共享源码不变；采纳DATACORE_C0.md的C0-01至C0-08全部推荐契约并更新规格和确认记录，不实现DataCore新语法；为桌面五子棋设计每次落子预算、期限、失败后棋盘一致性方案，仅文档不改GUI；制定共享lyi版本锁定和升级的本地兼容验证规则，区分内部字节码版本与产物封装版本。保留已有B、D01-D06、禁止遮蔽、所有先前工作和本地手动流程，不提交发布打包或远程写入。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T07:24:49+00:00: 用户最新1.2.3.4选择四项：制定C1共享类型、值模型和编码的详细设计，仅方案不改共享源码；建立实际消费共享源码指纹基线与核验脚本，保持清单与path布局；为现有语法和A0比较建立v10黄金产物验证，不新增产品依赖，明确没有reader的限制；测量桌面规则典型局面与四方向最长扫描路径指令需求，评估推荐预算，不改GUI。保留上一轮全部改动和57项通过证据，不改变产品语义、共享源码、GUI、清单、锁文件或已分发exe，不提交发布打包或远程写入。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T08:23:05+00:00: 用户最新1.2.3.4明确选择上一条四项原文：1逐项梳理C1第12节待定设计，给推荐取舍供用户确认，保持C1未采纳未实施且不占版本或opcode；2按已交付桌面方案接入受限后台执行、取消和候选状态一次提交，采用分项5000/5000/85000/5000与重开10000指令、接受操作时100ms绝对期限、新token、字符串4096字节及零输出、严格棋盘和返回值验证与代次过滤；3把源指纹和v10黄金核验接入本地ci.ps1并保留现有24+33回归，新增桌面有意义验证，保持旧固定基线和golden不覆盖，GUI合法变化用新命名输入基线记录并保持黄金真实producer源及字节不变；4为两个本地工作区制定源码快照与恢复方案，只交方案不执行复制或恢复，保留当前修改。允许编辑Qi桌面crate源码和新增测试/脚本/文稿，不改frontend/CLI/共享源码、Cargo清单锁文件、game.qi和根exe，不发布打包提交hooks远程。此明确新选择更新了前轮GUI不实施的范围，C1仍仅设计。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T09:22:21+00:00: 用户1.2.3.4选择上一回复全部四项：采纳C1九项推荐为设计决定并制定实施切片，不改共享源码；实现双工作区快照只读预览检查dirty/untracked和秘密排除，不执行快照恢复；构建release、备份并更新根目录五子棋.exe并验证；调查窗口提前退出并补做取消/重开/关闭窗口压力。此授权取代此前C1仅建议和禁止更新根exe限制，仅允许必要Qi工具/文档以及复现确证的GUI修复，不改frontend/CLI、共享层、清单锁或规则。不提交发布部署远程，不分配协议号。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T10:19:38+00:00: 用户1.2.3.4明确选择上一final全部四项：起草C1-REG协议/资源/API登记差异供确认，暂不改共享源码；审阅真实preview18处缺口区分键名误报和未知二进制，不输出秘密值；增加窗口退出监测启动器保存异常退出码/事件记录而不改变程序行为；验证现release窗口白胜/竖向/两斜向并留证。九项架构141保持，新的数字/API仅候选稿不分配不实施。允许Qi工具/验证/文档改动，不修改Rust产品/规则/清单锁/根exe/备份/原源基线黄金，不执行snapshot或restore，不提交发布远程。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T10:47:01+00:00: 用户明确停止进一步五子棋工作，并以1.2.3.4选择上一回复四项规划：依据源码审查Qi实际软件开发能力与缺口；推荐首个非游戏实用软件并形成待确认需求；设计业务逻辑全部由Qi编写的批量文本校验工具的输入输出和验收；围绕数据结构、文件读写和构建分发重排后续优先级。本轮仅交付Qi项目本地能力审查、用途与验收候选、分期计划和状态说明；不得把推荐文件格式、产品功能、协议号、API或资源阈值自动当作确认。正式SPEC、新产品代码、共享层实现、C2/C3、文件I/O接口及构建打包实现须另行确认。本轮不运行游戏、不改产品Rust/Qi代码、清单、锁文件、共享源码、二进制、基线与黄金产物；不创建新应用仓库、源码快照或恢复，不提交发布远程写入。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-12T14:03:06+00:00: 用户最新1.2.3.4明确选择紧邻回复四项：采纳本地批量配置检查器方案并形成独立产品规格，保留现有语言根SPEC；为该工具确定最小序列、文件读写、程序结果契约，列具体API和兼容影响供确认；将首批开发拆成任务并明确Qi/共享文件所有权和通过条件；明确嵌入Qi源码运行器的首版交付方案与C1前置，保留完整codec验收。此选择确认首个产品用途、上一产品稿的业务输入语义和报告失败策略，不再重复询问是否选择配置工具。性能目标及资源数字继续待测，不自动成为已实测指标。本轮新增独立产品SPEC、系统契约草稿、架构和开发任务计划，尚不实施语言、共享层、运行器或应用。新API/集合语法/资源profile/C1提前依赖拆分及其实际编辑范围只形成一次性确认清单，不能把规划授权当编码授权。仅Qi文档及验证元数据可改，保留根SPEC、产品Rust和Qi源码、测试、清单锁、共享工作区、exe/备份/基线/金样。不运行游戏、Cargo或业务探针，不提交发布或恢复源码。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T01:15:51+00:00: 本轮用户1.2.3.4明确选择紧邻四项：采纳DELIVERY_PLAN C-02a最小schema契约并授权C-04三个共享文件的S1a实现；覆盖正反例和资源边界；执行schema及既有HIR回归并核对其他产品源码二进制原黄金保持；S1a后仅列下一批既有模型接线准确文件与差异，不实施后续片。旧共享只读边界仅对这三个文件放开；不授权其他系统API/profile/C1拆分。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T06:18:36+00:00: 用户本轮1.2.3.4选择紧邻四项，采纳NEXT_MODEL_INTEGRATION七文件建议及兼容策略，授权登记接口后实施HIR与schema接线和旧lowerer拒绝边界，覆盖全部类型携带位置正反例，运行HIR及bytecode及Qi前端CLI回归和原产物核对，完成后只列受检值与执行前验证下一批范围。源码权限仅该七文件，停止游戏，不改VM或codec。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T07:01:23+00:00: 用户本轮1.2.3.4选择紧邻四项，采纳NEXT_CHECKED_EXECUTION的V1四文件范围，授权登记受检值和预算接口后实施独立CheckedValue基础，覆盖形状跨schema共享子树深度累计预算正反例，运行受检值及既有VM回归并核对原源和产物，完成后只登记V2元数据preparation旧入口拒绝契约，先不接执行或codec。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T08:28:04+00:00: 用户再次选择紧邻四项推进V2 按候选推荐冻结接口与九文件范围 实施完整类型元数据与新lowerer和preparation 旧VM五入口与writer提前拒绝并验证无副作用 运行指定回归及原产物核验后列V3准确范围 不实施V3或codec 不运行构建游戏
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T09:23:33+00:00: 用户选择紧邻四项应用Qi原锁单行补丁并重跑原工程 冻结V3八文件受检执行推荐接口后实施 运行现有指令宿主边界资源回归并核原产物及产品下一依赖
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T10:25:24+00:00: 用户选择V3b全部四项并继续，授权先冻结非递归首阶struct和enum及穷尽match语义计费与全链路路径，再实现真实Qi源码到受检VM并验证类型预算旧Qi兼容及原产物保全。包括前端语法及原CLI接线，不包含List通用容器系统I/O新codec和reader或配置检查器业务。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T12:44:09+00:00: 用户选择V3b完成后四项后续，授权展示既有真实Qi聚合示例与准确命令，核对产品剩余能力顺序，设计最小List语法类型资源预算，整理本地文件接口和配置检查器验收范围。本轮仅形成可审阅文档与验证已有示例，不实施List或文件系统功能，不修改原语言SPEC或C0和C1，不改变业务规格及34项验收状态。设计推断标为待采纳候选，不能由本轮需求确认自动提升为已确认的语言或系统契约。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T13:08:53+00:00: 用户选择全部四项，明确采纳推荐的List V1设计及报告预检方案B。本轮授权把List语义采纳落入本地契约并登记准确未来源码路径与owner及兼容验收，确定精确文件授权与业务argv分隔设计，为B设计最小通用调用和固定结果类型，测算List累计资源并提出AppLimits候选。尚未要求实施List或I/O源码，不改根SPEC及原C0和C1或业务SPEC；新增API细节和工程数字标明设计建议而非自动视为用户已确认。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-13T14:28:27+00:00: 用户选择上轮四项源码后续，授权按二十八路径实施List完整Qi链路和兼容回归，按预检B契约登记并实现通用应用入口和文件服务，实现跨记录UTF8报告分块并验证超长JSONL不截断，使用实际Qi配置检查器测量资源并确定显式实验AppLimits。必要前置包含同schema系统prelude、固定服务指令及准备证明、通用运行器和真实Qi业务源码，Rust只实现通用能力。已有List语义和B采纳保留，本轮接口工程细节按已登记建议落地。独立机器环境若不存在如实未验，不把本地结果当全产品交付。不做游戏、源码快照、恢复、远程写入或改原SPEC和C0C1及历史证据。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T01:28:43+00:00: 用户最新1.2.3.4明确选择上一回复全部四项：制作独立Windows机器验收包与PT-31/32/34清单（本机不冒充独立机器）；补齐真实Qi配置检查器PT-04至13业务验收；新增Windows目录替换、抢先创建目标和发布门两侧取消竞态测试；实现List和Application完整字节码编码解码并保持旧v10精确兼容。此选择明确授权必要源码、独立测试、通用测试钩子、codec新入口与新格式、交付脚本及新文档，先登记实际路径。codec采用独立版本化格式和有界解析/同schema重绑定，旧v10入口与黄金保持不变。不新增外部依赖，不修改原语言SPEC、C0/C1、业务SPEC或历史证据，不做游戏、源码快照/恢复/提交/外部写入。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T03:03:05+00:00: 用户最新再次明确选择上一轮四个后续：1 用现有329-r2包在第二台Windows机器完成PT31并保存真实证据；2 为v11工件增加正式CLI加载入口并实际执行真实配置检查器；3 补齐ACL拒绝、终端输出失败、进程崩溃时的文件保护验收；4 另建34项验收状态表逐项链接证据列出未验项目。沿用本地项目F:\qi语言及相邻shared；不用游戏验证，不推送/发消息/远程写，不复制/恢复生产源码，不覆盖329/329-r2/312与旧黄金/历史证据，不改原SPEC/C0/C1/业务SPEC。独立环境先只读发现；不存在时明确未验并只向用户索取可用机器/VM路径，不虚构环境或下载/开通新云。CLI保持原嵌入源码默认行为，新增显式v11 Application工件路径；受限原始文件读取、字节/图/准备/工作预算及同一绝对期限控制，解码及profile检查成功前不打开业务规则输入、不创建报告，工件不授予文件权限且不能作为输出被覆盖。保留旧v10库兼容但Application CLI不把Legacy/Typed冒充应用。失败验收使用真实OS权限/进程，测试钩子仅在test构建存在，不向生产CLI增加crash开关；崩溃按实际Pending/Published及遗留临时文件事实登记。当前已确认选项使旧的仅准备独立包、codec仅库API成为上一轮边界，允许本轮新增消费者；旧文档保持历史。先登记文件/API/具体有限额度与验证，再实施，全部可做本地工作自主完成并给中文结果。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T04:14:31+00:00: 用户本轮1.2.3.4明确选择上一条final四项：1 将配置检查器输出创建/写出失败的退出码按原规范修正为2，保留真实错误与文件保护；2 完成PT-15全部已采纳规则头部、列数、重复、非法键/类型/存在性/上下界等拒绝矩阵，证明规则失败不读取业务输入、不发布报告；3 完成PT-26/27的64文件、64KiB单文件、1MiB总输入、128规则、4096 Unicode scalar行长、1000诊断、1MiB报告各自N-1/N/N+1实际Qi验收，区分产品业务、通用宿主及报告packer，不伪造不可达边界；4 列出PT-31需要用户提供的最少Windows目标身份/连接入口/验收目录信息，此项不要求本轮凭空完成独立机运行。范围延续实际本地软件，非游戏，无云端前提。授权必要的最小源码修复与测试，业务仍在Qi，不提高生产上限或伪造预期，发现实际已采纳规范缺陷可在登记owner内修复。保留所有原SPEC/C0/C1、原PT表、历史报告/黄金/312/329/329-r2/364源码哈希证据、旧exe和ZIP；新输出隔离，不运行旧finalizer覆盖证据，不复制或恢复生产源码，不提交发布打包部署，不远程写入，不安装外部依赖，不构建/运行游戏。输出失败出口修复不把工件/编译/参数/终端错误一概归为2，已Published的终端失败仍保留事实。所有最终状态表另建，原建设日志仅追加；同会话英文简报校验后实施，root独占Cargo调度。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T05:05:28+00:00: 用户本轮1.2.3.4明确采纳上一条四个后续，已构成本轮实施确认：第一补齐PT18特殊合法文件名及业务参数实际CLI矩阵；第二补齐PT21输出权限/路径/链接/写入/发布故障与PT23真实Qi运行错误、取消、VM预算及期限、可信位置和实际退出2验收，修复有证据的结构化错误/出口/来源缺陷；第三用当前实际release身份重测32文件总256KiB全进程至少三次，记录含启动编译准备执行发布终端的耗时、平台、进程峰值内存及有限政策，5秒仍按候选判据不改；第四在内存构造受控错误Qi业务变体并经相同验证与真实CLI工件链执行，对冻结黄金作明确失败的负对照，宿主不补造或重算正确业务。保留原规格/C0/C1/34项原判据/黄金、历史367及所有旧包exe证据，新建本轮登记/状态/结果/证据/隔离构建，只追加建设日志并验证原字节前缀，不复制或恢复生产源码。允许在登记后的runner/lib/main/local_io及独立测试/脚本内做完成上述验收的最小必要修复；若真实CLI预算/期限不可控，可新增通用显式向下收紧的正常运行限额选项（不能超过现有上限、不默认降低、不隐藏故障开关），保持LaunchConfig及旧parse_launch兼容、原argv先限额后解析、工件独立授权与同一control及可信来源。受控fault hooks仅cfg(test)或独立测试子进程，生产binary不可隐藏触发；不得提高限额或把全部error不分phase改2，已Published终端失效继续70并保留发布事实。配置业务仍完全Qi，变异源只在测试内存生成，不落盘生产源码副本，冻结golden不改；新工件与合成fixtures/报告/证据可在本轮新目录创建，ACL故障仅本轮自有合成目录并严格恢复DACL，链接权限不足如实记未执行，不改系统。根统一显式非游戏Cargo选包、互斥运行；不新依赖、不打包提交发布部署、不远程写、不重新发现Windows目标，独立PT31/32仍保留待实测。以原34判据和具体证据决定是否升级，不因测试数量自动记全通过。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T06:51:38+00:00: User selects all four previous follow-ups: document and verify direct current-executable commands with public rules and inputs; prepare the existing three-field independent Windows intake template; compare the current executable against the frozen 329-r2 package and list a proposed update scope; assess the candidate five-second threshold using existing measured evidence. Deliver one new CURRENT_BUILD_GUIDE.md plus fresh project-local command evidence and append-only construction log. Keep original SPEC, acceptance criteria, historical evidence, source, manifests, packages, and binaries frozen. Execute only current-executable public sample cases in fresh owned local NTFS directories. Do not build, package, deploy, discover or access independent environments. Threshold assessment remains a proposal until specifically confirmed.
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T08:49:11+00:00: 用户再次选择四项，已确认巡检计划并授权实施P0的Qi业务与宿主状态往返；同时比较整库替换与合并导入并细化方案，列出Android arm64精确工具版本和安装步骤，建立Qi/Go/C#共用验收夹具与成本记录。当前范围包含新增inspection-records源码与qi_inspection_core及必要测试和Cargo.lock登记，不实施P1持久化或GUI/Android，不安装系统工具。用户补问与成熟语言的差距，随实现结果给出说明。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T10:02:48+00:00: 用户选择上一轮全部四项并明确要求把六类成熟度缺口都做：确认P0并实施P1严格JSON/SQLite/会话，将Qi接入共用manifest，建设模块/依赖和常用逻辑运算与集合，完善build/test/fmt/pack及编辑器调试入口，通用库/SDK、桌面/Android产品、兼容容量回归及文档示例。自主按真实依赖分阶段推进并记录每项完成度，允许必要前端、CLI与共享层兼容扩展和新依赖，保留旧行为及原规格历史，不继续游戏，不擅自发布外部或更改系统。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-14T13:17:19+00:00: 用户新一轮1.2.3.4明确选择四个后续并授权本地实施。执行千级Map性能优化并保留原CLI100000指令1000ms同profile真实10/100/1000采样，不把单独放宽预算作为优化。实现可返回、传参和存储的完整闭包函数值，保留按值捕获、求值顺序、程序与schema身份、控制计量及旧源码与v10至v12工件兼容，允许必要的共享类型/验证/VM与新版本codec扩展。用原74快照和25步静态夹具独立实现并运行Go和C#业务对照，准确记录构建运行耗时，真实活跃工时未知则空，公平说明UI和存储等实际覆盖范围。只读发现arm64真机与独立Windows或现成VM，有实际目标及入口则运行同组验收，缺失的真实目标作为该项外部依赖索取信息，同时完成其他工作。根串行Cargo和锁，分配shared/frontend/comparison所有权，保留379源码库存、旧制品与历史黄金作为历史证据，新结果单独版本记录，不运行或开发游戏，不外部发布；本次四项授权足以直接实施和验证，不再重复确认。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-15T01:35:55+00:00: 用户再次选择上轮四项后续。实施巡检软件真实Qi函数值规则回调，默认行为不变，可配置已处理记录须备注，闭包工厂捕获开关，Session串行配置并使旧导入预览失效，Windows界面显式本次会话设置。测量复合键及长字符串Map在原CLI全部预算下的可重复累计容量边界，保留成功与预算拒绝原始计数。Go和CSharp使用现有74快照25操作夹具扩展真实SQLite持久化和重开、回滚、冲突测试，固定provider依赖及实际成本。独立Windows目标可用时执行同一便携包验收，缺目标则交可复制入口并报告待提供。手机真机继续用户暂缓。不开发运行游戏，不改历史黄金制品382和379，不外部发布。root持有英文brief，Cargo及锁串行。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-15T05:33:46+00:00: 用户选择上一轮后续1、2、3、4：基于385真实证据更新Qi与C、Rust、Go、Java、C#/.NET优缺点对照；新增Java独立巡检业务与真实SQLite实现，复用原74快照25操作和静态expected，覆盖真实锁失败重试、revision冲突、坏版本和坏JSON并记录成本；更新稳定发布剩余缺口及优先级；新增Windows验收包双击启动和自动环境预检入口，复用云端已通过的helper。保全379/382/385全部旧交付与证据，不做五子棋，不要求手机，不新增产品业务/共享VM变更。现有dist交付目录已知，用户本次明确授权制作新版验收包。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-15T08:20:45+00:00: 用户选择上一轮四个后续并授权实施：1扩展当前CI覆盖真实巡检相关七个Rust包与独立Windows GUI和Android平台门禁，保留已有只读source/v10 gate而将历史游戏验证隔离为可选，不运行五子棋；脚本输出实际测试数和机器可读收据并拒绝零测试假绿，GitHub配置可提交前本地验证，不推送或伪称已有hosted run；2制定当前Qi源码语义、bytecode v10至v13读写、SDK0.1源码绑定和Program身份、标准库0.1、本地包、JSON1/storage1/JNI1的版本兼容、升级与回滚支持政策，并增加可执行一致性门禁；不承诺未知旧reader或任意预1.0SemVer兼容；3用新诊断副本和新证据目录定位Java388约75秒异常，细分case/JDBC/壁钟与CPU、多新JVM/同JVM样本，原七Java源/锁/runner/fixture/证据不动，不猜JIT/杀毒或虚构人工工时；4补真实巡检SQLite在新建合成库上的子进程强杀恢复、受控WAL损坏及CommitUnknown后停止写入和重开核对测试，必要故障钩子限定cfg(test)不进入产品binary，不改业务/共享VM或伪称掉电持久性，必要修复先精确记录；root统一串行Cargo和lock、账本/英文brief/施工日志/最终证据，工作者并行独立范围。手机arm64真机仍按用户暂缓，所有379/382/385/388制品、原fixtures、冻结收据和旧库存保留，不重打旧包；本轮不新增产品发行或外部发布。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-15T09:47:31+00:00: 用户在391完成报告后再次明确选择四项后续：1配置项目Git远程仓库并跑首次托管CI；2把391修复构建为新的候选发行包并保留旧版本；3继续定位Java首次约75秒延迟并采集系统I/O证据；4新建当前发布缺口清单，对齐391成果且保留388历史报告。这是本轮直接实施、必要候选提交/推送和候选打包授权，391禁止Git变更/外部workflow/新包的约束仅限旧批次，本轮在上述精确范围更新。继续禁止游戏验证，物理arm64手机验收暂缓，不把未复现原因或未运行hosted写成完成。当前gh已登录sulinaillqw-cpu，账号无Qi/共享repo，root准备命名qi-language的私有候选仓库和显式所选源码快照，保留用户现有dirty worktree/index/分支，不推早期HEAD冒充当前源，不公开仓库。CI允许在Qi仓内_ci/shared-source捆绑当前共享源码/双lock/身份，runner还原相邻布局；原外部shared/ref入口保持可选，不把用户广域OAuth token存repo secret。先准备可审查允许清单、快照和提交再外部写；workflow权限不足时完成本地其余工作后请求必要GitHub授权。现源码inventory补齐apps/config-checker及其直接include_str/include_bytes夹具，新结果与391历史分列。候选Windows含新desktop/CLI/VSIX/标准库及规则/兼容/恢复说明，并附可接收双仓源，Android构建隔离的arm64+x86_64候选debug APK，真机运行仍未验；旧dist385/388及391证据保全，产物放项目dist新编号目录。Java只新增系统I/O诊断runner/报告，不改388/391源夹具依赖证据；root给安静窗口后实际采样，先复现再归因，系统工具仅用本机已可用权限不擅自全局设置或安装，留空未测工时。新缺口报告由当前源码/实际证据逐行映射原388十二项，分别已闭合/部分/剩余与可验收下一步，不以重复测试计数冒充成熟能力。root独占Cargo/lock/GUI/ADB/ledger/英文简报/施工日志/README/总索引，工作者不读brief，原日志仅追加。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T02:03:27+00:00: 用户本轮1.2.3.4已选择四项后续并授权实施。验证379及394历史v1合成数据库副本经当前Session/Qi业务载入、变更、导出、重开、revision及备份回滚。补齐compile/lower/prepare/invoke/codec/宿主I/O控制表及三个现有覆盖缺口组合验收。以产品默认profile验收1000/1001记录、标题120/121类别40/41备注2000/2001 Unicode scalar及操作失败后快照。使用现有UU远程云电脑接收394 Windows候选包，记录独立环境和实际UI/CLI收据。复制历史合成数据到新目录验证，按实际现有操作验收；删除功能按现状登记。必要且可复现的产品修复由root协调，不把扩大测试限额当产品通过。物理arm64继续用户暂缓。根负责ledger/同会话英文brief/log/GUI/最终结果，旧版本材料按时间点保全。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T03:22:00+00:00: 用户明确说明没有云电脑，取消原独立云电脑验收，选择上次2、3、4项。修复require_resolution_notes开启时1000条合法长备注触发VM Work额度的问题，使用原产品限额，保留Unicode scalar、ASCII空白规则、错误优先级和实际资源记账及取消控制。加强回归使401观察输入成为必须成功的验收，并验证备注中部非空白及空白拒绝。把401新增测试/CI合同和必要修复通过隔离候选提交fast-forward发布到现有私有qi-language，完整来源含当前共享代码与锁，记录真实hosted run和artifact。更新版本化缺口表并收口已取消云电脑的当前状态。旧记录按各自时间点保全，root负责ledger/同会话英文brief/log/发布，物理arm64保留暂缓安排。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T05:13:07+00:00: 用户通过1.2.3.4选择上一答复全部四项。将408修复与本轮产品改进打进新版Windows包，验证实际巡检软件完整操作流程。补齐巡检记录删除功能，验证保存、导出、重开和删除失败后状态。补齐Qi编辑器局部变量、参数和字段精确跳转，保留现有作用域、未保存文档和UTF-16行为。推进Qi包管理版本约束、依赖锁定和离线安装，通过真实CLI入口完成可复现依赖接收。用户已授权本轮构建打包，沿用项目dist交付路径；独立云电脑取消及物理arm64暂缓决定继续有效。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T07:30:21+00:00: 用户最新1.2.3.4选择上一答复四个后续。将已完成417及本轮源码同步到现有私有GitHub仓库，完成真实GitHub Actions验收；将Qi编辑器分析改为异步并验证大项目输入响应；实现Qi包的远程下载、可信签名校验与失败恢复，沿用版本锁定和离线安装；构建包含删除功能的新版Android APK，在模拟器实际验收。沿用项目dist交付，用户已授权必要构建和打包，独立云电脑取消和物理手机暂缓决定继续有效。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T10:02:35+00:00: 用户通过最新1.2.3.4选择四项后续。打包新版Windows Qi工具链和VSIX并验证真实VSCode安装及异步体验；实现声明身份驱动的references、prepareRename及跨文件rename，覆盖未保存文本、UTF16、冲突和取消；实现远程包自动密钥轮换及撤销清单，包括受信根、签名版本、有效期、防回滚、失败恢复与离线快照；把Android16阶段接入真正自动GitHub托管CI并保存APK、截图和原始回执。沿用项目dist和现有私有仓库，已授权必要打包、安装验收、源码发布和真实CI。用户另问Qi优势与苹果环境可用性，按当前实现和官方资料答复，未要求本轮新增苹果宿主。独立云电脑取消和物理手机暂缓安排继续有效。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T17:35:06+00:00: 用户最新1.2.3.4选择上一答复四个后续。使用现有巡检软件真实Qi业务公共入口演示预算耗尽、执行中取消和源码错误定位，保存原始结果、失败后旧状态和规则保全、成功重试证据。按同一嵌入业务规则需求比较Qi、Lua、Wasmtime，核对当前实现和官方资料。设计Qi与Go、C#的同业务性能及开发成本对照，复用已有静态夹具和历史实现，明确新适配器、计时边界、冷热启动、SQLite版本、重复采样及活动工时记录，当前交付为设计。根据现有实现和上述证据提炼三条对外定位，注明适用范围和证据。保留431与全部历史源码、发行包、索引和原始回执，新增演示caller及本轮文稿和证据。英文brief由root同会话保管。独立云电脑取消和物理手机暂缓继续有效。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests

- 2026-11-16T18:47:23+00:00: 用户最新1.2.3.4选择上答复四项。按已交付测量方案实现Qi、Go、C#长驻业务适配器，复用当前Qi产品与旧Go/C#业务和Store；在原74快照4组25步共同夹具上验证实际行为，保留原生诊断及显式公共分类投影；执行三方先导采样，核对准备、预热、批次、进程启动与输出物化计时边界，实际采集Windows CPU/内存并记录SQLite提供者和连接配置差异；将三条定位整理成保留证据链接的一页项目介绍。本轮新增适配器、控制器与本地证据，保留旧431/438及历史源码夹具发行包原字节，root串行协调构建与安静采样、账本/英文brief/追加日志及最终收口。先导结果按具体实现和机器解释，正式样本与人工活动成本按方案后续采集。独立云电脑取消和物理手机暂缓继续有效。
- Affected: SPEC.md, ARCHITECTURE.md, DELIVERY_PLAN.md, tests
