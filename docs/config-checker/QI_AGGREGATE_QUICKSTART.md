# 已验证的 Qi 聚合示例

2026-11-13，需求286仅授权本轮四项文档工作和既有示例复验。源码后缀是 **`.qi`**。下面使用已有工程和已有可执行文件；本轮没有构建、复制源码或创建新示例。

## 直接运行

在PowerShell执行：

```powershell
Set-Location -LiteralPath 'F:\qi语言\target\verification\v3b-source-demo'
$qiExe = 'F:\qi语言\target\verification\v2-build\debug\qi.exe'
& $qiExe check
& $qiExe run
& $qiExe run --bounded
```

check实际输出：`check ok: 1 module(s), 2 function(s), entry main`，其中main在CLI输出中带反引号。两种run均输出`5`，随后有原CLI保留的一个额外空行；精确stdout为`5\n\n`。三次命令均exit0，实际身份和原始输出见[本轮复验](../../target/verification/post-v3b-example.json)。这个target目录是开发机验证缓存，不能作为独立软件交付物。

## 完整源码

[已有main.qi](../../target/verification/v3b-source-demo/src/main.qi)：

```qi
struct Point {
    x: Int
    y: Int
}
enum Event {
    Idle
    Moved(Point)
}
fun measure(event: Event) -> Int {
    match event {
        Event::Idle => { return 0 }
        Event::Moved(point) => { return point.x + point.y }
    }
}
fun main() {
    let event = Event::Moved(Point(y: 3, x: 2))
    println(measure(event))
}
```

该目录的[qi.toml](../../target/verification/v3b-source-demo/qi.toml)只有project表及`name = "aggregate_demo"`。`Point(y: 3, x: 2)`可按任意字段书写顺序构造，每个实参按源码顺序求值；字段读取按声明身份解析。match是语句，覆盖全部变体，其payload绑定只在所选分支内只读可见。`Event::Idle`无括号。

## 能力和证据的边界

这个示例证明真实源码经原CLI完成聚合构造、Named参数、字段读取和match。反序字段副作用、单次scrutinee、循环跳转、错误span和预算失败另有[V3b源码回归](../../crates/qi_cli/tests/aggregate_cli.rs)；上一轮共享348项、Qi70项共418测试是[历史V3b结果](V3B_RESULT.md)，本轮没有重跑或增加该计数。

当前入口仍为零参Unit的`main()`。List、本地文件服务、`app_main`与配置检查器业务尚未实现；不能把本例输出5当作产品文件验收。后续顺序见[交付顺序](POST_V3B_DELIVERY_ORDER.md)，候选语法不可直接拿来运行。
