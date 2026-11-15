#![forbid(unsafe_code)]
//! Checked Qi embedding and explicitly invoked host services.
pub mod limits;
pub mod program;
pub mod services;
pub mod values;

pub use limits::{Measured, OperationLimits, OperationUsage, Stage};
pub use lyi_hir::Type;
pub use lyi_vm::{CancellationToken, CheckedValue, ValueContext, ValueError};
pub use program::{BoundFunction, HostError, HostErrorKind, Program, SourceLocation};
