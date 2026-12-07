# V3a之后：实际产品依赖与下一片

2026-11-13采纳更新：用户选择全部四项并继续，V3b已按需求277与[十九路径登记](V3B_IMPLEMENTATION_REGISTRY.md)实现，结果见[V3B_RESULT](V3B_RESULT.md)。下文266时点的下一片建议保留历史；聚合能力现已完成，后续List/系统I/O/runner/codec等仍需具体范围登记，不能把本片测试作为产品验收。

日期：2026-11-13。本页是范围提案，不授权新增源码，也不改变[产品业务规格](SPEC.md)、原C1登记或34项验收状态。当前实施契约见[V3登记](V3_IMPLEMENTATION_REGISTRY.md)，结果以[V3记录](V3_RESULT.md)为准。

## 1. 当前执行入口能验证的事

V3a以VerifiedProgram执行现有指令，可检查宿主类型、同schema身份、完整调用、固定OptionInt/ResultInt与资源预算。名义值可由宿主构造，再经参数、local、call、return、Pop传递。这证明的是受检执行路径。Qi源码仍不能创建业务struct/enum、读取字段或match，不能因宿主传递Named成功就宣称配置检查器已经能用。

## 2. 建议下一片先接聚合语义

先冻结非递归首阶struct构造/字段读取、enum构造与已证tag的payload读取、match分支、完整求值顺序及每条指令的栈类型/工作费用，再修改。应明确空/单/多成员、相同形状不同schema、错误tag/索引和跨分支初始化的规则。禁止随手补一个绕过verifier的VM helper。最小List、通用Option/Result、系统I/O留在后续各自完整契约中，不自动包含在本片。

| 层 | 实施前需登记的责任与影响 |
| --- | --- |
| HIR | shared crates/lyi_hir/src/lib.rs及对应测试：表达构造、字段、tag/分支与绑定，保持schema实例身份；只有确需schema变化才另列schema.rs |
| Bytecode | shared crates/lyi_bytecode/src/model.rs、lowering.rs、verifier.rs与完整测试：新instruction接受集合、全HIR检查、所有分支转移/初始化、资源维度；导出变化单列lib.rs |
| 新执行 | shared crates/lyi_vm/src/checked_vm.rs、checked_value.rs及测试：只消费准备证明，所有构造/访问用同一ValueContext；若需control新规则另列checked_control.rs |
| 旧消费者 | shared crates/lyi_vm/src/vm.rs及lyi_build/src/lib.rs或相应gate测试：新变体必须早拒绝；即使Typed已被profile挡住，完整匹配与legacy可构造raw的接受集合也须审查 |
| Qi表层 | 本片若包含真实源代码表达，必须逐一列qi_frontend的ast/lexer/parser/sema/lib及测试和具体语法；否则结果必须继续标为共享HIR入口可用 |
| 协议 | 内存指令语义不自动获得wire opcode；新codec/reader、原黄金与C1e/f仍保留，不借聚合片刷新旧黄金 |

上表仅指出候选责任，不能当成确定文件数。先定位owner行、登记实际路径、确认是否合批Qi语法及语法规则，再写新的英文执行约定并实施。已有V3a八文件不是下一片的范围豁免。

## 3. 配置检查器尚余的真实交付链

1. 让Qi能表达产品所需记录/枚举与有界集合，再提供[系统契约](../../QI_SYSTEM_CONTRACT_DRAFT.md)明确的argv、可失败UTF-8读取和新报告延迟发布。每片独立登记完整接受集合和资源策略。
2. 实现通用运行器，传递经过类型验证的参数与能力；不得在Rust写规则解析、去重、范围判断或JSONL业务答案。
3. 在真正的.qi源码实现规则/配置解析、诊断顺序、报告生成和业务退出结果，使用外部合成文件跑[34项产品验收](DELIVERY_PLAN.md)。目前34项仍全部未执行。
4. 候选独立可执行物携带指定来源Qi源码，验证无需相邻开发工程；最后用第二台独立Windows机器或独立干净VM验证。完整C1 codec/reader及消费者验收继续单独完成。

不需要云端、账户或数据库；同机VM测试、原CLI回归和共享执行测试均不能替代产品与独立机器验收。后续证据继续围绕本产品，不使用游戏作为产品可用性的替代证明。
