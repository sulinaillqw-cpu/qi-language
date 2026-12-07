# PT15/26/27后续实施登记

用户本轮`1.2.3.4`明确选择上一条四项；同会话需求367确认ready，英文简报先校验后实施。原SPEC、原PT表及所有历史结果保持，新建状态快照。本轮不打包、不执行独立机、不构建或运行游戏。

| owner | 文件 | 范围 |
| --- | --- | --- |
| root输出出口 | `crates/qi_app_runner/src/main.rs`、`src/lib.rs`，必要时`src/local_io.rs` | 结构化区分输出创建/写出/发布故障与其它runner故障，前者出口2；保留原根因、清理、发布状态；已发布的终端失败保持70；不对所有Application错误粗暴改2 |
| root原验收更新 | `crates/qi_app_runner/tests/failure_acceptance.rs`、`tests/artifact_cli.rs` | 输出ACL拒绝/不存在base最终错误提示的出口期望随正式修复更新；工件错误和已Published终端错误仍70；新证据前缀，保留旧364文件 |
| 规则worker | 新`crates/qi_app_runner/tests/config_checker_rules_rejection.rs` | PT15实际Qi全部规则拒绝类别/有效对照，固定精确预期、单规则read与业务输入零读取、无报告、原文件保持 |
| 边界worker | 新`crates/qi_app_runner/tests/config_checker_policy_edges.rs` | PT26/27七组N−1/N/N+1，各自隔离64文件、64KiB单文件、1MiB总输入、128规则、4096scalar行、1000诊断、1MiB报告；真实业务与通用packer/host测试分开标注；昂贵案例release验证 |
| root Qi修复 | `apps/config-checker/src/main.qi`仅必要时 | 只修上述测试证实的已采纳语义/限制缺陷，不提高上限、不引入业务兜底、不重定义规范；worker报告owner行后由root改，避免并发冲突 |
| root独立目标说明 | 新`docs/config-checker/INDEPENDENT_WINDOWS_MINIMUM.md` | 最少目标身份/连接入口或现成VM路径/测试目录信息；已有329-r2包及可信哈希复用，不再次广泛发现或要求秘密值 |
| root结果与元数据 | 新`docs/config-checker/CONTINUATION_PT15_27_RESULTS.md`、`ACCEPTANCE_STATUS_PT15_27.md`；`target/verification/continuation-pt15-27-*` | 新基线、测试失败/修复/成功、资源可达性、独立信息清单、哈希审计；新构建`target/verification/continuation-pt15-27-build`，旧目标不重建；建设日志仅追加并核验旧字节前缀 |

上限均来自已采纳规范：64个输入，单文件65536B，总输入1048576B，128条规则，4096 Unicode scalar逻辑行，1000诊断，报告1048576 UTF-8字节。原始参数/来源/VM/host限制不顺便调整；不能用旁路提高限制来宣称正常CLI触达。若正常业务无法触达某容量，记录实际约束和数学界限，不能悄悄改变要求或把packer测试算正常CLI。

worker共用工作树，不回退他人改动，独占登记文件；root调度Cargo。禁止源码快照/复制/恢复、reset/stash、外部新依赖、远程写、提交/部署/发布；旧golden、原exe、312/329/329-r2/364及失败记录保留。仅自有合成夹具允许ACL修改并严格恢复原DACL字节/其余控制位，OS自动继承元数据差异必须记录。

实际实施补充：规则矩阵另含规则文件字节/行scalar两个域±1，共76案；产品边界21坐标加两个报告checkpoint回归，共23案。为核对真实软件出口，使用最终release对同一99个合成案例另启CLI；脚本只复制合成输入，不复制源码。保留旧364 exe在三组报告夹具的实际复现。新脚本及目录仍使用本轮`continuation-pt15-27-*`前缀；不运行旧finalizer或覆盖旧证据。报告修复由根在登记的main.qi内完成，精确partial checkpoint替代过量固定预留，各限额保持。
