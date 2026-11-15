//! Decode an existing checked artifact and measure the SDK's unmodified profile.
use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use lyi_build::{
    decode_artifact, CodecAbort, CodecControl, CodecLimits, CodecOptions, CodecUsage,
    DecodedProgram,
};
use lyi_bytecode::{
    schema::{ListSchemaLimits, SchemaLimits},
    PreparationLimits,
};
use lyi_vm::{
    run_checked_with_lists, CheckedExecutionLimitKind, CheckedExecutionUsage, CheckedRuntimeError,
    CheckedRuntimeErrorKind, ListUsage, ValueError, ValueUsage,
};
use qi_host_sdk::OperationLimits;
use serde_json::{json, Value};

const MAX_FILE_BYTES: u64 = 32 * 1_048_576;

struct DecodeControl {
    deadline: Instant,
}

impl CodecControl for DecodeControl {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        if Instant::now() >= self.deadline {
            return Err(CodecAbort::DeadlineExceeded);
        }
        Ok(())
    }
}

// The codec exposes explicit policies. These match the finite CLI decode policy.
struct DecodePolicy {
    codec: CodecLimits,
    schema: SchemaLimits,
    lists: ListSchemaLimits,
    preparation: PreparationLimits,
    control: DecodeControl,
}

impl DecodePolicy {
    fn new() -> Self {
        Self {
            codec: CodecLimits {
                max_file_bytes: MAX_FILE_BYTES,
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
                max_workspace_bytes: 256 * 1_048_576,
                max_work: 100_000_000,
                max_legacy_cells: 100_000,
                checkpoint_bytes: 4096,
            },
            schema: SchemaLimits {
                max_declarations: 4096,
                max_fields_per_struct: 4096,
                max_variants_per_enum: 4096,
                max_payloads_per_variant: 4096,
                max_total_members: 100_000,
                max_name_bytes: 4096,
                max_total_name_bytes: 1_048_576,
                max_depth: 64,
                max_validation_work: 10_000_000,
            },
            lists: ListSchemaLimits {
                max_raw_list_descriptors: 4096,
                max_list_descriptors: 4096,
                max_combined_type_nodes: 8192,
                max_combined_type_edges: 100_000,
                max_combined_type_depth: 64,
                max_list_resolution_work: 10_000_000,
            },
            preparation: PreparationLimits {
                max_functions: 4096,
                max_instructions: 100_000,
                max_type_slots: 100_000,
                max_stack_depth: 4096,
                max_pending_nodes: 100_000,
                max_input_text_bytes: 16 * 1_048_576,
                max_saved_state_slots: 1_000_000,
                max_workspace_bytes: 256 * 1_048_576,
                max_work: 100_000_000,
            },
            control: DecodeControl {
                deadline: Instant::now() + Duration::from_secs(30),
            },
        }
    }

    fn options(&self) -> CodecOptions<'_> {
        CodecOptions {
            limits: &self.codec,
            schema: &self.schema,
            lists: &self.lists,
            preparation: &self.preparation,
            control: &self.control,
        }
    }

    fn describe(&self) -> Value {
        json!({
            "deadline_ms": 30000,
            "codec": {
                "max_file_bytes": self.codec.max_file_bytes,
                "max_sources": self.codec.max_sources,
                "max_source_path_bytes": self.codec.max_source_path_bytes,
                "max_declared_source_bytes": self.codec.max_declared_source_bytes,
                "max_one_text_bytes": self.codec.max_one_text_bytes,
                "max_text_bytes": self.codec.max_text_bytes,
                "max_named_types": self.codec.max_named_types,
                "max_list_types": self.codec.max_list_types,
                "max_members": self.codec.max_members,
                "max_functions": self.codec.max_functions,
                "max_parameters": self.codec.max_parameters,
                "max_locals": self.codec.max_locals,
                "max_instructions": self.codec.max_instructions,
                "max_workspace_bytes": self.codec.max_workspace_bytes,
                "max_work": self.codec.max_work,
                "max_legacy_cells": self.codec.max_legacy_cells,
                "checkpoint_bytes": self.codec.checkpoint_bytes,
            },
            "schema": format!("{:?}", self.schema),
            "list_schema": format!("{:?}", self.lists),
            "preparation": format!("{:?}", self.preparation),
        })
    }
}

fn codec_usage(usage: CodecUsage) -> Value {
    json!({
        "input_bytes": usage.input_bytes,
        "output_bytes": usage.output_bytes,
        "text_bytes": usage.text_bytes,
        "workspace_bytes": usage.workspace_bytes,
        "work": usage.work,
    })
}

fn execution_usage(usage: CheckedExecutionUsage) -> Value {
    json!({
        "instructions": usage.instructions,
        "work": usage.work,
        "workspace_bytes": usage.workspace_bytes,
        "peak_operand_slots": usage.peak_operand_slots,
        "peak_frames": usage.peak_frames,
        "peak_frame_slots": usage.peak_frame_slots,
        "stdout_bytes": usage.stdout_bytes,
    })
}

fn value_usage(usage: ValueUsage) -> Value {
    json!({
        "stored_nodes": usage.stored_nodes,
        "stored_slots": usage.stored_slots,
        "stored_string_bytes": usage.stored_string_bytes,
        "reference_copies": usage.reference_copies,
        "work": usage.work,
    })
}

fn list_usage(usage: ListUsage) -> Value {
    json!({
        "array_request_bytes": usage.array_request_bytes,
        "checkpoints": usage.checkpoints,
    })
}

fn runtime_error(error: &CheckedRuntimeError) -> Value {
    let code = match &error.kind {
        CheckedRuntimeErrorKind::Runtime(runtime) => runtime.code(),
        CheckedRuntimeErrorKind::Cancelled
        | CheckedRuntimeErrorKind::Value {
            error: ValueError::Cancelled,
        } => "LYI5022",
        CheckedRuntimeErrorKind::DeadlineExceeded
        | CheckedRuntimeErrorKind::Value {
            error: ValueError::DeadlineExceeded,
        } => "LYI5023",
        CheckedRuntimeErrorKind::InputDisabled => "LYI5024",
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::Instructions,
        } => "LYI5021",
        CheckedRuntimeErrorKind::LimitExceeded {
            kind: CheckedExecutionLimitKind::CallDepth,
        } => "LYI5006",
        CheckedRuntimeErrorKind::LimitExceeded { .. } | CheckedRuntimeErrorKind::Value { .. } => {
            "LYI5025"
        }
        _ => "LYI5001",
    };
    json!({
        "code": code,
        "kind": format!("{:?}", error.kind),
        "message": error.to_string(),
        "span": error.span.map(|span| json!({
            "source_id": span.source_id().raw(),
            "start_byte": span.start(),
            "end_byte": span.end(),
        })),
    })
}

fn describe_profile(limits: &OperationLimits) -> Value {
    let execution = &limits.execution;
    let values = &execution.values;
    json!({
        "name": "qi_host_sdk::OperationLimits::default()",
        "deadline_configured": execution.execution.deadline.is_some(),
        "deadline_remaining_ms_at_start": execution.execution.deadline.map(|deadline|
            deadline.saturating_duration_since(Instant::now()).as_secs_f64() * 1000.0),
        "execution": {
            "max_instructions": execution.execution.max_instructions,
            "max_stdout_bytes": execution.execution.max_stdout_bytes,
            "max_string_bytes": execution.execution.max_string_bytes,
            "max_call_depth": execution.max_call_depth,
            "max_operand_slots": execution.max_operand_slots,
            "max_frame_slots": execution.max_frame_slots,
            "max_workspace_bytes": execution.max_workspace_bytes,
            "max_work": execution.max_work,
        },
        "values": {
            "max_string_bytes": values.max_string_bytes,
            "max_logical_nodes": values.max_logical_nodes,
            "max_logical_slots": values.max_logical_slots,
            "max_logical_string_bytes": values.max_logical_string_bytes,
            "max_depth": values.max_depth,
            "max_stored_nodes": values.max_stored_nodes,
            "max_stored_slots": values.max_stored_slots,
            "max_stored_string_bytes": values.max_stored_string_bytes,
            "max_reference_copies": values.max_reference_copies,
            "max_work": values.max_work,
        },
        "lists": {
            "max_list_elements": limits.lists.max_list_elements,
            "max_array_request_bytes": limits.lists.max_array_request_bytes,
            "checkpoint_batch_elements": limits.lists.checkpoint_batch_elements,
        },
    })
}

fn read_artifact(path: &Path) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let file = File::open(path)?;
    if file.metadata()?.len() > MAX_FILE_BYTES {
        return Err("artifact exceeds the 32 MiB decoder file limit".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err("artifact grew beyond the 32 MiB decoder file limit".into());
    }
    Ok(bytes)
}

fn measure(path: &Path) -> (Value, bool) {
    let total_clock = Instant::now();
    let mut report = json!({
        "measurement_format_version": 1,
        "requirements_version": 382,
        "change_event": 381,
        "artifact": path.to_string_lossy(),
        "artifact_format_version": null,
        "bytecode_version": null,
        "schema": null,
        "stage": "read",
        "outcome": "input_error",
        "error": null,
        "elapsed_ms": {"read": null, "decode": null, "run": null, "total": null},
        "usage": {"codec": null, "execution": null, "values": null, "lists": null},
        "profile": null,
    });
    let read_clock = Instant::now();
    let bytes = match read_artifact(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            report["error"] = json!({"kind": "input", "message": error.to_string()});
            report["elapsed_ms"]["read"] = json!(read_clock.elapsed().as_secs_f64() * 1000.0);
            report["elapsed_ms"]["total"] = json!(total_clock.elapsed().as_secs_f64() * 1000.0);
            return (report, false);
        }
    };
    report["elapsed_ms"]["read"] = json!(read_clock.elapsed().as_secs_f64() * 1000.0);
    report["artifact_bytes"] = json!(bytes.len());
    report["artifact_format_version"] = json!(bytes
        .get(6..8)
        .map(|version| u16::from_le_bytes([version[0], version[1]])));
    let policy = DecodePolicy::new();
    report["decoder_policy"] = policy.describe();
    report["stage"] = json!("decode");
    let decode_clock = Instant::now();
    let decoded = match decode_artifact(&bytes, &policy.options()) {
        Ok(decoded) => decoded,
        Err(error) => {
            report["outcome"] = json!("decode_error");
            report["error"] = json!({"kind": format!("{:?}", error.kind), "offset": error.offset, "message": error.to_string()});
            report["usage"]["codec"] = codec_usage(error.usage);
            report["elapsed_ms"]["decode"] = json!(decode_clock.elapsed().as_secs_f64() * 1000.0);
            report["elapsed_ms"]["total"] = json!(total_clock.elapsed().as_secs_f64() * 1000.0);
            return (report, false);
        }
    };
    report["elapsed_ms"]["decode"] = json!(decode_clock.elapsed().as_secs_f64() * 1000.0);
    report["usage"]["codec"] = codec_usage(decoded.usage);
    report["artifact_sources"] = json!(decoded
        .metadata
        .sources
        .iter()
        .map(|source| json!({
            "id": source.id.raw(), "path": source.path, "utf8_bytes": source.utf8_bytes,
        }))
        .collect::<Vec<_>>());
    let verified = match decoded.program {
        DecodedProgram::Typed(verified) => verified,
        DecodedProgram::Legacy(_) | DecodedProgram::Application(_) => {
            report["outcome"] = json!("unsupported_profile");
            report["error"] = json!({"kind": "profile", "message": "measurement expects a verified Typed artifact"});
            report["elapsed_ms"]["total"] = json!(total_clock.elapsed().as_secs_f64() * 1000.0);
            return (report, false);
        }
    };
    let program = verified.program();
    report["bytecode_version"] = json!(program.version);
    report["functions"] = json!(program.functions.len());
    report["schema"] = json!({
        "present": program.schema().is_some(),
        "version": null,
        "version_source": "schema has no separate public version; encoding is governed by artifact_format_version",
        "declarations": program.schema().map_or(0, |schema| schema.declaration_count()),
        "list_types": program.schema().map_or(0, |schema| schema.list_type_count()),
    });
    let limits = OperationLimits::default();
    report["profile"] = describe_profile(&limits);
    report["stage"] = json!("run");
    let run_clock = Instant::now();
    let execution = run_checked_with_lists(&verified, &limits.execution, &limits.lists);
    report["elapsed_ms"]["run"] = json!(run_clock.elapsed().as_secs_f64() * 1000.0);
    let succeeded = match execution {
        Ok(result) => {
            report["outcome"] = json!("ok");
            report["stdout"] = json!(result.execution.stdout);
            report["return_value_present"] = json!(result.execution.return_value.is_some());
            report["usage"]["execution"] = execution_usage(result.execution.execution_usage);
            report["usage"]["values"] = value_usage(result.execution.value_usage);
            report["usage"]["lists"] = list_usage(result.list_usage);
            true
        }
        Err(failure) => {
            report["outcome"] = json!("runtime_error");
            report["error"] = runtime_error(&failure.error);
            report["usage"]["execution"] = execution_usage(failure.error.execution_usage);
            report["usage"]["values"] = value_usage(failure.error.value_usage);
            report["usage"]["lists"] = list_usage(failure.list_usage);
            false
        }
    };
    report["stage"] = json!("complete");
    report["elapsed_ms"]["total"] = json!(total_clock.elapsed().as_secs_f64() * 1000.0);
    (report, succeeded)
}

fn main() {
    let arguments = std::env::args_os().skip(1).collect::<Vec<_>>();
    if arguments.len() != 1 {
        eprintln!("usage: map_profile <typed-artifact.lybc>");
        std::process::exit(2);
    }
    let (report, succeeded) = measure(Path::new(&arguments[0]));
    println!("{report}");
    if !succeeded {
        std::process::exit(1);
    }
}
