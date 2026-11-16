# 401 执行控制验收材料

对应 [EXECUTION_CONTROL_MATRIX_401.md](../../../docs/EXECUTION_CONTROL_MATRIX_401.md)。本目录只新增 401 材料；旧文档、测试与历史证据保留。

新测试：[execution_control_boundaries.rs](../../../crates/qi_host_sdk/tests/execution_control_boundaries.rs)。三个测试分别验证：

1. 输入闭包构造有效参数后取消，返回 Input 错误并保留输入用量，跳过 VM/Output；expired deadline 在闭包前失败；同 Program/binding 用新控制复用成功。
2. 零指令限额返回 Run 错误、源码位置和已完成输入/运行用量；输出闭包取得值后取消仍返回 Output 错误、保留运行及输出用量；新调用成功。
3. SQLite 事务内实际 INSERT 成功后取消，提交前回滚；新控制查询确认无行，同一连接新事务可成功提交。

命令（root 分配的唯一 Cargo 窗口）：`cargo test --locked -p qi_host_sdk --test execution_control_boundaries`。使用绝对 stable 1.95 工具链，沿用当前 target cache。

原始结果目录：`F:/qi语言/target/verification/continuation-401-execution-controls/`。

- `new-boundaries.log`：Cargo 原始标准输出/错误。
- `new-boundaries-result.json`：实际命令、工作目录、工具链版本、UTC 开始/结束、退出码。
- 本目录 `results.json`：完成后归档实际结果与测试源 hash。

矩阵引用的既有测试用于说明现有覆盖，不声称本命令重跑了这些目标。新增测试无 sleep、无外部网络、无 UI/ADB；SQLite 只使用进程内数据库。

实际结果：2026-11-16 UTC 02:06:03–02:06:25，Rust/Cargo 1.95.0，退出码 0，3 passed / 0 failed，测试耗时 0.02s。测试后只对新文件运行 rustfmt，未改变测试逻辑。
