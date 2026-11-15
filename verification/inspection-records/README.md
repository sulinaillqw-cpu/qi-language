# 巡检记录共用验收夹具与成本记录

基线为 `docs/inspection-records/SPEC.md` 与 `ARCHITECTURE.md` 的 2026-11-14 推荐规则。Qi、Go、C# 共用 `fixtures/manifest.json` 中的输入、操作序列及独立期望文件。

## 执行独立夹具校验

在 Windows PowerShell 中执行以下命令，需要 Python 3.10 或以上版本与标准库。

```powershell
py -3 'F:\qi语言\verification\inspection-records\fixtures\validate_fixtures.py'
```

校验器只读取夹具，退出码 0 表示全部参考契约检查通过，退出码 1 表示检查失败。它以自己的位置定位文件，可从任意工作目录启动。启动参数 `-O` 会禁用 Python 断言，校验器会拒绝该模式。

本次在 Python 3.14.3 中执行得到以下输出。

```text
PASS 74 snapshot fixtures, 4 operation suites, 25 operation steps
Reference contract fixture consistency only. Product execution status is recorded separately.
```

校验器使用独立 Python 内存模型检查夹具自身的一致性。Qi 产品现已通过严格 JSON 和实际 Qi VM 执行全部 74 快照与 25 操作步，结果见 `target/verification/maturity-qi-final-tests.log` 的 `product_fixtures`。

Go 与 C# 已分别通过独立业务实现执行同一份 manifest 和静态期望文件。每种实现各运行三个真实子进程样本，每个样本覆盖 74 快照和四组 25 操作步，共 99 项检查。六份报告合计 594 项通过、0 项失败，正式需求版本为 382，变更事件为 381。拒绝项核对具体错误码与错误层，接受的快照核对规范化结果，每个操作步核对完整已提交状态，筛选与导出另核对独立期望输出。证据见[最终对照结果](../../target/verification/inspection-comparisons-381-final-second/result.json)及[对照说明](comparisons/README.md)。

本轮 Go、C# 覆盖严格 UTF-8 JSON 与内存中的新增、编辑、AND 筛选、导出、恢复替换和取消草稿。SQLite 事务、会话冲突、崩溃恢复、Windows UI、Android UI 和平台安装包仍待各自实现与验收，对应成本继续待采集。

需求379增加了严格协议、SQLite持久化、预览绑定、取消门限、多会话冲突及真实子进程中断恢复。Windows发布版与Android API35模拟器已完成实际界面与文件选择器验收。跨端交换逐字段核对中文、emoji、状态、编号和精确CRLF。100/1000条容量及资源计数已实际测量。交付、环境边界和原始证据见[双平台记录](../../docs/inspection-records/PLATFORM_DELIVERY_379.md)，P0历史结果见[P0_RESULTS.md](../../docs/inspection-records/P0_RESULTS.md)。真实工时继续采用实际采集值。

## 夹具结构与覆盖

| 路径 | 内容 |
| --- | --- |
| `fixtures/manifest.json` | 输入路径、有效或无效预期、错误层级、IR 编号和四组操作序列 |
| `fixtures/snapshots/*.json` | 正常、字段边界、编号、类型、版本、结构和容量数据 |
| `fixtures/raw/*.bytes` | 直接生成的坏 UTF-8、截断 JSON、重复键、非 JSON 数字和孤立 surrogate 字节 |
| `fixtures/expected/*.json` | 静态期望快照和筛选列表，执行时直接逐字段比较 |
| `fixtures/validate_fixtures.py` | 标准库解析器、参考业务模型与只读校验入口 |
| `COST_RECORD.csv` | 三种实现共 21 行分阶段总成本记录，未实测字段留空或 pending |
| `comparisons/` | Go、C# 独立业务实现、共用运行脚本与实际结果说明 |

74 个快照夹具包含 10 个有效输入和 64 个无效输入。正常数据覆盖空库、中文、emoji、组合字符、前后空格、Tab、CRLF、多行备注、乱序记录、编号间隙、i64 上界和 1000 条容量。

字段边界覆盖标题 120/121、类别 40/41、备注 2000/2001 个 Unicode scalar，并单列组合字符计数、ASCII 空白必填值、CR/LF、U+0000、错误字段类型和孤立 surrogate。编号负例覆盖重复 id、非正 id、id 上界、next_id 非递增、整数溢出、浮点数、字符串和布尔值。协议负例覆盖根与记录的未知键、缺字段、重复键、转义后相同的重复键、错误版本和非法状态。1001 条数据用于验证容量拒绝规则。

四组操作序列共有 25 步，检查新增固定 open、递增编号、编辑双向状态转换、失败保持原状态、取消表单草稿、区分大小写的标题包含、类别与状态相等、AND 组合、清空筛选、全库导出、整库恢复替换、恢复后新增、编号耗尽和容量耗尽。`import_replace` 表达 v1 全库恢复替换的纯状态语义。`cancel_draft` 表达表单取消时保持已提交状态，传入的草稿用于固定测试场景。

标题和类别只把 ASCII 空格及 Tab 组成的字符串视为必填空白，U+00A0 按当前规范属于合法 scalar，已有单独有效夹具。组合字符分别计数。JSON 中合法代理对由解析器还原成单个 scalar，孤立代理码点在输入层拒绝。原始 `.bytes` 文件由明确的测试字节生成。

`expected` 下的快照以 id 升序保存。输入记录顺序可以变化，校验器验证后排序，再与独立期望文件比较。所有操作步骤同时指定预期已提交快照，拒绝步骤也会逐字段确认状态与 next_id。

manifest 中输入层错误码用于定位夹具失败原因，例如 `DuplicateJsonKey` 和 `InvalidInteger`。宿主可将这些原因映射到 `invalid_input` 并保留夹具编号。业务层的 `DuplicateId`、`InvalidNextId`、`IdExhausted`、`InvalidTitle` 等按基线建议规则检查。为跨语言比较绑定实现时，应记录错误映射及构建身份。

## 成本记录方式

`COST_RECORD.csv` 为带 UTF-8 BOM 的 CSV，可用 Excel 或标准 CSV 工具打开。每种实现预置以下七个阶段。Qi 的工具环境、业务、宿主、调试、打包及开发机/模拟器目标验收采用需求 379 的实际证据。总表按已采集证据逐阶段汇总，未实测字段继续留空或 pending。

Go 与 C# 的独立对照成本表已登记各自业务阶段的工具环境、源码与二进制身份、源码行数、实际构建耗时，以及三个样本的进程耗时和程序内部耗时。源码行数包含业务代码、夹具适配器和项目元数据，活跃人工工时未采集，`active_hours` 均留空。该表保存在[最终对照成本记录](../../target/verification/inspection-comparisons-381-final-second/cost-record.csv)，工具准备和缓存条件见同目录[环境记录](../../target/verification/inspection-comparisons-381-final-second/environment.json)。SQLite、UI、平台交付及新增字段变更的成本需在对应阶段实际完成后采集。

| phase | 登记范围 |
| --- | --- |
| `environment_setup` | SDK、编译器、目标环境准备 |
| `business_logic` | 字段、编号、状态、筛选与快照规则 |
| `host_framework_adapter` | 语言与运行时补充、宿主、框架、跨平台桥接和存储适配 |
| `debugging` | 缺陷定位、修复与回归检查 |
| `packaging` | Windows 安装包、Android APK 与构建配置 |
| `target_acceptance` | 目标机安装、交互、保存、重启与跨端数据验收 |
| `followup_add_field` | 三种实现采用相同新增字段变更后的后续成本 |

列名包含 implementation、phase、status、requirements_baseline、source_revision、environment_id、device_target、active_hours、code_added_lines、code_changed_lines、dependency_changes、build_identity、change_summary、evidence_path、recorded_at、notes。

开始记录时，填写真实环境与源码基线，环境证据应能查到操作系统、设备、编译器或 SDK 版本。`active_hours` 填实际活跃工时，等待时间可以在 notes 单独登记。代码量同时保留统计范围与证据。依赖和构建列填写实际采用的版本或可追溯标识。每次后续变更追加记录，并关联变更内容与证据位置。

Qi 首次交付所需的语言、运行时和宿主新增工作计入 Qi 成本。Go 与 C# 的现成库、控件和构建支持同样记录依赖与适配工作。工时留空表示尚未测量，填写 0 时需有实际证据。共用夹具的准备工时也应按真实记录登记。
