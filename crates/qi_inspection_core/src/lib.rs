#![forbid(unsafe_code)]
//! Shared P0 host for the embedded inspection-record Qi business program.

pub mod codec;
pub mod dto;
pub mod engine;
pub mod limits;
pub mod migration;
pub mod session;
pub mod store;
mod values;

pub use engine::{ApplyOutcome, Engine, EngineState, HostError, HostErrorKind, SourceLocation};
pub use limits::{Measured, OperationLimits, OperationUsage, Stage};
pub use lyi_vm::CancellationToken;

pub const BUSINESS_SOURCE: &str = include_str!("../../../apps/inspection-records/src/main.qi");
pub const SOURCE_NAME: &str = "apps/inspection-records/src/main.qi";
