# V3 受检执行：准确范围提案

日期：2026-11-13。需求253第四项只授权本提案，不授权以下源码。V1提供受检数据，V2提供[类型元数据与静态准备](V2_IMPLEMENTATION_REGISTRY.md)及旧入口拒绝；实际通过情况以[V2结果](V2_RESULT.md)为准。V3不等于配置检查器、Qi新语法或完整C1完成。

266采纳更新：本提案已由后续用户四项选择确认并实施，最终准确接口与九路径含Qi锁单行以[V3登记](V3_IMPLEMENTATION_REGISTRY.md)为准，实际288项回归与原工作流修复见[V3结果](V3_RESULT.md)。下文保留253时点的候选措辞，新增聚合指令仍未实施，见[产品下一依赖](NEXT_PRODUCT_DEPENDENCY_V3B.md)。

## 1. 推荐先做V3a：仅执行现有50种指令

新入口只消费VerifiedProgram拥有的只读快照与受检宿主参数；不接受raw BytecodeProgram加bool/哈希，也不擦metadata后转交legacy Vm。旧五入口继续只接受legacy，writer继续拒绝Typed。新core单独实现现有指令，复用同源数值与stdlib语义，不增加任何聚合构造/字段/match指令。

Typed中的Named在本片只允许从宿主传入后经参数、local、call、return和Pop传递。聚合由宿主通过V1构造，不能据此宣称Qi源码已经可创建或读取字段。Print/Println只接受preparation批准的String/Bool/Int；不隐式格式化Named或固定容器。

V1当前不含OptionInt/ResultInt，ValueContext也必需一个Schema；V2允许builtin-only且schema=None。因此V3a必须明确补齐，不能在执行时绕过：

- 新增固定OptionInt与ResultInt的受检表示、受控构造/读取/复制/指标计量；Err保留message字节和origin Span。不是通用Option/Result泛型，也不扩RawType允许的schema成员集合。
- 保持ValueContext::new(Schema,ValueLimits)，另加明确的scalar-only上下文构造；无schema时所有名义值拒绝。错误形状、指标和单元费用先登记。
- 不把Unit造为值；新执行结果为可选受检返回值，Unit函数无返回值。

## 2. 候选八文件与互斥所有权

全部位于共享F:\lianyi编程语言\crates\lyi_vm，不改bytecode/HIR、旧vm.rs/control.rs或依赖清单/锁：

| 路径 | 准确责任 |
| --- | --- |
| src/checked_value.rs | 固定容器与provenance、scalar-only上下文、受控接口及预算；V1既有语义/签名保持 |
| src/lib.rs | 只声明新模块并导出新入口、结果、限额及错误 |
| src/checked_vm.rs（新增） | 仅VerifiedProgram入口、签名驱动宿主校验、50指令新core、局部/调用/返回/Try与I/O拒绝策略 |
| src/checked_control.rs（新增） | 独立新执行上下文、帧/栈/workspace/work额度、复用既有deadline/cancel语义并维持旧ExecutionLimits字面量 |
| tests/checked_values.rs | 既有47项保留并扩充固定容器、scalar-only与指标/限额/身份矩阵 |
| tests/checked_execution.rs（新增） | 50指令、完整签名、递归/循环/return/Try/provenance与legacy对照 |
| tests/host_arguments.rs（新增） | foreign/同形异ID、数量/种类、深度/逻辑/字符串及先拒绝后复制/建帧/效果矩阵 |
| tests/checked_execution_limits.rs（新增） | 跨帧累计、共享值、文本内部工作、栈/帧/workspace、取消/deadline和失败无结果/无提交 |

shared现有bytecode接口应足够供只读执行。若实现前发现必须改VerifiedProgram公开只读能力、stdlib函数或diagnostics目录，须先列确切文件和原因，不将它们默认为“必要适配”。不得修改旧原产物去假称新执行已分发。

## 3. 入口、宿主输入与用量先冻结

候选语义为entry执行和按FunctionId调用两入口，均接&VerifiedProgram、显式限额，后者接&[CheckedValue]。名字、Rust签名、错误映射及结果中的stdout/返回值/用量在V3a实施前登记。按名称调用若增加，查找与字节比较必须计费。

顺序：确认凭据/profile和函数 → 完整签名逐项校验宿主数量/类型/名义实例/缓存与逻辑策略 → 预检所有所需帧/槽/引用空间及扣费 → 复制受控句柄/建帧 → 执行。输入失败没有程序stdout/stdin或宿主效果。对大量参数的检查本身计work，不能在首个VM指令前无界深遍历或to_vec。

新执行策略无Default，需独立冻结最大指令、调用深度、operand/local槽、累计workspace、VM内部work与ValueLimits，以及stdout、字符串、deadline/cancel和InputLine政策。推荐受限新入口始终拒绝InputLine且不碰stdin；新系统I/O另片。既有ExecutionLimits五字段保持，不用新增必填字段破坏旧struct literal。

每次invocation复用同一ValueContext；所有跨帧复制、读、构造与固定容器工作走该上下文，不能每调用/每指令新建预算。VM内部查找、文本扫描/比较/格式化、stack/frame管理与容量搬移另有同生命周期累计work；两份计量独立且均在动作前检查，明确总上界，不事后读取usage才补扣一个已经被绕过的总预算。Arc不免除逻辑大小和受控引用费用，Drop不退款。

UTF-8扫描/索引、字符串拼接/编辑/解析/比较、stdout格式化均需在内部循环或有界保守预扣中覆盖实际输入规模；在结果形成后只看字符串长度不够。错误保留Span和ResultInt Err原始origin，不能由Try传播点覆盖。不能把一次指令预算称作内部工作预算，不能承诺OS硬抢占、任意阻塞I/O超时或整进程内存沙箱。

## 4. V3a退出条件与后续V3b

V3a须覆盖全部50种现有指令（InputLine验证拒绝，其余验证执行语义）和宿主正反例，证明静态接受后仍存在的算术/字符/Assert/预算等错误正确报告，Unit/返回值明确、Try prefix丢弃及origin保留，跨帧预算不重置，旧scalar行为和writer字节保持。只通过preparation或只用宿主手工构造Named传递不能称新聚合业务可用。

V3b若新增聚合操作，另行冻结完整类型规则、求值顺序、tag证明和计费，并同时列HIR节点、typed lowerer、model/Instruction、verifier、checked VM、legacy拒绝、writer拒绝及对应测试所有权；这不包含在上表八文件中。若希望跳过V3a而合批V3b，须先登记扩大后的全部范围，不能边写边补授权。

完整C1 codec/reader/消费者验收、最小List、Qi语法/系统接口、配置检查器纯Qi业务、独立分发和34产品验收均继续保留，不能用V3a标为完成。V3a通过后再按真实能力登记产品下一依赖。
