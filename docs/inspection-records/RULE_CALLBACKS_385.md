# 巡检软件可配置规则回调

需求385将Qi函数值接入巡检软件的写入流程。

## 使用方式

Windows主页面提供“已处理记录必须填写备注（本次会话）”开关。默认关闭。点击后由后台会话确认启用或关闭，界面显示确认结果。

启用后，将记录改为“已处理”时需要填写处理备注。空字符串以及仅含ASCII空格、Tab、CR和LF的备注返回“已处理记录需要填写处理备注”。中文、emoji、组合字符和其他Unicode scalar按输入保留。既有的2000字符及U+0000约束继续由字段校验处理。

规则在当前会话内生效。关闭软件后重新打开，界面恢复默认关闭。会话调用方可通过SessionConfig.rules设置初始值。已保存的历史记录仍可打开、查看、导出和重新载入。

新增固定产生“待处理”记录。编辑记录和从文件恢复的新候选执行当前规则。导入拒绝会附带记录编号与notes字段，便于定位需要补充备注的记录。

成功切换规则会使原导入预览失效，需要按当前规则重新预览。业务拒绝会保留编辑草稿和已提交快照。保存过程继续采用SQLite事务及revision检查，保存失败后可以重试。

## Qi函数值

业务源码中的inspection_make_rule接受Bool，返回fun(Draft)->ValidationResult。返回闭包按值捕获require_resolution_notes。Engine将该受检函数值保存在编译后的Program实例中，在后续独立调用时传给inspection_apply_with_rule。

inspection_apply_with_rule先完成已有字段、编号、容量和状态校验，再通过rule(draft)间接调用闭包。新增使用Qi规范化后的Open状态。编辑只对本次编辑的Draft执行额外规则。导入按排序后的候选记录执行，错误由Field转换成包含记录id的RecordField。

Engine.configure_rules通过受限调用创建新闭包，成功后替换原回调。取消或资源拒绝会保留原捕获。函数值的schema和Program身份核验继续由SDK与VM执行。

Engine.restore用于读取已有快照。Engine.preview_import用于新导入候选，执行当前回调后才建立预览。二者共同沿用基础数据校验。

## 协议v1扩展

新增configure_rules操作，附件必须为空。rules是必需对象，仅接受require_resolution_notes布尔字段。未知字段、重复字段、null、缺字段和其他类型均会拒绝。

```json
{
  "protocol_version": 1,
  "request_id": 5,
  "operation": "configure_rules",
  "rules": { "require_resolution_notes": true }
}
```

成功结果携带rules_configured和实际配置，revision为当前数据库版本。配置操作本身不会增加数据库revision。

```json
{
  "protocol_version": 1,
  "request_id": 5,
  "revision": 2,
  "late_cancelled": false,
  "outcome": "rules_configured",
  "rules": { "require_resolution_notes": true }
}
```

现有JNI入口使用同一decode_request和encode_response，能够传输新增操作。当前Android页面采用默认关闭配置。

## 针对性验证

新增六个Rust测试覆盖后续调用中的捕获复用、启用和关闭、Unicode备注、新增状态、字段错误优先级、导入记录定位、历史库读回、取消或指令限额下保留原配置、旧预览失效和严格协议。

SQLite用例持有真实SHARED读锁，使更新后的COMMIT失败，验证旧revision与payload逐字节保持。释放读锁后使用同一草稿重试，确认仅增加一次revision并通过quick_check。

核心针对性回归已实际通过38项，另有2个默认忽略入口。默认产品夹具中的74个快照和25个操作步骤通过。core、desktop和Android三个Rust包的编译检查通过。[首次核心回归](../../target/verification/continuation-385-core-targeted-first.log)、[编译检查](../../target/verification/continuation-385-check-first.log)

独立审查发现派生结构的JSON反序列化还会接收位置数组，派生枚举也会接收对象形式。修复后，请求根、交换根、记录、草稿、查询和规则配置通过同一ObjectOnly转换，仅接受对象并保留重复键、未知字段和必需字段校验。状态只接受open或resolved字符串，查询状态继续允许null。既有protocol测试增加数组、标量、空对象、缺字段、转义重复键、状态对象负例及合法字符串正例。修复后Qi七包完整回归317项通过，0失败，9个默认忽略入口。[最终完整回归](../../target/verification/continuation-385-qi-all-final.log)

严格JSON修复后重新构建的Windows发布版在开发机通过8阶段实际UIA验收。开关成功启用后，空备注与空白备注均被拒绝，所有草稿字段和SQLite原payload保持。补充备注保存后revision仅增加一次。关闭开关可保存空备注，重新启用并关闭应用后，重开恢复默认关闭且读取既有已处理记录。独立只读SQLite连接逐字段和quick_check核对。实际EXE的SHA256为7db6b281306b172770a6c577d3af6d288c4fd72ca7e045aef495fa05f3872d90。[UIA最终结果](../../target/verification/windows-rules-385-strict-final/result.json)

首轮脚本未包含状态下拉选项实际支持的TogglePattern，超时结果已保留。补充该控件动作后第二轮和最终轮通过。最终脚本支持调用者填写target_relation，保存caller_supplied来源及机器、OS、PowerShell和Python版本。本机结果标注development_machine。

[Qi业务源码](../../apps/inspection-records/src/main.qi) · [引擎](../../crates/qi_inspection_core/src/engine.rs) · [会话](../../crates/qi_inspection_core/src/session.rs) · [Windows界面](../../crates/qi_inspection_desktop/src/ui.rs)
