# 后续329：真实软件与字节码验收结果

2026-11-14。用户选择的四项本地工作已按[实施登记](CONTINUATION_329_REGISTRY.md)完成：独立验收包、PT-04～13语义矩阵、Windows发布竞态、完整List/Application编解码及v10读取兼容。独立机器的执行仍需真实环境，不能由本机演练替代。

## 最终源码与回归

| 范围 | 实测结果 | 日志 |
| --- | --- | --- |
| shared七包，显式包名，`test --locked --all-targets` | 464 passed，0 failed，0 ignored，0 warnings | [最终共享回归](../../target/verification/continuation-four-shared-final-known-spans-tests.log) |
| Qi frontend/CLI/runner三个包，显式包名，`test --locked --all-targets` | 136 passed，0 failed，2个release边界ignored，0 warnings | [最终Qi回归](../../target/verification/continuation-four-qi-final-tests.log) |
| runner产品测试，`test --release --locked -p qi_app_runner --test config_checker -- --include-ignored --nocapture --test-threads=1` | 5 passed，0 failed，包含前述两个边界，0 warnings | [release边界](../../target/verification/continuation-four-release-boundaries.log) |

合并去重为 **602项通过**；release重复的三个正常产品测试只计一次。交付脚本的进程案例另列，不把预期业务失败退出计作测试失败。没有构建或运行游戏，没有新外部依赖。

原98个输入中精确修改8个：shared build导出、bytecode导出/controlled准备桥；Qi lock、runner manifest、lib、local_io、windows。新增7个Rust文件：两份codec实现、两份codec测试、发布竞态、业务语义及真实应用codec集成。业务[main.qi](../../apps/config-checker/src/main.qi)未修改；规则及报告仍由真实Qi生成，没有宿主业务替代。

[最终源码审核](../../target/verification/continuation-four-source-audit-current.json)核对24份保护文档、28份历史引用、10份旧黄金/基线、12份旧产物均未变，旧312 exe的SHA256仍为`4677F5888625E8826C85B01145F6532A2706481E0900795247D25833EA645196`。变更Rust格式检查通过。与本轮构建相关的86份源码、测试及manifest/lock仅保存路径及SHA256，不保存源码快照。

交付物绑定[构建当时库存](../../target/verification/continuation-four-source-hashes.json)及其原收据，保持不改；构建后仅在`lyi_build/tests/codec.rs`追加已知来源span往返测试，未改生产源码、manifest或最终exe。[最终当前库存](../../target/verification/continuation-four-source-hashes-current.json)与构建库存仅此一文件不同，SHA256为`0B90097993E760B75AB8B01C29217928808DC5C3D64A53DDBFAD4C1377D49759`。新增测试后共享七包重跑464项全通过，没有改写构建历史以伪装同一时刻。

## PT-04～13业务语义

[完整矩阵](../../verification/config-checker/fixtures/SEMANTIC_MATRIX.md)新增11项测试、16批、71个输入请求，均执行真实Qi。完整JSONL逐字比较，覆盖首次错误与重复、必需/optional/未知、语法继续、空白不是EOF、换行与BOM、坏UTF-8继续、Unicode scalar列及Tab、不规范化、String上下界、Bool/Int grammar。

各批合计23 passed、46 failed、2 unreadable、71 diagnostics；这是跨批业务分类，不是一份超过64输入的调用，也不是Rust测试失败。每批验证计数恒等式、发布事实、stdout/stderr、读取和预检次数及合成值不泄露。最终Qi回归重跑十项PT及矩阵自校验全部通过；原矩阵保留首轮物理证据链接。

PT-11使用含Tab、中文、补充平面字符、组合字符的输入，裸CR位置精确为scalar列1:10，不是UTF-8字节列16或UTF-16列11。矩阵验证库返回的AppResult；OS实际退出码由交付演练单独验证。

## Windows发布竞态与实际修复

新增7个确定性同步测试，连同原14个真实后端测试全部通过；使用线程局部私有测试钩子及channel屏障，不用sleep猜测交错。覆盖持有父/祖先目录时的改名、自己的临时文件身份及写/删/替换保护、授权门前后目标被抢占、授权门前后取消，以及真实只读临时文件的清理失败与恢复。

测试发现原目录句柄仅请求`FILE_READ_ATTRIBUTES (0x80)`时，禁止delete共享仍不能阻止`std::fs::rename`。生产修复改为`FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES (0x81)`；持有时父/祖先改名被OS拒绝，释放后相同改名成功。现在各级目录需要list-directory权限，没有实际枚举目录或扩大授权。详细事实与保证边界见[后端说明](../../verification/config-checker/README.md)和[竞态最终日志](../../target/verification/continuation-four-races-fixed.log)。

门前取消保留Pending且没有OS发布；进入授权门后取消是晚到取消，实际成功保留Published。目标竞争失败保留对方文件、只清理自身临时文件。未强造OS的PublicationUnknown，也未用状态机单元测试冒充真实OS不确定结果。未据这七项声明任意ACL、崩溃、终端或Windows竞态全部验收通过。

## 新格式与旧格式兼容

[v11契约](BYTECODE_CODEC_V11.md)与新API位于共享`lyi_build`。格式11/model1、128B头及目录，完整保存Named、closed List、函数签名/局部类型、Typed/Application profile、来源及调用方提供的声明/成员span。60个合法opcode（1..61除保留3）全部有可验证fixture和实际wire覆盖断言；五种有限系统服务的结果类型不能由工件自行伪造。所有类型ID在一次新schema验证后重新绑定。

新codec20项、legacy11项定点测试全部通过，并纳入上述全量回归。覆盖完整前缀截断、精确消费、目录重叠/空洞/尾随、坏UTF-8/Bool/TypeRef/类型编号/服务标签、错误profile与指令类型、预算0/N/N−1、实际文本复制和输出填充中途取消、创建前拒绝及不覆盖。编码失败的Text用量快照已修复：每条正式测量接受后立即累计，不在最后一次性补写，也不把预测和输出pass重复计费。

v10保持原flat布局和旧writer输出，不向旧格式追加Named/List/SystemCall。读取器先恢复保守的全函数栈、类型、局部初始化、CFG和递归调用约束；不能证明的旧工件明确拒绝。仅复制/丢弃安全的未定类型可保留为私有证明项，不伪装公开TypeRef；只有全部具体化才提供可选checked_program。六份既有黄金全部独立解码，并通过有限旧VM实际执行对照原stdout，黄金字节未变。

真实应用集成完成“main.qi编译→编码→解码→重新准备→执行”，源链路与解码链路都生成逐字相同的1251B黄金报告。两次调用各有一次性发布生命周期，沿用同一个绝对deadline。最终证据为[实际目录](../../target/verification/application-codec-329-130184-0)；v11工件70958B，decode work=380383、codec累计workspace请求176283B；独立preparation work=576881、workspace请求4369785B。不同计量维度存在阶段重叠，不能相加成整个应用费用或RSS。

实际main.qi的来源、函数及指令位置有真实范围；当前集成给schema声明和成员提供显式unknown span，因为既有schema不保存这些位置。该测试不声称恢复真实声明/成员位置。格式本身通过独立fixture验证7个声明/字段/variant/payload显式span往返：交替稀疏source3/77、不同合法range、完整metadata相等、重编码稳定、越界字段准确拒绝；见[新增定点证据](../../target/verification/codec-v11-known-spans-final.log)。schema内部使用独立有限图预算并在阶段边界观察控制，allocator/OS/sync/析构没有硬实时抢占承诺。新codec目前是库API和集成链路；交付CLI仍执行其嵌入的真实Qi应用。

## 最终程序与交付状态

最终release由`rustc 1.95.0`、`cargo 1.95.0`构建，target=`x86_64-pc-windows-msvc`。命令、exit0、源码库存和日志哈希见[构建收据](../../target/verification/continuation-four-release-build.json)。最终exe SHA256：

```text
4342C4D34A4008F3A1944A3BC2B0D91181B0BA7630F9CB6DDF4B5BECC7333712
```

源码库存SHA256为`D5A2B22EE3800E10EB2B183FC07A41C2F6F28D834B83B12C33A31F40CC54D730`。独立验收脚本、PT-31/32/34材料与命令见[清单](../../verification/config-checker/INDEPENDENT_ACCEPTANCE.md)。仅打包exe、合成数据/黄金、脚本、说明与哈希来源，不打包生产源码、私有资料或开发缓存。

最终可用交付为[config-checker-329-r2.zip](../../dist/config-checker-329-r2.zip)，对应[包内验收清单](../../dist/config-checker-329-r2/INDEPENDENT_ACCEPTANCE.md)及[打包收据](../../dist/config-checker-329-r2.package.json)。ZIP SHA256：

```text
9F34EFB104BB8FFE262470F9959433082FCC7B770AF709C0EF986D95C17DFE10
```

清单13个文件、ZIP共14条目，可信ZIP与实际解压目录逐项核对。发布前预验与全新中文空格目录解压演练均使用实际Windows PowerShell `5.1.26100.9818`，在本机“凛”、Windows 11家庭中文版build26300、AMD64全部通过。六案例实际启动七个CLI进程，退出码依次`1,0,2,0,2,2,2`：三文件golden、仅good、坏/截断UTF-8后继续good、已有报告的先建后拒绝、输出同输入、输出同规则。stdout/stderr保留原字节，报告逐字比较，原文件SHA及volume/file-index不变。详见[完整交付结果](../../target/verification/independent-delivery-329-r2-result.json)，其内记录每进程及完整解压证据路径。

实际PE直接import含Windows API-set/UCRT、bcryptprimitives、KERNEL32、ntdll及VCRUNTIME140，无delay import；该直接表及单次已加载模块采样不冒充传递依赖闭包。脚本默认local-rehearsal，独立机必须显式声明且机器名不能与builder相同；名称不同也不能自动证明物理独立性。

初包329打包成功，但实际PS5.1启动验收脚本解析路径失败，产品进程尚未启动。原目录/ZIP与[首失败日志](../../target/verification/independent-local-rehearsal-329-first.log)保留；r2修复路径并先演练再以新名称发布，没有覆盖初包。当前交付结果仅登记**本机演练通过**。

## 保留的失败与验收边界

失败记录保留：目录句柄0x80的真实改名漏洞、首轮codec不兼容的`.as_slice()`写法、枚举测试夹具缺variant证明、Qi lock缺本地lyi_build条目、应用对照夹具误复用一次性发布control、首包脚本路径解析失败。分别修复生产漏洞/兼容写法或测试与交付设置后重跑，没有放宽验证器或删除失败历史。

PT-04～13的本机语义矩阵及本轮七项竞态已具具体证据；PT-31独立Windows机器、PT-32真实缺依赖/不支持平台、PT-34独立机结果引用仍未验。本轮本地工作不将原34项历史表整体改成通过，不据602项测试替代独立环境验收。
