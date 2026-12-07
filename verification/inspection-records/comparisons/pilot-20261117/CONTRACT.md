# 三语言先导适配器契约

本轮复用生产Qi Engine/Store与既有Go/C#巡检实现。各适配器独立放置，旧源码和夹具保留原字节。

## 命令入口

```text
<adapter> fixtures <absolute-manifest.json> <new-result.json>
<adapter> resident --plan <absolute-plan.json> --output <new-directory>
<adapter> once --scenario <absolute-plan.json> --output <new-result.json>
<adapter> storage-info --data <new-directory> --output <new-result.json>
```

`fixtures`覆盖原74快照及4组25步操作。Go/C#可将旧CLI入口接进新程序。Qi保留生产codec的原始诊断，并明确任何公共错误类别投影。成功状态、规范化字段和业务拒绝码按原静态期望逐项核对。输入诊断的代码覆盖范围单独记录，错误分类投影依据实际原生错误，禁止根据预期结果生成实际结果。

## 长驻与单次计划

```json
{
  "schema_version": 1,
  "handshake": true,
  "scenarios": [
    {
      "id": "add-10",
      "state_path": "F:/absolute/state.json",
      "step": {
        "operation": "add",
        "draft": {"title": "新记录", "category": "A", "status": "open", "notes": ""}
      },
      "warmup_iterations": 10,
      "batches": 5,
      "iterations_per_batch": 10
    }
  ]
}
```

支持add、edit、filter、export、import_replace，cancel_draft沿用既有语义。step沿用原manifest结构，import_replace的snapshot为绝对文件路径。计划可信且路径来自控制器。参数须为正数，warmup允许0，各场景总调用数有明确有限上限。once使用同一计划格式，控制器给定1场景、0预热、1批次和1次调用，handshake为false。

进程启动后只初始化一次业务Engine。在计时外读入计划及源数据、解析JSON并准备各场景固定基态。每次调用均从同一基态开始，保留原状态供核对。import_replace的文件读取与JSON解析移到准备阶段，计时内仍执行原业务校验、排序和候选构造。Go可使用预读对象的Restore回调；C#复制构建源码时仅将SnapshotValue可见性由private变为internal，复用该原函数。此处的接线改动记录在构建收据。

resident的stdout只输出每事件一行UTF-8 JSON。ready事件在全部准备完成后flush，包含event、implementation、ready_preparation_ns、engine_prepare_ns。engine_prepare_ns仅Qi填写实际Engine::new总耗时，其余填写null。

handshake为true时，ready后读取stdin的`start`行，再做预热与计时。全部结果原子性写到output/result.json后输出done事件并flush，随后等待stdin的`exit`行，便于控制器在进程仍存活时读取统一OS资源计数。handshake为false时直接执行并退出。异常须输出stderr并返回非零，已有输出路径拒绝覆盖。

每批次使用进程内单调时钟，计时覆盖K次实际业务调用、完整结果物化和轻量消费。文件读取、JSON序列化、期望核对、原状态核对及结果输出放在计时外。最后一次结果在计时后序列化保存。每次调用消费结果，以避免无观察的工作消除。

每调用消费值为返回state的next_id、record数与output数量之和。output为数组时数量取长度，为snapshot时取records长度，null取0。以u64累加，溢出按模2^64。checksum同时包含warmup和measured调用，计时数组仅含measured批次。

## 结果格式

```json
{
  "schema_version": 1,
  "implementation": "qi",
  "status": "passed",
  "runtime": "实际版本",
  "ready_preparation_ns": 123,
  "engine_prepare_ns": 100,
  "cases": [
    {
      "id": "add-10",
      "outcome": "accepted",
      "code": null,
      "layer": null,
      "state": {"format_version": 1, "next_id": 12, "records": []},
      "output": null,
      "old_state_unchanged": true,
      "consumed_checksum": 1380,
      "timing": {
        "warmup_iterations": 10,
        "batches": 5,
        "iterations_per_batch": 10,
        "batch_ns": [100, 100, 100, 100, 100],
        "boundary": "prepared input through business result materialization and lightweight consumption"
      }
    }
  ]
}
```

state与output来自实际最后一次调用，拒绝时state保持原状态并保存实际code/layer。示例中的数组与数值仅说明字段形状。控制器独立核对完整字段、checksum、调用数和所有输入身份。进程内nanoseconds分别使用Rust Instant、Go Windows QueryPerformanceCounter、C# Stopwatch换算。Go记录实际QueryPerformanceFrequency、准备区间原始计数和每批原始tick，按floor(ticks×10^9/frequency)换算，C#记录实际Stopwatch.Frequency。首轮Go time.Since在短批次产生零值的原始失败证据保留，时钟调整及第二轮数据分别登记。

控制器统一采集Windows进程CPU与内存。CPU区间按ready后至done定义，包含预热、所有批次、轻量消费和结果写出；纯业务延迟使用内部batch_ns。峰值working set按进程生命周期解释，跨进程时钟原点分别保存。

## SQLite信息

storage-info在新目录使用原Store创建库、保存一条合法候选并重开核对。结果保存实际provider版本、sqlite_version、sqlite_source_id、compile_options、journal_mode、synchronous、foreign_keys、trusted_schema、busy_timeout、page_size和cache_size，以及版本、完整payload和quick_check。

连接专属配置需注明观测对象。Go/C#可访问原Store当前连接。Qi Store的连接为私有字段，适配器可另外打开诊断连接，保存该连接的实测配置，并单列生产Store的源码配置及证据位置。诊断连接的设置不能标成生产连接实测。保留提供者和命令timeout差异，由控制器报告对等范围。

本轮为先导采样，原始样本、失败、实际参数与配置差异完整保存，正式采样量与统计结论按测量方案另行执行。
