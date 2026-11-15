# HIR/schema 接线与旧 lowerer 拒绝：实现记录

日期：2026-11-13。需求确认 **225**。用户采纳上一轮七文件建议，授权登记接口后实施、正反例、HIR/bytecode/Qi 前端/CLI 回归及保持核验；后续受检值/执行验证只给范围提案。[本批接口登记](HIR_SCHEMA_REGISTRY.md)在实施前形成，本会话英文简报检查通过。

## 1. 已实现的行为

Type 增加 Named(SchemaTypeId)，移除 Copy，保留旧六种标量/固定容器的分类和行为。Schema 相等按验证实例；ID 的 Eq/Ord/Hash 按存活 Arc 身份和表内位置一致实现，clone 相同、独立验证实例不同。顺序和哈希只在本进程有效，不是稳定磁盘身份。

TypedProgram 的旧 new 保持，新增 with_schema 与不可变 schema 访问。type_name 在绑定 schema 中受检解析真实名义名称；普通 Type::name/Display 仍表示分类。构造器不替代验证，生产者编辑函数/表达式后仍须重验。

完整类型绑定检查采用显式栈，覆盖返回类型、全部参数/局部以及所有嵌套表达式；不跳过 unused、未调用函数、不可达分支或 return 后的节点。validate_with_type_limits 提供显式 work/pending 限额，计数/分配尺寸受检，栈增长前计可能搬移。旧 validate 保留签名并使用可表示的最大计数上界，不新增有限生产资源 profile。原结构跨表检查先执行且不受这两个限额控制。

旧 lowerer 确定拒绝：任何附带 schema 的程序（包括空 schema）先报 UnsupportedSchema；无 schema 的 Named 经完整 HIR 检查映射 UnsupportedNamedType；原结构错误仍优先。成功后才做函数 remap/旧指令生成，不再允许 unused 参数或标量 literal kind 上的 Named 注解被擦除。

Qi 前端只迁移非 Copy 的缓存/上下文/局部/lookup 与 builtin/stdlib 借用调用，旧入口、源码语法和诊断约定保持；新增两项旧标量/固定容器复用回归。

## 2. 精确七文件

| 路径 | 实际责任 |
| --- | --- |
| [shared lyi_hir/src/schema.rs](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs) | 实例相等与 ID Ord/Hash；S1a 声明校验算法/限额不改 |
| [shared lyi_hir/src/lib.rs](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs) | Named、借用接口、schema 构造/名称/绑定检查、显式遍历限额及局部错误 |
| [shared lyi_hir/tests/schema_binding.rs](../../../lianyi编程语言/crates/lyi_hir/tests/schema_binding.rs) | 新绑定、身份、trait、深层位置与资源边界测试 |
| [shared lyi_bytecode/src/lowering.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs) | 拒绝 schema/Named、非 Copy 借用/clone 迁移及明确错误 |
| [shared lyi_bytecode/tests/schema_rejection.rs](../../../lianyi编程语言/crates/lyi_bytecode/tests/schema_rejection.rs) | 新拒绝边界与旧标量降级兼容测试 |
| [Qi qi_frontend/src/sema.rs](../../crates/qi_frontend/src/sema.rs) | 内部 Type 消费迁移，保留其他已有工作与语义 |
| [Qi qi_frontend/tests/regressions.rs](../../crates/qi_frontend/tests/regressions.rs) | helper clone 和两项复用回归，原断言保持 |

本轮不改 bytecode model、Instruction、VM、writer、AST/parser、清单/锁或根语言 SPEC。S1a 的 config_tool_types.rs 原 40 项保持。既有 Type 的 Copy 和按值检查方法属于有意的 Rust API 迁移；旧 TypedProgram::new 调用保留，直接 struct literal 因新增私有 schema 槽须改用构造器。

## 3. 实际验证

生产链首次 cargo check -p qi_cli 已退出 0，使用离线、锁定依赖及独立 target，涵盖共享 HIR/bytecode/VM、Qi frontend/CLI。

最终 **158 passed，0 failed**：

| 集合 | 通过 |
| --- | ---: |
| HIR 单元（9 原回归、3 原 schema、3 新遍历边界） | 15 |
| S1a 原 schema 集成 | 40 |
| 新 schema 绑定集成 | 25 |
| bytecode 原单元 | 8 |
| 新 lowerer 拒绝集成 | 11 |
| Qi 前端回归（24 原有、2 新增） | 26 |
| CLI 原回归 | 33 |
| 合计 | **158** |

共享 suite 99 项一次通过；Qi 最终 suite 59 项通过。首轮 Qi 新增 fixture 漏传既有 result_error_or_int 的 String fallback，产生 1 项失败；只修新增样例、保持原类型断言后重跑 Qi suite，通过。保留[首轮失败记录](../../target/verification/schema-binding-qi-tests-first-failed.json)及其日志，没有修改生产接口或掩盖失败。七个授权文件最终 rustfmt --check 通过；旧 lowerer 测试两处既有格式一并规范，断言未改。

完整命令和结果写入[共享测试](../../target/verification/schema-binding-shared-tests.json)、[Qi 测试](../../target/verification/schema-binding-qi-tests.json)及各自日志。只选择 HIR/bytecode/frontend/CLI crate，不调用游戏或整个 workspace CI。新旧源码的格式检查限定七个授权文件。

## 4. 保持、审阅与仍未完成

[最终核验](../../target/verification/schema-binding-final-checks.json)记录七文件范围、原输入保持、源码候选身份、测试/格式和文档链接。原语言/C1/源基线文档、二进制、备份及黄金保持；历史源指纹不刷新，授权差异单列。共享原有 .gitignore 与其他工作保留，没有快照、恢复、提交、发布或远程写入。

核验还观察到共享 design/bootstrap 等目录有本轮未写入的并行新增资料，未读取其内容、删除或覆盖。源码库存核对仍只有约定的两个新测试；保持结论针对本轮预检的源码/清单/锁及列明原证据，不宣称整个共享目录被锁定不变。

独立审阅未发现可修缺陷，重点为身份 trait 一致性、全树覆盖、分配前计量与 lowerer 拒绝优先级；其具体结论在本批审阅记录中保存，不扩大为全语言或 VM 审计。S1a 的声明验证算法段保持，原 40 项测试也未修改。

本片只证明 HIR 类型身份绑定和旧后端拒绝，不证明表达式类型流、受检值、栈/控制流 verifier、VM 聚合执行、List、Qi 新语法或配置检查器完成。旧结构检查及兼容 MAX 入口不构成整个编译资源沙箱。type_name/Schema 后续宿主调用不自动累计到本次遍历预算。

[下一批受检值与执行前验证](NEXT_CHECKED_EXECUTION.md)已列出分阶段准确文件：先独立受检值基础，再元数据/完整 preparation 与旧入口拒绝，最后受检执行；均未实施。完整 codec/reader 和 C1 消费者验收继续保留。[34 项产品验收](../../PRACTICAL_TOOL_ACCEPTANCE.md)和独立机器验收仍未执行。

