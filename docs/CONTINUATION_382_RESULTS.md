# Qi 需求382实施与验收结果

用户选择四项后续，本批完成Map千级优化、完整函数值和Go/C#共用夹具实现，并准备设备接入入口。用户随后明确暂缓手机验收。正式需求版本为382，变更事件为381。

## 可运行交付

- [Windows便携包](F:/qi语言/dist/qi-inspection-382.zip)包含巡检软件、CLI、语言文档、本地标准库、示例及VSIX。
- [Windows巡检软件](F:/qi语言/dist/qi-inspection-382/Qi巡检记录.exe)使用本地SQLite，支持独立数据目录。
- [Android APK](F:/qi语言/dist/qi-inspection-android-382.apk)包含arm64-v8a和x86_64优化原生库，minSdk26、targetSdk35、Android Debug签名及16KiB ELF/ZIP对齐。
- [VS Code扩展](F:/qi语言/dist/qi-language-0.1.0-382.vsix)已完成隔离安装和真实编辑器宿主验收。

完整文件身份和源码库存由[本批证据](F:/qi语言/target/verification/continuation-382-evidence.json)登记。需求379的交付物和原验收记录作为历史基线保留。

## Map实测

同一源码依次插入不同Int键，并断言长度、首键、末键和缺键。新旧CLI使用原100000指令、1000ms配置。以下时间来自Windows静态CRT发布版CLI，包含进程启动及源码处理。

| 项数 | 旧版结果 | 新版指令 | 新版value work | 新版进程耗时ms |
| --- | --- | --- | --- | --- |
| 10 | 成功，2134条指令 | 499 | 3003 | 23.9722 |
| 100 | 100000条指令处LYI5021 | 4189 | 52773 | 19.8386 |
| 1000 | 100000条指令处LYI5021 | 41089 | 3226404 | 31.0403 |

SDK采用既有50000000指令、60000ms配置单独回放旧v12和新v13制品。旧1000项在引用复制额度处返回LYI5025，新制品完成全部断言。原始数据包括profile、失败前用量、源码和制品SHA256。[发布轮结果](F:/qi语言/target/verification/language-continuation-382-map-current-release/result.json)

Int、Float、Bool和String键采用受预算控制的原生顺序扫描，单次查找为O(n)。更新及删除通过一次不可变List重建，连续插入累计复制O(n²)个句柄。复合键沿用Qi深相等。完整数据与适用范围见[Map记录](F:/qi语言/docs/language-reference/MAP_MEASUREMENTS.md)。

## 函数值与兼容

函数值支持返回、参数传递、struct/enum/List/Map存储及间接调用。闭包按值保存捕获环境，支持原Program后续SDK调用复用，运行时核验程序身份及资源预算。调用先求值callee，再从左到右求值参数。DAP可展开捕获并继续执行。

当前生产v13制品，读取v10、v11、v12、v13。固定历史写入口会验证所属格式可表达的类型与指令。普通运行、模块path依赖、qi test、SDK及项目外制品入口均有实际回归。[函数值用法](F:/qi语言/docs/language-reference/FUNCTION_VALUES.md)

独立审查发现并修复负Float、字段函数调用、match绑定返回及Unit省略形式的泛型推断问题。原失败样本与对照13/13通过，文档三个完整示例的check/run/build及System32制品运行12步通过。[修复复验](F:/qi语言/target/verification/function-values-readonly-review/recheck.json)、[文档执行](F:/qi语言/target/verification/function-values-doc-382/acceptance.json)

普通未注解返回类型的函数传入泛型时，仍可能需要显式类型参数。函数值采用只读捕获快照，泛型实例化继续使用有限推断与预算。

## Go和C#对照

两份独立实现读取原74个快照、25个操作步骤及静态期望。各运行三轮，六个真实进程共594项通过。原始夹具哈希核对一致。实现覆盖严格JSON、字段和编号规则、筛选、整库恢复替换及内存状态操作。

本轮Go/C#成本范围为上述业务与夹具层，SQLite、GUI、Android产品实现成本继续待采集。源码行数包含业务、适配器及项目元数据，Go610行、C#430行。人工活跃工时尚未采集，成本表保留空值。构建、环境与每轮运行记录见[对照结果](F:/qi语言/target/verification/inspection-comparisons-381-final-second/result.json)和[成本表](F:/qi语言/target/verification/inspection-comparisons-381-final-second/cost-record.csv)。

## 验收结果

| 范围 | 实际结果 |
| --- | --- |
| 共享七包 | 483项通过 |
| Qi七包 | 311项通过，含CLI84、前端99、SDK17及巡检核心32 |
| 显式release资源边界 | 5项通过 |
| Rust合计 | 799个独立测试通过，0失败 |
| 共用产品夹具 | 当前Qi实际执行全部74快照和25操作步 |
| Windows发布版UI | 本机12步通过，真实SQLite读锁失败时完整草稿和旧库保持，释放后只提交一次 |
| Android新APK UI | API35 x86_64模拟器9阶段通过，旋转、应用进程重建、导出和候选清理通过 |
| VS Code | 真实宿主11项、实际LSP客户端测试及VSIX隔离安装通过 |
| Windows便携包 | 38个文件身份通过，PATH仅含Windows系统目录的6个进程通过，包含项目外v13运行 |

9个默认忽略入口中，5个重型边界已显式执行，其余4个为父用例调度的子进程入口。独立文档和审查进程的结果单独登记。

最终ZIP为6692271字节，SHA256为85748866b4a3ff19aeca7a368f5a71cbf790a11b5818dbae96bf6a7509f2c574。独立目录验收同时执行了返回闭包和Float断言，并核对源码与制品输出完全一致。[最终包验收](F:/qi语言/target/verification/windows-bundle-382-second/result.json)

Qi七包及共享改动四包的格式检查通过。共享全库格式检查还列出lyi_diagnostics既有样式差异，该文件SHA256与379库存一致。原始格式检查输出保留于本批证据。

## 设备接入与状态

手机真机验收按用户安排暂缓，独立Windows目标待提供。本批Windows结果来自开发机，Android结果来自API35 x86_64模拟器。

Android入口支持显式serial、工具路径、APK路径、arm64属性检查和只读预检。新APK的设备缺失出口已实际验证，结果保留APK身份及ui_status=not_run。未来取得设备即可按[设备接入文稿](F:/qi语言/docs/inspection-records/DEVICE_ACCEPTANCE_382.md)执行完整流程。

本批模拟器已结束。Windows与Android界面验收均使用隔离或带唯一marker的合成数据，真实结果、文件身份与恢复设置状态保存在各验收目录。
