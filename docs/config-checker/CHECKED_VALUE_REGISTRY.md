# V1 独立受检值：接口与预算登记

日期：2026-11-13；确认需求 **238**。用户已选择 V1 四文件实施、形状/名义身份/共享及预算正反例、指定 VM 回归与原产物保留、V2 契约登记四项。本文固定本批接口；[V2 提案](V2_PREPARATION_REGISTRY.md)只有文档登记授权。

## 1. 唯一源码范围

共享根 F:\lianyi编程语言，仅以下四文件：

| 文件 | 所有权和改动 |
| --- | --- |
| crates/lyi_vm/src/checked_value.rs | 新增独立受检值、上下文、预算与模块内算术边界测试 |
| crates/lyi_vm/src/lib.rs | 仅声明模块并导出新 API |
| crates/lyi_vm/Cargo.toml | 将既有 lyi_hir 路径依赖由 dev 移至正常依赖 |
| crates/lyi_vm/tests/checked_values.rs | 新增外部接口正反例 |

不改旧 Value、Vm、control.rs、model、指令、lowerer、writer、Qi 源码或锁文件。既有二进制、黄金、源基线与根语言 SPEC 保留。构建输出只放本项目 target/verification/checked-value-build，不运行或构建游戏。

## 2. 不可变表示与接口

CheckedValue 包含私有 Arc 节点及可信缓存指标。标量只有 String、Bool、Int；聚合只有已验证 schema 的 struct、enum。字段及载荷不可变，不公开未验证聚合构造器或可变内部引用。旧 OptionInt/ResultInt、通用 List、Unit 不在 V1 中。

ValueContext::new(schema: Schema, limits: ValueLimits) 绑定一份 schema 和显式策略，不提供 Default、Clone 或 reset。一次受约束任务须复用同一上下文；调用方新建上下文属于另一份预算。

| 方法 | 结果 |
| --- | --- |
| string(&str) | Result<CheckedValue, ValueError>，复制 UTF-8 字节 |
| boolean(bool)、integer(i64) | Result<CheckedValue, ValueError> |
| structure(&SchemaTypeId, &[CheckedValue]) | 按 schema 声明顺序构造 struct |
| enumeration(&SchemaTypeId, usize, &[CheckedValue]) | 按变体索引及载荷顺序构造 enum |
| copy(&CheckedValue) | 受控共享引用复制，不深拷贝 |
| field(&CheckedValue, usize) | struct 字段的受控共享引用 |
| variant(&CheckedValue) | enum 的 usize 变体索引 |
| payload(&CheckedValue, usize) | enum 载荷的受控共享引用 |
| as_string(&CheckedValue)、as_bool、as_int | 分别借用 str、返回 bool/i64 |
| usage() | 当前累计用量只读观测 |

所有构造/复制/读取均由可变上下文返回 Result。as_string 的借用生命周期来自值，不依赖上下文。字段/载荷访问先检查父值身份及完整缓存指标，再检查并复制子值。kind()/metrics()/nominal_type() 是值的 O(1) 宿主观测；其宿主调用不消耗上下文预算。

CheckedValueKind 为 String、Bool、Int、Struct、Enum。允许公开 O(1) Clone 供宿主保活；受约束执行必须用上下文 copy/field/payload。禁止派生递归 Eq、Debug、Display；可提供仅种类、指标、名义 ID 的浅 Debug。

## 3. 名义归属和形状

Schema/SchemaTypeId 沿用既有已验证实例身份。同内容重新验证所得 schema 也不能混用。传入 id 先通过 schema.declaration(id) 做 O(1) 实例校验，再检查 struct/enum 种类、精确字段/载荷数、索引、逐项类型；Named 子值须同实例且指向预期声明。不得用线性 schema.type_id 查找实现受预算路径。

标量可跨上下文复用，但接收上下文必须重新检查缓存指标和自己的更严格策略。名义值及所有子树由不可变构造不变量保持同一 schema。copy 和访问同样检查归属；不以裸数值索引或名称替代实例身份。

错误为本地 ValueError：ForeignSchema；WrongKind { expected, actual }；FieldCount/PayloadCount { expected, actual }；TypeMismatch { index }；VariantOutOfBounds/FieldOutOfBounds/PayloadOutOfBounds { index }；LimitExceeded { kind: ValueLimitKind }；ArithmeticOverflow。仅规定先归属/形状、后逐项类型和指标、再累计候选提交；work 在具体阶段先扣，Work 耗尽可先于后续语义错误返回。未分配 QI/LYI 诊断号码。

## 4. 每值指标与逻辑共享

ValueMetrics 的 usize 字段：logical_nodes、logical_slots、logical_string_bytes、depth、largest_string_bytes。标量节点数和深度均为 1；空聚合也为 1；slots 为 0。字符串记录实际 UTF-8 字节数，最大单字符串长度也为该长度。

非空聚合按直接子项缓存以 checked arithmetic 计算：

- logical_nodes = 1 + 各子项 logical_nodes 之和。
- logical_slots = 直接子项数 + 各子项 logical_slots 之和。
- logical_string_bytes = 各子项逻辑字符串字节数之和。
- depth = 1 + 子项最大 depth；largest_string_bytes = 子项该指标最大值。

同一子树被引用两次在逻辑上计算两次。构造只遍历直接子项，不递归扫描或拷贝共享子树。每次导入、复制或访问重新检查全部缓存指标，避免用宽松上下文构造大值再绕过严格上下文。

## 5. 显式策略、累计用量与失败提交

ValueLimits 不提供 Default；五个 usize 每值上限为 max_string_bytes、max_logical_nodes、max_logical_slots、max_logical_string_bytes、max_depth。五个 u64 累计上限为 max_stored_nodes、max_stored_slots、max_stored_string_bytes、max_reference_copies、max_work。

ValueLimitKind 顺序名称为 StringBytes、LogicalNodes、LogicalSlots、LogicalStringBytes、Depth、StoredNodes、StoredSlots、StoredStringBytes、ReferenceCopies、Work。

ValueUsage 累计 u64 字段为 stored_nodes、stored_slots、stored_string_bytes、reference_copies、work：

| 用量 | 定义 |
| --- | --- |
| stored_nodes | 本上下文实际新建的 Arc 值节点，包含标量 |
| stored_slots | 本上下文新聚合保存的直接子项引用槽数 |
| stored_string_bytes | 本上下文新复制保存的 UTF-8 字节数 |
| reference_copies | 新聚合保存的每个子项引用，以及 copy/field/payload 返回的每个引用 |
| work | 受控操作的实际检查、复制等阶段工作，按实现中的显式扣费点记账 |

新节点的初始返回句柄不另算 reference copy；copy/field/payload 不增加 stored nodes/slots/bytes。读取标量及 variant 不复制存储。用量终身累计，Drop 不返还，不是当前存活堆大小。

work 采用保守操作单位，不是 CPU 指令或时间。每个公开受控操作入口、每次输入值的归属/缓存限额检查、输出缓存限额检查、根声明种类/变体/数量检查、访问器种类/索引检查、每成员类型核对及缓存合并、一次四项保存/reference 候选检查、String 缓冲准备、成员 Vec 准备、物理节点准备、每 UTF-8 复制字节、每受控值引用复制、每名义 SchemaTypeId 元数据复制，各在动作前扣 1。空缓冲/Vec 准备也计 1；类型 ID 的元数据复制不算 value reference_copies。

因此无失败成功路径的精确费用为：boolean/integer = 4；string = 5 + UTF-8 字节数；structure/enumeration = 7 + 3 × 直接成员数；copy = 4；field/payload = 6；variant/as_string/as_bool/as_int = 3。usage 和值的宿主观测不扣 work。失败只消耗实际抵达的扣费点；检查具体限额失败时不强收整条成功路径费用。测试须固定这些公式和 N/N+1 行为。

先用 checked arithmetic 计算指标、长度转换、容量及四项累计候选，验证不超过上限，给复制字节/引用的工作扣费，再分配或 clone。所有可恢复检查通过后才一次提交四项 storage/reference 计数并公布结果。失败已扣 work 不退；四项计数不部分提交；输入值不变。失败的单次 work 扣费不能把 work 推过上限。

## 6. 真实边界与验收

此策略约束新构造及受控访问，未覆盖 Schema 本身、分配器/Arc 元数据、容器容量额外开销、OOM 可恢复性、宿主 Clone/观测、释放、任意新上下文、整机内存、VM 指令/cancellation/deadline 或 codec。Arc 最后释放可能沿深子树发生析构；本批不把无上下文的释放声称为受 work 限额保护。

验收覆盖空 struct/无载荷 enum、错误种类/数量/类型/变体、同形异实例及嵌套外来值、UTF-8 字节、共享与独立子树逻辑等价、缓存深度与各逻辑维度 N/N+1、五项累计维度和失败计数、严格上下文导入、受控引用与宿主 Clone 的区别，以及不分配巨量内存的算术边界。

正常依赖编译与指定 VM 新旧回归均须通过；原产物和范围外 55 个源码/清单/锁输入保留。结果另见 [V1 实现记录](CHECKED_VALUE_RESULT.md)。产品 34 项验收仍未执行，不将数据层通过等同于配置检查器或聚合执行可用。
