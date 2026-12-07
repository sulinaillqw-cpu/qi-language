# 双工作区源码快照的只读预览

本工具落实[快照方案](../../LOCAL_SNAPSHOT_PLAN.md)的预览步骤。它读取明确的 F:\qi语言 和 F:\lianyi编程语言，输出候选清单、Git 状态、排除项与恢复缺口；**不保存源码/index payload，不创建快照，也不恢复文件**。预览 JSON 只能用于审阅，不能凭它恢复源码。

正式 CLI 不接受任意根目录参数：

~~~powershell
Set-Location 'F:\qi语言'
& .\scripts\preview-local-snapshot.ps1

# 可选：仅在已经存在的 Qi target/verification 下保存新的元数据报告。
$report = 'target/verification/snapshot-preview-' + [Guid]::NewGuid().ToString('N') + '.json'
& .\scripts\preview-local-snapshot.ps1 -OutputPath $report
~~~

不指定 OutputPath 时只输出 JSON；指定时以 CreateNew 写新报告，拒绝覆盖或创建外部目录。报告不属于源码快照。退出 0 表示两轮可发布清单相同，2 表示发现可见漂移，1 表示输入/查询/报告错误。退出 0 **不表示没有恢复缺口或秘密**，应检查 gap_count、各根的 gaps、exclusions 和 git.available。

每个工作区分别记录：

- 安全工作树候选：规范相对路径、字节数、SHA-256 和 Git 状态；直接枚举也能发现被 ignore 的非排除源码。
- 安全 index 候选：独立的 mode/stage/字节数/SHA-256；同一路径部分暂存时，工作树与 index 的摘要分开，未合并 stage 也分别记录。没有读取出的 payload，不声称已保留暂存内容。
- dirty/untracked、删除 tombstone 与 rename 来源；HEAD/分支仅作来源，不包含 Git 历史，也不重建 staging。
- 绝对路径文字只报告所在文件与人工重定位审查类别，不输出文件里的绝对路径文本，不执行构建或依赖验证。

路径策略在读取前剪枝 .git、target、bootstrap/out、会话/环境目录、英文执行契约以及明确的秘密目录/文件；生成产物和归档另行排除。所有既存祖先及文件拒绝 reparse，检查相对路径的越界、ADS、设备名、控制字符和 Windows 名称。源链接只列缺口、不进入目标；发现源链接时整个 Git 层停用，防止 Git 自行遍历该链接。输出报告同样检查祖先和边界。

Git 查询不输出 diff、remote、凭据或原生 stderr。子进程清除继承的 GIT_*，禁用系统/全局配置、optional locks、fsmonitor、untracked cache、外部 attributes/excludes；不调用 hooks 或外部 diff。外部 gitdir/commondir/alternates、Git 元数据链接、include/worktree/extension/filter 配置使 Git 层停用并列缺口；普通安全工作树预览继续。不存在「查询失败就猜 index 已完整」的回退。

候选文本在内存中识别选定的 secret 键和常见令牌/私钥格式。命中后排除整个路径的全部工作树与 index stage，只记录路径、键名及原因；不记录值、命中行、字节数、hash、OID、blob 或补丁。按名称排除的文件在读取前就退出；未知二进制或超过 16 MiB 的候选进入待审排除。PNG/JPEG/GIF/ICO/LYBC 仍作源资源候选并检查可识别文本模式。检测规则保守且不穷尽，未命中不能证明无秘密。

预览依次采样两个根两次，比较允许发布的元数据，不自动重试到另一个时点。被排除的秘密字节不计算摘要，内部变动不在漂移检测范围；两次相同结果也不是原子同刻快照，不能冻结编辑器或 Cargo。输出中 complete_snapshot、atomic、source_payload_written、index_payload_written、restore_executed 始终为 false。Git 历史、环境、ACL/ADS 和其他排除项仍是缺口。

隔离验证：

~~~powershell
& .\verification\snapshot-preview\self-test.ps1
~~~

测试仅在 Qi target/verification/snapshot-preview/run-GUID 内创建临时 Git 仓库和合成内容，结果写在该轮 result.json，保留供核对。内部 preview-core.ps1 提供 fixture seam；正式 CLI 没有测试开关或扫描任意根的参数。测试不读取真实秘密、不打印合成测试值、不操作真实 Git staging，也不运行 Cargo。它不验证真实快照/复制/恢复，因为这些动作尚未实现或授权。

2026-11-12 本机隔离验证 **29 passed、0 failed**，见[该轮结果](../../target/verification/snapshot-preview/run-1df0dee89263475e8884fa86a64add89/result.json)。覆盖部分暂存、真实三路未合并 index、删除/重命名/未跟踪及 ignored 资源、两层秘密互斥排除、紧凑 JSON/凭据 URL、源漂移、外部 Git 布局/clean filter、源 junction 和报告不覆盖/越界。3 份 PowerShell 脚本 AST 检查通过。这 29 项属于工具隔离测试，不计入产品 Rust 测试；真实双根预览由总体验收另行记录。

需求版本 158 的后续[18 项缺口审阅](GAP_REVIEW.md)将 9 个键名命中分为语义同名、合成测试与凭据引用，并将 9 个未知二进制逐路径对照静态生成声明。它们继续保留原预览的排除状态；默认扫描规则、原预览和源/index payload 都未改变。[新增 8 项保守性守卫](../../target/verification/snapshot-preview/gap-review-b8f43363dff943a290d0bc442b8a5e41.json)单独统计，原 29 项 Git fixture 结果保留其执行时点。
