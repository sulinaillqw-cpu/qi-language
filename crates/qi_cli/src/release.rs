//! Signed release manifest generation, artifact verification, and
//! self-update channel checking using the shared Ed25519 root-trust model.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ring::signature::{self, KeyPair};
use semver::Version;
use serde_json::{json, Value};

use crate::artifact::fingerprint;
use crate::CliError;

const RELEASE_DOMAIN: &[u8] = b"Qi signed release manifest\0v1\0Ed25519\0";
const KEYRING_DOMAIN: &[u8] = b"Qi package signing keyring\0v1\0Ed25519\0";
const MAX_MANIFEST_BYTES: usize = 512 * 1024;
const MAX_ARTIFACT_BYTES: u64 = 512 * 1024 * 1024;
const HTTP_TIMEOUT: Duration = Duration::from_secs(30);

fn release_error(message: impl Into<String>) -> CliError {
    CliError::InvalidProject(format!("release: {}", message.into()))
}

fn hex_encode(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

fn hex_decode(text: &str, size: usize) -> Result<Vec<u8>, CliError> {
    if text.len() != size * 2
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(release_error("invalid hex encoding"));
    }
    (0..text.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&text[i..i + 2], 16)
                .map_err(|_| release_error("invalid hex encoding"))
        })
        .collect()
}

fn now_secs() -> Result<u64, CliError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| release_error("system clock precedes Unix epoch"))
}

fn hash_file(path: &Path) -> Result<(u64, String), CliError> {
    use sha2::{Digest, Sha256};
    let mut file = fs::File::open(path)
        .map_err(|e| release_error(format!("cannot open `{}`: {e}", path.display())))?;
    let meta = file
        .metadata()
        .map_err(|e| release_error(format!("cannot stat `{}`: {e}", path.display())))?;
    if !meta.is_file() {
        return Err(release_error(format!(
            "`{}` must be a regular file",
            path.display()
        )));
    }
    if meta.len() > MAX_ARTIFACT_BYTES {
        return Err(release_error("artifact exceeds 512 MiB verification limit"));
    }
    let mut hasher = Sha256::new();
    let mut total = 0_u64;
    let mut buf = [0_u8; 16_384];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| release_error(format!("cannot read `{}`: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        total = total
            .checked_add(n as u64)
            .ok_or_else(|| release_error("artifact size overflow"))?;
        if total > MAX_ARTIFACT_BYTES {
            return Err(release_error("artifact exceeds 512 MiB verification limit"));
        }
        hasher.update(&buf[..n]);
    }
    Ok((total, hex_encode(&hasher.finalize())))
}

#[derive(Debug, Clone)]
struct ReleaseManifest {
    channel: String,
    version: Version,
    target: String,
    issued: u64,
    expires: u64,
    artifact_url: String,
    artifact_bytes: u64,
    artifact_sha256: String,
    signer_key_id: String,
}

impl ReleaseManifest {
    fn canonical(&self) -> Vec<u8> {
        let mut out = RELEASE_DOMAIN.to_vec();
        for field in [
            self.channel.as_str(),
            &self.version.to_string(),
            self.target.as_str(),
            self.artifact_url.as_str(),
            self.artifact_sha256.as_str(),
            self.signer_key_id.as_str(),
        ] {
            out.extend_from_slice(&(field.len() as u32).to_le_bytes());
            out.extend_from_slice(field.as_bytes());
        }
        for num in [self.issued, self.expires, self.artifact_bytes] {
            out.extend_from_slice(&num.to_le_bytes());
        }
        out
    }
}

pub(crate) struct VerifiedKeys {
    pub(crate) version: u64,
    pub(crate) expires: u64,
    pub(crate) active_key: Vec<u8>,
    pub(crate) active_key_id: String,
    pub(crate) revoked: Vec<String>,
}

pub(crate) fn read_root_public_key_bytes(path: &Path) -> Result<Vec<u8>, CliError> {
    let raw = fs::read(path)
        .map_err(|e| release_error(format!("cannot read trust root `{}`: {e}", path.display())))?;
    if raw.len() == 32 {
        return Ok(raw);
    }
    if let Ok(text) = std::str::from_utf8(&raw) {
        let trimmed = text.trim();
        if trimmed.len() == 64 {
            return hex_decode(trimmed, 32);
        }
    }
    Err(release_error(
        "trust root must be a 32-byte raw Ed25519 public key or 64-char hex file",
    ))
}

pub(crate) fn load_publisher_active_signer(
    publisher_dir: &Path,
) -> Result<(Vec<u8>, Vec<u8>, String), CliError> {
    let tmp_keys = std::env::temp_dir().join(format!(
        "qi-pub-keys-{}-{}.json",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = fs::remove_file(&tmp_keys);
    crate::dependencies::export_publisher_keys(publisher_dir, &tmp_keys)?;
    let keys_data = fs::read(&tmp_keys).map_err(|e| release_error(e.to_string()));
    let _ = fs::remove_file(&tmp_keys);
    let keys_data = keys_data?;
    let keys_val: Value =
        serde_json::from_slice(&keys_data).map_err(|e| release_error(e.to_string()))?;
    let active_hex = keys_val["active_key"]
        .as_str()
        .ok_or_else(|| release_error("publisher has no active signing key"))?;
    let active_pub = hex_decode(active_hex, 32)?;
    let signer_key_id = fingerprint(&active_pub);
    let signer_pk8_path = publisher_dir.join(format!("signer-{signer_key_id}.pk8"));
    let pk8 = fs::read(&signer_pk8_path).map_err(|e| {
        release_error(format!(
            "cannot read active signer `{}`: {e}",
            signer_pk8_path.display()
        ))
    })?;
    let keypair = signature::Ed25519KeyPair::from_pkcs8(&pk8)
        .map_err(|_| release_error("invalid active signer PKCS8 key"))?;
    if keypair.public_key().as_ref() != active_pub.as_slice() {
        return Err(release_error(
            "signer private key does not match active_key",
        ));
    }
    Ok((pk8, active_pub, signer_key_id))
}

pub(crate) fn verify_keys_json(
    data: &[u8],
    root_pub: &[u8],
    expected_source: &str,
) -> Result<VerifiedKeys, CliError> {
    if data.len() > MAX_MANIFEST_BYTES || root_pub.len() != 32 {
        return Err(release_error("invalid root public key or oversized keys.json"));
    }
    let val: Value =
        serde_json::from_slice(data).map_err(|_| release_error("invalid keys.json"))?;
    if val["schema"] != 1 || val["algorithm"] != "Ed25519" {
        return Err(release_error("unsupported keys.json schema/algorithm"));
    }
    let source = val["source"]
        .as_str()
        .ok_or_else(|| release_error("missing source in keys.json"))?;
    if source.trim_end_matches('/') != expected_source.trim_end_matches('/') {
        return Err(release_error(format!(
            "keys.json source `{source}` does not match `{expected_source}`"
        )));
    }
    let version = val["version"]
        .as_u64()
        .ok_or_else(|| release_error("invalid keys.json version"))?;
    let issued = val["issued"]
        .as_u64()
        .ok_or_else(|| release_error("invalid keys.json issued"))?;
    let expires = val["expires"]
        .as_u64()
        .ok_or_else(|| release_error("invalid keys.json expires"))?;
    let now = now_secs()?;
    if issued > now || expires <= now {
        return Err(release_error("keys.json is expired or not yet valid"));
    }
    let active_hex = val["active_key"]
        .as_str()
        .ok_or_else(|| release_error("keys.json has no active signing key (all revoked)"))?;
    let active_key = hex_decode(active_hex, 32)?;
    let active_key_id = fingerprint(&active_key);
    let revoked_arr = val["revoked"]
        .as_array()
        .ok_or_else(|| release_error("invalid revoked list in keys.json"))?;
    let mut revoked = Vec::with_capacity(revoked_arr.len());
    for entry in revoked_arr {
        let id = entry
            .as_str()
            .ok_or_else(|| release_error("invalid revoked key ID"))?;
        revoked.push(id.to_owned());
    }
    if revoked.iter().any(|id| id == &active_key_id) {
        return Err(release_error("active key is listed as revoked"));
    }
    // Reconstruct canonical keyring payload matching `dependencies::remote::keyring`.
    let mut canonical = KEYRING_DOMAIN.to_vec();
    canonical.extend_from_slice(&(source.len() as u32).to_le_bytes());
    canonical.extend_from_slice(source.as_bytes());
    for n in [version, issued, expires] {
        canonical.extend_from_slice(&n.to_le_bytes());
    }
    canonical.push(1_u8);
    canonical.extend_from_slice(&active_key);
    canonical.extend_from_slice(&(revoked.len() as u32).to_le_bytes());
    for id in &revoked {
        canonical.extend_from_slice(id.as_bytes());
    }
    let sig_hex = val["signature"]
        .as_str()
        .ok_or_else(|| release_error("missing signature in keys.json"))?;
    let sig = hex_decode(sig_hex, 64)?;
    signature::UnparsedPublicKey::new(&signature::ED25519, root_pub)
        .verify(&canonical, &sig)
        .map_err(|_| release_error("keys.json root Ed25519 signature verification failed"))?;
    Ok(VerifiedKeys {
        version,
        expires,
        active_key,
        active_key_id,
        revoked,
    })
}

fn verify_manifest_bytes(
    manifest_data: &[u8],
    keys_data: &[u8],
    root_pub_path: &Path,
    expected_source: &str,
    min_version: Option<&Version>,
) -> Result<ReleaseManifest, CliError> {
    if manifest_data.len() > MAX_MANIFEST_BYTES {
        return Err(release_error("release manifest exceeds size limit"));
    }
    let root_pub = fs::read(root_pub_path)
        .map_err(|e| release_error(format!("cannot read trust root: {e}")))?;
    let keys = verify_keys_json(keys_data, &root_pub, expected_source)?;
    let val: Value = serde_json::from_slice(manifest_data)
        .map_err(|_| release_error("invalid release-manifest.json"))?;
    if val["schema"] != 1 || val["algorithm"] != "Ed25519" {
        return Err(release_error("unsupported release manifest schema/algorithm"));
    }
    let str_field = |k: &str| {
        val[k]
            .as_str()
            .map(ToOwned::to_owned)
            .ok_or_else(|| release_error(format!("missing `{k}` in release manifest")))
    };
    let u64_field = |k: &str| {
        val[k]
            .as_u64()
            .ok_or_else(|| release_error(format!("missing `{k}` in release manifest")))
    };
    let version_str = str_field("version")?;
    let version = Version::parse(&version_str)
        .map_err(|e| release_error(format!("invalid SemVer `{version_str}`: {e}")))?;
    let manifest = ReleaseManifest {
        channel: str_field("channel")?,
        version,
        target: str_field("target")?,
        issued: u64_field("issued")?,
        expires: u64_field("expires")?,
        artifact_url: str_field("artifact_url")?,
        artifact_bytes: u64_field("artifact_bytes")?,
        artifact_sha256: str_field("artifact_sha256")?,
        signer_key_id: str_field("signer_key_id")?,
    };
    let now = now_secs()?;
    if manifest.issued > now || manifest.expires <= now {
        return Err(release_error("release manifest is expired or not yet valid"));
    }
    if keys.revoked.iter().any(|id| id == &manifest.signer_key_id) {
        return Err(release_error("release signer key has been revoked"));
    }
    if manifest.signer_key_id != keys.active_key_id {
        return Err(release_error(
            "release signer key does not match active authorized key",
        ));
    }
    let sig_hex = str_field("signature")?;
    let sig = hex_decode(&sig_hex, 64)?;
    signature::UnparsedPublicKey::new(&signature::ED25519, &keys.active_key)
        .verify(&manifest.canonical(), &sig)
        .map_err(|_| release_error("release manifest Ed25519 signature verification failed"))?;
    if let Some(floor) = min_version {
        if &manifest.version < floor {
            return Err(release_error(format!(
                "downgrade rejected: release {} is older than minimum {}",
                manifest.version, floor
            )));
        }
    }
    Ok(manifest)
}

fn sign_release(
    publisher_dir: &Path,
    version_str: &str,
    channel: &str,
    artifact: &Path,
    target: &str,
    artifact_url: &str,
    out_dir: &Path,
) -> Result<String, CliError> {
    let version = Version::parse(version_str)
        .map_err(|e| release_error(format!("invalid version `{version_str}`: {e}")))?;
    let (artifact_bytes, artifact_sha256) = hash_file(artifact)?;

    // Export fresh root-signed keys.json from the publisher directory.
    fs::create_dir_all(out_dir)
        .map_err(|e| release_error(format!("cannot create `{}`: {e}", out_dir.display())))?;
    let keys_out = out_dir.join("keys.json");
    if keys_out.exists() {
        fs::remove_file(&keys_out).map_err(|e| release_error(e.to_string()))?;
    }
    crate::dependencies::export_publisher_keys(publisher_dir, &keys_out)?;
    let keys_data = fs::read(&keys_out).map_err(|e| release_error(e.to_string()))?;
    let keys_val: Value =
        serde_json::from_slice(&keys_data).map_err(|e| release_error(e.to_string()))?;
    let active_hex = keys_val["active_key"]
        .as_str()
        .ok_or_else(|| release_error("publisher has no active signing key"))?;
    let active_pub = hex_decode(active_hex, 32)?;
    let signer_key_id = fingerprint(&active_pub);
    let signer_pk8_path = publisher_dir.join(format!("signer-{signer_key_id}.pk8"));
    let pk8 = fs::read(&signer_pk8_path).map_err(|e| {
        release_error(format!(
            "cannot read active signer `{}`: {e}",
            signer_pk8_path.display()
        ))
    })?;
    let keypair = signature::Ed25519KeyPair::from_pkcs8(&pk8)
        .map_err(|_| release_error("invalid active signer PKCS8 key"))?;
    if keypair.public_key().as_ref() != active_pub.as_slice() {
        return Err(release_error("signer private key does not match active_key"));
    }
    let issued = now_secs()?;
    let expires = keys_val["expires"].as_u64().unwrap_or(issued + 7 * 86_400);
    let manifest = ReleaseManifest {
        channel: channel.to_owned(),
        version,
        target: target.to_owned(),
        issued,
        expires,
        artifact_url: artifact_url.to_owned(),
        artifact_bytes,
        artifact_sha256: artifact_sha256.clone(),
        signer_key_id: signer_key_id.clone(),
    };
    let sig = hex_encode(keypair.sign(&manifest.canonical()).as_ref());
    let json_bytes = serde_json::to_vec_pretty(&json!({
        "schema": 1,
        "algorithm": "Ed25519",
        "channel": manifest.channel,
        "version": manifest.version.to_string(),
        "target": manifest.target,
        "issued": manifest.issued,
        "expires": manifest.expires,
        "artifact_url": manifest.artifact_url,
        "artifact_bytes": manifest.artifact_bytes,
        "artifact_sha256": manifest.artifact_sha256,
        "signer_key_id": manifest.signer_key_id,
        "signature": sig,
    }))
    .map_err(|e| release_error(e.to_string()))?;
    let manifest_out = out_dir.join("release-manifest.json");
    fs::write(&manifest_out, &json_bytes)
        .map_err(|e| release_error(format!("cannot write manifest: {e}")))?;
    Ok(format!(
        "Signed release {} ({}) in `{}` (artifact sha256: {artifact_sha256})",
        manifest.version,
        manifest.target,
        out_dir.display()
    ))
}

fn http_get_bounded(url: &str, allow_http: bool) -> Result<Vec<u8>, CliError> {
    if !url.starts_with("https://") && !(allow_http && url.starts_with("http://")) {
        return Err(release_error(
            "release URL must use https:// (or pass --allow-http for local testing)",
        ));
    }
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(HTTP_TIMEOUT))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let response = agent
        .get(url)
        .call()
        .map_err(|e| release_error(format!("HTTP fetch `{url}` failed: {e}")))?;
    let mut data = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(MAX_MANIFEST_BYTES as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|e| release_error(format!("HTTP read `{url}` failed: {e}")))?;
    if data.len() > MAX_MANIFEST_BYTES {
        return Err(release_error("remote release metadata exceeds size limit"));
    }
    Ok(data)
}

fn parse_flags<'a>(args: &'a [String], allowed: &[&str], bool_flags: &[&str]) -> Result<BTreeMap<&'a str, &'a str>, CliError> {
    let mut map = BTreeMap::new();
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        if !allowed.contains(&flag) || map.contains_key(flag) {
            return Err(CliError::Usage(format!("unknown or repeated option `{flag}`")));
        }
        i += 1;
        let val = if bool_flags.contains(&flag) {
            ""
        } else {
            let v = args
                .get(i)
                .filter(|v| !v.starts_with("--"))
                .ok_or_else(|| CliError::Usage(format!("`{flag}` requires a value")))?;
            i += 1;
            v.as_str()
        };
        map.insert(flag, val);
    }
    Ok(map)
}

pub(crate) fn dispatch_release(action: &str, args: &[String]) -> Result<String, CliError> {
    match action {
        "sign" => {
            let opts = parse_flags(
                args,
                &[
                    "--publisher",
                    "--version",
                    "--channel",
                    "--artifact",
                    "--target",
                    "--url",
                    "--out",
                ],
                &[],
            )?;
            let req = |k: &str| {
                opts.get(k)
                    .copied()
                    .ok_or_else(|| CliError::Usage(format!("`qi release sign` requires `{k}`")))
            };
            sign_release(
                Path::new(req("--publisher")?),
                req("--version")?,
                opts.get("--channel").copied().unwrap_or("stable"),
                Path::new(req("--artifact")?),
                req("--target")?,
                req("--url")?,
                Path::new(req("--out")?),
            )
        }
        "verify" => {
            let opts = parse_flags(
                args,
                &[
                    "--dir",
                    "--trust-root",
                    "--source",
                    "--artifact",
                    "--min-version",
                ],
                &[],
            )?;
            let req = |k: &str| {
                opts.get(k)
                    .copied()
                    .ok_or_else(|| CliError::Usage(format!("`qi release verify` requires `{k}`")))
            };
            let dir = Path::new(req("--dir")?);
            let manifest_data = fs::read(dir.join("release-manifest.json"))
                .map_err(|e| release_error(format!("cannot read release-manifest.json: {e}")))?;
            let keys_data = fs::read(dir.join("keys.json"))
                .map_err(|e| release_error(format!("cannot read keys.json: {e}")))?;
            let min_ver = match opts.get("--min-version") {
                Some(v) => Some(
                    Version::parse(v)
                        .map_err(|e| release_error(format!("invalid --min-version: {e}")))?,
                ),
                None => None,
            };
            let verified = verify_manifest_bytes(
                &manifest_data,
                &keys_data,
                Path::new(req("--trust-root")?),
                req("--source")?,
                min_ver.as_ref(),
            )?;
            if let Some(art_path) = opts.get("--artifact") {
                let (actual_bytes, actual_sha) = hash_file(Path::new(art_path))?;
                if actual_bytes != verified.artifact_bytes || actual_sha != verified.artifact_sha256
                {
                    return Err(release_error(format!(
                        "artifact integrity mismatch: expected {} bytes ({}), got {} bytes ({})",
                        verified.artifact_bytes, verified.artifact_sha256, actual_bytes, actual_sha
                    )));
                }
            }
            Ok(serde_json::to_string_pretty(&json!({
                "status": "verified",
                "channel": verified.channel,
                "version": verified.version.to_string(),
                "target": verified.target,
                "artifact_bytes": verified.artifact_bytes,
                "artifact_sha256": verified.artifact_sha256,
            }))
            .unwrap())
        }
        _ => Err(CliError::Usage(format!(
            "unknown release action `{action}`; expected `sign` or `verify`"
        ))),
    }
}

pub(crate) fn dispatch_self_update(args: &[String]) -> Result<String, CliError> {
    let opts = parse_flags(
        args,
        &[
            "--check",
            "--from",
            "--trust-root",
            "--current-version",
            "--target",
            "--allow-http",
        ],
        &["--check", "--allow-http"],
    )?;
    if !opts.contains_key("--check") {
        return Err(CliError::Usage(
            "`qi self-update` currently requires `--check` (verified channel inspection)".into(),
        ));
    }
    let base = opts
        .get("--from")
        .copied()
        .ok_or_else(|| CliError::Usage("`qi self-update --check` requires `--from URL`".into()))?
        .trim_end_matches('/');
    let trust_root = opts.get("--trust-root").copied().ok_or_else(|| {
        CliError::Usage("`qi self-update --check` requires `--trust-root FILE`".into())
    })?;
    let allow_http = opts.contains_key("--allow-http");
    let current_str = opts
        .get("--current-version")
        .copied()
        .unwrap_or(env!("CARGO_PKG_VERSION"));
    let current = Version::parse(current_str)
        .map_err(|e| release_error(format!("invalid --current-version: {e}")))?;

    let keys_data = http_get_bounded(&format!("{base}/keys.json"), allow_http)?;
    let manifest_data = http_get_bounded(&format!("{base}/release-manifest.json"), allow_http)?;
    let verified = verify_manifest_bytes(
        &manifest_data,
        &keys_data,
        Path::new(trust_root),
        base,
        Some(&current),
    )?;
    if let Some(expected_target) = opts.get("--target") {
        if verified.target != *expected_target {
            return Err(release_error(format!(
                "release target `{}` does not match requested `{expected_target}`",
                verified.target
            )));
        }
    }
    let update_available = verified.version > current;
    Ok(serde_json::to_string_pretty(&json!({
        "status": if update_available { "update_available" } else { "up_to_date" },
        "current_version": current.to_string(),
        "latest_version": verified.version.to_string(),
        "channel": verified.channel,
        "target": verified.target,
        "artifact_url": verified.artifact_url,
        "artifact_bytes": verified.artifact_bytes,
        "artifact_sha256": verified.artifact_sha256,
    }))
    .unwrap())
}
