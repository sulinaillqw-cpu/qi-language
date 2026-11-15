# PT-04～13：真实 Qi 业务语义矩阵

2026-11-14，需求 329 的独占新增验收范围。依据[产品 SPEC](../../../docs/config-checker/SPEC.md)和[PT 原表](../../../PRACTICAL_TOOL_ACCEPTANCE.md)，使用未替换 app_main 的真实 [main.qi](../../../apps/config-checker/src/main.qi)。测试为 [config_checker_semantics.rs](../../../crates/qi_app_runner/tests/config_checker_semantics.rs)，不修改原 config_checker.rs、旧 golden、业务 SPEC 或依赖。

**本轮定点已执行：11 passed、0 failed、0 ignored，Cargo 退出 0，无编译 warning。** 证据为[首跑日志](../../../target/verification/config-checker-semantics-first.log)；对应十六批报告全部与逐字固定预期相等。本页仅确认下述同机库调用语义验收，不扩大为独立交付、其他 PT 或性能通过。

## 范围及共同断言

十项 PT 分别有一个正常启用的 test，另有一个期望 JSONL builder 对已有三文件 golden 的自校验。合计十一个 tests、十六批、七十一个输入请求；这些分批请求不是一次超过 64 个输入的调用。所有固定输入为人工合成。

复用原 fixtures；[semantics](semantics) 新增八份规则、十份文本输入。数值逐值、BOM、CR、组合字符等测试用固定字面量生成字节，在本次独立 evidence 目录保存实际输入。Rust 只负责测试设置和固定预期比较，不从值推断业务分类，不解析规则或替代 Qi 检查。

每批保存规则/输入原字节、实际报告、逐字预期报告和各分组 usage，位置为 target/verification/config-checker-semantics-*。共享同一不可变 VerifiedProgram 编译结果，各 execute 拥有独立预算与 control；该测试选择无 deadline 以验证语义，不用它证明进程入口的 30 秒政策。时间字段不作性能结论。

每批共同断言：

- 真实报告字节与固定预期的完整 JSONL 相等，含 header、逐输入 diagnostic/file_result、最后 summary；不只搜索某个 code。
- UTF-8、无 BOM、仅 LF、末尾 LF；导出的 chunks 连接后与磁盘报告相等。
- Published、AppResult.exit_code、stdout 精确路径及一个末尾 LF、stderr 为空。这里验证库调用的 AppResult，不冒充独立进程 OS ExitCode 验收。
- 一次真实预检、读取次数为一份规则加全部请求输入；输出保护路径按原顺序覆盖规则和每个请求。
- processed=passed+failed，requested=processed+unreadable+not_checked；本矩阵 not_checked 恒为 0。只有 PT-10 为 partial/complete=false/退出 2；其他有业务问题的批次为 failed/complete=true/退出 1，全合法批次为 passed/complete=true/退出 0。
- 合成 canary 不得进入诊断、stdout 或 stderr。输入本身仍作为合成 fixture 保存；不处理私有值。

## 逐批精确计数

P/F/U 分别为 passed/failed/unreadable。每行 requested 为三者之和；processed=P+F。

| PT / case label | Requested | P | F | U | Diagnostics | 业务出口 |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| 04 / pt04-duplicates | 2 | 0 | 2 | 0 | 5 | failed / 1 |
| 05 / pt05-presence | 2 | 0 | 2 | 0 | 6 | failed / 1 |
| 06 / pt06-syntax | 4 | 0 | 4 | 0 | 4 | failed / 1 |
| 06 / pt06-literals | 1 | 1 | 0 | 0 | 0 | passed / 0 |
| 07 / pt07-blank-lines | 4 | 0 | 4 | 0 | 10 | failed / 1 |
| 08 / pt08-valid-encodings | 3 | 3 | 0 | 0 | 0 | passed / 0 |
| 08 / pt08-error-encodings | 3 | 0 | 3 | 0 | 9 | failed / 1 |
| 09 / pt09-bom-and-cr | 5 | 0 | 5 | 0 | 9 | failed / 1 |
| 10 / pt10-utf8-continues | 4 | 2 | 0 | 2 | 2 | partial / 2 |
| 11 / pt11-scalar-column | 1 | 0 | 1 | 0 | 1 | failed / 1 |
| 11 / pt11-tab-value-column | 1 | 0 | 1 | 0 | 1 | failed / 1 |
| 11 / pt11-no-normalization | 4 | 3 | 1 | 0 | 1 | failed / 1 |
| 12 / pt12-string-bounds | 9 | 4 | 5 | 0 | 5 | failed / 1 |
| 12 / pt12-empty-allowed | 1 | 1 | 0 | 0 | 0 | passed / 0 |
| 13 / pt13-bool | 10 | 2 | 8 | 0 | 8 | failed / 1 |
| 13 / pt13-int | 17 | 7 | 10 | 0 | 10 | failed / 1 |

本次运行后的独立静态复核解析了十六份实际 JSONL 和十六份 usage JSON，重新比对了磁盘实际/预期字节。合计 requested=71、passed=23、failed=46、unreadable=2、diagnostics=71；这些合计跨独立批次，不是一份报告。

| PT | 本次实际证据目录 |
| --- | --- |
| 04 | [pt04-115132-2](../../../target/verification/config-checker-semantics-pt04-115132-2) |
| 05 | [pt05-115132-0](../../../target/verification/config-checker-semantics-pt05-115132-0) |
| 06 | [pt06-115132-1](../../../target/verification/config-checker-semantics-pt06-115132-1) |
| 07 | [pt07-115132-3](../../../target/verification/config-checker-semantics-pt07-115132-3) |
| 08 | [pt08-115132-4](../../../target/verification/config-checker-semantics-pt08-115132-4) |
| 09 | [pt09-115132-5](../../../target/verification/config-checker-semantics-pt09-115132-5) |
| 10 | [pt10-115132-9](../../../target/verification/config-checker-semantics-pt10-115132-9) |
| 11 | [pt11-115132-8](../../../target/verification/config-checker-semantics-pt11-115132-8) |
| 12 | [pt12-115132-6](../../../target/verification/config-checker-semantics-pt12-115132-6) |
| 13 | [pt13-115132-7](../../../target/verification/config-checker-semantics-pt13-115132-7) |

每目录中的 case-label.jsonl 为实际报告，case-label.expected.jsonl 为固定期望，case-label-usage.json 为本次实际费用与出口。stdout/stderr 的精确值及 Published 由测试断言；本次没有另存这两个流的原字节文件。日志中的编译 4.30 秒、tests 0.40 秒只是该次 debug 定点耗时，不是 release 代表批次指标。

## PT-04：首次错误与重复

标准 rules.qrules。duplicate-invalid.qcfg 的固定诊断顺序为：

1. enabled 第一次值错误：KV_BOOL_TYPE，2:11，key=enabled。
2. enabled 第二次只报 KV_DUPLICATE_KEY，3:1，related=2:1。
3. retries 第一次值格式错误：KV_INT_SYNTAX，4:11，key=retries。
4. retries 第二次只报 KV_DUPLICATE_KEY，5:1，related=4:1。

没有 missing。新增 first-valid-duplicate-invalid.qcfg 首次 enabled=false，第二次 enabled=1，只有 2:1 的 duplicate、related=1:1；不额外报第二次的 Bool 类型错误。首次范围错误加后续合法重复仍由原三文件 golden 保留验证。

## PT-05：必需、optional、未知及大小写

presence.qrules 按 required_z、optional_x、required_a 的顺序声明；z 在 a 之前，故 missing 不能被悄悄排序。

| 输入 | 精确诊断顺序 |
| --- | --- |
| presence-unknown.qcfg | mystery 的 KV_UNKNOWN_KEY 在 1:1、2:1 各一次；随后 required_z、required_a 两条 KV_MISSING_KEY，位置均 null；不报 optional_x，不报 duplicate。 |
| presence-case.qcfg | Required_z 的 KV_UNKNOWN_KEY 在 1:1；随后 required_z 的 null 位置 missing。required_a 已出现，optional_x 缺失不报；键区分大小写。 |

未知行使用合成 canary 值；完整预期报告没有值字段，也没有 canary 文字。

## PT-06：独立语法输入与字面值

前三份独立输入的后续行都完整声明 app_name/enabled/retries；若错误行后停止，会多出 missing，完整报告比较会失败。

| 输入 | 唯一诊断 |
| --- | --- |
| no-equal.qcfg | KV_SYNTAX，1:1，key=null。 |
| empty-key.qcfg | KV_INVALID_KEY，1:2，key=null；第一列为空格，第二列是等号。 |
| invalid-key.qcfg | KV_INVALID_KEY，1:4，key=null；bad 后的空格非法。 |
| 生成的 nbsp-before-key.qcfg | KV_INVALID_KEY，1:1，key=null；开头 U+00A0 不作为 ASCII 空白裁剪，后续合法行仍完整检查。 |

literals.qrules 把值的长度约束设成精确长度，使“错误截断后也恰好合法”的假通过无法成立：

| literal-values.qcfg 的键 | 值语义 | 精确 scalar 数 |
| --- | --- | ---: |
| eq_hash | 第一个等号后的 a=b#c 完整保留，外围 ASCII Space/Tab 去除 | 5 |
| quoted | 引号是原文字的一部分 | 3 |
| internal | a 与 b 之间的空格保留 | 3 |
| nbsp | U+00A0、x、U+00A0 都保留 | 3 |
| valid.key-2、_under | 合法 ASCII 键的点、横线、数字、下划线 | 各 1 |

文件另含开头和缩进后的整行 # 注释；全部通过，零诊断。

## PT-07：空白不是 EOF

empty.qcfg、whitespace-only.qcfg、comments-only.qcfg 各有三条 null 位置 missing，顺序固定 app_name、enabled、retries。它们是完整 failed，不是 unreadable。

middle-empty-lines.qcfg 在第 2/3/6 行含空白或空行，第 4 行为注释；第 7 行 retries=+3 仍必须被检查，唯一 KV_INT_SYNTAX 为 7:9，无 missing。

## PT-08：换行等价

good.qcfg、good-crlf.qcfg、good-no-final-lf.qcfg 各自 passed，零诊断。另把原 bad-values 的同一逻辑内容生成 LF、CRLF、末行无 LF 三份，三份都固定得到：

- KV_INT_RANGE，3:11，key=retries。
- KV_DUPLICATE_KEY，4:1，key=retries，related=3:1。
- KV_UNKNOWN_KEY，5:1，key=extra。

除 file 显示标识外，诊断内容、逻辑行列和单文件计数相同。特别是无末尾 LF 的第五行仍完整处理。

## PT-09：BOM 与裸 CR

| 输入 | 精确预期 |
| --- | --- |
| 生成的 bom-first-duplicate.qcfg | 只在开头放一个 BOM。首次 app_name 合法且位置为 1:1；第二行 duplicate=2:1、related=1:1，唯一诊断。 |
| middle-bom.qcfg | 第二行开头 BOM 为普通非法键字符：KV_INVALID_KEY 2:1，随后 enabled 的 null missing；共 2 条。 |
| double-bom.qcfg | 只剥除一个 BOM，另一个导致 KV_INVALID_KEY 1:1，随后 app_name 的 null missing；共 2 条。 |
| bare-cr.qcfg | CR 在第一行第 13 scalar：KV_BARE_CR 1:13；该行不建立键存在性，随后 app_name 的 null missing；共 2 条。 |
| 生成的 bare-cr-at-eof.qcfg | retries=3 后直接是 CR，末尾没有 LF；KV_BARE_CR 3:10，随后 retries 的 null missing；共 2 条。 |

裸 CR 不成为新的逻辑换行，也不能因为位于 EOF 就当作 CRLF 剥除。以上所有问题均为可继续的业务语法错误，不是读取失败。

## PT-10：坏 UTF-8 后继续

按 bad-utf8.qcfg、after-invalid.qcfg、truncated-utf8.qcfg、after-truncated.qcfg 顺序请求。两份 after 输入复制 good 的原字节，均完整 passed。

两个错误输入各有一条 KV_IO_INVALID_UTF8，line/column/key 均 null，file_result=unreadable；正常文件均 0 诊断。summary 精确为 requested=4、processed=2、passed=2、failed=0、unreadable=2、not_checked=0、diagnostics=2，partial、complete=false、AppResult.exit_code=2。实际读取尝试为规则加四输入，共 5 次。

PT-07 同时区分了真正空文件：完整 failed 并列 missing，不是 unreadable。

## PT-11：手工标定 scalar 位置与规范化

生成的 unicode-before-cr.qcfg 第一行是以下 scalar 序列，第二行 s=ok：

| Scalar 列 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 字符 | Tab | s | Space | = | Space | 中 | 🙂 | e | U+0301 | CR | X |

唯一 KV_BARE_CR 在 **1:10**。CR 前是 9 个 scalar、10 个 UTF-16 code units、15 个 UTF-8 bytes，因此按 UTF-16 得 11、按字节得 16 都错误。Tab 只占一列；组合字符独立占一个 scalar。第二行建立 s 的存在性，不补 missing。

原 unicode-column.qcfg 配 string-3.qrules，唯一 KV_STRING_LENGTH 为 1:13，key=app_name；它单独验证 Tab 后值起点及四 scalar 长度。这个用例没有被当作“Unicode 字符之后列数”的充分证据。

scalar-one.qrules 要求长度精确为 1：中、🙂、预组合 é 分别通过；e 加 U+0301 为两个 scalar，唯一 KV_STRING_LENGTH 在 1:3。不能按 UTF-8 字节、UTF-16 单元、grapheme 或隐式 NFC 算长度。

## PT-12：String 的包含端点边界与空值

string-bounds.qrules 要求 v 长度 [2,3]。

| 输入 | Scalar 长度 | 结果及唯一诊断 |
| --- | ---: | --- |
| empty-value.qcfg | 0 | KV_STRING_LENGTH 1:3。 |
| below-lower.qcfg | 1 | KV_STRING_LENGTH 1:3。 |
| at-lower.qcfg | 2 | passed。 |
| at-upper.qcfg | 3 | passed。 |
| above-upper.qcfg | 4 | KV_STRING_LENGTH 1:3。 |
| empty-after-trim.qcfg，内容 v、Space、=、Tab、Space、Space | 0 | KV_STRING_LENGTH 1:7，即物理行末后一列。 |
| value-canary.qcfg | 超上界 | KV_STRING_LENGTH 1:3，合成值不回显。 |
| unicode-lower.qcfg | 2（中、🙂） | passed。 |
| unicode-upper.qcfg | 3（e、U+0301、x） | passed。 |

以上错误 key 都是 v；不会补 missing。另用 string-zero.qrules 的 [0,0] 和没有末尾 LF 的 v= 验证空值确实可合法，零诊断。

## PT-13：Bool / Int 逐值语法矩阵

每个值放在独立输入首行，避免重复键掩盖类型检查。Bool 规则仅声明 required b；Int 规则声明 required n、范围 [-10,10]，所有合法数值都在此范围，故此处失败必须是 grammar 分类，不能混成范围或 i64 溢出。

| Bool 值 | 预期 |
| --- | --- |
| true、false | 各自 passed。 |
| TRUE、True、FALSE、False、1、0、带引号的 true、空值 | 各自唯一 KV_BOOL_TYPE，1:3，key=b；不补 missing。 |

| Int 值 | 预期 |
| --- | --- |
| -3、0、3、0003、-0、-000、000 | 各自 passed。 |
| 单独负号、+3、1.0、1e0、1E0、空值、--1、1 2、全角数字１２、Unicode minus 的 −3 | 各自唯一 KV_INT_SYNTAX，1:3，key=n；不补 missing。 |

i64 两端点、表示溢出和规则边界属于 PT-14，本文件不据这些小整数用例宣布 PT-14 已完成。

## 执行与范围边界

本轮在取得 Cargo 独占窗口后执行以下定点命令，目标目录固定为 F:\qi语言\target\verification\continuation-329-build；完成后已释放 Cargo：

~~~powershell
$env:CARGO_TARGET_DIR = 'F:\qi语言\target\verification\continuation-329-build'
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' test -p qi_app_runner --test config_checker_semantics --offline --locked -- --nocapture
~~~

这不替代原三文件回归、其他 PT、release 性能、独立进程退出或第二台独立 Windows 机器验收。编译/运行失败、跳过、环境不足分别如实保留；未经执行的矩阵不能记通过。
