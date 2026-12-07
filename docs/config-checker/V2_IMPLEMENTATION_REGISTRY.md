# V2 实施登记：元数据、完整 preparation 与旧路径拒绝

日期：2026-11-13；需求确认 **253 ready**，用户选择紧邻四项，明确授权冻结后实施 V2、早拒绝验证、指定回归与 V3 范围提案。本文采纳[V2候选](V2_PREPARATION_REGISTRY.md)的50指令转移、Unit仅return、严格Return/ReturnValue、Try前缀、全函数CFG、初始化交集及不可达拒绝策略。内存profile用Rust枚举语义，不分配新wire数值，现有BYTECODE_VERSION与artifact版本均保持。

## 1. 唯一九文件与所有权

共享根 F:\lianyi编程语言：root拥有bytecode/src/model.rs与src/lib.rs；验证owner拥有新增bytecode/src/verifier.rs与tests/preparation.rs；降级owner仅拥有bytecode/src/lowering.rs，测试放该文件内部；兼容owner拥有vm/src/vm.rs、新增vm/tests/profile_rejection.rs、build/src/lib.rs、新增build/tests/schema_rejection.rs。路径中的bytecode/vm/build均指crates/lyi_bytecode、lyi_vm、lyi_build。

共5个既有文件、4个新文件。HIR、V1四文件、control.rs、指令变体、所有清单/锁与Qi源码保持；不扩展codec/reader或执行入口，不改根语言SPEC和原C1契约。通过bytecode重导出既有Type及schema模块供build测试，不改build依赖。59个既有输入中其余54个保持，历史证据不刷新。没有游戏构建/运行、源码快照、恢复、提交、发布、hooks或远程写入。

## 2. 原始模型和共同legacy gate

~~~rust
enum BytecodeProfile { Legacy, Typed, Unsupported(u32) }
struct FunctionSignature {
    pub parameter_types: Vec<Type>,
    pub return_type: Type,
    pub local_types: Vec<Type>,
}
FunctionSignature::new(parameter_types: Vec<Type>, return_type: Type, local_types: Vec<Type>)
BytecodeProgram::with_metadata(version: u16, entry: FunctionId,
    functions: Vec<BytecodeFunction>, profile: BytecodeProfile,
    schema: Option<Schema>, signatures: Option<Vec<FunctionSignature>>) -> Self
BytecodeProgram::typed(entry: FunctionId, functions: Vec<BytecodeFunction>,
    schema: Option<Schema>, signatures: Vec<FunctionSignature>) -> Self
BytecodeProgram::profile() -> BytecodeProfile
BytecodeProgram::schema() -> Option<&Schema>
BytecodeProgram::signatures() -> Option<&[FunctionSignature]>
check_legacy_program(&BytecodeProgram) -> Result<(), LegacyProgramError>
~~~

保留旧new/with_version签名及BytecodeFunction形状。profile/schema/signatures为私有字段；raw仍允许无效metadata组合，不能代替准备证明。Type与schema重导出保持同源身份。FunctionSignature可Clone/Eq；profile和LegacyProgramError是浅Copy/Eq/Debug；profile不实现Default。新增私有字段对未知外部struct literal的源码影响单列，不承诺未知Rust消费者兼容。

LegacyProgramError为UnsupportedVersion { found: u16 }、UnsupportedProfile { found: BytecodeProfile }、SchemaPresent、SignaturesPresent、FunctionIndexOverflow、UnsupportedInstruction { function: FunctionId, instruction: usize }。依次检查版本、profile恰为Legacy、schema=None、signatures=None，然后穷尽现有50变体的legacy接受集合；不调用完整validate替换旧运行错误。此形状检查不等同于受PreparationLimits约束的验证，不扩充既有ExecutionLimits。

## 3. Preparation API、错误与预算

~~~rust
prepare_program(program: BytecodeProgram, limits: &PreparationLimits)
    -> Result<VerifiedProgram, PreparationError>
VerifiedProgram::program() -> &BytecodeProgram
VerifiedProgram::usage() -> PreparationUsage
~~~

只接受当前内存版本、Typed及完整类型表；Legacy/Unsupported不推断签名。VerifiedProgram持有私有Arc<BytecodeProgram>及成功用量，公开只读访问，没有未验证构造或mut；Clone仅宿主O(1)共享，Debug浅摘要。owned输入移动入快照，不先无界深clone。schema Some允许空表，Named必须精确属于同一实例。所有签名、参数、locals和return都逐项检查；入口存在且arity0；Unit不能作值槽。

PreparationLimits无Default，字段如下：usize max_functions、max_instructions、max_type_slots、max_stack_depth、max_pending_nodes、max_input_text_bytes；u64 max_saved_state_slots、max_workspace_bytes、max_work。type_slots累计全部参数+局部+每函数一个return；input_text_bytes累计所有函数名和ConstString UTF-8字节，含最终被拒的不可达指令。PreparationLimitKind对应Functions/Instructions/TypeSlots/StackDepth/PendingNodes/InputTextBytes/SavedStateSlots/WorkspaceBytes/Work。

PreparationUsage至少公开work、workspace_bytes、saved_state_slots的u64累计量和usize peak_pending_nodes。saved_state_slots累计所有新owned operand/local-init槽，包括保存状态、scratch clone和push，不随Drop返还。workspace_bytes保守累计工作缓冲请求的capacity字节；增长按新capacity收费，旧len搬移计work，不返还释放；计入状态头、queued、pending和proof节点等本调用新增结构。checked长度/size乘积/总和/转换先于增长及复制；栈深与pending逐次检查，重复处理/比较/交集扫描/类型句柄复制均扣work。具体单元费用在实现辅助函数明确并由边界测试固定，不将work称CPU时间。

每调用独立预算；错误不返还部分证明或产生程序I/O。宿主输入构造/clone、schema已有存储/释放、allocator额外开销及OOM恢复不在本次预算内。fresh调用或任意新上下文不是全局资源沙箱。

PreparationError为浅Copy结构，pub kind、function:Option<FunctionId>、instruction:Option<usize>、span:Option<Span>。Kind为UnsupportedProfile、UnsupportedVersion、MissingSignatures、SignatureCountMismatch、ParameterCountMismatch、LocalCountMismatch、MissingSchema、ForeignSchema、UnitValueSlot、InvalidEntry、InvalidEntryArity、EmptyFunction、InvalidParameter、InvalidLocal、InvalidBranchTarget、InvalidCallTarget、InvalidCallArity、StackUnderflow、OperandTypeMismatch、StackMergeMismatch、UninitializedLocal、InvalidReturn、InvalidTryReturn、Fallthrough、UnreachableInstruction、LimitExceeded { kind: PreparationLimitKind }、ArithmeticOverflow。错误不复制Type/String或原始常量。

## 4. 独立新lowerer

~~~rust
lower_typed_program_for_preparation(&TypedProgram, &TypedLoweringOptions)
    -> Result<BytecodeProgram, BytecodeLoweringError>
~~~

TypedLoweringOptions无Default：usize max_functions、max_instructions、max_type_slots、max_text_bytes、max_pending_nodes；u64 max_workspace_bytes、max_work。max_instructions和max_text_bytes约束prune前临时输出；text包括复制出的函数名及ConstString，type_slots包含参数+locals+return。原HIR所有声明和表达式仍检查，名称查找、字节比较、读取/克隆与CFG重定位计work；不靠删除dead HIR跳过注解。错误新增局部typed类别，区分注解/引用错误、限额及checked溢出；既有BytecodeLoweringError分支和旧入口顺序保持，不占诊断号。

新错误为BytecodeLoweringError::Typed { kind: TypedLoweringErrorKind, function: Option<HirFunctionId>, span: Option<Span> }；Kind包含InvalidStructure { error: TypedProgramValidationError }、TypeBinding { error: TypeBindingError }、DuplicateParameter、DuplicateLocal、UnitValueSlot、InvalidEntryArity、InvalidModuleExport、UnknownParameter、UnknownLocal、UnknownCallTarget、InvalidCallArity、OperandTypeMismatch、AnnotationMismatch、InvalidReturn、InvalidTryContainer、InvalidTryReturn、BreakOutsideLoop、ContinueOutsideLoop、Fallthrough、LimitExceeded { kind: TypedLoweringLimitKind }、ArithmeticOverflow。LimitKind为Functions/Instructions/TypeSlots/TextBytes/PendingNodes/WorkspaceBytes/Work。不把原始常量或Type拷入错误，保留既有结构/绑定错误的浅位置。

验证及生成用显式有界工作状态，不调用旧未计量递归helper再冒充全路径有界。验证literal自然类型、声明引用、完整调用、builtin/stdlib、unary/binary/Try与annotation一致，覆盖return后、两分支和未调用函数。保留Schema clone身份。新入口独立生成无不可达指令的Typed raw并正确重定位；纯Bool(true)循环可不发虚假false边，其他条件须保留两边，非Unit可达fallthrough报错。最终仍须prepare，lowerer返回值不是证明。

## 5. 旧入口错误与无副作用

两个VM内部入口第一阶段调用共同gate，早于name查询错误分配、宿主arguments.to_vec、建帧和I/O。UnsupportedVersion映射原RuntimeError::UnsupportedBytecodeVersion；其他映射新增UnsupportedLegacyProgram { error: LegacyProgramError }，code复用LYI5001但Display准确描述profile/metadata原因。原span策略保持，未新增catalog号。四public方法及free run均覆盖。

writer首阶段gate，失败复用BuildError::BytecodeValidation { detail }，保持合法legacy的path.exists/validate/写出流程及字节。负例使用合成路径，证明不新建目录/文件、不覆盖sentinel。InputLine负例可用当前测试exe合成子进程、保持stdin管道打开与有界等待，异常只终止该child。参数复制前拒绝以源码位置审阅证明，不把只看错误返回称为观测到clone。

## 6. 验证与交付边界

在独立target/verification/v2-build只选择bytecode、VM、build及Qi frontend/CLI指定suite，--locked --offline；不选择游戏目标。覆盖全部50转移、metadata所有位置、full CFG/循环固定点/初始化交集、下溢/错类型/return/Try/falloff/不可达、所有限额与checked溢出、owned证明隔离、lowerer所有原HIR注解及临时输出限额、旧五入口和writer统一早拒绝及合法legacy回归。

最后核对九文件、其余54输入、V1原样、六项受保护文档、12原产物、10固定证据、历史源基线、需求/英文门禁、格式和文档链接。结果另记V2_RESULT.md；V3只列准确范围，34产品验收和独立机器继续未执行。V2不包含聚合执行、聚合指令、List、Qi新语法、系统API、配置检查器业务或codec。

### 原Qi锁与隔离兼容验证

真实原工程Qi --locked命令被Cargo拒绝，尚未运行测试：原Qi Cargo.lock未记录V1已提升的lyi_vm正常HIR依赖。本批不将范围扩到该原锁。保留失败日志，在target/verification/v2-qi-compat仅生成薄验证清单和它自己的新锁；两个包保留原name/version/edition/dependency语义，lib/bin/test的path直接指原源码，include_str仍相对原文件，不复制源码或刷新原锁。原代码未使用CARGO_MANIFEST_DIR；CLI的CARGO_BIN_EXE_qi由隔离Cargo正常提供。用隔离workspace执行同一26+33兼容测试，另记实际结果，不能声称原工程--locked已修复。此验证工程不含游戏目标，依赖解析/编译的差异及原锁问题在结果报告中显式保留。
