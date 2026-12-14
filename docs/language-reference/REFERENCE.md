# Qi 语言参考（v1.9.0）

> 本文档与当前 `qi 1.9.0`（共享字节码默认输出 `v17`，支持读取 `v10–v17` 制品，可选 `--artifact-version 16` 兼容导出）编译器、受检虚拟机 `lyi_vm` 与工具链保持严格同步。

## 1. 程序结构、词法与基本类型

普通程序入口为 `fun main() { ... }`，参数为空且返回 `Unit`。顶层支持 `const`、`policy table`、`fun`、`struct`、`enum`、`interface`、`impl` 声明。**语句通过换行分隔，不使用分号 `;`**（块末 `}` 可直接结束最后一条语句）；单行注释从 `//` 延续至行尾，`///` 为文档注释（LSP Hover/补全自动提取）。

```qi
struct Point {
    x: Int
    y: Int
}

enum Event {
    Idle
    Moved(Point)
}

fun twice(value: Int) -> Int {
    return value * 2
}

fun main() {
    let point: Point = Point(x: twice(2), y: 3)
    match Event::Moved(point) {
        Event::Idle => {}
        Event::Moved(position) => { println(position.x) }
    }
}
```

| 类型 | 语义与保证 |
| --- | --- |
| `Int` | 有符号受检 64 位整数（`i64`）；加减乘除、取模、位移越界均触发确定性受检运行错误 |
| `Float` | 有限 `f64`（禁止 `NaN` 与 `Infinity`）；支持小数与科学计数法；与 `Int` 转换必须显式调用 |
| `Bool` | `true` / `false`，支持 `!`、`&&`、`||`（短路求值） |
| `String` | 不可变 UTF-8 文本，字符索引按 Unicode scalar 计 |
| `BytesView` | `.lybc v17` 一等不透明只读不可逃逸字节切片视图（可容纳原始非 UTF-8 字节，支持 `.len()`/`.is_empty()`/`.byte_at(i)`/`.contains(...)` 与 `view_len`/`load_view_u8`，编译期 `QI4603` 与字节码校验器双重禁止逃逸至返回值/结构体/枚举/列表/字典/闭包，零裸指针、零堆分配直通 W^X JIT） |
| `struct` / `enum` | 名义代数数据类型；支持泛型参数、`@layout(c)` / `@repr(c)` 固定二进制帧布局与 `impl` 方法 |
| `interface` | 零 `unsafe` 运行时多态接口（支持自动协变装箱与显式 `Iface::from(v)`） |
| `[T; N]` | 定长标量数组（`Int` / `Float` / `Bool`），可用于 `@layout(c)` / `@repr(c)` 固定帧结构体成员 |
| `List<T>` | 不可变分块持久化序列（32 元素 chunk 结构共享） |
| `Map<K, V>` | 不可变键值映射（确定性插入顺序；原语键首次探查零分配、复用自动懒建 `HashMap` O(1) 索引） |
| `Option<T>` / `Result<T, E>` | 预置通用可空/错误枚举，配合后缀 `?` 传播错误 |
| `fun(Int) -> Int` | 一等函数值与按值捕获闭包，按完整签名结构匹配 |
| `Unit` | 无值返回类型 |

### 模块级编译期常量、绑定与类型标注

- **模块级编译期常量（v1.6.2）**：`[pub | priv] const NAME [: Type] = EXPR` 支持 `Int`、`Float`、`Bool`、`String` 编译期常量表达式折叠（含受检算术、位运算、字符串连接、跨模块 `alias.NAME` 引用、循环依赖检测 `QI4702`、禁止重赋 `QI4704` / 禁止调用 `QI4703`），零字节码与零运行期开销。
- 函数参数必须显式标注类型；返回类型可标注或推断（递归函数需显式标注）。
- `let` 支持类型推断（`let x = 1`）与可选显式类型标注（`let x: Int = 1`、`let r: Rule = MyRule()`，标注接口类型时支持自动装箱）。
- 已有 `let` 局部绑定类型固定，可用 `=`、`+=`、`-=`、`*=`、`/=`、`%=`、`&=`、`|=`、`^=`、`<<=`、`>>=` 重新赋值同类型新值（参数、`match` 绑定和闭包捕获为只读）。
- 结构体不可变更新语法：`User(role: "admin", ..base)` 或纯拷贝 `User(..base)`（基础表达式按源码顺序精确求值一次）。

## 2. 表达式、运算符与控制流

运算符优先级从高到低：
1. 一元 `-` / `!` / `~`、后缀 `?`、方法调用 `.m(...)`、下标 `xs[i]`
2. `*` `/` `%`（受检整数取模，除零与 `i64::MIN % -1` 触发确定性错误）
3. `+` `-`（`String + String` 为连接）
4. `<<` `>>`（受检 64 位位移，移位量 `< 0` 或 `>= 64` 触发错误）
5. `&` → `^` → `|`（受检 64 位按位运算）
6. `< <= > >= == !=`
7. `&&` → `||`（短路求值）

内置零 `unsafe` 密码学原语（共享字节码 `v14+`，按 64 字节块计费并响应取消/超时）：
- `crypto_sha256(String) -> String`
- `crypto_hmac_sha256(String, String) -> String`
- `crypto_constant_time_eq(String, String) -> Bool`

### 循环与模式匹配

- `while cond { ... }`、`break`、`continue`。
- `for` 支持四种集合/范围：
  - 左闭右开整数范围：`for i in 0..n { ... }`
  - `List<T>` 元素遍历：`for item in items { ... }`
  - `Map<K, V>` 键遍历（按确定性插入顺序）：`for k in scores { ... }`
  - 定长数组 `[T; N]` 遍历：`for v in arr { ... }`
- `if` / `if let` 与 `match` 既可作语句也可作**求值表达式**（`let x = if cond { a } else { b }`、`return match ...` 等）：
  - `if` 表达式必须包含 `else` 分支。
  - `match` 块尾表达式以换行分隔（**无分号**）：
    ```qi
    let doubled = match code {
        200 | 201 => {
            let v = code
            v * 2
        }
        c if c >= 400 => 0
        _ => -1
    }
    ```
  - 支持枚举变体与 `Int`（含负数）/ `String` / `Bool` 字面量穷尽匹配、多模式 `|` 与短路条件守卫 `Pat if cond =>`。
  - `if let Pattern = expr { ... } [else { ... }]` 为枚举解构语法糖。
  - 后缀 `?` 支持 `Option<T>` / `Result<T, E>` / `OptionInt` / `ResultInt` 早退传播。

## 3. 文本、数值与内置方法语法糖

- 字符串支持转义 `\"`、`\\`、`\n`、`\r`、`\t`、`\uXXXX`（含 UTF-16 surrogate 对）与 `\u{H...}`，支持原始字符串 `r"..."` / `r#"..."#` 与插值字符串 `f"hello {name}, n={x + 1}"`（`{{` / `}}` 转义花括号）。
- 整数字面量支持十进制、十六进制（`0xFF_00`）、二进制（`0b1010_0101`）、八进制（`0o755`）及下划线分隔符（`1_000_000`）。

### 内置类型常用方法（零额外依赖，支持链式调用）

| 接收者类型 | 内置方法 | 等价语义 |
| --- | --- | --- |
| `BytesView` | `.len()` / `.is_empty()` / `.byte_at(i)` / `.contains("lit")` | 字节长度 / 判空 / 越界受检字节读取（`0..255`，越界报 `LYI5027`）/ 字面子串或编译期 `.rodata_tbl` Auto-AC 扫描 |
| `String` | `.len()` / `.is_empty()` | Unicode scalar 长度 / 判空 |
| `String` | `.upper()` (`.to_upper()`) / `.lower()` (`.to_lower()`) / `.trim()` | ASCII 大小写转换与首尾空白裁剪 |
| `String` | `.contains(sub)` / `.starts_with(pre)` / `.ends_with(suf)` / `.equals(other)` | 确定性子串与相等判断 |
| `String` | `.index_of(sub [, from])` / `.char_at(i)` / `.slice(start, end)` | 按 scalar 索引定位与切片 |
| `List<T>` | `.len()` / `.is_empty()` / `.get(i)` | 长度 / 判空 / 下标读取（亦支持 `xs[i]`） |
| `List<T>` | `.push(v)` (`.append(v)`) / `.set(i, v)` / `.remove(i)` | 返回不可变新列表（尾部 `push` 仅复制 32 元素末块） |
| `Map<K, V>` | `.len()` / `.is_empty()` / `.contains(k)` / `.get(k, fallback)` | 长度 / 判空 / 查键 / 带默认值取值 |
| `Map<K, V>` | `.put(k, v)` / `.remove(k)` / `.keys()` / `.values()` | 返回不可变新映射 / 确定性顺序键列表与值列表 |

函数式形式（`string_length`、`list_append`、`map_get`、`map_keys` 等）全部继续兼容。

### `List<T>` 与 `Map<K, V>` 真实复杂度

- **`List<T>`**：`lyi_vm` 采用 **32 元素分块持久化结构（`PersistentList`，`Arc<Vec>` 结构共享）**。`get` / `len` 为 O(1)；尾部 `push`/`append` 仅复制最后一个至多 32 元素的尾块，摊还接近 O(1)；`set` 仅复制目标块（32 元素）+ 块指针目录；`remove` 仅重排受影响后缀块。
- **`Map<K, V>`**：底层以确定性插入顺序保存条目；对原语键（`Int` / 有限 `Float` / `Bool` / `String`）首次单次探查走零分配快速扫描，复用查询自动懒构建 `OnceLock<Box<HashMap<PrimitiveKey, usize>>>`，后续 `contains` / `get` 均为 **O(1)**；复合结构键走确定性深相等比较。

## 4. `impl` 方法与 `interface` 运行时多态

```qi
interface Guard {
    fun inspect(self, text: String) -> Int
}

struct SqlGuard {
    strict: Bool
}

impl SqlGuard {
    fun is_strict(self) -> Bool {
        return self.strict
    }
}

impl Guard for SqlGuard {
    fun inspect(self, text: String) -> Int {
        if text.upper().contains("DROP TABLE") {
            return -201
        }
        return 0
    }
}

fun run_all(guards: List<Guard>, payload: String) -> Int {
    for g in guards {
        let rc: Int = g.inspect(payload)
        if rc != 0 {
            return rc
        }
    }
    return 0
}
```

- 静态固有方法与唯一匹配的接口实现方法直接静态派发（零闭包开销）。
- 异构 `List<Guard>`、接口参数、接口返回值及带接口标注的 `let g: Guard = SqlGuard(strict: true)` 支持自动协变装箱；也可显式调用 `Guard::from(value)` 装箱。
- 冲突方法名触发 `QI4705`，缺失实现/签名不符触发 `QI4701–QI4704`。

## 4.5 一等 `policy table` 声明与编译器自动 AC 融合（v1.7.0）

### 一等 `policy table`（静态冲突/死规则审计 + $O(\log R)$ 平衡 BSP 决策树）

`policy table` 使用上下文关键字 `policy table`、`when`、`default`（零保留字破坏，普通变量仍可命名 `policy`/`table`/`when`/`default`），编译期执行完备性与死规则静态审计，并将整个策略表直接降级为平衡 $O(\log R)$ 二分空间划分（BSP）决策树，自动享受无箱 Frame JIT（x86-64 / AArch64）与全量协作式限额：

```qi
const HIGH_RISK: Int = 900

pub policy table risk_route(score: Int, tier: Int) -> Int {
    when score >= HIGH_RISK && tier >= 2 => 3
    when score in 500..899, tier >= 1 => 2
    when score >= 200 => 1
    default => 0
}
```

- 谓词支持 `==`、`>=`、`>`、`<=`、`<=`、`<`、`in lo..hi` 与通配符 `_`，同一条 `when` 中多个条件可用 `,` 或 `&&` 连接，边界值支持 `Int` 常量表达式与模块 `const` 折叠。
- 编译期静态审计：
  - `QI4801`：非法表结构（非 `Int` 参数、未知参数、非常量边界、或空区间/自相矛盾区间如 `x >= 100, x <= 50`）。
  - `QI4802`：死规则 / 遮蔽规则（精确检测**单条先序支配**与**多条先序规则区间并集完全覆盖**）。
  - `QI4803`：缺少必选 `default => <expr>` 兜底分支。

### 编译器自动多模式融合（Auto-AC Fusion）

当 `||` 逻辑链中出现针对同一纯 `String` 表达式的 $\ge 4$ 个不同非空字面量 `s.contains("...")` / `string_contains(s, "...")` 检查时，编译器语义层自动将其融合为单次线性时间 **Byte-Class 压缩 DFA Aho-Corasick** 原语扫描（含零 `unsafe` SWAR 8 字节首字符快筛与 4 字节展开 L1 根态跳过），同时严格保持周围非融合项的短路求值顺序，且绝不误触 `Map<String, V>.contains`。

## 5. 统一零 JSON 三层二进制模型：`Frame`（`@layout(c)`）、`View`（`JTP-1`）与 `Wire`（`QI_BIN_ABI_V1`）

声明 **`@layout(c)`** / **`@layout(c, size = N)`**（与旧属性 `@repr(c)` / `@repr(c, size = N)` 100% 等价兼容）固定 C99 布局二进制帧结构体，可通过 `qi_runtime_invoke_pod` / **`qi_runtime_invoke_frame_batch`**（批量零拷贝帧直通，Python/Node 均摊延迟压至 `< 0.3 µs`）走无装箱原生 x86-64 / AArch64 Frame JIT 热路径（支持跨函数 POD-to-POD 调用、`&&`/`||` 逻辑助手与 `[T; N]` 局部直写融合，零 JSON、零堆分配）：

```qi
import qi_std.decimal as dec
import qi_std.jin_abi as j

@layout(c, size = 80)
struct ParticleState {
    id: Int
    score: Float
    active: Bool
    trust: dec.Decimal
    top_scores: [Float; 4]
}
```

- 允许成员类型：`Int`（8B）、`Float`（8B）、`Bool`（1B）、嵌套 `@layout(c)`/`@repr(c)` 结构体、`qi_std.decimal.Decimal`（16B 固定布局）、以及定长标量数组 `[Int; N]` / `[Float; N]` / `[Bool; N]`。
- 内置 **`qi_std.jin_abi`** 沉淀了与 **Jin v30.1–v35** 逐字节对齐的标准契约：`TensorView128`（128B `JTP-1` 零拷贝张量视图）、`MachineProfileFrame`（128B `MP10` v1 硬件画像帧）、`SnapGuardPod64` → `SnapGuardDecision32`（`SGP-1`）、`Motor64`（64B PGA3D 刚体运动子）、`BallF64`（16B 认证球数 `[mid ± rad]`）及 `lyi-cabi/1.0` 协议常量（含 `JIN_STATUS_BUSY = 7`）。
- **一等只读 `BytesView` + `.lybc v17` Section 5 `.rodata_tbl` Auto-AC（RFC-QI-01）**：源码可直接声明 `BytesView` 参数（不暴露任何裸指针，`QI4603` 与 `lyi_bytecode` 校验器静态禁止逃逸至返回值/结构体/枚举/容器/闭包），或沿用 `String` 参数；编译器在 `qi build` 阶段将 $\ge 4$ 条 `.contains("...")` `||` 链直接编译为去重只读常量段 Section 5 **`.rodata_tbl`**（`U32Array` / `AcDfaV1`）与 4 条受检只读指令（`LoadViewU8 (102)`、`LoadRodataU32 (103)`、`ViewLen (104)`、`ScanRodataAc (105)`），宿主经 `qi_runtime_invoke_view` / `Program::invoke_view_pod` 单次调用即可在 x86-64 / AArch64 W^X JIT 中完成原始二进制/文本安检 + `@layout(c)` 数值决策（零堆分配、0 B 漂移、越界统一返回 `LYI5027` / `status = 6`）。
- 用 `qi bindgen FILE.qi --lang c|rust|jin|rust-bridge|jin-bridge|all [--stdlib-prefix std/]` 一键生成带编译期尺寸/偏移静态断言的 C99 / Rust / Jin POD 绑定，以及同时覆盖 `QI_BIN_ABI_V1`（含泛型 `Option<T>` / `Result<T, E>` / `Map<K, V>`）+ `QI_JIN_POD_ABI_V1` + `.qicart` v2 的零 `unsafe` Rust 宿主桥（`--lang rust-bridge`）和双轨零漂移纯 Jin 进程内 W^X JIT 桥（`--lang jin-bridge`）。

## 6. 模块、泛型与标准库 / 官方外库

- `module a.b` 声明模块，`import a.b as b` 导入；顶层支持 `pub`（默认公开）与 `priv`（模块私有，`QI4306`）。
- 泛型函数/结构体/枚举采用受限 AST 单态化（单次编译上限 4096 实例、32 层展开、1,000,000 次访问；递归膨胀报 `QI4403`）。
- **内置标准库 `qi_std` 自动挂载**：无论单文件 `qi run file.qi`、`qi build file.qi` 还是 `qi.toml` 项目（如 `qi new demo --template guardrail`），只要未在 `[dependencies]` 显式覆盖本地 `qi_std`，工具链都会按需自动挂载内嵌 `qi_std` 模块：
  - `qi_std.decimal`（银行级零浮点漂移定点数，支持 `from_cents` / `from_whole` / `format` / `unwrap_or` / `add_or` / `sub_or` 及 `Decimal` 固有方法）
  - `qi_std.json`（RFC 8259 严格防重复键走私 JSON 解析与查询）
  - `qi_std.pattern`：**单正则**采用纯 Qi 线性时间 Thompson NFA（`O(n*m)` 免疫 ReDoS）；**多模式批量匹配** `compile_multi` / `ac_any` / `ac_first` / `ac_count` / `ac_all_ids` 调用受检 VM 内置零 `unsafe` **Byte-Class 压缩 DFA Aho-Corasick**（支持最多 8,192 条字面模式）
  - `qi_std.bytes`（紧凑只读 `BytesView` 与字节缓冲）
  - `qi_std.hash` / `qi_std.codec` / `qi_std.jwt`（SHA-256 / HMAC-SHA256 / Hex / Base64URL / RFC 7519 HS256 JWT）
  - `qi_std.datetime` / `qi_std.net`（RFC 3339 时间窗口 / URL / IPv4 / CIDR / SSRF 防护）
  - `qi_std.text` / `qi_std.list` / `qi_std.set` / `qi_std.jin_abi`（Jin v30.1 `JTP-1` / `SGP-1` / `Motor64` / `BallF64` / `lyi-cabi/1.0` 标准契约）
  - `qi_std.math`（统一数学调度层：`route_math_op` 64B→32B 异构路由与防误用硬闸门、`Motor3D` PGA3D 刚体变换与 `from_rotation_{x,y,z}`、`Point3D` 向量运算、`Ball64` 认证球算术与 `from_interval` 区间构造、`TensorView128` 校验构建器、`SpectralOp`/`fwht_small`、`SparseGraph`、`TtMpo4`、`SymplecticOrbit`）
- **官方外库 `libraries/qi_ext/`**：领域专用可插拔外库（`code_lint`、`curriculum`、`guardrails`、`compute_policy` 硬件无关异构算力路由），与纯语言核心解耦（0 字节内嵌核心/WASM）。详见 [qi_std 接口](../../libraries/qi_std/README.md) 与 [仓库导航](../REPO_INDEX.md)。

## 7. Application 宿主服务

Application 配置文件使用 `app_main(List<String>) -> AppResult`，显式声明外部文件读取、输出预检与可选时间/JSON/HTTP/DB 宿主服务，所有调用共享同一 `CancellationToken` 与绝对 `deadline`。详见 [宿主扩展契约](../host-sdk/APPLICATION_EXTENSIONS.md)。

## 8. CLI 运行模式、预算规则与完整工具链

### `qi run` 与 `qi build` 统一规则

- **默认 `qi run [FILE.qi]`**：
  - 统一默认安全熔断上限：**`50,000,000` 条指令**、**`10,000 ms` 墙钟超时**（新旧字节码 `v10–v17` 行为一致，不存在“用位运算或结构体突然降为 10 万指令”的断崖；纯 `while true {}` 亦会自动熔断而不挂死）。
  - 含 `read_line()` 的交互式终端程序在未指定限制标志时保留实时 `stdin` 读取。
  - 可直接通过 `--max-instructions N` 与 `--timeout-ms M` 调整任意上限。
- **严格沙箱 `qi run [FILE.qi] --bounded [--metrics] [--max-instructions N] [--timeout-ms M]`**：
  - 严格默认限额：**`100,000` 条指令**、**`1,000 ms` 超时**、`65,536` UTF-8 字节 stdout/单字符串上限，禁止 `read_line()`（返回 `LYI5024`）。
- **`qi build [FILE.qi] [--out FILE] [--no-dce] [--artifact-version 16|17]`**：同时支持 `qi.toml` 项目与独立单文件 `.qi`（自动挂载 `qi_std`）编译出 `.lybc` 制品（默认输出 `v17`，指定 `--artifact-version 16` 可导出不含 `.rodata_tbl` 的旧版 `v16`）与 `.qi.json` 身份清单。默认启用**确定性可达函数树摇（DCE）**剪枝未使用的 `qi_std` 死函数（保留全部用户侧导出函数）；可通过 `--no-dce` 或 `QI_NO_DCE=1` 关闭。
- **`qi build --native [FILE.qi] --out FILE.qiaot`**：导出 SHA-256 封签的原生机器码 AOT 制品（`qi run-native` 直接运行）。
- **冷启动加速与本地缓存（v1.9.0）**：
  - 进程级不可变 AST 解析缓存自动复用重复解析的 `qi_std` 与项目源码（显著加速 `qi test`、`qi daemon` 与 `qi mcp`）。
  - 内容寻址、SHA-256 校验的本地 `.qi-cache`（默认存放在系统本地缓存目录 `%LOCALAPPDATA%/qi/cache` 或 `~/.cache/qi`，不污染项目工作区，可用 `QI_CACHE_DIR` 指定路径，用 `--no-cache` 或 `QI_NO_CACHE=1` 关闭）默认开启，自动加速重复 `qi run`、`qi test` 与 `qi replay --source`。
  - **可选常驻守护 `qi daemon start [--idle-secs N] | status [--json] | stop`**：默认关闭（绝不后台悄悄常驻）；显式启动或传入 `--daemon` 后仅监听 `127.0.0.1` 回环并带 256 位常量时间鉴权口令，空闲默认 300 秒（5 分钟）自动退出；底层采用源自 Jin 的 **`JQN1` 24 字节二进制协议（IEEE CRC-32）+ UDP 6G 零握手数据报 + Keep-Alive 持久流（Unix 支持 `AF_UNIX`）+ Wave-Particle 内存热槽缓存**（0 行 `unsafe`）。

### 全套内置子命令

`new`（含 `--template crm|cmdb|guardrail`）、`check [--json] [--daemon]`、`run`（含 `--bounded`/`--metrics`/`--profile`/`--trace`/`--max-instructions`/`--timeout-ms`/`--no-cache`/`--no-dce`/`--daemon`）、`eval`、`repl`、`playground`、`build [--native] [--no-dce]`、`run-artifact`、`run-native`、`bindgen [--lang c|rust|jin|rust-bridge|jin-bridge|all] [--stdlib-prefix std/]`、`audit`、`test [--coverage] [--jobs] [--no-cache]`、`fuzz [--jobs]`、`replay [--jobs] [--no-cache]`、`bench`、`daemon`（`start|status|stop`）、`cartridge`（`keygen|pack|inspect|sign|verify`）、`hub serve`、`fmt`、`fix`、`spec --ai`、`mcp`（stdio JSON-RPC 2.0 7 工具）、`lsp`、`dap`、`deps`、`release`、`self-update`、`pack`、`debug`、`explain`、`editor`。

资源限制采用协作检查，失败时不泄露部分输出（`stdout` 保持完整原子性）。
