# 奇语言 3.2.2 与金语言、无声的本机联调记录

2026 年 12 月 17 日，Windows x64，AMD Ryzen 9 9955HX，16 核 32 逻辑处理器，1 个处理器组。测试对象为本地文件、真实字库和 GPU 合成引擎。本记录可交给金语言与无声项目组复现，未向外部项目发送消息。

## 一、版本和复测结论

- Qi 3.2.2-native，字节码 v17。自举 C2 与 C3 的 SHA-256 均为 `FE67B37E66A4D4B4A9688373CD84D069CC3696B8B643C291376DB47B858B764A`。14 组原生验收和 163 项正确性检查通过，Python 宿主 ABI 1 测试结束后存活句柄为 0。见 [构建记录](verification.txt)。
- Jin 0.53.0-self-dev，语言 v49.0。编译器、标准库包与 35 个模块按 [工具链清单](../../../native_bootstrap/toolchain.lock.json) 锁定。原始 `HZDOC_QI_HANDOFF.zip` 摘要为 `6e09ccc1a7d7b8a043cefa767e71f90f0ee0f60825b89359cefac7b79a892d71`。解压后 15 项文件哈希匹配。开发目录里的金工具在联调期间有更新，最终基准由联调包内的 `tools/hzdoc.lyi` 和两份接口源码在临时目录现编，避免开发版替换影响对照。
- 无声仓库 README 标注 V7.1。本轮使用同一仓库带 V7.2 韵律接口的 `wusheng_v6_omni.lyi` 源码。最终源文件 SHA-256 为 `49cac5f99380a281c8b0b4f37c0218dae096fde6edaff98fdd45c484be8a9857`。独立编译的测试副本在读取输入、生成 F5 编号之后记录数据，合成运算不变。声学模型、韵律库、字典、音色、脚本和参数摘要见 [无声结果](wusheng.json)。
- Windows 解压包 SHA-256 为 `2eca51c1d34e50a008f401a520101f5e1947f62f622508d243b70744d09a183c`。已在独立目录解压，运行中文示例、严格回放、五态输入和文档编译，再执行 [247 次命令校验和 14 次损坏源码拒绝检查](cross.txt)。

## 二、需要反馈的数据差异和失败样例

| 样例 | 复现结果 | 处理 |
|---|---|---|
| `scene.context.json`，位置 6 的“语” | 索引 YGKG，V55 字库 YGK | `query` 使用索引，`find` 与金的字库检索均未在该位置命中 YGKG |
| 位置 10 的“水” | 索引 IIII，字库 II | 两种来源分别保留 |
| 位置 13、18 的“行” | 索引 TFHH，字库 TF。字库 TFHH 对应“衠” | 两种场景可通过 `query` 区分，字库按 TF 能找到两处“行” |
| `scene-bad-crc.hzdoc` | 两端单条解码 65，批次第 1 项错误 65，进程返回 1 | 预期拒绝。第 0 和 2 项正文相同，结果与 `expected.jsonl` 逐字节一致 |
| 无声读入同一坏文件 | 单条退出 14，批量入口退出 2，均报 `ERR_INVALID_HZDOC=1` | 没有 F5 编号和 WAV 产物。多文件队列由 Qi 逐份校验，不能指望从已损坏的整份 TSV 容器恢复行 |
| 早期的无声 `wusheng_v4_native.lybc`，78,543 字节 | 融合时缺 `qi_fused_ws_v72_rate`，Jin 返回 65 | 从配套的 Qi 源文件重建 81,182 字节的 v17 文件，融合通过 |
| 默认 V7.2 韵律库路径缺少文件 | 初次单条运行退出 26，`ERR_PROSODY_BANK_OR_OPTIONS=-1` | 关闭韵律先验证基础路径，最终改为显式指定并冻结已有的 `out/v72_verify/prosody.wspy`，两条路径均开启韵律 |

一次测试脚本调整误把无声的 `qi/ws_zh_tn_v32.lybc` 当成融合构建输出，导致目标文件缺失，Jin 报 `D_FUSE_QI`。已使用对应源码重建并按无声 `RELEASE.sha256` 核验恢复，摘要为 `FB803DCC8F3187F4D88FDB0977AA4137F160CB34FCCF34CF93860428670A36F1`。复测脚本将构建路径固定在全新测试目录，执行前后再次核对了该文件。

五笔复现时将 `$d` 设为联调包的 `examples/hzdoc` 目录，`$qi` 设为解压包的 `bin/qi.exe`。

```powershell
& $qi hzdoc query "$d/scene.hzdoc" "$d/scene.context.json" wubi tfhh finance
& $qi hzdoc find "$d/scene.hzdoc" wubi tfhh
& $qi hzdoc find "$d/scene.hzdoc" wubi tf
& $qi hzdoc ime wubi tfhh
```

建议由字库维护者明确简码、全码和异体字候选的关系，并为跨库别名提供版本信息。不能直接将 TFHH 全局替换成 TF。

## 三、互读、语义和语音

普通文本、空文件、控制字符、BOM 与换行、长中文、2,050 个扩展字符共六组。分别生成普通与五态投影文档，两端输出字节一致，交叉解码与输入逐字节一致。购物程序从普通 UTF-8 和金生成的两种 HZDC1 编译，字节码一致。截断、尾随数据与 12 处头部或正文改动均被拒绝。

拼音既能用键盘输入的数字声调，也能直接用标调元音。语义索引按原始正文摘要和 Unicode 标量位置绑定。“雨”和“语”在无场景时都保留。“行”按出现位置和场景区分，支持五笔、读音与词义过滤。图片 SHA-256 核对通过，样例为渲染 PNG。其余现象说明为教学材料。观测分类使用合成的测试元数据，未验证真实传感器。所有语义查询仅返回数据，不接通设备。

无声使用 F5 INT8、Vocos FP16、SSB00110003 参考音、WSPY2 韵律库、HSRC 强度 350、舱 0、随机种子 42、16 步、语速 1、目标响度 −15.5 LUFS、48 kHz。批次含两条文本，最大批大小 4。关闭总线推送和质量重试。批次用同一份 TSV 字节生成五态文档，TSV 包含本机临时路径，迁移后总字节数可能改变。

| 对比 | UTF-8 / HZDC1 文件大小 | 解码后 | F5 编号 | PCM 帧数 | 文件结果 |
|---|---|---:|---:|---|---|
| 单条联调正文 | 100 / 320 B | 100 B | 187 | 263,968 | PCM 与 WAV 均完全一致 |
| 批量 TSV / 五态投影 | 420 / 3,264 B | 420 B | 256 | 263,968 和 122,128 | 两组 PCM 与 WAV 均完全一致 |

[模型实际输入的编号](f5-ids.json) 按合成片段记录，含参考音对应的上下文、空格和标点。按模型词表还原后出现 `xing2 ren2` 和 `yin2 hang2`。合成器的分词前端独立决定读音。本轮证明两种载体在固定参数下输出一致，没有验证外部索引对无声任意读音的强制覆盖，也没有进行主观听辨评分。

## 四、最终构建性能

[交替对照数据](compare.json) 每组 26,000 行，先预热一次再交替跑七轮，按中位数计。对比版本为 3.2.1-native 与 3.2.2-native，复用同一策略字节码。按进程外墙钟时间计算端到端吞吐。每次校验完整行数、通过数与失败数。下表仅列自动并发。

| 工作负载 | 旧版 16 线程，行/秒 | 新版 32 线程，行/秒 | 端到端变化 | 新版执行阶段，行/秒 |
|---|---:|---:|---:|---:|
| 重复 26 条黄金样例 | 205,931 | 211,961 | +2.9% | 243,432 |
| 只改变行编号 | 222,829 | 254,410 | +14.2% | 300,817 |
| 实际 SQL 参数逐条变化 | 205,553 | 206,726 | +0.6% | 249,711 |

旧版与新版都允许手动指定工作线程。真实机器将进程限制为 2 个逻辑处理器后，自动选择 2，26,000 条全部通过。用同一分配函数模拟可用逻辑处理器为 192 或 384 的情形，验证了任务量充足时没有 16 或 32 的固定上限。见 [调度记录](workers.json)。没有在多路服务器上实跑。Windows 处理器组参见 [Microsoft 处理器组说明](https://learn.microsoft.com/en-us/windows/win32/procthread/processor-groups) 和 [GetActiveProcessorCount](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getactiveprocessorcount)。

单线程只变编号组下降 2.4%，SIMD 对照下降 1.1%，固定四线程三组提高 4.3% 至 6.8%。这些是当前机器的样本差异，不能保证所有负载均无回退。三组端到端都未达 30 万行/秒。只有只变编号组的内部执行阶段达到该数字。后续应优先测不同输入下的 JSON 解析、字典访问与逐字段比对成本，再评估复用工作线程和缓冲区的收益。

[九轮独立计时](latency.json) 中位数为普通函数 JIT 23.75 ns、VM 66.48 ns、单次 DLL 调用 172.41 ns、中文意图内部端到端 28.38 μs、SIMD 策略批处理 1.49 ns/条。拼音扫描单条件平均 192 ps/字，由 200 次扫描 × 65,536 字的总时间折算。这是批量吞吐的均摊值。完整命令启动和运行仍需毫秒。这组测量没有达到 10 ns、100 ns、5 μs、1 ns/条和 100 ps/字的目标。

## 复现

在 Qi 源码根目录执行。将 `$jin`、`$wu`、`$handoff` 分别指定为金项目、无声项目和已解压联调包根目录。`$old` 是保留了配套 DLL 的旧版 CLI 路径。无声测试需要原始模型、参考音、可用的 GPU，以及与源码匹配的韵律库。Python 是对照脚本的宿主，Qi 的中文编程、键盘候选和文档读取均在原生工具中完成。

```powershell
./scripts/ci.ps1
python -B scripts/verify-hzdoc.py $jin $handoff
$run = "./target/voice-" + [guid]::NewGuid()
python -B scripts/verify-wusheng.py $wu $jin $handoff $run --prosody-model "$wu/out/v72_verify/prosody.wspy"
./scripts/compare-native.ps1 -Baseline $old -Samples 7
./scripts/measure-latency.ps1 -Samples 9
```
