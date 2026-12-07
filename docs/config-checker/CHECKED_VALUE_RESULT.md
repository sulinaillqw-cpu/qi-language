# V1 独立 CheckedValue：实现与验证记录

日期：2026-11-13；需求确认 **238**。用户选择 V1 四文件实施、预算/形状/身份正反例、VM 回归和原产物保持、V2 后续契约登记。已按[接口登记](CHECKED_VALUE_REGISTRY.md)完成本片，旧 VM 执行和 codec 尚未接入。

## 1. 实际改动

| 唯一源码路径 | 实际行为 |
| --- | --- |
| [checked_value.rs](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs)（新增） | 私有 Arc 节点、可信缓存、显式上下文/十项限额、本地错误、构造/读取/受控复制及三项私有算术测试 |
| [lyi_vm/lib.rs](../../../lianyi编程语言/crates/lyi_vm/src/lib.rs) | 仅新增模块声明及八种 API 导出 |
| [lyi_vm/Cargo.toml](../../../lianyi编程语言/crates/lyi_vm/Cargo.toml) | 既有 HIR path 从 dev-dependency 提升为正常依赖；无新外部包 |
| [checked_values.rs](../../../lianyi编程语言/crates/lyi_vm/tests/checked_values.rs)（新增） | 47 项外部接口正反例 |

String/Bool/Int 标量与 schema struct/enum 聚合独立于旧 Value。聚合严格检查声明种类、字段/载荷顺序和数量、变体与索引、逐项类型及 schema 实例。独立验证所得同形 schema、同一 schema 内同形异 ID，均不能作为预期名义类型混用。没有改 vm.rs、control.rs、bytecode model/指令/lowerer/writer、Qi 源码或锁文件。

每个上下文有显式累计预算且不可 reset/Clone；每次输入都检查精确归属和缓存限额。逻辑指标按每次共享引用出现累计，存储用量只算本上下文新建的节点、直接成员槽和字符串。copy/field/payload 共享不可变节点，消耗引用和 work，不深拷贝。严格上下文不能通过读取较小子字段绕过父值整体限额。

## 2. 实际命令与结果

Cargo 只选择共享 lyi_vm，使用 --locked --offline，输出隔离在 F:\qi语言\target\verification\checked-value-build。没有构建或运行游戏。

~~~text
cargo check --manifest-path F:\lianyi编程语言\Cargo.toml -p lyi_vm --lib --locked --offline --target-dir F:\qi语言\target\verification\checked-value-build
cargo test --manifest-path F:\lianyi编程语言\Cargo.toml -p lyi_vm --locked --offline --target-dir F:\qi语言\target\verification\checked-value-build
~~~

| 验证 | 实际结果 | 证据 |
| --- | --- | --- |
| 正常依赖编译 | exit 0，不依靠 dev-dependency 才可编译 | [check JSON](../../target/verification/checked-value-check.json)、[日志](../../target/verification/checked-value-check.log) |
| 新模块私有算术/容量/计数测试 | 3 passed | [VM suite](../../target/verification/checked-value-tests.json) |
| 新 checked_values 外部接口测试 | 47 passed | [完整日志](../../target/verification/checked-value-tests.log) |
| 既有 VM 单元 | 9 passed | 同一 VM suite |
| 既有 execution_limits | 9 passed | 同一 VM suite |
| 首轮完整 VM suite | **68 passed，0 failed** | 同上；无失败后修生产代码 |
| 审阅后的同 schema 同形异 ID 增强 | 定点重跑 1 passed，0 failed | [增强记录](../../target/verification/checked-value-nominal-test.json)、[日志](../../target/verification/checked-value-nominal-test.log) |
| 三 Rust 文件格式 | rustfmt --check exit 0 | [格式记录](../../target/verification/checked-value-format.json) |

68 是独立测试数；增强的是原有一项测试，因此定点复验不再加成“69 个独立测试”。首次完整通过后，审阅指出原同 schema 异类型案例形状不同；只增强该测试，显式验证两个空 struct 的 kind/metrics 相同、预期 ID 接受、另一 ID 拒绝且四项资源计数不变。生产代码保持。完整 suite 加上最终定点结果共同构成本批证据，不假称增强后再次运行整个 suite。

47 项覆盖：空字符串/空 struct/无载荷 enum、所有构造与访问的种类/数量/类型/索引、UTF-8 字节、foreign 根与嵌套及访问、同形不同名义身份、宿主 Clone 与受控 copy、共享/独立子树的逻辑等价与实际存储区别、所有十项限额及严格导入、父值先检查、注册成功 work 费用、失败计数、深度32/33。三项模块测试不分配巨量内存，覆盖 usize/容量/work/四累计维度溢出。

## 3. 计费、失败与明确边界

成功费用按[登记](CHECKED_VALUE_REGISTRY.md#5-显式策略累计用量与失败提交)：boolean/integer 4，string 5 + UTF-8 字节，aggregate 7 + 3 × 直接成员，copy 4，field/payload 6，variant/标量读取 3。work 不是 CPU 时间。所有复制与分配前完成可恢复检查并预扣费用；四项保存/reference 计数只在成功路径一次提交。失败保留已经执行的 work，用量不超过上限，输入不变，Drop 不返还。

未提供 Default 生产策略。Schema 本身、分配器/Arc 元数据与容量额外开销、OOM 可恢复性、宿主 Clone/观测、释放和新建上下文不属于这份构造预算。最后 Arc 析构可能沿深链进行；本批没有把它计入无上下文的 work，也没有宣称整机内存、硬超时、VM/cancellation/deadline 或 codec 沙箱。

独立只读审阅核对构造/访问、名义身份、缓存合并、十项限额、固定 work、检查在复制/分配前发生和失败原子性；阻塞发现 **0**，上述一项测试建议已落实。详见[审阅记录](../../target/verification/checked-value-review.json)。

## 4. 保留检查与下一片

[预检](../../target/verification/checked-value-preflight.json)记录 57 个既有源码/清单/锁输入，仅两个既有路径获准变化，另增两个已登记文件；其余 **55** 个输入保持。历史源基线不刷新，不以本批变化覆盖旧证据。[最终核验](../../target/verification/checked-value-final-checks.json)记录四文件身份、六项原语言/C1/基线文档、12 项原产物和10项固定证据的保持，以及需求/英文门禁、格式和本地链接结果。共享既有 .gitignore 及其他工作保留，不制作源码快照、恢复、提交、发布或远程写入。

[V2 候选契约](V2_PREPARATION_REGISTRY.md)已列元数据、owned 不可变证明、全部50指令转移、全函数 CFG/初始化、准备及新 lowerer 预算、旧五入口/writer 提前拒绝和准确候选路径；**本轮只写文稿，V2 源码未实施**。内存 profile 数字、协议号、诊断号和生产限额没有分配。

本片不包含 Unit、OptionInt/ResultInt 的新受检表示、List、新聚合指令、受检执行、Qi 新语法、系统 I/O 或配置检查器业务。34 项产品验收和独立机器验收仍未执行。完整 C1 codec/reader/消费者验收保持为后续工作。
