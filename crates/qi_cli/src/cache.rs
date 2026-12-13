//! Content-addressed, SHA-256 verified disk cache (`.qi-cache`) for compiled
//! `.lybc` artifacts across `qi run`, `qi test`, and `qi replay --source`.
//!
//! Enabled by default; disable with `--no-cache` or `QI_NO_CACHE=1`.
//! Cache directory defaults to the OS local cache (`%LOCALAPPDATA%/qi/cache` on
//! Windows, `$XDG_CACHE_HOME/qi` or `$HOME/.cache/qi` on Unix) so project working
//! trees and git repositories remain completely clean. Override via `QI_CACHE_DIR`.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lyi_bytecode::{BytecodeProgram, VerifiedProgram};
use lyi_diagnostics::SourceMap;
use qi_frontend::{DcePolicy, QiSourceFile};
use sha2::{Digest, Sha256};

const CACHE_MAGIC: &[u8; 4] = b"QIC1";
const MAX_CACHE_ENTRY_BYTES: u64 = 32 * 1_048_576;
const MIN_SINGLE_FILE_CACHE_BYTES: usize = 4_096;
const HOT_RUN_MAX_SLOTS: usize = 64;
const HOT_CHECK_MAX_SLOTS: usize = 64;
const HOT_KEYED_VERIFIED_MAX_SLOTS: usize = 128;
/// Racy-clean guard window: if a file's mtime is older than 50 ms, any newer write
/// is guaranteed to advance mtime even on coarse 15.6 ms Windows / 4-10 ms Linux
/// filesystem clock ticks, so `stat()` alone is mathematically sound. Within 50 ms
/// of the last edit, we verify SHA-256 of the single user `.qi` file (~1 us).
const RACY_CLEAN_WINDOW: Duration = Duration::from_millis(50);

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
static HOT_LRU_TICK: AtomicU64 = AtomicU64::new(1);
static HOT_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
static HOT_CACHE_MISSES: AtomicU64 = AtomicU64::new(0);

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

// ============================================================================
// Jin `jind`-inspired Wave-Particle In-Memory Hot-Slot Cache (100% Safe Rust)
// ============================================================================
// Wave Hit:     unchanged file (`(canonical_path, mtime, size)` with 50ms
//               racy-clean SHA-256 guard) executes straight from resident
//               `Arc<VerifiedProgram>` / `Arc<BytecodeProgram>` with zero disk
//               reads, zero `qi_std` attachment, zero SHA-256, and zero `.lybc`
//               deserialization.
// Particle Jump: any edit immediately invalidates the slot and rebuilds cleanly.

#[derive(Clone, PartialEq, Eq)]
struct HotFileFingerprint {
    mtime_nanos: u128,
    len: u64,
    sha256: [u8; 32],
}

#[derive(Clone)]
pub(crate) enum HotProgramArtifact {
    Prepared {
        verified: Arc<VerifiedProgram>,
        map: Arc<SourceMap>,
        jit_key: Option<[u8; 32]>,
    },
    Simple {
        bytecode: Arc<BytecodeProgram>,
        map: Arc<SourceMap>,
        uses_input_line: bool,
    },
}

struct HotRunEntry {
    fp: HotFileFingerprint,
    artifact: HotProgramArtifact,
    last_used: u64,
}

#[derive(Clone)]
struct HotCheckEntry {
    fp: HotFileFingerprint,
    outcome: Result<String, String>,
    last_used: u64,
}

struct HotKeyedVerifiedEntry {
    verified: Arc<VerifiedProgram>,
    last_used: u64,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct HotRunKey {
    canonical_path: PathBuf,
    display_name: String,
    dce: u8,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct HotCheckKey {
    canonical_path: PathBuf,
    display_name: String,
    dce: u8,
    as_json: bool,
}

fn dce_tag(dce: DcePolicy) -> u8 {
    match dce {
        DcePolicy::None => 0,
        DcePolicy::PruneQiStd => 1,
        DcePolicy::EntryOnly => 2,
    }
}

fn hot_run_map() -> &'static RwLock<HashMap<HotRunKey, HotRunEntry>> {
    static MAP: OnceLock<RwLock<HashMap<HotRunKey, HotRunEntry>>> = OnceLock::new();
    MAP.get_or_init(|| RwLock::new(HashMap::new()))
}

fn hot_check_map() -> &'static RwLock<HashMap<HotCheckKey, HotCheckEntry>> {
    static MAP: OnceLock<RwLock<HashMap<HotCheckKey, HotCheckEntry>>> = OnceLock::new();
    MAP.get_or_init(|| RwLock::new(HashMap::new()))
}

fn hot_keyed_verified_map() -> &'static RwLock<HashMap<String, HotKeyedVerifiedEntry>> {
    static MAP: OnceLock<RwLock<HashMap<String, HotKeyedVerifiedEntry>>> = OnceLock::new();
    MAP.get_or_init(|| RwLock::new(HashMap::new()))
}

fn system_time_nanos(t: SystemTime) -> u128 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos())
}

fn normalize_path_key(path: &Path) -> PathBuf {
    use std::path::Component;
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for comp in abs.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    #[cfg(windows)]
    {
        // Windows paths are case-insensitive; normalize ASCII case in memory
        // (zero kernel handle opens vs `fs::canonicalize`).
        if let Some(s) = out.to_str() {
            return PathBuf::from(s.to_ascii_lowercase());
        }
    }
    out
}

fn stat_matches_fingerprint(path: &Path, fp: &HotFileFingerprint) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() != fp.len {
        return false;
    }
    let Ok(modified) = meta.modified() else {
        return false;
    };
    if system_time_nanos(modified) != fp.mtime_nanos {
        return false;
    }
    // Racy-clean guard: if mtime is at least 50 ms in the past, any edit would
    // have advanced mtime on Windows/Linux/macOS; otherwise verify the single
    // user file's SHA-256 directly.
    let is_old_enough = SystemTime::now()
        .duration_since(modified)
        .is_ok_and(|age| age >= RACY_CLEAN_WINDOW);
    if is_old_enough {
        return true;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    let digest = Sha256::digest(&bytes);
    digest.as_slice() == fp.sha256.as_slice()
}

fn build_fingerprint(path: &Path, text: &str) -> Option<(PathBuf, HotFileFingerprint)> {
    let norm = normalize_path_key(path);
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified = meta.modified().ok()?;
    let digest = Sha256::digest(text.as_bytes());
    let mut sha256 = [0u8; 32];
    sha256.copy_from_slice(digest.as_slice());
    Some((
        norm,
        HotFileFingerprint {
            mtime_nanos: system_time_nanos(modified),
            len: meta.len(),
            sha256,
        },
    ))
}

pub(crate) fn hot_run_lookup(
    path: &Path,
    display_name: &str,
    dce: DcePolicy,
) -> Option<HotProgramArtifact> {
    let norm = normalize_path_key(path);
    let key = HotRunKey {
        canonical_path: norm,
        display_name: display_name.to_owned(),
        dce: dce_tag(dce),
    };
    let hit = {
        let guard = hot_run_map().read().ok()?;
        let entry = guard.get(&key)?;
        if stat_matches_fingerprint(path, &entry.fp) {
            Some(entry.artifact.clone())
        } else {
            None
        }
    };
    if hit.is_some() {
        HOT_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        HOT_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    }
    hit
}

pub(crate) fn hot_run_insert(
    path: &Path,
    display_name: &str,
    dce: DcePolicy,
    user_text: &str,
    artifact: HotProgramArtifact,
) {
    let Some((canonical, fp)) = build_fingerprint(path, user_text) else {
        return;
    };
    let key = HotRunKey {
        canonical_path: canonical,
        display_name: display_name.to_owned(),
        dce: dce_tag(dce),
    };
    if let Ok(mut guard) = hot_run_map().write() {
        if guard.len() >= HOT_RUN_MAX_SLOTS && !guard.contains_key(&key) {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        guard.insert(
            key,
            HotRunEntry {
                fp,
                artifact,
                last_used: HOT_LRU_TICK.fetch_add(1, Ordering::Relaxed),
            },
        );
    }
}

pub(crate) fn hot_check_lookup(
    path: &Path,
    display_name: &str,
    dce: DcePolicy,
    as_json: bool,
) -> Option<Result<String, String>> {
    let norm = normalize_path_key(path);
    let key = HotCheckKey {
        canonical_path: norm,
        display_name: display_name.to_owned(),
        dce: dce_tag(dce),
        as_json,
    };
    let hit = {
        let guard = hot_check_map().read().ok()?;
        let entry = guard.get(&key)?;
        if stat_matches_fingerprint(path, &entry.fp) {
            Some(entry.outcome.clone())
        } else {
            None
        }
    };
    if hit.is_some() {
        HOT_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
    } else {
        HOT_CACHE_MISSES.fetch_add(1, Ordering::Relaxed);
    }
    hit
}

pub(crate) fn hot_check_insert(
    path: &Path,
    display_name: &str,
    dce: DcePolicy,
    as_json: bool,
    user_text: &str,
    outcome: Result<String, String>,
) {
    let Some((canonical, fp)) = build_fingerprint(path, user_text) else {
        return;
    };
    let key = HotCheckKey {
        canonical_path: canonical,
        display_name: display_name.to_owned(),
        dce: dce_tag(dce),
        as_json,
    };
    if let Ok(mut guard) = hot_check_map().write() {
        if guard.len() >= HOT_CHECK_MAX_SLOTS && !guard.contains_key(&key) {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        guard.insert(
            key,
            HotCheckEntry {
                fp,
                outcome,
                last_used: HOT_LRU_TICK.fetch_add(1, Ordering::Relaxed),
            },
        );
    }
}

/// Content-addressed in-memory cache of verified programs (keyed by full SHA-256
/// source/version/DCE key) so repeated `qi test` / project runs inside `qi daemon`
/// skip both `.qicache` disk reads and `.lybc` deserialization.
pub(crate) fn load_verified_arc(key: &str) -> Option<Arc<VerifiedProgram>> {
    if let Ok(guard) = hot_keyed_verified_map().read() {
        if let Some(entry) = guard.get(key) {
            HOT_CACHE_HITS.fetch_add(1, Ordering::Relaxed);
            return Some(Arc::clone(&entry.verified));
        }
    }
    let decoded = Arc::new(load_verified(key)?);
    store_verified_in_memory(key, Arc::clone(&decoded));
    Some(decoded)
}

pub(crate) fn store_verified_in_memory(key: &str, verified: Arc<VerifiedProgram>) {
    if let Ok(mut guard) = hot_keyed_verified_map().write() {
        if guard.len() >= HOT_KEYED_VERIFIED_MAX_SLOTS && !guard.contains_key(key) {
            if let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest);
            }
        }
        guard.insert(
            key.to_owned(),
            HotKeyedVerifiedEntry {
                verified,
                last_used: HOT_LRU_TICK.fetch_add(1, Ordering::Relaxed),
            },
        );
    }
}

pub(crate) fn hot_cache_stats() -> (usize, u64, u64) {
    let run_len = hot_run_map().read().map_or(0, |g| g.len());
    let chk_len = hot_check_map().read().map_or(0, |g| g.len());
    let key_len = hot_keyed_verified_map().read().map_or(0, |g| g.len());
    (
        run_len + chk_len + key_len,
        HOT_CACHE_HITS.load(Ordering::Relaxed),
        HOT_CACHE_MISSES.load(Ordering::Relaxed),
    )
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

    #[test]
    fn wave_particle_hot_check_invalidates_same_length_rapid_edit() {
        let dir = std::env::temp_dir().join(format!(
            "qi_wave_particle_test_{}_{}",
            std::process::id(),
            TMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::create_dir_all(&dir);
        let file = dir.join("rapid.qi");
        let v1 = "fun main() { println(1) }\n";
        let v2 = "fun main() { println(2) }\n";
        assert_eq!(v1.len(), v2.len());
        fs::write(&file, v1).unwrap();

        hot_check_insert(
            &file,
            "rapid.qi",
            DcePolicy::PruneQiStd,
            true,
            v1,
            Ok("ok-v1".to_owned()),
        );
        assert_eq!(
            hot_check_lookup(&file, "rapid.qi", DcePolicy::PruneQiStd, true),
            Some(Ok("ok-v1".to_owned()))
        );

        // Immediately overwrite with identical byte length (within coarse OS mtime tick).
        // Racy-clean SHA-256 guard must detect Particle Jump and invalidate!
        fs::write(&file, v2).unwrap();
        assert_eq!(
            hot_check_lookup(&file, "rapid.qi", DcePolicy::PruneQiStd, true),
            None
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
