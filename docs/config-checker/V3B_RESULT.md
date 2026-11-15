# V3b：真实 Qi 聚合源码验证

日期：2026-11-13；需求确认 **277 ready**，同会话英文执行门禁和68个输入指纹在源码实施前完成。[实施登记](V3B_IMPLEMENTATION_REGISTRY.md)限定十九路径，13既有修改、6新增测试文件，无清单或锁变化。

## 已接通的能力

`.qi` 源码现可声明非递归 struct/enum，使用具名字段构造、字段读取和穷尽的语句 match，经原 CLI 进入共享 HIR、受限 typed lowerer、preparation 和 checked VM。类型跨源文件先收集，Named 参数和返回沿用同实例名义身份；空结构体、无载荷和多个载荷、嵌套聚合均有真实源码验证。

具名字段实参按源码顺序各求值一次，通过有类型临时槽整理为声明布局。match 的表达式只求值一次，逐臂标签测试形成验证器证明，最后明确变体利用前面排除的单例标签。模式绑定分支内只读，不能遮蔽活动名称、跨臂读取或赋值；允许丢弃载荷及末尾覆盖剩余变体的通配臂。未选分支不执行，break/continue 沿实际循环生效。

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

带 schema 的 `qi run` 和 `qi run --bounded` 均使用有限的 checked 管线，具体策略见登记第5节。标量工程继续原执行路径与控制台输入约定。新路径拒绝 InputLine，失败不返回部分输出；原 CLI 对成功缓冲输出额外打印一个换行的行为保留。

## 五种操作与边界

新增 ConstructStruct、ConstructEnum、ReadField、TestVariant、DecomposeVariant，内存指令总数50→55。不分配 wire opcode、版本或新诊断号，旧 writer 和 VM 在文件创建、参数复制或建帧前拒绝新形态。

准备阶段检查所有指令 metadata，包括不可达位置。枚举 local 保存可能标签集合，栈携带来源或标签谓词；覆盖 local 会使旧来源与谓词失效，合流取标签并集并重排弱化事实。解构必须来自当前 local 的精确单例标签，VM仍校验实际身份和标签。状态、位集、复制、合流、查找和机器临时均计入对应显式预算。

构造沿用 ValueContext 的7+3m费用，字段读取6、标签读取3、布尔构造4、每载荷复制6。解构先验证整个父值，再统一检查全部载荷的引用和work预算及栈容量，随后才复制首个载荷。空载荷和失败用量快照有专项测试。资源控制仍是协作式计量，前端分析、宿主输入构造、普通Clone、schema既有内存、allocator额外空间和析构在其边界外。

## 验证证据

- 共享 HIR/bytecode/VM/build：**348 passed、0 failed**，包含原有bytecode/VM/build的229项、本次纳入的既有HIR80项及本片新增39项；准确分组以[JSON](../../target/verification/v3b-shared-tests.json)和[日志](../../target/verification/v3b-shared-tests.log)为准。
- 原 Qi frontend/CLI：**70 passed、0 failed**，见[JSON](../../target/verification/v3b-qi-tests.json)和[日志](../../target/verification/v3b-qi-tests.log)，包含原59项及新前端7项、真实CLI4项。共享与Qi合计**418项**，本片新增**50项**，重复复验不累计。
- 新共享测试为 lowerer16、preparation14、VM8、writer1。复合测试中的表格案例、预算维度和两种run模式不重复累计为独立测试。
- 最终指定共享及CLI全目标编译、十九Rust文件格式、独立交叉审阅、源码范围和原产物保全，由[最终记录](../../target/verification/v3b-final-checks.json)汇总。
- 上述文档示例另存为真实[main.qi](../../target/verification/v3b-source-demo/src/main.qi)，`check`、`run`、`run --bounded`均exit0，两种运行输出5。源码及实际CLI身份见[示例记录](../../target/verification/v3b-source-demo.json)。

首轮失败证据保留：VM三个费用断言漏算旧StoreLocal的3单位签名校验；lowerer新测试将owned API误传借用；CLI两个成功断言漏计既有尾换行。分别修正测试后复验，没有降低生产预算或改变原输出以迁就测试。独立审阅另发现 match 某臂break与后续return组合被前端错误当作全返回，已修正为normal/return/break/continue四出口分析，仅正常路径继续后续语句，循环消费自己的控制出口。在原组合测试增加3个嵌套拒绝反例及1个内层loop正例后，完整Qi70项再次通过，独立复核0阻塞。

## 保全与仍待交付

[预检](../../target/verification/v3b-preflight.json)登记68输入、十九源码路径及17份历史证据。其余55源码/清单/锁、六项受保护原文档、12原产物、10固定黄金和历史失败证据保持；没有刷新原源基线。共享既有.gitignore及他人工作保留。此次没有游戏构建/运行、源码快照、恢复、提交、发布或远程写入。

本片完成聚合语言链路。List、泛型、系统I/O、业务运行器、codec/reader、完整C1和配置检查器业务仍待交付；[34项产品验收](../../PRACTICAL_TOOL_ACCEPTANCE.md)和独立机器验证保持未执行。原V3a/V2结果保留各自历史时点，不能追溯改写为当时已经具备新语法。
