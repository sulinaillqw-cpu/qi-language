# 巡检SQLite故障恢复验收391

2026-11-15。本轮覆盖自有子进程强杀、真实WAL文件损坏和提交回执丢失后的版本核对。实际测试结果由本轮Cargo日志、每个合成目录的result.json与独立Python审计共同记录。

## 存储入口与恢复规则

巡检存储使用SQLite DELETE journal与FULL synchronous。Store::open在建立SQLite连接前检查同路径的`-wal`侧文件。发现非空WAL时返回`UnexpectedWal`，发现非普通文件或无法读取元数据时返回`InspectWalFailed`。空WAL允许继续打开。错误包含数据库路径，Session::open据此进入存储恢复错误流程。

有效的未检查点WAL同样需要显式恢复核验。处理时保留数据库、`-wal`和`-shm`三件文件，再在独立副本中确认最新revision与payload。经核验并完整checkpoint为DELETE模式的数据库可重新交给巡检软件。原始文件保留，副本的处理记录用于核对恢复结果。

SQLite恢复WAL时会在无效校验和处结束扫描，受损的最新事务可能被忽略，随后仍能读出较旧的主库。`quick_check`检查当前可见数据库的结构，对这一情况需要额外的恢复边界。本轮入口在打开SQLite前保存这一边界。[SQLite WAL恢复说明](https://www.sqlite.org/walformat.html) [SQLite文件格式](https://www.sqlite.org/fileformat2.html)

## 故障场景和断言

| 场景 | 实际故障机制 | 通过条件 |
| --- | --- | --- |
| Begun、Updated、Committing、Committed四个边界强杀 | 父测试启动当前libtest的专用子进程。子进程在真实Store事务边界写入pid、nonce、路径、exe和启动时间握手后等待，父进程通过保留的Child OS句柄强杀 | 前三个边界重开revision0及完整空快照，Committed边界重开revision1及完整中文、emoji、CRLF记录。独立只读连接核对quick_check与全字段 |
| SQLite物理COMMIT内部强杀 | 父连接保持真实SHARED读锁，子连接进行UPDATE和COMMIT。SQLite无法取得EXCLUSIVE锁时进入子连接busy_handler，回调握手后阻塞，父进程强杀 | 证明已进入实际SQLite busy回调，释放读锁后重开为完整旧revision0 |
| COMMIT_BUSY后无法独立核对 | 真实读锁使COMMIT失败，Store执行rollback。仅在cfg(test)私有模块把核对路径设为本轮合成的不存在父目录，实际只读open失败 | Store返回CommitUnknown，恢复正确路径后读到旧revision0，同一候选重试一次得到revision1 |
| 已提交后无法独立核对 | 测试模块实际BEGIN、UPDATE、COMMIT，再发起第二次COMMIT得到SQLite无活动事务错误。核对路径临时不可用 | Store返回CommitUnknown，恢复后读到已提交revision1，旧revision重试产生Conflict并保留revision1 |
| 已提交后收到SQLite错误且可核对 | 同上，独立核对路径可读取 | reconcile确认真实提交revision1 |
| Session在提交前丢回执 | 已有commit_observer在Committing处panic，worker捕获并进入StorageUnknown | 写操作和导出收到RecoveryRequired，Reload读回旧revision，旧导入预览过期，恢复后的写入仅增加一次revision |
| Session在提交后丢回执 | 已有commit_observer在Committed处panic，实际COMMIT已经成功 | Reload读回新revision，旧预览过期，后续新增分配正确id与revision |
| 有效孤立WAL | 子进程真实切换WAL、禁自动checkpoint、提交revision1，独立连接确认后父强杀 | Store入口返回UnexpectedWal，main/WAL/SHM逐字节保持 |
| WAL头损坏 | 在上述真实已提交WAL中改变头部一个字节 | 返回UnexpectedWal，三个文件逐字节保持，保留损坏前WAL |
| 已提交WAL帧损坏 | 根据真实WAL页大小定位带commit标记的帧，在帧数据中改变一个字节 | 返回UnexpectedWal，三个文件逐字节保持，记录确切变更偏移 |
| 空侧文件与非文件路径 | 创建零字节WAL，另建一个同名目录作为非法侧文件 | 空文件正常建立并读取库，同名目录返回InspectWalFailed且主库字节保持 |

COMMIT错误路径采用cfg(test)中的受控核对路径替换和真实SQLite错误，Session路径采用已有observer的受控panic。错误的产生方式在每份receipt记录。进程强杀测试使用实际OS终止进程。其恢复结论适用于已执行的事务边界和锁竞争，掉电、设备写缓存故障和所有I/O错误组合需要各自的环境验收。

Windows子进程握手还通过Get-Process核对OS创建时间、可执行路径和pid。终止操作使用最初spawn返回的Child句柄，异常退出时Drop继续回收这个子进程。全部库与sidecar位于当前checkout的`target/verification`新建目录，原始故障文件和日志保留供独立审计。

## 首轮验收修正

首轮libtest实际得到10通过、1失败、1ignored，退出码101。失败发生于COMMIT内部强杀场景，父连接过早取得SHARED读锁，子进程的Store::open初始化事务先返回InitializeFailed，尚未安装busy_handler。修正后的harness先等待子进程完成Store::open，再由父进程建立读锁并释放子进程开始提交，随后等待SQLite busy_handler的第二阶段握手。原始失败日志与15个场景目录保留。[首轮Cargo日志](F:/qi语言/target/verification/continuation-391-storage-first.log)

## 第二轮实际结果

root串行执行第二轮core libtest，11通过、0失败、1ignored，退出码0。15个合成场景完成，其中8个由父进程持有原Child句柄终止的子进程，COMMIT内强杀的实际握手stage为`sqlite-commit-busy-handler`。独立Python3.14与SQLite3.50.4核对11个最终数据库、3组WAL保全和96个原始输入文件前后SHA256，全部通过。[第二轮Cargo日志](F:/qi语言/target/verification/continuation-391-storage-second.log) [独立审计](F:/qi语言/target/verification/continuation-391-storage-independent-second/result.json)

独立审计在新目录复制main与损坏前WAL，三组均读到revision1和完整记录。另两组副本分别把WAL头偏移0和已提交帧偏移2104的一个字节异或0x40，SQLite随后读到revision0空快照，quick_check仍为ok。巡检入口对这两组原始损坏文件均返回UnexpectedWal，main、WAL、SHM全部字节保持。有效WAL组同样被保留供显式恢复核验。

第二轮独立审计收据为40,896字节，SHA256为`7986cf84827a7f7609eefa34b416414b0f599a5152cb5241b6138bb05ec6493d`。

## 运行和独立审计

在项目根目录的新PowerShell会话中执行，证据目录使用一个尚未使用的路径。

```powershell
$env:QI_STORAGE_RECOVERY_EVIDENCE = 'F:\qi语言\target\verification\continuation-391-storage-new'
cargo test -p qi_inspection_core --lib --locked -- --nocapture
py -3 verification/inspection-records/audit-storage-recovery-391.py --input 'F:\qi语言\target\verification\continuation-391-storage-new' --output 'F:\qi语言\target\verification\continuation-391-storage-audit-new'
```

新增libtest共11个父测试和1个ignored专用child helper。父测试实际检查15个合成场景，包含8个自有子进程。独立Python审计读取11个最终数据库，核对quick_check、storage_version、revision和全部snapshot字段，验证3组WAL三件文件保持，并在新副本中读取3份原始已提交WAL。损坏副本的SQLite读取结果也会保留。审计前后核对原证据文件的长度和SHA256。

`store::recovery_tests::storage_fault_child`只由父测试以`--exact --ignored`启动。测试目录未提供时该helper按测试失败处理，其输入必须指向当前checkout的verification目录并匹配父进程nonce。cfg(test)模块中的子进程、核对路径替换和busy_handler故障代码随测试编译。

## 既有ignored项目归属

385、388七包的9个ignored项目在本轮按下表登记。新helper另计1项，合计10项。

| 包与目标 | ignored函数 | 用途 |
| --- | --- | --- |
| qi_inspection_core / engine_roundtrip | capacity_resource_profiles | 显式容量和资源profile测量 |
| qi_inspection_core / persistence_sessions | interruption_child | 既有父测试启动的进程exit子程序 |
| qi_app_runner / lib | publication_races模块中的continuation_pt18_fault_child | 自有故障子进程 |
| qi_app_runner / lib | publication_races模块中的continuation_364_crash_child_process | 自有崩溃子进程 |
| qi_app_runner / config_checker_negative_controls | golden_comparator_child | 父测试固定比较器子程序 |
| qi_app_runner / config_checker | measure_exact_1m_report_and_unicode_chunks | 发布模式报告边界测量 |
| qi_app_runner / config_checker | measure_full_lf_split_64_inputs_and_128_rules_1000_diagnostics | 发布模式输入与诊断边界测量 |
| qi_app_runner / config_checker_policy_edges | pt26_pt27_diagnostic_count_edges_have_exact_n_minus_1_n_n_plus_1_evidence | 发布模式有限诊断矩阵 |
| qi_app_runner / config_checker_policy_edges | pt26_pt27_report_byte_edges_have_exact_n_minus_1_n_n_plus_1_evidence | 发布模式有限报告字节矩阵 |

具体执行数量和结果以391最终Cargo摘要和独立审计为准。新增Rust代码位于`crates/qi_inspection_core/src/store_recovery_tests.rs`，入口保护位于`store.rs`，独立审计脚本位于`verification/inspection-records/audit-storage-recovery-391.py`。
