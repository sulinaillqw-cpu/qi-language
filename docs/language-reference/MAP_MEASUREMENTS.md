# Map 规模与预算实测

需求版本 382 的采样复用同一份 Qi 源码，分别由保留的 v12 编译器与当前 v13 编译器处理。每个样本创建 `Map<Int,Int>`，依次插入 n 个不同键，再检查长度、首键、末键和缺键结果。源码 SHA256、可执行文件 SHA256、制品 SHA256、完整 profile、stdout、错误与用量保存在结果 JSON 中。[发布CLI结果](F:/qi语言/target/verification/language-continuation-382-map-current-release/result.json)、[首轮debug结果](F:/qi语言/target/verification/language-continuation-382-map-current-first/result.json)

下表采用最终发布轮。旧CLI为保留的需求379静态CRT release构建，新CLI为需求382静态CRT release构建。首轮新CLI采用debug构建，三种规模的指令、value work、引用复制和存储槽位计数与发布轮一致，首轮实际耗时分别为22.6996、22.7457和76.7711ms。两轮SDK例程源文件相同，均采用debug构建，各轮二进制SHA256分别保存在报告中。每轮使用该轮的同一执行器分别运行旧制品和新制品。

## CLI 原配置

执行入口为 `qi run --bounded --metrics`。新旧采样使用相同的 100000 指令、1000 ms deadline、10000000 execution work 和 10000000 value work 上限。值策略允许最多 1000000 次引用复制及 1000000 个存储槽位，执行 workspace 上限为 67108864 字节。List 策略使用 100000 个元素、67108864 字节数组请求和每 256 个元素一次检查点。[CLI profile 与逐项用量](F:/qi语言/target/verification/language-continuation-382-map-current-release/result.json)

| 项数 | v12 结果 | v12 已消耗指令 | v12 已消耗 value work | v13 结果 | v13 指令 | v13 value work | v13 进程耗时 ms |
| ---: | --- | ---: | ---: | --- | ---: | ---: | ---: |
| 10 | 成功 | 2134 | 11590 | 成功 | 499 | 3003 | 23.9722 |
| 100 | LYI5021 指令额度耗尽 | 100000 | 876116 | 成功 | 4189 | 52773 | 19.8386 |
| 1000 | LYI5021 指令额度耗尽 | 100000 | 876116 | 成功 | 41089 | 3226404 | 31.0403 |

失败行记录终止时的累计用量。10 项的 v12 发布CLI进程耗时为21.8933ms，v13发布CLI为23.9722ms，进程耗时包含启动和源码处理。以上是这次采样的观测值，跨语言或跨机器性能比较需要各自的对应工作负载结果。

| 项数 | v13 引用复制 | v13 存储槽位 | v13 execution workspace 字节 |
| ---: | ---: | ---: | ---: |
| 10 | 287 | 86 | 1408 |
| 100 | 7082 | 5351 | 8608 |
| 1000 | 520532 | 503501 | 80608 |

## SDK 默认配置

SDK 使用同一 SDK 采样程序解码并运行新旧制品，执行 profile 为 `OperationLimits::default()`。其执行指令上限为 50000000，deadline 为 60000 ms，execution work 为 100000000，value work 为 200000000，引用复制为 20000000，存储槽位为 20000000。List 上限为 10000 个元素，每 64 个元素一个检查点。制品解码另有独立 30000 ms 控制和有限 codec/preparation 策略。[SDK profile 与逐阶段报告](F:/qi语言/target/verification/language-continuation-382-map-current-release/result.json)

| 项数 | v12 结果 | v12 已消耗指令 | v12 已消耗 value work | v13 结果 | v13 指令 | v13 value work |
| ---: | --- | ---: | ---: | --- | ---: | ---: |
| 10 | 成功 | 2134 | 11590 | 成功 | 499 | 3003 |
| 100 | 成功 | 133129 | 1215466 | 成功 | 4189 | 52846 |
| 1000 | LYI5025 引用复制额度耗尽 | 2895523 | 71001293 | 成功 | 41089 | 3238128 |

v12 的 1000 项样本在 19999805 次已完成引用复制后，下一次复制触及额度并终止。v13 完成后的引用复制为 520532。CLI 与 SDK 的检查点批次分别为 256 和 64，因此相同指令数下的 value work 计数存在差异。

## 实现与适用范围

Map 保留不可变 List 包装。Int、有限 Float、Bool 和 String 键使用受预算、deadline 与取消控制的原生顺序扫描。查询最多比较 n 个键，复合键继续调用 Qi 深相等。更新已有键通过一次 `list_set`，新增键通过一次 `list_append`，删除命中键通过一次 `list_remove`。更新保留键位置，删除保留其余顺序，旧 Map 值继续可用，`get` 的 fallback 按普通参数求值。

单次更新复制 O(n) 个元素句柄，连续插入 n 个不同键累计复制 O(n²) 个句柄。原实现每次更新反复 append，累计插入可能达到 O(n³) 复制。1000 项样本仍产生 520532 次引用复制和 503501 个存储槽位，容量继续受不可变复制成本与配置上限约束。

本次千级成功覆盖上述 Int 键插入和查询样本。复合键、长字符串、连续更新与更大规模的容量由对应比较成本、复制次数和实际 profile 决定。相关操作与函数值共同使用 v13 制品格式，现有 v12 制品按其原有操作运行。
