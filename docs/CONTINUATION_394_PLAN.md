# 需求394四项实施与候选交付计划

2026-11-15。用户选择391完成说明后的全部四条后续，变更事件392、账本393，确认394，session-5f67b37e6dc7。沿用巡检SPEC/ARCHITECTURE/DELIVERY_PLAN及391冻结证据。本轮明确授权必要候选Git提交/推送、托管CI接入和新候选包；391的无Git变更/无新包限制保留其历史时点。手机真机仍暂缓，继续验证实际软件和Qi工具链。

## 1. 私有仓库与首次托管CI

本机gh登录账号sulinaillqw-cpu，两个本地仓库均无remote，现有HEAD只包含早期实现；当前源码需按明确允许清单形成新候选提交。账号现无Qi项目，候选仓库使用私有qi-language。保留现有工作目录、index和当前分支，不重置历史或把旧HEAD当成当前代码。root先制作可核对source stage，隔离index建立候选提交，最后才配置remote和推送。

为避免在CI保存用户广域凭据，Qi候选仓内显式捆绑`_ci/shared-source`的当前共享源码和lock；MANIFEST列出精确文件集合、大小、SHA256及聚合source_snapshot。聚合按path Ordinal排序，以UTF8无BOM的`path\tbytes\tlowercaseSHA\n`逐行拼接后SHA256。runner只在核验后恢复相邻`lianyi编程语言`布局，不覆盖已有不同目录。原显式外仓+完整ref入口继续保留。当前manifest记录源码快照身份，不使用旧共享HEAD伪造来源。

CI输入闭包补入`apps/config-checker`、`verification/config-checker/fixtures`、`verification/for-semantics`和本轮脚本、bundle；保留固定黄金与兼容输入。新本地结果与391分列。托管成功必须有实际commit/run ID、原始job日志及下载回执，不用本机结果替代。CLI当前OAuth缺workflow scope；若服务拒绝，需要在其余工作完成后由用户完成必要GitHub授权，不绕过权限。

## 2. 新候选发行物与干净接收

新产物放`F:\qi语言\dist`的新394目录，不覆盖385/388原包。Windows客户包包含当前desktop/CLI、候选VSIX、qi_std、语言/工具/SDK文档、385已实施规则说明、391兼容/存储政策、明确开发快照身份及逐文件manifest。验收在全新可写中文目录运行实际12通用+8规则，CLI例子与固定制品/消费者按实际记录。

本地开发者包包含可相邻解压的Qi/shared当前源码、两个lock、工具链/目标说明及可核对manifest，排除target/dist/缓存、Git凭据、会话内部简报及私人环境内容。干净接收目录按--locked构建并运行公共SDK消费者，不把版本字符串当源码身份。

Android在隔离staging构建arm64-v8a与x86_64候选debug APK，原源码jniLibs不覆盖。记录原生库与APK身份、ABI和签名范围；用本轮专属只读AVD overlay运行九阶段，手机arm64运行仍未验。debug包不冒充生产签名发行。打包适配器单独新增，不回写旧验收包以使门禁变绿。

## 3. Java系统I/O诊断

只新增`verification/inspection-records/comparisons/java-system-io/`内工具和报告。388/391原始runner、源码、依赖、夹具及证据不改。先建立功能通过与性能异常分开的反馈循环，再采样并作单变量对照。使用本机已安装JDK/JFR、持有自有子进程handle的GetProcessIoCounters、PDH等可用非管理员观察；不安装工具、不修改全局系统或清空缓存，不把进程逻辑I/O或JFR Java层事件冒充物理磁盘根因。

root安排安静采样窗口，暂停Cargo、界面和大范围哈希；诊断代理先报告可证伪假设，再按观测决定对照。新异常和约75秒历史异常分列；未复现时继续明确历史物理原因未定，人工有效工时保持空值。

## 4. 当前发布缺口

新增`docs/STABLE_RELEASE_GAPS_394.md`，保留388十一项逐行映射，分别列391已闭合子项、394实际增量、残余缺口及精确验收条件。候选包、hosted、系统I/O在真实结果产生前保持待验证；重复断言不算独立能力或生态成熟度。其他能力扩展只提下一批验收切片，不在本轮擅自实施。初始登记沿用了盘点中的十二项口误，实际逐行核对为十一项，以原表全覆盖为准。

## 保全、分工与完成条件

root负责ledger、同会话英文简报、source stage/bundle manifest、Cargo/lock、GUI/ADB、候选包、README、日志和最终索引。CI代理负责CI路径/准备脚本；Java代理负责新系统I/O目录；缺口代理只新增新清单。互不回退改动，代理不得读取内部英文简报。394开始前冻结391指定证据与1126所选源加CI.md的本地源码胶囊，旧日志67663字节保留后追加。

完成时逐项登记已执行/未执行及外部授权情况，保存失败与恢复证据，核验原保护集、源码胶囊、候选manifest与实际程序身份。当前用户已选择候选打包，不重复索取打包接受确认。

候选Git历史采取无parent的新root commit；旧本地HEAD含内部CODEX_CONTEXT，故不带其祖先推送。原有refs、工作区与index继续保留。CI与交付清单排除嵌套内部上下文及本机环境盘点，实际输入闭包以最新461条清单核对。
