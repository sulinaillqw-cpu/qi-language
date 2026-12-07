# 需求391四项实施计划

2026-11-15。变更事件389，账本390由用户全部四项选择确认后升为391，session-5f67b37e6dc7。沿用巡检SPEC/ARCHITECTURE/DELIVERY_PLAN及388冻结证据。用户授权CI接入、版本兼容政策、Java耗时定位、SQLite强杀/WAL/提交结果不确定性验证；手机真机继续暂缓，不进行游戏验证或外部发布。

1. CI任务负责`.github/workflows`、`scripts/ci*.ps1`及相关配置和说明。主入口覆盖当前七包，逐target记录实际数量，合法零用例平台库明确为host编译检查；保持原source/v10 gate原件，旧ci字节移存legacy入口，历史游戏检查隔离为可选。Windows交互GUI与Android模拟器独立job，普通hosted核心回归与平台运行分列，不将本机执行算hosted成功。root串行实际Cargo，工作者只用解析和合成runner检验门禁负例。
2. root负责当前源码/bytecode/SDK/标准库/JSON/storage/JNI兼容表、支持范围、升级和回滚规则，新增机器可读政策和一致性检查。当前版本准确核对，不抹去旧规格的历史时点，不把未发布的SDK或相邻path依赖视为稳定ABI，不承诺未知旧工具前向兼容。
3. Java任务只新增诊断副本、专用runner与报告；原388四Java类/锁/runner/文稿七文件、依赖缓存/原始收据、104夹具和Go/C#保持。采样JVM与每case壁钟/线程CPU、JDBC阶段、文件读写、native提取；比较独立JVM和同JVM多轮。能够确认的历史时间分布与本次可重复原因分开，未测人工工时保持空值。
4. SQLite任务负责core存储与会话的必要最小修改及新测试。以自有Child句柄、握手、身份和隔离新库实施父进程强杀，记录提交前/后旧或新完整快照。真实COMMIT Busy并令独立核对失败以触发CommitUnknown，恢复可核对后才继续写；用真实WAL库、强杀保留WAL、字节破坏和独立读取事实验证恢复边界。不会将进程强杀当作掉电持久性证明。

## 存储边界必要修正

只读分析确认：SQLite WAL扫描遇坏checksum可忽略尾部，旧Store::open先切DELETE再quick_check，无法证明最新提交未丢失。现产品正常写入契约始终为DELETE/FULL，故本轮在任何Connection::open或PRAGMA前检查同路径`-wal`。发现非空WAL则返回明确`UnexpectedWal`存储错误，保留main/WAL/SHM字节，交由恢复流程处理；有效外部WAL也不自动导入或checkpoint。此修正不是增加WAL产品支持，不自动删除文件或重建空库。元数据读取失败也拒绝打开并返回明确错误。新增测试覆盖有效和损坏WAL均保全，已知有效WAL可由独立工具核对后恢复成受支持DELETE库，再显式重载。并发外部写与任意文件系统攻击不在本轮契约内。

正式公共Store签名、业务协议号、storage/JSON/JNI版本、共享VM和既有dist产品不变。CommitUnknown测试若需故障通道仅放在`#[cfg(test)]`内，生产二进制无环境变量/外部触发口。root持有Cargo/lock串行权；不得更改旧验收证据、fixture、黄金和原制品，不进行Git提交/推送或Actions dispatch。root维护英文简报、账本、日志、README及最终证据。
