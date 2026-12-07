# 从本地依赖到可运行制品

本教程使用已附带的 qi_std 消费者。先让 PowerShell 可以找到当前交付的 qi 可执行文件，再从仓库根目录进入消费者目录。

```powershell
Set-Location .\libraries\qi_std\examples\consumer
qi --version
qi check
qi run
```

预期输出为三行。

```text
Qi / 中文
count=3
total=16
```

## 查看包关系

消费者的 qi.toml 使用 `[dependencies]` 将 qi_std 指向 `../..`。库必须提供 src/lib.qi，消费者使用 `import qi_std.lib as std`。库内部 import list/text 会解析到同一依赖别名前缀中的模块。[消费者清单](F:/qi语言/libraries/qi_std/examples/consumer/qi.toml)、[库入口](F:/qi语言/libraries/qi_std/src/lib.qi)

消费者先用 list_append 建立三项 List，再把它交给库中的 summarize。库返回自己的名义 Summary，调用方可以读 count 和 total。泛型 list_contains 从参数推断 Int，list_reverse 建立新 List，text_join 连接两段 Unicode 文本。[消费者源码](F:/qi语言/libraries/qi_std/examples/consumer/src/main.qi)

## 运行独立源码测试

```powershell
qi test
```

每个 tests/*.qi 使用自己的 main 与 assert。导入作用于当前文件，测试文件需要自己的 import。测试运行时从输入副本中移除项目 main，保留 helper 与源码位置。消费者测试覆盖本地依赖调用，库自身还提供集合边界、Unicode 文本及 summary 用例。

```powershell
Set-Location ..\..
qi test
Set-Location .\examples\consumer
```

## 格式与错误定位

```powershell
qi fmt --check
qi check --json
qi debug
qi explain QI4402
```

fmt 的检查结果取决于当前源码排版。需要保存规范格式时运行 qi fmt。源码错误保留原文件名和位置，泛型推断不足时可显式写 `std.list_take<Int>(values, 2)`。资源错误与业务断言错误使用不同 kind，应读取实际诊断。

## 编译、重载与打包

```powershell
qi build --out .\target\qi\consumer.lybc
qi run-artifact .\target\qi\consumer.lybc
qi pack --out .\dist\consumer
.\dist\consumer\run.cmd
```

build 输出字节码制品和 `.qi.json` 身份文件。身份包含工具链、清单、源码和 SHA256。run-artifact 先解码验证再运行。pack 生成当前平台的 runner、program.lybc、身份文件、包清单和启动脚本，其目标目录需要为新目录。可以将整个包复制到登记的同平台目标位置后运行，以验证对开发源码目录的依赖边界。

## 继续编写业务

可在消费者 main 中加入下面的代码，使用 Map 和本地闭包。

```text
let prices = map_put(Map<String,Int>(), "巡检", 3)
let multiplier = 2
let calculate = fun(name: String) -> Int {
    return map_get(prices, name, 0) * multiplier
}
multiplier = 100
assert(calculate("巡检") == 6)
```

闭包使用声明时保存的 multiplier。Map 与捕获均保持不可变值语义。后续扩大数据量时，应记录指令、work、List 复制、期限和错误结果，当前 Map 重建成本随规模增长。[语言参考](F:/qi语言/docs/language-reference/REFERENCE.md)、[前端与复杂度边界](F:/qi语言/crates/qi_frontend/README.md)
