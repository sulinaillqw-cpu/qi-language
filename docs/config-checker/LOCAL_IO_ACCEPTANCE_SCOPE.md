# 本地文件接口与配置检查器验收范围

2026-11-13，需求 **301 ready**：List V1及报告预检B已采纳设计；[精确授权/argv与预检细则](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)已形成，新增API/选项/回执为本轮具体设计建议。**系统接口未实现，下表34项验收全部未执行**。产品用途和业务0/1/2已采纳。[系统契约草稿](../../QI_SYSTEM_CONTRACT_DRAFT.md)仍是唯一接口契约来源。

## 1. 已有能力与待建边界

V3b已让Qi表达非递归Named和match，但没有List、系统prelude、Qi调用宿主文件服务、application profile或通用runner。现有ResultInt仅固定整数容器；候选ReadText不是它，也不要求通用Result。checked路径InputLine仍在接触stdin前拒绝，不能据此宣称已有文件读能力。

推荐依赖[List设计](LIST_V1_DESIGN.md)后，在同一已验证schema预导入并保留ReadText、IoError、OutputPlan、AppResult等名称；同形用户类型和外来schema不能伪造。原main()Unit和标量CLI语义保持，新增application分析/执行入口必须显式选择。

| 既有草稿的候选表面 | 应保持的含义与验证 |
| --- | --- |
| app_main(args:List<String>)→AppResult | argv不含程序名，保持OS已拆分的顺序/重复/参数边界；非Unicode参数在调用前明确失败。Qi解释业务选项，宿主不识别--rules等业务语义 |
| sys_read_utf8(path:String)→ReadText | 一次只读普通文件，有限分块、严格UTF-8；空文件为Ok("")，不得以空串代替错误 |
| ReadText=Ok(String)/Err(IoError) | 固定专用名义结果；NotFound/Denied/InvalidPath/UnsupportedPath/NotRegularFile/Changed/InvalidUtf8/TooLarge/IoFailure仍是候选分类，无新诊断号 |
| string_split(text,separator)→List<String> | 仅通用精确分隔，拒绝空separator，保留中间/末尾空段，不归一化换行；有限扫描、计数、批预检和构造，不反复append |
| AppResult与OutputPlan | Qi返回exit_code/stdout/stderr和None或NewUtf8计划。系统执行器验证类型/预算，runner执行OS发布；无即时sys_write、宿主JSONL/规则/诊断/汇总专用函数 |
| sys_preflight_new_utf8(path,protected_paths)→OutputPreflight | B已采纳；固定Clear/Err(OutputError)，真后端成功才登记私有回执，不预留路径，首次读前门禁与发布前重查 |
| AppServices/read_utf8/preflight_new_utf8、run_application | 都尚未实现；现有Rust调用Qi函数的入口不是Qi调用宿主服务证明，不可直接套用旧VM |

application候选只通过AppResult输出，Print/Println/read_line明确拒绝；stdout/stderr原样输出、不trim或额外补换行。这与现CLI输出5后有额外空行是两个独立profile的拟定规则，不能改旧CLI迁就新应用。

## 2. 具体路径能力：建议与待采纳选择

显式argv不等于权限沙箱，允许根目录也不等于仅授权输入文件。建议在新的应用运行选项中显式传入能力配置，不能让业务参数、环境变量或项目.cwd自动获得不受限文件访问。

推荐最小首版的**待采纳**策略：

1. 启动时固定一个绝对工作基准；相对路径只相对此基准，运行中不跟随进程cwd变化。
2. 读权限采用宿主显式提供的精确位置集合，输出只授权一个明确新文件目标及其专用临时操作，不授予整个父目录写权限。Rust不能通过识别--rules决定业务角色；Qi仍负责argv解释。
3. 初版建议只支持经过平台验收的本地磁盘普通文件，拒绝UNC、设备/特殊路径、ADS、通配展开和未获准的链接/reparse路径；确切合法路径语法、文件系统和大小写/Unicode身份政策在实现前冻结。
4. 不创建用户输出父目录，不递归遍历，不执行配置，不插值环境变量，不联网或申请管理员权限。已有文件用实际打开句柄身份验证，不能只依赖字符串大小写或路径前缀。

具体方案已登记为[启动细则](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)：--app-base、重复--allow-read-file、可选单个--allow-new-utf8；首个独立--分隔原样业务argv。授权缺失location先匹配再读，保持PT-16的NotFound；未授权先Denied，不探测存在性。新草稿AppRunOptions显式引用AppCapabilities，旧ExecutionLimits等现有API不加必填字段；这些新类型尚未实现。

## 3. 读取、错误及资源生命周期

路径解析/授权/类型和额度检查后，取得只读句柄并有界读取；增长中的文件也不能越过单文件及累计字节限制。宿主保留BOM、CR/LF、空内容和文本原样，仅严格解码；Qi处理开头一个BOM、行语法、裸CR、注释及Unicode scalar列位置。

普通文件错误可以ReadText.Err返回并由Qi继续其他输入；取消、deadline、执行/内部工作或能力生命周期失败是不可吞掉的终止AppFailure，不伪装空文件，不重置token/预算。InvalidUtf8偏移按字节，IoFailure只给可记录错误码；不附原始配置值、整行或任意OS消息。路径作为请求显示标识，不能靠显示文本替代身份验证。

同一批次只建立一个token和绝对deadline，覆盖有限编译、准备、执行、读取和发布授权；一次app_main处理全部请求，不每文件重置。编译/准备计数与执行计数可独立，但共用控制生命周期。句柄读前/后变化检测、共享模式和Changed分类必须真实验证；未验证前不承诺任意并发修改下的一致快照。

| 资源维度 | 实施前必须明确的单位/预检点 |
| --- | --- |
| argv/请求 | 参数数、每项UTF-8字节、总字节；非Unicode的拒绝点 |
| 文件 | 请求数、读尝试数、单文件/累计字节、同时打开句柄；读取/追加缓存前检查 |
| 文本/集合 | 单String、split段数、逻辑nodes/slots/bytes/depth、累计存储/引用/work；按字节收费，有限批次checkpoint |
| 编译/执行 | 源字节/类型图/准备状态与工作；指令、调用、operand/frame及workspace；不能只用wall time代替内部费用 |
| 结果/发布 | stdout/stderr分别限额，report总UTF-8字节、chunks数、保护路径数与字节、临时容量和发布调用次数 |

旧产品数字64文件、64KiB/文件、1MiB总输入、128规则、4096 scalar/行、1000诊断、1MiB报告及5秒release目标仍为待测候选，不因本轮设计成为正式AppLimits。OS阻塞读写/调度不保证被合作token硬抢占；allocator额外内存、析构及平台操作的边界必须如实登记。

## 4. 报告预检B已采纳

[产品SPEC](SPEC.md)流程先“检查报告路径”；需求301已采用B保持该顺序，原产品SPEC保持。新增固定API与回执详见[预检设计](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)。

| 待选方式 | 行为与影响 |
| --- | --- |
| A：早期仅参数/词法检查 | 286历史备选，本次未采用 |
| B：新增通用输出预检能力（已采用） | sys_preflight_new_utf8在读规则前检查显式目标与完整授权保护集合；Clear/Err(OutputError)固定结果，宿主私有回执约束首次读取；不创建目标或临时文件，不保证最终写入 |

B最终仍重新进行无覆盖发布和身份核验；早期检查不能消除目标抢先创建/父目录替换的竞争。B是已采纳设计，具体API实现及平台保证均待验证。

## 5. 延迟单文件发布契约

Qi返回原样UTF-8 chunks和完整protected_paths，包括规则及所有请求输入：缺失、未读、not_checked也不能漏。宿主保护基线还无条件包含完整不可变读授权集合，并合并预检保护路径、计划保护路径、全部读尝试/read-set；不能只保护“成功读取”的文件。未授权的额外保护路径只能增加保护，不授予读取或任意外部stat能力。

计划校验/授权/父目录身份绑定后，用同目录本次独有的create-new临时文件写出；不补BOM、分隔符、换行或JSONL记录。关闭/必要检查后请求一次无覆盖发布。竞争者抢先创建目标时必须失败并保持已有字节。失败清理仅限本次已知临时身份，清理失败记录残留；不删除输入/既有报告或递归删除目录。

状态机沿用系统草稿的候选：

~~~text
Pending: 验证结果/能力/预算，临时写入，控制检查
    --同一个control gate最终检查并授权一次发布--> Publishing
Publishing --实际平台结果--> Published / Failed / PublicationUnknown
~~~

授权门限前取消/超限→NotPublished；授权后晚到取消不能把已发布文件改报为“取消且无文件”。授权决定点与文件可见提交点是两个阶段，不能重复作互相矛盾的决策。平台无法判断最终状态时记录PublicationUnknown，该项不得记通过。成功发布后终端写失败也保留Published事实。

允许父目录检查、拒绝链接/reparse、句柄身份、目录替换竞争、无覆盖发布以及支持文件系统的具体OS操作均须实现时验证。本页不承诺跨所有文件系统的原子性、掉电持久性或硬超时；只做Test-Path后rename不能作为这些保证的证据。

## 6. PT-01–34依赖和证据

沿用既有编号与业务预期，**本表34项均未执行**。S1为基础资源/类型执行、S2源码/系统接线、S3通用runner、S4全Qi业务、S5验收、S6分发、S7独立机，SC另保留完整codec/reader。

| 编号 | 主要依赖 | 未来必须保存的证据 | 状态 |
| --- | --- | --- | --- |
| PT-01 | S4/S5 | 原三文件与规则→1通过2失败5诊断、顺序/汇总/退出1 | 未执行 |
| PT-02 | S4/S5 | 全合法→complete、零诊断、退出0 | 未执行 |
| PT-03 | S4/S5 | 仅规则上界10→12后诊断5→4，Rust不改 | 未执行 |
| PT-04 | S4 | 首值错误+重复合法：首次问题/重复均保留 | 未执行 |
| PT-05 | S4 | required/optional/unknown优先级与去重、missing位置 | 未执行 |
| PT-06 | S4 | 坏行继续，后续等号/井号作为值内容 | 未执行 |
| PT-07 | S3/S4 | 空文件/空行/注释区别EOF，中间空行后仍处理 | 未执行 |
| PT-08 | S3/S4 | LF/CRLF/无末换行的逻辑结果一致 | 未执行 |
| PT-09 | S3/S4 | 开头与中间BOM、裸CR及位置 | 未执行 |
| PT-10 | S3/S4/S5 | 坏UTF-8可区分空文件、继续其他、partial/退出2 | 未执行 |
| PT-11 | S4 | 中文/补充字符/组合/Tab的scalar列手工标定 | 未执行 |
| PT-12 | S4 | String上下界/空值和报告无值泄露 | 未执行 |
| PT-13 | S4 | Bool与Int的指定文法，无隐式转换 | 未执行 |
| PT-14 | S1/S4 | i64极值、表示溢出与业务范围分类 | 未执行 |
| PT-15 | S3/S4 | 无效规则先拒绝、不处理业务输入、不发布 | 未执行 |
| PT-16 | S3/S4 | 缺失/不可读夹在合法输入间，继续并partial | 未执行 |
| PT-17 | S4 | 请求顺序、扫描问题→missing规则顺序→summary | 未执行 |
| PT-18 | S3/S4 | 参数边界、显示路径与实际打开身份、无命令执行 | 未执行 |
| PT-19 | S3/S4 | 原始UTF-8无BOM/LF/逐行JSONL字节与发布状态 | 未执行 |
| PT-20 | S3 | 已存报告或规则/输入同身份→拒绝、原字节保持 | 未执行 |
| PT-21 | S3/S5 | 权限/链接/父目录/写故障、目标和stderr真实状态 | 未执行 |
| PT-22 | S3/S5 | 临时写完后发布失败、既有目标及残留身份 | 未执行 |
| PT-23 | S1/S3/S5 | 授权门限两侧控制故障及Published/Failed/Unknown事实 | 未执行 |
| PT-24 | S4/S5 | 合成敏感值仅记录泄露检测结果，不保存命中值 | 未执行 |
| PT-25 | S4/S5 | requested/processed/passed/failed/unreadable/not_checked恒等式 | 未执行 |
| PT-26 | S1/S3/S4/S5 | 确认后的文件/字节/规则数量上限±1、失败无静默略过 | 未执行 |
| PT-27 | S1/S3/S4/S5 | scalar行长/诊断/报告字节上限±1，截断不算complete | 未执行 |
| PT-28 | S5 | 确认profile后的release平台、重复耗时、峰值内存 | 未执行 |
| PT-29 | S1/S2/S3/S4 | Qi/Rust所有权和实际边界调用独立审阅 | 未执行 |
| PT-30 | S4/S5 | Qi业务故障真实暴露，Rust没有兜底替算 | 未执行 |
| PT-31 | S6/S7 | 第二台Windows/独立干净VM实际重做01/02/10/20 | 未执行 |
| PT-32 | S6/S7 | 缺依赖/不支持平台明确失败，无开发回读或自动下载 | 未执行 |
| PT-33 | S6 | 同机空目录搬移身份，只作补充、不替代PT-31 | 未执行 |
| PT-34 | S6/S7 | 分发文件、Qi源/runner/运行身份一致且无私有资料 | 未执行 |

既有完整业务预期仍以[产品规格](SPEC.md)和[原验收表](../../PRACTICAL_TOOL_ACCEPTANCE.md)为准，不因本表缩写而减少。实际每项记录fixture标识、命令、退出码、stdout/stderr、报告字节、身份和平台；失败/跳过/环境不足保留。当前没有业务程序/平台竞态或独立机结果，不能把本轮示例或历史418项测试计入PT通过。

## 7. 实施前必须采纳的出口

List成员与V1成本、预检B已采纳设计；[List实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)已完成准确路径。启动/固定系统API已形成具体建议；平台/文件系统、完整AppLimits与真实算法计数、C1提前消费范围仍需落实。系统服务和runner源码另登记，本轮不创建工程。预算见[测算表](LIST_V1_RESOURCE_BUDGET.md)，下一片见[交付顺序](POST_V3B_DELIVERY_ORDER.md)。
