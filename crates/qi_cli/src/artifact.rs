//! Shared latest-version encoding, checked consumption and runtime packages.

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use lyi_build::{
    decode_artifact, encode_latest_artifact, encode_v16_artifact, ArtifactMemberSpans,
    ArtifactMetadata, ArtifactSource, ArtifactTypeSpans, CodecAbort, CodecControl, CodecLimits,
    CodecOptions, DecodedProgram, LATEST_ARTIFACT_FORMAT_VERSION, V16_ARTIFACT_FORMAT_VERSION,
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
                max_saved_state_slots: 4_000_000,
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

pub(crate) fn encode_verified_bytes(
    verified: &VerifiedProgram,
    map: &SourceMap,
) -> Result<Vec<u8>, CliError> {
    encode_latest_artifact(verified, &metadata(verified, map), &Policy::new().options())
        .map_err(|error| problem(error.to_string()))
}

pub(crate) fn decode_verified_bytes(bytes: &[u8]) -> Result<VerifiedProgram, CliError> {
    let policy = Policy::new();
    let decoded = decode_artifact(bytes, &policy.options())
        .map_err(|error| problem(error.to_string()))?;
    match decoded.program {
        DecodedProgram::Typed(program) | DecodedProgram::Application(program) => Ok(program),
        DecodedProgram::Legacy(_) => Err(problem("legacy artifact cannot decode as typed cache")),
    }
}

fn compile(
    file: Option<&Path>,
    no_dce: bool,
    artifact_version: Option<u16>,
) -> Result<(String, Vec<u8>, Value), CliError> {
    let target_ver = artifact_version.unwrap_or(LATEST_ARTIFACT_FORMAT_VERSION);
    if target_ver != V16_ARTIFACT_FORMAT_VERSION && target_ver != LATEST_ARTIFACT_FORMAT_VERSION {
        return Err(CliError::Usage(format!(
            "unsupported `--artifact-version {target_ver}`; expected {V16_ARTIFACT_FORMAT_VERSION} or {LATEST_ARTIFACT_FORMAT_VERSION}"
        )));
    }
    let (pkg_name, loaded, manifests) = match file {
        Some(path) => {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| crate::is_valid_project_name(s))
                .unwrap_or("program")
                .to_owned();
            (stem, crate::load_single_file(path)?, Vec::new())
        }
        None => {
            let package = project::load(Path::new("."))?;
            (
                package.name,
                project::register(package.sources),
                package.manifests,
            )
        }
    };
    let dce = crate::cache::effective_dce(no_dce, qi_frontend::DcePolicy::PruneQiStd);
    let emit_rodata_ac = target_ver != V16_ARTIFACT_FORMAT_VERSION;
    let analyzed = crate::analyze_loaded_project_with_dce_and_compat(loaded, dce, emit_rodata_ac)?;
    let verified = prepare(&analyzed)?;
    let meta = metadata(&verified, &analyzed.map);
    let policy = Policy::new();
    let bytes = if target_ver == V16_ARTIFACT_FORMAT_VERSION {
        encode_v16_artifact(&verified, &meta, &policy.options())
    } else {
        encode_latest_artifact(&verified, &meta, &policy.options())
    }
    .map_err(|error| problem(error.to_string()))?;
    let sources: Vec<_> = (0..analyzed.map.len()).map(|index| {
        let source = analyzed.map.source(SourceId::new(index as u32)).expect("registered source");
        json!({"id": index, "path": source.name(), "text": source.text(), "sha256": fingerprint(source.text().as_bytes())})
    }).collect();
    let manifests: Vec<_> = manifests.iter().map(|(path, text)| {
        json!({"path": path, "text": text, "sha256": fingerprint(text.as_bytes())})
    }).collect();
    let identity = json!({
        "identity_version": 1, "package": pkg_name,
        "toolchain": format!("qi {}", env!("CARGO_PKG_VERSION")),
        "artifact_format": target_ver, "bytecode_version": lyi_bytecode::BYTECODE_VERSION,
        "artifact_sha256": fingerprint(&bytes), "sources": sources, "manifests": manifests,
    });
    Ok((pkg_name, bytes, identity))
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

pub(crate) fn build_with_options(
    file: Option<&Path>,
    output: Option<&Path>,
    no_dce: bool,
    artifact_version: Option<u16>,
) -> Result<String, CliError> {
    let (name, bytes, identity) = compile(file, no_dce, artifact_version)?;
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
    let (name, bytes, identity) = compile(None, false, None)?;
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

/// Compiles verified standalone scalar functions into a SHA-256-sealed `.qiaot`
/// native machine-code artifact (`qi build --native [FILE.qi] [--out PATH] [--c-header PATH] [--target host|aarch64-unix] [--json]`).
pub(crate) fn build_native(args: &[String]) -> Result<String, CliError> {
    let mut source_file: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut c_header_path: Option<PathBuf> = None;
    let mut target_arg: Option<String> = None;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--native" => {
                i += 1;
            }
            "--out" => {
                i += 1;
                let p = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi build --native --out` requires a path".into()))?;
                out_path = Some(PathBuf::from(p));
                i += 1;
            }
            "--c-header" => {
                i += 1;
                let p = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi build --native --c-header` requires a path".into())
                })?;
                c_header_path = Some(PathBuf::from(p));
                i += 1;
            }
            "--target" => {
                i += 1;
                let t = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi build --native --target` requires host or aarch64-unix".into())
                })?;
                target_arg = Some(t.clone());
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            arg if !arg.starts_with('-') && source_file.is_none() => {
                source_file = Some(PathBuf::from(arg));
                i += 1;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown `qi build --native` argument `{other}`"
                )));
            }
        }
    }

    let (module_name, verified) = if let Some(path) = &source_file {
        let text = fs::read_to_string(path).map_err(|e| {
            problem(format!("cannot read `{}`: {e}", path.display()))
        })?;
        let mut loaded = crate::load_standalone_source(&path.to_string_lossy(), text.clone());
        if !crate::ai_native::has_main_function(&text) {
            let entry_file = qi_frontend::QiSourceFile {
                name: "src/__qi_aot_entry.qi".to_owned(),
                text: "fun main() {}\n".to_owned(),
            };
            let id = loaded
                .map
                .add_source(entry_file.name.clone(), entry_file.text.clone());
            loaded.sources.push(crate::LoadedSource {
                file: entry_file,
                source_id: id,
            });
        }
        let analyzed = crate::analyze_loaded_project(loaded)?;
        let verified = prepare(&analyzed)?;
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("module")
            .to_owned();
        (stem, verified)
    } else {
        let package = project::load(Path::new("."))?;
        let analyzed = crate::analyze_loaded_project(project::register(package.sources))?;
        let verified = prepare(&analyzed)?;
        (package.name, verified)
    };

    let artifact = match target_arg.as_deref() {
        None | Some("host") => qi_jit::compile_to_aot(&verified).map_err(problem)?,
        Some("aarch64-unix") | Some("aarch64") => {
            qi_jit::compile_to_aot_for_target(&verified, qi_jit::AotTarget::AArch64Unix)
                .map_err(problem)?
        }
        Some(other) => {
            return Err(CliError::Usage(format!(
                "unsupported --target `{other}` (use `host` or `aarch64-unix`)"
            )));
        }
    };

    let raw_bytes = artifact.to_bytes();
    let default_out = PathBuf::from("target/qi").join(format!(
        "{module_name}-{}.qiaot",
        &artifact.sha256_hex[..16]
    ));
    let output = out_path.unwrap_or(default_out);
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .map_err(|e| problem(format!("cannot create `{}`: {e}", parent.display())))?;
    }
    fs::write(&output, &raw_bytes)
        .map_err(|e| problem(format!("cannot write `{}`: {e}", output.display())))?;

    if let Some(hdr_path) = &c_header_path {
        if let Some(parent) = hdr_path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .map_err(|e| problem(format!("cannot create `{}`: {e}", parent.display())))?;
        }
        let header = artifact.emit_c_header(&module_name);
        fs::write(hdr_path, header)
            .map_err(|e| problem(format!("cannot write `{}`: {e}", hdr_path.display())))?;
    }

    let exports_json: Vec<Value> = artifact
        .exports
        .iter()
        .map(|e| {
            json!({
                "name": e.name,
                "entry_offset": e.entry_offset,
                "params": e.param_types.iter().map(|t| t.qi_name()).collect::<Vec<_>>(),
                "return_type": e.return_type.qi_name(),
            })
        })
        .collect();

    if as_json {
        Ok(json!({
            "ok": true,
            "path": output.to_string_lossy(),
            "target": artifact.target.as_str(),
            "code_bytes": artifact.code.len(),
            "artifact_bytes": raw_bytes.len(),
            "sha256": artifact.sha256_hex,
            "exports": exports_json,
            "c_header": c_header_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        })
        .to_string())
    } else {
        let mut msg = format!(
            "built native AOT {} ({}, {} code bytes, {} export(s))\nsha256 {}",
            output.display(),
            artifact.target.as_str(),
            artifact.code.len(),
            artifact.exports.len(),
            artifact.sha256_hex
        );
        if let Some(hdr) = &c_header_path {
            msg.push_str(&format!("\nc-header {}", hdr.display()));
        }
        Ok(msg)
    }
}

/// Loads, verifies SHA-256 + target ABI, maps into W^X RX pages with zero compile latency,
/// and invokes a `.qiaot` native AOT function (`qi run-native FILE.qiaot [--function NAME] [--arg VAL ...] [--max-instructions N] [--timeout-ms N] [--json]`).
pub(crate) fn run_native(args: &[String]) -> Result<String, CliError> {
    let mut aot_path: Option<PathBuf> = None;
    let mut function_name: Option<String> = None;
    let mut raw_args: Vec<String> = Vec::new();
    let mut max_instructions: u64 = 1_000_000;
    let mut timeout_ms: u64 = 1_000;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--function" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi run-native --function` requires a name".into()))?;
                function_name = Some(v.clone());
                i += 1;
            }
            "--arg" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi run-native --arg` requires a value".into()))?;
                raw_args.push(v.clone());
                i += 1;
            }
            "--max-instructions" => {
                i += 1;
                let v = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi run-native --max-instructions` requires an integer".into())
                })?;
                max_instructions = v.parse::<u64>().map_err(|_| {
                    CliError::Usage(format!("invalid --max-instructions `{v}`"))
                })?;
                i += 1;
            }
            "--timeout-ms" => {
                i += 1;
                let v = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi run-native --timeout-ms` requires milliseconds".into())
                })?;
                timeout_ms = v
                    .parse::<u64>()
                    .map_err(|_| CliError::Usage(format!("invalid --timeout-ms `{v}`")))?;
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            arg if !arg.starts_with('-') && aot_path.is_none() => {
                aot_path = Some(PathBuf::from(arg));
                i += 1;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown `qi run-native` argument `{other}`"
                )));
            }
        }
    }

    let path = aot_path
        .ok_or_else(|| CliError::Usage("`qi run-native` requires a `.qiaot` file path".into()))?;
    let bytes = read_bounded(&path, 32 * 1_048_576)?;
    let load_start = std::time::Instant::now();
    let module = qi_jit::LoadedAotModule::load(&bytes).map_err(problem)?;
    let load_us = load_start.elapsed().as_micros() as u64;

    let selected = if let Some(name) = &function_name {
        module.artifact().find_export(name).ok_or_else(|| {
            CliError::Usage(format!(
                "function `{name}` is not exported by `{}`",
                path.display()
            ))
        })?
    } else if let Some(main_exp) = module.artifact().find_export("main") {
        main_exp
    } else if module.exports().len() == 1 {
        &module.exports()[0]
    } else {
        return Err(CliError::Usage(
            "`qi run-native` requires `--function NAME` when multiple functions are exported".into(),
        ));
    };

    if raw_args.len() != selected.param_types.len() {
        return Err(CliError::Usage(format!(
            "`{}` expects {} argument(s), got {}",
            selected.name,
            selected.param_types.len(),
            raw_args.len()
        )));
    }

    let mut limits = crate::checked_limits();
    limits.execution.max_instructions = max_instructions;
    limits.execution.deadline =
        Some(std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms));

    let mut vc = lyi_vm::ValueContext::scalar_only(limits.values);
    let mut parsed_args = Vec::with_capacity(raw_args.len());
    for (idx, (raw, ty)) in raw_args.iter().zip(selected.param_types.iter()).enumerate() {
        match ty {
            qi_jit::AotScalarType::Int => {
                let n = raw.parse::<i64>().map_err(|_| {
                    CliError::Usage(format!("argument #{idx} (`{raw}`) must be an Int"))
                })?;
                parsed_args.push(vc.integer(n).map_err(|e| problem(e.to_string()))?);
            }
            qi_jit::AotScalarType::Bool => {
                let b = match raw.as_str() {
                    "true" => true,
                    "false" => false,
                    _ => {
                        return Err(CliError::Usage(format!(
                            "argument #{idx} (`{raw}`) must be `true` or `false`"
                        )));
                    }
                };
                parsed_args.push(vc.boolean(b).map_err(|e| problem(e.to_string()))?);
            }
            qi_jit::AotScalarType::Float => {
                let f = raw.parse::<f64>().map_err(|_| {
                    CliError::Usage(format!("argument #{idx} (`{raw}`) must be a finite Float"))
                })?;
                let ff = lyi_hir::FiniteFloat::new(f).map_err(|_| {
                    CliError::Usage(format!("argument #{idx} (`{raw}`) must be a finite Float"))
                })?;
                parsed_args.push(vc.float(ff).map_err(|e| problem(e.to_string()))?);
            }
            qi_jit::AotScalarType::Unit => {}
        }
    }

    let exec_start = std::time::Instant::now();
    let exec = module
        .invoke_export(selected, &parsed_args, &limits)
        .map_err(|err| crate::checked_error(&SourceMap::new(), &err))?;
    let exec_us = exec_start.elapsed().as_micros() as u64;

    let (value_json, value_str) = match (&selected.return_type, &exec.return_value) {
        (qi_jit::AotScalarType::Unit, _) | (_, None) => (Value::Null, "()".to_owned()),
        (qi_jit::AotScalarType::Int, Some(v)) => {
            let n = vc.as_int(v).map_err(|e| problem(e.to_string()))?;
            (json!(n), n.to_string())
        }
        (qi_jit::AotScalarType::Bool, Some(v)) => {
            let b = vc.as_bool(v).map_err(|e| problem(e.to_string()))?;
            (json!(b), b.to_string())
        }
        (qi_jit::AotScalarType::Float, Some(v)) => {
            let f = vc.as_float(v).map_err(|e| problem(e.to_string()))?.get();
            (json!(f), f.to_string())
        }
    };

    if as_json {
        Ok(json!({
            "ok": true,
            "function": selected.name,
            "target": module.artifact().target.as_str(),
            "sha256": module.artifact().sha256_hex,
            "value": value_json,
            "instructions": exec.instructions_executed,
            "load_us": load_us,
            "exec_us": exec_us,
        })
        .to_string())
    } else {
        Ok(value_str)
    }
}
