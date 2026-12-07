# 后续329实施登记

用户本次`1.2.3.4`明确选择上一轮全部四项。需求账本329已确认ready，当前英文执行简报已通过校验；不再重复请求同一授权。本轮源码/测试及本地交付范围如下，先登记后实施。

| owner | 路径 | 范围 |
| --- | --- | --- |
| 新codec | shared `crates/lyi_build/src/codec.rs`（新增）、`src/lib.rs`（exports）、`tests/codec.rs`（新增） | 工件读写归现有build包，复用既有bytecode/diagnostics依赖；独立v11闭合格式，全部现有类型/指令及Typed/Application元数据，有限解码/编码/重新验证、同schema重新绑定；旧常量/旧v10 writer不变 |
| root旧兼容 | shared `crates/lyi_build/src/legacy_codec.rs`、`tests/legacy_codec.rs`（新增），必要时已登记lib声明 | 读取v10严格布局，恢复保守类型约束并重新准备；不把结构解析当已验证执行 |
| 受控准备桥 | shared `crates/lyi_bytecode/src/verifier.rs`及`src/lib.rs` | 新增独立`prepare_program_controlled`沿用既有Typed验证器与费用，不改旧入口；供新codec与legacy恢复全过程观察同一control |
| 新wire文档 | `docs/config-checker/BYTECODE_CODEC_V11.md`（新增） | 新格式11与现实际model1；保留v10已采纳布局与黄金，不修改原C1 |
| 业务语义 | `crates/qi_app_runner/tests/config_checker_semantics.rs`（新增）、`verification/config-checker/fixtures/semantics/`合成文件、`fixtures/SEMANTIC_MATRIX.md`（新增） | 实际Qi的PT04–13完整矩阵和精确分类/位置/计数；仅发现真实bug时修已登记`apps/config-checker/src/main.qi`，提前定位并保留旧黄金 |
| Windows竞态 | `crates/qi_app_runner/src/local_io.rs`、必要时`windows.rs`、`lib.rs`；新`src/publication_races.rs` | 私有cfg(test,windows)有限同步钩子、真实OS交错；目录替换、抢先目标、门限两侧取消及清理事实，不把人工Unknown当OS不确定结果 |
| root应用codec集成 | `crates/qi_app_runner/tests/application_codec.rs`（新增） | 真实Qi编译→编码→解码→准备→执行与源链路对照；坏工件不执行、不触碰业务文件 |
| 本地集成依赖 | Qi `crates/qi_app_runner/Cargo.toml`、`Cargo.lock` | 仅test的现有本地`lyi_build`依赖，无新增外部包/版本变动 |
| root本地验收包 | `verification/config-checker/package-independent.ps1`、`verification/config-checker/independent-check.ps1`、`INDEPENDENT_ACCEPTANCE.md`（新增）；新`dist/config-checker-329/`及zip | 只打包本轮exe及合成数据/期望/脚本，不复制生产源码；哈希、平台/依赖、机房标识和PT31/32/34清单；本机演练不冒充独立机器 |
| 验收包r2修复 | 同三新增交付脚本/说明；新增`dist/config-checker-329-r2/`、`.zip`、`.zip.sha256`及`.package.json` | 初包打包成功但PS5.1实际启动脚本默认PackageRoot为空，尚未运行产品进程；保留原329目录/zip/失败证据，不覆盖初包。修复脚本默认路径后以显式新revision完整重演，产品exe/86条源码库存/构建收据保持同一身份 |
| root证据 | `docs/config-checker/CONTINUATION_329_RESULTS.md`、`target/verification/continuation-four-*`与本轮脚本/日志/报告 | 新基线哈希、失败/修复/成功、来源/资源/兼容与未验；此前证据及交付312不覆盖 |

v11登记：保留32B前缀和四个24B目录项（总128B），Functions段新增4B profile（首字节profile，三零保留）；Types段以12B前缀保存schema_present、三零保留、Named/List各自数量，区分None与Some(empty)，其后支持Named和closed List，List TypeRef标签7+u32 index；Named指令52–56、List57–60、SystemCall61（有限service标签0–4、结果TypeRef、span）。唯一unknown span为SourceId=u32::MAX且start=end=0，来源表禁止使用该ID，不伪造隐式prelude来源。新格式版本11/model1在独立API中显式声明，不改变旧BYTECODE_VERSION=1或ARTIFACT_FORMAT_VERSION=10，不为新指令追加旧v10 opcode。

显式新codec预算覆盖原始字节、目录/记录计数、字符串总量、类型/指令/函数/局部/参数、递归与pending、工作及累计请求容量，并在创建owned数据前检查。decode结果继续通过现受检准备，wire编号只作稳定局部引用，不能序列化内存身份。

所有owner共用工作树，保留他人改动；Cargo显式选包、互斥协调，隔离输出到`target/verification/continuation-329-build`。不构建或运行游戏，不做源码快照/恢复/reset/stash/提交/发布/远程写，不新增外部依赖，不改原SPEC、C0/C1、业务SPEC、旧黄金、原exe及历史证据。
