//! Shared latest-version encoding, checked consumption and runtime packages.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use lyi_build::{
    decode_artifact, encode_latest_artifact, ArtifactMemberSpans, ArtifactMetadata, ArtifactSource,
    ArtifactTypeSpans, CodecAbort, CodecControl, CodecLimits, CodecOptions, DecodedProgram,
    LATEST_ARTIFACT_FORMAT_VERSION,
};
use lyi_bytecode::{
    lower_typed_program_for_preparation, prepare_program, schema::*, PreparationLimits,
    TypedLoweringOptions, VerifiedProgram,
};
use lyi_diagnostics::{SourceId, SourceMap, Span};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::{project, shared_diagnostic, AnalyzedProject, CliError};

pub(crate) fn fingerprint(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn problem(message: impl Into<String>) -> CliError {
    CliError::InvalidProject(message.into())
}

struct Continue;
impl CodecControl for Continue {
    fn observe(&self, _: u64) -> Result<(), CodecAbort> {
        Ok(())
    }
}

struct Policy {
    codec: CodecLimits,
    schema: SchemaLimits,
    lists: ListSchemaLimits,
    preparation: PreparationLimits,
}

impl Policy {
    fn new() -> Self {
        Self {
            codec: CodecLimits {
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
        }
    }

    fn options(&self) -> CodecOptions<'_> {
        CodecOptions {
            limits: &self.codec,
            schema: &self.schema,
            lists: &self.lists,
            preparation: &self.preparation,
            control: &Continue,
        }
    }
}

pub(crate) fn prepare(analyzed: &AnalyzedProject) -> Result<VerifiedProgram, CliError> {
    let bytecode = lower_typed_program_for_preparation(
        &analyzed.program,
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
            lyi_bytecode::BytecodeLoweringError::Typed { span, .. } => *span,
            _ => None,
        };
        shared_diagnostic(&analyzed.map, "LYI0009", error.to_string(), span)
    })?;
    prepare_program(bytecode, &Policy::new().preparation)
        .map_err(|error| shared_diagnostic(&analyzed.map, "LYI0009", error.to_string(), error.span))
}

fn metadata(program: &VerifiedProgram, map: &SourceMap) -> ArtifactMetadata {
    let unknown = Span::empty(SourceId::new(u32::MAX), 0);
    let types = program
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
    let sources = (0..map.len())
        .map(|index| {
            let id = SourceId::new(index as u32);
            let source = map.source(id).expect("registered source");
            ArtifactSource {
                id,
                path: source.name().to_owned(),
                utf8_bytes: source.len_bytes() as u32,
            }
        })
        .collect();
    ArtifactMetadata { sources, types }
}

fn compile() -> Result<(String, Vec<u8>, Value), CliError> {
    let package = project::load(Path::new("."))?;
    let analyzed = crate::analyze_loaded_project(project::register(package.sources))?;
    let verified = prepare(&analyzed)?;
    let bytes = encode_latest_artifact(
        &verified,
        &metadata(&verified, &analyzed.map),
        &Policy::new().options(),
    )
    .map_err(|error| problem(error.to_string()))?;
    let sources: Vec<_> = (0..analyzed.map.len()).map(|index| {
        let source = analyzed.map.source(SourceId::new(index as u32)).expect("registered source");
        json!({"id": index, "path": source.name(), "text": source.text(), "sha256": fingerprint(source.text().as_bytes())})
    }).collect();
    let manifests: Vec<_> = package.manifests.iter().map(|(path, text)| {
        json!({"path": path, "text": text, "sha256": fingerprint(text.as_bytes())})
    }).collect();
    let identity = json!({
        "identity_version": 1, "package": package.name,
        "toolchain": format!("qi {}", env!("CARGO_PKG_VERSION")),
        "artifact_format": LATEST_ARTIFACT_FORMAT_VERSION, "bytecode_version": lyi_bytecode::BYTECODE_VERSION,
        "artifact_sha256": fingerprint(&bytes), "sources": sources, "manifests": manifests,
    });
    Ok((package.name, bytes, identity))
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), CliError> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|error| problem(format!("cannot create `{}`: {error}", path.display())))?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(problem(format!(
            "cannot write `{}`: {error}",
            path.display()
        )));
    }
    Ok(())
}

fn identity_path(path: &Path) -> PathBuf {
    path.with_extension("qi.json")
}

fn publish(path: &Path, bytes: &[u8], identity: &Value) -> Result<(), CliError> {
    let identity_path = identity_path(path);
    if path == identity_path || identity_path.exists() {
        return Err(problem(format!(
            "artifact identity `{}` already exists or conflicts with output",
            identity_path.display()
        )));
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .map_err(|error| problem(format!("cannot create `{}`: {error}", parent.display())))?;
    }
    write_new(path, bytes)?;
    let text = serde_json::to_vec_pretty(identity).map_err(|error| problem(error.to_string()))?;
    if let Err(error) = write_new(&identity_path, &text) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn build(output: Option<&Path>) -> Result<String, CliError> {
    let (name, bytes, identity) = compile()?;
    let source_identity =
        serde_json::to_vec_pretty(&identity).map_err(|error| problem(error.to_string()))?;
    let digest = fingerprint(&source_identity);
    let default = PathBuf::from("target/qi").join(format!("{name}-{}.lybc", &digest[..16]));
    let use_cache = output.is_none();
    let output = output.unwrap_or(&default);
    if use_cache && output.exists() {
        if read_bounded(output, 32 * 1_048_576)? != bytes
            || read_bounded(&identity_path(output), 32 * 1_048_576)? != source_identity
        {
            return Err(problem(format!(
                "cached artifact `{}` has inconsistent content",
                output.display()
            )));
        }
        return Ok(format!(
            "built {} (verified cache)\nsha256 {}",
            output.display(),
            fingerprint(&bytes)
        ));
    }
    publish(output, &bytes, &identity)?;
    Ok(format!(
        "built {}\nsha256 {}",
        output.display(),
        fingerprint(&bytes)
    ))
}

fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, CliError> {
    let file = fs::File::open(path)
        .map_err(|error| problem(format!("cannot read `{}`: {error}", path.display())))?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| problem(error.to_string()))?;
    if bytes.len() as u64 > max {
        return Err(problem(format!("`{}` exceeds {max} bytes", path.display())));
    }
    Ok(bytes)
}

fn source_map(
    path: &Path,
    bytes: &[u8],
    metadata: &ArtifactMetadata,
) -> Result<SourceMap, CliError> {
    let identity_path = identity_path(path);
    if !identity_path.exists() {
        return Ok(SourceMap::new());
    }
    let identity: Value = serde_json::from_slice(&read_bounded(&identity_path, 32 * 1_048_576)?)
        .map_err(|error| problem(format!("invalid artifact identity: {error}")))?;
    let version_at = lyi_build::ARTIFACT_MAGIC.len();
    let envelope_version = u16::from_le_bytes([bytes[version_at], bytes[version_at + 1]]);
    if identity["identity_version"] != 1
        || identity["artifact_format"].as_u64() != Some(envelope_version as u64)
        || identity["artifact_sha256"].as_str() != Some(fingerprint(bytes).as_str())
    {
        return Err(problem(
            "artifact identity version or SHA256 does not match",
        ));
    }
    let sources = identity["sources"]
        .as_array()
        .ok_or_else(|| problem("identity.sources must be an array"))?;
    if sources.len() != metadata.sources.len() {
        return Err(problem("identity source count does not match artifact"));
    }
    let mut map = SourceMap::new();
    for (index, (source, declared)) in sources.iter().zip(&metadata.sources).enumerate() {
        let text = source["text"]
            .as_str()
            .ok_or_else(|| problem("identity source text is missing"))?;
        let name = source["path"]
            .as_str()
            .ok_or_else(|| problem("identity source path is missing"))?;
        if source["id"].as_u64() != Some(index as u64)
            || declared.id.raw() as usize != index
            || name != declared.path
            || text.len() != declared.utf8_bytes as usize
            || source["sha256"].as_str() != Some(fingerprint(text.as_bytes()).as_str())
        {
            return Err(problem("artifact source identity does not match metadata"));
        }
        map.add_source(name, text);
    }
    Ok(map)
}

pub(crate) fn run_artifact(path: &Path) -> Result<String, CliError> {
    let policy = Policy::new();
    let bytes = read_bounded(path, policy.codec.max_file_bytes)?;
    let decoded =
        decode_artifact(&bytes, &policy.options()).map_err(|error| problem(error.to_string()))?;
    let map = source_map(path, &bytes, &decoded.metadata)?;
    match decoded.program {
        DecodedProgram::Typed(program) => crate::execute_prepared(&program, &map),
        DecodedProgram::Legacy(program) => {
            // The shared decoder verifies legacy scalar artifacts. The bounded
            // legacy interpreter also supports polymorphic old signatures.
            lyi_vm::Vm::default()
                .run_with_limits(program.program(), &crate::checked_limits().execution)
                .map(|execution| execution.stdout)
                .map_err(|error| CliError::Runtime {
                    rendered: crate::render_runtime_error(&map, &error),
                })
        }
        DecodedProgram::Application(_) => Err(problem(
            "Application artifacts require the application capability host",
        )),
    }
}

pub(crate) fn pack(output: Option<&Path>) -> Result<String, CliError> {
    let (name, bytes, identity) = compile()?;
    let executable = std::env::current_exe().map_err(|error| problem(error.to_string()))?;
    let runner = read_bounded(&executable, 512 * 1_048_576)?;
    let default = PathBuf::from("dist").join(&name);
    let output = output.unwrap_or(&default);
    if let Some(parent) = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).map_err(|error| problem(error.to_string()))?;
    }
    fs::create_dir(output).map_err(|error| {
        problem(format!(
            "package directory `{}` must be new: {error}",
            output.display()
        ))
    })?;
    let runner_name = if cfg!(windows) {
        "qi-runner.exe"
    } else {
        "qi-runner"
    };
    let result: Result<(), CliError> = (|| {
        publish(&output.join("program.lybc"), &bytes, &identity)?;
        write_new(&output.join(runner_name), &runner)?;
        fs::set_permissions(
            output.join(runner_name),
            fs::metadata(&executable)
                .map_err(|error| problem(error.to_string()))?
                .permissions(),
        )
        .map_err(|error| problem(error.to_string()))?;
        let manifest = json!({"package_version": 1, "name": name, "os": std::env::consts::OS,
            "architecture": std::env::consts::ARCH, "runner": runner_name, "runner_sha256": fingerprint(&runner),
            "artifact": "program.lybc", "artifact_sha256": fingerprint(&bytes), "identity": "program.qi.json"});
        write_new(
            &output.join("package.json"),
            &serde_json::to_vec_pretty(&manifest).map_err(|error| problem(error.to_string()))?,
        )?;
        if cfg!(windows) {
            write_new(&output.join("run.cmd"), b"@echo off\r\n\"%~dp0qi-runner.exe\" run-artifact \"%~dp0program.lybc\"\r\nexit /b %errorlevel%\r\n")?;
        } else {
            write_new(&output.join("run.sh"), b"#!/bin/sh\nHERE=$(CDPATH= cd -- \"$(dirname -- \"$0\")\" && pwd)\nexec \"$HERE/qi-runner\" run-artifact \"$HERE/program.lybc\"\n")?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(output.join("run.sh"), fs::Permissions::from_mode(0o755))
                .map_err(|error| problem(error.to_string()))?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        return Err(problem(format!(
            "package incomplete at `{}`: {}",
            output.display(),
            error.render()
        )));
    }
    Ok(format!(
        "packed {} for {}-{}",
        output.display(),
        std::env::consts::OS,
        std::env::consts::ARCH
    ))
}
