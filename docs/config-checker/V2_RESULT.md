# V2 实现与实际验证记录

日期：2026-11-13；需求确认 **253 ready**。已完成用户选定的接口/范围冻结、V2实施、旧入口和writer早拒绝验证、指定回归与V3范围提案。准确契约见[V2实施登记](V2_IMPLEMENTATION_REGISTRY.md)。**原Qi工程的--locked命令仍被旧锁拦截**，下文将它与隔离清单下通过的原源码兼容测试分开记录。

## 1. 准确九文件与行为

共享根F:\lianyi编程语言；5既有文件变化、4新增：

| 路径 | 实际交付 |
| --- | --- |
| [bytecode/model.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs) | 私有profile/schema/signatures、完整FunctionSignature、raw构造器、只读accessor、统一legacy gate；旧构造器输出Legacy/None/None |
| [bytecode/lib.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lib.rs) | 导出新接口及同源Type/schema，未加依赖 |
| [bytecode/lowering.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs) | 独立有界新入口、全原HIR结构/注解检查、metadata、CFG压缩与重定位；44项新内部测试；旧入口保持 |
| [bytecode/verifier.rs](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs)（新增） | owned不可变VerifiedProgram、50指令转移、全函数CFG/初始化交集固定点、九项显式限额；1项私有溢出测试 |
| [bytecode/tests/preparation.rs](../../../lianyi编程语言/crates/lyi_bytecode/tests/preparation.rs)（新增） | 34项正反例，含50变体矩阵、5000指令迭代CFG、全部限额和快照隔离 |
| [vm/vm.rs](../../../lianyi编程语言/crates/lyi_vm/src/vm.rs) | 两个内部入口首先调用共享gate，覆盖四方法及free run；其他执行语义保持 |
| [vm/tests/profile_rejection.rs](../../../lianyi编程语言/crates/lyi_vm/tests/profile_rejection.rs)（新增） | 6项矩阵测试，五入口/错误优先/开stdin管道合成child/legacy保持 |
| [build/lib.rs](../../../lianyi编程语言/crates/lyi_build/src/lib.rs) | 创建前统一gate，复用BuildError::BytecodeValidation；合法legacy字节布局保持 |
| [build/tests/schema_rejection.rs](../../../lianyi编程语言/crates/lyi_build/tests/schema_rejection.rs)（新增） | 6项矩阵测试，新目录不创建/sentinel不覆盖/固定61字节旧v10/结构错误保持 |

内存profile为Legacy、Typed、Unsupported(u32)的Rust语义，未分配wire号。BYTECODE_VERSION=1、artifact envelope=10、现有50指令及全部旧opcode不变。RuntimeError新增UnsupportedLegacyProgram并准确描述原因，复用LYI5001；版本不支持保留原variant。未改catalog。

## 2. 实际编译与回归

Cargo使用--locked --offline，构建输出在本项目target/verification/v2-build。只选择bytecode、VM、build与共享CLI编译，测试不选择游戏目标。

| 实际验证 | 结果与证据 |
| --- | --- |
| 三生产lib首轮编译 | exit 0，[记录](../../target/verification/v2-lib-check.json) |
| bytecode/VM/build及共享CLI的全部目标编译 | exit 0，[记录](../../target/verification/v2-check.json) |
| 共享bytecode/VM/build测试 | **179 passed，0 failed**，[JSON](../../target/verification/v2-shared-tests.json)、[日志](../../target/verification/v2-shared-tests.log) |
| 原Qi工程--locked测试命令 | **exit 101，测试未开始**；锁记录不匹配，[JSON](../../target/verification/v2-qi-tests.json)、[日志](../../target/verification/v2-qi-tests.log) |
| 直接引用原源码的隔离Qi清单workspace | **59 passed，0 failed**，[JSON](../../target/verification/v2-qi-isolated-tests.json)、[日志](../../target/verification/v2-qi-isolated-tests.log) |
| 九个Rust文件格式 | rustfmt --check exit 0，[记录](../../target/verification/v2-format.json) |

实际执行的独立测试合计 **238 passed，0 failed**，由共享179和隔离Qi59组成；不能把它说成原工程所有命令均通过。共享179的分组为：build原单元1+新拒绝6；bytecode单元53（原8+新lowerer44+新verifier私测1）+新preparation34+既有schema拒绝11；VM单元12+既有受检值47+执行限额9+新profile拒绝6。本批新增V2测试91项。Qi前端26、CLI33为原源码的既有兼容测试。

## 3. 原锁问题、隔离方法及具体补丁

V1将lyi_vm的lyi_hir从dev提升为正常依赖；共享锁原本包含该dev依赖所以保持可用，原Qi锁将VM作为外部依赖时未记录它。当前原Qi Cargo.lock的lyi_vm依赖列表缺少lyi_hir，原锁身份在本批保护范围中，未改写或刷新。

隔离工程仅在[target/verification/v2-qi-compat](../../target/verification/v2-qi-compat/Cargo.toml)生成三个薄Cargo清单及独立新锁。package name/version/edition与依赖语义保持，lib/bin/test path直接指原文件；未复制任何源码。原代码不使用CARGO_MANIFEST_DIR；include_str按原测试文件解析，CARGO_BIN_EXE_qi由隔离Cargo提供。独立workspace没有游戏包。其测试证明同一源码与新共享依赖的兼容性，不能证明原工作区--locked已恢复。完整方法、清单/锁身份与原锁SHA见[兼容说明](../../target/verification/v2-qi-compatibility-note.json)。

已准备[最小原锁补丁](../../target/verification/v2-qi-lock-update.patch)：只在lyi_vm依赖中增加lyi_hir。git apply --check通过，**没有应用**，也没有声称应用后原命令已验证。此项作为后续明确的工具链修复保留，不扩大本批九文件范围。

## 4. 证明、计费与审阅结论

prepare_program只接受当前版本Typed和完整签名。每个函数从空operand栈、未初始化locals验证；参数/locals/return所有位置都检查归属与Unit规则。结构预扫含未调用函数、死指令索引和常量字节；CFG只按保守边传播，栈精确同型，初始化交集降低时重排；拒绝不可达孤岛、falloff及错误return/Try。成功把同一owned程序封入私有Arc，仅不可变访问；宿主原raw clone后续修改不影响证明。

新lowerer不调用未计量的旧结构/递归流程，显式状态遍历所有原HIR，检查每种kind和注解、声明引用、完整调用和返回，即使return后或未执行分支也检查。随后生成完整metadata，保留同一schema身份，省略纯true循环虚假false边并进行CFG压缩/分支重定位。它返回raw数据，不返回证明。

准备九维与降级七维均显式、无Default；容量、isize表示界、计数及转换先检查，工作/复制/增长/搬移与固定点重复传播累计收费。工作空间按累计请求capacity保守计量，不退款。源输入构造、schema已存内存、宿主Clone/Debug/析构、allocator额外开销及OOM恢复不在该预算里，不是全进程内存或硬超时沙箱。旧legacy gate的扫描也不归新PreparationLimits或原VM指令counter。

独立只读审阅覆盖model/gate、最终verifier及关键矩阵；root完整审阅新lowerer并核对VM gate早于arguments.to_vec、writer gate早于文件创建。阻塞和剩余实质问题均0。正式回归前修复lowerer容量超过isize的检查缺口并补私有测试；V3文稿中InputLine的措辞建议也已闭合。[审阅记录](../../target/verification/v2-review.json)绑定九文件最终身份；没有编译/测试失败后修改生产语义去迎合fixture。

## 5. 保留与下一片

[预检](../../target/verification/v2-preflight.json)记录59个既有输入；[最终核验](../../target/verification/v2-final-checks.json)单列5既有变化和4新增，其他54个源码/清单/锁输入保持，V1四文件原样，六项语言/C1/基线文档、12原产物及10固定证据保持。共享既有.gitignore与其他编辑保留，原基线不刷新；没有游戏运行/构建、源码快照、恢复、提交、发布或远程写入。

[V3准确范围提案](NEXT_CHECKED_EXECUTION_V3.md)推荐八文件受检执行：先补固定容器/scalar-only上下文，再以VerifiedProgram接宿主和现有指令执行；新增聚合指令另片。本轮没有V3源码、聚合执行、List、Qi新语法、系统I/O、配置检查器或新codec/reader。34项产品验收和独立机器仍未执行。
