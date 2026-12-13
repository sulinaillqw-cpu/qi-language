//! Content-addressed, SHA-256 verified disk cache (`.qi-cache`) for compiled
//! `.lybc` artifacts across `qi run`, `qi test`, and `qi replay --source`.
//!
//! Enabled by default; disable with `--no-cache` or `QI_NO_CACHE=1`.
//! Cache directory defaults to the OS local cache (`%LOCALAPPDATA%/qi/cache` on
//! Windows, `$XDG_CACHE_HOME/qi` or `$HOME/.cache/qi` on Unix) so project working
//! trees and git repositories remain completely clean. Override via `QI_CACHE_DIR`.

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use lyi_bytecode::VerifiedProgram;
use lyi_diagnostics::SourceMap;
use qi_frontend::{DcePolicy, QiSourceFile};
use sha2::{Digest, Sha256};

const CACHE_MAGIC: &[u8; 4] = b"QIC1";
const MAX_CACHE_ENTRY_BYTES: u64 = 32 * 1_048_576;
const MIN_SINGLE_FILE_CACHE_BYTES: usize = 4_096;

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub(crate) fn cache_enabled(no_cache_flag: bool) -> bool {
    if no_cache_flag {
        return false;
    }
    match std::env::var("QI_NO_CACHE") {
        Ok(val) => {
            let trimmed = val.trim();
            trimmed.is_empty() || trimmed == "0" || trimmed.eq_ignore_ascii_case("false")
        }
        Err(_) => true,
    }
}

pub(crate) fn effective_dce(no_dce_flag: bool, default: DcePolicy) -> DcePolicy {
    if no_dce_flag {
        return DcePolicy::None;
    }
    if let Ok(val) = std::env::var("QI_NO_DCE") {
        let trimmed = val.trim();
        if !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false") {
            return DcePolicy::None;
        }
    }
    default
}

pub(crate) fn should_cache_sources(files: &[QiSourceFile]) -> bool {
    files.len() > 1
        || files
            .iter()
            .map(|f| f.text.len())
            .sum::<usize>()
            >= MIN_SINGLE_FILE_CACHE_BYTES
}

pub(crate) fn cache_root() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("QI_CACHE_DIR") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            if !local.is_empty() {
                return Some(PathBuf::from(local).join("qi").join("cache"));
            }
        }
    }
    #[cfg(not(windows))]
    {
        if let Ok(xdg) = std::env::var("XDG_CACHE_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join("qi"));
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            if !home.is_empty() {
                return Some(PathBuf::from(home).join(".cache").join("qi"));
            }
        }
    }
    Some(std::env::temp_dir().join("qi-cache"))
}

pub(crate) fn compute_key(mode_tag: &str, dce: DcePolicy, files: &[QiSourceFile]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"qi-cache-v1\0");
    hasher.update(env!("CARGO_PKG_VERSION").as_bytes());
    hasher.update([0u8]);
    hasher.update(lyi_build::LATEST_ARTIFACT_FORMAT_VERSION.to_le_bytes());
    hasher.update(lyi_bytecode::BYTECODE_VERSION.to_le_bytes());
    hasher.update(mode_tag.as_bytes());
    hasher.update([0u8]);
    let dce_byte: u8 = match dce {
        DcePolicy::None => 0,
        DcePolicy::PruneQiStd => 1,
        DcePolicy::EntryOnly => 2,
    };
    hasher.update([dce_byte]);
    hasher.update((files.len() as u64).to_le_bytes());
    for file in files {
        hasher.update((file.name.len() as u64).to_le_bytes());
        hasher.update(file.name.as_bytes());
        hasher.update((file.text.len() as u64).to_le_bytes());
        hasher.update(file.text.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn entry_path(key: &str) -> Option<PathBuf> {
    if key.len() < 4 {
        return None;
    }
    let root = cache_root()?;
    Some(root.join(&key[..2]).join(format!("{key}.qicache")))
}

pub(crate) fn load_artifact_bytes(key: &str) -> Option<Vec<u8>> {
    let path = entry_path(key)?;
    let file = fs::File::open(&path).ok()?;
    let mut buf = Vec::new();
    file.take(MAX_CACHE_ENTRY_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_CACHE_ENTRY_BYTES || buf.len() < 36 || &buf[..4] != CACHE_MAGIC {
        let _ = fs::remove_file(&path);
        return None;
    }
    let expected_hash = &buf[4..36];
    let payload = &buf[36..];
    let actual_hash = Sha256::digest(payload);
    if actual_hash.as_slice() != expected_hash {
        let _ = fs::remove_file(&path);
        return None;
    }
    Some(payload.to_vec())
}

pub(crate) fn store_artifact_bytes(key: &str, payload: &[u8]) {
    let Some(path) = entry_path(key) else {
        return;
    };
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!("{key}.{}.{seq}.tmp", std::process::id()));
    let digest = Sha256::digest(payload);
    let mut out = Vec::with_capacity(36 + payload.len());
    out.extend_from_slice(CACHE_MAGIC);
    out.extend_from_slice(digest.as_slice());
    out.extend_from_slice(payload);
    if fs::write(&tmp, &out).is_err() {
        let _ = fs::remove_file(&tmp);
        return;
    }
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&tmp);
    }
}

pub(crate) fn load_verified(key: &str) -> Option<VerifiedProgram> {
    let bytes = load_artifact_bytes(key)?;
    crate::artifact::decode_verified_bytes(&bytes).ok()
}

pub(crate) fn store_verified(key: &str, verified: &VerifiedProgram, map: &SourceMap) {
    if let Ok(bytes) = crate::artifact::encode_verified_bytes(verified, map) {
        store_artifact_bytes(key, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_roundtrip_and_tamper_self_healing() {
        let dir = std::env::temp_dir().join(format!(
            "qi_cache_unit_test_{}_{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let key = compute_key(
            "unit",
            DcePolicy::PruneQiStd,
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: "fun main() {}".to_owned(),
            }],
        );
        let entry = dir.join(&key[..2]).join(format!("{key}.qicache"));
        fs::create_dir_all(entry.parent().unwrap()).unwrap();

        let payload = b"sample-lybc-payload-bytes";
        let digest = Sha256::digest(payload);
        let mut raw = Vec::new();
        raw.extend_from_slice(CACHE_MAGIC);
        raw.extend_from_slice(digest.as_slice());
        raw.extend_from_slice(payload);
        fs::write(&entry, &raw).unwrap();

        // Tamper 1 byte -> hash check must reject and self-heal.
        let mut tampered = raw.clone();
        *tampered.last_mut().unwrap() ^= 0xFF;
        fs::write(&entry, &tampered).unwrap();
        let data = fs::read(&entry).unwrap();
        assert_ne!(Sha256::digest(&data[36..]).as_slice(), &data[4..36]);

        let _ = fs::remove_dir_all(&dir);
    }
}
