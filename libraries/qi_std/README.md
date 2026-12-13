# qi_std (v1.9.0 内嵌标准库)

这是可通过本地 path 依赖导入的 Qi 官方标准库（同时已完整内嵌于 `qi` CLI、`qi_host_sdk` 与 `qi_wasm`，支持 `import qi_std.*` 自动挂载，并配合 `v1.9.0` 可达函数 Tree-Shaking DCE 自动裁剪未用到的函数）。公开入口在 `src/lib.qi`，覆盖 14 个零 `unsafe` 确定性模块：`decimal`、`pattern`、`bytes`、`set`、`json`、`codec`、`hash`、`jwt`、`net`、`datetime`、`list`、`text`、`jin_abi` 与 `math`。

## 企业规则与核心能力模块

- **`qi_std.decimal`**：受检定点数 `Decimal(mantissa: Int, scale: Int)`（`scale` 支持 `0..=12`，`@layout(c, size = 16)` 可直接进入无箱 Frame/POD JIT 热路径），支持 `RoundingMode::{HalfUp, HalfEven, Trunc, Floor, Ceil}`、溢出检查、`i64` 快速路径与 120-bit 多 limb 精确乘除；`v1.9.0` 新增易用辅助 `from_cents`、`from_whole`、`format`、`is_ok`、`unwrap_or`、`add_or`、`sub_or` 及 `Decimal` 实例方法（`.format()` / `.to_string()` / `.is_zero()` / `.is_negative()` / `.is_positive()`）。
- **`qi_std.pattern`**：基于 Thompson NFA 状态集合模拟的线性时间防 ReDoS 正则匹配（`O(|states| * |text|)` 最坏复杂度）+ **Byte-Class 压缩 DFA 多模式一次扫描 Aho-Corasick（`compile_multi` / `ac_first` / `ac_matches_any` / `ac_count`）**，支持 `(?i)` / `(?:...)` / `prepare` / `compile_set`。
- **`qi_std.bytes`**：每 64 位字打包 8 字节的高密度不可变字节缓冲（内存密度为 `List<Int>` 的 8×）与 $O(1)$ 零拷贝切片视图 **`BytesView`**（`view` / `slice` / `starts_with` / `find_byte` / `equals_ascii`）。
- **`qi_std.set`**：基于 $O(1)$ 惰性索引 `Map<T, Bool>` 的确定性保序集合 `Set<T>`（`set_add` / `set_contains` / `set_remove` / `set_union` / `set_intersection` / `set_difference` / `set_to_list`）。
- **`qi_std.datetime`**：无隐式系统时钟依赖的纯逻辑 UTC / 固定偏移日期时间与历法运算，支持 RFC3339 解析/格式化、闰年/平年校验、工作日/节假日推算及运维变更窗口判定。
- **`qi_std.net`**：零 DNS / 零网络副作用的纯逻辑 URL / IPv4 / CIDR / SSRF 防护模块，提供 `parse_url`（识别 `userinfo@`、IPv6 `[...]`、控制字符/反斜杠拒绝）、`parse_ipv4`、`parse_ipv4_lenient`（覆盖十进制/十六进制 `0x7f000001`/八进制/短形式 `127.1` SSRF 混淆）、`is_private_or_loopback_ipv4`、`ipv4_in_cidr`（精确 `/0..=/32` 位前缀匹配）与 `is_blocked_egress_host`。
- **`qi_std.json`**：纯 Qi 确定性有界 RFC 8259 JSON 解析、路径查询与安全构造 Builder 模块（扁平 Arena `JsonDoc`，零递归类型与零 `unsafe`），内置深度/节点数/长度上限、严格拒绝重复对象键防走私、UTF-16 代理对解码、点路径提取（`get_path` / `path_string_or` / `path_int_or` / `path_float_or` / `path_bool_or`）、紧凑序列化（`escape_string` / `stringify`）以及防注入结构化构造 API（`JsonField` / `field` / `json_null` / `json_bool` / `json_int` / `json_float` / `json_string` / `json_array` / `json_object`）。适合规则侧结构化检查几 KB 级的 Agent/Webhook JSON 载荷；大规模强类型载荷仍优先通过宿主 `qi_host_sdk` 直接解码。
- **`qi_std.codec`**：纯 Qi 零 `unsafe` 字节与文本编解码模块，覆盖严格 RFC 3629 UTF-8（拒收过长编码与代理对）、RFC 4648 Hex（`hex_encode`/`hex_decode`/`is_valid_hex`）、标准 Base64（`base64_encode`/`base64_decode`，校验规范尾比特）、JWT/JWS 兼容 Base64URL（`base64url_encode`/`base64url_decode`）与 RFC 3986 URL 百分号编解码（`url_encode`/`url_decode`）。
- **`qi_std.hash`**：零 `unsafe` 确定性密码学摘要与签名验签模块，提供 NIST FIPS 180-4 `sha256`/`sha256_bytes`、RFC 2104 / RFC 4231 `hmac_sha256`/`hmac_sha256_bytes`（支持超 64 字节密钥预哈希）、防时序侧信道 `constant_time_eq` 以及高速非密码学分片哈希 `fnv1a_32`（内部实现通过 `priv` 封装）。在共享字节码 v14 下，`sha256`/`hmac_sha256`/`constant_time_eq` 直接由受检 VM 原生纯 Rust 原语执行（微秒级，按 64 字节块精确扣减 `value_work` 并支持取消/超时检查），`sha256_bytes`/`hmac_sha256_bytes`/`fnv1a_32` 由原生受检 64 位位运算加速。
- **`qi_std.jwt`**：纯 Qi 零 `unsafe` RFC 7519 JWT 解析、声明校验与 HS256 签发/验签模块（`decode_unverified` / `check_time_claims` / `verify_hs256` / `sign_hs256` / `claim_string_or` / `claim_int_or` / `claim_bool_or`），严格锁定 `alg == "HS256"` 防 `alg: "none"` 与算法混淆攻击、复用 `qi_std.json` 拒收重复键，并以调用方显式传入 UTC 秒时间戳校验 `exp`/`nbf`。
- **`qi_std.jin_abi`**：与金语言 Jin v30.1 逐字节对齐的零 JSON 固定帧与张量视图契约模块（`TensorView128` 128B `JTP-1` 零拷贝张量描述符与 O(1) 转置/行切片/校验、`SnapGuardPod64`→`SnapGuardDecision32` 二进制门禁、`Motor64` 64B PGA3D 刚体运动子、`BallF64` 16B 认证球数 `[mid ± rad]`，以及 `lyi-cabi/1.0` 编译期 `pub const` 常量）。
- **`qi_std.math`**：统一数学调度层与高层零 `unsafe` 数学封装（`route_math_op` 64B→32B 异构选核与防误用硬闸门、`Point3D` 算术方法、`Motor3D` + `from_rotation_{x,y,z}` PGA3D 刚体变换、`Ball64` + `from_interval/lower/upper/contains` 认证球算术、`TensorView128` 校验构建器、`SpectralOp` / `fwht_small`、`SparseGraph`、`TtMpo4`、`SymplecticOrbit`）。

消费者的 qi.toml 可写成下面的形式。路径相对消费者的项目目录解析。

```toml
[project]
name = "my_app"
version = "0.1.0"

[dependencies]
qi_std = { path = "../qi_std" }
```

```text
import qi_std.lib as std

fun main() {
    let numbers = list_append(list_append(List<Int>(), 3), 5)
    let summary = std.summarize(numbers)
    assert(summary.count == 2 && summary.total == 8)
    println(std.text_trim_ascii("  中文\r\n"))
}
```

库清单登记版本 0.1.0。当前加载器支持本地 path，版本字段进入构建身份，语义版本约束和远程包解析仍需后续工具链支持。使用构建身份中的清单与源码 SHA256 核对实际依赖版本。

## 公开函数

| 函数 | 语义与边界 |
| --- | --- |
| summarize(List<Int>) | 返回 Summary，包含 count 和受检整数 total，溢出产生运行错误 |
| list_contains<T>(values, needle) | 使用 Qi 相等规则逐项查询 |
| list_count<T>(values, needle) | 返回相等元素数量 |
| list_take<T>(values, count) | 取前 count 项，负数按 0，过大按长度 |
| list_drop<T>(values, count) | 跳过前 count 项，负数按 0，过大返回空表 |
| list_reverse<T>(values) | 返回倒序的新 List，原值可继续使用 |
| list_first_or<T>(values, fallback) | 空表返回 fallback，否则返回首项 |
| list_last_or<T>(values, fallback) | 空表返回 fallback，否则返回末项 |
| list_index_of<T>(values, needle) | 返回首个相等元素索引，未找到返回 `-1` |
| list_map<T, U>(values, f) | 使用闭包 `fun(T) -> U` 逐项映射生成新 List |
| list_filter<T>(values, pred) | 使用谓词闭包 `fun(T) -> Bool` 过滤生成新 List |
| list_any<T> / list_all<T>(values, pred) | 短路存在性 / 全称性谓词判定 |
| list_fold<T, Acc>(values, init, f) | 左折叠归约 |
| list_find_or<T> / list_find_index<T> | 按谓词查找首个命中元素或索引 |
| list_concat<T> / list_dedup<T> | 不可变拼接 / 保序去重 |
| list_min_int_or / list_max_int_or / list_sort_int | 整数极值与 `O(n log n)` 确定性非递归归并排序 |
| text_join(values, separator) | 连接 List<String>，仅在项之间插入 separator |
| text_repeat(value, count) | 重复 count 次，count 小于等于 0 时返回空文本 |
| text_slice_chars(value, start, end) | 按 Unicode scalar 截取左闭右开区间，负 start 按 0，end 过大按长度，倒置区间返回空文本 |
| text_trim_ascii(value) | 移除两端的 ASCII 空格、Tab、CR 和 LF，保留内部字符与其余 Unicode 空白 |
| text_starts_with(value, prefix) | 区分大小写、按原始 scalar 序列判断前缀，空前缀匹配 |
| text_ends_with(value, suffix) | 区分大小写、按原始 scalar 序列判断后缀，空后缀匹配 |
| text_to_lower_ascii(value) / text_to_upper_ascii(value) | ASCII 大小写转换，保留其余 Unicode scalar |
| text_contains(haystack, needle) / text_contains_icase_ascii(haystack, needle) | 子串包含检查（区分大小写 / ASCII 忽略大小写） |
| text_index_of(haystack, needle) | 返回首个匹配的 scalar 索引，未找到返回 `-1` |
| text_split(value, sep) | 按分隔符拆分为 `List<String>` |
| text_replace_all(value, from, to) | 替换全部非重叠匹配（空 `from` 原样返回） |
| text_strip_prefix(value, prefix) / text_strip_suffix(value, suffix) | 命中前后缀时剥离，否则原样返回 |

泛型函数可显式传类型，例如 `std.list_take<Int>(values, 2)`。参数类型已知时可省略类型实参。fallback 遵循普通函数的参数求值规则。

查询通常访问至多 n 个元素，比较成本取决于元素类型。take、drop、reverse 使用不可变 List append，输出 k 项需要 O(k²) 累计元素句柄复制。文本连接和按字符截取也会逐步构建字符串。使用这些函数时应登记数据规模与 VM/value/List 预算。

## 运行库与消费者用例

以下 PowerShell 命令从库根目录执行，使用 PATH 中的 qi。库测试每个文件有独立 main。

```powershell
qi test
Set-Location .\examples\consumer
qi check
qi run
qi test
qi build --out .\target\qi\consumer.lybc
qi run-artifact .\target\qi\consumer.lybc
qi pack --out .\dist\consumer
.\dist\consumer\run.cmd
```

消费者预期输出为三行。

```text
Qi / 中文
count=3
total=16
```

pack 的输出目录需要为新目录。包中包含当前平台的 runner、已验证制品、源码与清单身份。发布包的目标 OS/架构由该 runner 决定。

原有 `examples/summary.qi` 继续提供平铺的 Summary/summarize/main，以便现有宿主样例按原函数名和类型名绑定。可导入入口中的 Summary 属于 `qi_std.lib` 命名空间。
