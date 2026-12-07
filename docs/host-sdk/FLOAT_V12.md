# Float、v12与Application服务

2026-11-14。需求379共享实现范围。

## 数值契约

`lyi_stdlib::FiniteFloat` 以私有u64保存IEEE-754 binary64位模式，HIR与bytecode reexport同一类型。new、from_bits、parse拒绝NaN与正负无穷。get返回f64，to_bits返回原始位模式。

Eq、Ord与Hash采用一致的数值关系。+0.0与-0.0相等，排序相等，Hash将两者归一化。to_bits及v12常量编码保留原位模式。

加减乘除与取负返回受检finite结果。除正负零返回DivisionByZero，结果溢出为非有限时返回NonFinite。合法subnormal及underflow得到的finite零遵循IEEE计算结果。

int_to_float为显式最近舍入转换，大整数可能按IEEE规则舍入。float_to_int向零截断，进入转换前检查[-2^63,2^63)范围。float_from_string解析标准浮点文本并要求finite，float_to_string生成可往返文本，整数外观数值附加.0并保留-0.0。

失败保存 FloatError 与来源span。共享VM对应 RuntimeError::FloatingPoint，诊断码为LYI5026。普通VM与checked VM复用相同纯数值实现。

## 公共类型与执行

- Type::Float，RawType::Float及RawListElement::Float进入现有schema身份和List体系。
- TypedExprKind::Float保存FiniteFloat，TypedExpr::float构造对应表达式。
- UnaryOperator::FloatNegate与10种Float二元算术/比较operator具有明确operand/result类型。
- StdlibFunction追加FloatFromString、FloatToString、IntToFloat、FloatToInt。
- 普通Value与受检Payload保存FiniteFloat。ValueContext::float/as_float使用既有节点、work、引用和类型检查。
- lowering与verifier同时覆盖常量、局部变量、参数、返回、聚合成员、List元素及打印。

checked格式化预收384字节临时workspace与对应work，之后按实际字符串和stdout长度执行原有额度检查。解析按输入字节记账。数值操作复用指令/值构造工作计量。

## 制品兼容

内部BytecodeProgram版本仍为1。文件制品新增LATEST_ARTIFACT_FORMAT_VERSION=12，与旧v10/v11信封版本分别识别。

| 入口 | 契约 |
| --- | --- |
| write_artifact | 历史v10写入，创建文件前拒绝新Float指令 |
| encode_artifact、write_new_artifact | 保持v11，拒绝新类型与新系统operation |
| encode_latest_artifact、write_latest_artifact | 显式v12入口，参数形状与对应v11入口一致 |
| decode_artifact | 按头版本分别读取v10、v11、v12并返回验证结果 |

v12类型引用tag8表示Float。新增opcode按如下顺序分配62至77。

1. ConstFloat、FloatNeg、FloatMultiply、FloatDivide。
2. FloatAdd、FloatSubtract、FloatLess、FloatLessOrEqual。
3. FloatGreater、FloatGreaterOrEqual、FloatEqual、FloatNotEqual。
4. FloatFromString、FloatToString、IntToFloat、FloatToInt。

ConstFloat保存8字节little-endian IEEE位模式。解码立即验证finite。v11遇新tag/opcode保持拒绝。v11编码检查覆盖unused schema、List、signature、常量与指令，未修改历史golden文件。

## Application服务

SystemOperation新增NowMillis、JsonGet、HttpGet、DbQuery，沿用SystemCall opcode61，在v12中使用service tag5至8。v10/v11写入路径拒绝这些operation。

AppServices新增带默认Unsupported结果的方法，已有服务实现继续编译。新Gateway返回SysTimeResult、SysJsonResult、SysHttpResult、SysDbResult。完整签名见APPLICATION_EXTENSIONS.md。

仅在新operation验证路径查找并核验扩展6类型。仅旧operation的旧schema沿用原有绑定，旧制品中的同名用户类型保持原判据。

AppControl::bind_execution向宿主SDK适配器绑定原token和deadline。新增服务复用AppIoContext的metadata_ops、read_bytes、work及request_bytes计量，AppLimits字段形状保持。SDK ServiceLimits再约束JSON节点/深度、HTTP正文/响应头、SQL行/单元/进度work。

SDK Program::compile_application/run_application提供完整入口。HostServices保留文件backend，显式注册数据库及HTTP origin。libraries/qi_std/examples/services.qi真实调用4种服务，集成测试使用loopback HTTP和SQLite。

## 调试观察

run_checked_function_with_observer接收ExecutionObserver。DebugState只读暴露span、schema、limits与frame参数/locals引用。回调发生在pc推进与指令计数前。frames按root至current顺序提供，当前frame.pc对应待执行指令。

旧执行入口透传None。观察器自身的值读取使用独立ValueContext预算。回调前后观察原token/deadline，DebugAction::Cancel终止为现有Cancelled错误。

## 回归范围

新增回归覆盖finite及±0、转换边界、普通/checked VM运算对照、动态错误位置与资源预算、v12 bit往返、畸形NaN常量、v11 unused Float schema/List拒绝，以及观察器PC/local和取消记账。最终执行结果由集成测试日志记录。

共享七包完整测试已在target/verification/maturity-shared-all-tests-third.log记录471项通过，0 ignored，无编译warning或测试错误。历史v10/v11回归与本轮新增Float、v12和observer测试均包含在该批次。
