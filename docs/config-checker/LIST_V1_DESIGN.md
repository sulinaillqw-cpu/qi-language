# 最小List V1设计

2026-11-13，需求 **301 ready**：用户已采纳本页推荐的List V1语义与设计费用，**尚未实现，本轮不实施源码**。286是先前未采纳的历史设计时点。新登记的公共API形状、策略字段和检查粒度仍是本轮工程建议。[系统契约草稿](../../QI_SYSTEM_CONTRACT_DRAFT.md)是唯一接口契约入口；本页细化其第2节，不修改原C0/C1、根SPEC或当前V3b费用。准确路径见[实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)，应用成本见[资源预算](LIST_V1_RESOURCE_BUDGET.md)。可执行能力仍见[V3b结果](V3B_RESULT.md)。

## 1. 源码接受集合

下面为未来语法示意，当前parser不能编译：

~~~text
fun keep(items: List<Diagnostic>) -> List<Diagnostic> {
    return items
}
let items = List<Diagnostic>()
let next = list_append(items, diagnostic)
let count = list_length(next)
let item = list_get(next, 0)
~~~

| 项目 | 推荐的候选规则 |
| --- | --- |
| 元素T | 仅String/Bool/Int或本schema的Named，静态同质；禁止Unit、固定OptionInt/ResultInt、直接List<List<T>>、Any和用户类型参数 |
| 空构造 | 必须List<T>()明确元素类型；不提供List()推断、[]字面量、隐式异构列表或新let类型标注 |
| 类型位置 | 函数参数/返回、构造表达式、Named字段和enum载荷可用List<T>；跨源文件先收集所有Named，再收集/规范化List类型 |
| length | List<T>→Int；长度必须可表示为非负i64 |
| get | (List<T>,Int)→T；负数或越界终止调用，保留真实操作span；不借此引入Option<T>/Result<T,E> |
| append | (List<T>,T)→List<T>，元素必须精确类型匹配；list先于item各求值一次，get同样先list后index |
| 名称 | List、list_length、list_get、list_append拟保留为内建名称；用户同名函数/类型/活动绑定按既有预导入冲突规则拒绝 |
| 本片不提供 | set/remove/slice/map/reduce/Map、list模式匹配、聚合相等/打印、索引赋值、for-in新语法或用户泛型 |

允许Named成员引用List，是本次已采纳的**新扩展**，原C0/C1历史文档保持。OutputPlan和业务记录都需要列表字段。

## 2. 类型图与身份

推荐schema持有规范化List描述及不透明ListTypeId；同schema、精确相同元素类型只形成一个描述，函数/局部/字节码签名使用共享HIR Type中的List身份。当前bytecode直接复用HIR Type，不存在需要平行维护的另一份bytecode schema实现。

即使List<Int>也绑定当前schema。只有List而没有Named声明的源码仍须产生含List描述的schema并进入typed checked路径；不能落回原scalar CLI。根List或任意嵌套元素来自外来schema、同形异Named、相同raw整数ID但不同实例均拒绝。

完整依赖图包含Named字段/载荷边、Named→List描述边和List→元素Named边。所有声明和List描述都验证，包括未被main引用的类型。空表不切断类型依赖；Node含List<Node>、互相经List引用等环全部拒绝。Batch含List<Diagnostic>且List<Batch>可接受，只要整体无环；禁止直接List<List<T>>不等于禁止经Named形成有限层次。

当前Schema::validate、RawType及SchemaLimits仅支持原集合。[实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)提出独立RawList输入、ListSchemaLimits及validate_with_lists；旧validate显式拒绝List，不能忽略元数据。组合图深度、节点/边、原始List描述数量及查找/规范化工作都须有显式上限。

## 3. 不可变值语义

推荐私有List节点持不可变CheckedValue句柄数组，句柄本身共享已验证节点；安全API不暴露可变slice、预占节点或后补边。赋值b=a后，把a重赋为append结果不会改变b。append对长度n新建n+1个槽并复制元素句柄，复杂度O(n)，不会修改旧表或复制整棵元素子图。

String get同样共享不可变String节点，具有独立值语义，候选费用为一次受检子句柄复制。此前系统草稿的“String get必须复制UTF-8”与当前CheckedValue表示不一致；本页推荐共享，owned字节导出/拼接/发布时另按实际字节收费。用户如选择owned复制，须另登记其存储与work规则，不能同时沿用句柄复制费用。

普通宿主Clone、allocator额外空间/OOM恢复、schema既有内存和最终Arc析构目前不在执行计量内。新List不能凭深度有界就声称大数组销毁可抢占。推荐首片保留这一边界，大批复制内部新增checkpoint；如果产品要求连清理都受控，必须在实施登记增加显式回收队列/工作计量及相应文件范围，在验证前不承诺。

## 4. 逻辑指标与累计成本

设第i个子值缓存指标为nodes_i、slots_i、bytes_i、depth_i，n为列表长度：

~~~text
nodes        = 1 + sum(nodes_i)
slots        = n + sum(slots_i)
string_bytes = sum(bytes_i)
depth        = n == 0 ? 1 : 1 + max(depth_i)
largest_string_bytes = max(0, every child largest_string_bytes)
~~~

重复引用按每次出现计逻辑规模；不能用Arc共享绕过单值限制。新append从已验证旧缓存做checked增量合并：nodes_new=old.nodes+item.nodes，slots_new=old.slots+1+item.slots，bytes_new=old.bytes+item.bytes，depth_new=max(old.depth,checked_add(item.depth,1))；空表根已经存在，不再给nodes额外加根。最大单串指标取两者最大值。不展开共享子图，所有加法、乘法、usize/isize和i64转换先检查溢出。

新列表节点累计stored_nodes加1；新数组累计stored_slots与reference_copies各加n+1，已有子文本不重复增加stored_string_bytes。get累计reference_copies加1，不产生新节点或文本。删除旧别名、覆盖local或离开调用均不退还累计计数；VM同时存活operand/frame槽继续按既有独立规则处理，不与累计List槽混用。

从空列表逐项append构建n元素，至少产生：

~~~text
new list nodes = n + 1
new array slots = element reference copies = n * (n + 1) / 2
n=1000: 500500 slots/copies
n=4096: 8390656 slots/copies
~~~

这还不含LoadLocal、参数、get和业务中间表的引用复制。现V3b CLI的stored_slots/reference_copies各1,000,000不能证明4096项产品容量，释放旧表也不退款。业务可能同时积累诊断和报告chunks，两份表都要预算。

## 5. 可审计费用提案

下面数字随推荐V1设计采纳，**尚未实现**，不更改当前V1值费用；实施时须核对每个检查、元数据引用、循环和提交点，独立计入新增桥接检查工作。

| 操作 | ValueContext层成功work候选 | 额外存储与执行费用 |
| --- | --- | --- |
| 空构造 | 7 | 节点+1；数组槽0；VM指令、元数据和operand容量另计 |
| length读取 | 3 | VM另构造Int收费4，故值工作合计7；不得为读长度遍历元素 |
| get | 6 | 引用+1；VM移栈/元数据另计；返回String不复制字节 |
| append旧长n，新长m=n+1 | 10+3m | 在聚合7+3m形式外给旧List整父校验预留3；节点+1，槽/引用+m；VM移动、临时容量和checkpoint工作另计 |

append从读取旧值到复制前，依次完成：checkpoint；整父值schema/逻辑策略及元素精确类型；新长度、数组字节和isize检查；新逻辑指标；新节点/槽/引用/存储字节/work全批预检；容量预留；最后复制并一次提交新节点。预检失败不能复制首个元素、提交半张表或修改旧别名，已发生检查work仍保留。

复制中按明确有限批次检查同一个token和绝对deadline；若中途取消，销毁私有未提交候选并保留实际已付费/临时容量用量，不返回部分值或stdout。预付work不表示控制检查已经发生。批次大小与清理策略须在实现前冻结并测试，不能将一次opcode当作无界内部循环。

推荐独立显式List策略承载max_list_elements、累计数组请求字节、内部checkpoint批次；schema序列策略承载类型数量和组合图深度/工作。复用ValueLimits中的逻辑及累计维度，但不向旧公共limits偷偷加必填字段，不增加Default。数组容量按实际CheckedValue槽大小与请求容量收费，平台分配器额外开销不冒称已覆盖。同一顶层执行内跨函数调用共用context/预算，不能append/get后重置；独立顶层执行使用独立策略和计数。

最终AppLimits数字目前**不定**。从已采纳业务和待测规模反推，而非沿用开发CLI：64KiB纯分隔符文件可产生65,537个split段，4096 scalar“行长”上限不是“文件最多4096行”；总1MiB也不能只按每文件额度计算。string_split将来应在有限扫描/计数和批量预检后一次构造列表，避免逐段append的平方成本。

## 6. HIR、验证与旧消费者

候选四种内存操作的栈效果如下，P表示不变前缀；名称只是评审用描述，未分配enum名、tag或wire opcode：

| 操作 | 输入→输出 |
| --- | --- |
| 空构造 | P→P,List<T> |
| length | P,List<T>→P,Int |
| get | P,List<T>,Int→P,T |
| append | P,List<T>,T→P,List<T> |

HIR类型绑定遍历和受限lowerer检查全节点，包括死分支、所有List描述和成员；bytecode准备验证所有metadata、精确类型、local/call/return/合流与元素身份，绝不凭来源字符串或bool跳过证明。checked VM仅消费VerifiedProgram并使用同一ValueContext；host参数也须整批预检List根及缓存逻辑规模后才复制/建帧。

旧lowerer、VM、artifact writer需在新形态下早拒绝，完整穷尽匹配必须更新；不能只依赖Typed profile挡住raw伪装。现有标量/Named语义、费用与v10黄金保留；内存List成功不能宣称codec/reader成功。

## 7. 未来实施所有权与验收

下表概述影响区域；[准确实施登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)已定位16个现有生产文件与12个新增测试路径。本轮仅登记，未修改源码；新API细节仍按登记建议审阅。

| owner区域 | 需核对的工作 |
| --- | --- |
| shared HIR/schema | List身份/描述、完整DAG与有界验证、Type及全HIR遍历、旧入口兼容 |
| shared bytecode | 模型、受限lowerer、准备器、所有旧消费者的接受集合与费用/资源测试 |
| shared checked值/VM | 私有数组、受检API、缓存/累计费用、内部控制、host预检及新执行；旧VM早拒绝 |
| Qi frontend/CLI | 类型语法、空构造及内建专门化、Named成员/返回、同schema分流、实际源码与旧回归 |
| build/协议 | writer拒绝及黄金保全；新codec/reader另片登记，不占候选号 |

| 验收组（均未执行） | 正反例与必须观察的证据 |
| --- | --- |
| L-01源码 | 三标量/Named、空表、参数返回、length/get/append；拒绝异构、未知T、无T空构造、直接嵌套及禁用操作 |
| L-02类型图 | 跨文件前向/菱形DAG、Named含List；拒绝未引用声明内的直接/间接/List介导环 |
| L-03身份 | 同schema成功；同形异Named、同rawID异schema、外来List根及嵌套元素失败；有可信源码时给真实span，宿主参数错误给参数/成员路径，不伪造span |
| L-04值语义 | append重赋后旧别名不变；重复共享的逻辑occurrence、String共享不泄漏可变接口 |
| L-05证明 | 人工HIR/bytecode坏metadata含不可达位置、错元素、错栈/合流/返回、旧profile/raw伪装均拒绝 |
| L-06索引 | -1、0、末项、等于长度、i64极值；真实span，失败无部分返回/stdout |
| L-07资源 | 每维N/N−1、checked溢出、共享规模、空表append标量depth=2及深子值+1、预检失败前零新复制/提交、累计不退款、同顶层执行跨函数不重置 |
| L-08控制/兼容 | 大复制内部取消/期限及清理真实边界；原标量/Named/host/CLI与旧writer字节保持 |

费用和策略需以计数断言及失败快照验证，物理分配/OS调度若未观测不能冒称已证明。本表不是PT产品验收，不因设计完成而记通过。
