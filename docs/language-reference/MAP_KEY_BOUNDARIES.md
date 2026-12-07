# Map 复合键与字符串键预算观测

需求版本 385、change event 384 使用冻结的需求 382 Windows x64 发布 CLI，未修改实现或额度。24 个完整工作负载各得到相邻规模的成功与预算失败观测点。复合 struct 键先触及 100000 指令额度，字符串键先触及 10000000 value work 额度。[完整结果](F:/qi语言/target/verification/continuation-385-map-complete/result.json)、[独立证据核对](F:/qi语言/target/verification/continuation-385-map-complete/audit.json)

## 构建身份与固定配置

执行器为 [最终 382 CLI](F:/qi语言/dist/qi-inspection-382/qi.exe)，SHA256 为 `475d9b9a0b7ca27b10f87a28bd35a79123fdc551b9455047830adf161cb657c4`，版本输出为 `qi 0.3.0 (shared lyi VM, latest artifact v13, reads v10/v11/v12/v13)`。采样前后哈希一致。全部执行命令为 `qi run --bounded --metrics`。

执行 profile 沿用原 CLI 的 100000 指令、1000 ms deadline、10000000 execution work、10000000 value work、67108864 字节 execution workspace。值策略保留 1000000 次引用复制、1000000 个存储槽位、16777216 字节存储字符串与单字符串 65536 字节等原限制。List 策略为 100000 个元素、67108864 字节数组请求和每 256 个元素一次检查点。其余执行、值、降低和 preparation 字段均登记在结果 JSON 中。

1000 ms deadline 从前端与 preparation 完成后开始。记录的进程耗时包含启动、源码分析和准备阶段。测量期间 813 个进程耗时范围为 7.3921–484.5524 ms，未观察到 deadline 或取消失败。本页据资源计数报告预算边界，不据这组进程时间推断孤立 Map 操作速度。

## 键与工作负载

| 键名 | 完整大小 | 唯一部分 |
| --- | --- | --- |
| pair2 | 一层 struct，一个 struct 节点、两个字段槽位、两个 Int 叶子 | 第二个字段 id |
| nested8 | 两层 struct，三个 struct 节点、十个字段槽位、八个 Int 叶子 | 第二个 Block 的第四字段 right.d |
| ascii16 | 16 UTF-8 bytes、16 Unicode 标量 | 最后六位 ASCII 十进制数字 |
| ascii1024 | 1024 UTF-8 bytes、1024 Unicode 标量 | 同上 |
| ascii8192 | 8192 UTF-8 bytes、8192 Unicode 标量 | 同上 |
| unicode1024 | 339 个「汉」+一个 `a`+六位数字，1024 UTF-8 bytes、346 Unicode 标量 | 同上 |

复合键先前字段均固定，全部差异集中在最后的 Int 叶子。字符串使用公共前缀常量加 `int_to_string(100000 + id)`，本次 id 小于 4400，后缀始终六位。整数加法、转换、拼接以及查询键的重新构造都参与累计预算。各项目保留完整类型拓扑与源码。[生成器和用例目录](F:/qi语言/verification/language-continuation-385-map/README.md)

四种工作负载先插入 n 个不同键，并检查长度、首键、末键、缺键 get 和缺键 contains。

- insert 完成这些检查后结束。
- lookup 继续执行 n 轮，每轮查询一次末键和一次缺键。
- update 继续更新末键 n 次，再检查新值、长度及旧 Map 的原末键值。
- remove 从末键开始删除全部 n 项，再检查新 Map 为空、旧 Map 长度及原末键值。

因此下面的 n 同时决定建表大小和后续操作次数，数值代表完整源码程序累计用量。它们不是预先构造 Map 后单次 API 调用的容量限制。

## 相邻规模观测

每个单元格为“成功 n / 相邻预算失败 n”。成功端点和失败端点交替启动独立 CLI，各重复五次；两侧另外两个相邻规模各重复三次。表中 24 组在全部已测样本中保持一致。

| 键名 | insert | lookup | update | remove | 预算失败 |
| --- | ---: | ---: | ---: | ---: | --- |
| pair2 | 70 / 71 | 32 / 33 | 40 / 41 | 49 / 50 | LYI5021 Instructions |
| nested8 | 42 / 43 | 19 / 20 | 24 / 25 | 29 / 30 | LYI5021 Instructions |
| ascii16 | 917 / 918 | 433 / 434 | 536 / 537 | 652 / 653 | LYI5025 Value Work |
| ascii1024 | 134 / 135 | 60 / 61 | 77 / 78 | 94 / 95 | LYI5025 Value Work |
| ascii8192 | 44 / 45 | 20 / 21 | 25 / 26 | 30 / 31 | LYI5025 Value Work |
| unicode1024 | 134 / 135 | 60 / 61 | 77 / 78 | 94 / 95 | LYI5025 Value Work |

ASCII 与中文的 1024 字节工作负载在本次采样中具有相同的指令、value work 及相邻规模。这个结果限于上述内容和原始字符串相等语义，不扩展为所有 Unicode 文本操作的成本结论。

正式批次共 813 次 CLI 执行、340 份不同源码，464 次成功、349 次预期预算失败，无非预算错误。独立核对重新计算全部源码哈希，读取原始 stdout/stderr，核对端点重复次数与逐项用量一致性，并确认 CLI 身份未变。两个较早批次中的 16 组有效字符串观测与正式批次端点相同，其记录继续保留。

## 插入端点用量示例

此表展示 insert 成功端点的实际累计计数。其余三个场景的成功与失败端点完整计数见 audit.json，失败行记录资源检查拒绝下一步时的已消耗用量。

| 键名 | 成功 n | 指令 | value work | 引用复制 | 存储槽位 | 存储字符串 bytes |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| pair2 | 70 | 97801 | 488615 | 54029 | 2844 | 0 |
| nested8 | 42 | 96971 | 459803 | 53033 | 1490 | 0 |
| ascii16 | 917 | 43238 | 9980292 | 440202 | 423655 | 29472 |
| ascii1024 | 134 | 6437 | 9918933 | 11901 | 9448 | 282624 |
| ascii8192 | 44 | 2207 | 9652231 | 1956 | 1123 | 786432 |
| unicode1024 | 134 | 6437 | 9918933 | 11901 | 9448 | 282624 |

复合键保留 Qi 深相等扫描，尺寸和比较位置会影响指令成本。字符串使用原生扫描，长公共前缀的比较和键构造仍消耗受检工作量。原生扫描不会消除比较成本，不可变更新也继续产生 List 复制成本。此次未放宽预算，也未据测量结果改动实现。[既有 Map 实现与 Int 键千级采样](F:/qi语言/docs/language-reference/MAP_MEASUREMENTS.md)

## 复现和适用边界

[measure.py](F:/qi语言/verification/language-continuation-385-map/measure.py) 先探测预登记粗网格，再细分成功/失败括区并执行上述重复采样。输出目录必须不存在，旧报告不会覆盖。[audit.py](F:/qi语言/verification/language-continuation-385-map/audit.py) 对完整报告作独立核对。

```powershell
& 'C:\Users\Xiao Lin\AppData\Local\Programs\Python\Launcher\py.exe' 'F:\qi语言\verification\language-continuation-385-map\measure.py' --output 'F:\qi语言\target\verification\continuation-385-map-repeat-001'
& 'C:\Users\Xiao Lin\AppData\Local\Programs\Python\Launcher\py.exe' 'F:\qi语言\verification\language-continuation-385-map\audit.py' 'F:\qi语言\target\verification\continuation-385-map-repeat-001'
```

这些是当前主机、冻结 CLI、固定 profile 和具体源码的重复观测括区。粗网格与相邻采样没有穷举全部规模或键内容，因此不构成所有 Map 程序的严格全域上限。不同公共前缀、复合键拓扑、操作顺序、结果验证量和运行环境需要独立测量。

最初两个用例生成批次分别误用 struct 字段分隔或构造括号，产生 QI3002。这些作者用例错误保留于 [首轮记录](F:/qi语言/target/verification/continuation-385-map-first/result.json) 与 [第二轮记录](F:/qi语言/target/verification/continuation-385-map-final/result.json)，不计为编译器缺陷。正式 cases-v3 先完成 [24 个源码场景冒烟](F:/qi语言/target/verification/continuation-385-map-source-smoke/result.json)，再执行本页完整测量。
