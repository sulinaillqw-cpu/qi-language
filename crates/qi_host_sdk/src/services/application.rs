//! Adapts explicit SDK services to the public Application gateway protocol.
use crate::{
    services::{
        clock,
        http::{HttpClient, HttpConfig},
        json,
        sqlite::{Database, SqlValue},
        ServiceError, ServiceLimits,
    },
    OperationLimits,
};
use lyi_vm::application::{
    AppControl, AppFailure, AppIoContext, AppLimits, AppServices, IoError, OutputError,
    OutputPreflight, ReadText, SysHttpResponse, SysJsonResult, SysResult, SysServiceError,
};
use serde_json::Value;
use std::collections::BTreeMap;

pub struct NoFileServices;
impl AppServices for NoFileServices {
    fn read_utf8(
        &mut self,
        path: &str,
        _context: &mut AppIoContext<'_>,
    ) -> Result<ReadText, AppFailure> {
        Ok(ReadText::Err(IoError::Denied(path.into())))
    }
    fn preflight_new_utf8(
        &mut self,
        path: &str,
        _protected_paths: &[String],
        _context: &mut AppIoContext<'_>,
    ) -> Result<OutputPreflight, AppFailure> {
        Ok(OutputPreflight::Err(OutputError::Denied(path.into())))
    }
}
pub struct HostServices<F = NoFileServices> {
    pub files: F,
    pub limits: ServiceLimits,
    pub http: HttpConfig,
    databases: BTreeMap<String, Database>,
}
impl Default for HostServices<NoFileServices> {
    fn default() -> Self {
        Self::new(NoFileServices)
    }
}
impl<F> HostServices<F> {
    pub fn new(files: F) -> Self {
        Self {
            files,
            limits: ServiceLimits::default(),
            http: HttpConfig::default(),
            databases: BTreeMap::new(),
        }
    }
    pub fn register_database(
        &mut self,
        name: impl Into<String>,
        database: Database,
    ) -> Option<Database> {
        self.databases.insert(name.into(), database)
    }
}
fn operation_control(context: &AppIoContext<'_>) -> OperationLimits {
    let mut control = OperationLimits::default();
    context
        .control()
        .bind_execution(&mut control.execution.execution);
    control
}
fn effective_limits(configured: &ServiceLimits, context: &AppIoContext<'_>) -> ServiceLimits {
    let mut limits = configured.clone();
    limits.max_bytes = limits.max_bytes.min(context.limits().max_file_bytes);
    limits.max_json_nodes = limits
        .max_json_nodes
        .min(context.limits().checked.values.max_logical_nodes);
    limits.max_json_depth = limits
        .max_json_depth
        .min(context.limits().checked.values.max_depth);
    limits.max_sql_work = limits.max_sql_work.min(
        context
            .limits()
            .max_io_work
            .saturating_sub(context.usage().work),
    );
    limits
}
fn service_result<T>(result: Result<T, ServiceError>) -> Result<SysResult<T>, AppFailure> {
    match result {
        Ok(value) => Ok(Ok(value)),
        Err(error) => match error.code.as_str() {
            "Cancelled" => Err(AppFailure::Cancelled),
            "DeadlineExceeded" => Err(AppFailure::DeadlineExceeded),
            code if code.ends_with("Exceeded") => Err(AppFailure::Limit("host_service")),
            _ => Ok(Err(SysServiceError {
                code: error.code,
                message: error.message,
            })),
        },
    }
}
impl<F: AppServices> AppServices for HostServices<F> {
    fn read_utf8(
        &mut self,
        path: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<ReadText, AppFailure> {
        self.files.read_utf8(path, context)
    }
    fn preflight_new_utf8(
        &mut self,
        path: &str,
        protected_paths: &[String],
        context: &mut AppIoContext<'_>,
    ) -> Result<OutputPreflight, AppFailure> {
        self.files
            .preflight_new_utf8(path, protected_paths, context)
    }
    fn now_millis(&mut self, context: &mut AppIoContext<'_>) -> Result<SysResult<i64>, AppFailure> {
        context.charge_work(1)?;
        service_result(
            clock::now_utc(&operation_control(context)).map(|time| time.timestamp_millis()),
        )
    }
    fn json_get(
        &mut self,
        document: &str,
        pointer: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<SysJsonResult, AppFailure> {
        let control = operation_control(context);
        let limits = effective_limits(&self.limits, context);
        let result = (|| {
            validate_pointer(pointer)?;
            let document = json::parse(document.as_bytes(), &limits, &control)?;
            let value = document.value.pointer(pointer);
            let encoded = match value {
                Some(value) => Some(json::encode(value, &limits, &control)?),
                None => None,
            };
            Ok((encoded, document.nodes))
        })();
        match service_result(result)? {
            Ok((value, nodes)) => {
                context.charge_work(nodes as u64 + 1)?;
                match value {
                    Some(bytes) => Ok(SysJsonResult::Found(
                        String::from_utf8(bytes).map_err(|_| AppFailure::InvalidResult)?,
                    )),
                    None => Ok(SysJsonResult::Missing),
                }
            }
            Err(error) => Ok(SysJsonResult::Err(error)),
        }
    }
    fn http_get(
        &mut self,
        url: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<SysResult<SysHttpResponse>, AppFailure> {
        let control = operation_control(context);
        let limits = effective_limits(&self.limits, context);
        let mut config = self.http.clone();
        config.max_response_bytes = config.max_response_bytes.min(limits.max_bytes);
        let result = (|| {
            let response = HttpClient::new(config)?.get(url, &control)?;
            let body = String::from_utf8(response.body)
                .map_err(|error| ServiceError::new("InvalidUtf8", error.to_string()))?;
            let headers = Value::Array(
                response
                    .headers
                    .into_iter()
                    .map(|(name, value)| serde_json::json!({"name":name,"value_bytes":value}))
                    .collect(),
            );
            let headers_json = String::from_utf8(json::encode(&headers, &limits, &control)?)
                .map_err(|_| ServiceError::new("InvalidUtf8", "header JSON was not UTF-8"))?;
            Ok(SysHttpResponse {
                status: response.status as i64,
                headers_json,
                body,
            })
        })();
        service_result(result)
    }
    fn db_query(
        &mut self,
        name: &str,
        sql: &str,
        parameters_json: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<SysResult<String>, AppFailure> {
        let control = operation_control(context);
        let limits = effective_limits(&self.limits, context);
        let Some(database) = self.databases.get_mut(name) else {
            return Ok(Err(SysServiceError {
                code: "UnknownDatabase".into(),
                message: "database is outside the configured host registry".into(),
            }));
        };
        let result = (|| {
            let parameters = json::parse(parameters_json.as_bytes(), &limits, &control)?;
            let parameters = parameters.value.as_array().ok_or_else(|| {
                ServiceError::new("InvalidParameters", "SQL parameters require a JSON array")
            })?;
            if parameters.len() > limits.max_sql_cells {
                return Err(ServiceError::new(
                    "SqlCellsExceeded",
                    "too many SQL parameters",
                ));
            }
            let parameters = parameters
                .iter()
                .map(sql_parameter)
                .collect::<Result<Vec<_>, _>>()?;
            let result = database.query(sql, &parameters, &limits, &control)?;
            let work = result.sqlite_work;
            let rows = result
                .rows
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|value| sql_json(value, &limits))
                        .collect::<Result<Vec<_>, _>>()
                        .map(Value::Array)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let output = serde_json::json!({"columns":result.columns,"rows":rows});
            let bytes = json::encode(&output, &limits, &control)?;
            Ok((
                String::from_utf8(bytes)
                    .map_err(|_| ServiceError::new("InvalidUtf8", "database JSON was not UTF-8"))?,
                work,
            ))
        })();
        match service_result(result)? {
            Ok((json, work)) => {
                context.charge_work(work + 1)?;
                Ok(Ok(json))
            }
            Err(error) => Ok(Err(error)),
        }
    }
}
fn validate_pointer(pointer: &str) -> Result<(), ServiceError> {
    if !pointer.is_empty() && !pointer.starts_with('/') {
        return Err(ServiceError::new(
            "InvalidJsonPointer",
            "JSON pointer requires an empty string or leading slash",
        ));
    }
    let mut bytes = pointer.bytes();
    while let Some(byte) = bytes.next() {
        if byte == b'~' && !matches!(bytes.next(), Some(b'0' | b'1')) {
            return Err(ServiceError::new(
                "InvalidJsonPointer",
                "invalid JSON pointer escape",
            ));
        }
    }
    Ok(())
}
fn sql_parameter(value: &Value) -> Result<SqlValue, ServiceError> {
    match value {
        Value::Null => Ok(SqlValue::Null),
        Value::String(text) => Ok(SqlValue::Text(text.clone())),
        Value::Number(number) => {
            if let Some(value) = number.as_i64() {
                Ok(SqlValue::Integer(value))
            } else if number.is_f64() {
                Ok(SqlValue::Real(number.as_f64().ok_or_else(|| {
                    ServiceError::new("InvalidParameters", "invalid numeric parameter")
                })?))
            } else {
                Err(ServiceError::new(
                    "InvalidParameters",
                    "integer parameter exceeds i64",
                ))
            }
        }
        _ => Err(ServiceError::new(
            "InvalidParameters",
            "SQL parameters support null, integer, finite Float and String",
        )),
    }
}
fn sql_json(value: SqlValue, limits: &ServiceLimits) -> Result<Value, ServiceError> {
    Ok(match value {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(value) => Value::from(value),
        SqlValue::Real(value) => {
            Value::Number(serde_json::Number::from_f64(value).ok_or_else(|| {
                ServiceError::new("InvalidDatabaseValue", "database Float must be finite")
            })?)
        }
        SqlValue::Text(text) => Value::String(text),
        SqlValue::Blob(bytes) => {
            if bytes.len() > limits.max_bytes / 2 {
                return Err(ServiceError::new(
                    "ByteLimitExceeded",
                    "blob hexadecimal output exceeds byte limit",
                ));
            }
            let mut hex = String::with_capacity(bytes.len() * 2);
            const DIGITS: &[u8; 16] = b"0123456789abcdef";
            for byte in bytes {
                hex.push(DIGITS[(byte >> 4) as usize] as char);
                hex.push(DIGITS[(byte & 15) as usize] as char);
            }
            serde_json::json!({"blob_hex":hex})
        }
    })
}

/// Experimental Application profile matching the reusable checked limits.
pub fn default_application_limits() -> AppLimits {
    let mut operation = OperationLimits::default();
    operation.execution.values.max_string_bytes = 16 * 1024 * 1024;
    operation.execution.execution.max_string_bytes = 16 * 1024 * 1024;
    AppLimits {
        checked: operation.execution,
        lists: operation.lists,
        max_argv: 64,
        max_argv_bytes: 65536,
        max_path_bytes: 4096,
        max_read_attempts: 128,
        max_preflight_calls: 128,
        max_metadata_ops: 10_000,
        max_read_bytes: 64 * 1024 * 1024,
        max_file_bytes: 16 * 1024 * 1024,
        max_io_work: 100_000_000,
        max_io_request_bytes: 128 * 1024 * 1024,
        max_open_handles: 16,
        max_report_bytes: 16 * 1024 * 1024,
        max_report_chunks: 10_000,
        max_protected_paths: 128,
        max_terminal_bytes: 65536,
        max_source_bytes: 1024 * 1024,
        max_compile_work: 100_000_000,
    }
}

pub fn new_control() -> AppControl {
    AppControl::new(std::time::Instant::now().checked_add(std::time::Duration::from_secs(60)))
}
