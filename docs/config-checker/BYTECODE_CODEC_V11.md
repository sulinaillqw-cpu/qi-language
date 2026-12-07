# 字节码 v11 编解码契约

本页对应 [329 实施登记](CONTINUATION_329_REGISTRY.md)。实现位于共享库 `crates/lyi_build/src/codec.rs`；旧格式恢复在独立的 `legacy_codec.rs`。这是显式的新格式入口，不修改 `BYTECODE_VERSION = 1`、`ARTIFACT_FORMAT_VERSION = 10`、旧 `write_artifact` 的输出、拒绝顺序和覆盖行为。

## 1. 公开边界

`lyi_build` 导出 `NEW_ARTIFACT_FORMAT_VERSION = 11` 和以下接口：

```rust
encode_artifact(&VerifiedProgram, &ArtifactMetadata, &CodecOptions<'_>)
    -> Result<Vec<u8>, CodecError>
decode_artifact(&[u8], &CodecOptions<'_>)
    -> Result<DecodedArtifact, CodecError>
write_new_artifact(&VerifiedProgram, &ArtifactMetadata, &Path, &CodecOptions<'_>)
    -> Result<(), CodecError>
```

`DecodedProgram` 明确区分 `Legacy(VerifiedLegacyArtifact)`、`Typed(VerifiedProgram)`、`Application(VerifiedProgram)`。v11 Typed/Application 解码必须分别经过 `prepare_program_controlled` / `prepare_application_controlled`，未证明的原始程序不会作为成功结果返回。v10 使用独立的 `decode_v10` 恢复约束和旧程序证明，不虚构文件中不存在的公开类型信息；其可选 `checked_program()` 只在全部类型可具体证明时提供。

`CodecOptions` 必须提供 `CodecLimits`、`SchemaLimits`、`ListSchemaLimits`、`PreparationLimits` 和 `CodecControl`。这些限制没有默认生产额度。`CodecControl::observe(work)` 接收本次新增工作量；可返回 `Cancelled`、`DeadlineExceeded`、`WorkExceeded` 或 `ArithmeticOverflow`。错误携带 `kind`、`offset: u64` 和当时的 `CodecUsage`。解码的读取错误使用绝对文件偏移；整体策略/重新 preparation 的错误可用 0，编码长度规划中的错误可能是尚未定位到最终文件的记录内偏移。调用方应保持同一次应用的控制对象，不能在每个阶段重新开始截止时间。

`ArtifactMetadata` 保存来源表和 Named 声明的 span。它与 `VerifiedProgram` 分开，因为 schema 本身不保存源码位置。Named 声明、字段/variant、variant payload 的 span 依声明顺序提供；struct 字段的 `payloads` 必须为空，variant 的 `payloads` 数量必须精确匹配。List 描述符不伪造声明 span。

## 2. 基本编码和来源

全部整数使用小端序。`Text = byte_length:u32 + UTF-8 bytes`，无结尾 NUL；允许文本内部 NUL。字符串长度按 UTF-8 字节计，不能以 scalar 数或宿主字符数代替。`Record = body_byte_length:u32 + body`；长度必须精确消耗，未知剩余字节不被静默跳过。

`Span = source_id:u32 + start:u32 + end:u32`，固定 12B。普通 span 要求来源存在且 `start <= end <= source.utf8_bytes`。它验证字节范围，不声称端点是 Unicode scalar 边界。

唯一 unknown span 是 `source_id = 0xFFFFFFFF, start = 0, end = 0`。来源表禁止声明 `0xFFFFFFFF`；该 source 搭配其他范围一律拒绝。隐式系统 prelude 可以使用 unknown，不能伪造 `source 0:0`。来源表按 source_id 严格递增、不可重复；保留稀疏 source_id。`path` 仅用于诊断，解码器不打开这些路径，不从路径恢复权限，也不声称来源内容与文件一致。

## 3. 128B 前缀和目录

固定头 32B，加 4 个 24B 目录项，共 128B：

| 偏移 | 字段 | 字节 |
| --- | --- | ---: |
| 0 | magic = `LYIBC\0` | 6 |
| 6 | artifact format = 11 | 2 |
| 8 | bytecode model = 1 | 2 |
| 10 | flags = 0 | 2 |
| 12 | header_bytes = 128 | 4 |
| 16 | file_bytes，必须等于输入长度 | 8 |
| 24 | entry function index | 4 |
| 28 | section_count = 4 | 4 |

每个目录项按顺序写 `kind:u16, flags:u16=0, item_count:u32, absolute_offset:u64, byte_length:u64`。固定顺序为 Sources(1)、Types(2)、Functions(3)、Code(4)。第一个区从偏移 128 开始；后续区紧接前区，无重叠、洞、尾随字节。目录和记录长度均先做 checked arithmetic 和输入范围检查，不能先申请由未验证长度指定的内存。

目录 `item_count` 分别表示来源数、`Named数 + List数`、函数数、全部函数的指令数。Code 区中的函数片段同样必须从相对偏移 0 连续覆盖整个区。

## 4. Sources、Types、Functions

Sources 的每条记录为 `Record(source_id:u32, path:Text, utf8_bytes:u32)`。

Types 开始的 **12B 前缀**是：

```text
schema_present:u8, reserved:[u8;3]=0, named_count:u32, list_count:u32
```

`schema_present` 只能是 0 或 1。0 要求两个 count 都为 0，恢复 `None`；1 即使两个 count 都为 0 也重新验证并恢复 `Some(empty schema)`。不得把这两个状态归并。

其后先写全部 Named 记录，再写全部 List 记录：

- Named struct：`Record(name:Text, declaration:Span, kind:u8=1, field_count:u32, (field_name:Text, field_type:TypeRef, field_span:Span)*)`。
- Named enum：`Record(name:Text, declaration:Span, kind:u8=2, variant_count:u32, (variant_name:Text, variant_span:Span, payload_count:u32, (payload_type:TypeRef, payload_span:Span)*)*)`。
- List：`Record(element:TypeRef)`，element 只接受 String、Bool、Int、Named。禁止 Unit、OptionInt、ResultInt、List 元素。

Named wire index 从 0 起，按原 schema 的声明次序分配，绝不写出稀疏 raw ID 或 opaque ID。List wire index 从 0 起，顺序固定为存在的 `String, Bool, Int`，再按 Named wire index 递增的 `Named`，不得重复。包括未在指令中使用的合法描述符，不能只扫描可达指令推测 schema。字段/variant payload 中的 List 以 List wire index 表示，不能遗漏隐含的 List 描述符。

Types 解码先有限保存 Named 记录的借用切片，读取并检查闭集 List 描述符，再解析 Named 字段/variant 的 TypeRef，最后一次性调用有限 `Schema::validate_with_lists`。重复名称、未知引用、递归类型、联合深度/边/节点或 schema 预算不合法均失败。

Functions 有独立 **4B profile 前缀**：`profile:u8, reserved:[u8;3]=0`，profile 仅 1=Typed、2=Application。每条函数记录是：

```text
Record(name:Text, declaration:Span,
       parameter_count:u32, parameter_type:TypeRef*, return_type:TypeRef,
       local_count:u32, local_type:TypeRef*,
       instruction_count:u32, code_relative_offset:u64, code_byte_length:u64)
```

参数、局部与返回类型全部落盘。Application 的 `app_main: List<String> -> AppResult`、系统 prelude 的名称/成员次序/类型，以及有限 syscall 的参数和结果类型由 Application preparation 严格验证。旧 Typed preparation 不因文件含 syscall 而自动获得 Application 能力。

## 5. TypeRef 与身份重绑定

| tag | 类型 | 后续字段 |
| ---: | --- | --- |
| 0 | Unit | 无 |
| 1 | String | 无 |
| 2 | Bool | 无 |
| 3 | Int | 无 |
| 4 | OptionInt | 无 |
| 5 | ResultInt | 无 |
| 6 | Named | Named wire index:u32 |
| 7 | List | List wire index:u32 |

schema 成员仍遵守其较窄闭集：String/Bool/Int/Named/List。解码后所有签名、局部、Named 指令、List 指令和 syscall 结果类型都绑定到本次新验证创建的同一个 schema。旧 schema 的 ID 不会因结构相同而变成新 schema 的 ID。指针、Arc 身份、Debug 字符串、Hash 和宿主内存布局都不进入 wire。

## 6. 完整指令表

每条指令固定采用 `opcode:u8 + 下列立即数 + Span`。无立即数的行只跟 12B span。Bool 立即数仅允许 0/1。Int 是 8B 有符号小端整数。usize 类 index/count 写成 u32，编码时不允许截断。

| opcode | 指令 | 立即数 |
| ---: | --- | --- |
| 1 | ConstString | Text |
| 2 | ConstBool | u8 |
| 3 | 保留，始终拒绝 | — |
| 4 / 5 / 6 / 7 / 8 | Print / Println / Pop / Return / Assert | 无 |
| 9 | Call | target:u32, argc:u32 |
| 10 | LoadParam | index:u32 |
| 11 / 12 / 13 | ReturnValue / StringIsEmpty / PathIsAbsolute | 无 |
| 14 / 15 | StoreLocal / LoadLocal | index:u32 |
| 16 / 17 | JumpIfFalse / Jump | target:u32 |
| 18 / 19 | StringConcat / StringContains | 无 |
| 20 | ConstInt | i64 |
| 21–31 | IntNeg, IntMultiply, IntDivide, IntAdd, IntSubtract, IntLess, IntLessOrEqual, IntGreater, IntGreaterOrEqual, IntEqual, IntNotEqual | 无 |
| 32–35 | OptionSomeInt, OptionNoneInt, OptionUnwrapOrInt, OptionIsSomeInt | 无 |
| 36–43 | ResultOkInt, ResultErrInt, ResultUnwrapOrInt, ResultIsOkInt, ResultErrorOrInt, IntCheckedDivide, TryOptionInt, TryResultInt | 无 |
| 44–51 | StringLength, StringCharAt, StringFromChar, StringWithCharAt, IntFromString, InputLine, StringEquals, IntToString | 无 |
| 52 | ConstructStruct | Named index:u32 |
| 53 | ConstructEnum | Named index:u32, variant:u32 |
| 54 | ReadField | Named index:u32, field:u32 |
| 55 / 56 | TestVariant / DecomposeVariant | Named index:u32, variant:u32 |
| 57 / 58 / 59 / 60 | ListNew / ListLength / ListGet / ListAppend | List index:u32 |
| 61 | SystemCall | service:u8, result:TypeRef |

SystemCall service 只允许 0=ReadUtf8、1=PreflightNewUtf8、2=StringSplit、3=StringUtf8Length、4=StringSlice。其固定类型分别是 `(String)->ReadText`、`(String,List<String>)->OutputPreflight`、`(String,String)->List<String>`、`(String)->Int`、`(String,Int,Int)->String`。结果元数据与既定类型不符必须拒绝；不能相信文件自己声明的结果。序列化 syscall 不携带文件权限、宿主对象、AppControl 身份或发布授权。

## 7. 有限预算与控制范围

| CodecLimits 字段 | 语义 |
| --- | --- |
| max_file_bytes | 一个输入/输出文件的总字节上限 |
| max_sources / max_source_path_bytes | 来源数量 / 单一路径 UTF-8 字节 |
| max_declared_source_bytes | 全部来源声明长度之和；不是已读取源码字节 |
| max_one_text_bytes / max_text_bytes | 单个 Text / 文件中全部 Text 的累计 UTF-8 字节 |
| max_named_types / max_list_types | 两类类型记录各自数量 |
| max_members | 全部字段、variant、payload slot 的合计 |
| max_functions | 函数总数 |
| max_parameters / max_locals | **跨全部函数累计**参数 / 局部类型 slot，不能逐函数重置 |
| max_instructions | 跨全部函数累计指令数 |
| max_workspace_bytes | codec 累计申请的已知数组/字符串元素字节；不是峰值或 RSS |
| max_work | 本次所选编解码的累计 codec 工作 |
| max_legacy_cells | v10 约束恢复的独立 cell 维度；不为 v11 假造用途 |
| checkpoint_bytes | 必须在 1..=65536；实际文本块最多多 3B 以保留 UTF-8 scalar 边界 |

计数乘法、累计和、偏移及 Vec 容量字节均 checked。输入来源/函数/指令的最小 wire 长度先与剩余字节联立，不能依赖“用户给了有限但很大的 max”就先分配攻击者声称的数组。路径的单独上限在复制路径前检查。计费包含长度/记录访问、按字节分块处理、线性同 schema 引用查找和已知容量请求；反复测量编码长度也累积 work。编码先测量所有区和最终文件，再一次申请输出字节数组，实际填充仍逐块控制。

`CodecUsage.input_bytes` 是选定 decoder 接收的字节数；`output_bytes` 是实际编码到内存输出的字节数；`text_bytes` 在成功时是文件中的 Text 字节合计，在失败时保留此前已接受的 Text 长度，超限的当前 Text 不计入。编码只在正式区长度测量时接受一次 Text，record 内部长度预测、code 长度预测及实际输出不重复计入，不能等到全部测量成功才补写快照。`workspace_bytes` 是累计 codec 容量请求；`work` 是累计 codec 工作。编码器临时 schema 复制逐成员执行，名字按真实复制块观察，不用先空跑 observe 再整段 deep clone。解码 Text 在有界 UTF-8 验证块后立即复制到目标 String，没有最后再整段 `from_utf8/to_owned`。

schema 内部自己的复制/图验证由 `SchemaLimits` 和 `ListSchemaLimits` 单独约束；codec 在 schema 阶段前后观察控制，没有 schema 内部硬抢占承诺。preparation 使用其独立有限额度；v11 的每个 preparation meter visit 通过 controlled 桥同时观察本次 CodecControl、增加 1 单位 codec 工作。v10 恢复末尾的 preparation 只用 `control.observe(0)` 观察控制，其真实 preparation 工作由独立 `PreparationLimits` 和 proof 的 preparation usage 表示，不并入 v10 codec work。两种格式均不能把 codec work 当成所有 preparation 内部工作的总和。allocator、OS write/sync、析构和 schema 内部阶段不保证硬实时取消。codec 工作/字节、schema 图节点、preparation slot、VM List usage 是不同维度，不能相互替代，也不能把其中一个当整个应用的内存额度。

头部分流只作常数范围 magic/version 检查；选中的 v10 或 v11 decoder 各自建立一次累计预算，不把两个 decoder 串起来反复试探。未知版本失败，不回退猜测格式。

## 8. 写盘和兼容验证

`write_new_artifact` 先完成编码和所有元数据验证，然后创建父目录和使用 `create_new` 创建文件；现有路径不覆盖。写盘按 `checkpoint_bytes` 块实际观察并写入，错误保留编码和写盘阶段累计 usage。`output_bytes` 表示已编码的内存结果，不表示文件已持久化或发布成功。创建之后的取消、IO 或 sync 失败可能留下部分新文件；该底层 writer 不替代 Application 的原子发布协议。

旧 v10 是 `magic6 + format:u16=10 + entry:u32 + function_count:u32 + flat function records`，不是 v11 的 128B 目录。旧 v10 没有 model/profile/schema/signatures/source 表。旧 opcode 1–51 的含义与立即数保持；3 仍保留。v11 为 Named/List/SystemCall 新增 wire 码，不给旧 writer 开后门。旧 writer 仍在创建输出前拒绝 List、Application 和 SystemCall。

`tests/codec.rs` 包含可通过 preparation 的 Typed/App fixture、60 个合法 opcode 的实际 wire 覆盖集合（1..61 去掉 3）、编码稳定性、fresh schema 重绑定、Some(empty)/None、完整前缀截断、目录/UTF-8/span/Bool/TypeRef/Named/List/service 损坏、参数/局部跨函数 N/N−1、独立 bytes/work/workspace/text N/N−1、首/中/准备阶段控制终止和 writer 创建前拒绝/不覆盖检查。`tests/legacy_codec.rs` 独立读取既有六个 v10 golden，并覆盖约束恢复和旧格式拒绝。

这些是回归检查的设计范围；实际执行结果、测试数量和物理日志见本轮验收记录。不可把未执行检查写成通过。既有 v10 黄金及其原生产者证据不重新封印；新 reader 的兼容证据与历史生产者证据分开保存。
