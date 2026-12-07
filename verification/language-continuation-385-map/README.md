# 需求 385 Map 键与预算实测

本目录只驱动冻结的需求 382 发布 CLI，SHA256 必须为 `475d9b9a0b7ca27b10f87a28bd35a79123fdc551b9455047830adf161cb657c4`。运行命令始终是 `qi run --bounded --metrics`，执行预算为原 CLI 的 100000 指令、1000 ms deadline 及其完整原 profile。runner 不构建或修改编译器、运行时，也不增加额度。

```powershell
& 'C:\Users\Xiao Lin\AppData\Local\Programs\Python\Launcher\py.exe' 'F:\qi语言\verification\language-continuation-385-map\measure.py' --output 'F:\qi语言\target\verification\continuation-385-map-repeat-001'
```

`--keys pair2 nested8` 和 `--phases insert lookup` 可限制复测范围。每次必须选择尚不存在的 `target/verification/continuation-385-map-*` 目录，旧证据不覆盖。结果登记需求版本 385、change event 384、CLI 与 runner 身份、各阶段完整 profile、源码 SHA256、每次实际命令、退出码、用量和 stdout/stderr。生成的每个 project 可进入目录直接执行固定 CLI。

正式完整结果为 [result.json](F:/qi语言/target/verification/continuation-385-map-complete/result.json)，独立核对为 [audit.json](F:/qi语言/target/verification/continuation-385-map-complete/audit.json)。复测后可运行 `audit.py <结果目录>` 核对每份源码、日志、端点重复用量和 CLI 身份。预算失败是测量的预期结果，正式批次 813 次中 464 次成功、349 次按预算终止，24 组均为稳定观测括区。

键类型如下。

| 名称 | 大小和构造 |
| --- | --- |
| pair2 | 一层 struct，两个 Int 叶子、两个字段槽位，第二字段为唯一 id |
| nested8 | 两层 struct，三个 struct 节点、八个 Int 叶子、十个字段槽位，最后的 right.d 为唯一 id |
| ascii16 / ascii1024 / ascii8192 | 分别为 16 / 1024 / 8192 UTF-8 bytes，全部为 ASCII，Unicode 标量数等于字节数 |
| unicode1024 | 339 个「汉」+一个 ASCII `a`+六位 ASCII 数字，1024 UTF-8 bytes、346 个 Unicode 标量 |

字符串由公共前缀常量加 `int_to_string(100000 + id)` 构造，后缀保持六位。此处实际 id 小于 4400。整数加法、转换、拼接和建立查找键的开销均保留在总用量中。

四种工作负载先插入 n 个不同键，并断言长度、首键、末键、缺键 get 和缺键 contains。insert 在此结束。lookup 再重复 n 次末键命中和缺键查询。update 再重复 n 次末键更新，最后断言结果和旧 Map 未变。remove 从末键开始逐个删除全部 n 项，并断言结果为空、旧 Map 未变。每个边界对应完整程序累计用量，包含输入构造与结果校验。

采样先在预登记粗网格找成功与失败括区，再探测相邻整数候选。两个端点交替独立启动 CLI 各五次，端点外两侧相邻两个规模各三次。报告限定为这些源码和本机观测到的括区，不能解释为所有 Map 程序的严格容量上限。总进程耗时包含启动和前端阶段，1 秒执行 deadline 从准备完成后开始。

`continuation-385-map-first` 和 `continuation-385-map-final` 保留了用例作者误用 struct 字段分隔与构造括号造成的 QI3002，原源码分别位于 `cases/`、`cases-v2/`，不属于编译器缺陷。正式源码位于 `cases-v3/`，先以 `--smoke-only` 验证各场景，再将完整采样另存新目录。两轮有效字符串测量也保留，不覆盖。
