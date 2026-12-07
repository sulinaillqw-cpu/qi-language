//! Bounded SQLite statements, typed parameters and explicit transactions.
use super::{check, ServiceError, ServiceLimits};
use crate::OperationLimits;
pub use rusqlite::types::Value as SqlValue;
use rusqlite::{params_from_iter, Connection};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

pub struct Database {
    connection: Connection,
    path: Option<PathBuf>,
    recovery_required: bool,
}
#[derive(Debug)]
pub struct QueryResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<SqlValue>>,
    pub sqlite_work: u64,
}
impl Database {
    pub fn open(path: impl AsRef<Path>, control: &OperationLimits) -> Result<Self, ServiceError> {
        check(control)?;
        let connection = Connection::open(path.as_ref()).map_err(|error| {
            ServiceError::new("DatabaseOpenFailed", error.to_string()).at(path.as_ref())
        })?;
        connection
            .busy_timeout(Duration::from_millis(100))
            .map_err(database_error)?;
        Ok(Self {
            connection,
            path: Some(path.as_ref().to_owned()),
            recovery_required: false,
        })
    }
    pub fn memory(control: &OperationLimits) -> Result<Self, ServiceError> {
        check(control)?;
        Ok(Self {
            connection: Connection::open_in_memory().map_err(database_error)?,
            path: None,
            recovery_required: false,
        })
    }
    pub fn execute(
        &mut self,
        sql: &str,
        parameters: &[SqlValue],
        limits: &ServiceLimits,
        control: &OperationLimits,
    ) -> Result<usize, ServiceError> {
        self.ready()?;
        validate_input(sql, parameters, limits, control)?;
        let work = install_control(&mut self.connection, limits, control)?;
        let result = (|| {
            let mut statement = self.connection.prepare(sql).map_err(database_error)?;
            if statement.column_count() != 0 {
                return Err(ServiceError::new(
                    "ExpectedExecuteStatement",
                    "execute does not accept result-producing statements",
                ));
            }
            statement
                .execute(params_from_iter(parameters))
                .map_err(database_error)
        })();
        match result {
            Ok(changed) => {
                self.connection
                    .progress_handler(0, None::<fn() -> bool>)
                    .map_err(|error| {
                        ServiceError::new("ControlCleanupFailed", error.to_string())
                    })?;
                Ok(changed)
            }
            Err(error) => {
                finish_control(&mut self.connection, &work, limits, control)?;
                Err(error)
            }
        }
    }
    pub fn query(
        &mut self,
        sql: &str,
        parameters: &[SqlValue],
        limits: &ServiceLimits,
        control: &OperationLimits,
    ) -> Result<QueryResult, ServiceError> {
        self.ready()?;
        validate_input(sql, parameters, limits, control)?;
        let work = install_control(&mut self.connection, limits, control)?;
        let result = query(&self.connection, sql, parameters, limits, control);
        finish_control(&mut self.connection, &work, limits, control)?;
        let mut result = result?;
        result.sqlite_work = work.load(Ordering::Relaxed);
        Ok(result)
    }
    fn ready(&self) -> Result<(), ServiceError> {
        if self.recovery_required {
            return Err(ServiceError::new(
                "RecoveryRequired",
                "database requires reopening and commit reconciliation",
            ));
        }
        Ok(())
    }
    pub fn recover(&mut self, control: &OperationLimits) -> Result<(), ServiceError> {
        check(control)?;
        let path = self.path.clone().ok_or_else(|| {
            ServiceError::new(
                "RecoveryUnavailable",
                "recreate the in-memory database after an unknown transaction",
            )
        })?;
        self.recovery_required = true;
        let placeholder = Connection::open_in_memory().map_err(database_error)?;
        drop(std::mem::replace(&mut self.connection, placeholder));
        let replacement = Self::open(path, control)?;
        *self = replacement;
        Ok(())
    }
    fn rollback(&mut self) -> Result<(), ServiceError> {
        if self.connection.is_autocommit() {
            return Ok(());
        }
        self.connection.execute_batch("ROLLBACK").map_err(|error| {
            self.recovery_required = true;
            ServiceError::new("RollbackUnknown", error.to_string())
        })
    }
    /// A callback failure rolls back. An uncertain COMMIT requires recovery.
    /// Applications needing revision reconciliation can use their snapshot store.
    pub fn transaction<T>(
        &mut self,
        limits: &ServiceLimits,
        control: &OperationLimits,
        operation: impl FnOnce(&mut Database) -> Result<T, ServiceError>,
    ) -> Result<T, ServiceError> {
        self.execute("BEGIN IMMEDIATE", &[], limits, control)?;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| operation(self)));
        match result {
            Ok(Ok(value)) => {
                if let Err(error) = check(control) {
                    self.rollback()?;
                    return Err(error);
                }
                // A late cancellation cannot substitute for the actual COMMIT result.
                if let Err(error) = self.connection.execute_batch("COMMIT") {
                    if !self.connection.is_autocommit() {
                        self.rollback()?;
                        return Err(ServiceError::new(
                            "CommitFailedRolledBack",
                            error.to_string(),
                        ));
                    }
                    self.recovery_required = true;
                    return Err(ServiceError::new("CommitUnknown", error.to_string()));
                }
                Ok(value)
            }
            Ok(Err(error)) => {
                self.rollback()?;
                Err(error)
            }
            Err(panic) => {
                let _ = self.rollback();
                std::panic::resume_unwind(panic)
            }
        }
    }
}
fn validate_input(
    sql: &str,
    parameters: &[SqlValue],
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<(), ServiceError> {
    check(control)?;
    let parameter_bytes = parameters
        .iter()
        .try_fold(0usize, |total, value| total.checked_add(value_bytes(value)))
        .ok_or_else(|| ServiceError::new("ByteLimitExceeded", "SQL parameter byte overflow"))?;
    if sql.len() > limits.max_bytes
        || parameter_bytes > limits.max_bytes
        || parameters.len() > limits.max_sql_cells
    {
        return Err(ServiceError::new(
            "ByteLimitExceeded",
            "SQL input exceeds configured limits",
        ));
    }
    Ok(())
}
fn value_bytes(value: &SqlValue) -> usize {
    match value {
        SqlValue::Text(text) => text.len(),
        SqlValue::Blob(bytes) => bytes.len(),
        _ => 8,
    }
}
fn install_control(
    connection: &mut Connection,
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<Arc<AtomicU64>, ServiceError> {
    let work = Arc::new(AtomicU64::new(0));
    let count = work.clone();
    let token = control.execution.execution.cancellation.clone();
    let deadline = control.execution.execution.deadline;
    let maximum = limits.max_sql_work;
    connection
        .progress_handler(
            1000,
            Some(move || {
                let used = count
                    .fetch_add(1000, Ordering::Relaxed)
                    .saturating_add(1000);
                token.is_cancelled()
                    || deadline.is_some_and(|end| Instant::now() >= end)
                    || used > maximum
            }),
        )
        .map_err(|error| ServiceError::new("ControlInstallFailed", error.to_string()))?;
    Ok(work)
}
fn finish_control(
    connection: &mut Connection,
    work: &AtomicU64,
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<(), ServiceError> {
    connection
        .progress_handler(0, None::<fn() -> bool>)
        .map_err(|error| ServiceError::new("ControlCleanupFailed", error.to_string()))?;
    check(control)?;
    if work.load(Ordering::Relaxed) > limits.max_sql_work {
        return Err(ServiceError::new(
            "SqlWorkExceeded",
            "SQLite progress work limit exceeded",
        ));
    }
    Ok(())
}
fn query(
    connection: &Connection,
    sql: &str,
    parameters: &[SqlValue],
    limits: &ServiceLimits,
    control: &OperationLimits,
) -> Result<QueryResult, ServiceError> {
    let mut statement = connection.prepare(sql).map_err(database_error)?;
    if !statement.readonly() || statement.column_count() == 0 {
        return Err(ServiceError::new(
            "ExpectedReadQuery",
            "query requires a read-only statement that returns a result set",
        ));
    }
    if statement.column_count() > limits.max_sql_cells {
        return Err(ServiceError::new(
            "SqlCellsExceeded",
            "too many SQL columns",
        ));
    }
    let names = statement.column_names().collect::<Vec<_>>();
    let mut bytes = 0usize;
    for name in &names {
        if name.len() > limits.max_bytes.saturating_sub(bytes) {
            return Err(ServiceError::new(
                "ByteLimitExceeded",
                "SQL column names exceed byte limit",
            ));
        }
        bytes += name.len();
    }
    let columns = names.into_iter().map(str::to_owned).collect::<Vec<_>>();
    let mut cells = 0usize;
    let mut rows = Vec::new();
    let mut cursor = statement
        .query(params_from_iter(parameters))
        .map_err(database_error)?;
    while let Some(row) = cursor.next().map_err(database_error)? {
        check(control)?;
        if rows.len() >= limits.max_sql_rows
            || columns.len() > limits.max_sql_cells.saturating_sub(cells)
        {
            return Err(ServiceError::new(
                "SqlRowsExceeded",
                "SQL result exceeds row/cell limits",
            ));
        }
        let mut values = Vec::with_capacity(columns.len());
        for index in 0..columns.len() {
            let value = row.get_ref(index).map_err(database_error)?;
            let size = match value {
                rusqlite::types::ValueRef::Text(text) | rusqlite::types::ValueRef::Blob(text) => {
                    text.len()
                }
                _ => 8,
            };
            if size > limits.max_bytes.saturating_sub(bytes) {
                return Err(ServiceError::new(
                    "ByteLimitExceeded",
                    "SQL result exceeds byte limit",
                ));
            }
            bytes += size;
            values.push(row.get::<_, SqlValue>(index).map_err(database_error)?);
        }
        cells += columns.len();
        rows.push(values);
    }
    Ok(QueryResult {
        columns,
        rows,
        sqlite_work: 0,
    })
}
fn database_error(error: rusqlite::Error) -> ServiceError {
    ServiceError::new("DatabaseFailed", error.to_string())
}
