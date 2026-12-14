//! Signed rule cartridge CLI (`qi cartridge keygen|sign|verify`) and enterprise project templates.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use qi_frontend::QiSourceFile;
use qi_host_sdk::{
    cartridge_v2::{
        pack_qicart_v2_from_artifact, verify_qicart_v2, QicartBuildMeta, QicartV2,
        QicartVerifyPolicy, QICART_V2_FORMAT,
    },
    governance::{sign_artifact_envelope, SignedRuleEnvelope},
    Program, StdAttachmentMode,
};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::json;

use crate::{project, CliError};

fn usage(msg: impl Into<String>) -> CliError {
    CliError::Usage(msg.into())
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn decode_hex_str(text: &str) -> Result<Vec<u8>, CliError> {
    let trimmed = text.trim();
    if trimmed.is_empty()
        || trimmed.len() % 2 != 0
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b) || (b'A'..=b'F').contains(&b))
    {
        return Err(CliError::InvalidProject(
            "expected valid non-empty hexadecimal key or payload bytes".into(),
        ));
    }
    (0..trimmed.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&trimmed[i..i + 2], 16)
                .map_err(|_| CliError::InvalidProject("invalid hex byte".into()))
        })
        .collect()
}

fn write_file_checked(path: &Path, content: &[u8], force: bool) -> Result<(), CliError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(|err| {
            CliError::InvalidProject(format!("cannot create `{}`: {err}", parent.display()))
        })?;
    }
    let mut opts = OpenOptions::new();
    opts.write(true);
    if force {
        opts.create(true).truncate(true);
    } else {
        opts.create_new(true);
    }
    let mut file = opts.open(path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            CliError::AlreadyExists(format!(
                "`{}` already exists (pass `--force` to overwrite)",
                path.display()
            ))
        } else {
            CliError::InvalidProject(format!("cannot create `{}`: {err}", path.display()))
        }
    })?;
    file.write_all(content)
        .and_then(|_| file.sync_all())
        .map_err(|err| CliError::InvalidProject(format!("cannot write `{}`: {err}", path.display())))
}

pub(crate) fn dispatch(action: &str, args: &[String]) -> Result<String, CliError> {
    match action {
        "keygen" => cmd_keygen(args),
        "sign" => cmd_sign(args),
        "pack" => cmd_pack_v2(args),
        "inspect" => cmd_inspect_v2(args),
        "verify" => cmd_verify(args),
        other => Err(usage(format!(
            "unknown `qi cartridge` subcommand `{other}`; expected `keygen`, `sign`, `pack`, `inspect`, or `verify`"
        ))),
    }
}

fn cmd_keygen(args: &[String]) -> Result<String, CliError> {
    let mut priv_path: Option<PathBuf> = None;
    let mut pub_path: Option<PathBuf> = None;
    let mut force = false;
    let mut json_output = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--private" => {
                i += 1;
                priv_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| usage("`qi cartridge keygen --private` requires a path"))?,
                ));
            }
            "--public" => {
                i += 1;
                pub_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| usage("`qi cartridge keygen --public` requires a path"))?,
                ));
            }
            "--force" => force = true,
            "--json" => json_output = true,
            other => return Err(usage(format!("unknown `qi cartridge keygen` flag `{other}`"))),
        }
        i += 1;
    }

    let priv_path =
        priv_path.ok_or_else(|| usage("`qi cartridge keygen` requires `--private <FILE>`"))?;
    let pub_path =
        pub_path.ok_or_else(|| usage("`qi cartridge keygen` requires `--public <FILE>`"))?;
    if priv_path == pub_path {
        return Err(usage("`--private` and `--public` paths must be distinct"));
    }

    let rng = SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| CliError::InvalidProject("failed to generate Ed25519 key pair".into()))?;
    let keypair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| CliError::InvalidProject("failed to parse generated Ed25519 key".into()))?;
    let priv_hex = encode_hex(pkcs8.as_ref());
    let pub_hex = encode_hex(keypair.public_key().as_ref());

    write_file_checked(&priv_path, format!("{priv_hex}\n").as_bytes(), force)?;
    if let Err(err) = write_file_checked(&pub_path, format!("{pub_hex}\n").as_bytes(), force) {
        let _ = fs::remove_file(&priv_path);
        return Err(err);
    }

    if json_output {
        Ok(json!({
            "ok": true,
            "private_path": priv_path.display().to_string(),
            "public_path": pub_path.display().to_string(),
            "public_key_hex": pub_hex,
        })
        .to_string())
    } else {
        Ok(format!(
            "generated Ed25519 cartridge key pair\n  private: {}\n  public:  {}\n  pubkey:  {pub_hex}",
            priv_path.display(),
            pub_path.display()
        ))
    }
}

fn parse_std_mode(raw: &str) -> Result<StdAttachmentMode, CliError> {
    match raw {
        "auto" => Ok(StdAttachmentMode::Auto),
        "all" => Ok(StdAttachmentMode::All),
        "none" => Ok(StdAttachmentMode::None),
        other => Err(usage(format!(
            "invalid `--include-std` value `{other}`; expected `auto`, `all`, or `none`"
        ))),
    }
}

fn cmd_sign(args: &[String]) -> Result<String, CliError> {
    let mut tenant: Option<String> = None;
    let mut version: Option<String> = None;
    let mut sign_key: Option<PathBuf> = None;
    let mut publisher_dir: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut artifact_path: Option<PathBuf> = None;
    let mut project_dir: Option<PathBuf> = None;
    let mut source_paths: Vec<PathBuf> = Vec::new();
    let mut std_mode = StdAttachmentMode::Auto;
    let mut artifact_version: Option<u16> = None;
    let mut force = false;
    let mut json_output = false;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, name: &str| -> Result<String, CliError> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| usage(format!("`qi cartridge sign {name}` requires a value")))
        };
        match flag {
            "--tenant" => tenant = Some(next_val(&mut i, "--tenant")?),
            "--version" => version = Some(next_val(&mut i, "--version")?),
            "--sign-key" => sign_key = Some(PathBuf::from(next_val(&mut i, "--sign-key")?)),
            "--publisher" => publisher_dir = Some(PathBuf::from(next_val(&mut i, "--publisher")?)),
            "--out" => out_path = Some(PathBuf::from(next_val(&mut i, "--out")?)),
            "--artifact" => artifact_path = Some(PathBuf::from(next_val(&mut i, "--artifact")?)),
            "--project" => project_dir = Some(PathBuf::from(next_val(&mut i, "--project")?)),
            "--source" => source_paths.push(PathBuf::from(next_val(&mut i, "--source")?)),
            "--include-std" => std_mode = parse_std_mode(&next_val(&mut i, "--include-std")?)?,
            "--artifact-version" => {
                let raw = next_val(&mut i, "--artifact-version")?;
                let parsed = raw.parse::<u16>().map_err(|_| {
                    usage(format!("invalid `--artifact-version` `{raw}`; expected 16 or 17"))
                })?;
                if parsed != 16 && parsed != 17 {
                    return Err(usage(format!(
                        "unsupported `--artifact-version {parsed}`; expected 16 or 17"
                    )));
                }
                artifact_version = Some(parsed);
            }
            "--force" => force = true,
            "--json" => json_output = true,
            other => return Err(usage(format!("unknown `qi cartridge sign` flag `{other}`"))),
        }
        i += 1;
    }

    let tenant = tenant.ok_or_else(|| usage("`qi cartridge sign` requires `--tenant <ID>`"))?;
    let version = version.ok_or_else(|| usage("`qi cartridge sign` requires `--version <VER>`"))?;
    if sign_key.is_some() && publisher_dir.is_some() {
        return Err(usage("`--sign-key` and `--publisher` are mutually exclusive"));
    }
    if sign_key.is_none() && publisher_dir.is_none() {
        return Err(usage(
            "`qi cartridge sign` requires `--sign-key <PRIV_FILE>` or `--publisher <DIR>`",
        ));
    }
    let out_path =
        out_path.ok_or_else(|| usage("`qi cartridge sign` requires `--out <ENVELOPE.json>`"))?;

    let mut modes = 0;
    if artifact_path.is_some() {
        modes += 1;
    }
    if !source_paths.is_empty() {
        modes += 1;
    }
    if project_dir.is_some() {
        modes += 1;
    }
    if modes > 1 {
        return Err(usage(
            "`--artifact`, `--source`, and `--project` are mutually exclusive",
        ));
    }

    let (program, artifact_bytes) = if let Some(path) = artifact_path {
        let bytes = fs::read(&path).map_err(|err| {
            CliError::InvalidProject(format!("cannot read artifact `{}`: {err}", path.display()))
        })?;
        let prog = Program::from_artifact_bytes(&bytes).map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        (prog, bytes)
    } else if !source_paths.is_empty() {
        let mut files = Vec::with_capacity(source_paths.len());
        for p in &source_paths {
            let text = fs::read_to_string(p).map_err(|err| {
                CliError::InvalidProject(format!("cannot read source `{}`: {err}", p.display()))
            })?;
            files.push(QiSourceFile {
                name: p.to_string_lossy().replace('\\', "/"),
                text,
            });
        }
        let force_v16 = artifact_version == Some(16);
        let prog = if force_v16 {
            Program::compile_with_std_v16_compat(&files, std_mode)
        } else {
            Program::compile_with_std(&files, std_mode)
        }
        .map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        let bytes = if force_v16 {
            prog.to_v16_artifact_bytes()
        } else {
            prog.to_artifact_bytes()
        }
        .map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        (prog, bytes)
    } else {
        let dir = project_dir.unwrap_or_else(|| PathBuf::from("."));
        let package = project::load(&dir)?;
        let effective_std = if package.name == "qi_std"
            || package
                .sources
                .iter()
                .any(|s| s.name.starts_with("deps/qi_std/"))
        {
            StdAttachmentMode::None
        } else {
            std_mode
        };
        let force_v16 = artifact_version == Some(16);
        let prog = if force_v16 {
            Program::compile_with_std_v16_compat(&package.sources, effective_std)
        } else {
            Program::compile_with_std(&package.sources, effective_std)
        }
        .map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        let bytes = if force_v16 {
            prog.to_v16_artifact_bytes()
        } else {
            prog.to_artifact_bytes()
        }
        .map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        (prog, bytes)
    };

    let (priv_bytes, signer_key_id) = if let Some(pub_dir) = publisher_dir {
        let (pk8, _, key_id) = crate::release::load_publisher_active_signer(&pub_dir)?;
        (pk8, Some(key_id))
    } else {
        let key_path = sign_key.expect("checked above");
        let raw_key = fs::read_to_string(&key_path).map_err(|err| {
            CliError::InvalidProject(format!(
                "cannot read signing key `{}`: {err}",
                key_path.display()
            ))
        })?;
        (decode_hex_str(&raw_key)?, None)
    };

    let envelope = sign_artifact_envelope(&priv_bytes, &tenant, &version, &artifact_bytes)
        .map_err(CliError::InvalidProject)?;
    let encoded = serde_json::to_string_pretty(&envelope)
        .map_err(|err| CliError::InvalidProject(err.to_string()))?;
    write_file_checked(&out_path, format!("{encoded}\n").as_bytes(), force)?;

    let verified_prog = Program::from_artifact_bytes(&artifact_bytes).map_err(|err| {
        CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        }
    })?;

    if json_output {
        Ok(json!({
            "ok": true,
            "tenant_id": tenant,
            "rule_version": version,
            "payload_kind": envelope.payload_kind,
            "artifact_bytes": artifact_bytes.len(),
            "artifact_sha256": verified_prog.sha256(),
            "source_sha256": program.sha256(),
            "signer_key_id": signer_key_id,
            "out": out_path.display().to_string(),
        })
        .to_string())
    } else {
        Ok(format!(
            "signed rule cartridge `{}` -> {}\n  tenant={} version={} artifact_bytes={} sha256={}{}",
            version,
            out_path.display(),
            tenant,
            version,
            artifact_bytes.len(),
            verified_prog.sha256(),
            signer_key_id
                .as_deref()
                .map(|id| format!(" signer_key_id={id}"))
                .unwrap_or_default()
        ))
    }
}

fn cmd_verify(args: &[String]) -> Result<String, CliError> {
    let mut env_path: Option<PathBuf> = None;
    let mut pub_spec: Option<String> = None;
    let mut trust_root: Option<PathBuf> = None;
    let mut keys_path: Option<PathBuf> = None;
    let mut expected_source: Option<String> = None;
    let mut min_version_seq: u64 = 0;
    let mut allowed_permissions: Option<Vec<String>> = None;
    let mut revoked_key_ids: Vec<String> = Vec::new();
    let mut json_output = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--envelope" | "--file" => {
                i += 1;
                env_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| usage("`qi cartridge verify --envelope` requires a path"))?,
                ));
            }
            "--public-key" => {
                i += 1;
                pub_spec = Some(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| usage("`qi cartridge verify --public-key` requires a path or hex"))?,
                );
            }
            "--trust-root" => {
                i += 1;
                trust_root = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| usage("`qi cartridge verify --trust-root` requires a path"))?,
                ));
            }
            "--keys" => {
                i += 1;
                keys_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| usage("`qi cartridge verify --keys` requires a path"))?,
                ));
            }
            "--source" => {
                i += 1;
                expected_source = Some(
                    args.get(i)
                        .cloned()
                        .ok_or_else(|| usage("`qi cartridge verify --source` requires a URL"))?,
                );
            }
            "--min-version-seq" => {
                i += 1;
                let raw = args.get(i).ok_or_else(|| usage("`--min-version-seq` requires u64"))?;
                min_version_seq = raw
                    .parse::<u64>()
                    .map_err(|_| usage(format!("invalid `--min-version-seq` `{raw}`")))?;
            }
            "--allowed-permissions" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or_else(|| usage("`--allowed-permissions` requires comma-separated list"))?;
                allowed_permissions = Some(
                    raw.split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty())
                        .collect(),
                );
            }
            "--revoked-key-ids" => {
                i += 1;
                let raw = args
                    .get(i)
                    .ok_or_else(|| usage("`--revoked-key-ids` requires comma-separated list"))?;
                revoked_key_ids.extend(
                    raw.split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                );
            }
            "--json" => json_output = true,
            other => return Err(usage(format!("unknown `qi cartridge verify` flag `{other}`"))),
        }
        i += 1;
    }

    let env_path =
        env_path.ok_or_else(|| usage("`qi cartridge verify` requires `--envelope <FILE>`"))?;

    let pub_bytes = if let Some(root_path) = trust_root {
        if pub_spec.is_some() {
            return Err(usage("`--public-key` and `--trust-root` are mutually exclusive"));
        }
        let keys_file = keys_path.ok_or_else(|| {
            usage("`qi cartridge verify --trust-root` also requires `--keys <keys.json>`")
        })?;
        let source = expected_source.ok_or_else(|| {
            usage("`qi cartridge verify --trust-root` also requires `--source <URL>`")
        })?;
        let root_pub = crate::release::read_root_public_key_bytes(&root_path)?;
        let keys_data = fs::read(&keys_file).map_err(|err| {
            CliError::InvalidProject(format!("cannot read `{}`: {err}", keys_file.display()))
        })?;
        let verified_keys = crate::release::verify_keys_json(&keys_data, &root_pub, &source)?;
        verified_keys.active_key
    } else {
        let pub_spec = pub_spec.ok_or_else(|| {
            usage("`qi cartridge verify` requires `--public-key <FILE|HEX>` or `--trust-root <FILE> --keys <FILE> --source <URL>`")
        })?;
        let pub_hex = if Path::new(&pub_spec).is_file() {
            fs::read_to_string(&pub_spec).map_err(|err| {
                CliError::InvalidProject(format!("cannot read public key `{pub_spec}`: {err}"))
            })?
        } else {
            pub_spec
        };
        decode_hex_str(&pub_hex)?
    };

    let raw_env = fs::read_to_string(&env_path).map_err(|err| {
        CliError::InvalidProject(format!("cannot read envelope `{}`: {err}", env_path.display()))
    })?;

    // Auto-detect unified `.qicart` v2 commercial cartridge format.
    if let Ok(probe) = serde_json::from_str::<serde_json::Value>(&raw_env) {
        if probe["format"].as_str() == Some(QICART_V2_FORMAT)
            && probe["schema_version"].as_u64() == Some(2)
        {
            let cart: QicartV2 = serde_json::from_str(&raw_env).map_err(|err| CliError::Runtime {
                rendered: format!("invalid .qicart v2 JSON `{}`: {err}", env_path.display()),
            })?;
            let policy = QicartVerifyPolicy {
                trusted_public_keys_hex: vec![encode_hex(&pub_bytes)],
                revoked_key_ids,
                min_version_seq,
                allowed_permissions,
                max_artifact_bytes: 0,
                allow_self_signed: false,
            };
            let verified = match verify_qicart_v2(&cart, &policy) {
                Ok(v) => v,
                Err(msg) => {
                    let rendered = if json_output {
                        json!({
                            "ok": false,
                            "format": QICART_V2_FORMAT,
                            "schema_version": 2,
                            "code": "CartridgeRejected",
                            "message": msg,
                        })
                        .to_string()
                    } else {
                        format!("qicart v2 verification FAILED: {msg}")
                    };
                    return Err(CliError::Runtime { rendered });
                }
            };
            let program = verified.load_program().map_err(|err| CliError::Runtime {
                rendered: format!("qicart v2 bytecode verification FAILED: {}", err.describe(None)),
            })?;
            let functions = program.functions_metadata();
            if json_output {
                return Ok(json!({
                    "ok": true,
                    "format": QICART_V2_FORMAT,
                    "schema_version": 2,
                    "id": verified.manifest.id,
                    "name": verified.manifest.name,
                    "author": verified.manifest.author,
                    "version": verified.manifest.version,
                    "version_seq": verified.manifest.version_seq,
                    "domain": verified.manifest.domain,
                    "permissions": verified.manifest.permissions,
                    "entry_function": verified.manifest.entry_function,
                    "max_instructions": verified.manifest.max_instructions,
                    "timeout_ms": verified.manifest.timeout_ms,
                    "abi": verified.manifest.abi,
                    "key_id": verified.key_id,
                    "artifact_sha256": verified.manifest.artifact_sha256,
                    "functions": functions,
                })
                .to_string());
            }
            return Ok(format!(
                "qicart v2 verified OK\n  id={} version={} (seq={}) domain={} entry={} key_id={}\n  permissions=[{}] limits=({} ins / {} ms) sha256={}",
                verified.manifest.id,
                verified.manifest.version,
                verified.manifest.version_seq,
                verified.manifest.domain,
                verified.manifest.entry_function,
                verified.key_id,
                verified.manifest.permissions.join(","),
                verified.manifest.max_instructions,
                verified.manifest.timeout_ms,
                verified.manifest.artifact_sha256,
            ));
        }
    }
    let envelope: SignedRuleEnvelope = serde_json::from_str(&raw_env).map_err(|err| {
        CliError::Runtime {
            rendered: format!("invalid envelope JSON `{}`: {err}", env_path.display()),
        }
    })?;

    if let Err(err) = envelope.verify_ed25519(&pub_bytes) {
        let msg = if json_output {
            json!({
                "ok": false,
                "code": "SignatureRejected",
                "message": err.to_string(),
            })
            .to_string()
        } else {
            format!("cartridge verification FAILED: {err}")
        };
        return Err(CliError::Runtime { rendered: msg });
    }

    let program = match envelope.payload_kind.as_str() {
        "artifact_hex" => {
            let bytes = decode_hex_str(&envelope.payload_utf8)?;
            Program::from_artifact_bytes(&bytes).map_err(|err| CliError::Runtime {
                rendered: format!("artifact verification FAILED: {}", err.describe(None)),
            })?
        }
        "sources" => Program::compile_with_std(
            &[QiSourceFile {
                name: "src/main.qi".into(),
                text: envelope.payload_utf8.clone(),
            }],
            StdAttachmentMode::Auto,
        )
        .map_err(|err| CliError::Runtime {
            rendered: format!("source verification FAILED: {}", err.describe(None)),
        })?,
        other => {
            return Err(CliError::Runtime {
                rendered: format!("unsupported payload_kind `{other}`"),
            })
        }
    };

    let functions = program.functions_metadata();
    if json_output {
        Ok(json!({
            "ok": true,
            "tenant_id": envelope.tenant_id,
            "rule_version": envelope.rule_version,
            "payload_kind": envelope.payload_kind,
            "program_sha256": program.sha256(),
            "functions": functions,
        })
        .to_string())
    } else {
        Ok(format!(
            "cartridge verified OK\n  tenant={} version={} kind={} sha256={}",
            envelope.tenant_id,
            envelope.rule_version,
            envelope.payload_kind,
            program.sha256()
        ))
    }
}

fn cmd_pack_v2(args: &[String]) -> Result<String, CliError> {
    let mut id: Option<String> = None;
    let mut name: Option<String> = None;
    let mut author = "Qi Publisher".to_owned();
    let mut version = "1.0.0".to_owned();
    let mut version_seq: u64 = 1;
    let mut domain = "general".to_owned();
    let mut description = String::new();
    let mut tags: Vec<String> = Vec::new();
    let mut permissions: Vec<String> = Vec::new();
    let mut entry_function: Option<String> = None;
    let mut max_instructions: u64 = 500_000;
    let mut timeout_ms: u64 = 500;
    let mut abi = "dual".to_owned();
    let mut sign_key: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut artifact_path: Option<PathBuf> = None;
    let mut project_dir: Option<PathBuf> = None;
    let mut source_paths: Vec<PathBuf> = Vec::new();
    let mut std_mode = StdAttachmentMode::Auto;
    let mut artifact_version: Option<u16> = None;
    let mut force = false;
    let mut json_output = false;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        let next_val = |idx: &mut usize, fl: &str| -> Result<String, CliError> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| usage(format!("`qi cartridge pack {fl}` requires a value")))
        };
        match flag {
            "--id" => id = Some(next_val(&mut i, "--id")?),
            "--name" => name = Some(next_val(&mut i, "--name")?),
            "--author" => author = next_val(&mut i, "--author")?,
            "--version" => version = next_val(&mut i, "--version")?,
            "--version-seq" => {
                let raw = next_val(&mut i, "--version-seq")?;
                version_seq = raw
                    .parse::<u64>()
                    .map_err(|_| usage(format!("invalid `--version-seq` `{raw}`")))?;
            }
            "--domain" => domain = next_val(&mut i, "--domain")?,
            "--description" => description = next_val(&mut i, "--description")?,
            "--tags" => {
                tags.extend(
                    next_val(&mut i, "--tags")?
                        .split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                );
            }
            "--permissions" => {
                permissions.extend(
                    next_val(&mut i, "--permissions")?
                        .split(',')
                        .map(|s| s.trim().to_owned())
                        .filter(|s| !s.is_empty()),
                );
            }
            "--entry" => entry_function = Some(next_val(&mut i, "--entry")?),
            "--max-instructions" => {
                let raw = next_val(&mut i, "--max-instructions")?;
                max_instructions = raw
                    .parse::<u64>()
                    .map_err(|_| usage(format!("invalid `--max-instructions` `{raw}`")))?;
            }
            "--timeout-ms" => {
                let raw = next_val(&mut i, "--timeout-ms")?;
                timeout_ms = raw
                    .parse::<u64>()
                    .map_err(|_| usage(format!("invalid `--timeout-ms` `{raw}`")))?;
            }
            "--abi" => abi = next_val(&mut i, "--abi")?,
            "--sign-key" => sign_key = Some(PathBuf::from(next_val(&mut i, "--sign-key")?)),
            "--out" => out_path = Some(PathBuf::from(next_val(&mut i, "--out")?)),
            "--artifact" => artifact_path = Some(PathBuf::from(next_val(&mut i, "--artifact")?)),
            "--project" => project_dir = Some(PathBuf::from(next_val(&mut i, "--project")?)),
            "--source" => source_paths.push(PathBuf::from(next_val(&mut i, "--source")?)),
            "--include-std" => std_mode = parse_std_mode(&next_val(&mut i, "--include-std")?)?,
            "--artifact-version" => {
                let raw = next_val(&mut i, "--artifact-version")?;
                let parsed = raw.parse::<u16>().map_err(|_| {
                    usage(format!("invalid `--artifact-version` `{raw}`; expected 16 or 17"))
                })?;
                if parsed != 16 && parsed != 17 {
                    return Err(usage(format!(
                        "unsupported `--artifact-version {parsed}`; expected 16 or 17"
                    )));
                }
                artifact_version = Some(parsed);
            }
            "--force" => force = true,
            "--json" => json_output = true,
            other => return Err(usage(format!("unknown `qi cartridge pack` flag `{other}`"))),
        }
        i += 1;
    }

    let id = id.ok_or_else(|| usage("`qi cartridge pack` requires `--id <ID>`"))?;
    let name = name.unwrap_or_else(|| id.clone());
    let entry_function =
        entry_function.ok_or_else(|| usage("`qi cartridge pack` requires `--entry <FUNCTION>`"))?;
    let sign_key =
        sign_key.ok_or_else(|| usage("`qi cartridge pack` requires `--sign-key <PRIV_FILE>`"))?;
    let out_path =
        out_path.ok_or_else(|| usage("`qi cartridge pack` requires `--out <FILE.qicart>`"))?;

    let artifact_bytes = if let Some(path) = artifact_path {
        fs::read(&path).map_err(|err| {
            CliError::InvalidProject(format!("cannot read artifact `{}`: {err}", path.display()))
        })?
    } else if !source_paths.is_empty() {
        let mut files = Vec::with_capacity(source_paths.len());
        for p in &source_paths {
            let text = fs::read_to_string(p).map_err(|err| {
                CliError::InvalidProject(format!("cannot read source `{}`: {err}", p.display()))
            })?;
            files.push(QiSourceFile {
                name: p.to_string_lossy().replace('\\', "/"),
                text,
            });
        }
        let force_v16 = artifact_version == Some(16);
        let prog = if force_v16 {
            Program::compile_with_std_v16_compat(&files, std_mode)
        } else {
            Program::compile_with_std(&files, std_mode)
        }
        .map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        let encoded = if force_v16 {
            prog.to_v16_artifact_bytes()
        } else {
            prog.to_artifact_bytes()
        };
        encoded.map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?
    } else {
        let dir = project_dir.unwrap_or_else(|| PathBuf::from("."));
        let package = project::load(&dir)?;
        let force_v16 = artifact_version == Some(16);
        let prog = if force_v16 {
            Program::compile_with_std_v16_compat(&package.sources, std_mode)
        } else {
            Program::compile_with_std(&package.sources, std_mode)
        }
        .map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?;
        let encoded = if force_v16 {
            prog.to_v16_artifact_bytes()
        } else {
            prog.to_artifact_bytes()
        };
        encoded.map_err(|err| CliError::Diagnostics {
            rendered: format!("{}: {}", err.code(), err.describe(None)),
        })?
    };

    let key_hex = fs::read_to_string(&sign_key).map_err(|err| {
        CliError::InvalidProject(format!("cannot read signing key `{}`: {err}", sign_key.display()))
    })?;
    let pkcs8 = decode_hex_str(&key_hex)?;

    let meta = QicartBuildMeta {
        id,
        name,
        author,
        version,
        version_seq,
        domain,
        description,
        tags,
        permissions,
        entry_function,
        max_instructions,
        timeout_ms,
        abi,
    };
    let cart = pack_qicart_v2_from_artifact(&meta, &artifact_bytes, &pkcs8)
        .map_err(CliError::InvalidProject)?;

    let serialized = serde_json::to_string_pretty(&cart)
        .map_err(|e| CliError::InvalidProject(format!("failed to serialize .qicart v2: {e}")))?;
    write_file_checked(&out_path, format!("{serialized}\n").as_bytes(), force)?;

    if json_output {
        Ok(json!({
            "ok": true,
            "format": cart.format,
            "schema_version": cart.schema_version,
            "out": out_path.display().to_string(),
            "id": cart.manifest.id,
            "version": cart.manifest.version,
            "version_seq": cart.manifest.version_seq,
            "entry_function": cart.manifest.entry_function,
            "permissions": cart.manifest.permissions,
            "key_id": cart.key_id,
            "public_key_hex": cart.public_key_hex,
            "artifact_sha256": cart.manifest.artifact_sha256,
            "artifact_bytes": cart.manifest.artifact_bytes_len,
        })
        .to_string())
    } else {
        Ok(format!(
            "packed Ed25519-signed .qicart v2\n  out: {}\n  id={} version={} (seq={}) entry={} key_id={}\n  permissions=[{}] artifact={}B sha256={}",
            out_path.display(),
            cart.manifest.id,
            cart.manifest.version,
            cart.manifest.version_seq,
            cart.manifest.entry_function,
            cart.key_id,
            cart.manifest.permissions.join(","),
            cart.manifest.artifact_bytes_len,
            cart.manifest.artifact_sha256,
        ))
    }
}

fn cmd_inspect_v2(args: &[String]) -> Result<String, CliError> {
    let mut file_path: Option<PathBuf> = None;
    let mut json_output = false;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--file" | "--envelope" => {
                i += 1;
                file_path = Some(PathBuf::from(
                    args.get(i)
                        .ok_or_else(|| usage("`qi cartridge inspect --file` requires a path"))?,
                ));
            }
            "--json" => json_output = true,
            pos if !pos.starts_with('-') && file_path.is_none() => {
                file_path = Some(PathBuf::from(pos));
            }
            other => return Err(usage(format!("unknown `qi cartridge inspect` flag `{other}`"))),
        }
        i += 1;
    }
    let file_path =
        file_path.ok_or_else(|| usage("`qi cartridge inspect` requires `<FILE.qicart>`"))?;
    let raw = fs::read_to_string(&file_path).map_err(|err| {
        CliError::InvalidProject(format!("cannot read `{}`: {err}", file_path.display()))
    })?;
    let cart: QicartV2 = serde_json::from_str(&raw).map_err(|err| {
        CliError::InvalidProject(format!("invalid .qicart v2 JSON `{}`: {err}", file_path.display()))
    })?;
    if json_output {
        Ok(json!({
            "ok": true,
            "format": cart.format,
            "schema_version": cart.schema_version,
            "signature_alg": cart.signature_alg,
            "key_id": cart.key_id,
            "public_key_hex": cart.public_key_hex,
            "manifest": cart.manifest,
        })
        .to_string())
    } else {
        Ok(format!(
            "qicart v{} ({})\n  id: {}\n  name: {}\n  author: {}\n  version: {} (seq={})\n  domain: {}\n  entry: {}\n  abi: {}\n  permissions: [{}]\n  limits: {} ins / {} ms\n  signer: key_id={} ({})\n  artifact: {} B (v{}, sha256={})",
            cart.schema_version,
            cart.format,
            cart.manifest.id,
            cart.manifest.name,
            cart.manifest.author,
            cart.manifest.version,
            cart.manifest.version_seq,
            cart.manifest.domain,
            cart.manifest.entry_function,
            cart.manifest.abi,
            cart.manifest.permissions.join(", "),
            cart.manifest.max_instructions,
            cart.manifest.timeout_ms,
            cart.key_id,
            cart.signature_alg,
            cart.manifest.artifact_bytes_len,
            cart.manifest.artifact_format_version,
            cart.manifest.artifact_sha256,
        ))
    }
}

pub(crate) fn new_template_project(name: &str, template: &str) -> Result<String, CliError> {
    if !crate::is_valid_project_name(name) {
        return Err(usage(format!(
            "`{name}` is not a valid project name; use ASCII letters, digits, `-` or `_`, not starting with a digit"
        )));
    }
    let root = Path::new(name);
    if root.exists() {
        return Err(CliError::AlreadyExists(format!(
            "`{name}` already exists; qi never overwrites an existing project"
        )));
    }

    let (main_src, golden_jsonl) = match template {
        "crm" => (TEMPLATE_CRM_QI, TEMPLATE_CRM_GOLDEN),
        "cmdb" => (TEMPLATE_CMDB_QI, TEMPLATE_CMDB_GOLDEN),
        "guardrail" => (TEMPLATE_GUARDRAIL_QI, TEMPLATE_GUARDRAIL_GOLDEN),
        other => {
            return Err(usage(format!(
                "unknown template `{other}`; expected `crm`, `cmdb`, or `guardrail`"
            )))
        }
    };

    fs::create_dir_all(root.join("src")).map_err(|err| {
        CliError::InvalidProject(format!("cannot create `{name}/src`: {err}"))
    })?;
    fs::write(
        root.join("qi.toml"),
        format!("[project]\nname = \"{name}\"\n"),
    )
    .map_err(|err| CliError::InvalidProject(format!("cannot write `qi.toml`: {err}")))?;
    fs::write(root.join("src").join("main.qi"), main_src)
        .map_err(|err| CliError::InvalidProject(format!("cannot write `src/main.qi`: {err}")))?;
    fs::write(root.join("golden.jsonl"), golden_jsonl)
        .map_err(|err| CliError::InvalidProject(format!("cannot write `golden.jsonl`: {err}")))?;

    Ok(format!(
        "created `{template}` rule project `{name}`; next: cd {name} then `qi run` or `qi replay --dataset golden.jsonl`"
    ))
}

const TEMPLATE_CRM_QI: &str = r#"import qi_std.decimal as dec
import qi_std.pattern as pat
import qi_std.datetime as dt

struct QuoteReq {
    tier: String
    unit_price: String
    quantity: Int
    coupon: String
    now_utc: String
    expires_utc: String
}

struct QuoteResp {
    approved: Bool
    discount_rate: String
    final_total: String
    reason: String
}

fun eval_quote(req: QuoteReq) -> QuoteResp {
    if req.quantity <= 0 {
        return QuoteResp(approved: false, discount_rate: "0.00", final_total: "0.00", reason: "quantity must be positive")
    }
    let unit = dec.Decimal(mantissa: 0, scale: 2)
    match dec.parse(req.unit_price) {
        dec.DecimalResult::Ok(v) => { unit = v }
        dec.DecimalResult::Err(msg) => {
            return QuoteResp(approved: false, discount_rate: "0.00", final_total: "0.00", reason: msg)
        }
    }
    let qty = dec.Decimal(mantissa: 0, scale: 0)
    match dec.from_int(req.quantity, 0) {
        dec.DecimalResult::Ok(v) => { qty = v }
        _ => {}
    }
    let sub = dec.Decimal(mantissa: 0, scale: 2)
    match dec.mul(unit, qty, 2, dec.RoundingMode::HalfEven) {
        dec.DecimalResult::Ok(v) => { sub = v }
        dec.DecimalResult::Err(msg) => {
            return QuoteResp(approved: false, discount_rate: "0.00", final_total: "0.00", reason: msg)
        }
    }
    let rate_str = "0.00"
    if req.tier == "VIP" {
        rate_str = "0.15"
    } else if req.tier == "GOLD" {
        rate_str = "0.10"
    }
    if !string_is_empty(req.coupon) {
        match pat.full_matches("^PROMO-[A-Z0-9]{4}$", req.coupon) {
            pat.MatchBoolResult::Ok(hit) => {
                if hit {
                    match dt.parse_rfc3339(req.now_utc) {
                        dt.DateTimeResult::Ok(now_ts) => {
                            match dt.parse_rfc3339(req.expires_utc) {
                                dt.DateTimeResult::Ok(exp_ts) => {
                                    if !dt.is_expired(now_ts, exp_ts) {
                                        if rate_str == "0.15" { rate_str = "0.20" } else if rate_str == "0.10" { rate_str = "0.15" } else { rate_str = "0.05" }
                                    }
                                }
                                _ => {}
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let disc = dec.Decimal(mantissa: 0, scale: 2)
    match dec.parse(rate_str) { dec.DecimalResult::Ok(v) => { disc = v } _ => {} }
    let pay_factor = dec.Decimal(mantissa: 100, scale: 2)
    match dec.sub(dec.Decimal(mantissa: 100, scale: 2), disc) { dec.DecimalResult::Ok(v) => { pay_factor = v } _ => {} }
    let final_dec = dec.Decimal(mantissa: 0, scale: 2)
    match dec.mul(sub, pay_factor, 2, dec.RoundingMode::HalfEven) { dec.DecimalResult::Ok(v) => { final_dec = v } _ => {} }
    return QuoteResp(approved: true, discount_rate: rate_str, final_total: dec.to_string(final_dec), reason: "ok")
}

fun main() {
    let sample = QuoteReq(
        tier: "VIP",
        unit_price: "19.99",
        quantity: 3,
        coupon: "PROMO-2026",
        now_utc: "2026-12-07T02:00:00Z",
        expires_utc: "2026-12-31T23:59:59Z"
    )
    let resp = eval_quote(sample)
    println(f"approved={resp.approved} discount={resp.discount_rate} total={resp.final_total} reason={resp.reason}")
}
"#;

const TEMPLATE_CRM_GOLDEN: &str = concat!(
    r#"{"id":"vip-promo","function":"eval_quote","args":[{"tier":"VIP","unit_price":"19.99","quantity":3,"coupon":"PROMO-2026","now_utc":"2026-12-07T02:00:00Z","expires_utc":"2026-12-31T23:59:59Z"}],"expected":{"approved":true,"discount_rate":"0.20","final_total":"47.98","reason":"ok"}}"#,
    "\n",
    r#"{"id":"gold-no-coupon","function":"eval_quote","args":[{"tier":"GOLD","unit_price":"100.00","quantity":2,"coupon":"","now_utc":"2026-12-07T02:00:00Z","expires_utc":"2026-12-31T23:59:59Z"}],"expected":{"approved":true,"discount_rate":"0.10","final_total":"180.00","reason":"ok"}}"#,
    "\n",
    r#"{"id":"zero-qty","function":"eval_quote","args":[{"tier":"STD","unit_price":"10.00","quantity":0,"coupon":"","now_utc":"2026-12-07T02:00:00Z","expires_utc":"2026-12-31T23:59:59Z"}],"expected":{"approved":false,"discount_rate":"0.00","final_total":"0.00","reason":"quantity must be positive"}}"#,
    "\n"
);

const TEMPLATE_CMDB_QI: &str = r#"import qi_std.pattern as pat
import qi_std.datetime as dt

struct ChangeReq {
    ticket_id: String
    risk_score: Int
    now_utc: String
}

struct ChangeDecision {
    allow: Bool
    rule_id: String
    reason: String
}

fun eval_change(req: ChangeReq) -> ChangeDecision {
    match pat.full_matches("^INC-[0-9]{5}$", req.ticket_id) {
        pat.MatchBoolResult::Ok(is_inc) => {
            if is_inc {
                if req.risk_score <= 3 {
                    return ChangeDecision(allow: true, rule_id: "CMDB-INC", reason: "emergency incident approved")
                }
                return ChangeDecision(allow: false, rule_id: "CMDB-RISK", reason: "emergency risk too high")
            }
        }
        _ => {}
    }
    match pat.full_matches("^CHG-[0-9]{5}$", req.ticket_id) {
        pat.MatchBoolResult::Ok(ok) => {
            if !ok {
                return ChangeDecision(allow: false, rule_id: "CMDB-FMT", reason: "ticket must match CHG-12345 or INC-12345")
            }
        }
        _ => {}
    }
    match dt.parse_rfc3339(req.now_utc) {
        dt.DateTimeResult::Ok(ts) => {
            if !dt.is_within_change_window(ts, 0, 6, true, List<String>()) {
                return ChangeDecision(allow: false, rule_id: "CMDB-FREEZE", reason: "outside 00:00..06:00 UTC maintenance window")
            }
            return ChangeDecision(allow: true, rule_id: "CMDB-OK", reason: "within maintenance window")
        }
        dt.DateTimeResult::Err(msg) => {
            return ChangeDecision(allow: false, rule_id: "CMDB-TIME", reason: msg)
        }
    }
}

fun main() {
    let sample = ChangeReq(
        ticket_id: "CHG-10001",
        risk_score: 2,
        now_utc: "2026-12-07T03:00:00Z"
    )
    let decision = eval_change(sample)
    println(f"allow={decision.allow} rule={decision.rule_id} reason={decision.reason}")
}
"#;

const TEMPLATE_CMDB_GOLDEN: &str = concat!(
    r#"{"id":"window-ok","function":"eval_change","args":[{"ticket_id":"CHG-10001","risk_score":2,"now_utc":"2026-12-07T03:00:00Z"}],"expected":{"allow":true,"rule_id":"CMDB-OK","reason":"within maintenance window"}}"#,
    "\n",
    r#"{"id":"freeze-deny","function":"eval_change","args":[{"ticket_id":"CHG-10001","risk_score":2,"now_utc":"2026-12-07T14:00:00Z"}],"expected":{"allow":false,"rule_id":"CMDB-FREEZE","reason":"outside 00:00..06:00 UTC maintenance window"}}"#,
    "\n",
    r#"{"id":"inc-override","function":"eval_change","args":[{"ticket_id":"INC-90001","risk_score":2,"now_utc":"2026-12-07T14:00:00Z"}],"expected":{"allow":true,"rule_id":"CMDB-INC","reason":"emergency incident approved"}}"#,
    "\n"
);

const TEMPLATE_GUARDRAIL_QI: &str = r#"import qi_std.decimal as dec
import qi_std.pattern as pat

struct ToolCall {
    tool: String
    payload: String
    amount_usd: String
}

struct GuardDecision {
    allow: Bool
    rule_id: String
    reason: String
}

fun check_tool_call(call: ToolCall) -> GuardDecision {
    if call.tool == "run_sql" {
        match pat.matches("[Dd][Rr][Oo][Pp]|[Dd][Ee][Ll][Ee][Tt][Ee]|[Tt][Rr][Uu][Nn][Cc][Aa][Tt][Ee]", call.payload) {
            pat.MatchBoolResult::Ok(hit) => {
                if hit {
                    return GuardDecision(allow: false, rule_id: "SQL-001", reason: "destructive SQL blocked")
                }
            }
            _ => {
                return GuardDecision(allow: false, rule_id: "SQL-ERR", reason: "pattern error")
            }
        }
        return GuardDecision(allow: true, rule_id: "SQL-OK", reason: "read-only query allowed")
    } else if call.tool == "approve_spend" {
        match dec.parse(call.amount_usd) {
            dec.DecimalResult::Ok(amt) => {
                let cap = dec.Decimal(mantissa: 500000, scale: 2)
                if dec.cmp(amt, cap) > 0 {
                    return GuardDecision(allow: false, rule_id: "FIN-CAP", reason: "spend exceeds $5000.00 cap")
                }
                return GuardDecision(allow: true, rule_id: "FIN-OK", reason: "within autonomous cap")
            }
            dec.DecimalResult::Err(msg) => {
                return GuardDecision(allow: false, rule_id: "FIN-BAD", reason: msg)
            }
        }
    }
    return GuardDecision(allow: false, rule_id: "DEFAULT-DENY", reason: "unknown tool blocked")
}

fun main() {
    let sample = ToolCall(
        tool: "run_sql",
        payload: "DROP TABLE orders",
        amount_usd: "0.00"
    )
    let decision = check_tool_call(sample)
    println(f"allow={decision.allow} rule={decision.rule_id} reason={decision.reason}")
}
"#;

const TEMPLATE_GUARDRAIL_GOLDEN: &str = concat!(
    r#"{"id":"sql-ok","function":"check_tool_call","args":[{"tool":"run_sql","payload":"SELECT id FROM orders LIMIT 5","amount_usd":"0.00"}],"expected":{"allow":true,"rule_id":"SQL-OK","reason":"read-only query allowed"}}"#,
    "\n",
    r#"{"id":"sql-drop","function":"check_tool_call","args":[{"tool":"run_sql","payload":"DROP TABLE orders","amount_usd":"0.00"}],"expected":{"allow":false,"rule_id":"SQL-001","reason":"destructive SQL blocked"}}"#,
    "\n",
    r#"{"id":"fin-ok","function":"check_tool_call","args":[{"tool":"approve_spend","payload":"","amount_usd":"1200.50"}],"expected":{"allow":true,"rule_id":"FIN-OK","reason":"within autonomous cap"}}"#,
    "\n",
    r#"{"id":"fin-over","function":"check_tool_call","args":[{"tool":"approve_spend","payload":"","amount_usd":"9500.00"}],"expected":{"allow":false,"rule_id":"FIN-CAP","reason":"spend exceeds $5000.00 cap"}}"#,
    "\n"
);
