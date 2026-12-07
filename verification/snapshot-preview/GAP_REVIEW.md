# 真实快照预览的 18 处缺口审阅

日期：2026-11-12；本轮需求确认版本 158。输入是[原预览](../../target/verification/snapshot-preview-9d1aab3614c44317b9c53b37715be8fd.json)和[原摘要](../../target/verification/real-snapshot-preview-summary.json)：425 个工作树候选、42 个 index 版本、18 处缺口。该时点两轮清单相同、两真实 Git index 保持，但没有保存源码或 index payload。

本次结论：**9 处键名命中已有上下文解释；9 个未知二进制均与生成器声明的固定输入逐字节相同。18 项继续保持原预览的排除状态。** 未重录原预览、修改默认扫描器或增加 allowlist，未创建源码快照/恢复副本。本稿不包含秘密值、原始命中行、字节内容、hash 或 Git OID。

## 1. 键名命中分别处理

只读检查原命中位置的类型、调用、JSON 字段结构或工作流表达式，未执行文件。这里解释扫描命中的上下文，不能据此认证整文件和所有 index 版本都不含秘密；没有把任何文件直接移入可复制集合。

| 工作区/路径 | 识别结果 | 证据方式 | 将来可纳入的条件 |
| --- | --- | --- | --- |
| qi/.github/workflows/qi-regressions.yml | token 是凭据引用字段，引用 LYI_READ_TOKEN 和 github.token；该字段是表达式，没有内嵌实际注入值。具有凭据含义，不能笼统叫普通语法 token 误报 | 第 53 行只核对表达式形状、引用键名与非字面量条件；不读取环境、平台秘密或运行值 | 单独批准保留表达式源码，复核整个文件及各 index 版本无内嵌值；运行时注入值仍不采集，保留键名不代表拥有或验证凭据 |
| qi/crates/qi_frontend/src/lexer.rs | token 为词法 TokenKind 参数，属于语义同名命中 | 第 408 行类型及相邻词法操作，只报告语义与位置 | 审阅确切当前工作树及 index 的其他命中；不能全局放开 token 键 |
| qi/crates/qi_frontend/src/parser.rs | token 为解析器从词法序列取得的局部变量，属于语义同名命中 | 第 75、115 行表达式及 kind/span 使用，不输出匹配行或右值 | 精确审阅两层源码，保留语法 token 与凭据 token 区分 |
| qi/crates/qi_gomoku_app/src/engine.rs | token 为 CancellationToken 及其传递，属于执行控制对象 | 第 350、356 行动作上下文和后续取消检查，与受限执行控制类型交叉核对 | 对该路径/版本精确审阅；若增加配置或字符串必须重查；index 版本独立审阅 |
| qi/crates/qi_gomoku_app/src/engine/tests.rs | token 为执行取消测试中的 CancellationToken | 第 415、595 行及真实取消测试调用，只检查类型和用途 | 完整工作树/index 检查后显式纳入；不能因 tests 目录而跳过秘密检测 |
| qi/verification/snapshot-preview/self-test.ps1 | api_key 为运行时合成 fixture 的测试键，实际秘密值不在源码中 | 静态核对 fakeValue 的 GUID 合成来源及 fixture/策略断言用途；未运行文件、未输出合成值 | 可精确审阅该测试源；target 测试产物继续排除，不放行真实 api_key 配置 |
| shared/bootstrap/fixtures/expected-results-v0.json | token 为编译诊断定位断言，属于语义同名命中 | cases[1]/cases[2].additional_assertions[0].token 的 JSON 结构；同级为 operation、line、column、byte_offset；不输出字段内容 | 审阅完整字段结构和各 index 版本；只认可此诊断上下文，不能放开所有 token JSON 字段 |
| shared/crates/lyi_vm/README.md | token 为执行限额示例的 CancellationToken 对象 | 第 10 行及相邻 ExecutionLimits/取消调用关系，不输出示例匹配行 | 在示例和整个文件无其他秘密后显式纳入；README 扩展名不自动代表安全 |
| shared/crates/lyi_vm/tests/execution_limits.rs | token 为限额测试 helper 的取消参数 | 第 87 行 CancellationToken/ExecutionLimits 上下文 | 精确审阅当前源码与 index 版本，保留其他凭据检测 |

以上分为 7 个语义同名 token 上下文、1 个合成 api_key 测试上下文、1 个凭据**引用**上下文。最后一项不等于发现秘密值，也不证明将来注入的值不存在；本轮不读取或验证这些值。

## 2. 九个 .bin 是原始边界输入

九文件无 BOM、含 NUL，严格 UTF-8 解码均失败。7/9 字节不能作为完整 UTF-16 码元序列；三个 8 字节文件虽碰巧可解为可打印 UTF-16LE 字符，可解码性没有格式证明力。解析生成器 PowerShell AST、手动展开纯常量 hex 字符串及常量变量引用后，**九文件与各自声明的原始字节输入均逐字节相同**，没有运行生成器或转换文件。

生成器通过 From-Hex/Convert-Hex 得到原始 byte[] 再写二进制文件，用于文件 I/O 长度边界；没有文本编码调用将其声明为 UTF-16。以下每个文件均单独对照，不用同名或相同长度代替实际核对。

| shared 路径 | 当前识别 | 对照来源与证据 | 将来可纳入的条件 |
| --- | --- | --- | --- |
| bootstrap/fixtures-v0/inputs/seven.bin | 7 字节原始二进制 fixture，非完整 UTF-16 | fixtures-v0/prepare-fixtures.ps1 第 113 行，静态声明逐字节相同 | 仅批准该确切路径的生成规则/长度；复制前后和各 index 版本还须核对，默认 .bin 策略不变 |
| bootstrap/fixtures-v0/inputs/eight.bin | 8 字节原始二进制，UTF-16LE 可解码属偶然 | 同文件第 111–112 行常量及调用，逐字节相同 | 同上，不能按“8 字节可解码”放行任意二进制 |
| bootstrap/fixtures-v0/inputs/nine.bin | 9 字节原始二进制，非完整 UTF-16 | 同文件第 114 行，插值只引用固定常量，逐字节相同 | 同上，保留独立路径及声明，不用同名文件代替 |
| bootstrap/fixtures/data/input-7.bin | 7 字节原始二进制 fixture | fixtures/generate-fixtures.ps1 第 95 行，逐字节相同 | 对该路径/声明单独批准，核对每内容层；不扩展为整个 data 目录 |
| bootstrap/fixtures/data/input-8.bin | 8 字节原始二进制，不是已确认文本 | 同文件第 93 行，逐字节相同 | 同上，不通过强制 UTF-16 解码绕过秘密排除 |
| bootstrap/fixtures/data/input-9.bin | 9 字节原始二进制 fixture | 同文件第 94 行，逐字节相同 | 同上，复制/恢复仍需另行授权 |
| bootstrap/fixtures/inputs/seven.bin | 7 字节原始二进制 fixture | fixtures/prepare-fixtures.ps1 第 113 行，逐字节相同 | 对此独立路径/声明批准，不因与 fixtures-v0 同名省略检查 |
| bootstrap/fixtures/inputs/eight.bin | 8 字节原始二进制，偶然可解码 | 同文件第 111–112 行，逐字节相同 | 同上，当前 unknown-binary-review 排除保留 |
| bootstrap/fixtures/inputs/nine.bin | 9 字节原始二进制 fixture | 同文件第 114 行静态常量及插值，逐字节相同 | 同上，原预览不增加候选或改变 18 缺口计数 |

与固定生成常量相同解释了人工构造的非秘密用途，不形成任意二进制无秘密的通用证明。未来若把这些明确源输入加入新的候选策略，应先批准逐路径精确规则，内容变化时失效，不采用扩展名或整个 bootstrap 目录的广泛 allowlist。本轮没有建立该策略，也没有为排除文件记录 hash。

## 3. 保留边界和隔离守卫

原 preview JSON、摘要、425/42/18 计数和默认 policy_version=1 保持原时点。仅解释这 18 项，没有重新全根扫描、真实 Git 更新命令、共享源码修改、源码复制/恢复或秘密值输出。对实际 index 没有执行写操作，整体验收另核对其保留身份。

[gap-review-self-test.ps1](gap-review-self-test.ps1)加载现有扫描器并使用内存合成内容，验证默认策略继续排除语法 token、取消 token、凭据引用、合成 api_key、未知二进制及可解码 UTF-16 情况。**8 项守卫通过，0 failed**，见[独立结果](../../target/verification/snapshot-preview/gap-review-b8f43363dff943a290d0bc442b8a5e41.json)。它不修改 scanner、不读取这 18 个真实排除文件或秘密，输出只有检查名和状态，新 JSON 仅为元数据。

此前 29 项完整 Git fixture 用例本轮未重跑，保留原时点。新增 8 项守卫单独统计，不计入 Rust 产品测试，不宣称完成快照或恢复。
