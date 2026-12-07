//! Generic, explicitly authorized application host. Product behavior is Qi source.
pub mod artifact;
pub mod local_io;
#[cfg(all(test, windows))]
mod publication_races;
#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

use lyi_bytecode::{
    lower_application_for_preparation_controlled, prepare_application_controlled,
    PreparationLimits, TypedLoweringOptions, VerifiedProgram,
};
use lyi_diagnostics::{SourceMap, Span};
use lyi_vm::application::{
    run_application, AppCapabilities, AppControl, AppFailure, AppLimits, AppResult, AppRunOptions,
    PublicationState,
};
use lyi_vm::{CheckedExecutionLimits, ExecutionLimits, ListPolicy, ValueLimits};
use qi_frontend::{CompileAbort, CompileControl, ControlledCompileError, QiSourceFile};
use std::{
    cell::Cell,
    ffi::OsString,
    fmt,
    time::{Duration, Instant},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchConfig {
    pub base: String,
    pub read_files: Vec<String>,
    pub new_utf8: Option<String>,
    pub argv: Vec<String>,
}

/// Host program selection is independent of the application's file grants.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    pub config: LaunchConfig,
    pub artifact: Option<String>,
}

/// Downward-only host policy. The original launch structs remain source compatible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExecutionPolicy {
    pub max_instructions: u64,
    pub deadline_ms: u64,
}
impl Default for ExecutionPolicy {
    fn default() -> Self {
        Self {
            max_instructions: 100_000_000,
            deadline_ms: 30_000,
        }
    }
}
impl ExecutionPolicy {
    pub fn start(self) -> (AppLimits, AppControl) {
        let mut limits = development_limits();
        limits.checked.execution.max_instructions = self.max_instructions.min(100_000_000);
        let control = AppControl::new(Some(
            Instant::now() + Duration::from_millis(self.deadline_ms.min(30_000)),
        ));
        (limits, control)
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlledLaunchCommand {
    pub command: LaunchCommand,
    pub policy: ExecutionPolicy,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnerPhase {
    Load,
    Compile,
    Run,
    Publish,
}

/// Only the embedded text may produce trusted source line/column positions.
/// Artifact metadata is a declaration, never authority to read another file.
pub enum FailureSources<'a> {
    Embedded(&'a str),
    ArtifactDeclared(&'a lyi_build::ArtifactMetadata),
    Unavailable,
}

#[derive(Debug)]
pub enum RunnerError {
    Arguments(&'static str),
    Compile(String),
    Artifact(String),
    Application(AppFailure),
    Output(lyi_vm::application::OutputError),
    UnsupportedPlatform,
    Terminal {
        publication: PublicationState,
        code: Option<i32>,
    },
    TerminalControl {
        publication: PublicationState,
        failure: AppFailure,
    },
    Cleanup {
        original: Box<RunnerError>,
        temporary: String,
        code: Option<i32>,
        publication: PublicationState,
        usage: local_io::LocalIoUsage,
    },
}
impl fmt::Display for RunnerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Compile(message) => f.write_str(message),
            _ => write!(f, "{self:?}"),
        }
    }
}
impl std::error::Error for RunnerError {}
impl RunnerError {
    /// Measured execution/control failures are unsuccessful application runs.
    /// Host callers should use exit_code_at to retain phase/publication context.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::Output(_) => 2,
            Self::Application(failure)
                if matches!(
                    failure,
                    AppFailure::Cancelled
                        | AppFailure::DeadlineExceeded
                        | AppFailure::Execution { .. }
                        | AppFailure::Interrupted { .. }
                ) && application_failure_status(failure, RunnerPhase::Run) == 2 =>
            {
                2
            }
            Self::Cleanup { original, .. } => original.exit_code(),
            _ => 70,
        }
    }

    /// Phase and observed publication are supplied by the host at the failure
    /// boundary. They never infer a publication fact from an error's text.
    pub fn exit_code_at(&self, phase: RunnerPhase, publication: PublicationState) -> i32 {
        if matches!(
            publication,
            PublicationState::Published | PublicationState::PublicationUnknown
        ) {
            return 70;
        }
        match self {
            Self::Application(failure) => application_failure_status(failure, phase),
            Self::Cleanup {
                original,
                publication,
                ..
            } => original.exit_code_at(phase, *publication),
            _ => self.exit_code(),
        }
    }

    pub fn diagnostic(
        &self,
        phase: RunnerPhase,
        publication: PublicationState,
        sources: FailureSources<'_>,
    ) -> String {
        let Self::Application(failure) = self else {
            return self.to_string();
        };
        let span = match failure {
            AppFailure::Execution { span, .. } | AppFailure::Interrupted { span, .. } => *span,
            _ => None,
        };
        let mut report = format!("{self}; phase={phase:?}; publication={publication:?}");
        if let Some(span) = span {
            report.push_str(&format!("; {}", failure_location(span, sources)));
        }
        report
    }
}

fn application_failure_status(failure: &AppFailure, phase: RunnerPhase) -> i32 {
    match failure {
        AppFailure::Interrupted { cause, .. } => application_failure_status(cause, phase),
        AppFailure::Cancelled | AppFailure::DeadlineExceeded => 2,
        AppFailure::Execution { .. } if phase == RunnerPhase::Run => 2,
        AppFailure::Limit(_) | AppFailure::Value(_) | AppFailure::IoFailure(_)
            if matches!(phase, RunnerPhase::Run | RunnerPhase::Publish) =>
        {
            2
        }
        // Invalid programs, capability bindings and lifecycle invariants remain
        // host failures. Compile/load limits are not runtime application errors.
        _ => 70,
    }
}

fn failure_location(span: Span, sources: FailureSources<'_>) -> String {
    let raw = format!(
        "source_id={} byte_span={}..{}",
        span.source_id().raw(),
        span.start(),
        span.end()
    );
    match sources {
        FailureSources::Embedded(text)
            if span.source_id().raw() == 0
                && (span.end() as usize) <= text.len()
                && text.is_char_boundary(span.start() as usize)
                && text.is_char_boundary(span.end() as usize) =>
        {
            let mut map = SourceMap::new();
            map.add_source("apps/config-checker/src/main.qi", text);
            if let Some(position) = map.span_start(span) {
                return format!(
                    "embedded-source apps/config-checker/src/main.qi:{}:{} ({raw})",
                    position.line, position.column
                );
            }
            format!("embedded-source location unavailable ({raw})")
        }
        FailureSources::ArtifactDeclared(metadata) => {
            match metadata.sources.iter().find(|source| source.id == span.source_id() && span.end() <= source.utf8_bytes) {
                Some(source) => {
                    let label: String = source.path.chars().take(256).collect();
                    let truncated = if label.len() < source.path.len() { " [label truncated]" } else { "" };
                    format!("untrusted artifact-declared source {label:?}{truncated} ({raw}; source text unavailable; line/column unavailable)")
                }
                None => format!("untrusted artifact-declared location unavailable ({raw}; source text unavailable; line/column unavailable)"),
            }
        }
        _ => format!("source text unavailable ({raw}; line/column unavailable)"),
    }
}
impl From<AppFailure> for RunnerError {
    fn from(error: AppFailure) -> Self {
        Self::Application(error)
    }
}

/// Limits are applied to raw input before deduplication or capability allocation.
/// The first independent `--` is the only runner/business boundary.
pub fn parse_launch<I>(arguments: I) -> Result<LaunchConfig, RunnerError>
where
    I: IntoIterator<Item = OsString>,
{
    parse_arguments(arguments, false, false).map(|parsed| parsed.command.config)
}

/// Select the embedded application, or one explicit version eleven artifact.
/// Artifact selection is allowed only before the first `--` boundary.
pub fn parse_command<I>(arguments: I) -> Result<LaunchCommand, RunnerError>
where
    I: IntoIterator<Item = OsString>,
{
    parse_arguments(arguments, true, false).map(|parsed| parsed.command)
}

/// Official CLI controls are opt-in here; the original parsers keep rejecting
/// these flags. Raw argv is fully metered before any policy is interpreted.
pub fn parse_controlled_command<I>(arguments: I) -> Result<ControlledLaunchCommand, RunnerError>
where
    I: IntoIterator<Item = OsString>,
{
    parse_arguments(arguments, true, true)
}

fn parse_arguments<I>(
    arguments: I,
    allow_artifact: bool,
    allow_controls: bool,
) -> Result<ControlledLaunchCommand, RunnerError>
where
    I: IntoIterator<Item = OsString>,
{
    const MAX_ITEMS: usize = 256;
    const MAX_ITEM_BYTES: usize = 65_536;
    const MAX_BYTES: usize = 1_048_576;
    let mut raw = Vec::new();
    let mut total = 0usize;
    for argument in arguments {
        if raw.len() >= MAX_ITEMS {
            return Err(RunnerError::Arguments("too many raw arguments"));
        }
        let text = argument
            .into_string()
            .map_err(|_| RunnerError::Arguments("arguments must be Unicode"))?;
        total = total
            .checked_add(text.len())
            .ok_or(RunnerError::Arguments("argument size overflow"))?;
        if text.len() > MAX_ITEM_BYTES || total > MAX_BYTES {
            return Err(RunnerError::Arguments("raw argument bytes exceeded"));
        }
        raw.push(text);
    }
    let mut raw = raw.into_iter();
    let mut base: Option<String> = None;
    let mut read_files: Vec<String> = Vec::new();
    let mut new_utf8: Option<String> = None;
    let mut artifact: Option<String> = None;
    let mut max_instructions = None;
    let mut deadline_ms = None;
    while let Some(flag) = raw.next() {
        if flag == "--" {
            let base = base.ok_or(RunnerError::Arguments("--app-base is required"))?;
            // Lexical validation has no filesystem effects, including missing grants.
            local_io::validate_absolute_base(&base)
                .map_err(|_| RunnerError::Arguments("invalid absolute app base"))?;
            for path in read_files.iter().chain(new_utf8.iter()) {
                local_io::validate_capability_path(&base, path)
                    .map_err(|_| RunnerError::Arguments("invalid capability path"))?;
            }
            if let Some(path) = &artifact {
                local_io::validate_absolute_base(path)
                    .map_err(|_| RunnerError::Arguments("invalid absolute artifact path"))?;
            }
            return Ok(ControlledLaunchCommand {
                command: LaunchCommand {
                    config: LaunchConfig {
                        base,
                        read_files,
                        new_utf8,
                        argv: raw.collect(),
                    },
                    artifact,
                },
                policy: ExecutionPolicy {
                    max_instructions: max_instructions.unwrap_or(100_000_000),
                    deadline_ms: deadline_ms.unwrap_or(30_000),
                },
            });
        }
        if !matches!(
            flag.as_str(),
            "--app-base" | "--allow-read-file" | "--allow-new-utf8"
        ) && !(allow_artifact && flag == "--artifact")
            && !(allow_controls && matches!(flag.as_str(), "--max-instructions" | "--deadline-ms"))
        {
            return Err(RunnerError::Arguments("unknown runner flag"));
        }
        let value = raw
            .next()
            .filter(|value| !value.is_empty() && !value.starts_with("--"))
            .ok_or(RunnerError::Arguments(
                "runner flag requires a separate value",
            ))?;
        match flag.as_str() {
            "--app-base" if base.is_none() => base = Some(value),
            "--allow-read-file" => read_files.push(value),
            "--allow-new-utf8" if new_utf8.is_none() => new_utf8 = Some(value),
            "--artifact" if artifact.is_none() => artifact = Some(value),
            "--max-instructions" if max_instructions.is_none() => {
                max_instructions = Some(parse_policy_number(&value, 100_000_000)?)
            }
            "--deadline-ms" if deadline_ms.is_none() => {
                deadline_ms = Some(parse_policy_number(&value, 30_000)?)
            }
            _ => return Err(RunnerError::Arguments("duplicate singleton runner flag")),
        }
    }
    Err(RunnerError::Arguments("the -- boundary is required"))
}

fn parse_policy_number(value: &str, maximum: u64) -> Result<u64, RunnerError> {
    if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(RunnerError::Arguments(
            "control value must be decimal digits",
        ));
    }
    value
        .parse::<u64>()
        .ok()
        .filter(|value| *value <= maximum)
        .ok_or(RunnerError::Arguments(
            "control value exceeds development ceiling",
        ))
}

/// Finite development policy; these values are experimental ceilings, not
/// measured capacities or deployment recommendations.
pub fn development_limits() -> AppLimits {
    let mib = 1_048_576;
    AppLimits {
        checked: CheckedExecutionLimits {
            execution: ExecutionLimits {
                max_instructions: 100_000_000,
                deadline: None,
                cancellation: Default::default(),
                max_stdout_bytes: 65_536,
                max_string_bytes: 65_536,
            },
            values: ValueLimits {
                max_string_bytes: 65_536,
                max_logical_nodes: 2_000_000,
                max_logical_slots: 2_000_000,
                max_logical_string_bytes: 16 * mib,
                max_depth: 64,
                max_stored_nodes: 33_554_432,
                max_stored_slots: 20_000_000,
                max_stored_string_bytes: 512 * mib as u64,
                max_reference_copies: 100_000_000,
                max_work: 2_000_000_000,
            },
            max_call_depth: 512,
            max_operand_slots: 16_384,
            max_frame_slots: 262_144,
            max_workspace_bytes: 256 * mib as u64,
            max_work: 2_000_000_000,
        },
        lists: ListPolicy {
            max_list_elements: 262_144,
            max_array_request_bytes: 512 * mib as u64,
            checkpoint_batch_elements: 64,
        },
        max_argv: 256,
        max_argv_bytes: mib,
        max_path_bytes: 4096,
        max_read_attempts: 1024,
        max_preflight_calls: 64,
        max_metadata_ops: 100_000,
        max_read_bytes: 1_179_648,
        max_file_bytes: 65_536,
        max_io_work: 512 * mib as u64,
        max_io_request_bytes: 256 * mib as u64,
        max_open_handles: 4096,
        max_report_bytes: mib,
        max_report_chunks: 4096,
        max_protected_paths: 2048,
        max_terminal_bytes: 65_536,
        max_source_bytes: 4 * mib,
        max_compile_work: 100_000_000,
    }
}

/// Compile exactly once. Frontend source bytes are bounded before copying;
/// lowering and preparation have independent finite work/workspace policies.
/// Frontend visits, lowering and preparation share the caller's AppControl.
pub fn compile_application(
    source: &str,
    limits: &AppLimits,
    control: &AppControl,
) -> Result<VerifiedProgram, RunnerError> {
    control.checkpoint()?;
    if source.len() > limits.max_source_bytes {
        return Err(AppFailure::Limit("source_bytes").into());
    }
    struct FrontendGate<'a> {
        control: &'a AppControl,
        used: Cell<u64>,
        maximum: u64,
    }
    impl CompileControl for FrontendGate<'_> {
        fn observe(&self, work: u64) -> Result<(), CompileAbort> {
            self.control.checkpoint().map_err(|error| match error {
                AppFailure::Cancelled => CompileAbort::Cancelled,
                AppFailure::DeadlineExceeded => CompileAbort::DeadlineExceeded,
                _ => CompileAbort::ArithmeticOverflow,
            })?;
            let next = self
                .used
                .get()
                .checked_add(work)
                .ok_or(CompileAbort::ArithmeticOverflow)?;
            if next > self.maximum {
                return Err(CompileAbort::WorkExceeded);
            }
            self.used.set(next);
            Ok(())
        }
    }
    let frontend = FrontendGate {
        control,
        used: Cell::new(0),
        maximum: limits.max_compile_work,
    };
    let abort = |reason| {
        RunnerError::Application(match reason {
            CompileAbort::Cancelled => AppFailure::Cancelled,
            CompileAbort::DeadlineExceeded => AppFailure::DeadlineExceeded,
            CompileAbort::WorkExceeded => AppFailure::Limit("compile_work"),
            CompileAbort::ArithmeticOverflow => AppFailure::ArithmeticOverflow,
        })
    };
    frontend.observe(source.len() as u64).map_err(abort)?;
    let mut sources = SourceMap::new();
    let id = sources.add_source("apps/config-checker/src/main.qi", source);
    let files = [QiSourceFile {
        name: "apps/config-checker/src/main.qi".into(),
        text: source.into(),
    }];
    let hir =
        qi_frontend::analyze_application_controlled(&files, &[id], &frontend).map_err(|error| {
            match error {
                ControlledCompileError::Abort(reason) => abort(reason),
                ControlledCompileError::Diagnostics(errors) => {
                    let mut report =
                        format!("application analysis failed ({} diagnostics)", errors.len());
                    for diagnostic in errors.iter().take(4) {
                        let position = diagnostic
                            .labels()
                            .first()
                            .and_then(|label| sources.span_start(label.span()));
                        let message: String = diagnostic.message().chars().take(1024).collect();
                        if let Some(position) = position {
                            report.push_str(&format!(
                                "\n{} at apps/config-checker/src/main.qi:{}:{}: {}",
                                diagnostic.code(),
                                position.line,
                                position.column,
                                message
                            ));
                        } else {
                            report.push_str(&format!("\n{}: {}", diagnostic.code(), message));
                        }
                    }
                    RunnerError::Compile(report)
                }
            }
        })?;
    control.checkpoint()?;
    // Reserve disjoint remaining work for both stages. Their actual internal
    // meters cannot together exceed this remainder; this is a conservative
    // composition of policies, rather than an invented frontend work count.
    let remaining = limits
        .max_compile_work
        .checked_sub(frontend.used.get())
        .ok_or(AppFailure::Limit("compile_work"))?;
    let checkpoint = || control.checkpoint().is_ok();
    let bytecode = lower_application_for_preparation_controlled(
        &hir,
        &TypedLoweringOptions {
            max_functions: 4096,
            max_instructions: 1_000_000,
            max_type_slots: 262_144,
            max_text_bytes: limits.max_source_bytes.saturating_mul(4),
            max_pending_nodes: 262_144,
            max_workspace_bytes: 256 * 1_048_576,
            max_work: remaining / 2,
        },
        &checkpoint,
    )
    .map_err(|error| match control.checkpoint() {
        Err(failure) => RunnerError::Application(failure),
        Ok(()) => RunnerError::Compile(format!("application lowering failed: {error:?}")),
    })?;
    control.checkpoint()?;
    let verified = prepare_application_controlled(
        bytecode,
        &PreparationLimits {
            max_functions: 4096,
            max_instructions: 1_000_000,
            max_type_slots: 262_144,
            max_stack_depth: 16_384,
            max_pending_nodes: 262_144,
            max_input_text_bytes: limits.max_source_bytes.saturating_mul(4),
            max_saved_state_slots: 16_777_216,
            max_workspace_bytes: 256 * 1_048_576,
            max_work: remaining - remaining / 2,
        },
        &checkpoint,
    )
    .map_err(|error| match control.checkpoint() {
        Err(failure) => RunnerError::Application(failure),
        Ok(()) => RunnerError::Compile(format!("application preparation failed: {error:?}")),
    })?;
    control.checkpoint()?;
    Ok(verified)
}

pub struct RunOutcome {
    pub result: AppResult,
    /// Backend lifecycle total; overlaps result.usage.io and must not be added.
    pub local_io: local_io::LocalIoUsage,
    pub publication: PublicationState,
    pub frontend_control: &'static str,
}

pub fn execute(
    program: &VerifiedProgram,
    config: LaunchConfig,
    limits: &AppLimits,
    control: &AppControl,
) -> Result<RunOutcome, RunnerError> {
    execute_phased(program, config, limits, control, &mut RunnerPhase::Run)
}

/// Identical execution with the host's phase retained even on failure.
pub fn execute_phased(
    program: &VerifiedProgram,
    config: LaunchConfig,
    limits: &AppLimits,
    control: &AppControl,
    phase: &mut RunnerPhase,
) -> Result<RunOutcome, RunnerError> {
    *phase = RunnerPhase::Run;
    let capabilities = AppCapabilities::new(config.base, config.read_files, config.new_utf8);
    let mut services = local_io::LocalServices::new(&capabilities, limits, control)?;
    let result = run_application(
        program,
        &config.argv,
        &mut services,
        AppRunOptions {
            limits,
            control,
            capabilities: &capabilities,
        },
    )?;
    #[cfg(all(test, windows))]
    crate::publication_races::record_execution_usage(result.usage);
    *phase = RunnerPhase::Publish;
    services.publish(&result.output)?;
    Ok(RunOutcome {
        result,
        local_io: services.usage(),
        publication: control.state(),
        frontend_control: "cooperative_visits",
    })
}
