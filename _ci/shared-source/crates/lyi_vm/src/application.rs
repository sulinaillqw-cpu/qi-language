//! Explicit application execution and a finite, generic host service boundary.
//! No product grammar, rule evaluation, diagnostics or report encoding lives here.
use crate::checked_vm::{run_application_checked, SystemGateway};
use crate::{
    CheckedExecutionLimits, CheckedExecutionUsage, CheckedRuntimeErrorKind, CheckedValue,
    ListPolicy, ListUsage, ValueContext, ValueError, ValueUsage,
};
use lyi_bytecode::{BytecodeProfile, VerifiedProgram};
use lyi_hir::{
    schema::{RawListElement, Schema, SchemaTypeId},
    SystemOperation,
};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublicationState {
    Pending,
    Publishing,
    Published,
    Failed,
    PublicationUnknown,
}

struct ControlState {
    publication: PublicationState,
    late_cancel: bool,
}
struct ControlInner {
    token: crate::CancellationToken,
    deadline: Option<Instant>,
    state: Mutex<ControlState>,
}

/// Cancellation and publication authorization use the same private gate.
pub struct AppControl {
    inner: Arc<ControlInner>,
}
impl AppControl {
    pub fn new(deadline: Option<Instant>) -> Self {
        Self {
            inner: Arc::new(ControlInner {
                token: crate::CancellationToken::default(),
                deadline,
                state: Mutex::new(ControlState {
                    publication: PublicationState::Pending,
                    late_cancel: false,
                }),
            }),
        }
    }
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }
    pub fn checkpoint(&self) -> Result<(), AppFailure> {
        if self.inner.token.is_cancelled() {
            return Err(AppFailure::Cancelled);
        }
        if self.inner.deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(AppFailure::DeadlineExceeded);
        }
        Ok(())
    }
    pub fn cancel(&self) -> bool {
        let Ok(mut state) = self.inner.state.lock() else {
            return false;
        };
        if state.publication == PublicationState::Pending {
            self.inner.token.cancel();
            true
        } else {
            state.late_cancel = true;
            false
        }
    }
    pub fn authorize_publication(&self) -> Result<(), AppFailure> {
        let mut state = self.inner.state.lock().map_err(|_| AppFailure::Lifecycle)?;
        if state.publication != PublicationState::Pending {
            return Err(AppFailure::Lifecycle);
        }
        self.checkpoint()?;
        state.publication = PublicationState::Publishing;
        Ok(())
    }
    pub fn mark_published(&self) -> Result<(), AppFailure> {
        self.finish_publication(PublicationState::Published)
    }
    pub fn mark_failed(&self) -> Result<(), AppFailure> {
        self.finish_publication(PublicationState::Failed)
    }
    pub fn mark_unknown(&self) -> Result<(), AppFailure> {
        self.finish_publication(PublicationState::PublicationUnknown)
    }
    fn finish_publication(&self, next: PublicationState) -> Result<(), AppFailure> {
        let mut state = self.inner.state.lock().map_err(|_| AppFailure::Lifecycle)?;
        if state.publication != PublicationState::Publishing {
            return Err(AppFailure::Lifecycle);
        }
        state.publication = next;
        Ok(())
    }
    pub fn state(&self) -> PublicationState {
        self.inner
            .state
            .lock()
            .map_or(PublicationState::PublicationUnknown, |s| s.publication)
    }
    pub fn late_cancel(&self) -> bool {
        self.inner.state.lock().map_or(true, |s| s.late_cancel)
    }
    pub fn bind_execution(&self, limits: &mut crate::ExecutionLimits) {
        limits.cancellation = self.inner.token.clone();
        limits.deadline = self.inner.deadline;
    }
}

#[derive(Debug)]
struct CapabilityData {
    base: String,
    read_files: Vec<String>,
    new_utf8: Option<String>,
}
#[derive(Debug, Clone)]
pub struct AppCapabilities {
    data: Arc<CapabilityData>,
}
impl AppCapabilities {
    pub fn new(base: String, read_files: Vec<String>, new_utf8: Option<String>) -> Self {
        Self {
            data: Arc::new(CapabilityData {
                base,
                read_files,
                new_utf8,
            }),
        }
    }
    pub fn base(&self) -> &str {
        &self.data.base
    }
    pub fn read_files(&self) -> &[String] {
        &self.data.read_files
    }
    pub fn new_utf8(&self) -> Option<&str> {
        self.data.new_utf8.as_deref()
    }
    pub fn same_instance(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
    }
    pub fn identity(&self) -> usize {
        Arc::as_ptr(&self.data) as usize
    }
}

/// Explicit experimental policies are supplied by the embedding application.
/// There is deliberately no Default and no changes to old execution limits.
#[derive(Debug, Clone)]
pub struct AppLimits {
    pub checked: CheckedExecutionLimits,
    pub lists: ListPolicy,
    pub max_argv: usize,
    pub max_argv_bytes: usize,
    pub max_path_bytes: usize,
    pub max_read_attempts: u64,
    pub max_preflight_calls: u64,
    pub max_metadata_ops: u64,
    pub max_read_bytes: u64,
    pub max_file_bytes: usize,
    pub max_io_work: u64,
    pub max_io_request_bytes: u64,
    pub max_open_handles: usize,
    pub max_report_bytes: usize,
    pub max_report_chunks: usize,
    pub max_protected_paths: usize,
    pub max_terminal_bytes: usize,
    pub max_source_bytes: usize,
    pub max_compile_work: u64,
}
pub struct AppRunOptions<'a> {
    pub limits: &'a AppLimits,
    pub control: &'a AppControl,
    pub capabilities: &'a AppCapabilities,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IoUsage {
    pub read_attempts: u64,
    pub preflight_calls: u64,
    pub metadata_ops: u64,
    pub read_bytes: u64,
    pub work: u64,
    pub request_bytes: u64,
    pub open_handles: usize,
    pub peak_open_handles: usize,
}
impl IoUsage {
    fn empty() -> Self {
        Self {
            read_attempts: 0,
            preflight_calls: 0,
            metadata_ops: 0,
            read_bytes: 0,
            work: 0,
            request_bytes: 0,
            open_handles: 0,
            peak_open_handles: 0,
        }
    }
}

pub struct AppIoContext<'a> {
    limits: &'a AppLimits,
    control: &'a AppControl,
    capabilities: &'a AppCapabilities,
    usage: IoUsage,
}
impl<'a> AppIoContext<'a> {
    pub fn control(&self) -> &AppControl {
        self.control
    }
    pub fn capabilities(&self) -> &AppCapabilities {
        self.capabilities
    }
    pub fn limits(&self) -> &AppLimits {
        self.limits
    }
    pub fn usage(&self) -> IoUsage {
        self.usage
    }
    pub fn charge_work(&mut self, amount: u64) -> Result<(), AppFailure> {
        self.control.checkpoint()?;
        let next = self
            .usage
            .work
            .checked_add(amount)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > self.limits.max_io_work {
            return Err(AppFailure::Limit("io_work"));
        }
        self.usage.work = next;
        Ok(())
    }
    pub fn reserve_bytes(&mut self, amount: usize) -> Result<(), AppFailure> {
        self.charge_work(1)?;
        if amount > isize::MAX as usize {
            return Err(AppFailure::ArithmeticOverflow);
        }
        let next = self
            .usage
            .request_bytes
            .checked_add(amount as u64)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > self.limits.max_io_request_bytes {
            return Err(AppFailure::Limit("io_request_bytes"));
        }
        self.usage.request_bytes = next;
        Ok(())
    }
    pub fn read_attempt(&mut self) -> Result<(), AppFailure> {
        self.charge_work(1)?;
        increment(
            &mut self.usage.read_attempts,
            1,
            self.limits.max_read_attempts,
            "read_attempts",
        )
    }
    pub fn preflight_attempt(&mut self) -> Result<(), AppFailure> {
        self.charge_work(1)?;
        increment(
            &mut self.usage.preflight_calls,
            1,
            self.limits.max_preflight_calls,
            "preflight_calls",
        )
    }
    pub fn metadata_operation(&mut self) -> Result<(), AppFailure> {
        self.charge_work(1)?;
        increment(
            &mut self.usage.metadata_ops,
            1,
            self.limits.max_metadata_ops,
            "metadata_ops",
        )
    }
    pub fn read_bytes(&mut self, amount: usize) -> Result<(), AppFailure> {
        self.charge_work(amount as u64)?;
        increment(
            &mut self.usage.read_bytes,
            amount as u64,
            self.limits.max_read_bytes,
            "read_bytes",
        )
    }
    pub fn handle_open(&mut self) -> Result<(), AppFailure> {
        self.charge_work(1)?;
        let next = self
            .usage
            .open_handles
            .checked_add(1)
            .ok_or(AppFailure::ArithmeticOverflow)?;
        if next > self.limits.max_open_handles {
            return Err(AppFailure::Limit("open_handles"));
        }
        self.usage.open_handles = next;
        self.usage.peak_open_handles = self.usage.peak_open_handles.max(next);
        Ok(())
    }
    pub fn handle_close(&mut self) {
        self.usage.open_handles = self.usage.open_handles.saturating_sub(1);
    }
}
fn increment(
    current: &mut u64,
    amount: u64,
    maximum: u64,
    name: &'static str,
) -> Result<(), AppFailure> {
    let next = current
        .checked_add(amount)
        .ok_or(AppFailure::ArithmeticOverflow)?;
    if next > maximum {
        return Err(AppFailure::Limit(name));
    }
    *current = next;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IoError {
    NotFound(String),
    Denied(String),
    InvalidPath(String),
    UnsupportedPath(String),
    NotRegularFile(String),
    Changed(String),
    InvalidUtf8(String, i64),
    TooLarge(String),
    IoFailure(String, i64),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadText {
    Ok(String),
    Err(IoError),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputError {
    ParentNotFound(String),
    Denied(String),
    InvalidPath(String),
    UnsupportedPath(String),
    NotDirectory(String),
    AlreadyExists(String),
    ProtectedPath(String),
    Changed(String),
    IoFailure(String, i64),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputPreflight {
    Clear,
    Err(OutputError),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputPlan {
    None,
    NewUtf8 {
        path: String,
        chunks: Vec<String>,
        protected_paths: Vec<String>,
    },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppUsage {
    pub values: ValueUsage,
    pub execution: CheckedExecutionUsage,
    pub lists: ListUsage,
    pub io: IoUsage,
}
#[derive(Debug)]
pub struct AppResult {
    pub exit_code: i64,
    pub stdout: String,
    pub stderr: String,
    pub output: OutputPlan,
    pub usage: AppUsage,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppFailure {
    Cancelled,
    DeadlineExceeded,
    ArithmeticOverflow,
    Lifecycle,
    Limit(&'static str),
    InvalidProgram,
    InvalidResult,
    OutputPreflightRequired,
    InvalidCapabilities,
    IoFailure(i64),
    Value(ValueError),
    Interrupted {
        cause: Box<AppFailure>,
        span: Option<lyi_diagnostics::Span>,
        usage: AppUsage,
    },
    Execution {
        message: String,
        span: Option<lyi_diagnostics::Span>,
        usage: AppUsage,
    },
}
impl AppFailure {
    pub fn root_cause(&self) -> &AppFailure {
        match self {
            Self::Interrupted { cause, .. } => cause.root_cause(),
            _ => self,
        }
    }
    pub fn usage(&self) -> Option<&AppUsage> {
        match self {
            Self::Interrupted { usage, .. } | Self::Execution { usage, .. } => Some(usage),
            _ => None,
        }
    }
    fn measured(self, span: Option<lyi_diagnostics::Span>, usage: AppUsage) -> Self {
        Self::Interrupted {
            cause: Box::new(self),
            span,
            usage,
        }
    }
}
impl std::fmt::Display for AppFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "application failed: {self:?}")
    }
}
impl std::error::Error for AppFailure {}
impl From<ValueError> for AppFailure {
    fn from(error: ValueError) -> Self {
        match error {
            ValueError::Cancelled => Self::Cancelled,
            ValueError::DeadlineExceeded => Self::DeadlineExceeded,
            e => Self::Value(e),
        }
    }
}

pub trait AppServices {
    fn now_millis(
        &mut self,
        _context: &mut AppIoContext<'_>,
    ) -> Result<SysResult<i64>, AppFailure> {
        Ok(Err(SysServiceError::unsupported("sys_now_millis")))
    }
    fn json_get(
        &mut self,
        _document: &str,
        _pointer: &str,
        _context: &mut AppIoContext<'_>,
    ) -> Result<SysJsonResult, AppFailure> {
        Ok(SysJsonResult::Err(SysServiceError::unsupported(
            "sys_json_get",
        )))
    }
    fn http_get(
        &mut self,
        _url: &str,
        _context: &mut AppIoContext<'_>,
    ) -> Result<SysResult<SysHttpResponse>, AppFailure> {
        Ok(Err(SysServiceError::unsupported("sys_http_get")))
    }
    fn db_query(
        &mut self,
        _database: &str,
        _sql: &str,
        _parameters_json: &str,
        _context: &mut AppIoContext<'_>,
    ) -> Result<SysResult<String>, AppFailure> {
        Ok(Err(SysServiceError::unsupported("sys_db_query")))
    }
    fn read_utf8(
        &mut self,
        path: &str,
        context: &mut AppIoContext<'_>,
    ) -> Result<ReadText, AppFailure>;
    fn preflight_new_utf8(
        &mut self,
        path: &str,
        protected_paths: &[String],
        context: &mut AppIoContext<'_>,
    ) -> Result<OutputPreflight, AppFailure>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysServiceError {
    pub code: String,
    pub message: String,
}
impl SysServiceError {
    pub fn unsupported(operation: &str) -> Self {
        Self {
            code: "Unsupported".into(),
            message: format!("host service {operation} is unavailable"),
        }
    }
}
pub type SysResult<T> = Result<T, SysServiceError>;
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysJsonResult {
    Found(String),
    Missing,
    Err(SysServiceError),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysHttpResponse {
    pub status: i64,
    pub headers_json: String,
    pub body: String,
}

struct Gateway<'a, 's> {
    schema: Schema,
    context: AppIoContext<'a>,
    services: &'s mut dyn AppServices,
}

// No allocation and no unbounded delimiter search between observations.
// A control interruption ends iteration; the caller must inspect `failure`
// before allocating the output batch or accepting its result.
struct ControlledSplit<'a, 'c> {
    text: &'a str,
    separator: &'a str,
    start: usize,
    done: bool,
    visits: usize,
    control: &'c AppControl,
    failure: Option<AppFailure>,
}
impl<'a, 'c> ControlledSplit<'a, 'c> {
    fn new(text: &'a str, separator: &'a str, control: &'c AppControl) -> Self {
        Self {
            text,
            separator,
            start: 0,
            done: false,
            visits: 0,
            control,
            failure: None,
        }
    }
    fn observe(&mut self) -> bool {
        if self.visits % 256 == 0 {
            if let Err(error) = self.control.checkpoint() {
                self.failure = Some(error);
                self.done = true;
                return false;
            }
        }
        self.visits = self.visits.wrapping_add(1);
        true
    }
}
impl<'a> Iterator for ControlledSplit<'a, '_> {
    type Item = &'a str;
    fn next(&mut self) -> Option<Self::Item> {
        if self.done {
            return None;
        }
        let bytes = self.text.as_bytes();
        let separator = self.separator.as_bytes();
        let mut index = self.start;
        while index < bytes.len() && separator.len() <= bytes.len() - index {
            if !self.observe() {
                return None;
            }
            let mut matched = 0;
            while matched < separator.len() && bytes[index + matched] == separator[matched] {
                if !self.observe() {
                    return None;
                }
                matched += 1;
            }
            if matched == separator.len() {
                let value = &self.text[self.start..index];
                self.start = index + separator.len();
                return Some(value);
            }
            index += 1;
        }
        if !self.observe() {
            return None;
        }
        self.done = true;
        Some(&self.text[self.start..])
    }
}
impl Gateway<'_, '_> {
    fn named(&mut self, name: &str) -> Result<SchemaTypeId, AppFailure> {
        for index in 0..self.schema.declaration_count() {
            let (id, declaration) = self
                .schema
                .declaration_at(index)
                .ok_or(AppFailure::InvalidProgram)?;
            self.context
                .charge_work(declaration.name.len() as u64 + 1)?;
            if declaration.name == name {
                return Ok(id);
            }
        }
        Err(AppFailure::InvalidProgram)
    }
    fn text(
        &mut self,
        value: &CheckedValue,
        values: &mut ValueContext,
    ) -> Result<String, AppFailure> {
        let text = values.as_string(value)?;
        self.context.reserve_bytes(text.len())?;
        self.context.charge_work(text.len() as u64)?;
        Ok(text.to_owned())
    }
    fn strings(
        &mut self,
        value: &CheckedValue,
        values: &mut ValueContext,
        max_items: usize,
        max_bytes: usize,
    ) -> Result<Vec<String>, AppFailure> {
        let length = usize::try_from(values.list_length(value)?)
            .map_err(|_| AppFailure::ArithmeticOverflow)?;
        if length > max_items {
            return Err(AppFailure::Limit("export_list_items"));
        }
        // Full byte/length preflight before exporting the first owned string.
        let mut total = 0usize;
        for index in 0..length {
            let item = values.list_get(value, index as i64)?;
            total = total
                .checked_add(values.as_string(&item)?.len())
                .ok_or(AppFailure::ArithmeticOverflow)?;
            self.context.charge_work(1)?;
        }
        if total > max_bytes {
            return Err(AppFailure::Limit("export_list_bytes"));
        }
        self.context.reserve_bytes(
            length
                .checked_mul(std::mem::size_of::<String>())
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        self.context.reserve_bytes(total)?;
        let mut result = Vec::with_capacity(length);
        for index in 0..length {
            let item = values.list_get(value, index as i64)?;
            let text = values.as_string(&item)?;
            self.context.charge_work(text.len() as u64 + 1)?;
            result.push(text.to_owned());
        }
        Ok(result)
    }
    fn path(
        &mut self,
        value: &CheckedValue,
        values: &mut ValueContext,
    ) -> Result<String, AppFailure> {
        if values.as_string(value)?.len() > self.context.limits.max_path_bytes {
            return Err(AppFailure::Limit("path_bytes"));
        }
        self.text(value, values)
    }
    fn error_value(
        &mut self,
        name: &str,
        variant: usize,
        path: &str,
        code: Option<i64>,
        values: &mut ValueContext,
    ) -> Result<CheckedValue, AppFailure> {
        let ty = self.named(name)?;
        let path = values.string(path)?;
        let mut payloads = vec![path];
        if let Some(code) = code {
            payloads.push(values.integer(code)?);
        }
        Ok(values.enumeration(&ty, variant, &payloads)?)
    }
    fn service_input(&mut self, inputs: &[&str]) -> Result<(), AppFailure> {
        let mut bytes = 0usize;
        for input in inputs {
            bytes = bytes
                .checked_add(input.len())
                .ok_or(AppFailure::ArithmeticOverflow)?;
            if bytes > self.context.limits.max_file_bytes {
                return Err(AppFailure::Limit("service_input_bytes"));
            }
        }
        self.context.charge_work(bytes as u64 + 1)
    }
    fn service_text(
        &mut self,
        text: &str,
        values: &mut ValueContext,
    ) -> Result<CheckedValue, AppFailure> {
        if text.len() > self.context.limits.max_file_bytes {
            return Err(AppFailure::Limit("service_output_bytes"));
        }
        self.context.read_bytes(text.len())?;
        self.context.reserve_bytes(text.len())?;
        Ok(values.string(text)?)
    }
    fn service_error(
        &mut self,
        error: SysServiceError,
        values: &mut ValueContext,
    ) -> Result<CheckedValue, AppFailure> {
        let code = self.service_text(&error.code, values)?;
        let message = self.service_text(&error.message, values)?;
        Ok(values.structure(&self.named("SysServiceError")?, &[code, message])?)
    }
    fn read_result(
        &mut self,
        result: ReadText,
        values: &mut ValueContext,
    ) -> Result<CheckedValue, AppFailure> {
        let ty = self.named("ReadText")?;
        let (variant, payload) = match result {
            ReadText::Ok(text) => (0, values.string(&text)?),
            ReadText::Err(error) => {
                let (index, path, code) = match error {
                    IoError::NotFound(p) => (0, p, None),
                    IoError::Denied(p) => (1, p, None),
                    IoError::InvalidPath(p) => (2, p, None),
                    IoError::UnsupportedPath(p) => (3, p, None),
                    IoError::NotRegularFile(p) => (4, p, None),
                    IoError::Changed(p) => (5, p, None),
                    IoError::InvalidUtf8(p, n) => (6, p, Some(n)),
                    IoError::TooLarge(p) => (7, p, None),
                    IoError::IoFailure(p, n) => (8, p, Some(n)),
                };
                (1, self.error_value("IoError", index, &path, code, values)?)
            }
        };
        Ok(values.enumeration(&ty, variant, &[payload])?)
    }
    fn preflight_result(
        &mut self,
        result: OutputPreflight,
        values: &mut ValueContext,
    ) -> Result<CheckedValue, AppFailure> {
        let ty = self.named("OutputPreflight")?;
        match result {
            OutputPreflight::Clear => Ok(values.enumeration(&ty, 0, &[])?),
            OutputPreflight::Err(error) => {
                let (index, path, code) = match error {
                    OutputError::ParentNotFound(p) => (0, p, None),
                    OutputError::Denied(p) => (1, p, None),
                    OutputError::InvalidPath(p) => (2, p, None),
                    OutputError::UnsupportedPath(p) => (3, p, None),
                    OutputError::NotDirectory(p) => (4, p, None),
                    OutputError::AlreadyExists(p) => (5, p, None),
                    OutputError::ProtectedPath(p) => (6, p, None),
                    OutputError::Changed(p) => (7, p, None),
                    OutputError::IoFailure(p, n) => (8, p, Some(n)),
                };
                let payload = self.error_value("OutputError", index, &path, code, values)?;
                Ok(values.enumeration(&ty, 1, &[payload])?)
            }
        }
    }
    fn export_result(
        &mut self,
        value: &CheckedValue,
        values: &mut ValueContext,
    ) -> Result<(i64, String, String, OutputPlan), AppFailure> {
        let code = values.field(value, 0)?;
        let code = values.as_int(&code)?;
        if !(0..=255).contains(&code) {
            return Err(AppFailure::InvalidResult);
        }
        let stdout = values.field(value, 1)?;
        let stderr = values.field(value, 2)?;
        if values.as_string(&stdout)?.len() > self.context.limits.max_terminal_bytes
            || values.as_string(&stderr)?.len() > self.context.limits.max_terminal_bytes
        {
            return Err(AppFailure::Limit("terminal_bytes"));
        }
        let stdout = self.text(&stdout, values)?;
        let stderr = self.text(&stderr, values)?;
        let output = values.field(value, 3)?;
        let output = match values.variant(&output)? {
            0 => OutputPlan::None,
            1 => {
                let path = values.payload(&output, 0)?;
                let path = self.path(&path, values)?;
                let chunks = values.payload(&output, 1)?;
                let chunks = self.strings(
                    &chunks,
                    values,
                    self.context.limits.max_report_chunks,
                    self.context.limits.max_report_bytes,
                )?;
                if chunks.iter().any(String::is_empty) {
                    return Err(AppFailure::InvalidResult);
                }
                let protected = values.payload(&output, 2)?;
                let max_paths = self.context.limits.max_protected_paths;
                let max_bytes = max_paths
                    .checked_mul(self.context.limits.max_path_bytes)
                    .ok_or(AppFailure::ArithmeticOverflow)?;
                let protected_paths = self.strings(&protected, values, max_paths, max_bytes)?;
                if protected_paths
                    .iter()
                    .any(|p| p.len() > self.context.limits.max_path_bytes)
                {
                    return Err(AppFailure::Limit("path_bytes"));
                }
                OutputPlan::NewUtf8 {
                    path,
                    chunks,
                    protected_paths,
                }
            }
            _ => return Err(AppFailure::InvalidResult),
        };
        self.context.control.checkpoint()?;
        Ok((code, stdout, stderr, output))
    }
}

impl SystemGateway for Gateway<'_, '_> {
    fn call(
        &mut self,
        operation: SystemOperation,
        arguments: &[CheckedValue],
        values: &mut ValueContext,
    ) -> Result<CheckedValue, AppFailure> {
        self.context.control.checkpoint()?;
        match operation {
            SystemOperation::NowMillis => {
                self.context.metadata_operation()?;
                let result = self.services.now_millis(&mut self.context)?;
                let (variant, payload) = match result {
                    Ok(value) => (0, values.integer(value)?),
                    Err(error) => (1, self.service_error(error, values)?),
                };
                Ok(values.enumeration(&self.named("SysTimeResult")?, variant, &[payload])?)
            }
            SystemOperation::JsonGet => {
                self.context.metadata_operation()?;
                let document = values.as_string(&arguments[0])?;
                let pointer = values.as_string(&arguments[1])?;
                self.service_input(&[document, pointer])?;
                let result = self
                    .services
                    .json_get(document, pointer, &mut self.context)?;
                let (variant, payloads) = match result {
                    SysJsonResult::Found(text) => (0, vec![self.service_text(&text, values)?]),
                    SysJsonResult::Missing => (1, Vec::new()),
                    SysJsonResult::Err(error) => (2, vec![self.service_error(error, values)?]),
                };
                Ok(values.enumeration(&self.named("SysJsonResult")?, variant, &payloads)?)
            }
            SystemOperation::HttpGet => {
                self.context.metadata_operation()?;
                let url = values.as_string(&arguments[0])?;
                self.service_input(&[url])?;
                let result = self.services.http_get(url, &mut self.context)?;
                let (variant, payload) = match result {
                    Ok(response) => {
                        let status = values.integer(response.status)?;
                        let headers = self.service_text(&response.headers_json, values)?;
                        let body = self.service_text(&response.body, values)?;
                        (
                            0,
                            values.structure(
                                &self.named("SysHttpResponse")?,
                                &[status, headers, body],
                            )?,
                        )
                    }
                    Err(error) => (1, self.service_error(error, values)?),
                };
                Ok(values.enumeration(&self.named("SysHttpResult")?, variant, &[payload])?)
            }
            SystemOperation::DbQuery => {
                self.context.metadata_operation()?;
                let database = values.as_string(&arguments[0])?;
                let sql = values.as_string(&arguments[1])?;
                let parameters = values.as_string(&arguments[2])?;
                self.service_input(&[database, sql, parameters])?;
                let result =
                    self.services
                        .db_query(database, sql, parameters, &mut self.context)?;
                let (variant, payload) = match result {
                    Ok(text) => (0, self.service_text(&text, values)?),
                    Err(error) => (1, self.service_error(error, values)?),
                };
                Ok(values.enumeration(&self.named("SysDbResult")?, variant, &[payload])?)
            }
            SystemOperation::StringUtf8Length => {
                let length = values.as_string(&arguments[0])?.len();
                self.context.charge_work(1)?;
                Ok(values
                    .integer(i64::try_from(length).map_err(|_| AppFailure::ArithmeticOverflow)?)?)
            }
            SystemOperation::StringSlice => {
                let text = values.as_string(&arguments[0])?;
                let start = values.as_int(&arguments[1])?;
                let end = values.as_int(&arguments[2])?;
                if start < 0 || end < start {
                    return Err(AppFailure::InvalidResult);
                }
                let start = usize::try_from(start).map_err(|_| AppFailure::ArithmeticOverflow)?;
                let end = usize::try_from(end).map_err(|_| AppFailure::ArithmeticOverflow)?;
                self.context.charge_work(text.len() as u64 + 1)?;
                let mut first = None;
                let mut last = None;
                let mut length = 0usize;
                for (index, (offset, _)) in text.char_indices().enumerate() {
                    if index % 256 == 0 {
                        self.context.charge_work(1)?;
                    }
                    if index == start {
                        first = Some(offset);
                    }
                    if index == end {
                        last = Some(offset);
                    }
                    length = index.checked_add(1).ok_or(AppFailure::ArithmeticOverflow)?;
                }
                if start == length {
                    first = Some(text.len());
                }
                if end == length {
                    last = Some(text.len());
                }
                let (Some(first), Some(last)) = (first, last) else {
                    return Err(AppFailure::InvalidResult);
                };
                Ok(values.string(&text[first..last])?)
            }
            SystemOperation::ReadUtf8 => {
                let path = self.path(&arguments[0], values)?;
                self.context.read_attempt()?;
                let result = self.services.read_utf8(&path, &mut self.context)?;
                self.read_result(result, values)
            }
            SystemOperation::PreflightNewUtf8 => {
                let path = self.path(&arguments[0], values)?;
                let max_paths = self.context.limits.max_protected_paths;
                let max_bytes = max_paths
                    .checked_mul(self.context.limits.max_path_bytes)
                    .ok_or(AppFailure::ArithmeticOverflow)?;
                let protected = self.strings(&arguments[1], values, max_paths, max_bytes)?;
                if protected
                    .iter()
                    .any(|p| p.len() > self.context.limits.max_path_bytes)
                {
                    return Err(AppFailure::Limit("path_bytes"));
                }
                self.context.preflight_attempt()?;
                let result =
                    self.services
                        .preflight_new_utf8(&path, &protected, &mut self.context)?;
                self.preflight_result(result, values)
            }
            SystemOperation::StringSplit => {
                let text = values.as_string(&arguments[0])?;
                let separator = values.as_string(&arguments[1])?;
                if separator.is_empty() {
                    return Err(AppFailure::InvalidResult);
                }
                let work = (text.len() as u64)
                    .checked_add(1)
                    .and_then(|n| n.checked_mul(separator.len() as u64 + 1))
                    .and_then(|n| n.checked_mul(2)) // Both bounded scans.
                    .ok_or(AppFailure::ArithmeticOverflow)?;
                self.context.charge_work(work)?;
                let ty = self
                    .schema
                    .list_type(RawListElement::String)
                    .ok_or(AppFailure::InvalidProgram)?;
                let mut pieces = ControlledSplit::new(text, separator, self.context.control);
                let counted = values.preflight_string_list(&ty, pieces.by_ref());
                if let Some(error) = pieces.failure {
                    return Err(error);
                }
                let count = counted?;
                // All known service work is paid before the first output String.
                self.context.charge_work(count as u64)?;
                self.context.reserve_bytes(
                    count
                        .checked_mul(std::mem::size_of::<CheckedValue>())
                        .ok_or(AppFailure::ArithmeticOverflow)?,
                )?;
                let mut items = Vec::with_capacity(count);
                let mut pieces = ControlledSplit::new(text, separator, self.context.control);
                for piece in pieces.by_ref() {
                    self.context.control.checkpoint()?;
                    items.push(values.string(piece)?);
                }
                if let Some(error) = pieces.failure {
                    return Err(error);
                }
                Ok(values.list_from_values(&ty, &items)?)
            }
        }
    }
}

pub fn run_application(
    program: &VerifiedProgram,
    argv: &[String],
    services: &mut dyn AppServices,
    options: AppRunOptions<'_>,
) -> Result<AppResult, AppFailure> {
    options.control.checkpoint()?;
    if program.program().profile() != BytecodeProfile::Application {
        return Err(AppFailure::InvalidProgram);
    }
    if argv.len() > options.limits.max_argv {
        return Err(AppFailure::Limit("argv"));
    }
    let mut bytes = 0usize;
    for argument in argv {
        bytes = bytes
            .checked_add(argument.len())
            .ok_or(AppFailure::ArithmeticOverflow)?;
    }
    if bytes > options.limits.max_argv_bytes {
        return Err(AppFailure::Limit("argv_bytes"));
    }
    let schema = program
        .program()
        .schema()
        .ok_or(AppFailure::InvalidProgram)?
        .clone();
    let mut checked = options.limits.checked.clone();
    options.control.bind_execution(&mut checked.execution);
    let mut values = ValueContext::new_with_lists(
        schema.clone(),
        checked.values,
        options.limits.lists,
        &checked.execution,
    )?;
    let ty = schema
        .list_type(RawListElement::String)
        .ok_or(AppFailure::InvalidProgram)?;
    let mut gateway = Gateway {
        schema,
        context: AppIoContext {
            limits: options.limits,
            control: options.control,
            capabilities: options.capabilities,
            usage: IoUsage::empty(),
        },
        services,
    };
    let args = (|| -> Result<CheckedValue, AppFailure> {
        values.preflight_string_list(&ty, argv.iter().map(String::as_str))?;
        gateway.context.reserve_bytes(
            argv.len()
                .checked_mul(std::mem::size_of::<CheckedValue>())
                .ok_or(AppFailure::ArithmeticOverflow)?,
        )?;
        let mut items = Vec::with_capacity(argv.len());
        for argument in argv {
            gateway.context.charge_work(argument.len() as u64 + 1)?;
            items.push(values.string(argument)?);
        }
        Ok(values.list_from_values(&ty, &items)?)
    })()
    .map_err(|error| {
        error.measured(
            None,
            AppUsage {
                values: values.usage(),
                lists: values.list_usage(),
                io: gateway.context.usage,
                execution: CheckedExecutionUsage {
                    instructions: 0,
                    work: 0,
                    workspace_bytes: 0,
                    peak_operand_slots: 0,
                    peak_frames: 0,
                    peak_frame_slots: 0,
                    stdout_bytes: 0,
                },
            },
        )
    })?;
    let (execution, lists) =
        run_application_checked(program, &[args], &checked, values, &mut gateway);
    let mut execution = execution.map_err(|error| {
        let usage = AppUsage {
            values: error.value_usage,
            execution: error.execution_usage,
            lists,
            io: gateway.context.usage,
        };
        if let CheckedRuntimeErrorKind::Application(failure) = error.kind {
            return failure.measured(error.span, usage);
        }
        AppFailure::Execution {
            message: format!("{:?}", error.kind),
            span: error.span,
            usage: AppUsage {
                values: error.value_usage,
                execution: error.execution_usage,
                lists,
                io: gateway.context.usage,
            },
        }
    })?;
    // Export continues the same value budget, including field/get/copy costs.
    // The engine returns its context privately, rather than resetting counters.
    let mut values = execution.values.take().ok_or(AppFailure::InvalidResult)?;
    let value = execution
        .execution
        .return_value
        .as_ref()
        .ok_or(AppFailure::InvalidResult)?;
    let exported = gateway.export_result(value, &mut values);
    let (exit_code, stdout, stderr, output) = exported.map_err(|error| {
        error.measured(
            None,
            AppUsage {
                values: values.usage(),
                execution: execution.execution.execution_usage,
                lists: values.list_usage(),
                io: gateway.context.usage,
            },
        )
    })?;
    Ok(AppResult {
        exit_code,
        stdout,
        stderr,
        output,
        usage: AppUsage {
            values: values.usage(),
            execution: execution.execution.execution_usage,
            lists: values.list_usage(),
            io: gateway.context.usage,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyi_hir::schema::{ListSchemaLimits, RawList, SchemaLimits};
    fn limits() -> AppLimits {
        AppLimits {
            checked: CheckedExecutionLimits {
                execution: crate::ExecutionLimits {
                    max_instructions: 100000,
                    deadline: None,
                    cancellation: Default::default(),
                    max_stdout_bytes: 65536,
                    max_string_bytes: 65536,
                },
                values: crate::ValueLimits {
                    max_string_bytes: 65536,
                    max_logical_nodes: 100000,
                    max_logical_slots: 100000,
                    max_logical_string_bytes: 1000000,
                    max_depth: 32,
                    max_stored_nodes: 100000,
                    max_stored_slots: 100000,
                    max_stored_string_bytes: 10000000,
                    max_reference_copies: 100000,
                    max_work: 100000000,
                },
                max_call_depth: 64,
                max_operand_slots: 1024,
                max_frame_slots: 4096,
                max_workspace_bytes: 100000000,
                max_work: 100000000,
            },
            lists: ListPolicy {
                max_list_elements: 65537,
                max_array_request_bytes: 100000000,
                checkpoint_batch_elements: 16,
            },
            max_argv: 256,
            max_argv_bytes: 1048576,
            max_path_bytes: 4096,
            max_read_attempts: 2,
            max_preflight_calls: 2,
            max_metadata_ops: 100,
            max_read_bytes: 1048576,
            max_file_bytes: 65536,
            max_io_work: 100000000,
            max_io_request_bytes: 100000000,
            max_open_handles: 8,
            max_report_bytes: 1048576,
            max_report_chunks: 32,
            max_protected_paths: 65,
            max_terminal_bytes: 65536,
            max_source_bytes: 1048576,
            max_compile_work: 100000000,
        }
    }
    fn schema() -> Schema {
        Schema::validate_with_lists(
            &[],
            &[RawList {
                element: RawListElement::String,
            }],
            &SchemaLimits {
                max_declarations: 10,
                max_fields_per_struct: 10,
                max_variants_per_enum: 10,
                max_payloads_per_variant: 10,
                max_total_members: 100,
                max_name_bytes: 100,
                max_total_name_bytes: 1000,
                max_depth: 16,
                max_validation_work: 100000,
            },
            &ListSchemaLimits {
                max_raw_list_descriptors: 100,
                max_list_descriptors: 100,
                max_combined_type_nodes: 100,
                max_combined_type_edges: 100,
                max_combined_type_depth: 16,
                max_list_resolution_work: 100000,
            },
        )
        .unwrap()
    }
    struct NoServices;
    impl AppServices for NoServices {
        fn read_utf8(&mut self, _: &str, _: &mut AppIoContext<'_>) -> Result<ReadText, AppFailure> {
            panic!("pure text operation reached filesystem service")
        }
        fn preflight_new_utf8(
            &mut self,
            _: &str,
            _: &[String],
            _: &mut AppIoContext<'_>,
        ) -> Result<OutputPreflight, AppFailure> {
            panic!("pure text operation reached filesystem service")
        }
    }
    #[test]
    fn bounded_split_matches_utf8_delimiters_and_observes_mid_scan_cancellation() {
        for (text, separator) in [
            ("", ","),
            ("a,,b,", ","),
            ("甲😀甲😀", "😀"),
            ("aaa", "aa"),
            ("x", "long"),
        ] {
            let control = AppControl::new(None);
            let mut split = ControlledSplit::new(text, separator, &control);
            assert_eq!(
                split.by_ref().collect::<Vec<_>>(),
                text.split(separator).collect::<Vec<_>>()
            );
            assert!(split.failure.is_none());
        }
        let text = format!("α|{}", "甲".repeat(10000));
        let control = AppControl::new(None);
        let mut split = ControlledSplit::new(&text, "|", &control);
        assert_eq!(split.next(), Some("α"));
        control.cancel();
        assert_eq!(split.next(), None);
        assert_eq!(split.failure, Some(AppFailure::Cancelled));
        assert!(split.visits <= 256);
    }
    #[test]
    fn split_io_work_boundary_is_proved_before_first_output_copy() {
        for maximum in [18, 19] {
            let mut limits = limits();
            limits.max_io_work = maximum;
            let control = AppControl::new(None);
            let capabilities = AppCapabilities::new("F:\\checks".into(), vec![], None);
            let schema = schema();
            let mut values = ValueContext::new_with_lists(
                schema.clone(),
                limits.checked.values,
                limits.lists,
                &limits.checked.execution,
            )
            .unwrap();
            let mut services = NoServices;
            let mut gateway = Gateway {
                schema,
                context: AppIoContext {
                    limits: &limits,
                    control: &control,
                    capabilities: &capabilities,
                    usage: IoUsage::empty(),
                },
                services: &mut services,
            };
            let text = values.string("a,b").unwrap();
            let sep = values.string(",").unwrap();
            let before = values.usage();
            let result = gateway.call(SystemOperation::StringSplit, &[text, sep], &mut values);
            if maximum == 19 {
                assert!(result.is_ok());
                assert_eq!(gateway.context.usage.work, 19);
            } else {
                assert!(matches!(result, Err(AppFailure::Limit("io_work"))));
                let after = values.usage();
                assert_eq!(after.stored_nodes, before.stored_nodes);
                assert_eq!(after.stored_slots, before.stored_slots);
                assert_eq!(after.stored_string_bytes, before.stored_string_bytes);
                assert_eq!(after.reference_copies, before.reference_copies);
                assert_eq!(gateway.context.usage.request_bytes, 0);
            }
        }
    }
    #[test]
    fn text_operations_preserve_scalars_empty_segments_and_utf8_bytes() {
        let limits = limits();
        let control = AppControl::new(None);
        let capabilities = AppCapabilities::new("F:\\checks".into(), vec![], None);
        let schema = schema();
        let mut values = ValueContext::new_with_lists(
            schema.clone(),
            limits.checked.values,
            limits.lists,
            &limits.checked.execution,
        )
        .unwrap();
        let mut services = NoServices;
        let mut gateway = Gateway {
            schema,
            context: AppIoContext {
                limits: &limits,
                control: &control,
                capabilities: &capabilities,
                usage: IoUsage::empty(),
            },
            services: &mut services,
        };
        let text = values.string("é🧠z").unwrap();
        let bytes = gateway
            .call(
                SystemOperation::StringUtf8Length,
                &[text.clone()],
                &mut values,
            )
            .unwrap();
        assert_eq!(values.as_int(&bytes).unwrap(), 7);
        let start = values.integer(1).unwrap();
        let end = values.integer(2).unwrap();
        let part = gateway
            .call(
                SystemOperation::StringSlice,
                &[text, start, end],
                &mut values,
            )
            .unwrap();
        assert_eq!(values.as_string(&part).unwrap(), "🧠");
        let text = values.string("a\n\nb\n").unwrap();
        let sep = values.string("\n").unwrap();
        let split = gateway
            .call(SystemOperation::StringSplit, &[text, sep], &mut values)
            .unwrap();
        assert_eq!(values.list_length(&split).unwrap(), 4);
        let empty = values.list_get(&split, 3).unwrap();
        assert_eq!(values.as_string(&empty).unwrap(), "");
    }
    #[test]
    fn split_preflights_entire_storage_before_first_output_string_copy() {
        let mut limits = limits();
        limits.checked.values.max_stored_nodes = 4;
        let control = AppControl::new(None);
        let capabilities = AppCapabilities::new("F:\\checks".into(), vec![], None);
        let schema = schema();
        let mut values = ValueContext::new_with_lists(
            schema.clone(),
            limits.checked.values,
            limits.lists,
            &limits.checked.execution,
        )
        .unwrap();
        let mut services = NoServices;
        let mut gateway = Gateway {
            schema,
            context: AppIoContext {
                limits: &limits,
                control: &control,
                capabilities: &capabilities,
                usage: IoUsage::empty(),
            },
            services: &mut services,
        };
        let text = values.string("a,b,c").unwrap();
        let sep = values.string(",").unwrap();
        let before = values.usage();
        assert!(matches!(
            gateway.call(SystemOperation::StringSplit, &[text, sep], &mut values),
            Err(AppFailure::Value(ValueError::LimitExceeded { .. }))
        ));
        let after = values.usage();
        assert_eq!(after.stored_nodes, before.stored_nodes);
        assert_eq!(after.stored_slots, before.stored_slots);
        assert_eq!(after.stored_string_bytes, before.stored_string_bytes);
        assert_eq!(after.reference_copies, before.reference_copies);
    }
    #[test]
    fn io_failures_do_not_reset_attempt_and_capacity_budgets() {
        let limits = limits();
        let control = AppControl::new(None);
        let capabilities = AppCapabilities::new("F:\\checks".into(), vec![], None);
        let mut context = AppIoContext {
            limits: &limits,
            control: &control,
            capabilities: &capabilities,
            usage: IoUsage::empty(),
        };
        context.read_attempt().unwrap();
        context.read_attempt().unwrap();
        assert_eq!(
            context.read_attempt(),
            Err(AppFailure::Limit("read_attempts"))
        );
        assert_eq!(context.usage.read_attempts, 2);
        context.reserve_bytes(50).unwrap();
        assert_eq!(
            context.reserve_bytes(100000001),
            Err(AppFailure::Limit("io_request_bytes"))
        );
        assert_eq!(context.usage.request_bytes, 50);
        control.cancel();
        assert_eq!(context.preflight_attempt(), Err(AppFailure::Cancelled));
    }
}
