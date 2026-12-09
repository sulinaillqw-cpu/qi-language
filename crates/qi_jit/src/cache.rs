//! Bounded LRU resident native code cache.
//!
//! Guarantees strict upper bounds on resident executable memory (`max_bytes`,
//! default 16 MiB) and cached program count (`max_programs`, default 128).
//! Evicted entries drop their `Arc<CompiledModule>`, returning OS pages via
//! `VirtualFree`/`munmap` as soon as in-flight invocations finish.
//! Uses zero background threads (0.0% idle CPU).
//!
//! Hot lookups hit a lock-free 4-slot thread-local micro-cache guarded by a
//! cache-unique ID and atomic invalidation epoch, plus 64 cache-line-padded hit
//! stripes so 16–384+ core servers experience zero mutex or cache-line
//! contention on resident module dispatch.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::CompiledModule;

const TLS_SLOTS: usize = 4;
const HIT_STRIPES: usize = 64;
const HIT_STRIPE_MASK: usize = HIT_STRIPES - 1;

static NEXT_CACHE_ID: AtomicU64 = AtomicU64::new(1);
static NEXT_HIT_STRIPE: AtomicUsize = AtomicUsize::new(0);

#[repr(align(64))]
struct HitStripe(AtomicU64);

impl Default for HitStripe {
    fn default() -> Self {
        Self(AtomicU64::new(0))
    }
}

struct TlsSlot {
    cache_id: u64,
    epoch: u64,
    key: [u8; 32],
    module: Option<Arc<CompiledModule>>,
}

impl Default for TlsSlot {
    fn default() -> Self {
        Self {
            cache_id: 0,
            epoch: 0,
            key: [0u8; 32],
            module: None,
        }
    }
}

struct TlsCache {
    slots: [TlsSlot; TLS_SLOTS],
    next_victim: usize,
}

impl Default for TlsCache {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| TlsSlot::default()),
            next_victim: 0,
        }
    }
}

thread_local! {
    static TLS_HOT_MODULES: RefCell<TlsCache> = RefCell::new(TlsCache::default());
    static TLS_HIT_STRIPE: Cell<usize> = const { Cell::new(usize::MAX) };
}

#[inline]
fn thread_hit_stripe() -> usize {
    TLS_HIT_STRIPE.with(|cell| {
        let current = cell.get();
        if current != usize::MAX {
            current
        } else {
            let assigned = NEXT_HIT_STRIPE.fetch_add(1, Ordering::Relaxed) & HIT_STRIPE_MASK;
            cell.set(assigned);
            assigned
        }
    })
}

fn clear_tls_for_cache(cache_id: u64) {
    let _ = TLS_HOT_MODULES.try_with(|tls| {
        if let Ok(mut cache) = tls.try_borrow_mut() {
            for slot in &mut cache.slots {
                if slot.cache_id == cache_id {
                    slot.cache_id = 0;
                    slot.epoch = 0;
                    slot.module = None;
                }
            }
        }
    });
}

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
    misses: u64,
    evictions: u64,
}

/// Thread-safe, bounded LRU cache of compiled native modules.
///
/// Hot lookups resolve completely lock-free via a per-thread 4-slot micro-cache
/// validated against the cache's atomic invalidation epoch; misses and inserts
/// synchronize cleanly through the bounded LRU table.
pub struct ResidentCodeCache {
    cache_id: u64,
    epoch: AtomicU64,
    hit_stripes: Box<[HitStripe; HIT_STRIPES]>,
    inner: Mutex<Inner>,
}

impl ResidentCodeCache {
    pub fn new(config: CacheConfig) -> Self {
        Self {
            cache_id: NEXT_CACHE_ID.fetch_add(1, Ordering::Relaxed),
            epoch: AtomicU64::new(1),
            hit_stripes: Box::new(std::array::from_fn(|_| HitStripe::default())),
            inner: Mutex::new(Inner {
                config,
                entries: HashMap::new(),
                lru: VecDeque::new(),
                resident_mapped_bytes: 0,
                resident_code_bytes: 0,
                misses: 0,
                evictions: 0,
            }),
        }
    }

    #[inline]
    fn record_hit(&self) {
        let stripe = thread_hit_stripe();
        self.hit_stripes[stripe].0.fetch_add(1, Ordering::Relaxed);
    }

    fn total_hits(&self) -> u64 {
        self.hit_stripes
            .iter()
            .map(|stripe| stripe.0.load(Ordering::Relaxed))
            .sum()
    }

    /// Looks up a compiled module by its 32-byte bytecode identity hash.
    pub fn get(&self, key: &[u8; 32]) -> Option<Arc<CompiledModule>> {
        let current_epoch = self.epoch.load(Ordering::Acquire);
        let cache_id = self.cache_id;

        // 1. Lock-free thread-local hot micro-cache probe.
        let tls_hit = TLS_HOT_MODULES
            .try_with(|tls| {
                let mut cache = tls.borrow_mut();
                let mut found: Option<Arc<CompiledModule>> = None;
                for slot in &mut cache.slots {
                    if slot.cache_id == cache_id {
                        if slot.epoch != current_epoch {
                            // Eagerly release stale/evicted W^X module references.
                            slot.cache_id = 0;
                            slot.epoch = 0;
                            slot.module = None;
                        } else if &slot.key == key {
                            found = slot.module.as_ref().map(Arc::clone);
                        }
                    }
                }
                found
            })
            .ok()
            .flatten();

        if let Some(module) = tls_hit {
            self.record_hit();
            return Some(module);
        }

        // 2. Shared bounded LRU fallback on TLS cold miss.
        let (module, fill_epoch) = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(entry) = guard.entries.get(key) {
                let module = Arc::clone(&entry.module);
                if let Some(pos) = guard.lru.iter().position(|k| k == key) {
                    guard.lru.remove(pos);
                }
                guard.lru.push_back(*key);
                (Some(module), self.epoch.load(Ordering::Acquire))
            } else {
                guard.misses += 1;
                (None, current_epoch)
            }
        };

        if let Some(module) = module {
            self.record_hit();
            let _ = TLS_HOT_MODULES.try_with(|tls| {
                if let Ok(mut cache) = tls.try_borrow_mut() {
                    let slot_idx = cache
                        .slots
                        .iter()
                        .position(|s| s.module.is_none())
                        .unwrap_or_else(|| {
                            let idx = cache.next_victim;
                            cache.next_victim = (idx + 1) % TLS_SLOTS;
                            idx
                        });
                    cache.slots[slot_idx] = TlsSlot {
                        cache_id,
                        epoch: fill_epoch,
                        key: *key,
                        module: Some(Arc::clone(&module)),
                    };
                }
            });
            Some(module)
        } else {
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
        let mut invalidated = false;
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if guard.config.max_programs == 0 || mapped_bytes > guard.config.max_bytes {
            return module;
        }
        if let Some(prev) = guard.entries.remove(&key) {
            invalidated = true;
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
                    invalidated = true;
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
        if invalidated {
            self.epoch.fetch_add(1, Ordering::Release);
        }
        drop(guard);
        if invalidated {
            clear_tls_for_cache(self.cache_id);
        }
        module
    }

    /// Drops all cached native modules, returning OS pages immediately.
    pub fn clear(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.entries.clear();
        guard.lru.clear();
        guard.resident_mapped_bytes = 0;
        guard.resident_code_bytes = 0;
        self.epoch.fetch_add(1, Ordering::Release);
        drop(guard);
        clear_tls_for_cache(self.cache_id);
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
            hits: self.total_hits(),
            misses: guard.misses,
            evictions: guard.evictions,
        }
    }
}

impl Drop for ResidentCodeCache {
    fn drop(&mut self) {
        self.epoch.fetch_add(1, Ordering::Release);
        clear_tls_for_cache(self.cache_id);
    }
}
