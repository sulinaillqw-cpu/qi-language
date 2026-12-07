# 候选实用软件：本地批量键值配置检查器

状态：**版本 178 的候选资料；产品用途和业务方案已于 191 由用户采纳，尚未实施或运行。** 当前独立产品规格见 [docs/config-checker/SPEC.md](docs/config-checker/SPEC.md)，现有语言根 SPEC 不变。下文保留原方案与示例出处；具体行业/私有数据不作假设，工程资源数字继续待测，新增语言/系统 API 和实际实施范围见[系统契约草稿](QI_SYSTEM_CONTRACT_DRAFT.md)与[任务计划](docs/config-checker/DELIVERY_PLAN.md)，仍待确认。本文原有“候选/推荐/尚未选择”等措辞保留其 178 时点，不代表需要重新选择产品。

推荐目标是：用户给出自己的规则和一组文件，得到可定位、可机器读取的批次检查报告；修改规则即可复用。价值来自完整读入、业务检查、失败处理、报告保存和独立交付，不以增加演示数量作为完成标准。当前能力与差距见[能力审计](QI_CAPABILITY_AUDIT.md)，推进关系见[实用路线](QI_PRACTICAL_ROADMAP.md)，逐项产品验收见[验收草稿](PRACTICAL_TOOL_ACCEPTANCE.md)。

## 1. 推荐产品边界

首版推荐只检查下文明确的简单 UTF-8 键值格式；**不是 INI、JSON、YAML 或 .env 兼容解析器**。不执行配置、插值环境变量、联网、递归扫描、自动修复或覆盖输入。用户显式列出文件，按给定顺序处理；首版不接收目录、通配符或递归选项。

Qi 负责规则文件解释、配置解析、空白/注释、重复/必需/未知键、类型与范围、定位、诊断顺序、批次状态、汇总和报告格式。Rust 只提供通用运行时能力：参数、可失败的文件读取/UTF-8 解码、执行控制、受限新文件写出和程序结果传递。Rust 不得解析本稿的规则表、判断 retries 范围、去重业务键、计算业务汇总或为 Qi 错误结果兜底。

精确 I/O API、成功/失败结果的数据模型、应用入口和退出状态传递另立通用契约；本文不借产品例子登记新 API 或字节码。实现方案也不得把 app_name、enabled、retries 等业务知识写入 Rust 宿主。

业务还需要管理文件、规则、已见键和诊断集合；当前 Qi 没有通用 List/Map。推荐先按实用路线定义最小通用序列，再由 Qi 实现首版按序查找，Map 是否必要由实际规模测量决定。不推荐把全部记录塞进一个 String 的临时技巧作为最终规模方案，也不能由 Rust HashMap 代做业务去重。未补齐这些能力之前，本稿只能是产品候选。

## 2. 候选文件语法

配置扩展名暂用 .qcfg，仅为本工具的格式标识；其他文件名是否允许可在产品契约确认时决定。推荐规则如下：

| 项目 | 推荐行为 |
| --- | --- |
| 编码/换行 | 严格 UTF-8；允许一个开头 UTF-8 BOM，解析前忽略；接受 LF、CRLF 和末行无换行；裸 CR 报配置语法问题 |
| 空行/注释 | 仅含 ASCII 空格或 Tab 的行为空行；去除行首这些空白后，以 # 开始的是整行注释；行内 # 不是注释 |
| 赋值 | 按第一个 = 分隔；键和值的外围 ASCII 空格/Tab 去除，值内部空白和后续 = 保留 |
| 键 | ASCII 字母或下划线开头，之后可含字母、数字、下划线、点、横线；区分大小写 |
| 值 | 单行原始文字；无引号、反斜线转义、变量替换或多行语义；引号若出现就是值的一部分 |
| String | 原始值，长度按 Unicode scalar 计数；空值是否合法由 String 下限决定 |
| Bool | 只接受小写 true、false，不接受 1/0 或大小写变体 |
| Int | 可选负号后至少一位 ASCII 十进制数字；允许前导零和负零；不接受加号、指数或小数；必须在有符号 64 位范围内，再检查规则上下界 |
| 重复键 | 仅规则已声明的键参与去重和必需键存在性；首次出现建立存在性，后续出现报告重复，不覆盖首次值，也不继续验证该重复值；首次值即使类型错误仍算已出现 |
| 未知/缺失 | 行语法合法后先查规则；未知键每行只报一次 unknown，跳过去重和类型检查，即使重复出现也不另报 duplicate；文件扫描结束后按规则声明顺序报告缺失必需键 |

String 和键比较不隐含 Unicode 规范化或大小写折叠。行、列从 1 开始；列按原始逻辑行的 Unicode scalar 计数，Tab 算一个位置，不按终端显示宽度扩展。忽略的开头 BOM 不占第一行逻辑列。空值可定位到行末后一列；缺失键没有真实 token，line/column 使用 null，不伪造位置。

## 3. 候选规则文件

扩展名暂用 .qrules。推荐前两条非空、非注释的逻辑行依次为固定头部 rules 1 和 unknown error，随后每条规则恰好五列，列间用 | 分隔；允许空行和整行 # 注释，字段外围 ASCII 空白去除。首版不支持字段转义或在字段中放 |。

~~~text
rules 1
unknown error
app_name | String | required | 1 | 40
enabled  | Bool   | required | - | -
retries  | Int    | required | 0 | 10
~~~

五列依次为键、类型、存在性、下界、上界。类型仅 String/Bool/Int；存在性仅 required/optional。String 下/上界是非负 Unicode scalar 数；Int 为含端点的有符号 64 位界限；Bool 两界必须为 -。下界必须不大于上界，规则键不得重复。首版固定 unknown error，不提供忽略未知键开关。

头部版本、字段数、未知类型、非法界限或重复规则键都使规则文件无效。推荐先由 Qi 完整验证规则，再开始任何输入文件检查；规则无效时退出失败、不生成请求的报告。上述规则数字是示例用户数据，不是 Qi 语言的硬编码限制。

## 4. 完整候选输入和期望结果

以下文件都是人工合成示例，不来自用户私有数据。上节规则配合以下三个文件：

good.qcfg：

~~~text
# 本地配置
app_name = 本地工具
enabled = true
retries = 3
~~~

bad-values.qcfg：

~~~text
app_name = 候选
enabled = true
retries = 12
retries = 2
extra = ignored
~~~

missing.qcfg：

~~~text
# 缺必需键
app_name =
retries = 1
~~~

以下是**尚不存在的候选产品命令**，不是当前 qi 的子命令，不可据此声称当前 CLI 已会读文件或保存报告：

~~~text
qi-config-check.exe --rules rules.qrules --report-new validation.jsonl good.qcfg bad-values.qcfg missing.qcfg
~~~

推荐报告为 UTF-8、无 BOM、LF 的 JSON Lines，一行一个 JSON 对象，无额外空白记录，末尾一行换行。路径使用本次输入列表中的显示标识，显式别名/路径身份问题由后续通用参数与 I/O 契约规定；不得为“稳定输出”悄悄改读另一个文件。报告省略配置值和整行原文。下列 KV_* 为草稿产品分类，未正式登记，不复用或冒充 QI/LYI 运行错误：

~~~json
{"record":"header","schema":"qi-config-check-report-candidate-1"}
{"record":"file_result","file":"good.qcfg","status":"passed","diagnostics":0}
{"record":"diagnostic","file":"bad-values.qcfg","line":3,"column":11,"key":"retries","code":"KV_INT_RANGE","message":"整数超出规则范围"}
{"record":"diagnostic","file":"bad-values.qcfg","line":4,"column":1,"key":"retries","code":"KV_DUPLICATE_KEY","related_line":3,"related_column":1,"message":"键重复出现"}
{"record":"diagnostic","file":"bad-values.qcfg","line":5,"column":1,"key":"extra","code":"KV_UNKNOWN_KEY","message":"规则未声明此键"}
{"record":"file_result","file":"bad-values.qcfg","status":"failed","diagnostics":3}
{"record":"diagnostic","file":"missing.qcfg","line":2,"column":11,"key":"app_name","code":"KV_STRING_LENGTH","message":"字符串长度不符合规则"}
{"record":"diagnostic","file":"missing.qcfg","line":null,"column":null,"key":"enabled","code":"KV_MISSING_KEY","message":"缺少必需键"}
{"record":"file_result","file":"missing.qcfg","status":"failed","diagnostics":2}
{"record":"summary","status":"failed","complete":true,"files_requested":3,"files_processed":3,"files_passed":1,"files_failed":2,"files_unreadable":0,"files_not_checked":0,"diagnostics":5}
~~~

推荐诊断顺序为：输入文件顺序、扫描发现顺序，随后追加该文件的缺失键；每文件结果置于它的诊断之后，汇总最后。样例中业务检查完整结束但有五项问题，候选退出码为 1；终端简要显示批次失败和报告位置，不把配置值打印出来。

## 5. 失败与报告发布

推荐候选退出码：0=完整检查且全部合格；1=完整检查但有业务问题；2=规则、I/O、运行或输出失败。它们不是当前 Qi 程序可直接返回的已实现契约。Qi 决定业务结果；运行器只处理通用运行/I/O 失败及结果传递。

单文件不存在、无权读取或坏 UTF-8 可作为该文件读取失败，Qi 明确选择继续检查其余文件。最后只能发布 status=partial、complete=false 的报告并退出 2；files_processed 只计完整解码并检查的文件，unreadable 与 not_checked 分开，不能将未读文件算合格。每份输入都尝试后仍可能 partial；“遍历完路径”不等于“校验完整”。

规则无效、通用运行失败、取消或 VM 指令/期限超限时，不发布请求的新报告；stderr 保留实际失败类别及可信位置，不伪造业务成功。达到应用层诊断数/规模上限时若 Qi 已形成有效部分报告，必须标 partial、列出未完成数量并退出 2；不能截断后使用 complete=true。

候选写出能力只能创建新文件。目标已存在、与任何输入/规则身份冲突、父路径含不允许的链接或写出失败均拒绝，不覆盖、不改输入。推荐先写同目录新临时文件，完整写入并关闭后以无覆盖方式发布；发布失败不得声称报告已保存。通用宿主可执行路径/权限/原子性控制，但不得在写出失败后自行生成一份 Rust 业务报告。精确路径身份、持久化和原子性保证需独立契约，不能只凭 rename 名称宣称绝对保证。

## 6. 候选规模与资源目标

建议先以以下数字作为**待测、待确认**的产品上限候选：64 个输入、单文件 64 KiB、输入总量 1 MiB、128 条规则、单行 4,096 Unicode scalar、最多 1,000 条诊断、报告最多 1 MiB。检测上限应发生在无限分配或无限输出之前；业务是否完整必须由 Qi 明确呈现。

这些数字不是已有 CLI bounded profile 的变更，也不代表现有字符串/输出 65,536 字节、100,000 指令和 1,000 ms 足以完成。通用读入、VM、报告缓冲和写出各自的限制应在独立契约中对齐。推荐先用 32 文件、总量 256 KiB 的合成代表批次测量，候选目标为 release 全流程 5 秒内；未测前不承诺达标，失败应暴露瓶颈，不能转移业务到 Rust。峰值内存、耗时、数据规模和配置限额均须记录；当前没有可直接报告的实际指令耗用计数时不得编造。

## 7. 能力探针、产品和独立交付

当前 stdin/out 只能支持能力验证。普通 read_line 将空行、EOF 和读取失败都表现为空串；按空串结束会丢数据。显式受限 run 会在读取前拒绝 stdin。当前 CLI 也没有本稿候选参数、文件 I/O、报告保存或独立产物运行入口，且成功 stdout 有额外末尾换行。本轮不设计或实现新探针，不把 Shell 重定向叫作安全报告写出。

真正产品必须直接读外部文件、让 Qi 应用自己解释规则、保存新报告、传递失败状态；业务规则不能藏在外部 Rust/PowerShell 包装中。独立交付推荐先评估通用运行器携带 Qi 源码、在启动时编译的方式，不以尚不存在的 artifact reader 为既有能力；精确交付方案仍待确认。

发布验收必须在另一台独立 Windows 机器或独立干净虚拟机完成，只携带候选交付物、规则与输入。不得依赖开发 target、相邻共享源码、Cargo、Git 或本机缓存。同机新建空目录只能作搬移测试，不能标为独立机器通过；也不从 Windows 结果推断其他平台。

## 8. 实施前需确认的最小决定

推荐确认顺序是：先确认“配置检查”是否为用户想要的首个场景，再确认本文小语法/规则/报告/失败行为；随后单立最小通用 I/O 与程序结果契约，采用测量后的规模及交付方式，最后才进入实施。建议保留上述推荐默认，不在首版引入递归、自动修复、多个配置格式或业务 Rust 后门。确认前本文及所有样例仍是候选，未产生新程序或验收结果。
