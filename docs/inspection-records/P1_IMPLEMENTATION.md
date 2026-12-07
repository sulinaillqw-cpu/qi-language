# P1 数据协议、事务与会话实施

2026-11-14。需求379授权的实施结果。规格与架构基线分别保存在本目录的 SPEC.md 与 ARCHITECTURE.md。

## 公共模块

| 模块 | 入口及责任 |
| --- | --- |
| dto | Snapshot、Record、Draft、Status、Filter、BusinessError |
| engine | 内置 Qi 编译、按名绑定、受检值转换和业务执行 |
| codec | 严格 v1 交换 JSON、协议请求解析和有界响应编码 |
| store | 单行 SQLite 快照、revision 比较、事务提交及独立连接核对 |
| session | 串行 worker、预览绑定、请求生命周期和 generation 句柄注册表 |
| limits | 每操作运行额度、绝对 deadline、取消 token 和分阶段计量 |

宿主依赖 serde 1.0.229、serde_json 1.0.154、rusqlite 0.42.0。rusqlite 启用 bundled SQLite。实际解析版本由仓库 Cargo.lock 锁定。

## Rust 会话入口

`SessionConfig::new(data_dir)` 接受可转换为 PathBuf 的应用私有目录。默认数据库文件为 inspection.sqlite3，默认每操作期限为60秒。配置包含 P0 实验 profile。`Session::open(config)` 返回 Result，并在启动时完成业务编译、存储打开与完整快照 Qi 校验。启动错误保存数据库路径与错误码。

`Session` 提供以下 `&self` 方法。

| 方法 | 结果与语义 |
| --- | --- |
| submit(Request) | Result。转移拥有所有权的请求，至多保留一个在途请求或待领取结果 |
| poll(request_id) | Pending、Completed(Response) 或 UnknownRequest。完成结果只能领取一次 |
| cancel(request_id) | Requested、Committing、Completed 或 UnknownRequest |
| snapshot() | CommittedSnapshot，包含 revision 与完整已提交 Snapshot |
| close() | Closed 或 Closing。停止受理、释放结果，取消提交门限前工作 |

Request 包含正 i64 request_id 与 Operation。编号在同一会话中严格递增，使用完 i64 最大值后返回 RequestIdExhausted 并要求建立新会话。未领取结果时返回 Busy。

Operation 支持 Add(Draft)、Edit、Query(Filter)、PreviewImport(Vec<u8>)、ImportReplace、Export 和 Reload。ImportReplace 只接收 preview_id。Reload 在新连接中重读数据库，恢复冲突或待确认状态后继续操作。

Response 包含 request_id、已提交 revision、outcome 与 late_cancelled。Outcome 完整区分 Committed、Reloaded、View、ImportPreview、Export、BusinessRejected、InvalidInput、Cancelled、LimitExceeded、SourceFailure、StorageFailed、Conflict 和 StorageUnknown。

`SessionRegistry` 提供 create、session、close。SessionHandle 为正63位整数，低32位保存槽位加一，高31位保存 generation。0无效。关闭后 generation 递增，generation 耗尽时退役槽位。已关闭会话引用停止受理，旧句柄与旧回执无法关联新会话。

## 严格数据协议

交换文件的根对象必需 format_version、next_id、records。每条记录必需 id、title、category、status、notes。整数直接反序列化为 i64。未知字段、缺字段、重复键、错类型、越界整数、浮点编号、未来版本、坏 UTF-8、尾随 JSON 和非法 Unicode surrogate 均整体拒绝。字符串保留 Unicode scalar、空格、Tab 与备注 CR/LF。

字段有效性、编号关系、重复判断、容量、排序和状态规则由 Qi 执行。codec 只处理协议形状和类型。产品输入与数据库重读进入同一套 codec 与 Qi 快照验证。

`codec::decode_request` 接收 envelope 和 attachment。protocol_version 为1。envelope 最大4 MiB，附件最大16 MiB。PreviewImport 使用原始附件，其余操作要求空附件。新增草稿包含 title、category、notes，新增状态由 Qi 设置。编辑草稿必需 status。Query 使用 title_contains 字符串，以及 category、status 的可空条件。

`codec::encode_response` 输出最多20 MiB的 protocol-v1 envelope。顶层包含 protocol_version、request_id、revision、late_cancelled、outcome。业务结果使用 snapshot、records、preview 或 error 字段。Export 将完整 v1 交换文档放入 snapshot。ErrorTarget 的结构为 document、带 name 的 field，或带 id/name 的 record_field。

每次解码和编码观察该操作的同一 token 与绝对 deadline。JSON 读取每8192字节观察控制，输出每次写入观察控制。UTF-8预检、分配、对象释放及系统调用遵循其实际检查边界。

## 导入与提交

预览在 worker 中拥有原始文件内容，完成严格 JSON、Qi 校验与排序后缓存 EngineState。ImportPreview 返回 preview_id、record_count、next_id、based_on_revision。确认提交使用缓存候选，源文件随后变化不会改变该候选。新预览、成功变更、重新载入及关闭使旧预览失效。

SQLite 使用 DELETE rollback journal、synchronous FULL、foreign_keys ON、trusted_schema OFF。打开时执行 quick_check。数据库仅保存一个快照行，包含 storage_version、revision 与 v1 JSON BLOB。缺失快照行、坏数据库、坏负载及未来版本返回恢复错误。

候选状态完成 Qi 与 DTO转换、有界编码后进入 BEGIN IMMEDIATE。事务读取 revision，与请求基于版本比较。冲突返回实际 revision。匹配后写入完整候选快照，并在短控制锁内同时检查取消、期限和会话状态，推进 Committing，随后执行 COMMIT。

取消入口使用同一短控制锁。门限前取消导致回滚，已提交状态保持原值。门限后返回实际提交结果，late_cancelled 标记迟到取消。

COMMIT错误首先尝试确认回滚，再通过独立只读连接取得已提交视图。视图与候选 revision/负载一致时返回提交成功，与原版本一致且回滚已确认时返回 StorageFailed，其余情况返回 StorageUnknown。StorageUnknown 阻止后续普通操作，直到 Reload 丢弃旧连接并重读已提交数据。

## 已执行验证

首轮联合测试原始日志保存为 target/verification/maturity-tests-first.log。

- product_fixtures 的2项测试消费 manifest 中全部74个快照和25个操作步骤，真实调用产品 codec 与 Qi VM，并通过独立 JSON 值逐字段核对导出。
- persistence_sessions 首轮11项通过。覆盖新增、编辑、导出与重开，预览内容绑定及失效，多会话冲突和重载，取消门限两侧，SQLiteBusy 导致的 COMMIT失败及独立视图核对，丢失提交回执后的恢复，存储损坏、未来版本及 revision 耗尽。
- process_exit_before_during_and_after_transaction_recovers_whole_snapshots 自动运行4个真实子进程，分别在 BEGIN后、UPDATE后、COMMIT前及COMMIT成功后直接结束进程。重开取得完整旧快照或新快照。
- P0原有15项测试保持通过，容量测量继续通过独立 ignored 测试执行。

最终核心32项通过，包含协议3项与generation句柄回归。最终日志为maturity-qi-final-tests.log，真实UI与交付身份索引为maturity-379-evidence.json。

联合回归结果已保存在target/verification/maturity-sdk-p1-system-tests.log。巡检核心32项通过，其中15项引擎、12项持久化/会话、2项真实共享夹具、3项协议测试。2项ignored入口分别为独立容量测量及由父测试自动启动的中断子进程。对应测试批次同时验证了SDK14项与前端85项回归。

## 平台复用

桌面UI与Android JNI共用上述Session与codec。平台文件写出由平台层报告实际结果。Windows发布版12步和最终Android APK的9阶段UI验收通过，完整往返交换见PLATFORM_DELIVERY_379.md。普通Typed采用公共可信启动编译，运行控制使用合作式额度与检查点。
