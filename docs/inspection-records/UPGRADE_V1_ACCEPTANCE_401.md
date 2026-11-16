# 历史 v1 数据副本兼容升级与备份回滚验收

需求确认号为 401。2026-11-16 在开发机使用当前 `qi_inspection_core::session::Session` 完成两份历史合成数据库的验收。Session 实际编译嵌入的巡检记录 Qi 源码，并通过共用 Qi VM 执行业务。存储的 `storage_version` 与交换文档的 `format_version` 均保持为 1，本轮覆盖同格式兼容升级、持续写入、导出恢复与备份回滚。[主结果](../../target/verification/continuation-401-v1-upgrade/result.json) · [原始 Cargo 日志](../../target/verification/continuation-401-v1-upgrade/cargo-test.log)

## 历史来源与数据隔离

379 来源为已完成 Windows UI 和 Android 往返的合成测试库，原记录保留中文、emoji、CRLF 与独立 LF。394 来源为客户包 Windows UI 规则验收的合成测试库，包含一条已处理且备注为空的历史记录。两个原库各为 8192 字节，复制时均无 SQLite sidecar。版本化夹具逐字节复制原库，来源路径、既有验收步骤和 SHA256 固定在 manifest，原始期望字段固定在独立 JSON 中。[来源 manifest](../../verification/inspection-records/upgrade-v1/fixtures/manifest.json) · [379 静态期望](../../verification/inspection-records/upgrade-v1/fixtures/historical-379.expected.json) · [394 静态期望](../../verification/inspection-records/upgrade-v1/fixtures/historical-394.expected.json)

| 夹具 | 原库 revision | 原记录 | SHA256 |
| --- | --- | --- | --- |
| historical-379 | 4 | id 1，安卓回传😀，resolved，精确保留多种换行 | `eb76f17301ac226283d458d4919f0b8db5558c0bd05068d36cdb2fb830fa58cc` |
| historical-394 | 3 | id 1，回调验收😀，resolved，空备注 | `a0f6e69d534321cbec63373f20fca2c6d215f4617b3dc99e2abde41cb320da97` |

所有产品调用均指向本轮新建目录中的副本。每份夹具独立拥有 live、backup、rollback 和 export-restore 目录。原379/394数据库和原验收 result 共4个文件的长度、SHA256 前后保持一致，两份版本化夹具及只读备份亦逐字节保持。[保护前身份](../../target/verification/continuation-401-v1-upgrade/protected-before.json) · [保护后身份](../../target/verification/continuation-401-v1-upgrade/protected-after.json)

## 实际执行结果

新增 integration test 共2项，每份历史夹具执行10项检查，合计20项通过。执行采用 stable MSVC toolchain 的真实 Cargo，使用 `--locked --offline` 并复用工作区 target 缓存。Cargo 退出码为0，测试执行0.25秒，编译阶段25.81秒，runner 记录总耗时26673.9665毫秒。[测试源码](../../crates/qi_inspection_core/tests/upgrade_v1.rs) · [执行脚本](../../verification/inspection-records/upgrade-v1/run-upgrade-v1.ps1)

每份夹具都完成以下检查。

1. 建立历史库的工作副本和逐字节备份，并通过只读 SQLite 查询完整旧状态。
2. 当前 Session 在启用已处理记录备注规则的配置下读回历史库，核对旧 revision、全部字段和原始数据库字节。
3. 调用 Add，确认旧记录原样保留，新记录分配原 next_id，revision 只增加一次，next_id 递增一次。
4. 调用 Edit 修改历史记录，确认另一条记录保持原样，revision 再增加一次。
5. 调用 Export，逐字段核对中文、emoji、组合字符、状态和精确换行，确认导出保持 revision。
6. 关闭后重开当前 Session，核对全部状态、revision 和导出字节。
7. 将原始备份复制至新 rollback 目录，重开核对原 revision、全部旧字段及 next_id，再新增并重开确认连续编号和单次 revision 增量。
8. 在新空库中通过 PreviewImport 预览本轮导出，确认预览期间空库及 revision0保持。
9. 通过 ImportReplace 确认恢复，核对完整导出状态，目标库 revision 只由0增加至1，并在重开后保持。
10. 核对历史夹具和备份的全部字节保持。

| 夹具 | 原 revision | Add 后 | Edit / 导出 / 重开后 | 文件备份回滚后 | 回滚库新增后 | 新库确认导出恢复后 |
| --- | --- | --- | --- | --- | --- | --- |
| historical-379 | 4 | 5 | 6 | 4 | 5 | 1 |
| historical-394 | 3 | 4 | 5 | 3 | 4 | 1 |

文件备份恢复保留备份中的 revision。导出文档通过目标 Session 的预览和确认恢复，使用目标库自身的 revision 序列。各阶段的完整磁盘快照保存在每份夹具的 result 中。[379 分阶段结果](../../target/verification/continuation-401-v1-upgrade/historical-379-65908-1794795143684596400/result.json) · [394 分阶段结果](../../target/verification/continuation-401-v1-upgrade/historical-394-65908-1794795143823867000/result.json)

独立 Python 标准库审计以只读 SQLite 连接核对8个数据库，包括两份版本化历史库及6个最终工作库，验证 quick_check、journal_mode、storage_version、revision 与完整 JSON payload。同时核对两份备份的字节身份、导出与恢复快照的一致性、4份历史文件保护收据和实际测试程序身份，共19项检查通过。Qi Session 测试负责业务操作及静态期望检查，独立审计负责磁盘与产物一致性。[只读审计源码](../../verification/inspection-records/upgrade-v1/audit-results.py) · [独立审计结果](../../target/verification/continuation-401-v1-upgrade/independent-audit.json)

实际测试程序为 `upgrade_v1-7cdd2b0913bbd71d.exe`，7370240字节，SHA256 为 `531e69bb5cb08c5b4f324f646a78f61fdb5dabb0b5653a84024e0abe0daa6fd0`。本轮入口源码在测试前后保持相同身份。[入口源码身份](../../target/verification/continuation-401-v1-upgrade/entry-sources.json) · [测试后入口身份](../../target/verification/continuation-401-v1-upgrade/entry-sources-after.json)

## 复验

以下命令为每轮复验建立新的证据目录。脚本使用当前用户 stable MSVC toolchain 中的真实 cargo.exe，允许通过 `-CargoPath` 显式指定另一个真实 Cargo 路径。`-CargoTargetDirectory` 可指定现有构建缓存。历史来源文件存在时，脚本一并记录并核对原始文件的保护身份。

```powershell
$upgradeRecheck = Join-Path 'F:\qi语言\target\verification' ('continuation-401-v1-upgrade-recheck-' + [DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffZ'))
& 'F:\qi语言\verification\inspection-records\upgrade-v1\run-upgrade-v1.ps1' -OutputDirectory $upgradeRecheck
py -3 -B -X utf8 'F:\qi语言\verification\inspection-records\upgrade-v1\audit-results.py' --evidence-root $upgradeRecheck
```

直接执行 `cargo test --locked --offline -p qi_inspection_core --test upgrade_v1 -- --nocapture --test-threads=1` 会使用新建的独立证据子目录运行两份已版本化夹具。实际验收入口范围为当前源码构建的共享 Session、SQLite 持久化层与 Qi VM。
