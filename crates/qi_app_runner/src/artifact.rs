//! Explicit, bounded Application artifact loading. Artifact access is a host
//! grant and never becomes an application file capability.
use crate::{local_io, RunnerError};
use lyi_build::{
    decode_artifact, CodecAbort, CodecControl, CodecErrorKind, CodecLimits, CodecOptions,
    CodecUsage, DecodedProgram, NEW_ARTIFACT_FORMAT_VERSION,
};
use lyi_bytecode::{
    schema::{ListSchemaLimits, SchemaLimits},
    PreparationLimits, VerifiedProgram,
};
use lyi_vm::application::{AppControl, AppFailure};

pub const MAX_ARTIFACT_BYTES: usize = 16 * 1_048_576;

/// The host keeps this value alive until terminal handling finishes. Its private
/// binding prevents writes, replacement and parent renames during invocation.
pub struct LoadedApplication {
    program: VerifiedProgram,
    metadata: lyi_build::ArtifactMetadata,
    pub codec_usage: CodecUsage,
    pub file_usage: local_io::LocalIoUsage,
    _binding: local_io::ArtifactBinding,
}
impl LoadedApplication {
    pub fn program(&self) -> &VerifiedProgram {
        &self.program
    }
    /// Untrusted artifact declarations, without source text or filesystem reads.
    pub fn declared_metadata(&self) -> &lyi_build::ArtifactMetadata {
        &self.metadata
    }
}

struct Control<'a>(&'a AppControl);
impl CodecControl for Control<'_> {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        self.0.checkpoint().map_err(|failure| match failure {
            AppFailure::Cancelled => CodecAbort::Cancelled,
            AppFailure::DeadlineExceeded => CodecAbort::DeadlineExceeded,
            _ => CodecAbort::ArithmeticOverflow,
        })
    }
}

/// Load one explicitly selected absolute local file. All policies are finite;
/// the caller's control and absolute deadline cover binding, reading, decoding,
/// schema validation and checked preparation. No business file is probed here.
pub fn load_application_artifact(
    path: &str,
    control: &AppControl,
) -> Result<LoadedApplication, RunnerError> {
    control.checkpoint()?;
    let mut binding = local_io::read_artifact_binding(path, MAX_ARTIFACT_BYTES, control)?;
    let bytes = std::mem::take(&mut binding.bytes);
    // The general library reader supports v10, but this CLI contract does not.
    // Reject it before entering legacy recovery or allocating a program graph.
    if bytes.get(6..8) != Some(NEW_ARTIFACT_FORMAT_VERSION.to_le_bytes().as_slice()) {
        return Err(RunnerError::Artifact("requires artifact format 11".into()));
    }
    let codec = CodecLimits {
        max_file_bytes: MAX_ARTIFACT_BYTES as u64,
        max_sources: 100,
        max_source_path_bytes: 4096,
        max_declared_source_bytes: 4 * 1_048_576,
        max_one_text_bytes: 1_048_576,
        max_text_bytes: 16 * 1_048_576,
        max_named_types: 4096,
        max_list_types: 4096,
        max_members: 65_536,
        max_functions: 4096,
        max_parameters: 262_144,
        max_locals: 262_144,
        max_instructions: 1_000_000,
        max_workspace_bytes: 512 * 1_048_576,
        max_work: 100_000_000,
        max_legacy_cells: 1_000_000,
        checkpoint_bytes: 256,
    };
    let schema = SchemaLimits {
        max_declarations: 4096,
        max_fields_per_struct: 4096,
        max_variants_per_enum: 4096,
        max_payloads_per_variant: 4096,
        max_total_members: 65_536,
        max_name_bytes: 4096,
        max_total_name_bytes: 1_048_576,
        max_depth: 128,
        max_validation_work: 100_000_000,
    };
    let lists = ListSchemaLimits {
        max_raw_list_descriptors: 65_536,
        max_list_descriptors: 65_536,
        max_combined_type_nodes: 131_072,
        max_combined_type_edges: 262_144,
        max_combined_type_depth: 128,
        max_list_resolution_work: 100_000_000,
    };
    let preparation = PreparationLimits {
        max_functions: 4096,
        max_instructions: 1_000_000,
        max_type_slots: 262_144,
        max_stack_depth: 16_384,
        max_pending_nodes: 262_144,
        max_input_text_bytes: 16 * 1_048_576,
        max_saved_state_slots: 16_777_216,
        max_workspace_bytes: 512 * 1_048_576,
        max_work: 100_000_000,
    };
    let adapter = Control(control);
    let decoded = decode_artifact(
        &bytes,
        &CodecOptions {
            limits: &codec,
            schema: &schema,
            lists: &lists,
            preparation: &preparation,
            control: &adapter,
        },
    )
    .map_err(|error| match error.kind {
        CodecErrorKind::ControlAborted(CodecAbort::Cancelled) => {
            RunnerError::Application(AppFailure::Cancelled)
        }
        CodecErrorKind::ControlAborted(CodecAbort::DeadlineExceeded) => {
            RunnerError::Application(AppFailure::DeadlineExceeded)
        }
        _ => RunnerError::Artifact(error.to_string()),
    })?;
    let DecodedProgram::Application(program) = decoded.program else {
        return Err(RunnerError::Artifact("requires Application profile".into()));
    };
    control.checkpoint()?;
    Ok(LoadedApplication {
        program,
        metadata: decoded.metadata,
        codec_usage: decoded.usage,
        file_usage: binding.usage,
        _binding: binding,
    })
}
