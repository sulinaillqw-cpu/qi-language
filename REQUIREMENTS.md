# Requirements Ledger

- Session: `session-5f67b37e6dc7`
- Phase: `confirmed`
- Ledger version: `445`

## Status Summary

- Gate: **ready**
- Can confirm: `true`

## Requirements

### REQ-ASYNC-REMOTE-ANDROID-HOSTED-20261116 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户最新1.2.3.4选择上一答复四个后续。将已完成417及本轮源码同步到现有私有GitHub仓库，完成真实GitHub Actions验收；将Qi编辑器分析改为异步并验证大项目输入响应；实现Qi包的远程下载、可信签名校验与失败恢复，沿用版本锁定和离线安装；构建包含删除功能的新版Android APK，在模拟器实际验收。沿用项目dist交付，用户已授权必要构建和打包，独立云电脑取消和物理手机暂缓决定继续有效。
- Acceptance: 真实私有托管CI成功，异步编辑交互及陈旧结果回归通过，实际HTTP签名包下载和失败恢复通过，新APK模拟器删除及旧数据流程通过。
- Evidence: `file:target/verification/continuation-next-start/requirements-input.json`

### REQ-BUDGET-TIMELINE-2DC4C26A36 [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-BUDGET-TIMELINE-A7F5F8A42C [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 上一轮312已完成并保留记录；本次用户再次明确选择全部四个后续，因此完整codec从保留后续变为当前授权实施，不与旧的阶段范围冲突。独立机项本轮交付可复制的本地验收包和清单，不声称已在第二台机器执行；PT业务矩阵使用实际Qi源码，Rust只作断言。竞态测试允许有限通用test hooks及必要修复；codec新版本支持全部现有标量/Named/List元数据及全部指令、Typed/Application profile，重新验证后方可执行，旧v10编码与原入口保持精确兼容。所有新增消费者/脚本/路径先登记，预算显式，失败和未验如实报告。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-BUDGET-TIMELINE-B7EB85B5CA [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 四项由用户明确选择，下一批七文件范围本轮已授权，无须再问。七文件是共享lyi_hir的src/schema.rs和src/lib.rs及tests/schema_binding.rs，共享lyi_bytecode的src/lowering.rs及tests/schema_rejection.rs，Qi前端src/sema.rs及tests/regressions.rs。采用带Arc实例身份的Type名义分支而非裸数字，Type去Copy且保留旧Eq和Hash和Ord兼容策略，保留旧TypedProgram构造及标量行为，真实名义名经绑定schema解析，登记绑定遍历预算和错误后实现。新类型不可在旧后端擦除后假成功。其他源及VM及model及Instruction及writer及清单锁及根SPEC及二进制黄金历史基线保持；无游戏快照恢复提交或远程写入。后续受检值与验证只做提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-BUDGET-TIMELINE-C704656636 [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 四项由用户明确选择：C1只形成可审查设计，类型ID/值布局/编码/校验/版本矩阵/资源限制建议均不得当作新实施授权或正式协议登记；指纹脚本只读取实际消费的共享输入并在Qi本地记录，明确不等于源码快照；v10黄金样本是当前生产者的新基线，不伪造旧编译器产物或reader互操作；规则计数采用真实VM预算边界测量并核对返回值，不假设VM已有耗用计数，不宣称穷举所有棋盘或严格墙钟保证。可新增Qi验证脚本、独立harness、样本、结果和文档，保持产品依赖及共享工程不变。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-BUDGET-TIMELINE-E666A9B235 [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 用户四项明确授权本轮源码实施，不再停留文稿。沿已登记List及IO契约选定必要的新有限SystemOperation和application profile，保留所有旧入口字段签名和旧费用。新增共享application模块、Qi通用runner以及配置检查器Qi源码和独立验收路径，并允许其必要清单锁依赖更新但不增加外部依赖，所有实际路径在实施登记精确记录。源码嵌入运行器使用已验证内存子集，完整codec和原黄金继续保留，不假称C1全部完成。预算和容量按实际计数报告，产品数值作为显式实验策略，未验独立机器与平台竞态不记通过。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-BUDGET-TIMELINE-EC27B3736A [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 本轮完成十二份内容文档的登记和对齐，即三份新增List实施登记、本地IO启动预检、资源预算文档以及九份现有设计和状态文档。用户已采纳List V1推荐语义和预检B。新公共API形状、CLI选项、回执机制及工程数字是本轮具体设计建议，不冒称用户逐条确认。源码实施登记为十六现有加十二新测试共二十八条未来源码路径，不在本轮改源码。保持七十四源码及清单锁文件、旧证据和原规格不变，不跑游戏，不重跑未变化Cargo套件。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-BUDGET-TIMELINE-F479D8EBDB [confirmed]

- Category: `budget_timeline`
- Risk: `high`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-0DD4032111 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮完成十二份内容文档的登记和对齐，即三份新增List实施登记、本地IO启动预检、资源预算文档以及九份现有设计和状态文档。用户已采纳List V1推荐语义和预检B。新公共API形状、CLI选项、回执机制及工程数字是本轮具体设计建议，不冒称用户逐条确认。源码实施登记为十六现有加十二新测试共二十八条未来源码路径，不在本轮改源码。保持七十四源码及清单锁文件、旧证据和原规格不变，不跑游戏，不重跑未变化Cargo套件。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-2564B8DA2E [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 用户本次1.2.3.4已明确采纳V2推荐范围并要求冻结后实施 源码仅共享bytecode的model和lib和lowering及新增verifier和preparation测试 VM的vm及新增profile_rejection测试 build的lib及新增schema_rejection测试 共九文件 采用Unit仅返回和严格return及不可达拒绝策略 owned不可变证明 全50指令类型转移 全函数控制流和局部初始化 独立显式准备与降级限额 复用既有错误码不占新协议号 build测试经bytecode重导出同源HIR类型及schema构造器 不改依赖清单锁文件HIR或V1值 先登记接口及英文门禁后实施 保留原语言SPEC和C1计划及黄金基线二进制 无游戏快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-4D4B195E67 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮明确确认的实施范围B：qi run --bounded；普通run/check兼容；编译后每次执行新建100000指令、1000ms绝对deadline、stdout与单字符串各65536UTF8字节限制和未取消token；不加可调参数或OS取消；stdin在读取前报LYI5024；成功输出一致、失败退出1且不打印缓冲，诊断使用code/span给可得位置。禁止遮蔽活动绑定已确认。另授权方案A降级路径验证和最小共享改动方案、P3b C0推荐契约示例两项分析，均不是扩展实现授权或新语法确认。验收为新增CLI回归、本地计数门禁和构建通过，共享源码/清单/锁文件/GUI/已分发exe保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-57F98ED3D4 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 四项原文对应的范围均由用户以1.2.3.4明确采纳。A0按源码运算位置追加不可由Qi源码命名的eq/not TypedFunction，左右各求值一次且左到右，不开放!、&&、||、隐式转换或DataCore实现；C0八项契约现在确认，但新envelope具体号码及新opcode仍须C1核对登记。GUI和版本策略仅交付可核对的本地方案，不改共享源码、GUI代码、依赖清单、锁文件或根目录exe。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-5EDA559FBF [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-918F398B10 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 上一轮312已完成并保留记录；本次用户再次明确选择全部四个后续，因此完整codec从保留后续变为当前授权实施，不与旧的阶段范围冲突。独立机项本轮交付可复制的本地验收包和清单，不声称已在第二台机器执行；PT业务矩阵使用实际Qi源码，Rust只作断言。竞态测试允许有限通用test hooks及必要修复；codec新版本支持全部现有标量/Named/List元数据及全部指令、Typed/Application profile，重新验证后方可执行，旧v10编码与原入口保持精确兼容。所有新增消费者/脚本/路径先登记，预算显式，失败和未验如实报告。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-925B33C3C9 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮用户回复1.2.3.4确认的规格范围：D05固定递增半开for；起点求值一次；终点每次条件检查求值；循环变量可赋值；针对该for的continue递增一次，内层continue不递增外层。D06本阶段保留顶层src/*.qi排序加载与qi.toml文件存在性检查，暂不引入清单解析或模块系统。上述两项取代历史记录中的D05/D06待确认状态；不是要求改代码。另已授权整理D07执行方式比较和D08-D09下一阶段候选范围，仅为分析，具体建议仍待用户选择。验收是规格与决策资料同步且方案明确区分已确认范围和候选；保持本地手动验证，沿用上一轮35项回归证据及其时点。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-9E65FCF8B6 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 补充消除措辞歧义：禁止的是无关的远程写入、仓库推送/发布/发送消息及系统变更；用户第一项已明确授权在其提供的独立Windows验收目标内写入本轮合成fixtures、报告和证据。发现现成可用VM或用户提供目标入口后可在该目标执行已选PT31，不扩到其他机器或系统目录。当前本机发现VirtualBox库存8项均不可访问、无运行来宾，已异步请求现成VM或第二机入口；未收到则保持该项未验，其余本地工作继续。方案上保留LaunchConfig与旧parse_launch API，新命令封装显式选择Artifact，全部原始argv限额先于过滤，禁止静默fallback到嵌入源码；新增本地lyi_build正常path依赖及新模块/测试，有限额度沿用上一轮codec显式实验值，读取程序与业务文件能力分开且生命周期不授予新权限。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-9FA56EEA0A [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 这是现有项目的规格文件恢复流程，用户以 1.2.3.4 选择的四项原文构成本次全部设计确认：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-A4BB1AAD62 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 四项由用户明确选择，下一批七文件范围本轮已授权，无须再问。七文件是共享lyi_hir的src/schema.rs和src/lib.rs及tests/schema_binding.rs，共享lyi_bytecode的src/lowering.rs及tests/schema_rejection.rs，Qi前端src/sema.rs及tests/regressions.rs。采用带Arc实例身份的Type名义分支而非裸数字，Type去Copy且保留旧Eq和Hash和Ord兼容策略，保留旧TypedProgram构造及标量行为，真实名义名经绑定schema解析，登记绑定遍历预算和错误后实现。新类型不可在旧后端擦除后假成功。其他源及VM及model及Instruction及writer及清单锁及根SPEC及二进制黄金历史基线保持；无游戏快照恢复提交或远程写入。后续受检值与验证只做提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-B5FA7096A4 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 用户1.2.3.4明确授权Qi Cargo.lock只增加既有VM到HIR一行依赖记录 并采纳V3八文件推荐范围 即shared VM checked_value和lib和checked_values测试以及新增checked_vm checked_control checked_execution host_arguments checked_execution_limits 共九个生产源码或锁路径 冻结后实施仅VerifiedProgram入口 全50现有指令但InputLine总拒绝 固定OptionInt ResultInt及原始错误来源 无schema纯标量上下文 完整宿主签名校验在copy建帧效果前 单上下文跨调用累计值与VM工作和帧槽空间限额 无Default不改旧ExecutionLimits及legacy入口 不增聚合操作或Qi语法 系统I/O List codec另片 原语言SPEC和C1契约及黄金源基线二进制保持 无游戏构建运行快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-C457D87BF2 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮由用户明确选择的交付只包括四份非游戏规划成果：Qi实际能力与缺口的源码审查；首个实用工具的推荐和待确认需求；批量文本校验工具的输入输出与验收设计；数据结构、文件读写、构建分发的后续优先级。用户已经明确取消继续五子棋工作。项目仍为本地F:\qi语言，Windows本地规划，不新增云端。只允许新增或同步Qi本地审查/方案/验收/路线文档及元数据记录；当前语言正式SPEC与所有产品实现保持，推荐用途细节与接口数字标为候选，需用户确认后才进入SPEC或实现。现有C0/C1架构决定和草稿保留，不把任何待确认候选自动采纳。验收为四项内容完整、关键结论有准确源码引用、现有与未来能力分明、真实软件验收不以游戏或测试数量替代、产品及共享输入与二进制基线保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-C4ADB4DCF2 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮四项原文全部由用户1.2.3.4明确选择并确认。C1九项推荐升级设计决定，具体envelope11/内部2/opcode52-56及诊断号仍候选待另核对登记，C2/C3不实施。只读预览仅读取F:\qi语言与F:\lianyi编程语言项目边界，秘密整文件不含值/内容hash/blob/patch，只记键名和缺口，不创建snapshot/restore。release允许备份旧根exe后更新五子棋.exe并实际验证，保留旧版可恢复；窗口压力由root实际操作，只对复现确证的问题修复，未复现不能编造根因。共享工程始终只读，原编辑、旧基线和黄金保留。无提交发布云端。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-CF32BD15C9 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-DE326BE2F4 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 采用项目内V3B_IMPLEMENTATION_REGISTRY所登记的十九源码路径，十三既有和六新增，沿用C0和C1语句match及五操作，结构体字段源码顺序求值，模式只读作用域，有限CLI策略。此前四操作及match表达式候选不采纳。用户全部四项选择和继续已确认此完整实现范围，保护原SPEC和C0及C1原文件，不改清单或锁，不涉及产品业务或List及新codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-E46EF0DEC7 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮四项由用户1.2.3.4明确采纳。采用DELIVERY_PLAN第6节S1a完整最小REG，包含原始声明与名义身份、完整引用与无环校验、全部必传且无Default的SchemaLimits、局部SchemaError，不分配全局协议号。源码仅修改共享lyi_hir的src/lib.rs模块导出、新建src/schema.rs和tests/config_tool_types.rs。允许更新Qi本地结果、计划、需求及英文brief元数据。旧Type和Value和Instruction及其他源码、Cargo清单锁、根语言SPEC、二进制备份黄金原基线均保持。运行schema和既有HIR回归，不运行游戏，不快照恢复提交发布。后续模型接线只给准确文件与差异提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-DATA-E815F445E9 [confirmed]

- Category: `data`
- Risk: `high`; confidence: `low`
- Statement: 本轮四项授权是规格与方案交付：首个实用产品已经选择批量键值配置检查器，采用既有候选稿的简单key=value与五列规则、Qi业务逻辑、JSONL报告、完整失败和partial区分、创建新报告及Windows独立运行要求；真实数据和行业不作假设。独立产品规格放docs/config-checker/SPEC.md，现有根SPEC.md继续只读。具体最小序列和通用I/O/应用结果入口、精确资源数值、C1提前消费者切片及共享文件实施权仍须在新稿中明确后一次性确认。本轮验收是四项文稿完整一致、准确源码引用、明确未来正反例和owner，保持产品与共享输入及二进制，无新产品测试通过声明。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-EDITOR-TRUST-ANDROID-AUTOCI-20261116 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户通过最新1.2.3.4选择四项后续。打包新版Windows Qi工具链和VSIX并验证真实VSCode安装及异步体验；实现声明身份驱动的references、prepareRename及跨文件rename，覆盖未保存文本、UTF16、冲突和取消；实现远程包自动密钥轮换及撤销清单，包括受信根、签名版本、有效期、防回滚、失败恢复与离线快照；把Android16阶段接入真正自动GitHub托管CI并保存APK、截图和原始回执。沿用项目dist和现有私有仓库，已授权必要打包、安装验收、源码发布和真实CI。用户另问Qi优势与苹果环境可用性，按当前实现和官方资料答复，未要求本轮新增苹果宿主。独立云电脑取消和物理手机暂缓安排继续有效。
- Acceptance: 新Windows工具链/VSIX真实VSCode可用，跨文件语义重命名通过，签名目录自动轮换撤销和回滚/失败恢复通过，GitHub托管模拟器真实16阶段成功并上传制品。
- Evidence: `file:target/verification/continuation-editor-trust-ci-start/requirements-input.json`

### REQ-FLOW-A16BE6CE73 [confirmed]

- Category: `flow`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-FLOW-FF3B42606B [confirmed]

- Category: `flow`
- Risk: `medium`; confidence: `low`
- Statement: 这是现有项目的规格文件恢复流程，用户以 1.2.3.4 选择的四项原文构成本次全部设计确认：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-3EB020A0EF [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项由用户1.2.3.4明确采纳。采用DELIVERY_PLAN第6节S1a完整最小REG，包含原始声明与名义身份、完整引用与无环校验、全部必传且无Default的SchemaLimits、局部SchemaError，不分配全局协议号。源码仅修改共享lyi_hir的src/lib.rs模块导出、新建src/schema.rs和tests/config_tool_types.rs。允许更新Qi本地结果、计划、需求及英文brief元数据。旧Type和Value和Instruction及其他源码、Cargo清单锁、根语言SPEC、二进制备份黄金原基线均保持。运行schema和既有HIR回归，不运行游戏，不快照恢复提交发布。后续模型接线只给准确文件与差异提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-4F810AED4F [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 确认的是本轮四项设计文档工作，不是List或系统契约候选的实施采纳。新文档四份为QI_AGGREGATE_QUICKSTART及POST_V3B_DELIVERY_ORDER和LIST_V1_DESIGN与LOCAL_IO_ACCEPTANCE_SCOPE，另在系统契约草稿加交叉引用并澄清与V3b已实现值模型的冲突，在README和CHECK_REPORT及CONSTRUCTION_LOG和CODEX_CONTEXT及产品DELIVERY_PLAN添加本轮状态。原SPEC及C0和C1保持，Rust与Qi源码清单锁和产物保持，不创建业务程序，不运行游戏，真实示例只执行已有check及两种run并绑定身份。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-79461209D6 [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-980F61A439 [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 本轮完成十二份内容文档的登记和对齐，即三份新增List实施登记、本地IO启动预检、资源预算文档以及九份现有设计和状态文档。用户已采纳List V1推荐语义和预检B。新公共API形状、CLI选项、回执机制及工程数字是本轮具体设计建议，不冒称用户逐条确认。源码实施登记为十六现有加十二新测试共二十八条未来源码路径，不在本轮改源码。保持七十四源码及清单锁文件、旧证据和原规格不变，不跑游戏，不重跑未变化Cargo套件。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-A31004FD5B [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 补充消除措辞歧义：禁止的是无关的远程写入、仓库推送/发布/发送消息及系统变更；用户第一项已明确授权在其提供的独立Windows验收目标内写入本轮合成fixtures、报告和证据。发现现成可用VM或用户提供目标入口后可在该目标执行已选PT31，不扩到其他机器或系统目录。当前本机发现VirtualBox库存8项均不可访问、无运行来宾，已异步请求现成VM或第二机入口；未收到则保持该项未验，其余本地工作继续。方案上保留LaunchConfig与旧parse_launch API，新命令封装显式选择Artifact，全部原始argv限额先于过滤，禁止静默fallback到嵌入源码；新增本地lyi_build正常path依赖及新模块/测试，有限额度沿用上一轮codec显式实验值，读取程序与业务文件能力分开且生命周期不授予新权限。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-A7D46F24C7 [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 本轮由用户明确选择的交付只包括四份非游戏规划成果：Qi实际能力与缺口的源码审查；首个实用工具的推荐和待确认需求；批量文本校验工具的输入输出与验收设计；数据结构、文件读写、构建分发的后续优先级。用户已经明确取消继续五子棋工作。项目仍为本地F:\qi语言，Windows本地规划，不新增云端。只允许新增或同步Qi本地审查/方案/验收/路线文档及元数据记录；当前语言正式SPEC与所有产品实现保持，推荐用途细节与接口数字标为候选，需用户确认后才进入SPEC或实现。现有C0/C1架构决定和草稿保留，不把任何待确认候选自动采纳。验收为四项内容完整、关键结论有准确源码引用、现有与未来能力分明、真实软件验收不以游戏或测试数量替代、产品及共享输入与二进制基线保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-E9E9AD0C3C [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 用户本轮1.2.3.4已确认四项原文范围，不是同意登记稿中的新候选号、资源数字或API精确签名。C1-REG输出可评审稿待确认，不编辑共享层/C2/C3。18缺口审阅只给分类/安全证据/纳入条件，不输出秘密值/原文行/secret hash/OID，不宽泛关闭scanner且原preview保留。监测器持有自有进程Handle和启动身份，退出0不能推断主动关闭，事件匹配只取白名单；不kill/close用户程序、不改后端环境或原exe。真实窗口由root操作现根release，涵盖白胜、竖/两斜向，逐步核验棋格与终局/重开。所有共享和既有产品源码只读，备份/基线/黄金保持，快照恢复仍未授权。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-INTEGRATIONS-F98E2657EB [confirmed]

- Category: `integrations`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4已明确采纳V2推荐范围并要求冻结后实施 源码仅共享bytecode的model和lib和lowering及新增verifier和preparation测试 VM的vm及新增profile_rejection测试 build的lib及新增schema_rejection测试 共九文件 采用Unit仅返回和严格return及不可达拒绝策略 owned不可变证明 全50指令类型转移 全函数控制流和局部初始化 独立显式准备与降级限额 复用既有错误码不占新协议号 build测试经bytecode重导出同源HIR类型及schema构造器 不改依赖清单锁文件HIR或V1值 先登记接口及英文门禁后实施 保留原语言SPEC和C1计划及黄金基线二进制 无游戏快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-OPERATIONS-2BCF9562F5 [confirmed]

- Category: `operations`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-OPERATIONS-4759224BFC [confirmed]

- Category: `operations`
- Risk: `medium`; confidence: `low`
- Statement: 用户本轮1.2.3.4已确认四项原文范围，不是同意登记稿中的新候选号、资源数字或API精确签名。C1-REG输出可评审稿待确认，不编辑共享层/C2/C3。18缺口审阅只给分类/安全证据/纳入条件，不输出秘密值/原文行/secret hash/OID，不宽泛关闭scanner且原preview保留。监测器持有自有进程Handle和启动身份，退出0不能推断主动关闭，事件匹配只取白名单；不kill/close用户程序、不改后端环境或原exe。真实窗口由root操作现根release，涵盖白胜、竖/两斜向，逐步核验棋格与终局/重开。所有共享和既有产品源码只读，备份/基线/黄金保持，快照恢复仍未授权。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-OPERATIONS-5791444E01 [confirmed]

- Category: `operations`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项由用户1.2.3.4明确采纳。采用DELIVERY_PLAN第6节S1a完整最小REG，包含原始声明与名义身份、完整引用与无环校验、全部必传且无Default的SchemaLimits、局部SchemaError，不分配全局协议号。源码仅修改共享lyi_hir的src/lib.rs模块导出、新建src/schema.rs和tests/config_tool_types.rs。允许更新Qi本地结果、计划、需求及英文brief元数据。旧Type和Value和Instruction及其他源码、Cargo清单锁、根语言SPEC、二进制备份黄金原基线均保持。运行schema和既有HIR回归，不运行游戏，不快照恢复提交发布。后续模型接线只给准确文件与差异提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-OPERATIONS-6C68AAF500 [confirmed]

- Category: `operations`
- Risk: `medium`; confidence: `low`
- Statement: 四项用户已明确采纳。源码范围仅共享lyi_vm的src/checked_value.rs和src/lib.rs和Cargo.toml及tests/checked_values.rs，允许HIR正常path依赖提升，不引入外部包，Cargo.lock保持。值仅String和Bool和Int及已验证schema的struct和enum，保持私有不可变载荷和名义身份，定义显式限额和同ctx累计构造计量，普通宿主Clone不冒充受限copy。其他源及旧Value和Vm和control和bytecode和writer及Qi全部源码保持，根SPEC和二进制备份原黄金历史基线保持，不游戏快照恢复提交发布远程写。V2只形成具体登记稿，协议号码profile数值仍未授权，不编码执行或codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-OPERATIONS-73A143746F [confirmed]

- Category: `operations`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项原文全部由用户1.2.3.4明确选择并确认。C1九项推荐升级设计决定，具体envelope11/内部2/opcode52-56及诊断号仍候选待另核对登记，C2/C3不实施。只读预览仅读取F:\qi语言与F:\lianyi编程语言项目边界，秘密整文件不含值/内容hash/blob/patch，只记键名和缺口，不创建snapshot/restore。release允许备份旧根exe后更新五子棋.exe并实际验证，保留旧版可恢复；窗口压力由root实际操作，只对复现确证的问题修复，未复现不能编造根因。共享工程始终只读，原编辑、旧基线和黄金保留。无提交发布云端。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-321E105FFF [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: 本轮由用户明确选择的交付只包括四份非游戏规划成果：Qi实际能力与缺口的源码审查；首个实用工具的推荐和待确认需求；批量文本校验工具的输入输出与验收设计；数据结构、文件读写、构建分发的后续优先级。用户已经明确取消继续五子棋工作。项目仍为本地F:\qi语言，Windows本地规划，不新增云端。只允许新增或同步Qi本地审查/方案/验收/路线文档及元数据记录；当前语言正式SPEC与所有产品实现保持，推荐用途细节与接口数字标为候选，需用户确认后才进入SPEC或实现。现有C0/C1架构决定和草稿保留，不把任何待确认候选自动采纳。验收为四项内容完整、关键结论有准确源码引用、现有与未来能力分明、真实软件验收不以游戏或测试数量替代、产品及共享输入与二进制基线保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-5B6D99C0AC [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: 用户明确选择四项：C1第12节仅梳理推荐供确认；桌面按DESKTOP_BOUNDED_PLAN实施后台受限VM、取消、100ms绝对期限与固定5000/5000/85000/5000分项、重开10000、4096字符串零输出、严格校验候选状态与代次过滤一次提交；ci整合源指纹/v10黄金并保留24前端33CLI回归、新增桌面验证，旧基线不覆盖且合法GUI改动记录新命名源基线；双工作区快照恢复只交方案。仅允许Qi桌面源和相应测试脚本设计文稿改动，不改frontend/CLI源、共享层、清单锁、规则源或根exe，不打包发布提交远程。新选择取代此前GUI只交方案限制，C1仍未实施。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-BF269A7640 [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: problem: 历史 SPEC.md 遗失，需要依据当前 v0.3 恢复；scope: 仅恢复规格并同步说明文字，不实现新功能；platform: 当前 Windows 本地 Qi 工作区。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-BFAD07F696 [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-CC94EB88F2 [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: 补充消除措辞歧义：禁止的是无关的远程写入、仓库推送/发布/发送消息及系统变更；用户第一项已明确授权在其提供的独立Windows验收目标内写入本轮合成fixtures、报告和证据。发现现成可用VM或用户提供目标入口后可在该目标执行已选PT31，不扩到其他机器或系统目录。当前本机发现VirtualBox库存8项均不可访问、无运行来宾，已异步请求现成VM或第二机入口；未收到则保持该项未验，其余本地工作继续。方案上保留LaunchConfig与旧parse_launch API，新命令封装显式选择Artifact，全部原始argv限额先于过滤，禁止静默fallback到嵌入源码；新增本地lyi_build正常path依赖及新模块/测试，有限额度沿用上一轮codec显式实验值，读取程序与业务文件能力分开且生命周期不授予新权限。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-DDD2005796 [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项授权是规格与方案交付：首个实用产品已经选择批量键值配置检查器，采用既有候选稿的简单key=value与五列规则、Qi业务逻辑、JSONL报告、完整失败和partial区分、创建新报告及Windows独立运行要求；真实数据和行业不作假设。独立产品规格放docs/config-checker/SPEC.md，现有根SPEC.md继续只读。具体最小序列和通用I/O/应用结果入口、精确资源数值、C1提前消费者切片及共享文件实施权仍须在新稿中明确后一次性确认。本轮验收是四项文稿完整一致、准确源码引用、明确未来正反例和owner，保持产品与共享输入及二进制，无新产品测试通过声明。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PLATFORM-F4A62AB7F4 [confirmed]

- Category: `platform`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-PROBLEM-ACBA4ECF23 [confirmed]

- Category: `problem`
- Risk: `high`; confidence: `medium`
- Statement: problem: 历史 SPEC.md 遗失，需要依据当前 v0.3 恢复；scope: 仅恢复规格并同步说明文字，不实现新功能；platform: 当前 Windows 本地 Qi 工作区。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-QI-ADVANTAGE-EVIDENCE-20261117 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户最新1.2.3.4选择上一答复四个后续。使用现有巡检软件真实Qi业务公共入口演示预算耗尽、执行中取消和源码错误定位，保存原始结果、失败后旧状态和规则保全、成功重试证据。按同一嵌入业务规则需求比较Qi、Lua、Wasmtime，核对当前实现和官方资料。设计Qi与Go、C#的同业务性能及开发成本对照，复用已有静态夹具和历史实现，明确新适配器、计时边界、冷热启动、SQLite版本、重复采样及活动工时记录，当前交付为设计。根据现有实现和上述证据提炼三条对外定位，注明适用范围和证据。保留431与全部历史源码、发行包、索引和原始回执，新增演示caller及本轮文稿和证据。英文brief由root同会话保管。独立云电脑取消和物理手机暂缓继续有效。
- Acceptance: 真实巡检Qi入口输出可复现额度错误、正指令数Run阶段取消、源码位置及成功重试；三方案官方资料对照；Go/C#公平测量设计；三条具证据和范围的定位。
- Evidence: `file:target/verification/advantage-evidence-20261117/registration/requirements-input.json`

### REQ-QI-THREE-LANGUAGE-PILOT-20261117 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户最新1.2.3.4选择上答复四项。按已交付测量方案实现Qi、Go、C#长驻业务适配器，复用当前Qi产品与旧Go/C#业务和Store；在原74快照4组25步共同夹具上验证实际行为，保留原生诊断及显式公共分类投影；执行三方先导采样，核对准备、预热、批次、进程启动与输出物化计时边界，实际采集Windows CPU/内存并记录SQLite提供者和连接配置差异；将三条定位整理成保留证据链接的一页项目介绍。本轮新增适配器、控制器与本地证据，保留旧431/438及历史源码夹具发行包原字节，root串行协调构建与安静采样、账本/英文brief/追加日志及最终收口。先导结果按具体实现和机器解释，正式样本与人工活动成本按方案后续采集。独立云电脑取消和物理手机暂缓继续有效。
- Acceptance: 三方长驻入口可用且共同99用例核对通过；先导原始样本及独立oracle可复核，CPU/内存/SQLite配置来源明确；一页介绍保留正确实测范围和证据。
- Evidence: `file:target/verification/pilot-comparison-20261117/registration/requirements-input.json`

### REQ-RECOVERY-0023266D76 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 这是现有项目的规格文件恢复流程，用户以 1.2.3.4 选择的四项原文构成本次全部设计确认：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-35949D6A37 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-56FA95ED4C [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项授权是规格与方案交付：首个实用产品已经选择批量键值配置检查器，采用既有候选稿的简单key=value与五列规则、Qi业务逻辑、JSONL报告、完整失败和partial区分、创建新报告及Windows独立运行要求；真实数据和行业不作假设。独立产品规格放docs/config-checker/SPEC.md，现有根SPEC.md继续只读。具体最小序列和通用I/O/应用结果入口、精确资源数值、C1提前消费者切片及共享文件实施权仍须在新稿中明确后一次性确认。本轮验收是四项文稿完整一致、准确源码引用、明确未来正反例和owner，保持产品与共享输入及二进制，无新产品测试通过声明。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-5AE7FC1AD6 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项由用户1.2.3.4明确采纳。采用DELIVERY_PLAN第6节S1a完整最小REG，包含原始声明与名义身份、完整引用与无环校验、全部必传且无Default的SchemaLimits、局部SchemaError，不分配全局协议号。源码仅修改共享lyi_hir的src/lib.rs模块导出、新建src/schema.rs和tests/config_tool_types.rs。允许更新Qi本地结果、计划、需求及英文brief元数据。旧Type和Value和Instruction及其他源码、Cargo清单锁、根语言SPEC、二进制备份黄金原基线均保持。运行schema和既有HIR回归，不运行游戏，不快照恢复提交发布。后续模型接线只给准确文件与差异提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-6DC776EA78 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 用户本轮1.2.3.4已确认四项原文范围，不是同意登记稿中的新候选号、资源数字或API精确签名。C1-REG输出可评审稿待确认，不编辑共享层/C2/C3。18缺口审阅只给分类/安全证据/纳入条件，不输出秘密值/原文行/secret hash/OID，不宽泛关闭scanner且原preview保留。监测器持有自有进程Handle和启动身份，退出0不能推断主动关闭，事件匹配只取白名单；不kill/close用户程序、不改后端环境或原exe。真实窗口由root操作现根release，涵盖白胜、竖/两斜向，逐步核验棋格与终局/重开。所有共享和既有产品源码只读，备份/基线/黄金保持，快照恢复仍未授权。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-7E3DCC452A [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 四项由用户明确选择，下一批七文件范围本轮已授权，无须再问。七文件是共享lyi_hir的src/schema.rs和src/lib.rs及tests/schema_binding.rs，共享lyi_bytecode的src/lowering.rs及tests/schema_rejection.rs，Qi前端src/sema.rs及tests/regressions.rs。采用带Arc实例身份的Type名义分支而非裸数字，Type去Copy且保留旧Eq和Hash和Ord兼容策略，保留旧TypedProgram构造及标量行为，真实名义名经绑定schema解析，登记绑定遍历预算和错误后实现。新类型不可在旧后端擦除后假成功。其他源及VM及model及Instruction及writer及清单锁及根SPEC及二进制黄金历史基线保持；无游戏快照恢复提交或远程写入。后续受检值与验证只做提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-91B9A282F7 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 上一轮312已完成并保留记录；本次用户再次明确选择全部四个后续，因此完整codec从保留后续变为当前授权实施，不与旧的阶段范围冲突。独立机项本轮交付可复制的本地验收包和清单，不声称已在第二台机器执行；PT业务矩阵使用实际Qi源码，Rust只作断言。竞态测试允许有限通用test hooks及必要修复；codec新版本支持全部现有标量/Named/List元数据及全部指令、Typed/Application profile，重新验证后方可执行，旧v10编码与原入口保持精确兼容。所有新增消费者/脚本/路径先登记，预算显式，失败和未验如实报告。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-9465240EFA [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 本轮明确确认的实施范围B：qi run --bounded；普通run/check兼容；编译后每次执行新建100000指令、1000ms绝对deadline、stdout与单字符串各65536UTF8字节限制和未取消token；不加可调参数或OS取消；stdin在读取前报LYI5024；成功输出一致、失败退出1且不打印缓冲，诊断使用code/span给可得位置。禁止遮蔽活动绑定已确认。另授权方案A降级路径验证和最小共享改动方案、P3b C0推荐契约示例两项分析，均不是扩展实现授权或新语法确认。验收为新增CLI回归、本地计数门禁和构建通过，共享源码/清单/锁文件/GUI/已分发exe保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-A24C201215 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 用户1.2.3.4明确授权Qi Cargo.lock只增加既有VM到HIR一行依赖记录 并采纳V3八文件推荐范围 即shared VM checked_value和lib和checked_values测试以及新增checked_vm checked_control checked_execution host_arguments checked_execution_limits 共九个生产源码或锁路径 冻结后实施仅VerifiedProgram入口 全50现有指令但InputLine总拒绝 固定OptionInt ResultInt及原始错误来源 无schema纯标量上下文 完整宿主签名校验在copy建帧效果前 单上下文跨调用累计值与VM工作和帧槽空间限额 无Default不改旧ExecutionLimits及legacy入口 不增聚合操作或Qi语法 系统I/O List codec另片 原语言SPEC和C1契约及黄金源基线二进制保持 无游戏构建运行快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-A8B572B715 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 四项用户已明确采纳。源码范围仅共享lyi_vm的src/checked_value.rs和src/lib.rs和Cargo.toml及tests/checked_values.rs，允许HIR正常path依赖提升，不引入外部包，Cargo.lock保持。值仅String和Bool和Int及已验证schema的struct和enum，保持私有不可变载荷和名义身份，定义显式限额和同ctx累计构造计量，普通宿主Clone不冒充受限copy。其他源及旧Value和Vm和control和bytecode和writer及Qi全部源码保持，根SPEC和二进制备份原黄金历史基线保持，不游戏快照恢复提交发布远程写。V2只形成具体登记稿，协议号码profile数值仍未授权，不编码执行或codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-ABCA1F823E [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: problem: 历史 SPEC.md 遗失，需要依据当前 v0.3 恢复；scope: 仅恢复规格并同步说明文字，不实现新功能；platform: 当前 Windows 本地 Qi 工作区。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-C59BAB3EBD [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 用户明确选择四项：C1第12节仅梳理推荐供确认；桌面按DESKTOP_BOUNDED_PLAN实施后台受限VM、取消、100ms绝对期限与固定5000/5000/85000/5000分项、重开10000、4096字符串零输出、严格校验候选状态与代次过滤一次提交；ci整合源指纹/v10黄金并保留24前端33CLI回归、新增桌面验证，旧基线不覆盖且合法GUI改动记录新命名源基线；双工作区快照恢复只交方案。仅允许Qi桌面源和相应测试脚本设计文稿改动，不改frontend/CLI源、共享层、清单锁、规则源或根exe，不打包发布提交远程。新选择取代此前GUI只交方案限制，C1仍未实施。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-DCA74F2B18 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 恢复现有 Qi v0.3 项目的 SPEC.md，不创建新语言项目，不变更可执行行为。用户已经通过回复 1.2.3.4 明确选择了四条原文：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。D05-D09 和遮蔽细则尚未确认，必须标成观察现状或待定。当前是本地自研项目，保持手动本地验证。验收为 SPEC.md 与 README、恢复资料一致，既有前端20项和CLI15项回归不变。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-DDFAD2F663 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项原文全部由用户1.2.3.4明确选择并确认。C1九项推荐升级设计决定，具体envelope11/内部2/opcode52-56及诊断号仍候选待另核对登记，C2/C3不实施。只读预览仅读取F:\qi语言与F:\lianyi编程语言项目边界，秘密整文件不含值/内容hash/blob/patch，只记键名和缺口，不创建snapshot/restore。release允许备份旧根exe后更新五子棋.exe并实际验证，保留旧版可恢复；窗口压力由root实际操作，只对复现确证的问题修复，未复现不能编造根因。共享工程始终只读，原编辑、旧基线和黄金保留。无提交发布云端。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-DE011CEAF8 [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-RECOVERY-EBD782274C [confirmed]

- Category: `recovery`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4已明确采纳V2推荐范围并要求冻结后实施 源码仅共享bytecode的model和lib和lowering及新增verifier和preparation测试 VM的vm及新增profile_rejection测试 build的lib及新增schema_rejection测试 共九文件 采用Unit仅返回和严格return及不可达拒绝策略 owned不可变证明 全50指令类型转移 全函数控制流和局部初始化 独立显式准备与降级限额 复用既有错误码不占新协议号 build测试经bytecode重导出同源HIR类型及schema构造器 不改依赖清单锁文件HIR或V1值 先登记接口及英文门禁后实施 保留原语言SPEC和C1计划及黄金基线二进制 无游戏快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-ROLES-1168F4E7B0 [confirmed]

- Category: `roles`
- Risk: `high`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-ROLES-2A345AFABB [confirmed]

- Category: `roles`
- Risk: `high`; confidence: `low`
- Statement: 补充消除措辞歧义：禁止的是无关的远程写入、仓库推送/发布/发送消息及系统变更；用户第一项已明确授权在其提供的独立Windows验收目标内写入本轮合成fixtures、报告和证据。发现现成可用VM或用户提供目标入口后可在该目标执行已选PT31，不扩到其他机器或系统目录。当前本机发现VirtualBox库存8项均不可访问、无运行来宾，已异步请求现成VM或第二机入口；未收到则保持该项未验，其余本地工作继续。方案上保留LaunchConfig与旧parse_launch API，新命令封装显式选择Artifact，全部原始argv限额先于过滤，禁止静默fallback到嵌入源码；新增本地lyi_build正常path依赖及新模块/测试，有限额度沿用上一轮codec显式实验值，读取程序与业务文件能力分开且生命周期不授予新权限。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-ROLES-6C2CAEE7CE [confirmed]

- Category: `roles`
- Risk: `high`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-1F053DE8AE [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 四项用户已明确采纳。源码范围仅共享lyi_vm的src/checked_value.rs和src/lib.rs和Cargo.toml及tests/checked_values.rs，允许HIR正常path依赖提升，不引入外部包，Cargo.lock保持。值仅String和Bool和Int及已验证schema的struct和enum，保持私有不可变载荷和名义身份，定义显式限额和同ctx累计构造计量，普通宿主Clone不冒充受限copy。其他源及旧Value和Vm和control和bytecode和writer及Qi全部源码保持，根SPEC和二进制备份原黄金历史基线保持，不游戏快照恢复提交发布远程写。V2只形成具体登记稿，协议号码profile数值仍未授权，不编码执行或codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-3B68F14160 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 用户明确选择四项：C1第12节仅梳理推荐供确认；桌面按DESKTOP_BOUNDED_PLAN实施后台受限VM、取消、100ms绝对期限与固定5000/5000/85000/5000分项、重开10000、4096字符串零输出、严格校验候选状态与代次过滤一次提交；ci整合源指纹/v10黄金并保留24前端33CLI回归、新增桌面验证，旧基线不覆盖且合法GUI改动记录新命名源基线；双工作区快照恢复只交方案。仅允许Qi桌面源和相应测试脚本设计文稿改动，不改frontend/CLI源、共享层、清单锁、规则源或根exe，不打包发布提交远程。新选择取代此前GUI只交方案限制，C1仍未实施。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-3E626478DE [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 本轮完成十二份内容文档的登记和对齐，即三份新增List实施登记、本地IO启动预检、资源预算文档以及九份现有设计和状态文档。用户已采纳List V1推荐语义和预检B。新公共API形状、CLI选项、回执机制及工程数字是本轮具体设计建议，不冒称用户逐条确认。源码实施登记为十六现有加十二新测试共二十八条未来源码路径，不在本轮改源码。保持七十四源码及清单锁文件、旧证据和原规格不变，不跑游戏，不重跑未变化Cargo套件。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-5DF6A76395 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 采用项目内V3B_IMPLEMENTATION_REGISTRY所登记的十九源码路径，十三既有和六新增，沿用C0和C1语句match及五操作，结构体字段源码顺序求值，模式只读作用域，有限CLI策略。此前四操作及match表达式候选不采纳。用户全部四项选择和继续已确认此完整实现范围，保护原SPEC和C0及C1原文件，不改清单或锁，不涉及产品业务或List及新codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-60635ABE02 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 上一轮312已完成并保留记录；本次用户再次明确选择全部四个后续，因此完整codec从保留后续变为当前授权实施，不与旧的阶段范围冲突。独立机项本轮交付可复制的本地验收包和清单，不声称已在第二台机器执行；PT业务矩阵使用实际Qi源码，Rust只作断言。竞态测试允许有限通用test hooks及必要修复；codec新版本支持全部现有标量/Named/List元数据及全部指令、Typed/Application profile，重新验证后方可执行，旧v10编码与原入口保持精确兼容。所有新增消费者/脚本/路径先登记，预算显式，失败和未验如实报告。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-651F5782D2 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: problem: 历史 SPEC.md 遗失，需要依据当前 v0.3 恢复；scope: 仅恢复规格并同步说明文字，不实现新功能；platform: 当前 Windows 本地 Qi 工作区。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-9CE06F30FF [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项由用户1.2.3.4明确采纳。采用DELIVERY_PLAN第6节S1a完整最小REG，包含原始声明与名义身份、完整引用与无环校验、全部必传且无Default的SchemaLimits、局部SchemaError，不分配全局协议号。源码仅修改共享lyi_hir的src/lib.rs模块导出、新建src/schema.rs和tests/config_tool_types.rs。允许更新Qi本地结果、计划、需求及英文brief元数据。旧Type和Value和Instruction及其他源码、Cargo清单锁、根语言SPEC、二进制备份黄金原基线均保持。运行schema和既有HIR回归，不运行游戏，不快照恢复提交发布。后续模型接线只给准确文件与差异提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-A19512CC18 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 本轮明确确认的实施范围B：qi run --bounded；普通run/check兼容；编译后每次执行新建100000指令、1000ms绝对deadline、stdout与单字符串各65536UTF8字节限制和未取消token；不加可调参数或OS取消；stdin在读取前报LYI5024；成功输出一致、失败退出1且不打印缓冲，诊断使用code/span给可得位置。禁止遮蔽活动绑定已确认。另授权方案A降级路径验证和最小共享改动方案、P3b C0推荐契约示例两项分析，均不是扩展实现授权或新语法确认。验收为新增CLI回归、本地计数门禁和构建通过，共享源码/清单/锁文件/GUI/已分发exe保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-A214672214 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4已明确采纳V2推荐范围并要求冻结后实施 源码仅共享bytecode的model和lib和lowering及新增verifier和preparation测试 VM的vm及新增profile_rejection测试 build的lib及新增schema_rejection测试 共九文件 采用Unit仅返回和严格return及不可达拒绝策略 owned不可变证明 全50指令类型转移 全函数控制流和局部初始化 独立显式准备与降级限额 复用既有错误码不占新协议号 build测试经bytecode重导出同源HIR类型及schema构造器 不改依赖清单锁文件HIR或V1值 先登记接口及英文门禁后实施 保留原语言SPEC和C1计划及黄金基线二进制 无游戏快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-A45CFC8909 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 用户1.2.3.4明确授权Qi Cargo.lock只增加既有VM到HIR一行依赖记录 并采纳V3八文件推荐范围 即shared VM checked_value和lib和checked_values测试以及新增checked_vm checked_control checked_execution host_arguments checked_execution_limits 共九个生产源码或锁路径 冻结后实施仅VerifiedProgram入口 全50现有指令但InputLine总拒绝 固定OptionInt ResultInt及原始错误来源 无schema纯标量上下文 完整宿主签名校验在copy建帧效果前 单上下文跨调用累计值与VM工作和帧槽空间限额 无Default不改旧ExecutionLimits及legacy入口 不增聚合操作或Qi语法 系统I/O List codec另片 原语言SPEC和C1契约及黄金源基线二进制保持 无游戏构建运行快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-C008D86100 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 用户本轮1.2.3.4已确认四项原文范围，不是同意登记稿中的新候选号、资源数字或API精确签名。C1-REG输出可评审稿待确认，不编辑共享层/C2/C3。18缺口审阅只给分类/安全证据/纳入条件，不输出秘密值/原文行/secret hash/OID，不宽泛关闭scanner且原preview保留。监测器持有自有进程Handle和启动身份，退出0不能推断主动关闭，事件匹配只取白名单；不kill/close用户程序、不改后端环境或原exe。真实窗口由root操作现根release，涵盖白胜、竖/两斜向，逐步核验棋格与终局/重开。所有共享和既有产品源码只读，备份/基线/黄金保持，快照恢复仍未授权。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-C778AF0EA1 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 四项由用户明确选择，下一批七文件范围本轮已授权，无须再问。七文件是共享lyi_hir的src/schema.rs和src/lib.rs及tests/schema_binding.rs，共享lyi_bytecode的src/lowering.rs及tests/schema_rejection.rs，Qi前端src/sema.rs及tests/regressions.rs。采用带Arc实例身份的Type名义分支而非裸数字，Type去Copy且保留旧Eq和Hash和Ord兼容策略，保留旧TypedProgram构造及标量行为，真实名义名经绑定schema解析，登记绑定遍历预算和错误后实现。新类型不可在旧后端擦除后假成功。其他源及VM及model及Instruction及writer及清单锁及根SPEC及二进制黄金历史基线保持；无游戏快照恢复提交或远程写入。后续受检值与验证只做提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-CONTINUATION-20261116 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户本轮1.2.3.4已选择四项后续并授权实施。验证379及394历史v1合成数据库副本经当前Session/Qi业务载入、变更、导出、重开、revision及备份回滚。补齐compile/lower/prepare/invoke/codec/宿主I/O控制表及三个现有覆盖缺口组合验收。以产品默认profile验收1000/1001记录、标题120/121类别40/41备注2000/2001 Unicode scalar及操作失败后快照。使用现有UU远程云电脑接收394 Windows候选包，记录独立环境和实际UI/CLI收据。复制历史合成数据到新目录验证，按实际现有操作验收；删除功能按现状登记。必要且可复现的产品修复由root协调，不把扩大测试限额当产品通过。物理arm64继续用户暂缓。根负责ledger/同会话英文brief/log/GUI/最终结果，旧版本材料按时间点保全。
- Acceptance: 四项分别形成真实入口结果、实际程序与数据身份、失败恢复和范围说明。
- Evidence: `file:target/verification/continuation-next-20261116/requirements-input.json`

### REQ-SCOPE-E06966C17C [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 四项原文对应的范围均由用户以1.2.3.4明确采纳。A0按源码运算位置追加不可由Qi源码命名的eq/not TypedFunction，左右各求值一次且左到右，不开放!、&&、||、隐式转换或DataCore实现；C0八项契约现在确认，但新envelope具体号码及新opcode仍须C1核对登记。GUI和版本策略仅交付可核对的本地方案，不改共享源码、GUI代码、依赖清单、锁文件或根目录exe。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-E1CFB2E185 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 四项由用户明确选择：C1只形成可审查设计，类型ID/值布局/编码/校验/版本矩阵/资源限制建议均不得当作新实施授权或正式协议登记；指纹脚本只读取实际消费的共享输入并在Qi本地记录，明确不等于源码快照；v10黄金样本是当前生产者的新基线，不伪造旧编译器产物或reader互操作；规则计数采用真实VM预算边界测量并核对返回值，不假设VM已有耗用计数，不宣称穷举所有棋盘或严格墙钟保证。可新增Qi验证脚本、独立harness、样本、结果和文档，保持产品依赖及共享工程不变。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-ED012E9575 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 确认的是本轮四项设计文档工作，不是List或系统契约候选的实施采纳。新文档四份为QI_AGGREGATE_QUICKSTART及POST_V3B_DELIVERY_ORDER和LIST_V1_DESIGN与LOCAL_IO_ACCEPTANCE_SCOPE，另在系统契约草稿加交叉引用并澄清与V3b已实现值模型的冲突，在README和CHECK_REPORT及CONSTRUCTION_LOG和CODEX_CONTEXT及产品DELIVERY_PLAN添加本轮状态。原SPEC及C0和C1保持，Rust与Qi源码清单锁和产物保持，不创建业务程序，不运行游戏，真实示例只执行已有check及两种run并绑定身份。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-EEE6ECD807 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 本轮用户回复1.2.3.4确认的规格范围：D05固定递增半开for；起点求值一次；终点每次条件检查求值；循环变量可赋值；针对该for的continue递增一次，内层continue不递增外层。D06本阶段保留顶层src/*.qi排序加载与qi.toml文件存在性检查，暂不引入清单解析或模块系统。上述两项取代历史记录中的D05/D06待确认状态；不是要求改代码。另已授权整理D07执行方式比较和D08-D09下一阶段候选范围，仅为分析，具体建议仍待用户选择。验收是规格与决策资料同步且方案明确区分已确认范围和候选；保持本地手动验证，沿用上一轮35项回归证据及其时点。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-F36793012F [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-F5C7A37968 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SCOPE-NOTES-FIX-PUBLISH-20261116 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户明确说明没有云电脑，取消原独立云电脑验收，选择上次2、3、4项。修复require_resolution_notes开启时1000条合法长备注触发VM Work额度的问题，优化重复扫描并按声明容量校准巡检专用有限profile，保留Unicode scalar、ASCII空白规则、错误优先级和实际资源记账及取消控制。加强回归使401观察输入成为必须成功的验收，并验证备注中部非空白及空白拒绝。把401新增测试/CI合同和必要修复通过隔离候选提交fast-forward发布到现有私有qi-language，完整来源含当前共享代码与锁，记录真实hosted run和artifact。更新版本化缺口表并收口已取消云电脑的当前状态。旧记录按各自时间点保全，root负责ledger/同会话英文brief/log/发布，物理arm64保留暂缓安排。 用户授权的是容量修复、私有仓库发布与缺口更新，具体profile数值属于本轮工程选择。
- Acceptance: 同一输入修前失败修后通过、正常产品入口与CI覆盖、真实私有仓库hosted成功以及当前缺口表。
- Evidence: `agent_interpretation_correction:docs/CONTINUATION_408_PLAN.md`

### REQ-SCOPE-PRODUCT-EDITOR-PACKAGES-20261116 [confirmed]

- Category: `scope`
- Risk: `medium`; confidence: `high`
- Statement: 用户通过1.2.3.4选择上一答复全部四项。将408修复与本轮产品改进打进新版Windows包，验证实际巡检软件完整操作流程。补齐巡检记录删除功能，验证保存、导出、重开和删除失败后状态。补齐Qi编辑器局部变量、参数和字段精确跳转，保留现有作用域、未保存文档和UTF-16行为。推进Qi包管理版本约束、依赖锁定和离线安装，通过真实CLI入口完成可复现依赖接收。用户已授权本轮构建打包，沿用项目dist交付路径；独立云电脑取消及物理arm64暂缓决定继续有效。
- Acceptance: 新版Windows包实际巡检流程通过；删除事务及重开回归通过；精确语义跳转回归通过；版本解析锁定与离线CLI接收通过。
- Evidence: `file:target/verification/continuation-four-features-start/requirements-input.json`

### REQ-SECURITY-14D906F54F [confirmed]

- Category: `security`
- Risk: `high`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SECURITY-BBFA86D6C5 [confirmed]

- Category: `security`
- Risk: `high`; confidence: `low`
- Statement: 用户本轮1.2.3.4已确认四项原文范围，不是同意登记稿中的新候选号、资源数字或API精确签名。C1-REG输出可评审稿待确认，不编辑共享层/C2/C3。18缺口审阅只给分类/安全证据/纳入条件，不输出秘密值/原文行/secret hash/OID，不宽泛关闭scanner且原preview保留。监测器持有自有进程Handle和启动身份，退出0不能推断主动关闭，事件匹配只取白名单；不kill/close用户程序、不改后端环境或原exe。真实窗口由root操作现根release，涵盖白胜、竖/两斜向，逐步核验棋格与终局/重开。所有共享和既有产品源码只读，备份/基线/黄金保持，快照恢复仍未授权。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-06BE050938 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项授权是规格与方案交付：首个实用产品已经选择批量键值配置检查器，采用既有候选稿的简单key=value与五列规则、Qi业务逻辑、JSONL报告、完整失败和partial区分、创建新报告及Windows独立运行要求；真实数据和行业不作假设。独立产品规格放docs/config-checker/SPEC.md，现有根SPEC.md继续只读。具体最小序列和通用I/O/应用结果入口、精确资源数值、C1提前消费者切片及共享文件实施权仍须在新稿中明确后一次性确认。本轮验收是四项文稿完整一致、准确源码引用、明确未来正反例和owner，保持产品与共享输入及二进制，无新产品测试通过声明。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-2CC77EE53F [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 本轮明确确认的实施范围B：qi run --bounded；普通run/check兼容；编译后每次执行新建100000指令、1000ms绝对deadline、stdout与单字符串各65536UTF8字节限制和未取消token；不加可调参数或OS取消；stdin在读取前报LYI5024；成功输出一致、失败退出1且不打印缓冲，诊断使用code/span给可得位置。禁止遮蔽活动绑定已确认。另授权方案A降级路径验证和最小共享改动方案、P3b C0推荐契约示例两项分析，均不是扩展实现授权或新语法确认。验收为新增CLI回归、本地计数门禁和构建通过，共享源码/清单/锁文件/GUI/已分发exe保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-54DB6134F6 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 用户四项明确授权本轮源码实施，不再停留文稿。沿已登记List及IO契约选定必要的新有限SystemOperation和application profile，保留所有旧入口字段签名和旧费用。新增共享application模块、Qi通用runner以及配置检查器Qi源码和独立验收路径，并允许其必要清单锁依赖更新但不增加外部依赖，所有实际路径在实施登记精确记录。源码嵌入运行器使用已验证内存子集，完整codec和原黄金继续保留，不假称C1全部完成。预算和容量按实际计数报告，产品数值作为显式实验策略，未验独立机器与平台竞态不记通过。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-721BB62B1E [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 本轮用户回复1.2.3.4确认的规格范围：D05固定递增半开for；起点求值一次；终点每次条件检查求值；循环变量可赋值；针对该for的continue递增一次，内层continue不递增外层。D06本阶段保留顶层src/*.qi排序加载与qi.toml文件存在性检查，暂不引入清单解析或模块系统。上述两项取代历史记录中的D05/D06待确认状态；不是要求改代码。另已授权整理D07执行方式比较和D08-D09下一阶段候选范围，仅为分析，具体建议仍待用户选择。验收是规格与决策资料同步且方案明确区分已确认范围和候选；保持本地手动验证，沿用上一轮35项回归证据及其时点。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-83D8CD80BF [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 本轮由用户明确选择的交付只包括四份非游戏规划成果：Qi实际能力与缺口的源码审查；首个实用工具的推荐和待确认需求；批量文本校验工具的输入输出与验收设计；数据结构、文件读写、构建分发的后续优先级。用户已经明确取消继续五子棋工作。项目仍为本地F:\qi语言，Windows本地规划，不新增云端。只允许新增或同步Qi本地审查/方案/验收/路线文档及元数据记录；当前语言正式SPEC与所有产品实现保持，推荐用途细节与接口数字标为候选，需用户确认后才进入SPEC或实现。现有C0/C1架构决定和草稿保留，不把任何待确认候选自动采纳。验收为四项内容完整、关键结论有准确源码引用、现有与未来能力分明、真实软件验收不以游戏或测试数量替代、产品及共享输入与二进制基线保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-AF44745684 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 恢复现有 Qi v0.3 项目的 SPEC.md，不创建新语言项目，不变更可执行行为。用户已经通过回复 1.2.3.4 明确选择了四条原文：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。D05-D09 和遮蔽细则尚未确认，必须标成观察现状或待定。当前是本地自研项目，保持手动本地验证。验收为 SPEC.md 与 README、恢复资料一致，既有前端20项和CLI15项回归不变。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-B1CCB61491 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-C1C2B0A69C [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 四项由用户明确选择，下一批七文件范围本轮已授权，无须再问。七文件是共享lyi_hir的src/schema.rs和src/lib.rs及tests/schema_binding.rs，共享lyi_bytecode的src/lowering.rs及tests/schema_rejection.rs，Qi前端src/sema.rs及tests/regressions.rs。采用带Arc实例身份的Type名义分支而非裸数字，Type去Copy且保留旧Eq和Hash和Ord兼容策略，保留旧TypedProgram构造及标量行为，真实名义名经绑定schema解析，登记绑定遍历预算和错误后实现。新类型不可在旧后端擦除后假成功。其他源及VM及model及Instruction及writer及清单锁及根SPEC及二进制黄金历史基线保持；无游戏快照恢复提交或远程写入。后续受检值与验证只做提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-CDB85E2DA4 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 补充消除措辞歧义：禁止的是无关的远程写入、仓库推送/发布/发送消息及系统变更；用户第一项已明确授权在其提供的独立Windows验收目标内写入本轮合成fixtures、报告和证据。发现现成可用VM或用户提供目标入口后可在该目标执行已选PT31，不扩到其他机器或系统目录。当前本机发现VirtualBox库存8项均不可访问、无运行来宾，已异步请求现成VM或第二机入口；未收到则保持该项未验，其余本地工作继续。方案上保留LaunchConfig与旧parse_launch API，新命令封装显式选择Artifact，全部原始argv限额先于过滤，禁止静默fallback到嵌入源码；新增本地lyi_build正常path依赖及新模块/测试，有限额度沿用上一轮codec显式实验值，读取程序与业务文件能力分开且生命周期不授予新权限。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-F9978681E2 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 上一轮312已完成并保留记录；本次用户再次明确选择全部四个后续，因此完整codec从保留后续变为当前授权实施，不与旧的阶段范围冲突。独立机项本轮交付可复制的本地验收包和清单，不声称已在第二台机器执行；PT业务矩阵使用实际Qi源码，Rust只作断言。竞态测试允许有限通用test hooks及必要修复；codec新版本支持全部现有标量/Named/List元数据及全部指令、Typed/Application profile，重新验证后方可执行，旧v10编码与原入口保持精确兼容。所有新增消费者/脚本/路径先登记，预算显式，失败和未验如实报告。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-SUCCESS-FD390E2E18 [confirmed]

- Category: `success`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-07BBACA9D2 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 本次恢复规格文件的用户是本地项目开发者；不新增登录角色、权限、数据模型或数据库，不新增安全和密钥机制、外部API、部署维护或预算费用截止时间需求，以上均属于本次范围排除。Windows 本地工作流保持现状。验收是将已经通过 1.2.3.4 确认的 D01-D04 写入 SPEC.md 并同步说明：按当前 v0.3 恢复且历史路线入附录；let类型固定可赋值、参数不可变；Unit和return限制不变；错误码与源位置稳定、文案不逐字承诺。其他观察不得当成新的设计确认。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-09DFB2F57D [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 本轮用户回复1.2.3.4确认的规格范围：D05固定递增半开for；起点求值一次；终点每次条件检查求值；循环变量可赋值；针对该for的continue递增一次，内层continue不递增外层。D06本阶段保留顶层src/*.qi排序加载与qi.toml文件存在性检查，暂不引入清单解析或模块系统。上述两项取代历史记录中的D05/D06待确认状态；不是要求改代码。另已授权整理D07执行方式比较和D08-D09下一阶段候选范围，仅为分析，具体建议仍待用户选择。验收是规格与决策资料同步且方案明确区分已确认范围和候选；保持本地手动验证，沿用上一轮35项回归证据及其时点。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-0B71553320 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项由用户1.2.3.4明确采纳。采用DELIVERY_PLAN第6节S1a完整最小REG，包含原始声明与名义身份、完整引用与无环校验、全部必传且无Default的SchemaLimits、局部SchemaError，不分配全局协议号。源码仅修改共享lyi_hir的src/lib.rs模块导出、新建src/schema.rs和tests/config_tool_types.rs。允许更新Qi本地结果、计划、需求及英文brief元数据。旧Type和Value和Instruction及其他源码、Cargo清单锁、根语言SPEC、二进制备份黄金原基线均保持。运行schema和既有HIR回归，不运行游戏，不快照恢复提交发布。后续模型接线只给准确文件与差异提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-0CEB0FB610 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 用户1.2.3.4明确授权Qi Cargo.lock只增加既有VM到HIR一行依赖记录 并采纳V3八文件推荐范围 即shared VM checked_value和lib和checked_values测试以及新增checked_vm checked_control checked_execution host_arguments checked_execution_limits 共九个生产源码或锁路径 冻结后实施仅VerifiedProgram入口 全50现有指令但InputLine总拒绝 固定OptionInt ResultInt及原始错误来源 无schema纯标量上下文 完整宿主签名校验在copy建帧效果前 单上下文跨调用累计值与VM工作和帧槽空间限额 无Default不改旧ExecutionLimits及legacy入口 不增聚合操作或Qi语法 系统I/O List codec另片 原语言SPEC和C1契约及黄金源基线二进制保持 无游戏构建运行快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-250B939243 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 恢复现有 Qi v0.3 项目的 SPEC.md，不创建新语言项目，不变更可执行行为。用户已经通过回复 1.2.3.4 明确选择了四条原文：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。D05-D09 和遮蔽细则尚未确认，必须标成观察现状或待定。当前是本地自研项目，保持手动本地验证。验收为 SPEC.md 与 README、恢复资料一致，既有前端20项和CLI15项回归不变。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-282633DEA6 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 四项用户已明确采纳。源码范围仅共享lyi_vm的src/checked_value.rs和src/lib.rs和Cargo.toml及tests/checked_values.rs，允许HIR正常path依赖提升，不引入外部包，Cargo.lock保持。值仅String和Bool和Int及已验证schema的struct和enum，保持私有不可变载荷和名义身份，定义显式限额和同ctx累计构造计量，普通宿主Clone不冒充受限copy。其他源及旧Value和Vm和control和bytecode和writer及Qi全部源码保持，根SPEC和二进制备份原黄金历史基线保持，不游戏快照恢复提交发布远程写。V2只形成具体登记稿，协议号码profile数值仍未授权，不编码执行或codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-30000CF5EB [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 用户四项明确授权本轮源码实施，不再停留文稿。沿已登记List及IO契约选定必要的新有限SystemOperation和application profile，保留所有旧入口字段签名和旧费用。新增共享application模块、Qi通用runner以及配置检查器Qi源码和独立验收路径，并允许其必要清单锁依赖更新但不增加外部依赖，所有实际路径在实施登记精确记录。源码嵌入运行器使用已验证内存子集，完整codec和原黄金继续保留，不假称C1全部完成。预算和容量按实际计数报告，产品数值作为显式实验策略，未验独立机器与平台竞态不记通过。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-4D6E814FED [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 这是现有项目的规格文件恢复流程，用户以 1.2.3.4 选择的四项原文构成本次全部设计确认：D01：先按当前 v0.3 恢复规格，历史未来路线放附录。D02：保留 let 类型固定但可赋值、函数参数不可变的语义。D03：保留当前 Unit 与 return 限制，暂不扩展语法。D04：稳定错误码和源位置，错误文案暂不承诺逐字兼容。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-58F8866782 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 四项由用户明确选择，下一批七文件范围本轮已授权，无须再问。七文件是共享lyi_hir的src/schema.rs和src/lib.rs及tests/schema_binding.rs，共享lyi_bytecode的src/lowering.rs及tests/schema_rejection.rs，Qi前端src/sema.rs及tests/regressions.rs。采用带Arc实例身份的Type名义分支而非裸数字，Type去Copy且保留旧Eq和Hash和Ord兼容策略，保留旧TypedProgram构造及标量行为，真实名义名经绑定schema解析，登记绑定遍历预算和错误后实现。新类型不可在旧后端擦除后假成功。其他源及VM及model及Instruction及writer及清单锁及根SPEC及二进制黄金历史基线保持；无游戏快照恢复提交或远程写入。后续受检值与验证只做提案。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-6AA8D29191 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4明确选择四个已有后续提示，已构成实施确认。确认本轮在本地项目直接完成v11 Application工件CLI入口、真实失败场景验收和新34项状态表；独立Windows环境先只读发现，有现成可授权本地VM才运行既有验收包，否则真实标记未验并索取机器/VM入口，不把没有环境当成其他三项的阻塞。不改原规格和历史，只新增本轮登记/证据；允许runner本地lyi_build从dev依赖升正常path依赖，不引新外部包。工件显式选择/有限文件装载/同一control、profile及权限边界先登记后实现，业务仍Qi；测试钩子不能在生产binary可触发。ACL改动只限本轮新建合成临时目录，不改项目/系统/用户文件ACL，真实终端断管和crash由测试子进程执行；崩溃不伪称自动清理或掉电持久化。构建目标隔离，Cargo显式包名并互斥，旧329/329-r2/312工件与黄金不覆盖、无远程写或发布、无游戏运行。旧完整codec为后续的说法保留其历史时间，本轮新增CLI消费者获得明确授权；其他保留边界继续有效。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-8011385746 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 用户明确选择四项：C1第12节仅梳理推荐供确认；桌面按DESKTOP_BOUNDED_PLAN实施后台受限VM、取消、100ms绝对期限与固定5000/5000/85000/5000分项、重开10000、4096字符串零输出、严格校验候选状态与代次过滤一次提交；ci整合源指纹/v10黄金并保留24前端33CLI回归、新增桌面验证，旧基线不覆盖且合法GUI改动记录新命名源基线；双工作区快照恢复只交方案。仅允许Qi桌面源和相应测试脚本设计文稿改动，不改frontend/CLI源、共享层、清单锁、规则源或根exe，不打包发布提交远程。新选择取代此前GUI只交方案限制，C1仍未实施。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-8180CBC5DC [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 本轮完成十二份内容文档的登记和对齐，即三份新增List实施登记、本地IO启动预检、资源预算文档以及九份现有设计和状态文档。用户已采纳List V1推荐语义和预检B。新公共API形状、CLI选项、回执机制及工程数字是本轮具体设计建议，不冒称用户逐条确认。源码实施登记为十六现有加十二新测试共二十八条未来源码路径，不在本轮改源码。保持七十四源码及清单锁文件、旧证据和原规格不变，不跑游戏，不重跑未变化Cargo套件。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-82B301FCCA [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 四项原文对应的范围均由用户以1.2.3.4明确采纳。A0按源码运算位置追加不可由Qi源码命名的eq/not TypedFunction，左右各求值一次且左到右，不开放!、&&、||、隐式转换或DataCore实现；C0八项契约现在确认，但新envelope具体号码及新opcode仍须C1核对登记。GUI和版本策略仅交付可核对的本地方案，不改共享源码、GUI代码、依赖清单、锁文件或根目录exe。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-88AF3AA3D4 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 四项由用户明确选择：C1只形成可审查设计，类型ID/值布局/编码/校验/版本矩阵/资源限制建议均不得当作新实施授权或正式协议登记；指纹脚本只读取实际消费的共享输入并在Qi本地记录，明确不等于源码快照；v10黄金样本是当前生产者的新基线，不伪造旧编译器产物或reader互操作；规则计数采用真实VM预算边界测量并核对返回值，不假设VM已有耗用计数，不宣称穷举所有棋盘或严格墙钟保证。可新增Qi验证脚本、独立harness、样本、结果和文档，保持产品依赖及共享工程不变。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-8F1CDAE9F3 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 补充消除措辞歧义：禁止的是无关的远程写入、仓库推送/发布/发送消息及系统变更；用户第一项已明确授权在其提供的独立Windows验收目标内写入本轮合成fixtures、报告和证据。发现现成可用VM或用户提供目标入口后可在该目标执行已选PT31，不扩到其他机器或系统目录。当前本机发现VirtualBox库存8项均不可访问、无运行来宾，已异步请求现成VM或第二机入口；未收到则保持该项未验，其余本地工作继续。方案上保留LaunchConfig与旧parse_launch API，新命令封装显式选择Artifact，全部原始argv限额先于过滤，禁止静默fallback到嵌入源码；新增本地lyi_build正常path依赖及新模块/测试，有限额度沿用上一轮codec显式实验值，读取程序与业务文件能力分开且生命周期不授予新权限。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-C1DC87D062 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 本轮四项原文全部由用户1.2.3.4明确选择并确认。C1九项推荐升级设计决定，具体envelope11/内部2/opcode52-56及诊断号仍候选待另核对登记，C2/C3不实施。只读预览仅读取F:\qi语言与F:\lianyi编程语言项目边界，秘密整文件不含值/内容hash/blob/patch，只记键名和缺口，不创建snapshot/restore。release允许备份旧根exe后更新五子棋.exe并实际验证，保留旧版可恢复；窗口压力由root实际操作，只对复现确证的问题修复，未复现不能编造根因。共享工程始终只读，原编辑、旧基线和黄金保留。无提交发布云端。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-C271FA6187 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 本轮由用户明确选择的交付只包括四份非游戏规划成果：Qi实际能力与缺口的源码审查；首个实用工具的推荐和待确认需求；批量文本校验工具的输入输出与验收设计；数据结构、文件读写、构建分发的后续优先级。用户已经明确取消继续五子棋工作。项目仍为本地F:\qi语言，Windows本地规划，不新增云端。只允许新增或同步Qi本地审查/方案/验收/路线文档及元数据记录；当前语言正式SPEC与所有产品实现保持，推荐用途细节与接口数字标为候选，需用户确认后才进入SPEC或实现。现有C0/C1架构决定和草稿保留，不把任何待确认候选自动采纳。验收为四项内容完整、关键结论有准确源码引用、现有与未来能力分明、真实软件验收不以游戏或测试数量替代、产品及共享输入与二进制基线保持。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-C5B2B0455E [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 采用项目内V3B_IMPLEMENTATION_REGISTRY所登记的十九源码路径，十三既有和六新增，沿用C0和C1语句match及五操作，结构体字段源码顺序求值，模式只读作用域，有限CLI策略。此前四操作及match表达式候选不采纳。用户全部四项选择和继续已确认此完整实现范围，保护原SPEC和C0及C1原文件，不改清单或锁，不涉及产品业务或List及新codec。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-C960FF17F0 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 用户本次1.2.3.4已明确采纳V2推荐范围并要求冻结后实施 源码仅共享bytecode的model和lib和lowering及新增verifier和preparation测试 VM的vm及新增profile_rejection测试 build的lib及新增schema_rejection测试 共九文件 采用Unit仅返回和严格return及不可达拒绝策略 owned不可变证明 全50指令类型转移 全函数控制流和局部初始化 独立显式准备与降级限额 复用既有错误码不占新协议号 build测试经bytecode重导出同源HIR类型及schema构造器 不改依赖清单锁文件HIR或V1值 先登记接口及英文门禁后实施 保留原语言SPEC和C1计划及黄金基线二进制 无游戏快照恢复提交发布或远程写入
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-D9CD2CD1A8 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 上一轮312已完成并保留记录；本次用户再次明确选择全部四个后续，因此完整codec从保留后续变为当前授权实施，不与旧的阶段范围冲突。独立机项本轮交付可复制的本地验收包和清单，不声称已在第二台机器执行；PT业务矩阵使用实际Qi源码，Rust只作断言。竞态测试允许有限通用test hooks及必要修复；codec新版本支持全部现有标量/Named/List元数据及全部指令、Typed/Application profile，重新验证后方可执行，旧v10编码与原入口保持精确兼容。所有新增消费者/脚本/路径先登记，预算显式，失败和未验如实报告。
- Acceptance: 待补充
- Evidence: `conversation:input`

### REQ-USER-F8AB38E3B0 [confirmed]

- Category: `user`
- Risk: `medium`; confidence: `low`
- Statement: 用户本轮1.2.3.4已确认四项原文范围，不是同意登记稿中的新候选号、资源数字或API精确签名。C1-REG输出可评审稿待确认，不编辑共享层/C2/C3。18缺口审阅只给分类/安全证据/纳入条件，不输出秘密值/原文行/secret hash/OID，不宽泛关闭scanner且原preview保留。监测器持有自有进程Handle和启动身份，退出0不能推断主动关闭，事件匹配只取白名单；不kill/close用户程序、不改后端环境或原exe。真实窗口由root操作现根release，涵盖白胜、竖/两斜向，逐步核验棋格与终局/重开。所有共享和既有产品源码只读，备份/基线/黄金保持，快照恢复仍未授权。
- Acceptance: 待补充
- Evidence: `conversation:input`

## Coverage

- `problem`: **confirmed** (1 条需求中至少 1 条已确认。)
- `user`: **confirmed** (21 条需求中至少 1 条已确认。)
- `success`: **confirmed** (11 条需求中至少 1 条已确认。)
- `scope`: **confirmed** (25 条需求中至少 1 条已确认。)
- `platform`: **confirmed** (7 条需求中至少 1 条已确认。)
- `flow`: **confirmed** (2 条需求中至少 1 条已确认。)
- `roles`: **confirmed** (3 条需求中至少 1 条已确认。)
- `data`: **confirmed** (17 条需求中至少 1 条已确认。)
- `integrations`: **confirmed** (8 条需求中至少 1 条已确认。)
- `operations`: **confirmed** (5 条需求中至少 1 条已确认。)
- `security`: **confirmed** (2 条需求中至少 1 条已确认。)
- `budget_timeline`: **confirmed** (7 条需求中至少 1 条已确认。)
- `recovery`: **confirmed** (16 条需求中至少 1 条已确认。)

## Open Questions

- None

## Open Conflicts

- None
