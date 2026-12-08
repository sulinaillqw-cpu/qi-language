# Qi 语言参考

## 程序与类型

普通程序入口为 `fun main() { ... }`，参数为空且返回 Unit。顶层提供函数、struct 和 enum 声明。语句通过换行分隔。块末的 `}` 可结束最后一条语句，注释从 `//` 延续至行尾。

```text
struct Point { x: Int
    y: Int }
enum Event { Idle
    Moved(Point) }
fun twice(value: Int) -> Int { return value * 2 }
fun main() {
    let point = Point(x: twice(2), y: 3)
    match Event::Moved(point) {
        Event::Idle => {}
        Event::Moved(position) => { println(position.x) }
    }
}
```

| 类型 | 值与操作 |
| --- | --- |
| Int | 有符号受检 i64，整数溢出、除零和越界有运行错误 |
| Float | finite f64，支持小数和指数，Int 转换显式执行 |
| Bool | true/false，支持 !、&&、|| |
| String | 不可变 UTF-8，字符访问按 Unicode scalar |
| struct/enum | 名义类型，字段与 payload 类型固定 |
| List<T> | 不可变序列，元素可为 Int、Float、Bool、String、名义聚合或函数签名 |
| Map<K,V> | 不可变映射，通过类型化 Map 操作建立与更新 |
| fun(Int) -> Int | 可返回、传参并放入聚合的函数值，按完整签名匹配 |
| Unit | 无值函数结果，用于函数返回位置 |

函数参数需要类型标注。返回类型可标注或推断，递归函数需要显式返回类型。`let` 的类型由初值固定，随后可通过 `=`、`+=`、`-=`、`*=`、`/=`、`%=`、`&=`、`|=`、`^=`、`<<=`、`>>=` 对已有局部绑定重赋同类型新值（参数、match 绑定及闭包捕获只读）。结构字段通过构造新值或结构体展开更新语法 `User(role: "admin", ..base)`（或纯拷贝 `User(..base)`，基础表达式按源码顺序精确求值一次）生成不可变新值。聚合值的拥有关系必须无环，函数签名可引用包含该函数字段的名义类型。直接 List<List<T>> 仍受共享 schema 约束。

## 表达式与控制流

优先级从高到低为一元 `-`/`!`/`~`，乘除与取模（`*` `/` `%`），加减（`+` `-`），位移（`<<` `>>`，受检移位范围 `0..64`），按位与（`&`），按位异或（`^`），按位或（`|`），比较（`< <= > >= == !=`），`&&`，`||`。同类型 Int 或 Float 可做数值比较和加减乘除，Int 额外支持受检取模 `%`（除零与 `i64::MIN % -1` 产生确定性受检运行错误）与受检 64 位位运算（`&`/`|`/`^`/`<<`/`>>`/`~`，移位越界 `<0` 或 `>=64` 产生受检运行错误），String 的 `+` 连接文本，String/Bool 支持相等与不等。密码学预置原语 `crypto_sha256(String) -> String`、`crypto_hmac_sha256(String, String) -> String`、`crypto_constant_time_eq(String, String) -> Bool` 在共享字节码 v14 下由受检 VM 直接执行并按每 64 字节块计费与响应取消/超时。

`&&` 与 `||` 短路，执行到的操作数求值一次。跳过的分支仍需通过类型检查。同一名义类型的 struct/enum 递归比较内容，List 按长度与顺序比较，Map 按键值关联比较。不同名义类型不能比较。

```text
fun positive(value: Int) -> Bool {
    return value != 0 && 10 / value > 0
}
fun main() {
    let total = 0
    for index in 0..4 { total = total + index }
    while total > 0 {
        total = total - 1
        if total == 2 { continue }
        if total == 1 { break }
    }
    assert(!positive(0))
}
```

`for` 同时支持左闭右开整数范围（`for i in 0..n`）与直接遍历 `List<T>` 元素（`for item in items`）。范围循环起点求值一次、终点逐轮求值；集合循环先对列表表达式求值一次，再按序绑定元素且与 `break`/`continue` 兼容。`if`/`while` 条件必须为 `Bool`。`if` / `if let` 与 `match` 既可作为语句也可作为**求值表达式**（`let x = if cond { a } else { b }`、`let y = match ...`、`return if ...`、`return match ...` 或函数实参/结构体字段中；`if` 表达式必须包含 `else` 分支，`match` 支持单行 `Pat => expr`、块尾表达式 `{ let v = ...; v * 2 }` 与可选逗号），同时支持 `enum` 变体与 **`Int`（含负数）/ `String` / `Bool` 标量字面量**穷尽匹配、多模式合并（`200 | 201 =>`、`Enum::A | Enum::B =>`，无绑定变量）与短路 `Bool` 条件守卫（`Pat if cond =>`，带守卫分支不计入穷尽覆盖，`Int`/`String` 仍需末尾 `_`，`Bool` 需覆盖 `true` 与 `false` 或 `_`）。`if let Pattern = expr { ... } [else { ... } | else if ...]` 为枚举解构语法糖（同样支持 `|` 多模式），在前端直接降级为 `match`。

## 文本与数值

字符串转义支持 `\"`、`\\`、`\n`、`\r`、`\t`、`\uXXXX` 和 `\u{H...}`。四位 Unicode 转义支持成对 UTF-16 surrogate，孤立 surrogate、空转义和超过 U+10FFFF 的码值被拒绝。此外支持原始字符串字面量 `r"..."` / `r#"..."#`（反斜杠与内嵌引号按字面保留，适合正则表达式）以及格式化插值字符串 `f"hello {name}, n={x + 1}"`（显式支持 `String`/`Int`/`Float`/`Bool`，使用 `{{` 与 `}}` 转义字面花括号，不影响普通 `"..."` 中 `${...}` 文本）。标识符使用 ASCII 字母、数字和下划线，并以字母或下划线开头。

`string_length` 返回 scalar 数量，`string_char_at` 返回 scalar 整数码值，`string_from_char` 建立单字符文本。`string_with_char_at` 返回替换后的文本。`string_contains` 与 `string_equals` 使用原始内容比较。字符串操作保持原始 Unicode 序列。

Int 文本转换使用 `int_to_string` 和返回 ResultInt 的 `int_from_string`。整数字面量支持十进制、十六进制（`0xFF_00`）、二进制（`0b1010_0101`）、八进制（`0o755`）及下划线分隔符（`1_000_000`）。固定 OptionInt/ResultInt 预置函数继续可用。通用业务错误可使用自己的 enum 和 match 表达。

Float 示例为 `1.25`、`3.141_592`、`1e3`、`1.25e-2`。小数点两侧需要数字，`1..3` 保持整数范围。转换函数为 `float_from_string`、`float_to_string`、`int_to_float`、`float_to_int`。NaN、infinity、非有限运算结果、除零及非法转换有明确错误。正负零数值相等。

## 模块、本地包与泛型

```text
module geometry.model
struct Box<T> { value: T }
fun identity<T>(value: T) -> T { return value }
```

另一个文件可写 `import geometry.model as model`，再调用 `model.identity<Int>(1)` 或构造 `model.Box<Int>(value: 1)`。无 as 时别名为模块最后一段。类型标注与枚举模式也支持限定名及泛型实参。

src 子目录按路径形成模块，依赖包在模块名之前加本地依赖别名。无 module 的旧 src 直属文件保留平铺调用。顶层 `fun`/`struct`/`enum` 支持可选可见性修饰符 `pub`（默认公开）与 `priv`（模块内私有，跨模块引用返回 `QI4306` 且在 LSP 补全中自动隐藏）。一个逻辑模块对应一个源码文件，公开声明对导入者可见。顶层声明预收集支持循环 import，依赖中的 main 无法替代根入口。

泛型函数、struct 和 enum 通过 AST 单态化生成闭合类型。字面量、已知局部类型及显式普通函数返回签名可辅助推断函数类型实参，推断不足时使用显式类型实参。名义类型应用显式传参。每次编译限制为 4096 个具体实例、32 层同时展开及 1,000,000 次展开访问。递归实例膨胀返回 QI4403。

本地包声明及版本行为见 qi_std。当前支持 path 依赖与构建身份核对，版本字段提供包描述，加载器尚不执行语义版本约束。[qi_std 接口](../../libraries/qi_std/README.md)

## List、Map 与闭包

```text
fun main() {
    let numbers = [3, 5, 8]
    assert(list_length(numbers) == 3)
    assert(numbers[0] == 3)
    let scores = Map { "Qi": 3, "Std": 5 }
    assert(map_get(scores, "Qi", -1) == 3)
    let total = 0
    total += numbers[1]
    assert(total == 5)
    let base = 4
    let add = fun(value: Int) -> Int { return base + value }
    base = 100
    assert(add(2) == 6)
}
```

List 支持非空字面量 `[a, b, c]`（支持多行与末尾逗号）、空构造 `List<T>()`、下标读取 `xs[i]`（等价于 `list_get(xs, i)`）及 `list_length`/`list_get`/`list_append`/`list_set`/`list_remove`。set 和 remove 返回新的 List，索引越界产生受检运行时错误。Map 支持非空字面量 `Map { k1: v1, k2: v2 }`、空构造 `Map<K, V>()` 及 `map_new`/`map_length`/`map_contains`/`map_get`/`map_put`/`map_remove`。缺键的 get 返回 fallback，fallback 按普通参数求值。Map 键使用语言相等规则，已有键更新保留位置，原 Map 保持可用。

当前 List append/set/remove 各需要 O(n) 元素句柄复制。Map put 通过一次 set 或 append 更新，命中的 remove 通过一次 remove 更新，单次更新为 O(n) 复制，连续插入 n 个不同键累计为 O(n²) 复制。Int、有限 Float、Bool 和 String 键采用有预算控制的原生顺序扫描，复合键采用 Qi 深相等扫描，查询均最多比较 n 个键。Map 相等最多进行 O(n²) 键比较。数据规模、元素比较成本与 profile 决定实际可用容量。

同一 Int 键采样在原 CLI 的 100000 指令、1000 ms 配置下，10/100/1000 项均已完成，分别使用 499/4189/41089 条指令。完整源码、失败对照、SDK 独立配置和用量见实测记录。[Map 规模与预算实测](MAP_MEASUREMENTS.md)

函数类型写作 `fun(Int) -> Int`，省略返回部分的 `fun(Int)` 等价于 `fun(Int) -> Unit`。闭包在创建时按值保存捕获，参数类型显式标注，返回类型可推断。函数值可返回、传参、保存到 struct/enum/List/Map，同类型的局部绑定可重赋。被调用表达式先求值一次，随后按源码从左到右求值参数。函数值的相等比较产生 QI4201，跨 Program 使用产生受检错误。完整示例见函数值文档。[函数值与闭包](FUNCTION_VALUES.md)

## Application 宿主服务

Application 使用 `app_main(List<String>) -> AppResult`，通过结果返回 stdout、stderr、exit_code 和输出计划。文件读取与输出预检使用显式能力。新时间、JSON、HTTP、数据库操作由配置后的宿主服务提供，参数、授权和计量遵循共享契约。

`sys_now_millis`、`sys_json_get`、`sys_http_get` 和 `sys_db_query` 返回可 match 的 Sys 结果。引用新操作或对应类型时追加完整新服务 prelude，旧 Application 源码保留原六个预置声明与顺序。普通 Typed 的 main 与指定函数调用使用独立入口。[宿主扩展契约](../host-sdk/APPLICATION_EXTENSIONS.md)

## 运行与工具

当前 CLI 提供 `new`、`check`、`run`（含 `--bounded`、`--metrics`、`--profile [--json]`）、`eval`、`repl`、`bench`、`playground`、`build`、`run-artifact`、`test`（含 `--filter`、`--metrics`、`--json`）、`replay`、`cartridge`、`hub`、`fmt`、`pack`、`debug`、`explain`、`editor`、`lsp`（含 `///` 文档注释 Hover 与补全）和 `dap`。`check --json` 提供结构化诊断，源位置使用 UTF-8 字节偏移及可得行列。

运行资源限制采用协作检查。compile、lower、prepare、input、run、output 各阶段的覆盖范围和用量应分别记录。普通 Typed 启动编译尚无硬抢占保证。源码模块与泛型 helper 继续使用既有共享 IR，Float 与新服务使用共享 v12 契约，旧制品由对应版本兼容路径处理。
