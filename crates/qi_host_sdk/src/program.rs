//! Reusable trusted Typed compilation and checked invocation through the shared VM.
use crate::limits::{checkpoint, Measured, OperationLimits, OperationUsage, Stage};
use crate::pod::{decode_pod_return, encode_pod_args, layout_for_function, PodError, PodFunctionLayout};
use crate::wire::{decode_bin_args, encode_bin_ok_response, WireError};
use crate::schema_json::{decode_value, describe_type, encode_value, JsonSchemaError};
use crate::services::{json as bounded_json, ServiceError, ServiceLimits};
use crate::stdlib::{attach_qi_std, StdAttachmentMode};
use lyi_build::{
    decode_artifact, encode_latest_artifact, encode_v16_artifact, ArtifactMemberSpans,
    ArtifactMetadata, ArtifactSource, ArtifactTypeSpans, CodecAbort, CodecControl, CodecError,
    CodecLimits, CodecOptions, DecodedProgram,
};
use lyi_bytecode::{
    lower_application_for_preparation, lower_typed_program_for_preparation, prepare_application,
    prepare_program,
    schema::{ListSchemaLimits, Schema, SchemaLimits},
    BytecodeLoweringError, FunctionId, PreparationError, PreparationLimits, TypedLoweringOptions,
    VerifiedProgram,
};
use lyi_diagnostics::{Diagnostic, SourceId, SourceMap, Span};
use lyi_hir::{schema::RawDeclKind, Type};
use lyi_vm::{
    run_checked_function_with_lists, run_checked_function_with_observer, CheckedRuntimeErrorKind,
    CheckedValue, ExecutionObserver, ValueContext, ValueError,
};
use qi_frontend::QiSourceFile;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fmt, sync::Arc, time::Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceLocation {
    pub source_name: String,
    pub line: usize,
    pub column: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StackFrameLocation {
    pub function: String,
    pub pc: usize,
    pub location: Option<SourceLocation>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct StageTimingsUs {
    pub input_us: u64,
    pub run_us: u64,
    pub output_us: u64,
    pub total_us: u64,
}

#[derive(Debug)]
pub struct MeasuredInvocation<T> {
    pub value: T,
    pub stdout: String,
    pub usage: OperationUsage,
    pub timings: StageTimingsUs,
}

#[derive(Debug)]
pub struct MeasuredPodInvocation {
    pub bytes_written: usize,
    pub stdout: String,
    pub usage: OperationUsage,
    pub timings: StageTimingsUs,
}

#[derive(Debug)]
pub enum HostErrorKind {
    Compile(Vec<Diagnostic>),
    Lower(BytecodeLoweringError),
    Prepare(PreparationError),
    Artifact(CodecError),
    Binding(String),
    Value(ValueError),
    Runtime(CheckedRuntimeErrorKind),
    SchemaCodec(String),
    Pod(PodError),
    Wire(WireError),
    Service(ServiceError),
    MissingReturn,
}

#[derive(Debug)]
pub struct HostError {
    pub stage: Stage,
    pub kind: HostErrorKind,
    pub location: Option<SourceLocation>,
    pub backtrace: Vec<StackFrameLocation>,
    pub usage: OperationUsage,
}

impl HostError {
    /// Stable outcome category with the original typed failure retained in `kind`.
    pub fn category(&self) -> &'static str {
        match &self.kind {
            HostErrorKind::Value(ValueError::Cancelled)
            | HostErrorKind::Pod(PodError::Value(ValueError::Cancelled))
            | HostErrorKind::Wire(WireError::Value(ValueError::Cancelled))
            | HostErrorKind::Runtime(CheckedRuntimeErrorKind::Cancelled)
            | HostErrorKind::Runtime(CheckedRuntimeErrorKind::Value {
                error: ValueError::Cancelled,
            }) => "cancelled",
            HostErrorKind::Service(service) if service.code == "Cancelled" => "cancelled",
            HostErrorKind::Value(
                ValueError::DeadlineExceeded
                | ValueError::LimitExceeded { .. }
                | ValueError::ListElementsExceeded
                | ValueError::ArrayRequestBytesExceeded,
            )
            | HostErrorKind::Pod(PodError::Value(
                ValueError::DeadlineExceeded
                | ValueError::LimitExceeded { .. }
                | ValueError::ListElementsExceeded
                | ValueError::ArrayRequestBytesExceeded,
            ))
            | HostErrorKind::Wire(WireError::Value(
                ValueError::DeadlineExceeded
                | ValueError::LimitExceeded { .. }
                | ValueError::ListElementsExceeded
                | ValueError::ArrayRequestBytesExceeded,
            ))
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
            HostErrorKind::Service(service) if service.code.ends_with("Exceeded") => {
                "limit_exceeded"
            }
            HostErrorKind::Value(_)
            | HostErrorKind::SchemaCodec(_)
            | HostErrorKind::Pod(_)
            | HostErrorKind::Wire(_)
            | HostErrorKind::Service(_)
                if self.stage == Stage::Input =>
            {
                "invalid_input"
            }
            _ => "source_failure",
        }
    }

    pub fn code(&self) -> String {
        match &self.kind {
            HostErrorKind::Compile(diags) => diags
                .first()
                .map(|d| d.code().to_owned())
                .unwrap_or_else(|| "QI_COMPILE".into()),
            HostErrorKind::Lower(_) => "LYI_LOWER".into(),
            HostErrorKind::Prepare(_) => "LYI_PREPARE".into(),
            HostErrorKind::Artifact(_) => "LYI_ARTIFACT".into(),
            HostErrorKind::Binding(_) => "QI_BIND".into(),
            HostErrorKind::Value(err) => format!("{err:?}"),
            HostErrorKind::Runtime(err) => format!("{err:?}"),
            HostErrorKind::SchemaCodec(_) => "QI_SCHEMA_CODEC".into(),
            HostErrorKind::Pod(_) => "QI_POD_CODEC".into(),
            HostErrorKind::Wire(_) => "QI_BIN_WIRE".into(),
            HostErrorKind::Service(err) => err.code.clone(),
            HostErrorKind::MissingReturn => "QI_MISSING_RETURN".into(),
        }
    }

    pub fn describe(&self, sources: Option<&SourceMap>) -> String {
        match &self.kind {
            HostErrorKind::Compile(diags) => {
                if let Some(map) = sources {
                    diags
                        .iter()
                        .map(|d| d.render(map))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    diags
                        .iter()
                        .map(|d| format!("{}: {}", d.code(), d.message()))
                        .collect::<Vec<_>>()
                        .join("\n")
                }
            }
            HostErrorKind::Lower(err) => err.to_string(),
            HostErrorKind::Prepare(err) => err.to_string(),
            HostErrorKind::Artifact(err) => err.to_string(),
            HostErrorKind::Binding(msg) | HostErrorKind::SchemaCodec(msg) => msg.clone(),
            HostErrorKind::Value(err) => err.to_string(),
            HostErrorKind::Runtime(err) => format!("{err:?}"),
            HostErrorKind::Pod(err) => err.to_string(),
            HostErrorKind::Wire(err) => err.to_string(),
            HostErrorKind::Service(err) => err.to_string(),
            HostErrorKind::MissingReturn => "function did not return a value".into(),
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "host {:?} {:?}", self.stage, self.kind)
    }
}

impl std::error::Error for HostError {}

pub fn usage_to_json(usage: &OperationUsage, timings: Option<&StageTimingsUs>) -> Value {
    let val = |v: Option<lyi_vm::ValueUsage>| {
        v.map(|v| {
            json!({
                "stored_nodes": v.stored_nodes,
                "stored_slots": v.stored_slots,
                "stored_string_bytes": v.stored_string_bytes,
                "reference_copies": v.reference_copies,
                "work": v.work,
            })
        })
    };
    let list = |l: Option<lyi_vm::ListUsage>| {
        l.map(|l| {
            json!({
                "array_request_bytes": l.array_request_bytes,
                "checkpoints": l.checkpoints,
            })
        })
    };
    let exec = usage.execution.map(|e| {
        json!({
            "instructions": e.instructions,
            "work": e.work,
            "workspace_bytes": e.workspace_bytes,
            "peak_operand_slots": e.peak_operand_slots,
            "peak_frames": e.peak_frames,
            "peak_frame_slots": e.peak_frame_slots,
            "stdout_bytes": e.stdout_bytes,
        })
    });
    json!({
        "input_values": val(usage.input_values),
        "input_lists": list(usage.input_lists),
        "execution": exec,
        "runtime_values": val(usage.runtime_values),
        "runtime_lists": list(usage.runtime_lists),
        "output_values": val(usage.output_values),
        "output_lists": list(usage.output_lists),
        "timings_us": timings,
    })
}

#[derive(Debug)]
pub struct Program {
    verified: VerifiedProgram,
    sources: SourceMap,
    sha256: String,
    jit_key: Option<[u8; 32]>,
    identity: Arc<()>,
}

#[derive(Debug, Clone)]
pub struct BoundFunction {
    function: FunctionId,
    identity: Arc<()>,
    pod_layout: Option<Arc<PodFunctionLayout>>,
}
impl BoundFunction {
    pub fn id(&self) -> FunctionId {
        self.function
    }

    pub(crate) fn cached_pod_layout(&self) -> Option<&Arc<PodFunctionLayout>> {
        self.pod_layout.as_ref()
    }
}

fn parse_sha256_key(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16)? as u8;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)? as u8;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

struct ContinueCodec;
impl CodecControl for ContinueCodec {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}

fn default_codec_limits() -> CodecLimits {
    CodecLimits {
        max_file_bytes: 32 * 1_048_576,
        max_sources: 4096,
        max_source_path_bytes: 4096,
        max_declared_source_bytes: 16 * 1_048_576,
        max_one_text_bytes: 1_048_576,
        max_text_bytes: 16 * 1_048_576,
        max_named_types: 4096,
        max_list_types: 4096,
        max_members: 100_000,
        max_functions: 4096,
        max_parameters: 100_000,
        max_locals: 100_000,
        max_instructions: 100_000,
        max_workspace_bytes: 268_435_456,
        max_work: 100_000_000,
        max_legacy_cells: 100_000,
        checkpoint_bytes: 4096,
    }
}

fn default_schema_limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 4096,
        max_fields_per_struct: 4096,
        max_variants_per_enum: 4096,
        max_payloads_per_variant: 4096,
        max_total_members: 100_000,
        max_name_bytes: 4096,
        max_total_name_bytes: 1_048_576,
        max_depth: 64,
        max_validation_work: 10_000_000,
    }
}

fn default_list_schema_limits() -> ListSchemaLimits {
    ListSchemaLimits {
        max_raw_list_descriptors: 4096,
        max_list_descriptors: 4096,
        max_combined_type_nodes: 8192,
        max_combined_type_edges: 100_000,
        max_combined_type_depth: 64,
        max_list_resolution_work: 10_000_000,
    }
}

fn default_preparation_limits() -> PreparationLimits {
    PreparationLimits {
        max_functions: 4096,
        max_instructions: 100_000,
        max_type_slots: 100_000,
        max_stack_depth: 4096,
        max_pending_nodes: 100_000,
        max_input_text_bytes: 16 * 1_048_576,
        max_saved_state_slots: 4_000_000,
        max_workspace_bytes: 268_435_456,
        max_work: 100_000_000,
    }
}

impl Program {
    #[inline]
    fn jit_cache_key(&self) -> Option<[u8; 32]> {
        self.jit_key
    }

    pub fn compile(name: &str, source: &str) -> Result<Self, HostError> {
        Self::compile_sources(&[QiSourceFile {
            name: name.to_owned(),
            text: source.to_owned(),
        }])
    }

    pub fn compile_sources(files: &[QiSourceFile]) -> Result<Self, HostError> {
        Self::compile_profile(files, false)
    }

    pub fn compile_with_std(
        files: &[QiSourceFile],
        std_mode: StdAttachmentMode,
    ) -> Result<Self, HostError> {
        let augmented = attach_qi_std(files, std_mode);
        Self::compile_profile(&augmented, false)
    }

    /// Compiles with `qi_std` attached in `.lybc v16` compatibility mode (lowers `String`
    /// Auto-AC chains via v16 `PatternExecNative` instead of v17 Section 5 `.rodata_tbl`
    /// so Jin v36.5 `lybc_load_bytes` consumes the resulting artifact directly).
    pub fn compile_with_std_v16_compat(
        files: &[QiSourceFile],
        std_mode: StdAttachmentMode,
    ) -> Result<Self, HostError> {
        let augmented = attach_qi_std(files, std_mode);
        Self::compile_profile_compat(&augmented, false, false)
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

    /// Serializes this verified typed program into a portable `.lybc` artifact
    /// ready for Ed25519 signing and zero-compile production hot-swap.
    pub fn to_artifact_bytes(&self) -> Result<Vec<u8>, HostError> {
        self.encode_artifact_version(false)
    }

    /// Serializes this verified typed program as a 4-section `.lybc v16` artifact
    /// compatible with Jin v36.5 `lybc_load_bytes` (requires no v17 `BytesView`/`.rodata_tbl`).
    pub fn to_v16_artifact_bytes(&self) -> Result<Vec<u8>, HostError> {
        self.encode_artifact_version(true)
    }

    fn encode_artifact_version(&self, force_v16: bool) -> Result<Vec<u8>, HostError> {
        let codec_limits = default_codec_limits();
        let schema_limits = default_schema_limits();
        let list_limits = default_list_schema_limits();
        let prep_limits = default_preparation_limits();
        let control = ContinueCodec;
        let options = CodecOptions {
            limits: &codec_limits,
            schema: &schema_limits,
            lists: &list_limits,
            preparation: &prep_limits,
            control: &control,
        };
        let unknown = Span::empty(SourceId::new(u32::MAX), 0);
        let types = self
            .verified
            .program()
            .schema()
            .map(|schema| {
                (0..schema.declaration_count())
                    .map(|index| {
                        let (_, declaration) = schema
                            .declaration_at(index)
                            .expect("validated schema declaration");
                        let members = match &declaration.kind {
                            RawDeclKind::Struct(fields) => fields
                                .iter()
                                .map(|_| ArtifactMemberSpans {
                                    span: unknown,
                                    payloads: Vec::new(),
                                })
                                .collect(),
                            RawDeclKind::Enum(variants) => variants
                                .iter()
                                .map(|variant| ArtifactMemberSpans {
                                    span: unknown,
                                    payloads: vec![unknown; variant.payloads.len()],
                                })
                                .collect(),
                            RawDeclKind::Function { .. } => Vec::new(),
                        };
                        ArtifactTypeSpans {
                            declaration: unknown,
                            members,
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let sources = (0..self.sources.len())
            .map(|index| {
                let id = SourceId::new(index as u32);
                let source = self.sources.source(id).expect("registered source");
                ArtifactSource {
                    id,
                    path: source.name().to_owned(),
                    utf8_bytes: source.len_bytes() as u32,
                }
            })
            .collect();
        let metadata = ArtifactMetadata { sources, types };
        let encoded = if force_v16 {
            encode_v16_artifact(&self.verified, &metadata, &options)
        } else {
            encode_latest_artifact(&self.verified, &metadata, &options)
        };
        encoded.map_err(|error| {
            make_error(
                &self.sources,
                Stage::Prepare,
                HostErrorKind::Artifact(error),
                None,
                OperationUsage::default(),
            )
        })
    }

    /// Decodes and verifies a precompiled `.lybc` (v11-v14 typed) rule cartridge.
    pub fn from_artifact_bytes(bytes: &[u8]) -> Result<Self, HostError> {
        let codec_limits = default_codec_limits();
        let schema_limits = default_schema_limits();
        let list_limits = default_list_schema_limits();
        let prep_limits = default_preparation_limits();
        let control = ContinueCodec;
        let options = CodecOptions {
            limits: &codec_limits,
            schema: &schema_limits,
            lists: &list_limits,
            preparation: &prep_limits,
            control: &control,
        };
        let empty = SourceMap::new();
        let decoded = decode_artifact(bytes, &options).map_err(|error| {
            make_error(
                &empty,
                Stage::Prepare,
                HostErrorKind::Artifact(error),
                None,
                OperationUsage::default(),
            )
        })?;
        let verified = match decoded.program {
            DecodedProgram::Typed(verified) => verified,
            DecodedProgram::Legacy(_) | DecodedProgram::Application(_) => {
                return Err(make_error(
                    &empty,
                    Stage::Prepare,
                    HostErrorKind::Binding(
                        "artifact must be a Typed rule cartridge (build with `qi build`)".into(),
                    ),
                    None,
                    OperationUsage::default(),
                ));
            }
        };
        let mut sources = SourceMap::new();
        for src in &decoded.metadata.sources {
            sources.add_source(&src.path, "");
        }
        let sha256 = sha256_hex(bytes);
        let jit_key = parse_sha256_key(&sha256);
        Ok(Self {
            verified,
            sources,
            sha256,
            jit_key,
            identity: Arc::new(()),
        })
    }

    /// Builds an executable `Program` directly from an already type-checked
    /// `TypedProgram`, avoiding duplicate frontend parsing/analysis when a caller
    /// (such as `qi audit`) already performed static analysis.
    pub fn from_typed_program(
        typed: &lyi_hir::TypedProgram,
        sources: SourceMap,
        sha256: String,
    ) -> Result<Self, HostError> {
        Self::lower_and_prepare(typed, sources, sha256, false)
    }

    fn compile_profile(files: &[QiSourceFile], application: bool) -> Result<Self, HostError> {
        Self::compile_profile_compat(files, application, true)
    }

    fn compile_profile_compat(
        files: &[QiSourceFile],
        application: bool,
        emit_rodata_ac: bool,
    ) -> Result<Self, HostError> {
        let mut sources = SourceMap::new();
        let mut hasher = Sha256::new();
        let source_ids = files
            .iter()
            .map(|file| {
                hasher.update(&(file.name.len() as u32).to_le_bytes());
                hasher.update(file.name.as_bytes());
                hasher.update(&(file.text.len() as u64).to_le_bytes());
                hasher.update(file.text.as_bytes());
                sources.add_source(&file.name, &file.text)
            })
            .collect::<Vec<_>>();
        let sha256 = format!("{:x}", hasher.finalize());
        let typed = if application {
            qi_frontend::analyze_application(files, &source_ids)
        } else {
            qi_frontend::analyze_with_dce_and_compat(
                files,
                &source_ids,
                qi_frontend::DcePolicy::PruneQiStd,
                emit_rodata_ac,
            )
            .map(|(program, _)| program)
        }
        .map_err(|diagnostics| {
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
        Self::lower_and_prepare(&typed, sources, sha256, application)
    }

    fn lower_and_prepare(
        typed: &lyi_hir::TypedProgram,
        sources: SourceMap,
        sha256: String,
        application: bool,
    ) -> Result<Self, HostError> {
        let lower = if application {
            lower_application_for_preparation
        } else {
            lower_typed_program_for_preparation
        };
        let bytecode = lower(
            typed,
            &TypedLoweringOptions {
                max_functions: 4096,
                max_instructions: 100_000,
                max_type_slots: 100_000,
                max_text_bytes: 1_048_576,
                max_pending_nodes: 100_000,
                max_workspace_bytes: 268_435_456,
                max_work: 100_000_000,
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
                max_saved_state_slots: 4_000_000,
                max_workspace_bytes: 268_435_456,
                max_work: 100_000_000,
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

        let jit_key = parse_sha256_key(&sha256);
        Ok(Self {
            verified,
            sources,
            sha256,
            jit_key,
            identity: Arc::new(()),
        })
    }

    pub fn sha256(&self) -> &str {
        &self.sha256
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

    /// Binds a function by name without requiring the host to construct Rust `Type`
    /// values upfront (useful for C ABI / dynamic JSON hosts).
    pub fn bind_any(&self, name: &str) -> Result<BoundFunction, HostError> {
        let program = self.verified.program();
        let function = program
            .by_name(name)
            .ok_or_else(|| self.binding_error(format!("missing function {name}")))?;
        let signature = program
            .signatures()
            .and_then(|signatures| signatures.get(function.index()))
            .ok_or_else(|| self.binding_error(format!("missing signature {name}")))?;
        let pod_layout =
            layout_for_function(self.schema(), &signature.parameter_types, &signature.return_type)
                .ok()
                .map(Arc::new);
        Ok(BoundFunction {
            function,
            identity: self.identity.clone(),
            pod_layout,
        })
    }

    pub fn function_signature(&self, function: &BoundFunction) -> Result<(Vec<Type>, Type), HostError> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let sig = self
            .verified
            .program()
            .signatures()
            .and_then(|sigs| sigs.get(function.function.index()))
            .ok_or_else(|| self.binding_error("missing function signature"))?;
        Ok((sig.parameter_types.clone(), sig.return_type.clone()))
    }

    pub fn functions_metadata(&self) -> Value {
        let program = self.verified.program();
        let schema = program.schema();
        let signatures = program.signatures();
        let items: Vec<Value> = program
            .functions
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.name.starts_with("$qi$"))
            .map(|(idx, f)| {
                let sig = signatures.and_then(|s| s.get(idx));
                let params: Vec<Value> = sig
                    .map(|s| {
                        s.parameter_types
                            .iter()
                            .map(|t| describe_type(schema, t))
                            .collect()
                    })
                    .unwrap_or_default();
                let ret = sig
                    .map(|s| describe_type(schema, &s.return_type))
                    .unwrap_or(Value::Null);
                json!({
                    "name": f.name,
                    "arity": f.arity,
                    "parameters": params,
                    "return_type": ret,
                })
            })
            .collect();
        Value::Array(items)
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
        let pod_layout =
            layout_for_function(self.schema(), &signature.parameter_types, &signature.return_type)
                .ok()
                .map(Arc::new);
        Ok(BoundFunction {
            function,
            identity: self.identity.clone(),
            pod_layout,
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
        let result = qi_jit::try_run_checked_function_with_lists(
            &self.verified,
            self.jit_cache_key(),
            function.function,
            &arguments,
            &limits.execution,
            &limits.lists,
        )
        .unwrap_or_else(|| {
            run_checked_function_with_lists(
                &self.verified,
                function.function,
                &arguments,
                &limits.execution,
                &limits.lists,
            )
        });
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
                return Err(make_runtime_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(failure.error.kind),
                    failure.error.span,
                    &failure.error.backtrace,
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

    /// Invokes a bound function with strict UTF-8 JSON bytes input and returns
    /// JSON output, stdout, 3-stage resource usage, and microsecond timings.
    pub fn invoke_json_bytes(
        &self,
        function: &BoundFunction,
        args_json: &[u8],
        limits: &OperationLimits,
        service_limits: &ServiceLimits,
    ) -> Result<MeasuredInvocation<Value>, HostError> {
        let total_start = Instant::now();
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let usage = OperationUsage::default();
        let parsed = if args_json.is_empty() {
            Value::Array(Vec::new())
        } else {
            bounded_json::parse(args_json, service_limits, limits)
                .map_err(|error| {
                    make_error(
                        &self.sources,
                        Stage::Input,
                        HostErrorKind::Service(error),
                        None,
                        usage.clone(),
                    )
                })?
                .value
        };
        self.invoke_json_value(function, &parsed, limits, service_limits, total_start, usage)
    }

    pub fn invoke_json_value(
        &self,
        function: &BoundFunction,
        args_value: &Value,
        limits: &OperationLimits,
        service_limits: &ServiceLimits,
        total_start: Instant,
        mut usage: OperationUsage,
    ) -> Result<MeasuredInvocation<Value>, HostError> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let (param_types, return_type) = self.function_signature(function)?;
        let arg_items: Vec<&Value> = match args_value {
            Value::Array(items) if param_types.len() == 1 && matches!(param_types[0], Type::List(_)) => {
                if items.len() == 1 && items[0].is_array() {
                    vec![&items[0]]
                } else {
                    vec![args_value]
                }
            }
            Value::Array(items) => {
                if items.len() != param_types.len() {
                    return Err(make_error(
                        &self.sources,
                        Stage::Input,
                        HostErrorKind::SchemaCodec(format!(
                            "expected {} argument(s), got {}",
                            param_types.len(),
                            items.len()
                        )),
                        None,
                        usage,
                    ));
                }
                items.iter().collect()
            }
            Value::Null if param_types.is_empty() => Vec::new(),
            Value::Object(obj) if param_types.is_empty() && obj.is_empty() => Vec::new(),
            single if param_types.len() == 1 => vec![single],
            _ => {
                return Err(make_error(
                    &self.sources,
                    Stage::Input,
                    HostErrorKind::SchemaCodec(format!(
                        "expected JSON array of {} argument(s)",
                        param_types.len()
                    )),
                    None,
                    usage,
                ));
            }
        };

        let schema = self.schema();
        let map_schema_err = |stage, error: JsonSchemaError, usage| {
            let kind = match error {
                JsonSchemaError::Value(v) => HostErrorKind::Value(v),
                JsonSchemaError::Codec(msg) => HostErrorKind::SchemaCodec(msg),
            };
            make_error(&self.sources, stage, kind, None, usage)
        };

        let input_start = Instant::now();
        let mut input = self.context(limits).map_err(|error| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Value(error),
                None,
                usage.clone(),
            )
        })?;
        let mut encoded_args = Vec::with_capacity(param_types.len());
        let encode_res: Result<(), JsonSchemaError> = (|| {
            for (idx, (ty, val)) in param_types.iter().zip(arg_items).enumerate() {
                encoded_args.push(encode_value(
                    &mut input,
                    schema,
                    ty,
                    val,
                    limits,
                    service_limits,
                    &format!("$arg[{idx}]"),
                )?);
            }
            checkpoint(limits)?;
            Ok(())
        })();
        usage.input_values = Some(input.usage());
        usage.input_lists = Some(input.list_usage());
        let input_us = input_start.elapsed().as_micros() as u64;
        encode_res.map_err(|error| map_schema_err(Stage::Input, error, usage.clone()))?;
        drop(input);

        let run_start = Instant::now();
        let result = qi_jit::try_run_checked_function_with_lists(
            &self.verified,
            self.jit_cache_key(),
            function.function,
            &encoded_args,
            &limits.execution,
            &limits.lists,
        )
        .unwrap_or_else(|| {
            run_checked_function_with_lists(
                &self.verified,
                function.function,
                &encoded_args,
                &limits.execution,
                &limits.lists,
            )
        });
        let run_us = run_start.elapsed().as_micros() as u64;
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
                return Err(make_runtime_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(failure.error.kind),
                    failure.error.span,
                    &failure.error.backtrace,
                    usage,
                ));
            }
        };

        let output_start = Instant::now();
        let decoded_value = if return_type == Type::Unit {
            checkpoint(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            Value::Null
        } else {
            let value = execution.return_value.ok_or_else(|| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::MissingReturn,
                    None,
                    usage.clone(),
                )
            })?;
            let mut output = self.context(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            let decoded = decode_value(&mut output, schema, &return_type, &value, limits, service_limits)
                .and_then(|decoded| {
                    checkpoint(limits)?;
                    Ok(decoded)
                });
            usage.output_values = Some(output.usage());
            usage.output_lists = Some(output.list_usage());
            decoded.map_err(|error| map_schema_err(Stage::Output, error, usage.clone()))?
        };
        let output_us = output_start.elapsed().as_micros() as u64;
        let total_us = total_start.elapsed().as_micros() as u64;

        Ok(MeasuredInvocation {
            value: decoded_value,
            stdout: execution.stdout,
            usage,
            timings: StageTimingsUs {
                input_us,
                run_us,
                output_us,
                total_us,
            },
        })
    }

    /// Computes the fixed C99 `#[repr(C)]` binary POD input & output layout of `function`.
    pub fn function_pod_layout(
        &self,
        function: &BoundFunction,
    ) -> Result<PodFunctionLayout, HostError> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let (param_types, return_type) = self.function_signature(function)?;
        layout_for_function(self.schema(), &param_types, &return_type).map_err(|err| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Pod(err),
                None,
                OperationUsage::default(),
            )
        })
    }

    /// Zero-JSON fixed-layout binary batch execution (`Frame` / `POD` batch fast path).
    ///
    /// Executes `count` packed contiguous frames (`in_bytes` of length `count * in_size`,
    /// writing `count * out_size` bytes to `out_buf`) in a single host call while enforcing
    /// cooperative cancellation and absolute deadline checks before every frame.
    /// Returns `Ok(total_bytes_written)` or `Err((frames_executed, HostError))`.
    pub fn invoke_frame_batch(
        &self,
        function: &BoundFunction,
        count: usize,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<usize, (usize, HostError)> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err((0, self.binding_error("function belongs to another compiled program")));
        }
        let owned_layout;
        let layout: &PodFunctionLayout = if let Some(cached) = function.cached_pod_layout() {
            cached.as_ref()
        } else {
            owned_layout = self.function_pod_layout(function).map_err(|e| (0, e))?;
            &owned_layout
        };
        let in_sz = layout.in_bytes;
        let out_sz = layout.out_bytes;
        let expected_in = count.checked_mul(in_sz).ok_or_else(|| {
            (
                0,
                make_error(
                    &self.sources,
                    Stage::Input,
                    HostErrorKind::Pod(PodError::SizeMismatch {
                        direction: "input",
                        expected: usize::MAX,
                        actual: in_bytes.len(),
                    }),
                    None,
                    OperationUsage::default(),
                ),
            )
        })?;
        if in_bytes.len() != expected_in {
            return Err((
                0,
                make_error(
                    &self.sources,
                    Stage::Input,
                    HostErrorKind::Pod(PodError::SizeMismatch {
                        direction: "input",
                        expected: expected_in,
                        actual: in_bytes.len(),
                    }),
                    None,
                    OperationUsage::default(),
                ),
            ));
        }
        let expected_out = count.checked_mul(out_sz).ok_or_else(|| {
            (
                0,
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Pod(PodError::SizeMismatch {
                        direction: "output",
                        expected: usize::MAX,
                        actual: out_buf.len(),
                    }),
                    None,
                    OperationUsage::default(),
                ),
            )
        })?;
        if out_buf.len() < expected_out {
            return Err((
                0,
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Pod(PodError::SizeMismatch {
                        direction: "output",
                        expected: expected_out,
                        actual: out_buf.len(),
                    }),
                    None,
                    OperationUsage::default(),
                ),
            ));
        }
        if count == 0 {
            checkpoint(limits).map_err(|err| {
                (
                    0,
                    make_error(
                        &self.sources,
                        Stage::Input,
                        HostErrorKind::Value(err),
                        None,
                        OperationUsage::default(),
                    ),
                )
            })?;
            return Ok(0);
        }

        let mut total_written = 0usize;
        for i in 0..count {
            checkpoint(limits).map_err(|err| {
                (
                    i,
                    make_error(
                        &self.sources,
                        Stage::Run,
                        HostErrorKind::Value(err),
                        None,
                        OperationUsage::default(),
                    ),
                )
            })?;
            let in_slice = &in_bytes[i * in_sz..(i + 1) * in_sz];
            let out_slice = &mut out_buf[i * out_sz..(i + 1) * out_sz];
            let measured = self
                .invoke_pod(function, in_slice, out_slice, limits)
                .map_err(|err| (i, err))?;
            total_written = total_written.saturating_add(measured.bytes_written);
        }
        Ok(total_written)
    }

    /// Backward-compatible alias for [`Program::invoke_frame_batch`].
    #[inline]
    pub fn invoke_pod_batch(
        &self,
        function: &BoundFunction,
        count: usize,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<usize, (usize, HostError)> {
        self.invoke_frame_batch(function, count, in_bytes, out_buf, limits)
    }

    /// Invokes a Qi function taking any mix of `@layout(c)` POD structs/scalars and
    /// read-only `BytesView`/`String` slices (`views`), returning a non-escaping POD/scalar.
    ///
    /// Executes directly on the W^X JIT with `.rodata` Byte-Class Auto-AC (zero heap
    /// allocation, `0 B` Arena drift) when eligible, and falls back transparently to the
    /// `#![forbid(unsafe_code)]` checked VM with identical semantics and error codes.
    pub fn invoke_view_pod(
        &self,
        function: &BoundFunction,
        pod_in_bytes: &[u8],
        views: &[&[u8]],
        out_buf: &mut [u8],
        limits: &OperationLimits,
        max_view_bytes: usize,
    ) -> Result<MeasuredPodInvocation, HostError> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let view_limit = if max_view_bytes == 0 {
            qi_jit::DEFAULT_MAX_VIEW_BYTES
        } else {
            max_view_bytes
        };

        if let Some(jit_res) = qi_jit::try_run_view_pod_function(
            &self.verified,
            self.jit_cache_key(),
            function.function,
            pod_in_bytes,
            views,
            out_buf,
            &limits.execution,
            Some(&limits.lists),
            view_limit,
        ) {
            return match jit_res {
                Ok(exec) => {
                    let mut usage = OperationUsage::default();
                    usage.execution = Some(exec.execution_usage);
                    usage.runtime_values = Some(exec.value_usage);
                    usage.runtime_lists = Some(exec.list_usage);
                    Ok(MeasuredPodInvocation {
                        bytes_written: exec.bytes_written,
                        stdout: String::new(),
                        usage,
                        timings: StageTimingsUs {
                            input_us: 0,
                            run_us: 0,
                            output_us: 0,
                            total_us: 0,
                        },
                    })
                }
                Err(qi_jit::PodJitError::Input(input_err)) => {
                    let pod_err = match input_err {
                        qi_jit::PodJitInputError::SizeMismatch {
                            direction,
                            expected,
                            actual,
                        } => PodError::SizeMismatch {
                            direction,
                            expected,
                            actual,
                        },
                        qi_jit::PodJitInputError::NonFiniteFloat { offset } => {
                            PodError::NonFiniteFloat { offset }
                        }
                        qi_jit::PodJitInputError::InvalidBool { offset, byte } => {
                            PodError::InvalidBool { offset, byte }
                        }
                        qi_jit::PodJitInputError::ViewCountMismatch { expected, actual } => {
                            PodError::ViewCountMismatch { expected, actual }
                        }
                        qi_jit::PodJitInputError::InvalidView { index, reason } => {
                            PodError::InvalidView { index, reason }
                        }
                        qi_jit::PodJitInputError::ViewLengthExceeded {
                            index,
                            len,
                            max_bytes,
                        } => PodError::ViewLengthExceeded {
                            index,
                            len,
                            max_bytes,
                        },
                    };
                    let stage = match pod_err {
                        PodError::SizeMismatch {
                            direction: "output",
                            ..
                        } => Stage::Output,
                        _ => Stage::Input,
                    };
                    Err(make_error(
                        &self.sources,
                        stage,
                        HostErrorKind::Pod(pod_err),
                        None,
                        OperationUsage::default(),
                    ))
                }
                Err(qi_jit::PodJitError::Runtime(error, list_usage)) => {
                    let mut usage = OperationUsage::default();
                    usage.execution = Some(error.execution_usage);
                    usage.runtime_values = Some(error.value_usage);
                    usage.runtime_lists = Some(list_usage);
                    Err(make_runtime_error(
                        &self.sources,
                        Stage::Run,
                        HostErrorKind::Runtime(error.kind),
                        error.span,
                        &error.backtrace,
                        usage,
                    ))
                }
            };
        }

        let total_start = Instant::now();
        let mut usage = OperationUsage::default();
        let (param_types, return_type) = self.function_signature(function)?;
        let layout = crate::pod::function_view_pod_layout(
            self.schema(),
            &param_types,
            &return_type,
        )
        .map_err(|err| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Pod(err),
                None,
                usage.clone(),
            )
        })?;
        if pod_in_bytes.len() != layout.pod_in_bytes {
            return Err(make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Pod(PodError::SizeMismatch {
                    direction: "input",
                    expected: layout.pod_in_bytes,
                    actual: pod_in_bytes.len(),
                }),
                None,
                usage,
            ));
        }
        if out_buf.len() < layout.out_bytes {
            return Err(make_error(
                &self.sources,
                Stage::Output,
                HostErrorKind::Pod(PodError::SizeMismatch {
                    direction: "output",
                    expected: layout.out_bytes,
                    actual: out_buf.len(),
                }),
                None,
                usage,
            ));
        }

        let input_start = Instant::now();
        let mut input = self.context(limits).map_err(|error| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Value(error),
                None,
                usage.clone(),
            )
        })?;
        let encoded_res =
            crate::pod::encode_view_pod_args(&mut input, &layout, pod_in_bytes, views, view_limit)
                .and_then(|args| {
                    checkpoint(limits)?;
                    Ok(args)
                });
        usage.input_values = Some(input.usage());
        usage.input_lists = Some(input.list_usage());
        let input_us = input_start.elapsed().as_micros() as u64;
        let encoded_args = encoded_res.map_err(|err| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Pod(err),
                None,
                usage.clone(),
            )
        })?;
        drop(input);

        let run_start = Instant::now();
        let result = run_checked_function_with_lists(
            &self.verified,
            function.function,
            &encoded_args,
            &limits.execution,
            &limits.lists,
        );
        let run_us = run_start.elapsed().as_micros() as u64;
        let execution = match result {
            Ok(res) => {
                usage.execution = Some(res.execution.execution_usage);
                usage.runtime_values = Some(res.execution.value_usage);
                usage.runtime_lists = Some(res.list_usage);
                res.execution
            }
            Err(failure) => {
                usage.execution = Some(failure.error.execution_usage);
                usage.runtime_values = Some(failure.error.value_usage);
                usage.runtime_lists = Some(failure.list_usage);
                return Err(make_runtime_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(failure.error.kind),
                    failure.error.span,
                    &failure.error.backtrace,
                    usage,
                ));
            }
        };

        let output_start = Instant::now();
        let bytes_written = if layout.out_bytes == 0 {
            checkpoint(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            0
        } else {
            let mut output = self.context(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            let decoded =
                decode_pod_return(&mut output, &layout.ret, execution.return_value.as_ref(), out_buf)
                    .and_then(|n| {
                        checkpoint(limits)?;
                        Ok(n)
                    });
            usage.output_values = Some(output.usage());
            usage.output_lists = Some(output.list_usage());
            decoded.map_err(|err| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Pod(err),
                    None,
                    usage.clone(),
                )
            })?
        };
        let output_us = output_start.elapsed().as_micros() as u64;
        let total_us = total_start.elapsed().as_micros() as u64;
        Ok(MeasuredPodInvocation {
            bytes_written,
            stdout: execution.stdout,
            usage,
            timings: StageTimingsUs {
                input_us,
                run_us,
                output_us,
                total_us,
            },
        })
    }

    /// Zero-JSON, zero-hex binary POD invocation (`QI_JIN_POD_ABI_V1`).
    ///
    /// Fast path: on x86-64 hosts, eligible `@repr(c)` POD functions execute
    /// straight in unboxed native machine code reading from `in_bytes` and
    /// writing directly to `out_buf` with ZERO `ValueContext` / `CheckedValue`
    /// heap allocation. Non-JIT or fallback targets seamlessly execute via the
    /// pre-cached `PodFunctionLayout` on `lyi_vm`.
    pub fn invoke_pod(
        &self,
        function: &BoundFunction,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<MeasuredPodInvocation, HostError> {
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }

        // Fast path: unboxed register-native x86-64 POD JIT (zero heap alloc, full cooperative limits!).
        if let Some(jit_res) = qi_jit::try_run_pod_function(
            &self.verified,
            self.jit_cache_key(),
            function.function,
            in_bytes,
            out_buf,
            &limits.execution,
            Some(&limits.lists),
        ) {
            return match jit_res {
                Ok(exec) => {
                    let mut usage = OperationUsage::default();
                    usage.execution = Some(exec.execution_usage);
                    usage.runtime_values = Some(exec.value_usage);
                    usage.runtime_lists = Some(exec.list_usage);
                    Ok(MeasuredPodInvocation {
                        bytes_written: exec.bytes_written,
                        stdout: String::new(),
                        usage,
                        timings: StageTimingsUs {
                            input_us: 0,
                            run_us: 0,
                            output_us: 0,
                            total_us: 0,
                        },
                    })
                }
                Err(qi_jit::PodJitError::Input(input_err)) => {
                    let pod_err = match input_err {
                        qi_jit::PodJitInputError::SizeMismatch {
                            direction,
                            expected,
                            actual,
                        } => PodError::SizeMismatch {
                            direction,
                            expected,
                            actual,
                        },
                        qi_jit::PodJitInputError::NonFiniteFloat { offset } => {
                            PodError::NonFiniteFloat { offset }
                        }
                        qi_jit::PodJitInputError::InvalidBool { offset, byte } => {
                            PodError::InvalidBool { offset, byte }
                        }
                        qi_jit::PodJitInputError::ViewCountMismatch { expected, actual } => {
                            PodError::ViewCountMismatch { expected, actual }
                        }
                        qi_jit::PodJitInputError::InvalidView { index, reason } => {
                            PodError::InvalidView { index, reason }
                        }
                        qi_jit::PodJitInputError::ViewLengthExceeded {
                            index,
                            len,
                            max_bytes,
                        } => PodError::ViewLengthExceeded {
                            index,
                            len,
                            max_bytes,
                        },
                    };
                    let stage = match pod_err {
                        PodError::SizeMismatch { direction: "output", .. } => Stage::Output,
                        _ => Stage::Input,
                    };
                    Err(make_error(
                        &self.sources,
                        stage,
                        HostErrorKind::Pod(pod_err),
                        None,
                        OperationUsage::default(),
                    ))
                }
                Err(qi_jit::PodJitError::Runtime(error, list_usage)) => {
                    let mut usage = OperationUsage::default();
                    usage.execution = Some(error.execution_usage);
                    usage.runtime_values = Some(error.value_usage);
                    usage.runtime_lists = Some(list_usage);
                    Err(make_runtime_error(
                        &self.sources,
                        Stage::Run,
                        HostErrorKind::Runtime(error.kind),
                        error.span,
                        &error.backtrace,
                        usage,
                    ))
                }
            };
        }

        let total_start = Instant::now();
        let mut usage = OperationUsage::default();
        let owned_layout;
        let layout: &PodFunctionLayout = if let Some(cached) = function.cached_pod_layout() {
            cached.as_ref()
        } else {
            owned_layout = self.function_pod_layout(function)?;
            &owned_layout
        };
        if in_bytes.len() != layout.in_bytes {
            return Err(make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Pod(PodError::SizeMismatch {
                    direction: "input",
                    expected: layout.in_bytes,
                    actual: in_bytes.len(),
                }),
                None,
                usage,
            ));
        }
        if out_buf.len() < layout.out_bytes {
            return Err(make_error(
                &self.sources,
                Stage::Output,
                HostErrorKind::Pod(PodError::SizeMismatch {
                    direction: "output",
                    expected: layout.out_bytes,
                    actual: out_buf.len(),
                }),
                None,
                usage,
            ));
        }

        let input_start = Instant::now();
        let mut input = self.context(limits).map_err(|error| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Value(error),
                None,
                usage.clone(),
            )
        })?;
        let encoded_res = encode_pod_args(&mut input, &layout, in_bytes).and_then(|args| {
            checkpoint(limits)?;
            Ok(args)
        });
        usage.input_values = Some(input.usage());
        usage.input_lists = Some(input.list_usage());
        let input_us = input_start.elapsed().as_micros() as u64;
        let encoded_args = encoded_res.map_err(|err| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Pod(err),
                None,
                usage.clone(),
            )
        })?;
        drop(input);

        let run_start = Instant::now();
        let result = qi_jit::try_run_checked_function_with_lists(
            &self.verified,
            self.jit_cache_key(),
            function.function,
            &encoded_args,
            &limits.execution,
            &limits.lists,
        )
        .unwrap_or_else(|| {
            run_checked_function_with_lists(
                &self.verified,
                function.function,
                &encoded_args,
                &limits.execution,
                &limits.lists,
            )
        });
        let run_us = run_start.elapsed().as_micros() as u64;
        let execution = match result {
            Ok(res) => {
                usage.execution = Some(res.execution.execution_usage);
                usage.runtime_values = Some(res.execution.value_usage);
                usage.runtime_lists = Some(res.list_usage);
                res.execution
            }
            Err(failure) => {
                usage.execution = Some(failure.error.execution_usage);
                usage.runtime_values = Some(failure.error.value_usage);
                usage.runtime_lists = Some(failure.list_usage);
                return Err(make_runtime_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(failure.error.kind),
                    failure.error.span,
                    &failure.error.backtrace,
                    usage,
                ));
            }
        };

        let output_start = Instant::now();
        let bytes_written = if layout.out_bytes == 0 {
            checkpoint(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            0
        } else {
            let mut output = self.context(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            let decoded =
                decode_pod_return(&mut output, &layout.ret, execution.return_value.as_ref(), out_buf)
                    .and_then(|n| {
                        checkpoint(limits)?;
                        Ok(n)
                    });
            usage.output_values = Some(output.usage());
            usage.output_lists = Some(output.list_usage());
            decoded.map_err(|err| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Pod(err),
                    None,
                    usage.clone(),
                )
            })?
        };
        let output_us = output_start.elapsed().as_micros() as u64;
        let total_us = total_start.elapsed().as_micros() as u64;

        Ok(MeasuredPodInvocation {
            bytes_written,
            stdout: execution.stdout,
            usage,
            timings: StageTimingsUs {
                input_us,
                run_us,
                output_us,
                total_us,
            },
        })
    }

    /// Zero-JSON full-type binary wire invocation (`QI_BIN_ABI_V1`).
    ///
    /// Decodes variable-length Qi arguments (`String`, `List`, `Map`, `Struct`,
    /// `Enum`, `Option`, `Result`, scalars) straight from `args_bin` into
    /// `CheckedValue`, runs under full cooperative limits, and returns a
    /// complete `[version=1, status=0, tagged_value]` binary response frame.
    pub fn invoke_bin(
        &self,
        function: &BoundFunction,
        args_bin: &[u8],
        limits: &OperationLimits,
    ) -> Result<MeasuredInvocation<Vec<u8>>, HostError> {
        let total_start = Instant::now();
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let mut usage = OperationUsage::default();
        let (param_types, return_type) = self.function_signature(function)?;
        let schema = self.schema();

        let input_start = Instant::now();
        let mut input = self.context(limits).map_err(|error| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Value(error),
                None,
                usage.clone(),
            )
        })?;
        let decoded_res = decode_bin_args(&mut input, schema, &param_types, args_bin, limits)
            .and_then(|args| {
                checkpoint(limits)?;
                Ok(args)
            });
        usage.input_values = Some(input.usage());
        usage.input_lists = Some(input.list_usage());
        let input_us = input_start.elapsed().as_micros() as u64;
        let encoded_args = decoded_res.map_err(|err| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Wire(err),
                None,
                usage.clone(),
            )
        })?;
        drop(input);

        let run_start = Instant::now();
        let result = qi_jit::try_run_checked_function_with_lists(
            &self.verified,
            self.jit_cache_key(),
            function.function,
            &encoded_args,
            &limits.execution,
            &limits.lists,
        )
        .unwrap_or_else(|| {
            run_checked_function_with_lists(
                &self.verified,
                function.function,
                &encoded_args,
                &limits.execution,
                &limits.lists,
            )
        });
        let run_us = run_start.elapsed().as_micros() as u64;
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
                return Err(make_runtime_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(failure.error.kind),
                    failure.error.span,
                    &failure.error.backtrace,
                    usage,
                ));
            }
        };

        let output_start = Instant::now();
        let response_frame = if return_type == Type::Unit {
            checkpoint(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            vec![crate::wire::QI_BIN_VERSION, crate::wire::QI_BIN_OK, crate::wire::TAG_UNIT]
        } else {
            let value = execution.return_value.ok_or_else(|| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::MissingReturn,
                    None,
                    usage.clone(),
                )
            })?;
            let mut output = self.context(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            let encoded =
                encode_bin_ok_response(&mut output, schema, &return_type, &value, limits).and_then(
                    |bytes| {
                        checkpoint(limits)?;
                        Ok(bytes)
                    },
                );
            usage.output_values = Some(output.usage());
            usage.output_lists = Some(output.list_usage());
            encoded.map_err(|err| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Wire(err),
                    None,
                    usage.clone(),
                )
            })?
        };
        let output_us = output_start.elapsed().as_micros() as u64;
        let total_us = total_start.elapsed().as_micros() as u64;

        Ok(MeasuredInvocation {
            value: response_frame,
            stdout: execution.stdout,
            usage,
            timings: StageTimingsUs {
                input_us,
                run_us,
                output_us,
                total_us,
            },
        })
    }

    /// Returns verified bytecode function names ordered by `FunctionId` index.
    pub fn function_names(&self) -> Vec<String> {
        self.verified
            .program()
            .functions
            .iter()
            .map(|func| func.name.clone())
            .collect()
    }

    /// Opt-in observed variant of `invoke_json_bytes` for profiling or debugging
    /// typed JSON invocations without adding overhead to the normal hot path.
    pub fn invoke_json_bytes_with_observer(
        &self,
        function: &BoundFunction,
        args_json: &[u8],
        limits: &OperationLimits,
        service_limits: &ServiceLimits,
        observer: &mut dyn ExecutionObserver,
    ) -> Result<MeasuredInvocation<Value>, HostError> {
        let total_start = Instant::now();
        if !Arc::ptr_eq(&self.identity, &function.identity) {
            return Err(self.binding_error("function belongs to another compiled program"));
        }
        let mut usage = OperationUsage::default();
        let parsed = if args_json.is_empty() {
            Value::Array(Vec::new())
        } else {
            bounded_json::parse(args_json, service_limits, limits)
                .map_err(|error| {
                    make_error(
                        &self.sources,
                        Stage::Input,
                        HostErrorKind::Service(error),
                        None,
                        usage.clone(),
                    )
                })?
                .value
        };
        let (param_types, return_type) = self.function_signature(function)?;
        let arg_items: Vec<&Value> = match &parsed {
            Value::Array(items)
                if param_types.len() == 1 && matches!(param_types[0], Type::List(_)) =>
            {
                if items.len() == 1 && items[0].is_array() {
                    vec![&items[0]]
                } else {
                    vec![&parsed]
                }
            }
            Value::Array(items) => {
                if items.len() != param_types.len() {
                    return Err(make_error(
                        &self.sources,
                        Stage::Input,
                        HostErrorKind::SchemaCodec(format!(
                            "expected {} argument(s), got {}",
                            param_types.len(),
                            items.len()
                        )),
                        None,
                        usage,
                    ));
                }
                items.iter().collect()
            }
            Value::Null if param_types.is_empty() => Vec::new(),
            Value::Object(obj) if param_types.is_empty() && obj.is_empty() => Vec::new(),
            single if param_types.len() == 1 => vec![single],
            _ => {
                return Err(make_error(
                    &self.sources,
                    Stage::Input,
                    HostErrorKind::SchemaCodec(format!(
                        "expected JSON array of {} argument(s)",
                        param_types.len()
                    )),
                    None,
                    usage,
                ));
            }
        };

        let schema = self.schema();
        let map_schema_err = |stage, error: JsonSchemaError, usage| {
            let kind = match error {
                JsonSchemaError::Value(v) => HostErrorKind::Value(v),
                JsonSchemaError::Codec(msg) => HostErrorKind::SchemaCodec(msg),
            };
            make_error(&self.sources, stage, kind, None, usage)
        };

        let input_start = Instant::now();
        let mut input = self.context(limits).map_err(|error| {
            make_error(
                &self.sources,
                Stage::Input,
                HostErrorKind::Value(error),
                None,
                usage.clone(),
            )
        })?;
        let mut encoded_args = Vec::with_capacity(param_types.len());
        let encode_res: Result<(), JsonSchemaError> = (|| {
            for (idx, (ty, val)) in param_types.iter().zip(arg_items).enumerate() {
                encoded_args.push(encode_value(
                    &mut input,
                    schema,
                    ty,
                    val,
                    limits,
                    service_limits,
                    &format!("$arg[{idx}]"),
                )?);
            }
            checkpoint(limits)?;
            Ok(())
        })();
        usage.input_values = Some(input.usage());
        usage.input_lists = Some(input.list_usage());
        let input_us = input_start.elapsed().as_micros() as u64;
        encode_res.map_err(|error| map_schema_err(Stage::Input, error, usage.clone()))?;
        drop(input);

        let has_lists = self
            .verified
            .program()
            .schema()
            .is_some_and(|s| s.list_type_count() > 0);
        let run_start = Instant::now();
        let result = run_checked_function_with_observer(
            &self.verified,
            function.function,
            &encoded_args,
            &limits.execution,
            if has_lists { Some(&limits.lists) } else { None },
            observer,
        );
        let run_us = run_start.elapsed().as_micros() as u64;
        let execution = match result {
            Ok(execution) => {
                usage.execution = Some(execution.execution_usage);
                usage.runtime_values = Some(execution.value_usage);
                execution
            }
            Err(error) => {
                usage.execution = Some(error.execution_usage);
                usage.runtime_values = Some(error.value_usage);
                return Err(make_runtime_error(
                    &self.sources,
                    Stage::Run,
                    HostErrorKind::Runtime(error.kind),
                    error.span,
                    &error.backtrace,
                    usage,
                ));
            }
        };

        let output_start = Instant::now();
        let decoded_value = if return_type == Type::Unit {
            checkpoint(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            Value::Null
        } else {
            let value = execution.return_value.ok_or_else(|| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::MissingReturn,
                    None,
                    usage.clone(),
                )
            })?;
            let mut output = self.context(limits).map_err(|error| {
                make_error(
                    &self.sources,
                    Stage::Output,
                    HostErrorKind::Value(error),
                    None,
                    usage.clone(),
                )
            })?;
            let decoded = decode_value(
                &mut output,
                schema,
                &return_type,
                &value,
                limits,
                service_limits,
            )
            .and_then(|decoded| {
                checkpoint(limits)?;
                Ok(decoded)
            });
            usage.output_values = Some(output.usage());
            usage.output_lists = Some(output.list_usage());
            decoded.map_err(|error| map_schema_err(Stage::Output, error, usage.clone()))?
        };
        let output_us = output_start.elapsed().as_micros() as u64;
        let total_us = total_start.elapsed().as_micros() as u64;

        Ok(MeasuredInvocation {
            value: decoded_value,
            stdout: execution.stdout,
            usage,
            timings: StageTimingsUs {
                input_us,
                run_us,
                output_us,
                total_us,
            },
        })
    }
}
fn resolve_location(sources: &SourceMap, span: Option<Span>) -> Option<SourceLocation> {
    span.and_then(|span| {
        let source = sources.source(span.source_id())?;
        let position = sources.span_start(span)?;
        Some(SourceLocation {
            source_name: source.name().to_owned(),
            line: position.line,
            column: position.column,
        })
    })
}

fn make_error(
    sources: &SourceMap,
    stage: Stage,
    kind: HostErrorKind,
    span: Option<Span>,
    usage: OperationUsage,
) -> HostError {
    HostError {
        stage,
        kind,
        location: resolve_location(sources, span),
        backtrace: Vec::new(),
        usage,
    }
}

fn make_runtime_error(
    sources: &SourceMap,
    stage: Stage,
    kind: HostErrorKind,
    span: Option<Span>,
    frames: &[lyi_vm::RuntimeStackFrame],
    usage: OperationUsage,
) -> HostError {
    let backtrace = frames
        .iter()
        .map(|frame| StackFrameLocation {
            function: frame.name.clone(),
            pc: frame.pc,
            location: resolve_location(sources, frame.span),
        })
        .collect();
    HostError {
        stage,
        kind,
        location: resolve_location(sources, span),
        backtrace,
        usage,
    }
}
