# Qi 差异化优势的演示、对照与定位

2026-11-17，需求438。用户选定的四项已交付，包括巡检业务的额度与取消演示、Qi/Lua/Wasmtime对照、Qi/Go/C#测量方案，以及三条对外定位。

## 巡检业务实测

本轮新增一个独立演示caller，通过生产 `qi_inspection_core::Engine::new()`、公开SDK和Store接口加载原始巡检业务。两次独立进程演示均通过，交付的EXE副本另行启动通过。实际编入程序的 `embedded-business.qi` 与原业务源码逐字节一致，前后499项产品源码均匹配431最终清单，摘要为 `ebf7f1e609e5506f8a72f24e85b60ece85c4bbc8a2c3a29ec75cc909fbeb85b5`。本轮直接驱动公共业务核心，界面验收范围沿用各历史收据。[真实业务源码](../apps/inspection-records/src/main.qi) · [演示caller](../verification/inspection-records/advantage-demo-20261117/src/main.rs) · [首轮构建与运行](../target/verification/advantage-evidence-20261117/demo-first/result.json) · [第二轮构建与运行](../target/verification/advantage-evidence-20261117/demo-repeat/result.json)

| 场景 | 实际结果 | 状态核对 |
| --- | --- | --- |
| 预算耗尽 | 为一次合法新增设置64条VM指令上限，实际执行64条后返回 `Run / limit_exceeded / Instructions` | 旧EngineState、revision 1的持久快照、编码payload及SQLite文件字节保持；换新正常配置后新增成功并提交为revision 2 |
| 错误定位 | 返回 `apps/inspection-records/src/main.qi` 第134行第40列，对应 `let record = list_get(records, i)` | 定位表示额度耗尽时的执行位置，直接来自公开HostError，原始源码行可核对 |
| 执行中取消 | 对1000条合法逆序记录执行 `preview_import`，定时线程调用真实取消token，两轮分别在已有595、880条指令的Run阶段返回 `cancelled` | 新正常配置重试成功，结果1000条按编号升序排列；已有revision 2、旧状态和SQLite字节保持 |
| 规则替换失败 | 先启用“已处理必须填写备注”，随后用零指令配置尝试替换规则，得到额度拒绝 | 原严格规则继续生效；空备注编辑被业务拒绝，补充备注后的候选成功 |

取消使用预登记的1、2、4、8、16、32、64、128、256毫秒延迟序列。两个记录轮次均在首个1毫秒尝试观察到Run阶段的正指令取消。该数字描述本机采样条件，取消响应采用实际执行检查点。原始记录保留每次尝试、typed kind的Debug内容、阶段、指令数、源码行列与用量。预算定位和取消共用原始生产业务，错误公开位置字段为文件名、行和列。[首轮原始结果](../target/verification/advantage-evidence-20261117/demo-first/run/result.json) · [第二轮原始结果](../target/verification/advantage-evidence-20261117/demo-repeat/run/result.json)

状态保全实测覆盖候选计算失败及宿主的提交选择。caller先把正常候选保存为revision 1，预算拒绝后保持原值，成功重试后才保存revision 2。导入预览和规则编辑候选由caller保留为候选。最终数据库为revision 2、next_id 3、两条Open记录。SQLite提交故障、提交结果不确定及崩溃恢复的既有验收仍按各自历史范围引用。[实际Store](../crates/qi_inspection_core/src/store.rs) · [历史存储恢复](inspection-records/STORAGE_RECOVERY_391.md)

## 运行入口

当前Windows演示EXE为4,321,792字节，SHA256为 `9320ed914c170b8bfc7ca9a216d3b0bd7afb25fb0f8d1306601ebc1abb364afb`。交付副本实际执行通过，重复传入已有输出目录时返回1，原目录文件的逐项摘要保持。[演示EXE](../target/verification/advantage-evidence-20261117/demo-tool/qi-inspection-advantage-demo.exe) · [交付副本启动与目录保护](../target/verification/advantage-evidence-20261117/delivery-check/result.json)

从项目目录运行，每次使用一个新的输出目录。

```powershell
Set-Location 'F:\qi语言'
& .\target\verification\advantage-evidence-20261117\demo-tool\qi-inspection-advantage-demo.exe .\target\verification\qi-advantage-my-run
```

源码入口与独立锁文件保存在演示目录。构建使用Rust 1.95.0，91个registry依赖的名称、版本、来源和checksum均属于原项目锁文件已有集合。根Cargo.lock的原始摘要保持。源码可通过同一清单重新构建。

```powershell
cargo run --release --locked --manifest-path .\verification\inspection-records\advantage-demo-20261117\Cargo.toml -- .\target\verification\qi-advantage-source-my-run
```

## 三种嵌入方案的对照

比较采用本轮选定的Lua 5.4和Wasmtime 50.0.1。Qi侧核对语言前端、共享VM、SDK及宿主，Wasmtime侧包含规则源码语言、编译器与运行时的职责。文稿逐项对照类型与程序身份、各层预算、取消和阻塞宿主边界、能力授权、规则与包更新、错误定位及Windows/Android现状，关联19份官方页面和当前公开源码。

Lua的指令hook、自定义allocator，以及Wasmtime的fuel、epoch、WIT与资源限制都可参与实现同类需求。Qi的现成整合方式及现有巡检接入构成当前比较依据。Lua和Wasmtime的同业务性能、包体、资源及工程接入数据属于后续实测范围。[完整对照](QI_LUA_WASMTIME_COMPARISON_20261117.md) · [原始资料及摘要](../target/verification/advantage-evidence-20261117/research/runtime-comparison-sources.json)

## Go与C#的公平测量设计

方案复用原74份快照、4组25步操作及既有Go/C#业务和SQLite实现，分别设计长驻业务调用、codec、冷进程启动、构建、保存重开、冲突、规则及资源契约组。它登记Qi源码编译与C# JIT的实际计时边界，保留历史SQLite provider和Busy配置差异，并要求对等实现先通过共同正确性判据。

本轮完成的是测量方案与静态核对。正式采样需按方案实现长驻及分段适配器，记录固定数据和环境、CPU/内存、重复样本、分位数与原始日志。人工成本采用真实活动记录，历史未记录的人时字段保持空值。本轮demo的单机耗时用于复现记录。[测量方案](QI_GO_CSHARP_MEASUREMENT_PLAN_20261117.md) · [8项设计核对与18条本地链接](../target/verification/advantage-evidence-20261117/measurement-plan/design-audit.json)

## 三条对外定位

1. Qi让宿主为业务规则设置执行额度、传递取消和期限，并取得分阶段用量与错误。
2. Qi通过受检函数签名、值类型和Program身份连接宿主与规则，并支持同一Program内的捕获闭包复用与替换。
3. Qi将巡检业务规则放在同一份源码中，通过Rust SDK和共享核心接入Windows与Android。

每条定位的场景、源码、实测及边界单列在定位稿。当前表述以已完成的实现与验收为依据，性能、总成本、第三方采用及更多平台支持按各自的实际证据继续评估。[定位稿](QI_POSITIONING_20261117.md)

## 交付复核

最终复核收据核对三次实际运行、独立只读SQLite结果、原始业务与产品源码身份、交付EXE、官方资料、本地链接、历史交付及日志原前缀，并引用本轮完整文件摘要清单。[最终复核](../target/verification/advantage-evidence-20261117/final-audit/result.json)
