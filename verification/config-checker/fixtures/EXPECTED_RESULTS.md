# 合成业务输入与精确期望

日期：2026-11-13。这里记录由已采纳的[产品规格](../../../docs/config-checker/SPEC.md)和[产品方案](../../../PRACTICAL_TOOL_PROPOSAL.md)导出的验收预期，**不是运行结果**；实际编译、执行、发布及资源测量证据由集成验收另记。文件均为人工合成，不包含用户配置。

## 业务参数与宿主授权

`app_main` 接收以下原样业务参数向量，不含程序名：

~~~text
--rules rules.qrules --report-new validation.jsonl good.qcfg bad-values.qcfg missing.qcfg
~~~

宿主的 `--app-base` 指向本目录；精确读取授权分别覆盖 `rules.qrules`、`good.qcfg`、`bad-values.qcfg`、`missing.qcfg`；唯一新建输出授权覆盖事先不存在的 `validation.jsonl`。业务参数放在宿主的第一个独立 `--` 之后，不能使用旧实验参数 `--report`。这段是业务调用参数说明，不表示当前目录已存在可直接运行的发布版命令。

正常三文件预期：退出码 `1`；stdout 精确为 `failed: report saved to validation.jsonl\n`（其中 `\n` 代表一个 LF）；stderr 为空。stdout 应在报告实际发布成功后才交付。报告为无 BOM 的 UTF-8、仅 LF、每行一个 JSON 对象，包含末尾 LF。

完整预期字节放在 [original-three.expected.jsonl](original-three.expected.jsonl)。记录顺序固定为 header、good 的 file_result、bad-values 的三条 diagnostic 及 file_result、missing 的两条 diagnostic 及 file_result、summary，共十条 JSONL。报告不包含配置值或整行原文。

| 文件 | 位置 | 分类 | 关联位置 |
| --- | --- | --- | --- |
| good.qcfg | 无诊断 | passed，0 | 无 |
| bad-values.qcfg | 3:11 | KV_INT_RANGE | 无 |
| bad-values.qcfg | 4:1 | KV_DUPLICATE_KEY | 3:1 |
| bad-values.qcfg | 5:1 | KV_UNKNOWN_KEY | 无 |
| missing.qcfg | 2:11 | KV_STRING_LENGTH | 无 |
| missing.qcfg | null:null | KV_MISSING_KEY，key=enabled | 无 |

summary 的精确计数是 requested=3、processed=3、passed=1、failed=2、unreadable=0、not_checked=0、diagnostics=5，status=failed、complete=true。

`good.qcfg` 采用较短的合成内容而非方案中较长的注释示例，语义和上述输出相同；其他两个文件与方案的位置示例一致。不要凭原方案的 good 输入字节计算本 fixture 的 I/O 数量。

## 只改规则后的预期

将业务 `--rules` 改成 `rules-12.qrules`，同时精确授权此文件，其他输入与顺序不变。该规则仅把 retries 上界从 10 改为 12。

退出码仍为 `1`；stdout、stderr 与前例相同；报告精确为 [upper12.expected.jsonl](upper12.expected.jsonl)。只移除 bad-values 3:11 的 KV_INT_RANGE，重复诊断仍关联 3:1；bad-values 的 diagnostics=2，summary diagnostics=4，其他汇总计数不变。不要在第一次输出已存在的 validation.jsonl 上覆盖运行；每次应使用独立临时目录或新的宿主/业务输出目标，并相应调整 stdout 的路径预期。

## 读取、语法和位置变体

下表均以标准 `rules.qrules` 为规则，另有注明除外。位置为一开始的 Unicode scalar 列，Tab 计一列。报告中所述 `file` 使用业务参数传入的显示标识；若传绝对路径，不能再与上述相对路径 golden 逐字比较。

| 输入 | 预期 |
| --- | --- |
| good-no-final-lf.qcfg、good-crlf.qcfg、good-bom.qcfg | 各自完整 passed，0 诊断；分别覆盖无末尾换行、CRLF、单个开头 BOM。 |
| empty.qcfg | failed；依规则顺序报告 app_name、enabled、retries 三条 KV_MISSING_KEY；全部位置 null。 |
| duplicate-invalid.qcfg | failed；enabled 第一次值报 KV_BOOL_TYPE，第二次只报 KV_DUPLICATE_KEY；retries 第一次值报 KV_INT_SYNTAX，第二次只报 KV_DUPLICATE_KEY；不补 missing。 |
| unknown-repeated.qcfg | failed；两个 extra 行各报一次 KV_UNKNOWN_KEY，不报 duplicate；retries=-0 合法。 |
| syntax.qcfg | failed；值内后续 `=` 和 `#` 保留；第三行缺等号、第四行空键、第五行非法键各一条诊断；retries=0003 合法。 |
| bare-cr.qcfg | 含裸 CR 的逻辑行报 KV_BARE_CR，不能把它当作另一行；该行不建立已见键，结束后按规则补真实 missing。 |
| middle-bom.qcfg、double-bom.qcfg | 仅去掉文件最初一个 BOM；其余 BOM 留在原逻辑行，按真实位置产生 KV_INVALID_KEY；不能悄悄规范化。 |
| unicode-column.qcfg，配 string-3.qrules | app_name 值有四个 scalar（含一个组合字符），上界三；唯一 KV_STRING_LENGTH 在 1:13，不能按 UTF-16、UTF-8 字节或显示宽度计列。 |
| i64-min.qcfg、i64-max.qcfg，配 i64.qrules | 各自完整 passed，分别覆盖 i64 两个端点。 |
| i64-overflow.qcfg，配 i64.qrules | KV_INT_OVERFLOW，区别于已成功解析后才判断的 KV_INT_RANGE。 |
| bad-utf8.qcfg、truncated-utf8.qcfg | 各为 unreadable，KV_IO_INVALID_UTF8，位置和 key 为 null；继续后续输入，汇总 partial、complete=false、退出 2。 |
| 事先未创建且已精确授权的输入路径 | unreadable，KV_IO_NOT_FOUND；不把缺失输入算 passed；继续后续输入，最终 partial。此目录故意没有伪造的 missing-file fixture。 |
| 未授权的输入路径 | 由通用 I/O 返回 Denied，业务映射 KV_IO_DENIED；不能通过错误类别探测其存在性。 |

每份请求都应有 file_result，且恒有 `processed=passed+failed`、`requested=processed+unreadable+not_checked`。不可读文件不增加 processed。已因规模停止的当前/后续输入用 not_checked；不可把已经停止的输入重新算成 failed 或 passed。

## 无报告失败与新增分类

`bad-rules.qrules` 首条有效行为 `rules 2`。规则无效应退出 `2`、stdout 为空、`OutputPlan::None`，不读取任何输入，不发布请求报告；stderr 带规则显示路径及真实 1:1 位置。还需由集成测试生成列数、类型、上下界、重复规则键等变体，验证都发生于输入读取之前。

参数缺失/重复/未知、超过 64 个输入、输出预检失败，也应退出 `2` 且无报告。输出存在、与输入/规则相冲突、权限或路径策略失败，由通用预检结果分类；业务不得伪造 Clear 取得文件读权限。预检成功仍不保留目标，最终发布必须重验并保持不覆盖。

实现首次固定的额外业务分类为 KV_SYNTAX、KV_INVALID_KEY、KV_BARE_CR、KV_LINE_TOO_LONG、KV_BOOL_TYPE、KV_INT_SYNTAX、KV_INT_OVERFLOW；读取类别为 KV_IO_NOT_FOUND、KV_IO_DENIED、KV_IO_INVALID_PATH、KV_IO_UNSUPPORTED_PATH、KV_IO_NOT_REGULAR_FILE、KV_IO_CHANGED、KV_IO_INVALID_UTF8、KV_IO_TOO_LARGE、KV_IO_FAILURE。它们不占用 QI/LYI 诊断号。

## 打包及候选规模策略的验收接口

真实 Qi 源码保留 `report_new`、`report_put`、`json_quote`、`report_finish`、`finish_record`、`append_record` 函数。可在仅测试的应用源码中替换 app_main，调用这些函数构造一条超过 64 KiB 的 JSONL 记录；无需用 Rust 代做业务转义或切块。String 不超过 65,536 个 UTF-8 字节，非末 chunk 至少 65,533 字节；chunk 边界可跨 JSONL 记录，不能插入或移除字符。

报告会先以有界片段构建一条 Record，再整条加入跨记录的 packer。为所有请求的 file_result 和最终 summary 提前预留报告字节；遇到 1 MiB 报告上限时不加入那条诊断，保留已有完整记录并以 partial 完成。不能输出半条记录或把截断报告当完整 JSONL。若必需的 file_result 自身已放不下，输入读取前无报告退出。

本轮业务实现显式采用的待测工程策略为：64 输入、128 规则、4,096 scalar/行、1,000 诊断、成功解码输入总字节 1 MiB、报告 1 MiB；单次读取的 64 KiB 由通用 I/O profile 限制。读取失败的数据量也由宿主总 I/O 预算控制，业务不能从 ReadText::Err 获得或猜测读取字节数。集成 profile 为“规则 64 KiB + 输入 1 MiB + 首个超额探测 64 KiB”保留 1,179,648 字节只是本轮实验参数，尚不表示性能或全规模通过。

达到第 1,000 条诊断后，如果再没有新问题，可继续完整检查；只有再需要诊断时才停止。超过行长、总输入、诊断或报告策略的路径应产生 partial/not_checked，并保持完整计数关系；不是用 assert 终止后丢失报告。所有实际资源费用和代表批次性能仍以集成测量为准。
