# Application 语言服务扩展契约

2026-11-14。共享层与SDK已接线以下Application服务契约。Float与新系统操作共同使用v12格式入口。

## 当前共享边界

| 文件 | 现有约束 |
| --- | --- |
| lyi_hir/src/lib.rs | SystemOperation共9项，含原5项文件/字符串操作与NowMillis、JsonGet、HttpGet、DbQuery |
| lyi_bytecode/src/model.rs | SystemTypes核对arity、参数、返回类型及当前schema的完整prelude形状 |
| lyi_bytecode/src/verifier.rs | SystemCall按Application profile与对应签名验证 |
| lyi_vm/src/checked_vm.rs | SystemGateway为pub(crate)，checked解释器在此分派 |
| lyi_vm/src/application.rs | 公共run_application构造受检Gateway，AppServices提供原有文件回调及4个兼容默认新方法 |
| qi_frontend/src/sema.rs | 系统函数匹配表和system_prelude集中声明现有函数与类型 |

AppServices已追加带默认Unsupported实现的宿主方法，SystemOperation、前端prelude、typed签名、verifier及VM dispatch同步接线。v10/v11入口维持既有版本契约，新增操作通过v12入口提供。前端在AST引用新调用或Sys类型时追加完整6类型，旧调用保留原prelude。

## 语言签名

预置类型使用以下结构，名称由共享层统一固定。

~~~text
struct SysServiceError { code: String, message: String }
enum SysTimeResult { Ok(Int), Err(SysServiceError) }
enum SysJsonResult { Found(String), Missing, Err(SysServiceError) }
struct SysHttpResponse { status: Int, headers_json: String, body: String }
enum SysHttpResult { Ok(SysHttpResponse), Err(SysServiceError) }
enum SysDbResult { Rows(String), Err(SysServiceError) }

sys_now_millis() -> SysTimeResult
sys_json_get(document: String, pointer: String) -> SysJsonResult
sys_http_get(url: String) -> SysHttpResult
sys_db_query(database: String, sql: String, parameters_json: String) -> SysDbResult
~~~

sys_now_millis 返回UTC Unix epoch起算的有符号i64毫秒。

sys_json_get 严格解析JSON，使用RFC6901 pointer定位。找到值时返回该值的JSON文本，null为Found("null")，不存在为Missing。非法文档与pointer返回Err，资源限制使用AppFailure控制路径。

sys_http_get 使用宿主App配置的origin集合与字节/期限限制。响应状态码保留，headers_json为包含name与value_bytes的JSON数组，保留原始响应头字节。body要求严格UTF-8。3xx由Qi程序显式决定是否继续请求。HTTP客户端保持默认无origin授权。

sys_db_query的database为宿主已配置的逻辑数据库名。parameters_json为JSON数组，参数允许null、整数、finite浮点和字符串。返回JSON对象包含columns及rows。语句需要只读并产生结果集，BEGIN、ATTACH等0列控制操作返回ExpectedReadQuery，合法SELECT及CTE仍可执行。参数数量、输出行/单元/字节及SQLite工作量均有上限。

## 错误与计量

宿主服务的可处理输入/IO错误转换为相应Err(SysServiceError)，并供Qi显式match处理。取消、deadline及资源额度耗尽继续使用AppFailure的控制路径，并保留AppResult中的实际VM/value/list用量。

AppLimits与AppUsage保留原字段形状。metadata_ops记录新服务调用，work计入输入字节、JSON节点和SQL进度工作，read_bytes记录返回字符串字节，request_bytes记录返回值构造请求。SDK ServiceLimits另行约束JSON节点/深度、HTTP响应/头部及SQL行/单元/work。输入校验、执行和返回CheckedValue使用同一AppControl身份。

共享VM通过AppServices回调调用外部宿主。qi_host_sdk实现服务适配器，依赖方向继续由SDK指向公共运行时，避免共享运行时依赖Qi前端或SDK。

## 调用入口与验证

Program::compile_application与run_application配合services::application::HostServices执行上述4个新调用。HostServices转发配置的文件backend，HTTP origin与数据库由宿主显式注册。已有AppServices实现通过默认方法返回Unsupported，调用者可逐项适配。

libraries/qi_std/examples/services.qi及SDK的application_services示例已真实运行。最终SDK16项测试覆盖4服务往返、旧实现兼容、loopback HTTP、SQL事务恢复，以及sys_db_query拒绝BEGIN/ATTACH并维持数据库registry的回归。
