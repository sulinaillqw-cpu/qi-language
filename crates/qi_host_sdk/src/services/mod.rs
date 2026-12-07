//! Explicit host calls. Applications decide which values are injected into Qi.
pub mod application;
pub mod clock;
pub mod files;
pub mod http;
pub mod json;
pub mod sqlite;

use crate::limits::{checkpoint, OperationLimits};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub code: String,
    pub message: String,
    pub path: Option<PathBuf>,
    /// Successful bytes before a file write failed or was cancelled.
    pub bytes_written: usize,
}
impl ServiceError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            path: None,
            bytes_written: 0,
        }
    }
    pub(crate) fn at(mut self, path: &std::path::Path) -> Self {
        self.path = Some(path.to_owned());
        self
    }
}
impl std::fmt::Display for ServiceError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{} {}", self.code, self.message)
    }
}
impl std::error::Error for ServiceError {}

#[derive(Debug, Clone)]
pub struct ServiceLimits {
    pub max_bytes: usize,
    pub max_json_nodes: usize,
    pub max_json_depth: usize,
    pub max_sql_rows: usize,
    pub max_sql_cells: usize,
    pub max_sql_work: u64,
}
impl Default for ServiceLimits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
            max_json_nodes: 100_000,
            max_json_depth: 64,
            max_sql_rows: 10_000,
            max_sql_cells: 100_000,
            max_sql_work: 10_000_000,
        }
    }
}
pub(crate) fn check(control: &OperationLimits) -> Result<(), ServiceError> {
    checkpoint(control).map_err(|error| {
        ServiceError::new(
            if error == lyi_vm::ValueError::Cancelled {
                "Cancelled"
            } else {
                "DeadlineExceeded"
            },
            error.to_string(),
        )
    })
}
