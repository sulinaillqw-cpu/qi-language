# for 当前行为的可执行例子

这三个独立 Qi 项目用于核对 D05 的现状：终点何时求值、起点是否重复求值，以及循环体给循环变量赋值后会发生什么。它们通过本地 Qi CLI 和真实共享 VM 运行，不需要云端。

用户现已明确确认 D05：保留递增半开区间、终点每次检查求值、循环变量可赋值及 continue 递增一次。这些例子与 CLI 回归共同作为[已确认规格](../../SPEC.md)的验收依据；本轮只更新文档，没有修改语言实现。

先按[仓库说明](../../README.md)构建 `target/debug/qi.exe`。下列三组 PowerShell 命令均从仓库根目录执行，可以独立选择运行；`finally` 会回到原目录。命令中的 `..\..\..` 从示例项目回到仓库根目录。

## 1. 循环体修改终点

源码：[end-rechecked/src/main.qi](end-rechecked/src/main.qi)。终点局部变量初始为 5，第一轮后改为 2。当前每次条件检查都重新读取它，所以仅访问 0、1；最终变量为 2。

```powershell
Push-Location .\verification\for-semantics\end-rechecked
try {
    & ..\..\..\target\debug\qi.exe check
    & ..\..\..\target\debug\qi.exe run
} finally { Pop-Location }
```

`check` 应成功；`run` 的预期输出（忽略末尾额外空行）：

```text
01
2
```

如果终点只在进入循环时保存一次，这个程序会继续访问 2、3、4，因此可用来区分两种语义。

## 2. 起点与终点函数的副作用

源码：[endpoint-effects/src/main.qi](endpoint-effects/src/main.qi)。当前起点函数调用一次；终点函数在两次成功检查和最后一次失败检查时各调用一次。

```powershell
Push-Location .\verification\for-semantics\endpoint-effects
try {
    & ..\..\..\target\debug\qi.exe check
    & ..\..\..\target\debug\qi.exe run
} finally { Pop-Location }
```

`run` 的预期输出：

```text
start
end
body:1
end
body:2
end
```

因此不能把当前 `for` 简单解释为“先求两端再遍历一个固定范围”。终点函数的输出副作用会重复出现。

## 3. 给循环变量赋值

源码：[assigned-counter/src/main.qi](assigned-counter/src/main.qi)。每轮先记录 `i`，再将其加 2；当前循环尾还会加 1，所以依次访问 0、3、6。

```powershell
Push-Location .\verification\for-semantics\assigned-counter
try {
    & ..\..\..\target\debug\qi.exe check
    & ..\..\..\target\debug\qi.exe run
} finally { Pop-Location }
```

`run` 的预期输出：

```text
036
```

这证明循环变量赋值会影响后续迭代，现已作为 D05 的正式规则保留。

## 回归覆盖

CLI 回归测试直接加载这三个源文件作为输入，避免示例与自动检查各自漂移。它们的运行结果以及 `continue`、嵌套循环、空区间和极值附近区间的行为，由 `crates/qi_cli/tests/cli_regressions.rs` 检查。
