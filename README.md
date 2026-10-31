# Qi Language

> Qi Language（Qi 语言）是一门面向桌面与移动端、面向 AI 时代软件开发的通用高级语言。
> 当前 v0.3：共享 VM v10 链路完整（`new -> check -> run`），拥有循环/赋值/输入/
> 字符操作；**五子棋双达成**——`gomoku/` 控制台版 + 点开即玩的 `五子棋.exe` 桌面版。
> 规格与阶梯路线见 [SPEC.md](SPEC.md)。

## ⚠️ 重建沿革（2026-10-31）

原工作空间（2026-09 建）在 10 月的磁盘清理中遗失且未进回收站。本仓库为**忠实重建**：
架构、crate 划分、语言契约、错误码、CLI 行为全部按原设计恢复；金语言共享层按 v10
契约重建（13 套测试全绿），qi 前端逐文件按会话记录原样恢复。git 历史从本基线重新开始。

## 架构：Kotlin 之于 JVM

Qi 拥有自己独立的语法前端；**字节码与虚拟机直接复用金语言（Jin Language / lyi）**：

```text
src/*.qi ──> qi_frontend（词法/语法/语义，QI#### 诊断）
              │
              ▼ 降级为
        lyi_hir::TypedProgram（共享 Typed IR）
              │
              ▼ lyi_bytecode::lower_typed_program
        字节码（与金语言同一格式，零改动复用）
              │
              ▼ lyi_vm::run
        CPU 参考虚拟机（与金语言同一个 VM）
```

金语言升级 VM 能力，qi 自动受益。qi 不修改金语言任何源文件。

## 快速开始（当前 Windows 开发机）

```powershell
# 构建 qi CLI（需 F:\lianyi编程语言 存在——路径依赖）
& 'C:\Users\Xiao Lin\.cargo\bin\cargo.exe' build -p qi_cli

# 创建并运行示例项目
& .\target\debug\qi.exe new demo
Set-Location .\demo
& ..\target\debug\qi.exe run
```

预期输出：

```text
Hello, Qi!
1..10 sum = 55
countdown: ---go
```

## qi v0.3 语言面

- 无分号、`fun` 关键字、`let` 不可变绑定、`x = expr` 赋值、`if/else`、
  `while` 循环、`for i in a..b` 区间循环、`break`/`continue`、`return <值>`。
- 类型：`String`、`Bool`、`Int`（i64 检查运算）。
- **递归**：直接/互递归可用（返回类型无法推断时要求 `->` 标注）。
- **`+` 双语义**：`Int + Int` 检查加法；`String + String` 自动拼接。
- **字符串相等**：`==` 自动降级为共享 `string_equals`（`!=` 暂缺）。
- 共享预导入：`print`、`println`、`assert`、字符串四件套、v9/v10 字符与解析
  操作（`string_length`/`string_char_at`/`string_from_char`/`string_with_char_at`/
  `int_from_string`/`int_to_string`/`string_equals`）、控制台输入 `read_line`。
- 诊断：`QI3xxx` 词法/语法、`QI4xxx` 语义；运行期错误来自共享 VM（`LYI5xxx` 语义）。

## 五子棋（里程碑程序）

**点开即玩的桌面版**：`F:\qi语言\五子棋.exe`（源码 `crates/qi_gomoku_app/`）。
双击打开 9×9 图形棋盘，鼠标点击落子，黑白轮流，五连胜弹出胜局提示，
"重新开局"随时清盘。规则引擎是纯 qi（`game.qi`）：应用启动时把 qi 源码编译成
共享字节码，之后**每一次点击都通过 `lyi_vm::run_function` 在共享 VM 上执行
qi 函数**——窗口壳是 Rust，游戏规则是 qi。

控制台版在 `gomoku/`：双人轮流输入行列坐标，约 190 行纯 qi。

## v0.3 边界（诚实声明）

- 无裸 `return`、无 Option/Result 语言级类型与 `try`（`ResultInt` 仅通过共享
  预导入函数可用）、无字符串 `!=`。
- 无 struct/enum/match（P3b DataCore 是下一刀）。
- 无 `fmt`、`test`、`build`、`pack`、`explain`（阶梯 P6）。
- `while true { }` 是合法死循环（与主流语言一致），无指令数上限。
- 仅 Windows 开发机验证；无 Linux、无移动端、无干净机器证据。
- 不宣称"万物通用"或"已支持 AI 开发"——那是阶梯 P7 的目标，不是现状。

## 命名空间

正式名 **Qi Language**；技术命名空间 `qi` CLI、`qi_*` crate、`.qi` 扩展名、`qi.toml` 清单，
与金语言的 `lyi` 家族严格分离、互不迁移。

## 相关文档

- [SPEC.md](SPEC.md)：完整规格、三大决策、发展阶梯（第 6 节）。
- 金语言工程：`F:\lianyi编程语言`（qi 的路径依赖指向该目录；移动目录需同步更新
  两个 crate 的 Cargo.toml）。
