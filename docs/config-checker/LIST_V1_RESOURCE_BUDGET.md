# ListV1 产品规模与资源测算

2026-11-13，需求301授权本轮文档登记与测算。本页没有运行 Cargo、Rust 探针或产品 benchmark；算术校验不等于 List 实现、资源验收或性能通过。ListV1 的采纳与实施范围见[系统契约唯一入口](../../QI_SYSTEM_CONTRACT_DRAFT.md)、[设计](LIST_V1_DESIGN.md)和[精确实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)；启动授权与输出预检见[本地 I/O 启动及预检](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)。本页不新增另一套同名 API。

[算术证据](../../target/verification/list-v1-registry-budget-arithmetic.json)用于重算本页数字；其中没有测得的 CPU 时间、峰值内存、实际 ABI 大小或产品验收结果。最终 AppLimits 仍须依据实际算法、独立计数与 benchmark 冻结。

## 1. 三种结论与测算输入

本页将结论分为：

1. **可证成本或必要下界**：给定某个操作/构造确实发生，直接按语义计算，不从旧测试数推断。
2. **条件算法上界**：只有明确写出的构造、扫描、记录数和 chunk 填充条件成立才有效。各分项极值之和可作保守包络，不声称同一次业务执行同时精确达到每个极值。
3. **开发 benchmark 候选**：用于今后实验和选择余量，未测、未冻结，不是已确认生产额度。

| 符号 | 测算值或范围 | 来源与状态 |
| --- | --- | --- |
| F | 配置输入数不超过64 | 产品 SPEC 的待测工程候选 |
| C | 每个配置文件不超过65,536B | 同上；64KiB按65,536B计算 |
| B | 全部配置输入累计不超过1,048,576B | 同上；与F和C同时约束，不独立相乘 |
| Br | 规则文件不超过65,536B | **本页另列的测算假设**；规则是否计入B、规则文件字节上限均未由产品候选文字解决 |
| r | 规则不超过128条 | 产品待测工程候选，不限制空白/注释行数 |
| Ls | 单逻辑行不超过4,096 Unicode scalar | 产品待测工程候选，不是文件行数、split段数、路径长度或argv上限 |
| D | 全批诊断不超过1,000条 | 产品待测工程候选；报告行数推导要求所有诊断行均计入D，包括可能的截断说明 |
| M | 报告所有chunk累计不超过1,048,576B | 产品待测工程候选，包含JSONL的LF；不是单String上限或stdout额度 |
| Cs | 单String候选65,536B | 系统契约草稿的参考候选，未证明可容纳任意完整JSON转义记录 |
| P | 产品有效调用的规则及全部输入路径项不超过F+1=65 | 包含尚未读取、缺失及not_checked；按请求项保留时计算，不假定去重退款 |
| A | 示例业务有效调用的argv项数不超过F+4=68 | 两个选项及其值共4项、再加F个输入；不能当成任意raw argv上界 |
| H | size_of::<CheckedValue>()，单位B/句柄 | 目标构建的ABI量，当前没有运行探针，不臆定为8B |

来源：[产品 SPEC §7](SPEC.md#L99)、[系统契约 §5](../../QI_SYSTEM_CONTRACT_DRAFT.md#L105)。若Br另计，读取字节包络是B+Br=1,114,112B；若以后确认规则共享B，必须重算，不能在同一表里暗换定义。读尝试次数、宿主缓冲、规则/配置分别超额时的业务策略仍须登记。

4,096 scalar最多对应16,384个UTF-8内容字节，但LF、CRLF及文件总字节仍另计。此事实不限制一个文件有多少个短行或空行。

## 2. 计量边界：不互相替代，也不退款

当前共享值层区分单值的logical_nodes、logical_slots、logical_string_bytes、depth、largest_string_bytes，以及单调累计的stored_nodes、stored_slots、stored_string_bytes、reference_copies、work。VM还有独立instructions、work、workspace_bytes、峰值operand/frame槽；它们不与累计List数组槽合并。

对一个含n个子值的List，子值缓存指标记为nodes_i、slots_i、bytes_i、depth_i：

~~~text
logical_nodes = 1 + sum(nodes_i)
logical_slots = n + sum(slots_i)
logical_string_bytes = sum(bytes_i)
depth = n == 0 ? 1 : 1 + max(depth_i)
largest_string_bytes = max(0, every child largest_string_bytes)
~~~

重复共享按每次出现计逻辑规模。append旧长n、新长m=n+1，新增一个List节点，stored_slots和reference_copies各加m；已有子String不因句柄复制重复增加stored_string_bytes。get增加一次子句柄引用复制。覆盖local、旧List离开作用域或释放别名均不退还累计计数。

数组请求容量单列：设每次请求CheckedValue容量q_j，则

~~~text
array_requested_bytes = H * sum(q_j)
~~~

只有实现每次明确请求恰好需要的元素数、没有其他数组/临时请求时，才能把这个式子写成H乘本页相应槽数。若reserve/growth请求更多容量或存在私有未提交候选，必须计实际请求。先checked乘加、usize/i64转换和isize限制，再申请容量。该量不覆盖String缓冲、Arc节点、allocator额外空间、schema既有内存、宿主读写缓冲或总进程内存；stored_nodes也不能替代这些字节。

普通宿主Clone、元数据Arc副本及最终Arc析构目前在既有值计量边界外。List内部有限批次checkpoint不等于清理已经可抢占，也不构成总堆沙箱保证。参考共享文件：`crates/lyi_vm/src/checked_value.rs`的ValueMetrics、ValueLimits、ValueUsage及候选预检；`checked_control.rs`的CheckedExecutionUsage。

## 3. LF split：总字节与每文件上限必须联立

令配置文件i有b_i字节、k_i个单字节LF，保留空段及末尾空段的split产生n_i=k_i+1项：

~~~text
0 <= b_i <= C
sum(b_i) <= B
n_i <= b_i + 1 <= 65,537
sum(n_i) <= B + F = 1,048,640
~~~

1,048,640段可由16个满额纯LF文件、48个空文件达到；空文件仍产生一段。64×65,537会同时要求约4MiB配置输入，违反B=1MiB，不能用作本产品组合极值。4096 scalar行长候选也不能把split元素数压成4096。

**批构造算法条件**：先受控扫描/计数并计算每段字节、总长度、逻辑指标、累计节点/槽/引用/work与请求容量；整批预检成功后一次构造List数组。每段在同一context创建一次String，每文件创建一次List。扫描、创建与复制都按有限批次观察同一个token和绝对deadline，不把一次builtin当无界工作。后续API/费用须在实施登记冻结。

在上述“每段各创建一个String、没有空串interning、批工厂将每个元素受检复制一次入数组”的具体算法下：

| 配置输入批次的分项 | 公式 | 纯LF极值 |
| --- | --- | ---: |
| split数组槽及元素引用复制 | sum(n_i) | 1,048,640 |
| split新节点，含段String及List根 | sum(n_i)+F | 1,048,704 |
| 再含原文件String节点 | sum(n_i)+2F | 1,048,768 |
| 单个最大split List逻辑节点 | 1+65,537 | 65,538 |
| 单个最大split List逻辑槽 | 65,537 | 65,537 |

因此，若承诺支持该场景，max_list_elements至少需65,537、对应逻辑节点限制至少65,538。若实现共享空串，物理节点和受检复制费用要重算，不能改掉逻辑occurrence或借普通Clone绕过引用计费。

逐段append则有T(n)=n(n+1)/2：

~~~text
T(65,537) = 2,147,581,953
16*T(65,537) + 48*T(1) = 34,361,311,296 槽/引用
~~~

这解释了为何split必须批构造。若把另计64KiB规则文件也取粗段数上界，追加T(65,537)后为36,508,893,249；但纯LF规则无效，会提前退出，不能声称这个规则极值与随后完整业务同时发生。

规则LF split另有n_rules<=Br+1=65,537的保守分项包络。128条规则并不排除规则文件包含大量合法空白/注释行。对已通过规则格式验证的128条声明，每条五列批split另有128×5=640数组槽；必须先检查行长/列数或计数再构造，不能把恶意超多分隔符当成已验证五列输入。

String文本与节点极值不能随意拼成同一实例：对于单字节LF，原文件及split段合计存储UTF-8字节为2*sum(b_i)-sum(k_i)，全LF时为B，无LF时可到2B但段数少。规则另计时相应粗式为2*(B+Br)-LF_count。还未计trim、列分割、转义、拼接和其他临时String。

按当前ValueContext.string成功费用5+字节数，仅原文件及各段String的工作为：

~~~text
5F + B + 5*(Klf+F) + (B-Klf) = 10F + 2B + 4Klf
Klf=B时 = 10*64 + 6*1,048,576 = 6,292,096
~~~

它不包含扫描、批List工厂、VM指令/移动、IO、内部checkpoint或销毁。string_split工厂的新work公式尚未冻结，不能直接宣称成功费用就是旧聚合的7+3n。

## 4. 诊断List与追加费用

从空表逐项append n项，在该算法实际发生时：

~~~text
new_list_nodes = n+1
array_slots = element_reference_copies = T(n)
candidate_value_work = 7 + sum(m=1..n, 10+3m)
                     = 7 + 10n + 3T(n)
~~~

| 表 | n | List节点 | 数组槽/元素引用 | List层候选work |
| --- | ---: | ---: | ---: | ---: |
| 诊断 | 1,000 | 1,001 | 500,500 | 1,511,507 |
| 保护路径 | 65 | 66 | 2,145 | 7,092 |
| 文件中间表，若选择此算法 | 64 | 65 | 2,080 | 6,887 |
| 规则表，若选择此算法 | 128 | 129 | 8,256 | 26,055 |

这组work来自ListV1设计的新费用候选，不改变现有标量/Named费用。上表不含Diagnostic/Rule/FileResult的Named成员数组、标量/String/位置载荷节点、循环变量、get、field及local读取。诊断可以在全空配置上由缺失必需项产生，因此“LF多”不等于“诊断必为零”；但本页仍不假定所有分项最大值精确共同达到。

诊断List的单值逻辑指标须按每个Diagnostic缓存求和：nodes=1+sum(nodes_diag)，slots=D+sum(slots_diag)，bytes=sum(bytes_diag)，depth=1+max(depth_diag)。共享输入显示路径会在每条诊断里重复计逻辑字节；不能用报告1MiB或单个文件64KiB替代这些限制。

## 5. 报告chunk算法及三个不同上界

M限制最终UTF-8字节，Cs限制每个String，两者不限制碎片数。仅禁止空chunk仍允许一个ASCII字符一个chunk：

~~~text
K = 1,048,576
T(K) = 549,756,338,176 槽/引用
~~~

因此业务不得把每个字符append到最终chunks List。还要限制转义/record-fragment中间表，不能只是把这个平方行为挪进另一张表。

### 5.1 推荐实验算法：跨记录greedy pack

先生成完整可信的JSONL记录内容，再按原顺序装入有界chunks；这里“完整”指内容与顺序完整，**不要求先生成一个可能超Cs的String**。Cout=65,536B，按完整UTF-8 scalar边界填充，非末chunk不能因为字段或记录结束就提前flush。无空chunk，每个非末chunk至少Cout-3=65,533B。

对非空最终报告，(K-1)*(Cout-3)+1<=M，因此：

~~~text
K <= 1 + floor((M-1)/(Cout-3))
  <= 1 + floor(1,048,575/65,533) = 17
T(17) = 153
List节点 = 18
List层候选work = 7 + 10*17 + 3*153 = 636
~~~

其中3字节空余来自下一个UTF-8 scalar最多占4字节。此证明依赖实际min-fill不变量；只有“每chunk最大64KiB”不能推出17。

### 5.2 允许记录结束就flush的替代算法

若每条记录末尾可另flush、记录内部仍按上述min-fill切块，令非空记录数R。每条记录最后至少留1字节，其余chunk至少Cout-3字节，所以：

~~~text
M >= (K-R)*(Cout-3) + R
K <= R + floor((M-R)/(Cout-3))
~~~

产品报告若恰含header、最多D条诊断、F条file_result、summary，且所有额外诊断/截断行也计入D，则R<=D+F+2=1,066：

~~~text
K <= 1,066 + floor((1,048,576-1,066)/65,533) = 1,081
T(1,081) = 584,821
List节点 = 1,082
List层候选work = 7 + 10*1,081 + 3*584,821 = 1,765,280
~~~

若以后增加不计入D的记录类别，必须重算R；不能把1066当通用runner或任意Qi程序的保证。

### 5.3 超长记录与文本构造仍缺实现约束

JSON转义后的单条记录可能超过Cs。当前尚无字段长度证明可排除此情况，故不得通过“先拼成完整String”实现所有记录，也不能暗加更小的业务记录上限、截断或额外插入LF。

需登记有界record fragments构造及顺序packing算法：片段均为合法UTF-8、原字节顺序不变、保持同一个JSONL对象，最终chunks可跨记录合并。片段表应有min-fill/字段数量等可证明界限，所有中间List/字符串与工作计量纳入预算。一次字符一个String再逐字符不可变拼接会复制大量前缀；K<=17只证明最终chunk表小，不能证明文本work、stored_string_bytes或临时容量小。实现前必须给出escaping与拼接的实际算法/操作次数，而不是沿用最终报告字节数收费。

## 6. 已知List分项包络，不是完整应用额度

下表选择：配置/规则LF split批构造；1000诊断append；65项保护路径append；可选64项文件表、128项规则表append；有效业务argv68项批构造；有效128条规则各五列批split。它不把无效规则纯LF极值与完整业务假装成同一次精确最大值，只将分项上界相加形成可审计包络。

| 分项 | 跨记录packing，K<=17 | 逐记录flush，K<=1081 |
| --- | ---: | ---: |
| 配置LF split | 1,048,640 | 1,048,640 |
| 规则LF split，Br测算假设 | 65,537 | 65,537 |
| 诊断append | 500,500 | 500,500 |
| 报告chunks append | 153 | 584,821 |
| protected paths append | 2,145 | 2,145 |
| 可选文件中间表append | 2,080 | 2,080 |
| 可选规则表append | 8,256 | 8,256 |
| 有效业务argv批构造 | 68 | 68 |
| 有效规则五列批split | 640 | 640 |
| **已知累计数组槽分项包络S_known** | **1,628,019** | **2,212,687** |

完整累计槽为S_known+S_other。S_other至少要逐项登记：所有Named直接成员数组、系统ReadText/错误及AppResult/OutputPlan成员、规则/诊断/文件结构、record fragments和其他已经提交的业务中间表。失败/取消前已经提交的构造不退款；私有未提交候选的实际临时容量/已付work另外保留，不混同为已提交stored_slots。不能把可选表算法的分项当成业务必须采用的表示。

上表的批构造项采用每元素受检复制一次入数组的算法，因此元素数组复制产生S_known个引用；完整reference_copies还需Q_dynamic等项，不能直接设成同一个数字。若未来批工厂采用所有权移动入数组，数组槽仍相同，但引用复制须按实际copy重算，不把move虚报为clone：

~~~text
references = S_known + S_other
           + LoadLocal动态次数 + LoadParam动态次数
           + list_get/field/payload子句柄复制次数
           + host根实参受检复制 + 其他受检CheckedValue copy
~~~

现有checked VM的LoadLocal/LoadParam各调用ValueContext.copy，一次引用、值work4；get/field/payload另有各自操作费用。内部Call将operand中的实参移入frame，本身不是再复制整张List或每个参数一次；其求值时发生的Load已独立计费。当前host启动会复制每个根参数：app_main的args是一张List根，根复制与构造argv数组的A次元素复制不同。新application接入仍须在同一context把这些步骤登记，不能在DTO转换或进入函数时清零。

参考共享`checked_vm.rs`：host参数整批预检在191行附近、Call实参移动在415行附近、LoadParam在1071行附近、LoadLocal在1100行附近；`checked_value.rs`的copy成功费用4。每个循环迭代的索引、length返回Int、条件值等也会创建节点；百万空行的累计节点/引用/work不能从最终List节点表省略。

## 7. 最终AppResult逻辑规模与路径/argv

按系统契约草稿的四字段AppResult和三载荷NewUtf8形状，K个String chunks、P个String保护路径，叶子exit_code/stdout/stderr/path均为标量String/Int：

~~~text
OutputPlan.NewUtf8.logical_nodes = 4 + K + P
OutputPlan.NewUtf8.logical_slots = 3 + K + P
AppResult.logical_nodes = 8 + K + P
AppResult.logical_slots = 7 + K + P
AppResult.depth = (K > 0 or P > 0) ? 4 : 3
AppResult.logical_string_bytes = sum(chunk_bytes)
    + report_path_bytes + sum(protected_path_bytes)
    + stdout_bytes + stderr_bytes
    <= M + report_path_bytes + sum(protected_path_bytes)
         + stdout_bytes + stderr_bytes
~~~

K=17、P=65时节点90、槽89；K=1081时节点1154、槽1153。这不是整个程序的最大单值证明，Diagnostic/其他Named列表可能更大、更深。返回None分支需按实际载荷另算。所有字符串都还要逐一满足单串限制。

若仅为launch实验提案设置路径UTF-8显示上限P_bytes=4096B，则该形状的逻辑文本包络为M+66*P_bytes+stdout_bytes+stderr_bytes，即1,318,912B再加终端文本。此算式重复计规则/输入显示路径，正确反映逻辑occurrence；路径4096B不是产品已确认阈值，也不来自行长scalar或Windows MAX_PATH。

Qi必须提供规则与全部请求输入的保护路径，包括missing/unreadable/not_checked；宿主加入read attempts/read-set并做规范化/身份核对。原样argv、读取授权和保护集合是不同对象：路径出现在argv中不自动授予读取权限，未被读取也不解除保护。规范化路径副本、身份表、预检B的临时数据/句柄/work须在各自owner计量，不能假装由VM的stored_string_bytes全部覆盖。

有效业务示例是68项。按本轮通用启动旗标`--app-base`、65次`--allow-read-file`、`--allow-new-utf8`、首个`--`再加业务argv，总OS参数数（不含exe）为：

~~~text
2 + 65*2 + 2 + 1 + 68 = 203
~~~

这是包含完整读授权的一个有效最大规模示例，不是任意raw argv数量上界。该示例路径token出现133次：base1+read65+output1+业务路径66；固定旗标字节为10+65*17+16+2+7+12=1152。若每个路径token按实验P_bytes=4096B计算：

~~~text
example_raw_argv_utf8_bytes <= 133*4096 + 1152 = 545,920B
~~~

原始Windows命令行如何拆分由启动约定/操作系统决定；不拼接argv重新解释。上述字节和项数用于测算，不能保证一个这样的长示例在平台命令行长度限制下能实际启动。实际launch还要遵守平台限制，并用真实进程验证。非Unicode参数、重复/未知通用旗标、较长的无效业务argv等路径需在有界预检内处理，不能先无限collect/编码再检查。

## 8. 可审阅的AppLimits候选表与留白

下表明确区分来源，未冻结的数值不能因进入文档就升级成已测profile。launch政策是通用runner提案，不让Rust解析业务选项；低于产品有效示例的门槛也不能被称作已支持该示例。

| 类别 | 指标 | 本轮值/表达式 | 可采用的含义与限制 |
| --- | --- | --- | --- |
| 已有产品工程候选 | F/C/B/r/Ls/D/M | 64/65536B/1048576B/128/4096 scalar/1000/1048576B | 继续待测，不自动变成生产AppLimits |
| 系统草稿候选 | 单String | 65,536B | 需要record fragments；不声称单记录都放得下 |
| 另列未决测算假设 | 规则字节Br | 65,536B | 是否共享B、超额策略仍须确认 |
| launch有界政策提案 | raw OS argv项数，不含exe | 256 | 203有效示例的下一2幂，余53项；是人为开发拒绝界限，未测、未冻结，不声称任意业务都应接受 |
| launch有界政策提案 | 每raw参数UTF-8字节 | 65,536B | 对齐单String候选；需在继续分配/转换前有界检查 |
| launch有界政策提案 | raw argv累计UTF-8字节 | 1,048,576B | 大于上述545,920B示例包络；是显式实验储备，不是OS可启动保证 |
| launch有界政策提案 | 路径显示/授权token UTF-8字节 | 4,096B | 独立路径政策提案，不是scalar长度、OS限制或已确认产品阈值 |
| List必要容量 | 单List元素 | 至少65,537 | 由一个满额纯LF split推导；通用List还须显式上限 |
| 单值已知必要容量 | logical_nodes/slots | 至少65538/65537 | 只证明split；其他Named/list的最大值待schema与算法求和 |
| 条件槽包络 | S_known | 1,628,019或2,212,687 | 选择对应报告算法；都未含S_other |
| 开发余量公式 | 累计stored_slots | ceil((1+h_slots)*(S_known+S_other)) | h_slots是明确政策输入，不是假装测得的余量 |
| 开发余量公式 | 累计reference_copies | ceil((1+h_refs)*(S_known+S_other+Q_dynamic)) | 动态读取/get/host复制不可省 |
| **未知，不可现在赋完整值** | stored_nodes | split节点+所有标量/Named/List/临时构造的累计次数 | 循环索引、length等节点须计入 |
| **未知，不可现在赋完整值** | stored_string_bytes/work | 实际转义、切分、拼接与扫描算法累计 | 最终输入/报告字节不能代替中间副本/work |
| **未知，不可现在赋完整值** | array请求bytes/workspace/宿主buffers | H*sum(requested_capacity)，另加各层实际临时请求 | H待目标构建确认；不是总进程内存额度 |
| **未知，不可现在赋完整值** | logical bytes/depth、schema/图/类型上限 | 最终Named schema及全部单值求和/求深度 | AppResult深度4不能覆盖任意程序值 |
| **未知，不可现在赋完整值** | 指令/VM内部work、operand/frame/call depth | 实际Qi源码及动态计数上界 | 旧100000指令/1000ms不自动适用 |
| **未知，不可现在赋完整值** | 读attempts/授权表/保护表/预检B/句柄 | startup与S2接口及失败路径登记 | 有效产品一次读65个路径不约束恶意程序重复读 |
| **未知，不可现在赋完整值** | 编译/准备work及缓存规模 | 对应受控接口和程序图工作 | 与执行分别计数，不能拿VM指令覆盖 |
| 待测性能目标 | release代表批次 | 32文件/256KiB/5秒 | 未实测，不是强墙钟终止或OS阻塞可抢占承诺 |

例如人为选h_slots=25%，只给已知分项留四分之一实验储备，ceil(1.25*1,628,019)=2,035,024；逐记录flush则ceil(1.25*2,212,687)=2,765,859。**这两个数没有加S_other，不能填成完整应用预算。** 25%不是测得的安全余量，也不能等比推广到引用、文本、节点、work或workspace；需在首次实际计数后评估是否够用。

对整个launch政策容许的任意raw输入，业务suffix可能多于68项、总字节也可能多于有效业务示例；其受检argv构造需用launch计数/字节界另算。S_known的68项分项只覆盖此产品有效示例，并不证明这个实验launch政策下的全部参数失败路径都容纳得下。

## 9. 一次调用、独立阶段与未来benchmark

一次请求只编译一次、准备一次、调用一次app_main；同一次调用内跨文件/函数/list_get/append共用ValueContext及累计预算，不创建新context退款。编译、preparation、执行、IO/发布各用独立work组，但共享同一个token与原绝对deadline；进入新阶段、读下个文件或处理失败都不刷新控制状态。

后续至少需要以下互补实验，记录实际操作与每维计数，而不是把本页算术记成通过：

| 实验 | 必须观察的证据 |
| --- | --- |
| 64路径、总1MiB纯LF/空文件组合 | 单文件65537项与总1048640项；批构造；无逐段append；百万空行循环的动态引用/节点/work |
| 128规则、1000诊断 | 累计append槽500500；Named成员和路径重复的逻辑规模；local/get/field额外复制 |
| 1MiB报告、Unicode边界、JSON转义膨胀 | 跨记录min-fill是否真实成立；超64KiB记录分片不改JSONL；最终chunks与全部临时文本/片段表计数 |
| 有效68业务项/203通用加业务项及超额raw输入 | 逐项/累计有界预检；平台能否启动；argv不授予隐含读权限；参数失败没有提前无界分配 |
| 每维N/N-1、取消/期限/分配预检失败 | 首元素复制/节点提交前的预检；同调用累计不退款；内部checkpoint与真实清理边界；失败快照 |
| 代表32文件/256KiB release和最大组合 | 分阶段时间、操作计数、实际请求容量；独立机器结果另外记录 |

当前结论仅是：旧CLI累计槽/引用各1,000,000不足以自动证明本产品容量；有明确算法条件时可以给出上述可复算成本与包络。List实现、完整AppLimits、产品PT-01–34、5秒、发布竞态和独立机器仍需真实证据，不能因文档或算术完成而记通过。
