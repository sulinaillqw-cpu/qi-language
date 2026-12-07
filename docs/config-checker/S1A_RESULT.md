# S1a：独立 schema 基础实现与验证

日期：2026-11-13。需求确认版本 **208**。用户选择紧邻四项，采纳[实施计划 C-02a](DELIVERY_PLAN.md#6-首批确认清单与未授权范围)的最小 REG，并授权 C-04 的三文件实现、正反例/HIR 回归及下一片范围提案。

**本片实现并通过目标 HIR 验证；配置检查器产品仍未实现。** 本片不等于完整 C1a/C1、List、运行器或 Qi 源码级聚合类型完成。

## 1. 实际改动，仅三个共享文件

| 文件 | 实际变化 |
| --- | --- |
| [lyi_hir/src/lib.rs](../../../lianyi编程语言/crates/lyi_hir/src/lib.rs#L12) | 只加入 pub mod schema 和必要空行；移除新增导出后原文件哈希完全一致，旧 Type/Value/Instruction 定义没有改变 |
| [lyi_hir/src/schema.rs](../../../lianyi编程语言/crates/lyi_hir/src/schema.rs) | 新增独立原始声明、已验证 schema、名义类型 ID、九维必传限额、局部错误、迭代图验证和受计量保存 |
| [lyi_hir/tests/config_tool_types.rs](../../../lianyi编程语言/crates/lyi_hir/tests/config_tool_types.rs) | 新增 40 项独立集成测试；没有新依赖、清单或锁修改 |

输入只包含 String、Bool、Int 和 Named 原始引用；struct 字段、enum 变体及载荷原序保存，ID 可以稀疏且前向引用。空 struct/无载荷变体允许，空 enum 拒绝。

Schema::validate 全部成功后才产生保存对象；声明复制后不受调用者修改原始输入影响。SchemaTypeId 的私有 Arc 身份与表内位置共同决定相等，保持 ID 会保活该表；Schema/ID clone 共享同一身份，独立 validate 即使同形也不能互用 ID。declaration 只返回不可变引用。

## 2. 实际执行与结果

[Cargo 结果](../../target/verification/schema-s1a-test-result.json)、[完整日志](../../target/verification/schema-s1a-cargo-test.log)：

| 执行集合 | 通过 | 失败 |
| --- | ---: | ---: |
| 新 schema 集成测试 | 40 | 0 |
| 新 schema 私有溢出/分配尺寸单测 | 3 | 0 |
| 既有 HIR 回归 | 9 | 0 |
| 合计 | **52** | **0** |

实际命令如下；只选择 lyi_hir，使用独立构建目录，不调用游戏或整个 workspace 测试：

~~~powershell
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test --manifest-path 'F:\lianyi编程语言\Cargo.toml' -p lyi_hir --locked --offline --target-dir 'F:\qi语言\target\verification\schema-s1a-build' --color never
~~~

命令退出 0，首次执行约 4.887 秒，包括编译，不是产品性能指标。新 schema 与集成测试两个文件的 [rustfmt --check](../../target/verification/schema-s1a-format-result.json)通过；未格式化旧 lib.rs 全文。没有把其他 crate 或产品验收计入上述数字。

测试覆盖合法/重复声明、字段与变体、ASCII 名称与保留内建名、未知引用的成员位置、同形异实例、直接/间接及混合类型环、共享 DAG、不同声明顺序的最长路径和 256 节点深图。所有九项限额都有显式小配置和接受/拒绝边界，work 另覆盖精确成功额度、长名称及共同前缀对照。私有单测用计数器边界证明 usize/u64 溢出和分配尺寸检查，无巨量实际分配。

## 3. 资源与独立审阅结论

SchemaLimits 不提供 Default，不引入生产 profile 或协议/诊断号码。计数和尺寸运算受检；分配/保存前检查限额与 work，名称逐字节比较、验证中的 ID 搜索、边解析、显式栈及逐项拷贝均在一次 validate 的同一计量中。无递归图遍历；已完成共享子图的最长深度会向父节点累计，不只看当前 DFS 栈。

独立只读审阅未发现阻塞缺陷，重点复核了身份保活/隔离、复制与分配前计量、环/深度缓存及边界测试。此结论限于本片，不是全语言或运行时审计。

限制：

- 验证中的线性搜索及重复检查可能是二次成本，受 max_validation_work 约束，没有声称更好的复杂度。
- 成功后的 type_id 是独立 O(N) 查找，最多扫描该 schema 的声明数，**不累计到 validate 的工作额度**；declaration 为 O(1)。以后在执行路径调用这些 API 时仍需接相应执行计量。
- 限额不控制调用者事先构造 raw、宿主自行 clone/Debug、分配器失败或 OS 总资源；代码不是总内存沙箱。
- 本片无 I/O、取消/deadline 或 VM 接线，不能以 schema 验证成功代替完整 preparation。

## 4. 保持核验与后续范围

[本轮最终记录](../../target/verification/schema-s1a-final-checks.json)核对其他 Qi 源码/fixtures、共享源码/清单/锁、原二进制/备份、黄金及语言/C1/源基线文档保持。旧 40 项产品输入中仅共享 HIR lib.rs 的已授权模块导出发生变化；原身份和原黄金保持历史记录，不刷新基线掩盖这一预期差异。新增的 schema 与测试另记本轮文件身份。

共享原有 .gitignore 编辑和既存未跟踪内容保留。没有创建源码快照、恢复、提交、发布或远程写入，也没有运行或构建游戏。

[下一批模型接线提案](NEXT_MODEL_INTEGRATION.md)列出准确文件和迁移影响；它仍未实施。新 List、系统 API/profile、C1 提前拆分、Value/Instruction、codec、Qi 应用和分发均未因本片自动授权。[34 项产品验收](../../PRACTICAL_TOOL_ACCEPTANCE.md)继续全部未执行，独立机器也未验。

