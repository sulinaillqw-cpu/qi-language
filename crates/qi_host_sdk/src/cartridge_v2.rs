#![forbid(unsafe_code)]

//! Unified Commercial Signed Cartridge Standard (`.qicart` v2).
//!
//! Unifies least-privilege capability manifests (`permissions`, `max_instructions`,
//! `timeout_ms`, domain/author/version metadata) with Ed25519 root-chain signing,
//! anti-rollback `version_seq`, key revocation, and deterministic binary canonical
//! signing bytes that are 100% verifiable by both Rust (`qi_host_sdk`) and pure-Jin
//! (`stdlib/ed25519_verify.lyi`) without fragile JSON canonicalization.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use ring::signature::{self, Ed25519KeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::limits::OperationLimits;
use crate::program::{HostError, Program};

pub const QICART_V2_FORMAT: &str = "qi-cartridge";
pub const QICART_V2_SCHEMA_VERSION: u32 = 2;
pub const QICART_V2_SIGNING_DOMAIN: &[u8] = b"Qi unified cartridge\0v2\0Ed25519\0";
pub const QICART_V2_DEFAULT_MAX_ARTIFACT_BYTES: usize = 8 * 1024 * 1024;
pub const QICART_V2_MAX_PERMISSIONS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QicartManifest {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub version_seq: u64,
    pub domain: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    pub entry_function: String,
    pub max_instructions: u64,
    pub timeout_ms: u64,
    pub abi: String,
    pub artifact_format_version: u32,
    pub artifact_sha256: String,
    pub artifact_bytes_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QicartV2 {
    pub format: String,
    pub schema_version: u32,
    pub manifest: QicartManifest,
    pub artifact_hex: String,
    pub signature_alg: String,
    pub key_id: String,
    pub public_key_hex: String,
    pub signature_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QicartBuildMeta {
    pub id: String,
    pub name: String,
    pub author: String,
    pub version: String,
    pub version_seq: u64,
    pub domain: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    pub entry_function: String,
    pub max_instructions: u64,
    pub timeout_ms: u64,
    #[serde(default = "default_abi_dual")]
    pub abi: String,
}

fn default_abi_dual() -> String {
    "dual".to_owned()
}

#[derive(Debug, Clone, Default)]
pub struct QicartVerifyPolicy {
    /// Allowed 64-hex-char Ed25519 public keys. Empty rejects unless `allow_self_signed` is true.
    pub trusted_public_keys_hex: Vec<String>,
    /// Explicitly revoked `key_id` values (first 16 hex chars of SHA-256(public_key)).
    pub revoked_key_ids: Vec<String>,
    /// Anti-rollback floor: `manifest.version_seq >= min_version_seq`.
    pub min_version_seq: u64,
    /// Optional least-privilege permission allowlist. When `Some`, every permission
    /// requested by the cartridge must appear in this list.
    pub allowed_permissions: Option<Vec<String>>,
    /// Maximum `.lybc` artifact payload size in bytes (0 = default 8 MiB).
    pub max_artifact_bytes: usize,
    /// Dev/test escape hatch allowing a cartridge's embedded public key when
    /// `trusted_public_keys_hex` is empty. Production hosts should keep `false`.
    pub allow_self_signed: bool,
}

#[derive(Debug, Clone)]
pub struct VerifiedQicartV2 {
    pub manifest: QicartManifest,
    pub key_id: String,
    pub public_key_hex: String,
    pub artifact_bytes: Vec<u8>,
}

impl VerifiedQicartV2 {
    /// Decodes and verifies the signed `.lybc` bytecode into a runnable `Program`.
    pub fn load_program(&self) -> Result<Program, HostError> {
        Program::from_artifact_bytes(&self.artifact_bytes)
    }

    /// Clamps host execution limits to the stricter of host vs. cartridge ceilings.
    pub fn clamp_limits(&self, mut host: OperationLimits) -> OperationLimits {
        if self.manifest.max_instructions > 0 {
            host.execution.execution.max_instructions = host
                .execution
                .execution
                .max_instructions
                .min(self.manifest.max_instructions);
        }
        if self.manifest.timeout_ms > 0 {
            let cart_deadline = Instant::now() + Duration::from_millis(self.manifest.timeout_ms);
            host.execution.execution.deadline = match host.execution.execution.deadline {
                Some(h) => Some(h.min(cart_deadline)),
                None => Some(cart_deadline),
            };
        }
        host
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn hex_decode(text: &str) -> Result<Vec<u8>, String> {
    let s = text.trim();
    if s.is_empty() || s.len() % 2 != 0 {
        return Err("invalid hex string length".to_owned());
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    let bytes = s.as_bytes();
    for i in (0..bytes.len()).step_by(2) {
        let hi = (bytes[i] as char)
            .to_digit(16)
            .ok_or_else(|| "invalid hex digit".to_owned())? as u8;
        let lo = (bytes[i + 1] as char)
            .to_digit(16)
            .ok_or_else(|| "invalid hex digit".to_owned())? as u8;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

pub fn compute_key_id(public_key: &[u8]) -> String {
    let digest = Sha256::digest(public_key);
    hex_encode(&digest[..8])
}

fn validate_slug(field: &str, value: &str, max_len: usize) -> Result<(), String> {
    if value.is_empty() || value.len() > max_len {
        return Err(format!("`{field}` length must be 1..={max_len}"));
    }
    if !value
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':' | b'/'))
    {
        return Err(format!("`{field}` contains invalid characters: `{value}`"));
    }
    Ok(())
}

fn normalize_permissions(perms: &[String]) -> Result<Vec<String>, String> {
    if perms.len() > QICART_V2_MAX_PERMISSIONS {
        return Err(format!(
            "cartridge exceeds max {QICART_V2_MAX_PERMISSIONS} permissions"
        ));
    }
    let mut set = BTreeSet::new();
    for p in perms {
        let trimmed = p.trim();
        validate_slug("permission", trimmed, 64)?;
        set.insert(trimmed.to_owned());
    }
    Ok(set.into_iter().collect())
}

fn push_len_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

/// Binary canonical signing transcript — 100% independent of JSON formatting or
/// key ordering so both Rust (`ring`) and pure-Jin (`ed25519_verify.lyi`) verify
/// the exact same byte slice.
pub fn canonical_signing_bytes(
    manifest: &QicartManifest,
    artifact_sha256_raw: &[u8; 32],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(256);
    out.extend_from_slice(QICART_V2_SIGNING_DOMAIN);
    push_len_str(&mut out, &manifest.id);
    push_len_str(&mut out, &manifest.name);
    push_len_str(&mut out, &manifest.author);
    push_len_str(&mut out, &manifest.version);
    out.extend_from_slice(&manifest.version_seq.to_le_bytes());
    push_len_str(&mut out, &manifest.domain);
    push_len_str(&mut out, &manifest.description);
    out.extend_from_slice(&(manifest.tags.len() as u32).to_le_bytes());
    for tag in &manifest.tags {
        push_len_str(&mut out, tag);
    }
    out.extend_from_slice(&(manifest.permissions.len() as u32).to_le_bytes());
    for perm in &manifest.permissions {
        push_len_str(&mut out, perm);
    }
    push_len_str(&mut out, &manifest.entry_function);
    out.extend_from_slice(&manifest.max_instructions.to_le_bytes());
    out.extend_from_slice(&manifest.timeout_ms.to_le_bytes());
    push_len_str(&mut out, &manifest.abi);
    out.extend_from_slice(&manifest.artifact_format_version.to_le_bytes());
    out.extend_from_slice(&(manifest.artifact_bytes_len as u64).to_le_bytes());
    out.extend_from_slice(artifact_sha256_raw);
    out
}

fn validate_manifest_fields(manifest: &QicartManifest) -> Result<(), String> {
    validate_slug("id", &manifest.id, 80)?;
    if manifest.name.trim().is_empty() || manifest.name.len() > 128 {
        return Err("`name` length must be 1..=128".to_owned());
    }
    if manifest.author.trim().is_empty() || manifest.author.len() > 80 {
        return Err("`author` length must be 1..=80".to_owned());
    }
    validate_slug("version", &manifest.version, 64)?;
    if manifest.version_seq == 0 {
        return Err("`version_seq` must be >= 1".to_owned());
    }
    validate_slug("domain", &manifest.domain, 64)?;
    validate_slug("entry_function", &manifest.entry_function, 128)?;
    if manifest.max_instructions == 0 {
        return Err("`max_instructions` must be > 0".to_owned());
    }
    if manifest.timeout_ms == 0 || manifest.timeout_ms > 300_000 {
        return Err("`timeout_ms` must be in 1..=300000".to_owned());
    }
    if !matches!(
        manifest.abi.as_str(),
        "QI_BIN_ABI_V1" | "QI_JIN_POD_ABI_V1" | "dual"
    ) {
        return Err(format!(
            "unsupported cartridge ABI `{}` (expected QI_BIN_ABI_V1, QI_JIN_POD_ABI_V1, or dual)",
            manifest.abi
        ));
    }
    if manifest.permissions.len() > QICART_V2_MAX_PERMISSIONS {
        return Err("too many cartridge permissions".to_owned());
    }
    for p in &manifest.permissions {
        validate_slug("permission", p, 64)?;
    }
    Ok(())
}

/// Packs a compiled `.lybc` artifact and metadata into an Ed25519-signed `.qicart` v2 cartridge.
pub fn pack_qicart_v2_from_artifact(
    meta: &QicartBuildMeta,
    artifact_bytes: &[u8],
    pkcs8_private_key: &[u8],
) -> Result<QicartV2, String> {
    if artifact_bytes.is_empty() || artifact_bytes.len() > QICART_V2_DEFAULT_MAX_ARTIFACT_BYTES {
        return Err(format!(
            "artifact size {} out of bounds (1..={})",
            artifact_bytes.len(),
            QICART_V2_DEFAULT_MAX_ARTIFACT_BYTES
        ));
    }
    // Validate that the artifact is genuinely decodable and exposes `entry_function`.
    let prog = Program::from_artifact_bytes(artifact_bytes)
        .map_err(|e| format!("invalid .lybc artifact: {}", e.describe(None)))?;
    prog.bind_any(&meta.entry_function)
        .map_err(|e| format!("entry_function `{}` not found: {}", meta.entry_function, e.describe(None)))?;

    let key_pair = Ed25519KeyPair::from_pkcs8(pkcs8_private_key)
        .map_err(|_| "invalid Ed25519 PKCS#8 private key".to_owned())?;
    let pub_bytes = key_pair.public_key().as_ref();
    let key_id = compute_key_id(pub_bytes);

    let sha_raw_vec = Sha256::digest(artifact_bytes);
    let mut sha_raw = [0u8; 32];
    sha_raw.copy_from_slice(sha_raw_vec.as_slice());

    let perms = normalize_permissions(&meta.permissions)?;
    let mut tags: Vec<String> = meta
        .tags
        .iter()
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    tags.sort();
    tags.dedup();

    let detected_format_version = if artifact_bytes.len() >= 8
        && &artifact_bytes[..6] == lyi_build::ARTIFACT_MAGIC
    {
        u16::from_le_bytes([artifact_bytes[6], artifact_bytes[7]]) as u32
    } else {
        lyi_build::LATEST_ARTIFACT_FORMAT_VERSION as u32
    };

    let manifest = QicartManifest {
        id: meta.id.trim().to_owned(),
        name: meta.name.trim().to_owned(),
        author: meta.author.trim().to_owned(),
        version: meta.version.trim().to_owned(),
        version_seq: meta.version_seq,
        domain: meta.domain.trim().to_owned(),
        description: meta.description.trim().to_owned(),
        tags,
        permissions: perms,
        entry_function: meta.entry_function.trim().to_owned(),
        max_instructions: meta.max_instructions,
        timeout_ms: meta.timeout_ms,
        abi: meta.abi.trim().to_owned(),
        artifact_format_version: detected_format_version,
        artifact_sha256: hex_encode(&sha_raw),
        artifact_bytes_len: artifact_bytes.len(),
    };
    validate_manifest_fields(&manifest)?;

    let signing_bytes = canonical_signing_bytes(&manifest, &sha_raw);
    let sig = key_pair.sign(&signing_bytes);

    Ok(QicartV2 {
        format: QICART_V2_FORMAT.to_owned(),
        schema_version: QICART_V2_SCHEMA_VERSION,
        manifest,
        artifact_hex: hex_encode(artifact_bytes),
        signature_alg: "Ed25519".to_owned(),
        key_id,
        public_key_hex: hex_encode(pub_bytes),
        signature_hex: hex_encode(sig.as_ref()),
    })
}

/// Packs a live compiled `Program` into an Ed25519-signed `.qicart` v2 cartridge.
pub fn pack_qicart_v2(
    meta: &QicartBuildMeta,
    program: &Program,
    pkcs8_private_key: &[u8],
) -> Result<QicartV2, String> {
    let artifact_bytes = program
        .to_artifact_bytes()
        .map_err(|e| format!("cannot encode program to .lybc: {}", e.describe(None)))?;
    pack_qicart_v2_from_artifact(meta, &artifact_bytes, pkcs8_private_key)
}

/// Strictly verifies a `.qicart` v2 cartridge (format, schema, Ed25519 signature,
/// key trust & revocation, anti-rollback `version_seq`, SHA-256 payload integrity,
/// and least-privilege permissions).
pub fn verify_qicart_v2(
    cart: &QicartV2,
    policy: &QicartVerifyPolicy,
) -> Result<VerifiedQicartV2, String> {
    if cart.format != QICART_V2_FORMAT {
        return Err(format!(
            "unsupported cartridge format `{}` (expected `{QICART_V2_FORMAT}`)",
            cart.format
        ));
    }
    if cart.schema_version != QICART_V2_SCHEMA_VERSION {
        return Err(format!(
            "unsupported cartridge schema_version {} (expected {QICART_V2_SCHEMA_VERSION})",
            cart.schema_version
        ));
    }
    if cart.signature_alg != "Ed25519" {
        return Err(format!("unsupported signature algorithm `{}`", cart.signature_alg));
    }
    validate_manifest_fields(&cart.manifest)?;

    if cart.manifest.version_seq < policy.min_version_seq {
        return Err(format!(
            "cartridge rollback rejected: version_seq {} < required floor {}",
            cart.manifest.version_seq, policy.min_version_seq
        ));
    }

    if let Some(ref allowed) = policy.allowed_permissions {
        let allow_set: BTreeSet<&str> = allowed.iter().map(String::as_str).collect();
        for perm in &cart.manifest.permissions {
            if !allow_set.contains(perm.as_str()) {
                return Err(format!(
                    "cartridge requests unauthorized permission `{perm}`"
                ));
            }
        }
    }

    let pub_bytes = hex_decode(&cart.public_key_hex)
        .map_err(|e| format!("invalid public_key_hex: {e}"))?;
    if pub_bytes.len() != 32 {
        return Err(format!(
            "Ed25519 public key must be 32 bytes, got {}",
            pub_bytes.len()
        ));
    }
    let derived_key_id = compute_key_id(&pub_bytes);
    if derived_key_id != cart.key_id {
        return Err(format!(
            "key_id mismatch: header `{}` != derived `{derived_key_id}`",
            cart.key_id
        ));
    }
    if policy.revoked_key_ids.iter().any(|r| r == &derived_key_id) {
        return Err(format!("signing key `{derived_key_id}` has been revoked"));
    }

    let normalized_pub_hex = hex_encode(&pub_bytes);
    if !policy.trusted_public_keys_hex.is_empty() {
        let trusted = policy
            .trusted_public_keys_hex
            .iter()
            .any(|k| k.trim().eq_ignore_ascii_case(&normalized_pub_hex));
        if !trusted {
            return Err(format!(
                "signing key `{derived_key_id}` is not in trusted publisher key set"
            ));
        }
    } else if !policy.allow_self_signed {
        return Err("no trusted_public_keys_hex supplied and allow_self_signed is false".to_owned());
    }

    let max_bytes = if policy.max_artifact_bytes == 0 {
        QICART_V2_DEFAULT_MAX_ARTIFACT_BYTES
    } else {
        policy.max_artifact_bytes
    };
    if cart.artifact_hex.len() / 2 > max_bytes {
        return Err(format!(
            "cartridge artifact exceeds max_artifact_bytes ({max_bytes})"
        ));
    }
    let artifact_bytes =
        hex_decode(&cart.artifact_hex).map_err(|e| format!("invalid artifact_hex: {e}"))?;
    if artifact_bytes.len() != cart.manifest.artifact_bytes_len {
        return Err(format!(
            "artifact length mismatch: declared {} != actual {}",
            cart.manifest.artifact_bytes_len,
            artifact_bytes.len()
        ));
    }
    let actual_sha = Sha256::digest(&artifact_bytes);
    let mut sha_raw = [0u8; 32];
    sha_raw.copy_from_slice(actual_sha.as_slice());
    let actual_sha_hex = hex_encode(&sha_raw);
    if !actual_sha_hex.eq_ignore_ascii_case(&cart.manifest.artifact_sha256) {
        return Err("cartridge artifact SHA-256 tamper detected".to_owned());
    }

    let sig_bytes = hex_decode(&cart.signature_hex)
        .map_err(|e| format!("invalid signature_hex: {e}"))?;
    if sig_bytes.len() != 64 {
        return Err(format!(
            "Ed25519 signature must be 64 bytes, got {}",
            sig_bytes.len()
        ));
    }
    let signing_bytes = canonical_signing_bytes(&cart.manifest, &sha_raw);
    let verifier = signature::UnparsedPublicKey::new(&signature::ED25519, &pub_bytes);
    verifier
        .verify(&signing_bytes, &sig_bytes)
        .map_err(|_| "Ed25519 signature verification failed (tampered cartridge)".to_owned())?;

    Ok(VerifiedQicartV2 {
        manifest: cart.manifest.clone(),
        key_id: derived_key_id,
        public_key_hex: normalized_pub_hex,
        artifact_bytes,
    })
}

/// Generates a fresh Ed25519 key pair `(pkcs8_private_bytes, public_key_hex, key_id)`.
pub fn generate_ed25519_keypair() -> Result<(Vec<u8>, String, String), String> {
    let rng = ring::rand::SystemRandom::new();
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rng)
        .map_err(|_| "failed to generate Ed25519 key pair".to_owned())?;
    let kp = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| "failed to parse generated Ed25519 key pair".to_owned())?;
    let pub_bytes = kp.public_key().as_ref();
    Ok((
        pkcs8.as_ref().to_vec(),
        hex_encode(pub_bytes),
        compute_key_id(pub_bytes),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stdlib::StdAttachmentMode;
    use qi_frontend::QiSourceFile;

    #[test]
    fn qicart_v2_sign_verify_tamper_rollback_and_permission_gates() {
        let (pkcs8, pub_hex, key_id) = generate_ed25519_keypair().unwrap();
        let src = r#"
pub fun double_clamped(x: Int) -> Int {
    if x < 0 { return 0 }
    return x * 2
}
fun main() {}
"#;
        let prog = Program::compile_with_std(
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: src.to_owned(),
            }],
            StdAttachmentMode::Auto,
        )
        .unwrap();

        let meta = QicartBuildMeta {
            id: "psr.studio.double".to_owned(),
            name: "PSR Studio Double".to_owned(),
            author: "Qi Team".to_owned(),
            version: "2.0.0".to_owned(),
            version_seq: 5,
            domain: "psr-creative".to_owned(),
            description: "Deterministic clamped multiplier".to_owned(),
            tags: vec!["photo".to_owned(), "modeling".to_owned()],
            permissions: vec!["photo".to_owned(), "modeling".to_owned()],
            entry_function: "double_clamped".to_owned(),
            max_instructions: 50_000,
            timeout_ms: 250,
            abi: "dual".to_owned(),
        };

        let cart = pack_qicart_v2(&meta, &prog, &pkcs8).unwrap();
        assert_eq!(cart.key_id, key_id);
        assert_eq!(cart.manifest.permissions, vec!["modeling", "photo"]);

        // 1. Valid verification with trusted publisher key & allowed permissions
        let policy = QicartVerifyPolicy {
            trusted_public_keys_hex: vec![pub_hex.clone()],
            revoked_key_ids: vec![],
            min_version_seq: 5,
            allowed_permissions: Some(vec![
                "modeling".to_owned(),
                "photo".to_owned(),
                "sculpt".to_owned(),
            ]),
            max_artifact_bytes: 0,
            allow_self_signed: false,
        };
        let verified = verify_qicart_v2(&cart, &policy).unwrap();
        let loaded = verified.load_program().unwrap();
        let f = loaded.bind_any("double_clamped").unwrap();
        let clamped = verified.clamp_limits(OperationLimits::default());
        assert_eq!(clamped.execution.execution.max_instructions, 50_000);
        let out = loaded
            .invoke_json_value(
                &f,
                &serde_json::json!([21]),
                &clamped,
                &crate::services::ServiceLimits::default(),
                Instant::now(),
                crate::limits::OperationUsage::default(),
            )
            .unwrap();
        assert_eq!(out.value, serde_json::json!(42));

        // 2. Tampering 1 field in manifest -> Ed25519 rejects
        let mut tampered_manifest = cart.clone();
        tampered_manifest.manifest.max_instructions = 999_999;
        assert!(verify_qicart_v2(&tampered_manifest, &policy).is_err());

        // 3. Tampering 1 byte in artifact_hex -> SHA-256 / Ed25519 rejects
        let mut tampered_art = cart.clone();
        let first = if tampered_art.artifact_hex.starts_with('0') {
            "1"
        } else {
            "0"
        };
        tampered_art.artifact_hex.replace_range(0..1, first);
        assert!(verify_qicart_v2(&tampered_art, &policy).is_err());

        // 4. Anti-rollback check rejects version_seq < floor
        let mut rollback_pol = policy.clone();
        rollback_pol.min_version_seq = 6;
        assert!(verify_qicart_v2(&cart, &rollback_pol).is_err());

        // 5. Unauthorized permission rejected
        let mut strict_perm = policy.clone();
        strict_perm.allowed_permissions = Some(vec!["photo".to_owned()]);
        assert!(verify_qicart_v2(&cart, &strict_perm).is_err());

        // 6. Revoked key rejected
        let mut revoked = policy.clone();
        revoked.revoked_key_ids = vec![key_id];
        assert!(verify_qicart_v2(&cart, &revoked).is_err());
    }
}
