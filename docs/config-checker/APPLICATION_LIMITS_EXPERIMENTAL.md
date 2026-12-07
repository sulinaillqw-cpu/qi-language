# 应用限额：本轮显式实验政策

2026-11-13。本页摘录当前通用 runner 的 `development_limits()` 与 `compile_application()`，记录本轮实验使用的数值、单位和计量边界，**不把这些 ceiling 写成生产建议、已测容量或性能通过**。原[设计预算](LIST_V1_RESOURCE_BUDGET.md)、[List 设计](LIST_V1_DESIGN.md)和[业务 SPEC](SPEC.md)保持原意；本页不修改原公共 `ExecutionLimits`，不提供另一套同名 API。

数值出处：[runner 显式政策](../../crates/qi_app_runner/src/lib.rs)、[进程入口](../../crates/qi_app_runner/src/main.rs)、[受控前端与 schema 政策](../../crates/qi_frontend/src/sema.rs)。`B` 表示字节，`KiB=1,024B`，`MiB=1,048,576B`；work 是各 owner 定义的逻辑操作计数，不能换算为 CPU 时间或内存。下列 work 即使由 `512 * mib` 等表达式生成，单位仍是 work。

## 1. 原始启动参数

`parse_launch` 在去重和能力对象构造之前使用独立固定常量；它们不是 `AppLimits` 字段。第一个独立 `--` 分隔 generic 参数与完整业务 argv。

| 代码常量 | 当前值 | 单位与范围 |
| --- | ---: | --- |
| MAX_ITEMS | 256 | 原始参数项，含 generic flags、其值、边界及业务参数；不含程序名。 |
| MAX_ITEM_BYTES | 65,536 | 任一原始 Unicode 参数的 UTF-8 字节。 |
| MAX_BYTES | 1,048,576 | 全部原始参数累计 UTF-8 字节；重复参数仍计入。 |

参数转换失败的非 Unicode 值明确拒绝。通用旗标、精确授权和固定相对路径基准见[启动及预检契约](LOCAL_IO_LAUNCH_AND_PREFLIGHT.md)。这些字节/项数不扩大 Windows 自身命令行能力；能满足本表不代表操作系统一定允许实际启动。

## 2. 执行和值

`checked.execution` 原有五字段保持原形；application 在进入 VM 前把其 cancellation/deadline 绑定到调用方同一个 `AppControl`。

| 字段 | 当前值 | 单位与范围 |
| --- | ---: | --- |
| checked.execution.max_instructions | 100,000,000 | 单次顶层执行累计指令。 |
| checked.execution.deadline | None（政策对象初值） | 执行时被共享 AppControl 的绝对 deadline 替换。 |
| checked.execution.cancellation | Default::default()（政策对象初值） | 执行时被共享 AppControl 的 token 替换。 |
| checked.execution.max_stdout_bytes | 65,536 | 原 checked stdout 缓冲字节；application 禁止 Print/Println，由 AppResult 交付终端输出。 |
| checked.execution.max_string_bytes | 65,536 | 执行控制检查的单 String UTF-8 字节。 |
| checked.max_call_depth | 512 | 同时存在的调用帧深度。 |
| checked.max_operand_slots | 16,384 | 操作数栈槽上限。 |
| checked.max_frame_slots | 262,144 | 活跃帧参数/局部槽总上限。 |
| checked.max_workspace_bytes | 268,435,456（256 MiB） | VM 工作容器累计请求字节。 |
| checked.max_work | 2,000,000,000 | VM 执行控制累计 work。 |

`checked.values` 属于同一次 `ValueContext`。每个函数、文件或系统调用继续使用该 context，既不退款，也不新建 context 清零。

| ValueLimits 字段 | 当前值 | 单位与范围 |
| --- | ---: | --- |
| max_string_bytes | 65,536 | 一个 String 的 UTF-8 字节。 |
| max_logical_nodes | 2,000,000 | 单个值的逻辑节点 occurrence。 |
| max_logical_slots | 2,000,000 | 单个值的逻辑成员/元素槽 occurrence。 |
| max_logical_string_bytes | 16,777,216（16 MiB） | 单个值递归逻辑 String 字节。 |
| max_depth | 64 | 单个值逻辑深度；标量和空 List 根均从 1 计。 |
| max_stored_nodes | 33,554,432 | 当前顶层执行累计提交的值节点。纯LF边界在原20,000,000处实际耗尽；调整后release完整通过，实际24,574,430，余量约36.5%。 |
| max_stored_slots | 20,000,000 | 累计提交的直接成员/元素槽。 |
| max_stored_string_bytes | 536,870,912（512 MiB） | 累计提交的 String 缓冲字节。 |
| max_reference_copies | 100,000,000 | 累计受检值句柄复制。 |
| max_work | 2,000,000,000 | 值构造、访问、检查及 List checkpoint 的累计 work。 |

逻辑规模按每次引用出现计数，Arc 共享不会减少逻辑 occurrence；持有一个根值时，整个可达逻辑图受限。累计 stored 指标与单值 logical 指标不同，释放旧值不退还累计计数。

## 3. List

| ListPolicy 字段 | 当前值 | 单位与范围 |
| --- | ---: | --- |
| max_list_elements | 262,144 | 任一可达 List 的元素数，含 Named 内嵌 List。 |
| max_array_request_bytes | 536,870,912（512 MiB） | 私有 List 元素数组累计请求字节，按实际 CheckedValue 槽大小计算。 |
| checkpoint_batch_elements | 64 | List 验证/复制内部观察控制状态的有限元素批次。 |

List 分配之前检查长度、逻辑指标、存储、引用、容量及完整已知 work；复制阶段仍检查同一取消 token 和 deadline。预付 work 不替代实际控制检查。`StringSplit` 先受控扫描和整批预检，再创建输出；当前扫描按每 256 次有界字节比较观察控制状态，不使用一次无界分隔符搜索代替控制检查。

64 KiB 的纯 LF 文件可产生 65,537 个 split 段。本表可容纳其 List 长度，不代表整个业务所需的累计节点、句柄复制、后续扫描或运行时间已通过验收。

## 4. 应用、读取与输出

下列均为 `AppLimits` 顶层显式字段。输入和输出仍需要独立 `AppCapabilities`；增大数值不会扩大精确路径授权。

| 字段 | 当前值 | 单位与范围 |
| --- | ---: | --- |
| max_argv | 256 | 交给 app_main 的业务参数项；顺序、重复项和空参数均保留。 |
| max_argv_bytes | 1,048,576（1 MiB） | 业务参数累计 UTF-8 字节。 |
| max_path_bytes | 4,096 | 路径显示字符串及检查位置的 UTF-8 字节上限；后端另检查归一化路径。 |
| max_read_attempts | 1,024 | 读取尝试累计次数，失败尝试也计数。 |
| max_preflight_calls | 64 | 输出预检累计调用次数。 |
| max_metadata_ops | 100,000 | 累计计量的文件系统元数据操作。 |
| max_read_bytes | 1,179,648 | 计量的累计实际读取字节；不是只计成功文件。 |
| max_file_bytes | 65,536（64 KiB） | 单次文件读取字节上限。 |
| max_io_work | 536,870,912 | I/O、路径和 gateway 文本/DTO 操作的逻辑 work。 |
| max_io_request_bytes | 268,435,456（256 MiB） | 路径、容器、读取和 DTO 等累计请求字节。 |
| max_open_handles | 4,096 | 同时持有的受计量文件/目录句柄。 |
| max_report_bytes | 1,048,576（1 MiB） | 本次新报告的全部 chunk 累计 UTF-8 字节。 |
| max_report_chunks | 4,096 | 通用输出计划允许的 chunk 项数。 |
| max_protected_paths | 2,048 | 保护路径/授权表相关数量上限，具体集合检查由后端执行。 |
| max_terminal_bytes | 65,536（64 KiB） | AppResult.stdout、stderr 分别检查的 UTF-8 字节。 |
| max_source_bytes | 4,194,304（4 MiB） | 调用前端前检查的源码 UTF-8 字节。 |
| max_compile_work | 100,000,000 | 前端、lowering 与 preparation 组合政策的 work 总上界。 |

1,179,648B 来自本轮实验安排：规则 64 KiB、业务可接受输入总量 1 MiB，以及首个超出业务总量的 64 KiB 探测。它让 Qi 有机会形成 partial；不保证大量读取失败、文件增长或恶意重复请求也一定走到业务汇总。业务从 `ReadText::Err` 获得错误分类，不能猜测本次实际读取了多少字节。

4,096B 不是 Unicode scalar 数、UTF-16 code unit 数，也不是 OS `MAX_PATH`；它不承诺任意该长度路径可打开。后端还有 Windows 本地 NTFS、路径种类、大小写和 Unicode 的有限支持政策，详见[运行说明](../../verification/config-checker/README.md)。不从本机测试推断其他文件系统或所有 Windows 竞态均受支持。

`AppResult.usage.io` 记录 VM gateway 子阶段；`RunOutcome.local_io` 记录本地后端从 startup 到发布的生命周期。两者在服务调用期间重叠，**不能相加作为不重复的总量**。生命周期账本还记录 cleanup_failures；取消后的必要安全清理可能使用一个保留的操作超出普通 work/metadata 上限，不能把普通 ceiling 宣传为整个清理过程绝不越过的边界。

## 5. 编译与 preparation

`compile_application` 只编译一次。先检查 `max_source_bytes`，将源码字节记入同一个前端 work gate，再由受控前端逐次 `observe(work)` 累计。设实际已经观察到的前端 work 为 `F`，则 `R=100,000,000-F`；减法检查溢出。lowering 最多使用 `floor(R/2)`，preparation 最多使用 `R-floor(R/2)`，两者的政策互不重叠。它们不是各自又获得 100,000,000，也不能把未记录的实际消费伪填为预算上限。

| TypedLoweringOptions 字段 | 当前值/公式 | 单位与范围 |
| --- | ---: | --- |
| max_functions | 4,096 | 函数数。 |
| max_instructions | 1,000,000 | 生成指令总数。 |
| max_type_slots | 262,144 | 类型元数据槽。 |
| max_text_bytes | 4 × max_source_bytes = 16,777,216 | 输入/生成文本的政策字节；代码采用 saturating_mul(4)。 |
| max_pending_nodes | 262,144 | 待处理节点。 |
| max_workspace_bytes | 268,435,456（256 MiB） | lowering 累计工作容器请求字节。 |
| max_work | floor(R/2) | lowering work。 |

| PreparationLimits 字段 | 当前值/公式 | 单位与范围 |
| --- | ---: | --- |
| max_functions | 4,096 | 函数数。 |
| max_instructions | 1,000,000 | 被证明的指令总数。 |
| max_type_slots | 262,144 | 类型元数据槽。 |
| max_stack_depth | 16,384 | 抽象操作数栈深度。 |
| max_pending_nodes | 262,144 | 待证明节点。 |
| max_input_text_bytes | 4 × max_source_bytes = 16,777,216 | 输入文本字节；代码采用 saturating_mul(4)。 |
| max_saved_state_slots | 16,777,216 | 保存的验证状态槽，单位为槽而非字节。 |
| max_workspace_bytes | 268,435,456（256 MiB） | preparation 累计工作容器请求字节。 |
| max_work | R-floor(R/2) | preparation work。 |

前端另外保留以下自身的固定 schema/递归政策；它们目前没有成为新的 AppLimits 必填字段。表中是源码已有阈值，不是本页新提出的容量。

| 前端固定政策 | 当前值 | 单位 |
| --- | ---: | --- |
| 受控 parser 活跃递归深度 | 128 | 深度。 |
| 受控表达式链/表达式树深度 | 128 | 深度。 |
| 受控语义活跃递归深度 | 128 | 深度。 |
| SchemaLimits.max_declarations | 1,024 | Named 声明。 |
| SchemaLimits.max_fields_per_struct | 1,024 | 每 struct 字段。 |
| SchemaLimits.max_variants_per_enum | 1,024 | 每 enum 变体。 |
| SchemaLimits.max_payloads_per_variant | 1,024 | 每变体 payload。 |
| SchemaLimits.max_total_members | 16,384 | 成员总数。 |
| SchemaLimits.max_name_bytes | 256 | 单名称 UTF-8 字节。 |
| SchemaLimits.max_total_name_bytes | 1,048,576 | 名称累计 UTF-8 字节。 |
| SchemaLimits.max_depth | 64 | Named 图深度。 |
| SchemaLimits.max_validation_work | 10,000,000 | schema 自身验证 work。 |
| ListSchemaLimits.max_raw_list_descriptors | 32,768 | 原始 List 描述。 |
| ListSchemaLimits.max_list_descriptors | 1,027 | 规范化 List 描述。 |
| ListSchemaLimits.max_combined_type_nodes | 2,051 | Named/List 组合图节点。 |
| ListSchemaLimits.max_combined_type_edges | 65,536 | 组合图边。 |
| ListSchemaLimits.max_combined_type_depth | 128 | 组合图深度。 |
| ListSchemaLimits.max_list_resolution_work | 10,000,000 | List 解析及组合图验证 work。 |

前端递归和扫描观察使用同一调用方 control；schema 验证目前使用自身有限 work 政策并在调用前后观察 control。schema 的两个 work 账本与前端观察次数不是一份全操作 CPU 计数，不能把它们误写成已完整计入 F。编译诊断显示还有限制：最多格式化四条诊断，每条 message 最多 1,024 scalar；它限制显示，不改变真实诊断总数。

## 6. 计量含义、业务表示与控制范围

`stored_*`、reference_copies、workspace_bytes、array_request_bytes、I/O request_bytes 是各自定义的累计计数；它们不是进程 RSS，也不是仍然存活的内存之和。分配器额外容量、OOM 恢复、普通宿主 Clone、schema 既有内存及最终 Arc 析构不因此变成已计量的硬沙箱。不同账本可能描述同一操作的不同维度，不应直接相加为峰值内存。

真实 Qi 业务把诊断逐条生成有界 Record，再整条放入跨记录 packer；它**不保留一张 1,000 个 DiagnosticInfo 的 List**。旧设计预算中“存储全部诊断表”的条件性 append 三角项不能直接作为当前实现实测。当前仍有规则、seen、record fragments、报告块及大量 Named/标量/句柄构造，必须以实际 usage 校准，不能只看最终报告的 1 MiB。业务容量及 golden 见[合成预期](../../verification/config-checker/fixtures/EXPECTED_RESULTS.md)。

进程入口在 `parse_launch` 返回后创建 `AppControl`，设置 `Instant::now()+30s` 的绝对 deadline。编译、preparation、VM、系统调用、本地 I/O/预检、发布和终端循环共用该 control；阶段切换不刷新 30 秒，取消 token 也不替换。`development_limits().checked.execution.deadline=None` 不是进程实际无 deadline。直接使用库的宿主可显式选择自己的 AppControl，30 秒不是库 API 的固定默认值。

合作式观察不等于强墙钟超时。参数转换发生于创建该 deadline 之前；OS 阻塞、分配器、未受控的现有 schema 验证内部、Clone、析构及终端阻塞都有实际边界。读写循环/终端分块目前使用 8,192B，不能由这些分块或内部 checkpoint 推断任意 OS 调用都能立即取消。发布后保留真实 Published 事实；晚到取消不回滚已发布结果。

系统服务失败、VM 失败和结果导出失败会保留实际失败时的 usage；有可信 syscall span 时同时保留该位置。预检成功不预留输出文件，最终仍重新核对完整保护集合并无覆盖发布；限额放宽不改变这一事实。

## 7. 测量与待定项

本轮已运行真实Qi配置检查器。完整命令、计数、报告、失败与限制见[实施结果](IMPLEMENTATION_RESULTS_312.md)。过程文件包括[首次验收日志](../../target/verification/config-checker-first-acceptance.log)、[第二次验收日志](../../target/verification/config-checker-second-acceptance.log)、[最终Qi回归](../../target/verification/application-qi-final-tests.log)和[release边界](../../target/verification/config-checker-release-boundaries.log)；过程日志保留修复前失败，不将文件存在当作全部通过。

| 已测场景 | release秒 | stored_nodes | stored_slots | reference_copies | 指令 | execution workspace请求B |
| --- | --- | --- | --- | --- | --- | --- |
| 64输入、16份65536LF加48空文件，总1MiB | 2.5163 | 24,574,430 | 1,103,141 | 32,230,564 | 80,326,120 | 205,758,499 |
| 128规则、1001未知行，到1000诊断停止 | 0.3543 | 2,782,346 | 233,370 | 4,727,764 | 10,299,400 | 21,315,277 |
| 恰好1MiB报告，单条记录跨17块 | 0.9707（含本次编译） | 7,538,630 | 1,232,858 | 16,275,786 | 32,207,973 | 165,071,962 |

开发profile仅因真实失败将累计节点由20,000,000调整至33,554,432；其余各维仍是表中显式实验ceiling。相对已测纯LF场景，指令余量约24.5%，VM workspace请求余量约30.5%。这些是特定输入的测量余量，不能外推成任意上限组合的完成证明或RSS保证。实测streaming算法不存储1000条diagnostic List，原设计表中的该List append成本不应当作本实现消费量。

正常三文件、只改规则、读取失败、编码、List N/N−1、全批work/容量预检、超64KiB单条JSONL、输入总量partial和诊断截断均有本轮证据。32文件/256KiB的release独立进程全流程三次为0.293、0.180、0.172秒；采样进程峰值working set约6.45–6.58MiB，不称最终RSS精确峰值。独立机器及未覆盖Windows竞态仍未验。
