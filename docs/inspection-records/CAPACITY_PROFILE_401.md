# 巡检记录容量与字段边界验收 401

2026-11-16，需求401。本次使用实际Qi业务源码、checked VM、产品默认资源profile、Session和SQLite保存入口，完成100/1000条容量与字段scalar边界测量。

## 实际结果

release定向测试1项通过，执行8.21秒。独立Python校验16项通过，逐字段核对全部1000条导出、SQLite保存数据及重开后的数据。默认产品profile完成本轮必验操作。附加规则开启场景触发Run阶段Work上限，详细用量保存在同一报告。

新增、编辑、查询、导入预览及替换、导出、重新载入和重开使用现有产品入口。当前Qi `Command`、DTO和Session `Operation`提供Add、Edit和ImportReplace等既有操作，删除记录功能尚未实现。

## 执行入口与profile

- [真实业务](../../apps/inspection-records/src/main.qi)由`Engine::new`编译，经`qi_host_sdk::Program::invoke`进入checked VM。测试直接调用真实Engine采集Input、Run和Output三阶段计数。
- [真实会话](../../crates/qi_inspection_core/src/session.rs)采用`Session::open(SessionConfig::new(directory))`，与Windows桌面和Android宿主的创建入口一致。每个请求采用产品默认token与60秒期限。
- [共享默认配置](../../crates/qi_host_sdk/src/limits.rs)保持5000万VM指令、1亿VM work、2亿value work、256MiB工作区、16MiB逻辑字符串、256MiB累计存储字符串、10000个技术列表元素和256MiB累计数组请求。完整字段随每次报告登记。
- [测试](../../crates/qi_inspection_core/tests/capacity_profile.rs)使用[独立校验器](../../verification/inspection-records/capacity-profile/verify_evidence.py)再次检查全部导出及持久化字段，保存SHA256来源身份。

## 输入形状

| 形状 | 标题 | 类别 | 备注 |
| --- | --- | --- | --- |
| 最大UTF-8字段 | 120个😀 | 40个😀 | 2000个😀 |
| 尾部非空白 | 119个ASCII空格和1个😀 | 39个Tab和1个😀 | 1999个ASCII空格和1个😀 |
| 组合Unicode边界 | `e`和U+0301重复60次 | `e`和U+0301重复20次 | 😀、`e`、U+0301、CR、LF重复400次 |

最大UTF-8形状每记录文本8640字节，1000条共8640000字节。尾部非空白形状的状态为Resolved，覆盖有效必填字段遍历到尾部的路径。Engine恢复输入按id逆序，要求实际Qi业务完成排序。组合字符分别计算scalar，CRLF和emoji逐字段保存。

## 默认profile实测

各耗时为本机优化构建的单次样本。Engine耗时包含调用时的值转换与VM运行。Session保存耗时包含实际SQLite事务。拒绝步骤的计时还包含完成后的独立SQLite读取核对，导出计时包含逐字段解码核对。

| 输入 | 条数 | 恢复候选 ms | 全表查询 ms | 编辑 ms | 新增 ms及结果 |
| --- | --- | --- | --- | --- | --- |
| 最大UTF-8字段 | 100 | 13.435 | 1.804 | 6.511 | 5.550，101条成功 |
| 最大UTF-8字段 | 1000 | 177.525 | 23.093 | 66.389 | 45.426，RecordLimitExceeded |
| 尾部非空白 | 100 | 59.620 | 1.706 | 53.174 | 54.266，101条成功 |
| 尾部非空白 | 1000 | 664.972 | 19.967 | 540.316 | 531.691，RecordLimitExceeded |

最大UTF-8字段1000条逆序恢复使用824767条指令、32683016 VM work、819088字节工作区。尾部非空白1000条逆序恢复使用3705767条指令、52290016 VM work、819088字节工作区。输入、运行、输出的value/list计数分别保存在`report.json`。资源计数采用运行时原有累计单位。

真实会话先预览并保存999条最大UTF-8记录，再新增第1000条。第1000条新增440.546毫秒，next_id为1001。再次新增与1001条导入预览均返回`RecordLimitExceeded`。

标题121、类别41和备注2001个scalar分别通过新增、编辑入口返回`InvalidTitle`、`InvalidCategory`和`InvalidNotes`。上述6次字段拒绝与2次容量拒绝均比较完整前后快照、next_id、revision及SQLite原始payload字节，一致性检查全部通过。

组合Unicode120/40/2000边界编辑成功，id保持500，状态为Resolved。全表查询、Unicode标题查询、导出、重新载入和关闭后重开均逐字段一致。最终revision为3，SQLite仅有一行快照，`PRAGMA quick_check`返回`ok`。

| 会话操作 | 单次耗时 ms |
| --- | --- |
| 999条导入预览及确认保存 | 917.765 |
| 第1000条新增 | 440.546 |
| 组合Unicode边界编辑 | 364.400 |
| 全表查询 | 27.792 |
| Unicode标题查询 | 14.272 |
| 全库导出与解码核对 | 326.085 |
| 重新载入 | 245.735 |
| 关闭后重开 | 565.112 |

最终导出8698944字节，独立Python模型按id1至1000生成所有预期字段，检查导出JSON、重开后捕获的payload和SQLite实际payload完全一致。

## 规则开启的附加观察

启用已有`require_resolution_notes`规则，对1000条尾部非空白Resolved记录执行真实`Engine::preview_import`。所有字段均满足现行业务长度与非空白要求。本次在699.980毫秒触发资源失败。

| 字段 | 实际值 |
| --- | --- |
| category | `limit_exceeded` |
| stage | `Run` |
| kind | `Runtime(LimitExceeded { kind: Work })` |
| VM instructions | 3917385 / 50000000 |
| VM work | 99998208 / 100000000 |
| workspace_bytes | 819752 |
| input stored_string_bytes | 2169000 |
| runtime value work | 25441389 |
| output usage | 未到达 |

Qi回调逐scalar扫描处理备注。checked VM的`string_char_at`每次按字符串字节长度预付扫描工作量，尾部才出现非空白时产生重复扫描费用。该场景显示默认产品profile下规则开启的有效满容量数据可达性缺口，后续修复须保留现有字段语义和真实资源记账。本轮保持生产配置与业务源码原样，附加观察按实际失败登记。

## 原始证据与复现

本次证据目录为`target/verification/continuation-401-capacity-profile/run-64796-1794795040393594200`。

- [完整操作与阶段用量](../../target/verification/continuation-401-capacity-profile/run-64796-1794795040393594200/report.json)记录34步，包括17步默认Engine测量、16步真实会话和1步规则开启观察。
- [独立核验与来源SHA256](../../target/verification/continuation-401-capacity-profile/run-64796-1794795040393594200/independent-check.json)记录16项核验及源码、脚本、产物身份。
- [成功release日志](../../target/verification/continuation-401-capacity-profile/cargo-second.log)记录2.55秒增量编译和8.21秒执行。
- [首次编译日志](../../target/verification/continuation-401-capacity-profile/cargo-first.log)保留新增测试漏标`mut`的编译错误，修正发生在测试文件。

命令在项目根目录运行，采用已安装Rust 1.95.0 stable Windows MSVC工具链及现有`target`缓存。Cargo执行按项目协作窗口串行安排。

```powershell
$env:QI_CAPACITY_EVIDENCE_DIR = 'F:\qi语言\target\verification\continuation-401-capacity-profile'
$env:CARGO_TARGET_DIR = 'F:\qi语言\target'
& 'C:\Users\Xiao Lin\.rustup\toolchains\stable-x86_64-pc-windows-msvc\bin\cargo.exe' test -p qi_inspection_core --release --locked --offline --test capacity_profile -- --nocapture --test-threads=1
py -3 'F:\qi语言\verification\inspection-records\capacity-profile\verify_evidence.py' 'F:\qi语言\target\verification\continuation-401-capacity-profile\run-64796-1794795040393594200' --cargo-log 'F:\qi语言\target\verification\continuation-401-capacity-profile\cargo-second.log' --test-binary 'F:\qi语言\target\release\deps\capacity_profile-1c5a3bbf7e51191b.exe'
```
