# 需求401验收结果

2026-11-16。用户选择历史数据升级回滚、执行控制边界、产品容量及独立云电脑四项验收。前三项已完成，云端接收包已准备好，实际远程执行等待UU云电脑补充余额并开机。

| 交付 | 结果 | 实际材料 |
| --- | --- | --- |
| 历史v1数据接收与备份恢复 | 379、394两份历史合成库通过当前Session和真实Qi业务入口的20项检查，独立SQLite只读审计19项通过 | [升级验收说明](inspection-records/UPGRADE_V1_ACCEPTANCE_401.md)、[主结果](../target/verification/continuation-401-v1-upgrade/result.json)、[独立审计](../target/verification/continuation-401-v1-upgrade/independent-audit.json) |
| 执行控制表与组合边界 | 已登记编译、降低、准备、输入、VM、输出、codec和宿主服务的实际额度、取消点及恢复行为，新增3项测试通过 | [执行控制矩阵](EXECUTION_CONTROL_MATRIX_401.md)、[执行结果](../verification/execution-controls/401/results.json) |
| 产品容量与字段边界 | 默认产品profile完成1000条最大字段数据的保存、查询、编辑、导出和重开，1001条及6项字段越限按业务错误拒绝，独立核验16项通过 | [容量报告](inspection-records/CAPACITY_PROFILE_401.md)、[release原始日志](../target/verification/continuation-401-capacity-profile/cargo-second.log) |
| 独立Windows云电脑 | 接收包与本机预检就绪，远程20阶段UI和11命令等待开机 | [接收包](../dist/qi-cloud-receiver-401.zip)、[操作说明](../verification/inspection-records/cloud-401/README.md)、[准备收据](../target/verification/continuation-401-cloud-preparation/preparation-result.json) |

## 历史数据与实际revision

当前SQLite storage_version和交换format_version均为1。379数据库副本的revision从4依次写入5、6，备份恢复后为4，再次新增得到5。394副本从3依次写入4、5，备份恢复后为3，再次新增得到4。两份导出经空库预览、确认恢复和重开后，目标库revision为1。历史输入包括中文、emoji、CRLF和已处理记录的空备注，所有原始来源及备份摘要已核对。

## 执行控制验收

新增测试覆盖输入编码成功后取消、输出解码成功后取消、零指令额度的Run错误，以及SQLite实际INSERT后提交前取消。检查错误阶段、已完成的用量、后续阶段是否进入、事务回滚和新控制对象下的复用。SDK普通编译按可信源码策略使用，Application runner另有受控编译入口，矩阵按各自公开接口记录取消点和额度。

## 容量结果与额外发现

默认profile下，1000条备注2000、标题120、类别40个Unicode scalar的最大UTF-8字段组合通过。另测尾部才出现非空白的合法字段，以及emoji、组合字符、CRLF的精确边界。1001条新增及导入预览被拒绝，标题121、类别41、备注2001的新增和编辑也被拒绝。8次拒绝均核对完整快照、next_id、revision与SQLite payload，失败后数据一致。

附加规则场景仍有容量限制。开启`require_resolution_notes`后，1000条Resolved记录的备注由1999个空格加emoji组成，实际校验在Run阶段达到Work限额，计数为99998208/100000000。当前逐scalar备注扫描会累积重复字符串扫描费用。这组输入、错误和用量已归档，规则开启时该组合的容量可达性仍需优化。默认profile中的原有计量值作为本轮实测依据。

## 完整本机回归

三类新增测试进入常规CI合同，共新增6项，当前七包本机结果为342通过、0失败、10项已登记ignored。兼容政策103项通过。运行前后469份CI输入的摘要均为`5c81ac2e08460ae6e60d8e66511271aaee599f9c615d6ce156bef05b13e93919`，新历史数据库及expected JSON已纳入输入集合。原始各包日志及逐目标数量保存在本次目录。[七包结果](../target/verification/continuation-401-core-ci-first/result.json)

## 云电脑接收进度

UU远程中的4070Ti/5070云电脑当前为未运行。点击开机后，服务提示余额不足并要求充值U币，页面标价为每小时450 U币。已向用户发送补充余额并开机的请求，当前远程UI与CLI验收状态为待运行。[现场记录](../target/verification/continuation-401-cloud/discovery.json)、[提示截图](../target/verification/continuation-401-cloud/insufficient-balance.png)

转交包为6780083字节，SHA256为`baad1603b95d06a49e1cee67cda3f9ebcdb422232c0de7bb74dd6775f81eadc8`。10个条目包括394客户候选、外部receipt、原验证入口、实际UI harness和新receiver。接收包从ZIP解压副本通过本机Preflight，记录UI0阶段、CLI0命令和acceptance_passed=false。云电脑启动后，执行入口会运行实际20阶段UI及11条CLI，并输出带设备和程序身份的返回证据ZIP。

## 保全与交接

401材料使用新路径，开始前的README、日志和英文简报已留存快照，394三类发行物及其主要证据摘要列入本轮保全清单。物理arm64验收沿用用户此前的暂缓安排。入口修订包括新增验收目标、历史夹具输入登记及本机CI数量更新。[实施计划](CONTINUATION_401_PLAN.md)、[本轮起始记录](../target/verification/continuation-next-20261116/result.json)
