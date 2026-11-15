# Java业务与SQLite对照

正式需求版本388，变更事件386。2026-11-15在本机Windows x64完成三轮独立Java进程验收。每轮103项，合计309通过、0失败。证据入口为[result.json](../../../target/verification/continuation-388-java-sqlite-first/result.json)。

## 共同范围

Java直接读取原manifest中的74个快照、4组操作序列共25步，以及对应静态expected文件。独立Java代码实现严格JSON、字段和Unicode scalar校验、i64编号、恢复排序、新增、编辑、AND筛选、导出与替换导入。原104个fixture文件在运行前后bytes与SHA256保持一致。

每轮再执行4项真实SQLite专项，分别验证SHARED读锁导致COMMIT Busy后的回滚与同草稿重试、两个实例的旧revision冲突与重新载入重试、storage_version=2拒绝、坏JSON payload拒绝。所有已提交快照在数据库关闭后重新打开并核对。每轮另启动一个全新JVM读取最终数据库。

fixture step采用manifest操作结构。覆盖范围为该结构下的业务与存储。完整产品V1客户端request协议、rules配置与回调、Java GUI、Android、独立目标部署、进程强杀、断电恢复和活跃人工作时仍待采集。Java17样本使用常规JDBC连接与进程。

Go与C#共同基线保留在[385 SQLite结果](../../../target/verification/continuation-385-sqlite-comparison-first/result.json)。三者依赖、SQLite运行时版本及采样时的系统负载存在差异，耗时按实际样本分别登记。

## 固定环境与依赖

| 项目 | 本轮实际值 |
| --- | --- |
| JDK | 已有Microsoft OpenJDK 17.0.14+7-LTS，Microsoft-10800295 |
| JDK目录 | `C:\Program Files (x86)\Android\openjdk\jdk-17.0.14` |
| 编译 | `javac --release 17 -encoding UTF-8 -Xlint:all -Werror`，0警告、0错误 |
| SQLite provider | `org.xerial:sqlite-jdbc:3.50.3.0` |
| 实际SQLite | `3.50.3` |
| JSON parser/generator | `com.fasterxml.jackson.core:jackson-core:2.18.2` |
| 日志API/provider | `org.slf4j:slf4j-api:2.0.17`、`slf4j-nop:2.0.17` |
| Java源码 | 4文件、785行，含业务、存储和夹具入口 |

依赖从官方Maven Central下载，逐jar核对同源SHA1并固定本地SHA256。官方POM保存于独立cache，版本与hash见[dependencies.lock.json](java/dependencies.lock.json)。SQLite JDBC将对应平台native库从jar解出，本轮`java.io.tmpdir`与`org.sqlite.tmpdir`均指向新证据目录的`native`子目录。Jackson-core提供流式解析与生成接口，业务schema和所有错误判定由本轮Java代码处理。[Xerial固定版本](https://github.com/xerial/sqlite-jdbc/releases/tag/3.50.3.0)、[Jackson-core固定版本说明](https://raw.githubusercontent.com/FasterXML/jackson-core/jackson-core-2.18.2/README.md)

Xerial的固定版本POM将SLF4J 1.7.36列为可选依赖。本轮固定使用相同2.0.17版本的API与nop provider，依据SLF4J的API向后兼容约定，并由三轮实际运行验证该组合。[固定POM](https://repo.maven.apache.org/maven2/org/xerial/sqlite-jdbc/3.50.3.0/sqlite-jdbc-3.50.3.0.pom)、[SLF4J兼容说明](https://www.slf4j.org/faq.html#compatibility)

## 存储协议

表结构与Qi既有快照存储约定一致。

```sql
CREATE TABLE inspection_snapshot (
    slot INTEGER PRIMARY KEY CHECK(slot=1),
    storage_version INTEGER NOT NULL,
    revision INTEGER NOT NULL CHECK(revision>=0),
    payload BLOB NOT NULL
)
```

连接使用DELETE journal、FULL synchronous、foreign_keys=ON、trusted_schema=OFF与250ms busy_timeout。初始slot=1、storage_version=1、revision=0，payload为UTF-8 JSON BLOB。读回检查quick_check、单行形状、存储类型、16MiB payload上限、版本及完整业务快照。

提交在BEGIN IMMEDIATE后读取当前revision，通过带旧revision条件的UPDATE执行CAS，成功COMMIT才发布新状态。COMMIT报错后执行ROLLBACK，再用独立只读连接核对revision与完整payload，返回已提交、已确认失败或待确认状态。Busy专项通过另一个只读连接的BEGIN加SELECT保留SHARED锁，实际捕获SQLITE_BUSY，并核对旧数据库字节与原草稿，释放读锁后重用同一草稿成功递增一次revision。双实例专项验证旧revision提交保留另一实例的数据，重新载入后提交到revision2。

Statement queryTimeout保持默认0，因此JDBC的秒级queryTimeout机制保持未启用，native busy_timeout登记为250ms。实测失败耗时还包含回滚与独立读取。SQLite允许读事务保留历史快照，显式事务维持至COMMIT或ROLLBACK。[Xerial timeout实现](https://raw.githubusercontent.com/xerial/sqlite-jdbc/3.50.3.0/src/main/java/org/sqlite/jdbc3/JDBC3Statement.java)、[SQLite事务](https://www.sqlite.org/lang_transaction.html)、[busy_timeout](https://www.sqlite.org/pragma.html#pragma_busy_timeout)

当前坏库字节保全样本由本实现创建，使用DELETE journal。WAL坏库、任意既有DDL、CommitUnknown分支与实际进程中断属于后续覆盖范围。

## 本轮测量

| 轮次 | Java用例 | JVM外部墙钟ms | Java内部ms | Busy失败与核对ms |
| --- | --- | --- | --- | --- |
| 1 | 103通过 | 75097.5028 | 74805.7900 | 362.7143 |
| 2 | 103通过 | 1829.5376 | 1695.0020 | 366.6142 |
| 3 | 103通过 | 1867.9737 | 1728.3460 | 366.7099 |

首轮多个快照用例出现秒级耗时，原因尚未定位。完整三轮数据与逐用例耗时均保留，外部墙钟包含JVM启动、native库加载、SQLite、JSON、业务与结果写出。

依赖首次下载、同源SHA1验证和POM保存合计20015.5247ms。本轮全新classes输出编译耗时8235.8787ms。已有JDK的安装成本未测量。成本表保留active_human_hours空字段，见[java-cost-record.csv](../../../target/verification/continuation-388-java-sqlite-first/java-cost-record.csv)。

Python独立审计使用SQLite `mode=ro`与`query_only=ON`，逐原静态expected核对234个数据库，并单独核对12个存储专项数据库。全部quick_check为ok，payload、slot、storage_version及revision符合预期，审计前后数据库bytes与SHA保持一致。原静态expected核查对应每轮74个快照数据库和4个序列最终数据库。逐步骤expected比较由Java执行。证据见[independent-database-audit.json](../../../target/verification/continuation-388-java-sqlite-first/independent-database-audit.json)。

## 复跑入口

在仓库根目录使用已有JDK17与Python3执行。每次指定新的输出目录。

```powershell
py -3 verification/inspection-records/comparisons/run-java-sqlite-comparisons.py `
  --java-home 'C:\Program Files (x86)\Android\openjdk\jdk-17.0.14' `
  --cache target/verification/continuation-388-java-sqlite-cache `
  --output target/verification/continuation-388-java-sqlite-repeat
```

runner按锁文件校验cache，缺失jar从固定官方URL下载。编译输出、三轮数据库、native解出目录、版本、进程argv与stdout/stderr、源码与fixture身份、独立审计和成本CSV都写入新的验收目录。现有输出目录会返回错误。Java与Python分别承担业务执行与静态expected只读核对。
