# HIR/schema 接线：本批接口登记

日期：2026-11-13。需求确认 **225**。用户采纳[七文件建议](NEXT_MODEL_INTEGRATION.md)并要求登记后实施。本页固定本次工程接口，不采纳旧 C1 草稿的协议号、生产 profile、VM/codec 或系统 API；根语言 SPEC 不改。

## 1. 准确源码范围

共享：lyi_hir/src/schema.rs、lyi_hir/src/lib.rs、拟新增 lyi_hir/tests/schema_binding.rs、lyi_bytecode/src/lowering.rs、拟新增 lyi_bytecode/tests/schema_rejection.rs。Qi：qi_frontend/src/sema.rs、qi_frontend/tests/regressions.rs。两共享根分别为 F:\lianyi编程语言、F:\qi语言。其他源码、清单与锁保持。

## 2. 身份与类型兼容

- Type 新增 Named(SchemaTypeId)，删除 Copy，保留 Debug/Clone/PartialEq/Eq/PartialOrd/Ord/Hash；既有六种类型的相等、顺序及分类名保持。
- Schema 的 Eq 按 Arc 实例相等。SchemaTypeId 的 Eq/Ord/Hash 按同一存活 Arc 身份和表内 index 一致实现；独立 validate 不同身份，clone 相同，ID 保活防地址复用。地址顺序及哈希只在进程内有效，不作为序列化、稳定输出或磁盘类型 ID。
- Type::name(&self) -> &'static str 保留 const，Named 返回分类名 Named。真实声明名经 TypedProgram::type_name 查询；Display 的默认分类用途不变。
- Builtin::accepts_argument_type、StdlibFunction::accepts_argument_type 和 accepts_argument_at 改收 &Type；普通调用点一并迁移，能保持的 const 不移除。接收 Type 后完整移动到表达式的构造器、返回标量 Type 的纯方法不无故改动。
- 这是内部 Rust API 的非 Copy/借用签名迁移，不新增 Qi 语法。已有 TypedProgram::new 调用保持；直接外部 struct literal 需改构造器，因为新增私有 schema 槽。

## 3. HIR 构造、名称与错误

~~~rust
TypedProgram::new(entry, modules, functions) -> Self // 旧形状，schema 为 None
TypedProgram::with_schema(entry, modules, functions, schema: Schema) -> Self
TypedProgram::schema(&self) -> Option<&Schema>
TypedProgram::type_name(&self, ty: &Type) -> Result<&str, TypeBindingError>
TypedProgram::validate(&self) -> Result<(), TypedProgramValidationError>
TypedProgram::validate_with_type_limits(
    &self, limits: &TypeBindingLimits
) -> Result<(), TypedProgramValidationError>
~~~

构造器不冒充完整校验；program 的函数/表达式仍可由生产者编辑，消费边界必须验证。schema 只给不可变访问，clone 共享原身份。type_name 对内建类型返回分类名，对 Named 在本 program 的 schema 中受检解析；None 报 MissingSchema，其他实例报 ForeignSchema。它不证明整个 program 的控制流/语义正确。

TypeBindingError 为 Copy 局部错误，仅 MissingSchema、ForeignSchema。TypedProgramValidationError 保留旧结构错误，追加：

~~~rust
TypeBinding { function: FunctionId, span: Span, error: TypeBindingError }
TypeBindingLimitExceeded { kind: TypeBindingLimitKind }
TypeBindingArithmeticOverflow
~~~

TypeBindingLimitKind 为 Work、PendingNodes，全部不分配全局诊断号。旧错误仍保留 code/span 渲染路径；本地绑定错误不冒充新的 QI/LYI 编号。

## 4. 类型遍历与预算

~~~rust
pub struct TypeBindingLimits {
    pub max_work: u64,
    pub max_pending_nodes: usize,
}
~~~

两项必传，无 Default。validate_with_type_limits 先执行原跨表结构检查，再做完整迭代类型遍历；限额只覆盖后者，原结构查找/重复检查仍可能二次成本，也不受此预算控制。

依次检查每个函数的返回类型、全部参数、全部局部和 body 中全部表达式。遍历所有语句种类、条件/循环、两分支、调用全部参数、Unary/Binary 两侧及 Try；不可达分支和 return 后节点不能跳过。只验证类型身份归属，不证明表达式 kind 与类型一致、值构造、调用类型流或 bytecode 栈流。

工作包含函数/声明/语句/表达式访问、类型身份检查、待处理栈的 push/pop 和增长搬移。计数受检，扣额及 pending/分配尺寸检查在增长前完成；不能先将所有子节点无限复制到栈再检查。测试用小显式上限验证 N/N+1 和深树，不引入生产数值。

旧 validate 和 lowerer 的旧签名保持：内部兼容调用使用 u64::MAX/usize::MAX 计数上界并完整检查，不新增有限生产默认值；这是兼容入口，不是独立资源沙箱。需要有限类型遍历策略的调用者必须选显式限额入口。SchemaLimits 与 S1a 声明校验规则保持。宿主 raw/AST 构造、Debug/Clone、OS 分配失败及整个编译/VM 预算不由此控制。

## 5. 旧 lowerer 的确定拒绝顺序

1. schema().is_some() 立即返回 BytecodeLoweringError::UnsupportedSchema，空 schema 也拒绝。旧 BytecodeProgram 无 schema 槽，不能静默擦除。
2. 其余程序调用完整 HIR validate；结构错误仍先于类型归属错误。
3. TypeBinding 的 MissingSchema 映射 UnsupportedNamedType { function, span }；其余验证错误保持 InvalidTypedProgram 包装。
4. 通过后才做旧函数/局部 remap 与指令降级。未使用参数、返回值、局部和所有深层表达式的 Named 注解同样不能漏过。

上述两个 lowerer 错误及 Display 只在既有 lowering.rs 添加，不改 model、指令、writer、VM、bytecode lib 导出或版本。返回旧标量程序的原降级/诊断行为保持。

## 6. 验证与下一片

执行精确 HIR/bytecode、Qi frontend/CLI 测试；新测试覆盖绑定身份、真实名称、unused/nested/unreachable、trait 一致性和限额边界；原 schema 40 项及其规则不改。保留原二进制、备份、黄金和源基线，记录本批候选差异而非刷新原身份。

完成后只形成受检值与执行前验证的准确范围提案，不能把 HIR 绑定或旧后端拒绝称作完整 C1b、VM preparation、List 或配置检查器完成。

