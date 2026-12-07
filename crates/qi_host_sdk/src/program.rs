//! Reusable trusted Typed compilation and checked invocation through the shared VM.
use crate::limits::{checkpoint, Measured, OperationLimits, OperationUsage, Stage};
use lyi_bytecode::{
    lower_application_for_preparation, lower_typed_program_for_preparation, prepare_application,
    prepare_program, BytecodeLoweringError, FunctionId, PreparationError, PreparationLimits,
    TypedLoweringOptions, VerifiedProgram,
};
use lyi_diagnostics::{Diagnostic, SourceMap, Span};
use lyi_hir::{schema::Schema, Type};
use lyi_vm::{
    run_checked_function_with_lists, CheckedRuntimeErrorKind, CheckedValue, ValueContext,
    ValueError,
};
use qi_frontend::QiSourceFile;
use std::{fmt, sync::Arc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLocation {
    pub source_name: String,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug)]
pub enum HostErrorKind {
    Compile(Vec<Diagnostic>),
    Lower(BytecodeLoweringError),
    Prepare(PreparationError),
    Binding(String),
    Value(ValueError),
    Runtime(CheckedRuntimeErrorKind),
    MissingReturn,
}

#[derive(Debug)]
pub struct HostError {
    pub stage: Stage,
    pub kind: HostErrorKind,
    pub location: Option<SourceLocation>,
    pub usage: OperationUsage,
}

impl HostError {
    /// Stable outcome category with the original typed failure retained in `kind`.
    pub fn category(&self) -> &'static str {
        match &self.kind {
            HostErrorKind::Value(ValueError::Cancelled)
            | HostErrorKind::Runtime(CheckedRuntimeErrorKind::Cancelled)
            | HostErrorKind::Runtime(CheckedRuntimeErrorKind::Value {
                error: ValueError::Cancelled,
            }) => "cancelled",
            HostErrorKind::Value(
                ValueError::DeadlineExceeded
                | ValueError::LimitExceeded { .. }
                | ValueError::ListElementsExceeded
                | ValueError::ArrayRequestBytesExceeded,
            )
            | HostErrorKind::Runtime(
                CheckedRuntimeErrorKind::DeadlineExceeded
                | CheckedRuntimeErrorKind::LimitExceeded { .. },
            ) => "limit_exceeded",
            HostErrorKind::Runtime(CheckedRuntimeErrorKind::Value {
                error:
                    ValueError::DeadlineExceeded
                    | ValueError::LimitExceeded { .. }
                    | ValueError::ListElementsExceeded
                    | ValueError::ArrayRequestBytesExceeded,
            }) => "limit_exceeded",
            HostErrorKind::Value(_) if self.stage == Stage::Input => "invalid_input",
            _ => "source_failure",
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "host {:?} {:?}", self.stage, self.kind)
    }
}

impl std::error::Error for HostError {}

#[derive(Debug)]
pub struct Program {
    verified: VerifiedProgram,
    sources: SourceMap,
    identity: Arc<()>,
}

#[derive(Debug, Clone)]
pub struct BoundFunction {
    function: FunctionId,
    identity: Arc<()>,
}
impl BoundFunction {
    pub fn id(&self) -> FunctionId {
        self.function
    }
}
impl Program {
    pub fn compile(name: &str, source: &str) -> Result<Self, HostError> {
        Self::compile_sources(&[QiSourceFile {
            name: name.to_owned(),
            text: source.to_owned(),
        }])
    }

    pub fn compile_sources(files: &[QiSourceFile]) -> Result<Self, HostError> {
        Self::compile_profile(files, false)
    }
    pub fn compile_application(name: &str, source: &str) -> Result<Self, HostError> {
        Self::compile_profile(
            &[QiSourceFile {
                name: name.into(),
                text: source.into(),
            }],
            true,
        )
    }
    fn compile_profile(files: &[QiSourceFile], application: bool) -> Result<Self, HostError> {
        let mut sources = SourceMap::new();
        let source_ids = files
            .iter()
            .map(|file| sources.add_source(&file.name, &file.text))
            .collect::<Vec<_>>();
        let analyze = if application {
            qi_frontend::analyze_application
        } else {
            qi_frontend::analyze
        };
        let typed = analyze(files, &source_ids).map_err(|diagnostics| {
            let span = diagnostics
                .first()
                .and_then(|diagnostic| diagnostic.labels().first())
                .map(|label| label.span());
            make_error(
                &sources,
                Stage::Compile,
                HostErrorKind::Compile(diagnostics),
                span,
                OperationUsage::default(),
            )
        })?;
        let lower = if application {
            lower_application_for_preparation
        } else {
            lower_typed_program_for_preparation
        };
        let bytecode = lower(
            &typed,
            &TypedLoweringOptions {
                max_functions: 4096,
                max_instructions: 100_000,
                max_type_slots: 100_000,
                max_text_bytes: 1_048_576,
                max_pending_nodes: 100_000,
                max_workspace_bytes: 67_108_864,
                max_work: 10_000_000,
            },
        )
        .map_err(|error| {
            let span = match &error {
                BytecodeLoweringError::Typed { span, .. } => *span,
                _ => None,
            };
            make_error(
                &sources,
                Stage::Lower,
                HostErrorKind::Lower(error),
                span,
                OperationUsage::default(),
            )
        })?;
        let prepare = if application {
            prepare_application
        } else {
            prepare_program
        };
        let verified = prepare(
            bytecode,
            &PreparationLimits {
                max_functions: 4096,
                max_instructions: 100_000,
                max_type_slots: 100_000,
                max_stack_depth: 4096,
                max_pending_nodes: 100_000,
                max_input_text_bytes: 1_048_576,
                max_saved_state_slots: 1_000_000,
                max_workspace_bytes: 67_108_864,
                max_work: 10_000_000,
            },
        )
        .map_err(|error| {
            make_error(
                &sources,
                Stage::Prepare,
                HostErrorKind::Prepare(error),
                error.span,
                OperationUsage::default(),
            )
        })?;

        Ok(Self {
            verified,
            sources,
            identity: Arc::new(()),
        })
    }
    pub fn schema(&self) -> Option<&Schema> {
        self.verified.program().schema()
    }
    pub fn source_map(&self) -> &SourceMap {
        &self.sources
    }
    pub fn verified(&self) -> &VerifiedProgram {
        &self.verified
    }
    pub fn run_application(
        &self,
        arguments: &[String],
        services: &mut dyn lyi_vm::application::AppServices,
        options: lyi_vm::application::AppRunOptions<'_>,
    ) -> Result<lyi_vm::application::AppResult, lyi_vm::application::AppFailure> {
        lyi_vm::application::run_application(&self.verified, arguments, services, options)
    }
    pub fn binding_error(&self, message: impl Into<String>) -> HostError {
        make_error(
            &self.sources,
            Stage::Bind,
            HostErrorKind::Binding(message.into()),
            None,
            OperationUsage::default(),
        )
    }
    pub fn bind_function(
        &self,
        name: &str,
        parameters: &[Type],
        result: &Type,
    ) -> Result<BoundFunction, HostError> {
        let program = self.verified.program();
        let function = program
            .by_name(name)
            .ok_or_else(|| self.binding_error(format!("missing function {name}")))?;
        let signature = program
            .signatures()
            .and_then(|signatures| signatures.get(function.index()))
            .ok_or_else(|| self.binding_error(format!("missing signature {name}")))?;
        if signature.parameter_types != parameters || &signature.return_type != result {
            return Err(self.binding_error(format!("signature mismatch for {name}")));
        }
        Ok(BoundFunction {
            function,
            identity: self.identity.clone(),
        })
    }

    /// Namespace aliases are resolved by the caller to their logical owner.
    /// Root main/app_main entries retain their frontend-provided short name.
    pub fn bind_module_function(
        &self,
        namespace: &str,
        name: &str,
        parameters: &[Type],
        result: &Type,
    ) -> Result<BoundFunction, HostError> {
        self.bind_function(&format!("{namespace}.{name}"), parameters, result)
    }
    fn context(&self, limits: &OperationLimits) -> Result<ValueContext, ValueError> {
        checkpoint(limits)?;
        match self.schema() {
            Some(schema) => ValueContext::new_with_lists(
                schema.clone(),
                limits.execution.values,
                limits.lists,
                &limits.execution.execution,
            ),
            None => Ok(ValueContext::scalar_only(limits.execution.values)),
        }
    }

    pub fn invoke<T>(
        &self,
        function: &BoundFunction,
        limits: &OperationLimits,
        encode: impl FnOnce(&mut ValueContext) -> Result<Vec<CheckedValue>, ValueError>,
        decode: impl FnOnce(&mut ValueContext, &CheckedValue) -> Result<T, ValueError>,
    ) -> Result<Measured<T>, HostError> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let mut usage = OperationUsage::default();
        let value_error = |stage, error, usage| {
            make_error(
                &self.sources,
                stage,
                HostErrorKind::Value(error),
                None,
                usage,
            )
        };
        let mut input = self
            .context(limits)
            .map_err(|error| value_error(Stage::Input, error, usage.clone()))?;
        let arguments = encode(&mut input).and_then(|arguments| {
            checkpoint(limits)?;
            Ok(arguments)
        });
        usage.input_values = Some(input.usage());
        usage.input_lists = Some(input.list_usage());
        let arguments =
            arguments.map_err(|error| value_error(Stage::Input, error, usage.clone()))?;
        drop(input);
        let result = run_checked_function_with_lists(
            &self.verified,
            function.function,
            &arguments,
            &limits.execution,
            &limits.lists,
        );
        let execution = match result {
            Ok(result) => {
                usage.execution = Some(result.execution.execution_usage);
                usage.runtime_values = Some(result.execution.value_usage);
                usage.runtime_lists = Some(result.list_usage);
                result.execution
            }
            Err(failure) => {
                usage.execution = Some(failure.error.execution_usage);
                usage.runtime_values = Some(failure.error.value_usage);
                usage.runtime_lists = Some(failure.list_usage);
                return Err(make_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(failure.error.kind),
                    failure.error.span,
                    usage,
                ));
            }
        };
        let value = execution.return_value.ok_or_else(|| {
            make_error(
                &self.sources,
                Stage::Output,
                HostErrorKind::MissingReturn,
                None,
                usage.clone(),
            )
        })?;
        let mut output = self
            .context(limits)
            .map_err(|error| value_error(Stage::Output, error, usage.clone()))?;
        let decoded = decode(&mut output, &value).and_then(|decoded| {
            checkpoint(limits)?;
            Ok(decoded)
        });
        usage.output_values = Some(output.usage());
        usage.output_lists = Some(output.list_usage());
        Ok(Measured {
            value: decoded.map_err(|error| value_error(Stage::Output, error, usage.clone()))?,
            usage,
        })
    }
}
fn make_error(
    sources: &SourceMap,
    stage: Stage,
    kind: HostErrorKind,
    span: Option<Span>,
    usage: OperationUsage,
) -> HostError {
    let location = span.and_then(|span| {
        let source = sources.source(span.source_id())?;
        let position = sources.span_start(span)?;
        Some(SourceLocation {
            source_name: source.name().to_owned(),
            line: position.line,
            column: position.column,
        })
    });
    HostError {
        stage,
        kind,
        location,
        usage,
    }
}
