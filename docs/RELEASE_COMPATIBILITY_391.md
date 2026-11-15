# Qi 版本兼容、升级与回滚政策

2026-11-15。需求391确认本政策，变更事件389。机器可读契约为[policy.json](../verification/compatibility/policy.json)，一致性入口为[check-policy.py](../verification/compatibility/check-policy.py)。这是当前源码绑定的预1.0开发支持契约；当前测试覆盖、历史证据和今后变更的规则分别列出。

## 版本和支持面

| 层次 | 当前支持 | 变更和拒绝规则 |
| --- | --- | --- |
| Qi源语言/CLI | frontend、CLI均0.3.0，当前语言参考及已登记回归 | 同一0.3系列补丁保持已支持的合法源码语义和公开调用方式。破坏兼容的语法、类型或求值变化进入下一minor，并附迁移说明；错误输入修复单列 |
| 磁盘制品 | 当前CLI写v13，读v10/v11/v12/v13；共享明确写入器分别可写10/11/12/13 | 不重用现有版本表示不兼容布局，不重新编号旧opcode。未知版本先拒绝，不能试探执行。旧reader的前向兼容不作承诺 |
| 内存模型/值身份 | legacy BYTECODE_VERSION=1；受检schema和函数绑定服从各Program实例身份 | 内存版本与磁盘envelope分开。重编译后重新按名绑定并从DTO构造值，不能传递旧Program的函数/值句柄；没有稳定Rust ABI承诺 |
| Rust SDK | qi_host_sdk0.1.0，publish=false，公共源码API及登记调用方 | 同一0.1系列补丁保留登记公共调用方与受检错误分类；破坏接口的变化进入下一minor。与同一Qi/shared源码、两个lock和工具链成组交付 |
| 本地标准库 | qi_std0.1.0；本地path分发、固定消费者 | 保持文档中已支持函数和数据语义，回归库自身断言与消费者。version进入身份，当前没有远程registry或版本约束求解器 |
| 巡检交换JSON | format_version=1；严格UTF-8、对象形状、字段、整数、Unicode与业务校验 | 旧v1合法快照重读；未知版本、重复键、未知/缺失字段及非法形状拒绝。新必需字段或不兼容语义使用新版本，并另行提供迁移 |
| JNI请求/结果 | codec protocol_version=1，现有handle/request规则 | 方法、字段、状态、限额按完整核心与Android绑定一起验证。不能从core的host编译推断Android设备运行 |
| SQLite | storage_version=1，单slot1、非负revision、完整快照；DELETE/FULL | 以实际revision核对旧或新完整快照。新存储布局先升级版本；未知版本不自动清空或降级。CommitUnknown暂停写入，Reload核对后继续 |

Cargo把`0.x.y`中的首个非零分量作为兼容边界，这是依赖求解惯例；它不能证明任意具体代码的语义兼容。本项目采用上述更明确的源码和行为承诺，并保留实际回归。依据：[Cargo版本约束](https://doc.rust-lang.org/cargo/reference/specifying-dependencies.html)、[Cargo API兼容规则](https://doc.rust-lang.org/cargo/reference/semver.html)（核对2026-11-15）。

当前版本字符串仍可能对应不同未发布开发快照。接收方必须同时核对Qi与shared的完整源码身份、两份Cargo.lock、Rust/Cargo和目标、profile/限额、制品SHA256与需求批次。仅同为`0.1.0`不代表两个未发布SDK目录可以混用。`rust-version=1.70`是部分清单声明，当前实测工具链为1.95.0，未把1.70算作已验证MSRV。

## 391存储边界修正

本产品正常写入模式是DELETE/FULL。391在SQLite连接打开前检查相邻`-wal`：非空时返回`UnexpectedWal`，无法读取属性或非普通文件时返回`InspectWalFailed`；main/WAL/SHM原字节保留。有效外部WAL也进入显式恢复流程，不自动checkpoint或转换为DELETE。零字节普通WAL和不存在WAL仍按正常库打开。

这是对支持边界的保守处理。实际故障实验已经证明：修改已提交WAL的header或frame后，独立SQLite可能返回revision0旧空快照且quick_check仍为ok，而未损坏的副本包含revision1记录。因此quick_check不能证明最新业务提交完整保留。不得以删除WAL、创建新空库或回退版本来修复此类错误。对原库先完整保全，再在独立副本上核对可恢复的已提交快照，验证后显式建立受支持库并重载。详见[真实故障与核验](inspection-records/STORAGE_RECOVERY_391.md)。SQLite的WAL与提交机制依据：[WAL](https://www.sqlite.org/wal.html)、[原子提交](https://www.sqlite.org/atomiccommit.html)。

CommitUnknown不是“保存失败所以可以直接再点一次”。可能已经提交，也可能回滚。会话先返回恢复状态，拒绝新的变更；重开数据库核对revision、payload与业务快照，再清除过期预览、恢复受理。故障实验区分真实提交冲突、受控独立核对失败与提交前/后丢回执。测试用故障控制仅存在于`cfg(test)`模块，没有生产环境变量触发口。进程强杀结果不等于断电或存储介质可靠性证明。

## 升级流程

1. 先记录接收方当前二进制/源码/数据版本、两仓库身份和工具链。保留可运行旧包，对正在使用的数据库采用一致性备份并核对；不要只复制一个仍在写入的WAL主文件。
2. 在新目录准备目标源码或完整运行包。运行政策一致性门禁和当前核心CI；接收方SDK调用代码、本地库消费者、固定旧制品和旧数据均属于升级验收输入。
3. 核对版本表。当前读10至13、数据1，无隐式数据迁移。未来若增加新格式，先交迁移工具、失败中止及旧备份验证；未提供迁移时明确拒绝，不猜测字段。
4. 用数据副本执行启动、查看、变更、导出、重开和字段核对，完成目标平台验收。确认结果与revision后切换用户入口，记录实际成功回执。
5. 升级失败则停用候选，保留失败证据。旧reader仅在明确支持当前数据版本时使用；否则恢复升级前的一致性备份并使用成套旧包。未确认提交结果前先恢复核对，避免重复业务操作。

## 自动门禁与证据

```powershell
py -3 verification/compatibility/check-policy.py --output target/verification/policy-new-run.json
./scripts/ci.ps1
```

政策检查只读核对公开版本常量、实际reader分派、组件清单、固定制品/来源和冻结调用方SHA；它不代替运行。CLI的`release_compatibility`目标实际执行四份固定版本制品、原六份v10黄金、未知版本/截断拒绝，以及qi_std库测试和消费者。SDK的`release_consumer_v0`独立调用公共API，验证重编译后旧绑定拒绝、重新绑定后成功。

四份新制品由当前明确的版本专用writer生成并冻结，不是历史编译器发行版样本；不把当前reader的通过推断为未知旧reader能读新格式。CI不得重新生成或更新输入使自己通过。原v10源码/黄金/producer门禁仍保留，旧完整CI以`ci-legacy.ps1`保存原字节；主入口用当前源码的实际消费者继续核对六份原黄金，不运行游戏。[CI说明](../CI.md)

冻结调用方和制品通过根`.gitattributes`固定LF或binary，防止Windows检出改变字节身份。发布时新增支持版本需要同时更新政策、固定输入、反向拒绝和迁移说明，并由代码审查确认。改变已冻结测试输入不是普通修绿操作。

当前旧9个ignored项均在CI契约逐名解释，包含父测试显式启动的child和有成本的测量；新存储child也由父测试以自有进程句柄实际运行。零用例Android/desktop host目标只计编译，不计平台运行。Windows/Android独立job只有实际请求并在合适runner上完成后才有平台通过回执。[原始故障覆盖](inspection-records/STORAGE_RECOVERY_391.md)、[CI数量及ignored契约](../scripts/ci-contract.json)

## 支持终止和外部范围

当前没有宣布10至13或v1数据支持的终止日期。移除reader或更改已承诺行为，必须先给新版本、受影响输入清单、可执行迁移/导出和升级回滚验收，不以文档一句“弃用”代替迁移。

Windows x64已有本机和385独立云电脑实测；Android API35 x86_64为模拟器证据。物理arm64按用户安排暂缓，其他OS、公开应用渠道、生产签名和远程包生态未由本政策扩为已验证支持。GitHub hosted运行、自托管交互runner和本地执行分别登记，不能互相替代。
