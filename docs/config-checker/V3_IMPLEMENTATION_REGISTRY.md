# V3a 受检执行实施登记

日期：2026-11-13。用户选择全部四项；本地需求266、英文执行约定检查均ready。[前置提案](NEXT_CHECKED_EXECUTION_V3.md)在本轮按下列接口落实。范围为共享VM八文件及Qi Cargo.lock单行，共九路径；准确清单和执行前63项哈希见[预检记录](../../target/verification/v3-preflight.json)。其余59项源码/清单输入保持。旧vm/control、HIR、bytecode、stdlib、依赖清单与共享锁不改。

## 值接口

保留ValueContext::new；新增scalar_only(ValueLimits)。固定OptionInt存Option<i64>，ResultInt存Result<i64, 私有message与origin>，不含子CheckedValue。新增kind OptionInt、ResultInt，公开option_int、result_ok_int、result_err_int与as_option_int、as_result_int。构造均返回Result<CheckedValue,ValueError>；as_result_int借用message，返回Result<Result<i64,(&str,Span)>,ValueError>。validate_type(&mut self,&CheckedValue,&Type)返回Result<(),ValueError>，先检查身份和五项缓存逻辑策略，再核对期望名义身份与精确类型；不复制/构造/扫描。新增MissingSchema、ExpectedTypeMismatch两个本地错误。无schema的名义操作MissingSchema；不同实例ForeignSchema；Unit不可成为值。

固定值指标均节点1、槽0、深度1；Err消息计入logical_string_bytes、largest_string_bytes与stored_string_bytes。固定Some/None/Ok构造成功费用4；Err为5+UTF8字节；读3；validate_type成功3。既有47项与V1费用不变。宿主全部逐项validate_type成功后，engine统一预检reference_copies+argc和value work+4*argc，早于首个copy。

## 执行公开接口

run_checked(&VerifiedProgram,&CheckedExecutionLimits)及run_checked_function(&VerifiedProgram,FunctionId,&[CheckedValue],&CheckedExecutionLimits)，均返回Result<CheckedExecution,CheckedRuntimeError>。CheckedExecution字段为stdout:String、return_value:Option<CheckedValue>、instructions_executed:u64、value_usage:ValueUsage、execution_usage:CheckedExecutionUsage。Unit返回None。无raw入口，不擦metadata，不转旧VM。

CheckedExecutionLimits无Default：execution:ExecutionLimits、values:ValueLimits、max_call_depth:usize、max_operand_slots:usize、max_frame_slots:usize、max_workspace_bytes:u64、max_work:u64。operand及frame slots均为同时存活的所有帧总量；frame slots为params+locals。旧ExecutionLimits形状不变。workspace为VM请求容量字节累计，不退款；allocator隐性多分配、host构造/clone、schema与最终销毁在界外。

CheckedExecutionUsage字段：instructions:u64、work:u64、workspace_bytes:u64、peak_operand_slots:usize、peak_frames:usize、peak_frame_slots:usize、stdout_bytes:usize。新错误含kind、span:Option<Span>及execution_usage/value_usage失败快照，不返回部分stdout或返回值。

CheckedRuntimeErrorKind：InvalidFunction{function:FunctionId}、HostArity{expected:usize,actual:usize}、HostType{index:usize,error:ValueError}、Value{error:ValueError}、LimitExceeded{kind:CheckedExecutionLimitKind}、ArithmeticOverflow、Cancelled、DeadlineExceeded、InputDisabled、Runtime(RuntimeError)、InvalidVerifiedState。code仅Runtime返回原code，其余None，不分配全局新编号。LimitKind为Instructions、CallDepth、OperandSlots、FrameSlots、WorkspaceBytes、Work、StdoutBytes、StringBytes。

## 内部control接口及顺序

CheckedFailure含kind/span；new(kind,Option<Span>)、value(ValueError,Option<Span>)、runtime(RuntimeError)。外层入口捕获失败，以最终control与ValueContext用量组装公开错误。CheckedControl::new(&limits)、usage()、checkpoint(Option<Span>)、before_instruction(Span)、charge_work(u64,Option<Span>)、workspace<T>(usize,Option<Span>)、reserve<T>(&mut Vec<T>,usize,Option<Span>)、reserve_string(&mut String,usize,Option<Span>)、check_string_len(usize,Option<Span>)、check_stdout_len(usize,Option<Span>)、record_stdout(usize)、ensure_frame(usize,usize,Option<Span>)、record_frame(usize,usize)、ensure_operands(usize,Option<Span>)、record_operands(usize)。ensure/check不更新峰值；record在实际提交后调用。workspace/reserve预检checked arithmetic与isize界、work、累计容量再申请；增长费用覆盖旧元素搬移。before_instruction先cancel/deadline，再预检指令与work1，成功后两计数增加。失败费用不新增，但已完成费用保留。

先确认函数与完整签名，再逐项有计量validate_type；整批引用和值work预检、帧/槽/容量预检后才复制或建帧。无效后项与任何预检失败都要求reference_copies=0、peak_frames=0、instructions=0。context跨调用共用，不重置；schema元数据克隆前计VM work1。调用、栈移动可move句柄；实际复制必须ctx.copy。

文本操作先预付保守扫描上界和临时容量，再进入stdlib或迭代。contains可用checked (haystack字节+1)*(needle字节+1)；equals两长相加；len/parse按字节；char_at覆盖错误重扫；拼接/编辑/输出同时预检结果大小、复制和增长。数字/字符格式化用定长栈缓冲或先计临时容量。所有限额为协作式，不承诺OS硬抢占。InputLine始终InputDisabled且不触碰stdin。Try失败返回原容器并丢弃本帧前缀；Err origin保持。保留StringWithCharAt旧surrogate错误映射。

## 所有权及验收

value所有者只改checked_value.rs与checked_values.rs；engine所有者只新增checked_vm.rs；test所有者只新增三份执行测试；root只新增checked_control.rs、改lib导出与Qi锁单行并写证据。全体保留他人编辑。旧47项保留，覆盖全部50指令、宿主拒绝顺序、跨帧累计、工作/容量边界、cancel/deadline、原Qi锁定离线59项及共享回归。失败日志保留。完整结果另写V3_RESULT。

本片无聚合新指令、Qi新语法、codec/reader或配置检查器业务；[34项产品验收](DELIVERY_PLAN.md)仍全部未执行。不得用Typed宿主传递或V3 core通过代替产品验收。
