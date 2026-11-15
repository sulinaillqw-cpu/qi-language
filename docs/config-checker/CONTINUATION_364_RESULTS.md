# 后续364结果

2026-11-14，需求账本364已确认，同会话[英文执行检查](../../target/verification/continuation-364-english-check.json)通过。用户选择的四项中，工件CLI、实际故障补证和新PT状态表已完成；独立Windows执行尚缺真实目标。[最终证据索引](../../target/verification/continuation-364-evidence.json)保存测试、原始文件、故障事实、构建身份和历史保护引用。

## 新入口与真实工件

新release位于[qi-config-check.exe](../../target/verification/continuation-364-build/release/qi-config-check.exe)，SHA256：

```text
49939E8D6A83BEC4A8FB3E339A97FDDE36ACE4D92874B16B0B23D562FDB407EB
```

已有嵌入Qi源入口继续可用。新增`--artifact <绝对本地路径>`只在第一个`--`前选择一次，之后的参数原样交给业务；旧`parse_launch`接口保持原行为。正式用法示意（业务base和工件均应换成真实绝对路径，报告必须尚不存在）：

```powershell
& 'F:\qi语言\target\verification\continuation-364-build\release\qi-config-check.exe' `
  --artifact 'F:\验收\program.v11.lybc' --app-base 'F:\验收\输入' `
  --allow-read-file rules.qrules --allow-read-file good.qcfg `
  --allow-new-utf8 report.jsonl -- `
  --rules rules.qrules --report-new report.jsonl good.qcfg
```

成功加载后由main持有选中工件的只读句柄和父目录链至终端处理结束，包括run返回后的最终runner错误提示；加载失败时没有成功加载的持有者，内部绑定随失败释放。工件授权独立于业务读权限，不自动把工件加入业务allowlist；输出不能覆盖现存工件或其硬链接。只接受v11 Application，经完整有限解码、schema及受检准备后执行。v10仍可由旧库API读取，但新应用CLI明确拒绝v10和Typed；损坏、尾随字节、坏计数、超限一律失败且不回退嵌入源。拒绝测试以不存在的业务base证明加载拒绝先于业务目录绑定。

[六项工件测试](../../crates/qi_app_runner/tests/artifact_cli.rs)在debug和release均通过。另用新release直接执行329阶段已保存的`application-codec-329-130184-0/program.v11.lybc`，没有重新生成该工件：[实际进程结果](../../target/verification/continuation-364-existing-artifact-80e11f088a004985925e7ce4d75deb19/result.json)为退出1、空stderr、精确failed保存提示；1251B报告逐字节等于旧黄金，工件和全部合成输入SHA保持。


最终复核补强了错误诊断期间的绑定生命周期。新增[真实阻塞stderr证据](../../target/verification/continuation-364-artifact-final-error-pin-25352-1794628068174172800-3/evidence.json)：4096B管道仅读32B，完整诊断5851B；输出未完成时工件write-open被拒32，排空并退出70后可重新打开，身份及完整字节保持。初次成功release及其源码哈希库存已[另行保留](../../target/verification/continuation-364-first-release-retained.json)，最终exe以本页与verified收据为准。

## 控制与政策

绑定、读入、decode、prepare、execute和业务终端输出共用一次AppControl与同一30秒绝对截止时间；不重置期限。文件读入、codec和准备各有明确有限计数，工件计数不扩充业务能力。

| 范围 | 显式上限或实际费用 |
| --- | --- |
| 工件文件 | 16MiB，元数据大小检查先于申请缓冲；分块最多8192B；额外最多1B增长探针 |
| 工件I/O | 读取16MiB+1B，累计请求64MiB，工作128MiB，元数据16384次，持有句柄2049个 |
| codec | 来源100；来源声明总量4MiB；单文本1MiB、总文本16MiB；Named/List各4096；成员65536；函数4096；参数/局部各262144；指令100万；工作1亿、累计请求512MiB |
| schema/List/准备 | 深度128；schema/List各工作1亿；准备工作1亿、累计请求512MiB、pending262144、栈16384、类型262144、保存槽16777216；详细字段见[artifact.rs](../../crates/qi_app_runner/src/artifact.rs) |
| 实际70958B工件 | I/O读70958B、累计请求128988B、元数据20次、峰值6句柄；codec工作380383/请求176283B；准备工作576881/请求4369785B |

最后一行来自[实际usage](../../target/verification/continuation-364-artifact-golden-25352-1794628068174063300-1/usage.json)。这些是不同政策的计数，不能相加当进程峰值RAM。只验证了已列恶意计数、文件超限和控制场景，没有逐个CLI政策值的完整±1矩阵；取消覆盖加载前及加载后执行，没有动态中断解码中段。同步OS调用和schema阶段采取协作检查，不保证硬实时抢占。

## 实际故障与文件保护

正式CLI三案在debug和release均通过；三个终止案由仅cfg(test)单元测试自启动子进程运行真实Qi，父进程等待精确观察点后执行真实kill。正常exe没有故障环境变量或崩溃开关。

| 故障 | 操作系统与磁盘实际结果 |
| --- | --- |
| 输入ReadData ACL拒绝 | OS拒绝码5；Qi记录KV_IO_DENIED、继续good，partial/退出2；最终报告完整 |
| 输出目录CreateFiles拒绝 | 预检完成后实际临时创建失败，发生在发布授权门限之前；Output(Denied)、stdout为空、无最终或临时文件，实际退出70 |
| stdout真实断管道 | 读端在spawn之前关闭；实际错误232，stderr保留Terminal/Published，退出70；已发布报告逐字等于正常CLI基线 |
| TemporarySynced时终止 | Pending；没有最终报告，完整自有临时文件残留 |
| AfterAuthorize时终止 | Publishing且尚未调用改名；没有最终报告，完整自有临时文件残留 |
| OsReturned成功时终止 | OS已改名，内存仍Publishing；最终报告完整且身份对应原临时，旧临时名不存在 |

每案保存[evidence及原始文件哈希索引](../../target/verification/continuation-364-evidence.json)，检查全部输入/规则卷号、file index和完整字节保持。用例中的FNV字段明确标为fnv1a64；最终索引另给原始磁盘文件SHA256。没有把kill推导成自动清理或断电持久性。

**已确认的规范差异：PT-21要求失败出口2，但预检后临时创建遭ACL拒绝的宿主路径实际为70。** 本轮保留现行为并记录，未通过改动原规范或测试伪装符合。新[34项状态表](ACCEPTANCE_STATUS_364.md)按明确模式计23完整、9部分、2未验；不能宣布全产品通过。

两项ACL只作用于新建合成测试目录。恢复严格比较原DACL二进制及全部其余控制位；Windows会重算SE_DACL_AUTO_INHERITED（XOR1024），故记录`sddl_exact=false`，不声称完整描述符文本相同。此前两个失败夹具已[实际修复并核验](../../target/verification/continuation-364-acl-repair-118264-2/repair.json)，DACL分别184B/96B，8/4 ACE，无残留Deny。

工件绑定另有实测限制：选中名称的删除、所有同身份链接的write-open和父目录改名被拒32；未持有的另一硬链接名称可以unlink，选中工件身份和完整字节保持。不能扩大成“所有别名名称被锁住”。

## 验证、失败历史与保留

| 执行 | 结果 |
| --- | --- |
| [shared七包](../../target/verification/continuation-364-shared-tests.json) | 464通过，0失败，0警告 |
| [Qi frontend/CLI/runner三包](../../target/verification/continuation-364-qi-tests-verified.json) | 152通过，0失败，0警告；2个重型边界另在release执行，1个专用子进程helper仅由父测试启动 |
| [release工件/产品边界/故障](../../target/verification/continuation-364-release-verified.json) | 14通过，0失败，0警告；其中12为重复，新增2个忽略边界 |
| [旧v11工件实际CLI](../../target/verification/continuation-364-existing-artifact-80e11f088a004985925e7ce4d75deb19/result.json) | 新release成功执行旧工件，原1251B黄金一致 |

去重Rust测试共618项；最终失败/警告均为0。Cargo显式选包、互斥运行，全部新输出隔离到`target/verification/continuation-364-build`。

三次失败尝试保留在最终索引：首轮工件绑定对未持有hardlink名称的删除作了过强假设；第二轮故障测试假设管道码109并依赖无法加载的PowerShell模块；第三个已保留的失败运行是ACL完整SDDL文本比较遇到OS自动继承元数据重算。修复后定向故障3项、完整Qi及release全部通过。名称中含`qi-tests-final`的旧日志实际失败，以`qi-tests-verified`和release收据为最终通过依据；没有覆盖失败历史。

[源码审计](../../target/verification/continuation-364-source-audit.json)：前86条哈希起点全部吻合，最终90条；改动原路径5条（runner manifest、lib/main/local_io/publication_races），新增Rust路径4条（artifact模块及3测试）。只将已有本地lyi_build依赖提升到运行依赖，无外部新包、无shared源码或业务main.qi改动。rustfmt通过。

保护检查全部通过：24原文档、28历史引用、10黄金、12旧产物及80条329交付/证据，合计154条保护记录。329/329-r2和312旧exe/ZIP均保持；[原建设日志](../../CONSTRUCTION_LOG.md)仅追加本轮，原字节前缀另有哈希检查。没有新打包、提交、发布、部署或源码副本。

## 独立Windows剩余项

只读发现没有可运行的第二Windows环境：VirtualBox已登记项均不可访问且配置路径缺失，没有运行的来宾；Hyper-V相关能力存在不能证明有Windows客户机，WSL的Linux环境不满足PT-31。未扫描网络、启动VM或改变系统配置。用户目标问题待答，不能用等待时间当目标授权或验收结果。

保留的329-r2 ZIP SHA256仍为`9F34EFB104BB8FFE262470F9959433082FCC7B770AF709C0EF986D95C17DFE10`。有真实独立目标后可按[既有验收说明](../../verification/config-checker/INDEPENDENT_ACCEPTANCE.md)运行原包并保存实际证据。PT-31、PT-32仍未验，PT-34缺独立运行引用；正常独立运行也不自动完成缺依赖反例。

其余仍缺PT-15全规则拒绝、PT-18特殊文件名/参数、PT-23全部运行故障、PT-26/27各上限±1、当前exe同口径PT-28性能及PT-30错误业务结果反例，均列在新表，不改原判据。
