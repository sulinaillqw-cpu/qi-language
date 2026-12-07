# 精确文件授权、通用启动与输出预检设计

2026-11-13，需求 **301 ready** 的文档设计产物。用户已选择采纳 List V1 和报告预检 B；本页细化通用启动、精确能力、固定预检结果和验收范围。**下列 flags、私有预检记录及新增 API 形状是本轮设计建议，尚未实现，也不是用户另行指定的接口。** 对应实施切片仍须冻结实际文件、owner、费用和平台接受集合。本页不授权源码实现，不修改业务 SPEC，也不把设计验收记作通过。

[系统契约草稿](../../QI_SYSTEM_CONTRACT_DRAFT.md)是这些候选 API 的统一入口；本页供其引用，不定义同名异义接口。现有依赖见[List V1](LIST_V1_DESIGN.md)、[本地 I/O 验收范围](LOCAL_IO_ACCEPTANCE_SCOPE.md)与[交付顺序](POST_V3B_DELIVERY_ORDER.md)。数字、算法成本和测量安排统一见[资源预算 worksheet](LIST_V1_RESOURCE_BUDGET.md)。

## 1. 通用启动参数与业务 argv

以下为**未来命令示意，当前通用 runner 和这些选项尚未实现，不能运行**。Rust 只解释第一个独立 `--` 之前的通用选项：

~~~text
qi-config-check.exe --app-base F:\checks --allow-read-file rules.qrules --allow-read-file good.qcfg --allow-read-file missing.qcfg --allow-new-utf8 validation.jsonl -- --rules rules.qrules --report-new validation.jsonl good.qcfg missing.qcfg good.qcfg
~~~

| 通用项 | 建议接受集合 |
| --- | --- |
| `--app-base <ABS_DIR>` | 必须恰好一次；现有本地绝对目录。本批所有相对路径只相对这个固定基准，不跟随随后进程 cwd 的变化 |
| `--allow-read-file <PATH>` | 零或多次；每次只授权一个精确文件位置，不授权目录树。同位置重复 grant 可在内部去重，但每个原始选项仍计入参数/解析额度 |
| `--allow-new-utf8 <PATH>` | 零或一次；只授权一个精确最终目标。授权不要求目标在登记时已经存在，也不允许从同一父目录另选文件名 |
| 第一个独立 `--` | 必须存在；是唯一宿主/业务边界。其后所有项原样成为 Qi argv，后续 `--` 也属于业务参数 |

解析规则建议固定为：

1. 仅接受表内完整名称和“选项、一个独立值参数”的形式；首版没有短名、别名或 `--name=value` 形式。
2. 未知通用选项、重复 `--app-base`、重复 `--allow-new-utf8`、缺值、边界前裸参数或缺少边界均明确失败；不尝试猜测为业务选项。取值位置遇到独立 `--` 或以 `--` 开头的 token 视为缺值；以此开头的实际文件名可写成 `.<separator><name>` 或绝对路径。
3. 原始选项/参数数和字节在去重前计量。重复读 grant 不是无界输入的豁免。
4. argv 不含程序名，不把 OS 已拆开的参数重新拼接、分词或执行。空字符串、顺序、重复项及参数边界全部保留。上例两次 `good.qcfg` 必须让 Qi 看见两次；grant 内部去重不改变业务请求顺序。
5. 所有参数在进入 Qi 前检查是否能无损表达为 Unicode；不得用有损转换替换非法序列。UTF-8 参数字节和 Qi 字符串 scalar 操作是不同单位。
6. runner 不插值环境变量、不展开通配符、不读取隐含环境授权。调用 shell 在启动进程前的处理不属于 runner 的重新解释。

`--rules`、`--report-new`、业务文件个数和选项重复是否构成业务用法错误，都由 Qi 解释。通用宿主不能从边界后的参数推导 read grant、输出目标或业务角色。项目目录、进程 cwd、可执行文件所在目录和环境变量都不自动赋予读写权限。没有输出 grant 可以运行只读应用；没有输入 grant 就没有默认文件读权限。

### 有效产品调用的参数包络

按当前**待测规模候选**，64 个业务输入加一份规则最多对应 65 个不同读位置；这些数字不是已冻结 AppLimits：

~~~text
业务 argv = --rules 的两项 + --report-new 的两项 + 64 个输入 = 68 项
通用 argv = base 两项 + 65×读授权两项 + 输出授权两项 + 分隔符一项 = 135 项
原始 argv = 135 + 68 = 203 项，不含程序名
~~~

这里计算的是该规范形式下的有效调用，不是任意无效/重复调用的无限上界。原始参数和原始 grant 必须另设显式额度。这个计算也不允许宿主通过识别业务规则来检查“哪一个是第 65 个输入”。

同形式含 133 个路径 token：通用 base 1、read grant 65、output grant 1、业务规则 1、业务报告 1、业务输入 64。固定选项 UTF-8 字节为 `10 + 65×17 + 16 + 2 + 7 + 12 = 1,152`。若资源 worksheet 以每路径 4,096 UTF-8 字节作为待测政策提案，则该形式参数文本最多 `133×4096 + 1152 = 545,920` 字节；不含程序名、OS 参数内存布局、终止符或 allocator 开销。4,096 路径字节不能来自“4,096 scalar 行长”，也不等于 OS 的 MAX_PATH。最终阈值以[资源 worksheet](LIST_V1_RESOURCE_BUDGET.md)和真实测量为准。

## 2. 不可变精确能力与 LocationKey

能力在通用请求被接受时建立，此后不可由 Qi 参数、文件内容、服务返回值或重试增加。建议公共描述与平台状态分工如下：

- 共享 `AppCapabilities` 表达固定绝对基准、精确读位置集合、零或一个新 UTF-8 输出位置，以及本批不可混用的绑定身份；只读，不提供 Qi 可调用的添加授权方法。
- runner 将该描述解析为平台能力状态，持有必要目录/文件身份、路径键和私有预检记录。Windows HANDLE 不成为共享 VM 公共类型。
- 共享调用和具体文件服务必须核对同一份 capabilities/批次绑定，不能分别从业务 argv 重建两份范围。构造入口与绑定核对的具体 Rust API 在相应实施登记冻结。
- 输出 grant 是一个精确目标。绑定父目录只是为该目标创建本批唯一临时文件、写入、无覆盖发布和识别清理所必需的权限；没有一般目录写、创建父目录、任意删除或即时 `sys_write` 能力。

### 缺失位置也能被授权

不能仅以 `canonicalize` 成功或“启动时打开成功的文件”建立 allowlist。建议区分显示文本、存在性无关的受限词法位置键，以及获准后核验的真实平台身份：

~~~text
请求显示文本
  → 固定绝对基准下的受限路径解析/词法位置键
  → 精确 grant 匹配
  → 在已获准范围内打开/核对实际目录及文件身份
  → 普通文件检查、配额预检、有界读取与变化检测
~~~

`LocationKey` 是上述位置/身份模型的内部设计名称，**不是已经实现的 API**。它必须能表示缺失叶子和缺失尾部路径，不能因为缺失而没有授权键。对未授权请求不得先探测文件存在性；对已授权合法位置：

| 情况 | 读取结果边界 |
| --- | --- |
| 叶子文件或必要父目录不存在 | `ReadText.Err(IoError.NotFound(display_path))`；不能转换为 Denied |
| 请求位置没有 read grant | `ReadText.Err(IoError.Denied(display_path))`；不因它恰好存在便放行 |
| 已授权位置无读取权限 | 普通 Denied，可由 Qi 记录 unreadable 并继续其他输入 |
| 路径语法非法/路径种类未支持 | 对应 InvalidPath/UnsupportedPath；不是空文件 |
| 真实对象不是普通文件或检测到变化 | 对应 NotRegularFile/Changed，按已冻结的平台保证处理 |
| 控制、内部工作/执行额度或能力生命周期失败 | 终止 `AppFailure`，不包装成可吞掉的普通文件错误 |

本建议授权的是精确位置，不承诺启动瞬间的文件内容快照。存在文件的真实身份与读前/后变化仍需实际句柄验证。路径前缀匹配、显示文本相同或自行 Unicode 小写化都不足以证明身份。

### Windows 支持集合仍须平台验证

首版建议从经过验证的本地磁盘文件系统开始，可把本地 NTFS 作为首个待验目标；当前不能登记成已支持。建议输入语法允许已冻结的相对路径和盘符根绝对路径，拒绝盘符相对 `X:foo`、根相对 `\foo`、UNC、设备/特殊路径、用户提供的设备前缀、ADS、NUL、通配符、DOS 保留名及未获支持的尾部点/空格等歧义。`.`/`..` 的词法规约必须 checked、有界且不跨越卷根；基准目录本身不是目录树 grant。

路径显示不做隐含 NFC/NFKC 归一化。大小写比较、case-sensitive 目录、组合/分解字符、补充字符、8.3 名称、盘符/卷别名、实际文件 ID 和缺失尾部的等价性，均须由支持文件系统的实际规则核验，不能用 Unicode `to_lowercase` 代替。无法证明安全等价的别名/形态应拒绝为 UnsupportedPath，而不是猜测不冲突。

所有祖先/叶子的 symlink、junction 或 reparse 接受集合，目录句柄绑定、共享模式、父目录替换及打开后身份比较必须逐项测。拒绝链接不等于已经证明没有竞争；只做 `Test-Path` 后 rename 仍不满足最终发布保证。不得为追求所谓硬期限而声称合作 token 能抢占 OS 阻塞调用。

## 3. 预检 B 的固定系统接口

以下是本轮待冻结接口形状，**均未实现、不可调用**：

~~~text
sys_preflight_new_utf8(path: String,
                       protected_paths: List<String>) -> OutputPreflight

OutputPreflight = Clear | Err(OutputError)

OutputError = ParentNotFound(String)
            | Denied(String)
            | InvalidPath(String)
            | UnsupportedPath(String)
            | NotDirectory(String)
            | AlreadyExists(String)
            | ProtectedPath(String)
            | Changed(String)
            | IoFailure(String, Int)
~~~

OutputPreflight/OutputError 是与 ReadText/IoError 并列的固定专用名义类型，不引入通用 Result，不扩张旧 ResultInt，不以 String/Bool 代替受检结果。系统类型名、调用名与冲突规则随 prelude 统一保留。所有 String 错误载荷都是请求显示标识；IoFailure 的 Int 仅为可记录代码，不携带任意 OS 消息、配置值或文件整行。

预检使用同批 control 和工作计量，依次进行有界参数/路径检查、精确输出 grant 核对、保护集合核对、父目录与目标状态检查。先拒绝不获准的目标，不能借预检探测任意路径。保护冲突包括缺失或尚未读取的位置，不能只比较已打开的普通文件。

`Clear` 仅表示本次实际检查观察到允许、新目标不存在且没有已知保护冲突：

- 不创建目标、临时文件或占位文件，不锁定文件名，不消耗最终发布机会。
- 不保证磁盘空间、之后的权限、目录或目标状态不变，也不代表掉电持久性。
- 不包含句柄、能力或可交给最终发布器的授权 token。
- Qi 可按系统类型规则构造同 schema 的 Clear；该值本身不证明执行过 OS 检查。

普通输出路径错误返回 `OutputPreflight.Err`。取消、期限、检查工作/路径容量超限及能力生命周期错误必须走终止 AppFailure。常规错误不能重置控制或退款已发生的工作。

## 4. 宿主私有成功记录与首读闸门

当 generic 请求明确给出一个输出 grant 时，该 grant 带有通用义务：**任何首次 `sys_read_utf8` 之前，必须真实预检本批授权的输出目标成功**。这让配置检查器能够保持“参数和报告路径检查 → 读取规则”的既有业务顺序，同时宿主仍不识别规则文件角色。

具体 OS 服务持有私有预检记录，候选绑定内容为：

~~~text
本批 AppControl 身份
本批 immutable AppCapabilities 身份
唯一输出 LocationKey 与已核验父目录身份
保护基线 P0 = 完整 read allowlist ∪ 本次 Qi 传入的保护路径
真实检查完成且控制/额度检查通过的成功事实
~~~

该记录不是 Qi 值，不加入 schema，不从 AppResult 或可构造的 Clear 恢复。只有真正的受检系统调用完成检查才能写入；失败、取消、超限或检查尚未完成都不得建立成功记录。跨运行记录、外来 schema 的值、其他输出路径的检查均不能替代它。

建议首读边界固定为：同批 control/计量检查 → 核对本批成功记录 → 精确 read grant 检查 → 实际文件操作。存在输出 grant 而记录缺失或绑定不匹配时，终止为候选 `AppFailure::OutputPreflightRequired`；这是通用失败类别，不占新诊断号，不伪装成 ReadText.Err(Denied) 让 Qi 吞掉后继续。

所有获准读取的位置本来就在 P0，后续 read attempts/read-set 增加的是请求与实际身份事实，不要求每读一文件便重做预检。首读前若扩大显式保护基线，旧记录不适用于新基线，须重新核对并更新成功记录；重新成功前首读仍受阻。首读后新增的保护路径立即并入累计集合，并在最终发布前完整重验，不能把较小集合的记录当作较大集合已检查。所有调用仍受同批次数与工作上限约束。

记录只证明顺序和当次观察，不能保证首读时目标仍不存在；目标抢先创建或目录变化由最终完整检查处理。无输出 grant 的只读应用不启用首读闸门。无效业务参数可以不读文件，直接返回 `AppResult` 和 `OutputPlan::None`；规则读取后发现无效，也可返回 None，不为满足 grant 而创建报告。

## 5. 全部显式输入保护与最终发布

建议最终集合统一为：

~~~text
P_final = 完整 immutable read allowlist
        ∪ 预检累计保护路径
        ∪ OutputPlan.protected_paths
        ∪ 全部 read attempts
        ∪ 实际 read-set 的文件身份
~~~

完整 allowlist 包含从未读取、缺失或最终 not_checked 的授权位置。Qi 仍须在早期预检及最终计划中提供规则与**全部显式业务输入**，不能只列成功读取的项；这一覆盖完整性须在 Qi 职责验收中审阅。重复业务路径可在宿主保护集合内部去重，不能改变业务请求及报告顺序。

额外 protected_paths 只增加保护，不新增读取权限。对于没有 read grant 的外部保护路径，仅允许有界词法位置比较；**不得通过打开、stat 或任意 canonicalize 探测外部未授权对象**。需要真实身份的操作只能发生在已有能力范围内。无法安全判断的路径形态按平台策略拒绝，不静默漏保护。

AppResult 返回后，不能将曾经的 Clear 或私有记录当作发布许可。即使早期检查成功，最终仍须重新验证完整计划、精确输出授权、保护集合、目标缺失、父目录绑定、实际身份和同批控制/额度，然后才创建同目录本批唯一 create-new 临时文件，原序写出 UTF-8 chunks。无 BOM、分隔符、换行或 JSONL 记录由宿主补造。

保留[系统契约](../../QI_SYSTEM_CONTRACT_DRAFT.md)的状态机：

~~~text
Pending：计划/能力/保护/额度验证，唯一临时文件写入
  -- 同一个 AppControl gate 最后检查并授权一次发布 --> Publishing
Publishing -- 一次实际平台无覆盖发布 --> Published / Failed / PublicationUnknown
~~~

抢先创建最终目标必须失败并保留既有字节。发布授权之前取消/超限回报 NotPublished；授权之后的晚到控制事件不能把已经发布的文件改报为“取消且没有文件”。成功发布与发布授权是不同阶段；终端输出失败也须保留 Published 事实。平台结果不确定时记录 PublicationUnknown，该验收不能算通过。

失败清理仅识别本批已知临时身份；不递归删除、不删除输入/既有报告，不清理未知文件，清理失败明确记录残留。预检没有创建文件，故不能把“撤销预检”实现成删除目标或临时文件。

## 6. 共享 API、同 schema 与类型图

以下为候选 Rust 表面，**不是现有可编译/可调用 API**：

~~~rust
pub struct AppRunOptions<'a> {
    pub limits: &'a AppLimits,
    pub control: &'a AppControl,
    pub capabilities: &'a AppCapabilities,
}

pub trait AppServices {
    fn read_utf8(
        &mut self,
        path: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<ReadText, AppFailure>;

    fn preflight_new_utf8(
        &mut self,
        path: &str,
        protected_paths: &[String],
        context: &mut AppIoContext<'_>,
    ) -> Result<OutputPreflight, AppFailure>;
}

pub fn run_application(
    program: &VerifiedProgram,
    argv: &[String],
    services: &mut dyn AppServices,
    options: AppRunOptions<'_>,
) -> Result<AppResult, AppFailure>;
~~~

本轮建议把尚未实现的 AppRunOptions 从两字段明确调整为三字段，并把草稿候选 AppReadContext 更名为 AppIoContext；这是候选设计修订，不是声称现有公共 API 已经变更。旧五字段 ExecutionLimits、旧 main()Unit、标量 CLI、bounded 与 Print/Println/read_line 行为保持现有约定。

| owner | 归属与约束 |
| --- | --- |
| 共享 `lyi_vm` | AppRunOptions、AppLimits、AppControl、AppCapabilities、AppIoContext、有限 AppServices、Rust 结果 DTO、AppFailure 与 run_application；VM 不依赖 runner，不持 OS 发布实现 |
| 共享执行器 | 从同批计量借出 AppIoContext；同 schema argv/系统结果构造、内建调用与 AppResult 完整验证；不允许宿主公开重建/清零 context |
| Qi frontend | 显式 application 分析入口、同一系统 prelude、`app_main(args:List<String>)->AppResult`、受控编译适配；旧入口仍要求原 main |
| 通用 runner | 通用参数、不可变能力的实际绑定、严格文件读取、真实预检与私有记录、读集合、临时写入和无覆盖发布；不解释业务 argv |
| 配置检查器 Qi | 业务参数、全部保护路径、预检发生在读规则前、规则/输入检查、partial、诊断、汇总、JSONL chunks 与业务退出码 |

AppIoContext 的计量包含读取和输出预检；普通 IO 错误为外层 `Ok` 内的固定 Err 变体，控制/工作额度失败为外层 `Err(AppFailure)`。导出 `List<String>` 为宿主参数数组、复制字符串字节和把 DTO 转为受检名义值，都必须先做整批逻辑/容量/work 预检，不能借新接口绕过现有值预算。一次 app_main、一次编译/准备生命周期使用同一控制和累计计量，不按文件或服务调用重新开始。

系统 prelude 必须与用户声明合并成**同一个 VerifiedSchema**，不能拿独立系统 schema 的同形值直接注入业务 schema。系统名保留，类型身份与已验证系统 ID 绑定，不只按名称文本识别。依赖图示意为：

~~~text
IoError         → String, Int
ReadText        → String, IoError
OutputError     → String, Int
OutputPreflight → OutputError
List<String>    → String
OutputPlan      → String, List<String>
AppResult       → Int, String, OutputPlan

app_main : List<String> → AppResult
~~~

`args`、`chunks`、`protected_paths` 在同 schema 复用同一 `List<String>` 描述。Named→List→元素 Named 的完整图仍须无环，检查包括未引用声明，不能借空列表放开递归。根和嵌套外来 schema、同形异 Named、相同 raw ID 的异实例均拒绝。

最终 AppResult 只在完整 schema、类型、逻辑和额度验证之后导出；输出仍仅走 AppResult，application profile 拒绝 Print/Println/read_line。stdout/stderr 原样且各自限额，报告成功发布后才能交付“已保存”之类终端文字。系统失败和业务 0/1/2 是独立通道，不让宿主补造业务报告。

## 7. 必须计量的维度

以下单位和检查点是范围登记；除已采纳 List 费用外，不在此冻结未测 AppLimits 数字，也不提供隐含 Default。生产数字与算法包络见[资源预算 worksheet](LIST_V1_RESOURCE_BUDGET.md)。

| 维度 | 单位、累计规则与预检点 |
| --- | --- |
| 通用/业务 argv | 原始参数数、单参数/累计 UTF-8 字节、通用项数；去重和构造 Qi 字符串之前检查，拒绝非 Unicode |
| 能力描述 | 原始 read grant 数、规范位置数、路径字节、位置键/身份存储、固定基准与单输出；不因去重或删除别名退还已发生工作 |
| 路径解析 | 单路径字节、分量数、累计扫描/比较/规范化工作、排序/查找和临时容量；有限 checkpoint，所有 checked 加法/乘法及 usize/isize/i64 转换在分配前 |
| 保护集合 | 单次和累计保护项数/字节、位置键与实际身份数；包括预检、allowlist、失败尝试和最终计划；不只计最终去重后的大小 |
| 系统调用 | read 尝试数、preflight 调用数、metadata 操作数；Denied、NotFound 等失败仍计数，不能通过可捕获错误无限重试 |
| 输入读取 | 单文件/累计实际字节、缓冲请求容量、同时打开句柄、读前后核验工作；增长文件也必须在继续读/追加前受限 |
| 文本/List/聚合 | 最大单 String、单列表元素、逻辑 nodes/slots/string_bytes/depth、累计 stored/reference copies/请求容量/work；共享按逻辑 occurrence 计，释放不退款 |
| 预检结果 | 保护列表导出、结果 DTO→名义值的节点/字符串/容量/work；检查完成后才构造完整结果，不返回部分值 |
| 编译/准备/执行 | 源码/类型图/CFG/metadata/缓存规模及工作、指令、调用/operand/frame/workspace；不把这些统一冒称 VM 指令费用 |
| 输出结果/发布 | stdout/stderr 分别计字节，chunks 数/单块/累计报告字节、计划保护路径、临时写入/缓冲工作、最终发布一次、失败清理操作与残留事实 |
| 控制生命周期 | 同一个 token、绝对 deadline 和 gate 覆盖本批受控编译/准备、一次 app_main、读/预检、临时写入及提交授权；不按阶段刷新 |

预检失败已发生的工作保留；控制检查不能仅由预付 work 代替。OS 阻塞、调度、allocator 额外内存、普通 Clone 和最终 Arc 析构的实际计量边界须如实登记；本页不新增硬墙钟或总进程内存保证。5 秒仍是 release 测量目标，不是合作取消的硬抢占承诺。

## 8. 正反例与未来验收出口

下表新增设计级核对组，不占产品 PT 编号，**全部未执行**。通过真实系统链路后，再映射既有 PT-01–34，不能以此表、旧语言测试数量或 mock 成功代替产品结果。

| 组 | 正例与反例 | 必须保留的证据 |
| --- | --- | --- |
| 启动边界 | 首个 `--` 后 `--rules` 原样进入 Qi；重复输入/空参数/后续 `--` 保留；拒绝未知 generic、重复 singleton、缺值/缺边界、非 Unicode | OS token 序列、Qi 实际 argv、失败类别；不保存敏感值 |
| 精确授权 | 基准固定后相对路径一致；grant A 不允许读取同目录 B；业务 argv 出现 B 不提权；重复 grant 去重不丢业务重复 | 授权描述、实际打开位置和拒绝前未探测 B 的调用轨迹 |
| 缺失/拒绝 | 授权缺失叶子/父目录为 NotFound；未授权不存在位置为 Denied；授权无权读取为普通 Denied，可继续其他输入 | 合法/缺失/不可读夹在合法输入之间，partial 与报告计数；覆盖 PT-16 |
| 路径身份 | 存在/缺失 LocationKey、大小写/Unicode、8.3/卷别名、reparse、特殊路径和父目录替换按冻结策略成功或明确拒绝 | 支持 OS/文件系统、真实句柄/身份、反例与未支持集合 |
| 固定预检结果 | 目标新且允许、父目录有效、全部保护无冲突为真实 Clear；已有目标、保护冲突、未授权、父目录缺失/非目录对应固定错误 | 受检 DTO 与名义值、请求显示标识、安全错误代码，无任意 OS 消息 |
| 防伪首读 | 真实预检后首读成功；手工构造 Clear、复制上批结果、检查另一路径、仅有失败预检却忽略 Err 均不能开启闸门 | 私有成功记录的批次/能力/目标/保护绑定；首读在打开文件前终止 AppFailure |
| 无输出/无读取 | 无 output grant 的只读 app 可读取授权位置；业务参数无效返回 None 可不预检、不读取；有 grant 也可最终 None | 文件调用轨迹及 AppResult；没有强制写出文件 |
| 保护完整性 | 未读、缺失、not_checked、全部 allowlist、全部失败尝试均保护；追加 protected_paths 只增加保护、不提权 | 早期及最终集合完整性；外部 ungranted 保护路径零 stat/open；覆盖 PT-20/29 |
| 预检非保留 | Clear 后无目标/占位/临时文件；竞争者之后创建目标时最终拒绝并保留原字节 | 预检前后目录/身份快照、竞争时序及最终字节 |
| 最终发布 | 正常临时写入后一次无覆盖发布；目录替换、抢先目标、写/发布/清理失败按真实状态记录 | Published/Failed/Unknown、已知临时身份、残留；覆盖 PT-21–23 |
| 控制/资源 | 各维 N/N−1、checked 溢出、失败尝试计数、复制前批预检、扩大保护基线重验、相同顶层跨服务不重置 | 计数快照、内部 checkpoint 取消/期限、无部分值/错误成功报告；覆盖 PT-26–28 |
| schema/兼容 | 同 schema 系统结果与 List 成功；同形伪类型、外来根/嵌套值、坏签名、完整图环失败；旧 profile 保持 | 人工 HIR/bytecode 与真实 Qi 源码正反例，旧 CLI/黄金结果，不借名称跳过 verifier |

实施前须把这些契约落实到精确共享/Qi/runner/测试文件和 owner，并冻结能力构造/绑定方法、实际路径身份算法、费用/检查批次、支持平台和错误映射。当前没有通用 runner、真实预检 receipt、平台竞争或产品 PT 结果，不创建可运行性或安全性通过结论。
