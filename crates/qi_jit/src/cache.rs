//! Bounded LRU resident native code cache.
//!
//! Guarantees strict upper bounds on resident executable memory (`max_bytes`,
//! default 16 MiB) and cached program count (`max_programs`, default 128).
//! Evicted entries drop their `Arc<CompiledModule>`, returning OS pages via
//! `VirtualFree`/`munmap` as soon as in-flight invocations finish.
//! Uses zero background threads (0.0% idle CPU).

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::CompiledModule;

/// Hard memory-residency configuration for the native code cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CacheConfig {
    /// Maximum OS-mapped executable bytes allowed in the resident cache.
    pub max_bytes: usize,
    /// Maximum number of distinct compiled programs kept resident.
    pub max_programs: usize,
}

impl Default for CacheConfig {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024, // 16 MiB hard ceiling
            max_programs: 128,
        }
    }
}

/// Live telemetry snapshot of the resident native code cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CacheStats {
    pub resident_programs: usize,
    pub resident_mapped_bytes: usize,
    pub resident_code_bytes: usize,
    pub max_bytes: usize,
    pub max_programs: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
}

struct Entry {
    module: Arc<CompiledModule>,
    mapped_bytes: usize,
    code_bytes: usize,
}

struct Inner {
    config: CacheConfig,
    entries: HashMap<[u8; 32], Entry>,
    /// Back = most recently used, Front = least recently used.
    lru: VecDeque<[u8; 32]>,
    resident_mapped_bytes: usize,
    resident_code_bytes: usize,
    hits: u64,
    misses: u64,
    evictions: u64,
}

/// Thread-safe, bounded LRU cache of compiled native x86-64 modules.
///
/// Concurrent threads only take the lock briefly to clone an `Arc<CompiledModule>`,
/// then execute the native machine code completely lock-free.
pub struct ResidentCodeCache {
    inner: Mutex<Inner>,
}

impl ResidentCodeCache {
    pub fn new(config: CacheConfig) -> Self {
        Self {
            inner: Mutex::new(Inner {
                config,
                entries: HashMap::new(),
                lru: VecDeque::new(),
                resident_mapped_bytes: 0,
                resident_code_bytes: 0,
                hits: 0,
                misses: 0,
                evictions: 0,
            }),
        }
    }

    /// Looks up a compiled module by its 32-byte bytecode identity hash.
    pub fn get(&self, key: &[u8; 32]) -> Option<Arc<CompiledModule>> {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.entries.get(key) {
            let module = Arc::clone(&entry.module);
            guard.hits += 1;
            if let Some(pos) = guard.lru.iter().position(|k| k == key) {
                guard.lru.remove(pos);
            }
            guard.lru.push_back(*key);
            Some(module)
        } else {
            guard.misses += 1;
            None
        }
    }

    /// Inserts a newly compiled module, evicting least-recently-used entries
    /// until both `max_bytes` and `max_programs` limits are satisfied.
    ///
    /// If a single module alone exceeds `max_bytes`, it is still returned to
    /// the caller for execution without being retained in the resident cache.
    pub fn insert(&self, key: [u8; 32], module: Arc<CompiledModule>) -> Arc<CompiledModule> {
        let mapped_bytes = module.mapped_bytes();
        let code_bytes = module.code_bytes();
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.config.max_programs == 0 || mapped_bytes > guard.config.max_bytes {
            return module;
        }
        if let Some(prev) = guard.entries.remove(&key) {
            guard.resident_mapped_bytes = guard
                .resident_mapped_bytes
                .saturating_sub(prev.mapped_bytes);
            guard.resident_code_bytes = guard.resident_code_bytes.saturating_sub(prev.code_bytes);
            if let Some(pos) = guard.lru.iter().position(|k| k == &key) {
                guard.lru.remove(pos);
            }
        }
        while (guard.entries.len() >= guard.config.max_programs
            || guard.resident_mapped_bytes + mapped_bytes > guard.config.max_bytes)
            && !guard.lru.is_empty()
        {
            if let Some(oldest_key) = guard.lru.pop_front() {
                if let Some(evicted) = guard.entries.remove(&oldest_key) {
                    guard.resident_mapped_bytes = guard
                        .resident_mapped_bytes
                        .saturating_sub(evicted.mapped_bytes);
                    guard.resident_code_bytes = guard
                        .resident_code_bytes
                        .saturating_sub(evicted.code_bytes);
                    guard.evictions += 1;
                }
            }
        }
        guard.resident_mapped_bytes += mapped_bytes;
        guard.resident_code_bytes += code_bytes;
        guard.entries.insert(
            key,
            Entry {
                module: Arc::clone(&module),
                mapped_bytes,
                code_bytes,
            },
        );
        guard.lru.push_back(key);
        module
    }

    /// Drops all cached native modules, returning OS pages immediately.
    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.clear();
        guard.lru.clear();
        guard.resident_mapped_bytes = 0;
        guard.resident_code_bytes = 0;
    }

    /// Returns a snapshot of current memory-residency metrics.
    pub fn stats(&self) -> CacheStats {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        CacheStats {
            resident_programs: guard.entries.len(),
            resident_mapped_bytes: guard.resident_mapped_bytes,
            resident_code_bytes: guard.resident_code_bytes,
            max_bytes: guard.config.max_bytes,
            max_programs: guard.config.max_programs,
            hits: guard.hits,
            misses: guard.misses,
            evictions: guard.evictions,
        }
    }
}
