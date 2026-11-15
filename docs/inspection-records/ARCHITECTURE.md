# 巡检软件架构与 Qi 宿主接口

2026-11-14。采用架构推荐版。输入基线为本目录[SPEC](SPEC.md)，平台现况见[环境盘点](ENVIRONMENT_AUDIT.md)，实施顺序见[计划](DELIVERY_PLAN.md)。以下新接口、依赖与产品规则为本轮推荐设计。

## 技术选择

| 技术 | 适用条件与范围 | 采用后的变化及本项目作用 |
| --- | --- | --- |
| Qi 普通 Typed profile | 内置可信业务源码，业务数据为 struct、enum、List | 复用现有前端、schema 和受检函数调用，将规则留在 Qi |
| Rust 共用宿主库 | Windows 与 Android 分别编译同一库源码 | 共用值转换、会话协调、JSON 编码和存储实现 |
| eframe/egui | Windows x64 表单与列表 | 复用当前锁文件中的 0.36.2 版本，新增独立桌面程序 |
| serde 与 serde_json | 有边界的 UTF-8 DTO 协议 | 完成通用 JSON 语法和类型处理，业务有效性进入 Qi |
| rusqlite 与 bundled SQLite | 本机私有应用目录、串行写入、事务快照 | 支持反复保存、版本冲突和重启恢复，需要新依赖与目标构建核验 |
| Kotlin Android 界面与 JNI | Android arm64、SDK/NDK/JDK 与设备齐备 | Kotlin 承担平台交互，通过短接口调用共用 Rust 库 |

现有锁文件含 eframe/egui 0.36.2、serde 1.0.229、jni 0.22.4。serde_json、rusqlite 和桌面文件选择依赖需要在对应实施批次解析并锁定版本。版本选择同时核对 Rust 最低版本、Android NDK 与许可证。

Rust 直接嵌入 VM 可减少桌面跨语言边界。Go/Fyne 与 C#/.NET MAUI 用于后续同需求成本比较，现成控件、库和构建支持计入各自复用成果。SQLite 的事务能力用于应用数据提交。实际恢复与目标介质行为由产品验收记录。

技术机制依据见 [eframe](https://docs.rs/eframe/0.36.2/eframe/)、[rusqlite](https://docs.rs/rusqlite/latest/rusqlite/)、[SQLite 事务](https://www.sqlite.org/lang_transaction.html)、[Rust Android](https://doc.rust-lang.org/rustc/platform-support/android.html)、[JNI 指南](https://developer.android.com/ndk/guides/jni-tips)。

## 模块与数据流

~~~mermaid
flowchart TD
    Q["同一份内置 Qi 业务源码"] --> E["共用 Rust 核心中的前端、验证与 VM"]
    W["Windows eframe 界面"] --> C["共用会话协调器"]
    A["Android Kotlin 界面"] --> J["JNI 适配"]
    J --> C
    C --> E
    C --> S["SQLite 快照存储"]
    C --> X["JSON 文件交换"]
~~~

推荐新增 F:\qi语言\crates\qi_inspection_core，封装 VM、DTO、JSON、存储和会话协调，依赖方向保持朝向现有 qi_frontend 与 lyi 公共库。桌面 crate 和 Android JNI crate 依赖该库。

Qi 负责编号分配、字段校验、重复判断、状态转换、快照业务校验、筛选和排序。Rust 负责通用解析、类型转换、调度、事务和错误输送。平台界面负责表单、文件选择、存储位置及生命周期。

应用采用单机私有数据目录。操作系统账户和应用沙盒负责目录访问。导入由用户选择文件，Android 通过平台文件选择器取得 URI 授权。

## 现有公共 API 基础

| 步骤 | 现有接口与依据 |
| --- | --- |
| 前端 | qi_frontend::analyze，输入 QiSourceFile 和 SourceId，[源码](../../crates/qi_frontend/src/lib.rs#L63) |
| 降低 | lower_typed_program_for_preparation，输入 TypedProgram 与 TypedLoweringOptions，[源码](../../../lianyi编程语言/crates/lyi_bytecode/src/lowering.rs#L3262) |
| 准备验证 | prepare_program，生成 VerifiedProgram，[源码](../../../lianyi编程语言/crates/lyi_bytecode/src/verifier.rs#L150) |
| 函数定位 | verified.program().by_name，结合 signatures 校验参数及返回类型，[源码](../../../lianyi编程语言/crates/lyi_bytecode/src/model.rs#L387) |
| 受检调用 | run_checked_function_with_lists，支持参数与聚合返回值，[源码](../../../lianyi编程语言/crates/lyi_vm/src/checked_vm.rs#L85) |
| 值构造 | ValueContext::new_with_lists、structure、enumeration、list_from_values，[源码](../../../lianyi编程语言/crates/lyi_vm/src/checked_value.rs#L288) |

普通 Typed 源码保留零参数 Unit main。独立 Application profile 的 app_main 与 gateway 有不同契约。本方案使用普通 Typed 的指定函数入口。

启动只编译随安装包内置的可信源码一次，保存 SourceMap、源码文本、VerifiedProgram、函数与类型绑定。普通 Typed analyze 与 lowering 当前提供的控制范围见现有公共签名。前端启动编译的硬抢占需要额外 API 设计。首版运行期控制从用户操作的编解码与受检调用阶段登记。

## Qi 业务接口草案

以下为约定的业务类型与函数签名草案，Qi 具体声明语法在 P0 用当前前端验证。

~~~text
Status = Open | Resolved
Record { id: Int, title: String, category: String, status: Status, notes: String }
State { next_id: Int, records: List<Record> }
Draft { title: String, category: String, status: Status, notes: String }
Command = Add(Draft) | Edit(Int, Draft) | ImportReplace(State)
ErrorTarget = Document | Field(String) | RecordField(Int, String)
BusinessError { code: String, target: ErrorTarget, message: String }
ApplyResult = Accepted(State) | Rejected(BusinessError)
ValidationResult = Valid | Invalid(BusinessError)
CategoryFilter = Any | Exact(String)
StatusFilter = Any | Exact(Status)
Filter { title_contains: String, category: CategoryFilter, status: StatusFilter }

inspection_init() -> State
inspection_validate_snapshot(state: State) -> ValidationResult
inspection_apply(state: State, command: Command) -> ApplyResult
inspection_filter(state: State, query: Filter) -> List<Record>
~~~

BusinessError 为带字段和码的结构化值。建议码包括 InvalidTitle、InvalidCategory、InvalidNotes、DuplicateId、InvalidNextId、IdExhausted、RecordNotFound、RecordLimitExceeded。JSON 中未知 status 在转换为封闭 Status 类型时返回 InvalidInput。新增固定 open，Draft.status 仅在编辑中生效。CategoryFilter 与 StatusFilter 分别定义 Any 与 Exact 变体，绑定时同时核对所属类型。

启动按声明名找到 State、Record、Draft、Command 等 schema 类型，再按字段名与 variant 名绑定序号，同时检查类型和 payload 数量。函数通过名称绑定到当前 VerifiedProgram，校验参数及返回类型。缓存与该实例同寿命。

每次操作创建新的 ValueContext 和控制上下文。输入 List 使用 list_from_values 批量构造。所有构造与提取检查 ValueError。成功返回值验证类型和必要字段后才形成候选状态。

CheckedValue 的不可变句柄可在操作上下文结束后保留。会话持续持有对应 VerifiedProgram/schema。重启、重新编译或跨设备时，通过 DTO 在新 schema 下重建值。平台交换格式保存业务数据。

## 宿主请求与结果

会话对外提供以下五个拟议入口。Rust 使用类型化 DTO，JNI 对应方法使用会话句柄、请求编号和标准 UTF-8 byte[]。SessionHandle 绑定槽位与 generation，0 保留为无效句柄，generation 耗尽后退役对应槽位。

~~~text
create(config: SessionConfig) -> Result<SessionHandle, HostError>
submit(handle: SessionHandle, request: Request) -> Result<Accepted, HostError>
poll(handle: SessionHandle, request_id: Int64) -> Result<PollResult, HostError>
cancel(handle: SessionHandle, request_id: Int64) -> Result<CancelAck, HostError>
close(handle: SessionHandle) -> Result<CloseAck, HostError>

PollResult = Pending | Completed(Response) | UnknownRequest
CancelAck = Requested | Committing | Completed | UnknownRequest
CloseAck = Closed | Closing
~~~

- create 编译内置源码、绑定签名、打开存储并建立受检初始状态。
- submit 接收 request_id 与操作 DTO，注册取消 token 后返回受理结果。每会话最多一个在途业务请求，忙碌时返回 Busy。
- poll 取走该请求的完成结果。结果包含 request_id、状态、已提交 revision 和可显示数据。
- cancel 按 request_id 设置独立 token，返回请求是否仍可取消。
- close 使会话停止受理新请求，取消提交前工作，释放完成回执和句柄。

所有业务操作串行运行在 worker。UI 主线程通过消息和快照更新显示。取消入口使用独立、短时持有的控制注册表，worker 的长时执行锁与 token 查询分离。

SessionConfig 包含平台提供的私有数据目录和编译期业务身份。请求操作覆盖 Add、Edit、Query、PreviewImport、ImportReplace、Export。Request.request_id 为会话内严格递增的正 i64。Query 携带 Filter，Export 取得已提交快照并交由平台层写出文件。

请求数据在提交前复制到宿主拥有的存储。每会话最多保留一个在途请求和一个待领取结果，领取完成结果后受理下一请求。会话关闭后的旧 generation/request_id 回执通过身份核验丢弃。ID 溢出返回明确错误并要求新建会话。

JSON 协议使用 protocol_version=1。JNI submit 接收 envelope byte[] 和 attachment byte[]。PreviewImport 的 attachment 为原始文件字节，最大 16 MiB，其他操作使用空附件。envelope 与附件合计最大建议 20 MiB，完成结果最大 20 MiB。Rust Request 以拥有所有权的字节缓冲表达附件。数据、在途请求、预览候选和待领取结果的总量在 limits.rs 统一登记。

受理前的协议未知字段、重复键、越界 request_id 等返回同步 HostError。受理后的附件 UTF-8、JSON 与数据类型失败返回 invalid_input 完成结果，字段业务校验失败返回 business_rejected。

PreviewImport 在 worker 中解析附件，调用 Qi 校验并生成已排序候选 State，返回 import_preview 结果及 preview_id、记录数、next_id、基于的 revision。会话只保留一个不可变预览候选，preview_id 与该候选内容绑定。用户确认后，ImportReplace 请求携带 preview_id，由会话提交缓存候选。新预览、成功变更或会话关闭会使旧预览失效，失效请求返回 PreviewExpired。数据库 revision 冲突通过提交协议处理。

新增请求示例采用下列传输形状。Add 的 status 由 Qi 固定为 Open，宿主构造对应 Draft。

~~~json
{
  "protocol_version": 1,
  "request_id": 1,
  "operation": "add",
  "draft": {
    "title": "检查配电柜",
    "category": "设备",
    "notes": "检查接地"
  }
}
~~~

完成结果的 outcome 使用 committed、view、import_preview、export、business_rejected、invalid_input、cancelled、limit_exceeded、source_failure、storage_failed、conflict 或 storage_unknown。业务拒绝的传输示例采用下列形状。

~~~json
{
  "protocol_version": 1,
  "request_id": 1,
  "outcome": "business_rejected",
  "revision": 0,
  "error": {
    "stage": "run",
    "code": "InvalidTitle",
    "target": { "kind": "field", "name": "title" },
    "message": "请填写标题"
  }
}
~~~

Committed 包含新 revision 与已提交 snapshot，View 包含所基于的 revision 和筛选结果，Export 包含对应 revision 的完整 v1 快照。SourceFailure 在可得时附 source_name、line、column 及原始 kind。所有文本编码采用标准 UTF-8。

## 错误与取消

| 结果类别 | 含义及展示 |
| --- | --- |
| BusinessRejected | Qi 业务错误码、字段、记录 id 和可读说明 |
| InvalidInput | UTF-8、JSON、协议或类型错误及可得位置 |
| Cancelled / LimitExceeded | 实际运行阶段和资源类别，操作可重试 |
| SourceFailure | 编译或运行错误 kind、业务源码名和可得行列 |
| StorageFailed | 已确认回滚，已提交快照版本和草稿仍可获取 |
| Conflict | 数据库版本已变化，载入新快照后继续操作 |
| StorageUnknown | 提交结果待核对，进入恢复状态并重新打开存储 |
| Committed | 数据库提交成功，包含新 revision |

现有 checked 错误并非都有公开错误码。宿主保存结构化 kind，并使用公共 diagnostics 与启动 SourceMap 生成可得源码位置。

每个操作有新 CancellationToken 和绝对 deadline，输入构造、VM、输出解码共用该操作的控制身份。各阶段额度分别记账。Rust JSON、SQLite 和平台调用按其实际可检查边界执行。

P0 根据现有 limits 类型登记初始配置和实际计量范围。P1 用产品候选容量验收后确定发布配置。UI 取消反馈表示请求已收到，最终结果根据提交阶段确定。

## 本地存储与提交协议

推荐 SQLite 单行快照表，包含 storage_version、revision、payload 三项数据，固定主键为 1。payload 使用 SPEC 的 v1 JSON。新建空库时在事务中初始化。未知 storage_version 和损坏库进入恢复界面。

每次变更先由 Qi 返回候选 State，再完成 DTO 解码与有界序列化，随后执行如下提交。

1. BEGIN IMMEDIATE，读取当前 revision。
2. 与请求基于的 revision 比较，匹配后更新整份快照并增加 revision。
3. COMMIT 前在短时控制锁内同时检查取消、deadline 与有效会话，并将阶段推进至 Committing。取消入口使用同一控制锁，保证阶段判定和取消有明确先后。
4. 门限检查失败时回滚并释放候选。已进入 Committing 时执行数据库提交，随后返回实际结果。提交阶段耗时按 SQLite 与平台调用的实际边界记录。
5. 提交成功后将候选 State 提升为当前状态，发送 Committed。

revision 采用非负 i64，达到最大值时返回存储版本耗尽错误。多会话通过版本比较发现旧状态提交。

COMMIT 返回错误时先检查 is_autocommit 和事务状态。事务仍活跃时进行有界重试或确认回滚，释放原事务后用新连接、新读事务读取已提交视图。读取结果等于候选 revision/payload 时认定提交成功，等于原快照且回滚已确认时返回已确认失败。读取到更高 revision 或其他无法归属的内容时返回 StorageUnknown，因为本次提交可能已成功并被后续事务更新。Conflict 对应写入前已经发现的版本冲突。待确认请求随最新快照进入恢复界面，由用户核对业务结果。数据库提交后、UI 回执前进程结束，重启以存储快照建立状态。

同连接可读取自身未提交内容，提交核对使用独立的已提交视图。具体行为依据见 [SQLite 事务状态](https://www.sqlite.org/lang_transaction.html)与[连接隔离](https://www.sqlite.org/isolation.html)。

建议使用 SQLite rollback journal 与同步配置，具体 PRAGMA 在 P1 锁定并记录。设备、文件系统和 SQLite 配置共同影响恢复行为，产品通过实际中断恢复用例验证。

导入采用完整解析、Qi 校验、候选构造与整库事务提交。导出从已提交快照取得一致数据。Android 文档提供者的部分写出、关闭错误和文件残留作为独立导出结果呈现。

## Android 边界

JNI 使用受限长度的 byte[] 传送标准 UTF-8 协议，Java/Kotlin 持有其数组，Rust 在调用内复制到自有缓冲，返回值通过新数组交付。Rust 内部值和指针保留在运行库内。

会话以带 generation 的整数句柄索引注册表，检查过期和关闭状态。每次 JNI 调用使用本线程 JNIEnv，异常转换和 native 失败在边界处理。平台层为文件 URI 打开受授权流，再向核心传送有界内容。后台任务结果按 Activity/ViewModel 生命周期交付。

首个设备目标为 arm64，使用 aarch64-linux-android 和匹配 NDK。x86_64 模拟器可作为补充目标。两端携带相同业务源码，原生库分别构建。

## 容量、观察与比较

记录操作阶段、request_id、源码/构建身份、revision、耗时、VM/value/list 用量和错误类别。日志默认记录元数据，用户记录内容由产品数据文件保存。

list_append 当前每次 O(n)，筛选或编辑重建存在累计工作量增长。P0/P1 测量 100、1000 条，决定是否需要登记批量集合改进。资源超限以明确结果退出。

Go、C# 比较实现保持相同业务规则和保存语义。各实现新增基础设施、平台适配与后续规则修改均进入成本记录。
