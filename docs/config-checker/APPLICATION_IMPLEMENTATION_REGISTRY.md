# 应用与配置检查器实施登记

2026-11-13，需求312：用户选择全部四项源码后续，已授权本轮实施List完整链路、通用应用/预检B、真实Qi报告分块及资源实测。原[28路径List登记](LIST_V1_IMPLEMENTATION_REGISTRY.md)继续作为List范围；以下登记必要的应用增量。本轮不修改原语言/业务SPEC、原C0/C1或历史证据。

| owner | 实际修改/新增路径 | 工作 |
| --- | --- | --- |
| schema/HIR | 既有List登记的shared schema.rs/lib.rs | 另增有限SystemOperation和SystemCall表达式；完整身份/子节点验证；旧入口拒绝 |
| bytecode/build | 既有List登记的bytecode lib/model/lowering/verifier与build lib | 显式Application profile、SystemCall指令、独立lower_application_for_preparation入口、全部metadata/栈证明；旧VM/writer早拒绝 |
| Qi frontend | 既有List登记的ast/parser/sema，另修改`crates/qi_frontend/src/lib.rs` | 独立analyze_application入口，同schema系统prelude与app_main策略；旧analyze入口保持 |
| root受控编译增量 | 另修改`crates/qi_frontend/src/lexer.rs`及已登记parser/sema/lib；新增`crates/qi_frontend/tests/application_control.rs` | 独立CompileControl/CompileAbort与analyze_application_controlled，词法扫描/语法和语义节点观察同一control；旧入口不启用hook。bytecode两个独立controlled入口在各meter charge前观察，不改旧结构/费用 |
| root VM | List登记的checked_value/checked_control/checked_vm/lib/vm，新增shared `crates/lyi_vm/src/application.rs`、`crates/lyi_vm/tests/application.rs` | 显式List策略与预算；固定DTO/有限服务、受控应用入口、同schema转换与结果检查、通用split批构造 |
| runner | 新增Qi `crates/qi_app_runner/Cargo.toml`、`src/lib.rs`、`src/main.rs`、`src/local_io.rs`、`tests/application_runner.rs`，必要时单独`src/windows.rs` | 通用授权/参数、精确位置与身份、可信预检记录、读取、临时写入和无覆盖发布；嵌入源码，不含业务算法 |
| Qi业务 | 新增`apps/config-checker/qi.toml`、`apps/config-checker/src/main.qi` | 全部业务参数/规则/输入解析、位置/分类/去重/汇总、JSONL和跨记录分块 |
| 回归/测量 | 新增`verification/config-checker/README.md`、`verification/config-checker/fixtures/`内合成规则/输入、`target/verification/config-checker-*.json`及本轮脚本 | 保存真实命令、报告、计数、失败、边界与未验项 |
| 产品验收 | 新增`crates/qi_app_runner/tests/config_checker.rs` | 直接编译真实Qi业务，正常/规则变化/读取失败/编码/整数/位置/容量实测；复用Qi分块器验证单条JSONL超过64KiB，保存报告及计数 |
| 集成 | Qi `Cargo.lock`，必要时runner额外单元测试/真实Qi业务分模块 | 仅现有本地crate依赖，不新增外部包；最终登记每个实际新增路径 |
| 本地交付 | 新增`dist/config-checker-312/`内exe、合成rules/qcfg、README、演示启动脚本与本轮生成报告 | 仅复制本轮release二进制和合成数据，不复制生产源码；同机空目录运行证据不替代独立机器 |

有限操作名称固定为`SystemOperation::{ReadUtf8,PreflightNewUtf8,StringSplit}`。HIR采用`SystemCall{operation,arguments,result_type}`；Instruction采用`SystemCall{operation,result_type,span}`。参数顺序固定：read为String，preflight为String和本schema List<String>，split为两个String；返回分别固定ReadText/OutputPreflight/List<String>。仅Application profile可以执行系统操作，普通checked执行没有隐含服务。

实现时发现现有逐scalar的char_at会为报告转义/字节测量重复扫描前缀。本轮追加两个通用、无产品语义的应用文本操作：`StringUtf8Length`对应`string_utf8_length(String)->Int`，读取实际UTF-8字节数；`StringSlice`对应`string_slice(String,Int,Int)->String`，以Unicode scalar半开区间切片，负数、反向或越界终止，严格计量扫描/输出复制。沿用同一有限SystemCall及已登记HIR/前端/bytecode/VM路径，无新wire码或额外生产文件；完整metadata与死代码证明覆盖它们。

List操作统一`ListNew{ty}`、`ListLength{ty,value}`、`ListGet{ty,value,index}`、`ListAppend{ty,value,item}`，Instruction均携ty和span。新增显式入口保留旧公开结构必填字段及旧签名，不给旧调用隐含List或系统能力。实施中发现额外真实消费者时先登记后编辑。

通用后端与系统DTO以[唯一系统契约](../../QI_SYSTEM_CONTRACT_DRAFT.md)和[启动预检细则](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)为准。AppLimits先采用显式实验策略，再以实际计数校准；独立机器和未执行Windows竞态不预先记通过。完整codec仍独立保留。
