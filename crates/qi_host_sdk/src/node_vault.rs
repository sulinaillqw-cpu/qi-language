#![forbid(unsafe_code)]

//! Regime-Adaptive Bounded Node-Rotation Engine (`NodeVault`, v1.6.0).
//!
//! Designed around empirical 1T–32T benchmarks across `S = 1..512` shards and
//! capacities `cap = 16..512` on multi-core x86-64:
//!
//! 1. **Automatic Regime Partitioning**:
//!    - Small/mid resident pools (`max_resident_nodes <= 256`) use a **Unified
//!      Single Pool (`num_regions = 1`)** to completely eliminate birthday-paradox
//!      shard collisions between hot nodes.
//!    - Large pools (`max_resident_nodes > 256`) partition into
//!      `num_regions = (max_resident_nodes / 128).clamp(1, 8)` regions so every
//!      region holds `>= 128` slots, bounding snapshot rebuild cost without
//!      re-introducing hash-slot collisions.
//! 2. **Zero-Lock O(1) Flat Open-Addressed L1 TLS Snapshot**:
//!    - Hot reads consult an epoch-validated thread-local copy of the region's
//!      immutable power-of-two open-addressed lookup table — ZERO RwLock, ZERO
//!      global cache-line writes, ZERO `Arc::clone` on TLS hits.
//! 3. **Non-Blocking `try_lock` Cold One-Shot Bypass**:
//!    - On cache miss, the cold node executes immediately without waiting on
//!      any promotion lock; promotion opportunistically calls `try_lock()` so
//!      heavy cold scans across 32 threads NEVER serialize behind a mutex.
//! 4. **TinyLFU Frequency-Guarded Admission + Dynamic `admission_k` + Aging**:
//!    - 4-bit Count-Min Sketch (periodic halving every `aging_window` ops) guards
//!      hot resident nodes from single-use cold scan pollution while allowing
//!      100% smooth replacement when the hot working set rotates completely.
//!    - Dynamically adjusts `admission_k` (`3` in steady/rotating regimes → `5`
//!      during heavy cold-scan storms when `cold_ratio_ewma > 35%`).
//! 5. **Strict Hard-Cap Enforcement**:
//!    - Both `resident_nodes <= max_resident_nodes` and `resident_bytes <= max_resident_bytes`
//!      are strictly enforced at all times with peak watermark telemetry.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::limits::{OperationLimits, OperationUsage, Stage};
use crate::non_matrix_math::HadamardBitPlaneVault;
use crate::program::{BoundFunction, HostError, HostErrorKind, MeasuredPodInvocation, Program};

/// Configuration for [`NodeVault`] and [`QiNodeVault`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeVaultConfig {
    /// Strict upper bound on resident hot nodes (minimum 1).
    pub max_resident_nodes: usize,
    /// Strict upper bound on total resident bytes (0 = unlimited bytes, node-count cap only).
    pub max_resident_bytes: usize,
    /// Base admission threshold (number of recent sightings before evicting a cold slot). Default: 3.
    pub base_admission_k: u8,
    /// Strict storm admission threshold activated when `cold_ratio > 35%`. Default: 5.
    pub storm_admission_k: u8,
    /// Number of cold-path observations between TinyLFU sketch halvings. Default: 4096.
    pub aging_window: u64,
}

impl Default for NodeVaultConfig {
    fn default() -> Self {
        Self {
            max_resident_nodes: 64,
            max_resident_bytes: 64 * 1024 * 1024,
            base_admission_k: 3,
            storm_admission_k: 5,
            aging_window: 4096,
        }
    }
}

/// Automatically detected workload regime reported in [`NodeVaultMetrics`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VaultRegime {
    /// Regime A: Steady hot working set (`cold_ratio <= 15%`).
    SteadyHot,
    /// Regime B: Heavy cold-scan storm (`cold_ratio > 35%`, `admission_k` tightened).
    ColdScanStorm,
    /// Regime C: Working-set rotation / moderate churn (`15% < cold_ratio <= 35%`).
    WorkingSetRotation,
}

impl VaultRegime {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SteadyHot => "steady_hot",
            Self::ColdScanStorm => "cold_scan_storm",
            Self::WorkingSetRotation => "working_set_rotation",
        }
    }
}

/// Configuration for bounded 2nd-order Markov next-node prefetching (`v1.8.0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Markov2PrefetchConfig {
    /// Number of 2-way associative buckets (`16..=4096`, rounded to power of two).
    /// Total entries = `2 * table_buckets` (default `256` buckets = 512 entries, ~20 KiB hard cap).
    pub table_buckets: usize,
    /// Minimum confidence (`1..=15`) required before issuing a proactive prefetch. Default: 2.
    pub min_confidence: u8,
    /// Maximum semantic/Markov lookahead prefetches per call (default: 1).
    pub max_lookahead: usize,
}

impl Default for Markov2PrefetchConfig {
    fn default() -> Self {
        Self {
            table_buckets: 256,
            min_confidence: 2,
            max_lookahead: 1,
        }
    }
}

/// Live telemetry snapshot of a [`NodeVault`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeVaultMetrics {
    pub active_regime: VaultRegime,
    pub num_regions: usize,
    pub resident_nodes: usize,
    pub peak_resident_nodes: usize,
    pub max_resident_nodes: usize,
    pub resident_bytes: usize,
    pub max_resident_bytes: usize,
    pub hits: u64,
    pub misses: u64,
    pub evictions: u64,
    pub cold_bypasses: u64,
    pub active_admission_k: u8,
    pub cold_ratio_permille: u64,
    pub hit_rate_permille: u64,
    pub markov2_predictions: u64,
    pub markov2_prefetches: u64,
    pub markov2_prefetch_hits: u64,
}

#[inline]
fn hash_u64(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    x ^ (x >> 33)
}

#[inline]
fn hash_str_id(name: &str) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &b in name.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    if h == 0 {
        1
    } else {
        h
    }
}

/// Compact 4-row × 256-column 8-bit Count-Min Sketch for TinyLFU admission (~1 KiB, L1-resident).
struct TinyLfuSketch {
    rows: [[u8; 256]; 4],
    ops: u64,
    aging_window: u64,
}

const MAX_SKETCH_FREQ: u8 = 15; // 4-bit TinyLFU saturating cap (prevents stale-hot lock-in on rotation)

impl TinyLfuSketch {
    fn new(aging_window: u64) -> Self {
        Self {
            rows: [[0u8; 256]; 4],
            ops: 0,
            aging_window: aging_window.max(128),
        }
    }

    #[inline]
    fn indices(key: u64) -> [usize; 4] {
        let h1 = hash_u64(key);
        let h2 = hash_u64(key.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x517c_c1b7_2722_0a95);
        [
            (h1 & 0xff) as usize,
            ((h1 >> 8) & 0xff) as usize,
            (h2 & 0xff) as usize,
            ((h2 >> 8) & 0xff) as usize,
        ]
    }

    fn increment(&mut self, key: u64) -> u8 {
        self.ops += 1;
        if self.ops >= self.aging_window {
            self.ops = 0;
            for row in &mut self.rows {
                for cell in row.iter_mut() {
                    *cell >>= 1;
                }
            }
        }
        let idx = Self::indices(key);
        let mut min_est = MAX_SKETCH_FREQ;
        for r in 0..4 {
            let v = self.rows[r][idx[r]].saturating_add(1).min(MAX_SKETCH_FREQ);
            self.rows[r][idx[r]] = v;
            if v < min_est {
                min_est = v;
            }
        }
        min_est
    }

    #[inline]
    fn estimate(&self, key: u64) -> u8 {
        let idx = Self::indices(key);
        let mut min_est = u8::MAX;
        for r in 0..4 {
            let v = self.rows[r][idx[r]];
            if v < min_est {
                min_est = v;
            }
        }
        min_est
    }
}

struct ResidentSlot<V> {
    key: u64,
    bytes: usize,
    value: Arc<V>,
    last_touch_tick: u64,
}

/// Immutable O(1) open-addressed flat lookup snapshot for zero-lock reads.
struct FlatRegionSnapshot<V> {
    epoch: u64,
    mask: usize,
    /// `0` key = empty slot; real keys are mapped via `non_zero_key`.
    keys: Vec<u64>,
    values: Vec<Option<Arc<V>>>,
    /// Dense contiguous resident entries (`len <= max_nodes`) for L1-resident hot-tier scans.
    entries: Vec<(u64, Arc<V>)>,
}

impl<V> FlatRegionSnapshot<V> {
    fn empty(epoch: u64) -> Self {
        Self {
            epoch,
            mask: 0,
            keys: vec![0],
            values: vec![None],
            entries: Vec::new(),
        }
    }

    fn build(epoch: u64, slots: &[ResidentSlot<V>]) -> Self {
        if slots.is_empty() {
            return Self::empty(epoch);
        }
        // Load factor <= 0.5 guarantees ~1.1 average probe length (L1-resident).
        let cap = (slots.len() * 2).next_power_of_two().max(4);
        let mask = cap - 1;
        let mut keys = vec![0u64; cap];
        let mut values: Vec<Option<Arc<V>>> = (0..cap).map(|_| None).collect();
        let mut entries: Vec<(u64, Arc<V>)> = Vec::with_capacity(slots.len());
        for slot in slots {
            let mut idx = (hash_u64(slot.key) as usize) & mask;
            while keys[idx] != 0 {
                idx = (idx + 1) & mask;
            }
            keys[idx] = slot.key;
            values[idx] = Some(Arc::clone(&slot.value));
            entries.push((slot.key, Arc::clone(&slot.value)));
        }
        Self {
            epoch,
            mask,
            keys,
            values,
            entries,
        }
    }

    #[inline]
    fn get(&self, key: u64) -> Option<&Arc<V>> {
        let mut idx = (hash_u64(key) as usize) & self.mask;
        loop {
            let k = self.keys[idx];
            if k == key {
                return self.values[idx].as_ref();
            }
            if k == 0 {
                return None;
            }
            idx = (idx + 1) & self.mask;
        }
    }
}

struct RegionWriterState<V> {
    slots: Vec<ResidentSlot<V>>,
    sketch: TinyLfuSketch,
    tick: u64,
    resident_bytes: usize,
}

const HOT_RING_SIZE: usize = 64; // power of 2 sampled hot-hit feedback ring

#[repr(align(64))]
struct AlignedEpoch(AtomicU64);

#[repr(align(64))]
struct AlignedHotRing {
    cursor: AtomicUsize,
    ring: [AtomicU64; HOT_RING_SIZE],
}

#[repr(align(64))]
struct AlignedWriter<V> {
    busy: AtomicBool,
    lock: Mutex<RegionWriterState<V>>,
}

/// Each hot-read, sampled-ring, and cold-writer field sits on its own 64-byte cache line
/// so 32-thread cold promotions NEVER invalidate the L1 cache line holding `epoch`!
#[repr(align(64))]
struct VaultRegion<V> {
    max_nodes: usize,
    max_bytes: usize,
    epoch: AlignedEpoch,
    snapshot: RwLock<Arc<FlatRegionSnapshot<V>>>,
    writer: AlignedWriter<V>,
    hot_ring: AlignedHotRing,
}

impl<V> VaultRegion<V> {
    fn new(max_nodes: usize, max_bytes: usize, aging_window: u64) -> Self {
        Self {
            max_nodes: max_nodes.max(1),
            max_bytes,
            epoch: AlignedEpoch(AtomicU64::new(1)),
            snapshot: RwLock::new(Arc::new(FlatRegionSnapshot::empty(1))),
            writer: AlignedWriter {
                busy: AtomicBool::new(false),
                lock: Mutex::new(RegionWriterState {
                    slots: Vec::with_capacity(max_nodes.min(256)),
                    sketch: TinyLfuSketch::new(aging_window),
                    tick: 0,
                    resident_bytes: 0,
                }),
            },
            hot_ring: AlignedHotRing {
                cursor: AtomicUsize::new(0),
                ring: std::array::from_fn(|_| AtomicU64::new(0)),
            },
        }
    }

    #[inline]
    fn record_hot_sample(&self, key: u64) {
        let idx = self.hot_ring.cursor.fetch_add(1, Ordering::Relaxed) & (HOT_RING_SIZE - 1);
        self.hot_ring.ring[idx].store(key, Ordering::Relaxed);
    }

    fn drain_hot_samples_into(&self, st: &mut RegionWriterState<V>) {
        for cell in &self.hot_ring.ring {
            let k = cell.swap(0, Ordering::Relaxed);
            if k != 0 {
                st.sketch.increment(k);
            }
        }
    }

    #[inline]
    fn load_snapshot(&self) -> Arc<FlatRegionSnapshot<V>> {
        self.snapshot
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|e| Arc::clone(&e.into_inner()))
    }
}

const VAULT_COUNTER_STRIPES: usize = 64;

#[repr(align(64))]
struct PaddedCounter {
    hits: AtomicU64,
    misses: AtomicU64,
    cold_bypasses: AtomicU64,
}

impl Default for PaddedCounter {
    fn default() -> Self {
        Self {
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            cold_bypasses: AtomicU64::new(0),
        }
    }
}

static NEXT_VAULT_ID: AtomicU64 = AtomicU64::new(1);

/// Thread-local 4-entry snapshot cache (keyed by `(vault_id, region_idx)`) eliminating
/// `RwLock` + `Arc::clone` on hot hits across 1–32+ threads!
type ErasedSnapshot = Arc<dyn std::any::Any + Send + Sync>;

struct TlsVaultSlot {
    vault_id: u64,
    region_idx: usize,
    epoch: u64,
    snap: Option<ErasedSnapshot>,
}

const TLS_VAULT_SLOTS: usize = 8;

/// Bounded 2-way set-associative 2nd-order Markov transition predictor (`(prev2, prev1) -> next`).
///
/// Distinguishes branching paths that share the same immediate predecessor (`A -> B -> C` vs
/// `D -> B -> E`) with strictly fixed memory (`2 * table_buckets` entries, zero dynamic growth)
/// and 4-bit confidence hysteresis preventing transient noise from thrashing strong patterns.
#[derive(Clone, Copy, Default)]
struct Markov2Entry {
    prev2: u64,
    prev1: u64,
    predicted: u64,
    confidence: u8,
    valid: bool,
}

struct Markov2Table {
    mask: usize,
    buckets: Vec<[Markov2Entry; 2]>,
    tick: u64,
}

impl Markov2Table {
    fn new(table_buckets: usize) -> Self {
        let cap = table_buckets.clamp(16, 4096).next_power_of_two();
        Self {
            mask: cap - 1,
            buckets: vec![[Markov2Entry::default(); 2]; cap],
            tick: 0,
        }
    }

    #[inline]
    fn bucket_idx(&self, prev2: u64, prev1: u64) -> usize {
        let h = hash_u64(prev2.rotate_left(17) ^ hash_u64(prev1.wrapping_mul(0x9e37_79b9_7f4a_7c15)));
        (h as usize) & self.mask
    }

    fn record(&mut self, prev2: u64, prev1: u64, next: u64) {
        let b = self.bucket_idx(prev2, prev1);
        self.tick = self.tick.wrapping_add(1);
        let pair = &mut self.buckets[b];
        for slot in pair.iter_mut() {
            if slot.valid && slot.prev2 == prev2 && slot.prev1 == prev1 {
                if slot.predicted == next {
                    slot.confidence = slot.confidence.saturating_add(1).min(15);
                } else if slot.confidence <= 1 {
                    slot.predicted = next;
                    slot.confidence = 1;
                } else {
                    slot.confidence -= 1;
                }
                return;
            }
        }
        // Choose empty slot or lower-confidence slot (tie-break by tick parity).
        let victim = if !pair[0].valid {
            0
        } else if !pair[1].valid {
            1
        } else if pair[0].confidence < pair[1].confidence {
            0
        } else if pair[1].confidence < pair[0].confidence {
            1
        } else {
            (self.tick & 1) as usize
        };
        pair[victim] = Markov2Entry {
            prev2,
            prev1,
            predicted: next,
            confidence: 1,
            valid: true,
        };
    }

    #[inline]
    fn predict(&self, prev2: u64, prev1: u64) -> Option<(u64, u8)> {
        let b = self.bucket_idx(prev2, prev1);
        for slot in &self.buckets[b] {
            if slot.valid && slot.prev2 == prev2 && slot.prev1 == prev1 {
                return Some((slot.predicted, slot.confidence));
            }
        }
        None
    }
}

struct TlsVaultCache {
    stripe: usize,
    hit_sample_tick: u32,
    slots: [TlsVaultSlot; TLS_VAULT_SLOTS],
    next_victim: usize,
    // Per-thread 2nd-order Markov transition cursor (touched ONLY by `access_with_prefetch`).
    m2_vault_id: u64,
    m2_prev2: u64,
    m2_prev1: u64,
    m2_depth: u8,
    m2_last_prefetched: u64,
    m2_has_prefetched: bool,
    m2_sample_tick: u32,
}

static NEXT_STRIPE_SEED: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    static TLS_VAULT: RefCell<TlsVaultCache> = RefCell::new(TlsVaultCache {
        stripe: NEXT_STRIPE_SEED.fetch_add(1, Ordering::Relaxed) & (VAULT_COUNTER_STRIPES - 1),
        hit_sample_tick: 0,
        slots: std::array::from_fn(|_| TlsVaultSlot {
            vault_id: 0,
            region_idx: 0,
            epoch: 0,
            snap: None,
        }),
        next_victim: 0,
        m2_vault_id: 0,
        m2_prev2: 0,
        m2_prev1: 0,
        m2_depth: 0,
        m2_last_prefetched: 0,
        m2_has_prefetched: false,
        m2_sample_tick: 0,
    });
}

/// Generic `#![forbid(unsafe_code)]`, Regime-Adaptive Bounded Node-Rotation Engine.
pub struct NodeVault<V: Send + Sync + 'static> {
    vault_id: u64,
    config: NodeVaultConfig,
    prefetch_cfg: Markov2PrefetchConfig,
    regions: Vec<VaultRegion<V>>,
    stripes: Box<[PaddedCounter; VAULT_COUNTER_STRIPES]>,
    resident_nodes: AtomicUsize,
    peak_resident_nodes: AtomicUsize,
    resident_bytes: AtomicUsize,
    evictions: AtomicU64,
    /// EWMA cold ratio in permille (`0..=1000`), updated periodically on cold path.
    cold_ratio_permille: AtomicU64,
    active_admission_k: AtomicU64,
    markov2: Mutex<Markov2Table>,
    markov2_predictions: AtomicU64,
    markov2_prefetches: AtomicU64,
    markov2_prefetch_hits: AtomicU64,
}

impl<V: Send + Sync + 'static> NodeVault<V> {
    pub fn new(config: NodeVaultConfig) -> Self {
        Self::with_markov2_prefetch(config, Markov2PrefetchConfig::default())
    }

    pub fn with_markov2_prefetch(
        config: NodeVaultConfig,
        prefetch_cfg: Markov2PrefetchConfig,
    ) -> Self {
        let cap = config.max_resident_nodes.max(1);
        // Empirically proven partitioning rule:
        // - cap <= 256: Unified S=1 (zero birthday-paradox shard collisions!)
        // - cap > 256:  >=128 slots per region, capped at 8 regions.
        let num_regions = if cap <= 256 {
            1
        } else {
            (cap / 128).clamp(1, 8)
        };
        let base_per = cap / num_regions;
        let rem = cap % num_regions;
        let bytes_per = if config.max_resident_bytes == 0 {
            0
        } else {
            (config.max_resident_bytes / num_regions).max(1)
        };
        let mut regions = Vec::with_capacity(num_regions);
        for r in 0..num_regions {
            let r_cap = base_per + usize::from(r < rem);
            regions.push(VaultRegion::new(r_cap, bytes_per, config.aging_window));
        }
        let prefetch_cfg = Markov2PrefetchConfig {
            table_buckets: prefetch_cfg.table_buckets.clamp(16, 4096).next_power_of_two(),
            min_confidence: prefetch_cfg.min_confidence.clamp(1, 15),
            max_lookahead: prefetch_cfg.max_lookahead.clamp(1, 4),
        };

        Self {
            vault_id: NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed),
            config: NodeVaultConfig {
                max_resident_nodes: cap,
                base_admission_k: config.base_admission_k.max(1),
                storm_admission_k: config.storm_admission_k.max(config.base_admission_k.max(1)),
                ..config
            },
            prefetch_cfg,
            regions,
            stripes: Box::new(std::array::from_fn(|_| PaddedCounter::default())),
            resident_nodes: AtomicUsize::new(0),
            peak_resident_nodes: AtomicUsize::new(0),
            resident_bytes: AtomicUsize::new(0),
            evictions: AtomicU64::new(0),
            cold_ratio_permille: AtomicU64::new(0),
            active_admission_k: AtomicU64::new(config.base_admission_k.max(1) as u64),
            markov2: Mutex::new(Markov2Table::new(prefetch_cfg.table_buckets)),
            markov2_predictions: AtomicU64::new(0),
            markov2_prefetches: AtomicU64::new(0),
            markov2_prefetch_hits: AtomicU64::new(0),
        }
    }

    #[inline]
    fn non_zero_key(raw: u64) -> u64 {
        if raw == 0 {
            0x9e37_79b9_7f4a_7c15
        } else {
            raw
        }
    }

    #[inline]
    fn region_index(&self, key: u64) -> usize {
        if self.regions.len() == 1 {
            0
        } else {
            (hash_u64(key) as usize) % self.regions.len()
        }
    }

    /// Executes `f(&node)` on the resident node for `raw_key` (zero-lock L1 TLS fast path),
    /// or loads via `cold_loader()` on miss without blocking other threads.
    ///
    /// `cold_loader` returns `(Arc<V>, estimated_bytes)`.
    pub fn access_with<R, E>(
        &self,
        raw_key: u64,
        cold_loader: impl FnOnce() -> Result<(Arc<V>, usize), E>,
        f: impl FnOnce(&V) -> R,
    ) -> Result<R, E> {
        let key = Self::non_zero_key(raw_key);
        let ridx = self.region_index(key);
        let region = &self.regions[ridx];
        let cur_epoch = region.epoch.0.load(Ordering::Relaxed);
        let mut f_opt = Some(f);

        // 1. Ultra-fast zero-lock TLS snapshot probe (0 RwLock, 0 Arc::clone on hit!).
        // Check MRU slot 0 directly before scanning slots 1..TLS_VAULT_SLOTS.
        let mut stripe_idx = 0usize;
        let mut sample_hot = false;
        let tls_hit = TLS_VAULT.with(|cell| {
            if let Ok(mut cache) = cell.try_borrow_mut() {
                stripe_idx = cache.stripe;
                let s0 = &cache.slots[0];
                if s0.vault_id == self.vault_id && s0.region_idx == ridx && s0.epoch == cur_epoch {
                    if let Some(ref any_snap) = s0.snap {
                        if let Some(snap) = any_snap.downcast_ref::<FlatRegionSnapshot<V>>() {
                            if let Some(val) = snap.get(key) {
                                if let Some(cb) = f_opt.take() {
                                    let out = cb(val);
                                    cache.hit_sample_tick = cache.hit_sample_tick.wrapping_add(1);
                                    if (cache.hit_sample_tick & 63) == 0 {
                                        sample_hot = true;
                                    }
                                    return Some(out);
                                }
                            }
                            return None;
                        }
                    }
                }
                let mut found_idx = None;
                for idx in 1..TLS_VAULT_SLOTS {
                    let slot = &cache.slots[idx];
                    if slot.vault_id == self.vault_id
                        && slot.region_idx == ridx
                        && slot.epoch == cur_epoch
                    {
                        found_idx = Some(idx);
                        break;
                    }
                }
                if let Some(idx) = found_idx {
                    cache.slots.swap(0, idx);
                    if let Some(ref any_snap) = cache.slots[0].snap {
                        if let Some(snap) = any_snap.downcast_ref::<FlatRegionSnapshot<V>>() {
                            if let Some(val) = snap.get(key) {
                                if let Some(cb) = f_opt.take() {
                                    let out = cb(val);
                                    cache.hit_sample_tick = cache.hit_sample_tick.wrapping_add(1);
                                    if (cache.hit_sample_tick & 63) == 0 {
                                        sample_hot = true;
                                    }
                                    return Some(out);
                                }
                            }
                        }
                    }
                }
            }
            None
        });

        if let Some(res) = tls_hit {
            self.stripes[stripe_idx].hits.fetch_add(1, Ordering::Relaxed);
            if sample_hot {
                region.record_hot_sample(key);
            }
            return Ok(res);
        }

        // 2. Refresh TLS snapshot if stale, and probe fresh snapshot before touching cold loader.
        let snap = region.load_snapshot();
        let snap_epoch = snap.epoch;
        let hit_val = snap.get(key).cloned();
        let erased: ErasedSnapshot = snap;
        let _ = TLS_VAULT.try_with(|cell| {
            if let Ok(mut cache) = cell.try_borrow_mut() {
                stripe_idx = cache.stripe;
                if let Some(slot) = cache
                    .slots
                    .iter_mut()
                    .find(|s| s.vault_id == self.vault_id && s.region_idx == ridx)
                {
                    slot.epoch = snap_epoch;
                    slot.snap = Some(erased);
                } else {
                    let v = cache.next_victim;
                    cache.next_victim = (v + 1) % TLS_VAULT_SLOTS;
                    cache.slots[v] = TlsVaultSlot {
                        vault_id: self.vault_id,
                        region_idx: ridx,
                        epoch: snap_epoch,
                        snap: Some(erased),
                    };
                }
            }
        });

        if let Some(val) = hit_val {
            self.stripes[stripe_idx].hits.fetch_add(1, Ordering::Relaxed);
            let cb = f_opt.take().expect("callback unused");
            return Ok(cb(&val));
        }

        // 3. Cold miss: execute cold node immediately (zero lock wait!).
        self.stripes[stripe_idx].misses.fetch_add(1, Ordering::Relaxed);
        let (cold_val, node_bytes) = cold_loader()?;
        let res = (f_opt.take().expect("callback unused"))(&cold_val);

        // 4. Opportunistic non-blocking TinyLFU promotion (`writer_busy` + `try_lock` prevents 32T stalls).
        self.try_promote(region, key, cold_val, node_bytes, false, stripe_idx);
        Ok(res)
    }

    /// Zero-lock L1 TLS scan over all resident entries of a unified (`num_regions == 1`) vault.
    ///
    /// Evaluates `scorer(key)` on each resident node, picks the highest-scoring entry with
    /// `score >= min_score`, and immediately executes `f(key, score, &val)` inside the TLS hit
    /// (zero `RwLock`, zero `Arc::clone`, zero heap allocation). Returns `None` if no resident
    /// entry meets `min_score` or if the vault uses multiple regions (`cap > 256`).
    pub fn try_execute_best_resident<R>(
        &self,
        min_score: f32,
        mut scorer: impl FnMut(u64) -> f32,
        f: impl FnOnce(u64, f32, &V) -> R,
    ) -> Option<R> {
        if self.regions.len() != 1 {
            return None;
        }
        let region = &self.regions[0];
        let cur_epoch = region.epoch.0.load(Ordering::Relaxed);
        let mut f_opt = Some(f);
        let mut stripe_idx = 0usize;
        let mut sample_key = 0u64;

        let tls_result = TLS_VAULT.with(|cell| {
            if let Ok(mut cache) = cell.try_borrow_mut() {
                stripe_idx = cache.stripe;
                for slot in &cache.slots {
                    if slot.vault_id == self.vault_id
                        && slot.region_idx == 0
                        && slot.epoch == cur_epoch
                    {
                        if let Some(ref any_snap) = slot.snap {
                            if let Some(snap) = any_snap.downcast_ref::<FlatRegionSnapshot<V>>() {
                                let mut best_idx = usize::MAX;
                                let mut best_score = min_score;
                                for (i, &(k, _)) in snap.entries.iter().enumerate() {
                                    let sc = scorer(k);
                                    if sc >= best_score {
                                        best_score = sc;
                                        best_idx = i;
                                    }
                                }
                                if best_idx != usize::MAX {
                                    let (best_key, ref best_val) = snap.entries[best_idx];
                                    if let Some(cb) = f_opt.take() {
                                        let out = cb(best_key, best_score, best_val);
                                        cache.hit_sample_tick = cache.hit_sample_tick.wrapping_add(1);
                                        if (cache.hit_sample_tick & 63) == 0 {
                                            sample_key = best_key;
                                        }
                                        return Some(Some(out));
                                    }
                                }
                                return Some(None);
                            }
                        }
                    }
                }
            }
            None
        });

        if let Some(maybe_res) = tls_result {
            if let Some(res) = maybe_res {
                self.stripes[stripe_idx].hits.fetch_add(1, Ordering::Relaxed);
                if sample_key != 0 {
                    region.record_hot_sample(sample_key);
                }
                return Some(res);
            }
            return None;
        }

        // Refresh stale/missing TLS snapshot once, then evaluate its dense entries.
        let snap = region.load_snapshot();
        let snap_epoch = snap.epoch;
        let mut best_idx = usize::MAX;
        let mut best_score = min_score;
        for (i, &(k, _)) in snap.entries.iter().enumerate() {
            let sc = scorer(k);
            if sc >= best_score {
                best_score = sc;
                best_idx = i;
            }
        }
        let matched = if best_idx != usize::MAX {
            let (bk, ref bv) = snap.entries[best_idx];
            Some((bk, best_score, Arc::clone(bv)))
        } else {
            None
        };
        let erased: ErasedSnapshot = snap;
        let _ = TLS_VAULT.try_with(|cell| {
            if let Ok(mut cache) = cell.try_borrow_mut() {
                stripe_idx = cache.stripe;
                if let Some(slot) = cache
                    .slots
                    .iter_mut()
                    .find(|s| s.vault_id == self.vault_id && s.region_idx == 0)
                {
                    slot.epoch = snap_epoch;
                    slot.snap = Some(erased);
                } else {
                    let v = cache.next_victim;
                    cache.next_victim = (v + 1) % TLS_VAULT_SLOTS;
                    cache.slots[v] = TlsVaultSlot {
                        vault_id: self.vault_id,
                        region_idx: 0,
                        epoch: snap_epoch,
                        snap: Some(erased),
                    };
                }
            }
        });
        if let Some((best_key, best_score, best_val)) = matched {
            self.stripes[stripe_idx].hits.fetch_add(1, Ordering::Relaxed);
            let cb = f_opt.take()?;
            return Some(cb(best_key, best_score, &best_val));
        }
        None
    }

    /// O(1) snapshot check whether `raw_key` is currently resident in its region.
    pub fn is_resident_fast(&self, raw_key: u64) -> bool {
        let key = Self::non_zero_key(raw_key);
        let ridx = self.region_index(key);
        let region = &self.regions[ridx];
        let cur_epoch = region.epoch.0.load(Ordering::Relaxed);
        let tls_found = TLS_VAULT.with(|cell| {
            if let Ok(cache) = cell.try_borrow() {
                for slot in &cache.slots {
                    if slot.vault_id == self.vault_id
                        && slot.region_idx == ridx
                        && slot.epoch == cur_epoch
                    {
                        if let Some(ref any_snap) = slot.snap {
                            if let Some(snap) = any_snap.downcast_ref::<FlatRegionSnapshot<V>>() {
                                return Some(snap.get(key).is_some());
                            }
                        }
                    }
                }
            }
            None
        });
        if let Some(found) = tls_found {
            return found;
        }
        region.load_snapshot().get(key).is_some()
    }

    /// Explicitly predicts the next likely raw key following `(prev2, prev1)` using the bounded
    /// 2nd-order Markov table (returns `Some((predicted_raw_key, confidence))`).
    pub fn predict_next_key(&self, prev2: u64, prev1: u64) -> Option<(u64, u8)> {
        let Ok(tbl) = self.markov2.try_lock() else {
            return None;
        };
        tbl.predict(prev2, prev1)
    }

    /// Proactively loads and admits `raw_key` into the hot pool if not already resident,
    /// strictly honoring `max_resident_nodes` and `max_resident_bytes` hard caps.
    /// Returns `true` if a prefetch load was performed.
    pub fn prefetch_key<E>(
        &self,
        raw_key: u64,
        loader: impl FnOnce(u64) -> Result<(Arc<V>, usize), E>,
    ) -> bool {
        if self.is_resident_fast(raw_key) {
            return false;
        }
        let Ok((val, node_bytes)) = loader(raw_key) else {
            return false;
        };
        let key = Self::non_zero_key(raw_key);
        let ridx = self.region_index(key);
        let region = &self.regions[ridx];
        let stripe_idx = TLS_VAULT
            .try_with(|c| c.try_borrow().map(|b| b.stripe).unwrap_or(0))
            .unwrap_or(0);
        self.try_promote(region, key, val, node_bytes, true, stripe_idx);
        self.markov2_prefetches.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Executes `f(&node)` on `raw_key` while updating the bounded 2nd-order Markov transition
    /// model and opportunistically prefetching the predicted next key (strictly within hard caps).
    pub fn access_with_prefetch<R, E>(
        &self,
        raw_key: u64,
        mut loader: impl FnMut(u64) -> Result<(Arc<V>, usize), E>,
        f: impl FnOnce(&V) -> R,
    ) -> Result<R, E> {
        let (was_prefetched, prev2_opt, prev1_opt, hit_was_resident, should_update_m2) = TLS_VAULT.with(|cell| {
            if let Ok(mut cache) = cell.try_borrow_mut() {
                if cache.m2_vault_id != self.vault_id {
                    cache.m2_vault_id = self.vault_id;
                    cache.m2_depth = 0;
                    cache.m2_has_prefetched = false;
                    cache.m2_sample_tick = 0;
                }
                let hit_pf = cache.m2_has_prefetched && cache.m2_last_prefetched == raw_key;
                cache.m2_has_prefetched = false;
                let p2 = if cache.m2_depth >= 2 {
                    Some(cache.m2_prev2)
                } else {
                    None
                };
                let p1 = if cache.m2_depth >= 1 {
                    Some(cache.m2_prev1)
                } else {
                    None
                };
                if cache.m2_depth == 0 {
                    cache.m2_prev1 = raw_key;
                    cache.m2_depth = 1;
                } else {
                    cache.m2_prev2 = cache.m2_prev1;
                    cache.m2_prev1 = raw_key;
                    cache.m2_depth = 2;
                }
                cache.m2_sample_tick = cache.m2_sample_tick.wrapping_add(1);
                let do_m2 = cache.m2_sample_tick <= 64 || (cache.m2_sample_tick & 7) == 0;
                (hit_pf, p2, p1, true, do_m2)
            } else {
                (false, None, None, false, true)
            }
        });

        let mut cold_loaded = false;
        let result = self.access_with(
            raw_key,
            || {
                cold_loaded = true;
                loader(raw_key)
            },
            f,
        )?;
        if was_prefetched {
            self.markov2_prefetch_hits.fetch_add(1, Ordering::Relaxed);
        }

        // Update bounded Markov-2 table & query predicted next key without blocking 32T callers.
        // Always runs on cold misses and during warm-up; sampled 1-in-8 on steady hot hits to eliminate
        // cross-core mutex traffic across 32 threads.
        let predicted = if cold_loaded || should_update_m2 || !hit_was_resident {
            if let Ok(mut tbl) = self.markov2.try_lock() {
                if let (Some(p2), Some(p1)) = (prev2_opt, prev1_opt) {
                    tbl.record(p2, p1, raw_key);
                }
                if let Some(p1) = prev1_opt {
                    tbl.predict(p1, raw_key)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        if let Some((pred_key, conf)) = predicted {
            if conf >= self.prefetch_cfg.min_confidence && pred_key != raw_key {
                self.markov2_predictions.fetch_add(1, Ordering::Relaxed);
                let did_prefetch = self.prefetch_key(pred_key, |k| loader(k));
                if did_prefetch {
                    let _ = TLS_VAULT.try_with(|cell| {
                        if let Ok(mut cache) = cell.try_borrow_mut() {
                            cache.m2_last_prefetched = pred_key;
                            cache.m2_has_prefetched = true;
                        }
                    });
                }
            }
        }

        Ok(result)
    }

    fn try_promote(
        &self,
        region: &VaultRegion<V>,
        key: u64,
        val: Arc<V>,
        node_bytes: usize,
        markov_prefetched: bool,
        stripe_idx: usize,
    ) {
        if region.writer.busy.load(Ordering::Relaxed) {
            self.stripes[stripe_idx]
                .cold_bypasses
                .fetch_add(1, Ordering::Relaxed);
            return;
        }
        let Ok(mut st) = region.writer.lock.try_lock() else {
            self.stripes[stripe_idx]
                .cold_bypasses
                .fetch_add(1, Ordering::Relaxed);
            return;
        };
        region.writer.busy.store(true, Ordering::Relaxed);
        struct BusyReset<'a>(&'a AtomicBool);
        impl Drop for BusyReset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Relaxed);
            }
        }
        let _busy_guard = BusyReset(&region.writer.busy);

        // Drain sampled hot-hit feedback into TinyLFU sketch BEFORE admission/eviction!
        region.drain_hot_samples_into(&mut st);

        // Re-check whether another thread already admitted this key.
        let next_tick = st.tick + 1;
        if let Some(existing) = st.slots.iter_mut().find(|s| s.key == key) {
            existing.last_touch_tick = next_tick;
            st.tick = next_tick;
            return;
        }

        // Refresh adaptive regime EWMA every 32 cold observations.
        st.tick += 1;
        if (st.tick & 31) == 0 {
            self.update_regime_policy();
        }

        let mut freq = st.sketch.increment(key);
        let k_thresh = self.active_admission_k.load(Ordering::Relaxed) as u8;
        if markov_prefetched && freq < k_thresh {
            // High-confidence Markov-2 / semantic lookahead earns admission eligibility while
            // still respecting victim frequency comparison and hard node/byte caps!
            freq = k_thresh;
        }

        // If byte cap is configured and a single node exceeds the entire region byte budget, bypass.
        if region.max_bytes > 0 && node_bytes > region.max_bytes {
            self.stripes[stripe_idx]
                .cold_bypasses
                .fetch_add(1, Ordering::Relaxed);
            return;
        }

        let need_node_evict = st.slots.len() >= region.max_nodes;
        let need_byte_evict =
            region.max_bytes > 0 && st.resident_bytes.saturating_add(node_bytes) > region.max_bytes;

        if !need_node_evict && !need_byte_evict {
            // Free capacity available: admit immediately!
            let cur_tick = st.tick;
            st.slots.push(ResidentSlot {
                key,
                bytes: node_bytes,
                value: val,
                last_touch_tick: cur_tick,
            });
            st.resident_bytes = st.resident_bytes.saturating_add(node_bytes);
            let now_nodes = self.resident_nodes.fetch_add(1, Ordering::Relaxed) + 1;
            self.peak_resident_nodes.fetch_max(now_nodes, Ordering::Relaxed);
            self.resident_bytes.fetch_add(node_bytes, Ordering::Relaxed);
            self.publish_region_snapshot(region, &st.slots);
            return;
        }

        // Full pool: apply TinyLFU admission threshold (`freq >= k_thresh`) AND compare against victim!
        if freq < k_thresh {
            self.stripes[stripe_idx]
                .cold_bypasses
                .fetch_add(1, Ordering::Relaxed);
            return;
        }

        // Pick lowest TinyLFU frequency victim (breaking ties by oldest `last_touch_tick`).
        let mut evicted_any = false;
        while st.slots.len() >= region.max_nodes
            || (region.max_bytes > 0
                && st.resident_bytes.saturating_add(node_bytes) > region.max_bytes)
        {
            let Some((victim_idx, victim_freq)) = st
                .slots
                .iter()
                .enumerate()
                .map(|(i, s)| (i, st.sketch.estimate(s.key), s.last_touch_tick))
                .min_by(|a, b| a.1.cmp(&b.1).then_with(|| a.2.cmp(&b.2)))
                .map(|(i, vf, _)| (i, vf))
            else {
                break;
            };
            if !evicted_any && freq <= victim_freq {
                // Require strictly hotter candidate than the coldest resident slot so equal-cold
                // noise keys never churn the snapshot epoch under steady hot regimes.
                self.stripes[stripe_idx]
                    .cold_bypasses
                    .fetch_add(1, Ordering::Relaxed);
                return;
            }
            let removed = st.slots.swap_remove(victim_idx);
            st.resident_bytes = st.resident_bytes.saturating_sub(removed.bytes);
            self.resident_nodes.fetch_sub(1, Ordering::Relaxed);
            self.resident_bytes.fetch_sub(removed.bytes, Ordering::Relaxed);
            self.evictions.fetch_add(1, Ordering::Relaxed);
            evicted_any = true;
        }

        let cur_tick = st.tick;
        st.slots.push(ResidentSlot {
            key,
            bytes: node_bytes,
            value: val,
            last_touch_tick: cur_tick,
        });
        st.resident_bytes = st.resident_bytes.saturating_add(node_bytes);
        let now_nodes = self.resident_nodes.fetch_add(1, Ordering::Relaxed) + 1;
        self.peak_resident_nodes.fetch_max(now_nodes, Ordering::Relaxed);
        self.resident_bytes.fetch_add(node_bytes, Ordering::Relaxed);
        self.publish_region_snapshot(region, &st.slots);
    }

    fn publish_region_snapshot(&self, region: &VaultRegion<V>, slots: &[ResidentSlot<V>]) {
        let next_epoch = region.epoch.0.load(Ordering::Relaxed).wrapping_add(1).max(1);
        let new_snap = Arc::new(FlatRegionSnapshot::build(next_epoch, slots));
        if let Ok(mut guard) = region.snapshot.write() {
            *guard = new_snap;
        }
        region.epoch.0.store(next_epoch, Ordering::Release);
    }

    fn update_regime_policy(&self) {
        let (hits, misses) = self.sum_hit_miss();
        let total = hits.saturating_add(misses);
        if total < 32 {
            return;
        }
        let instant_cold_pm = (misses.saturating_mul(1000)) / total;
        let prev = self.cold_ratio_permille.load(Ordering::Relaxed);
        // Smooth EWMA: 75% previous + 25% instant
        let ewma = if prev == 0 {
            instant_cold_pm
        } else {
            (prev * 3 + instant_cold_pm) / 4
        };
        self.cold_ratio_permille.store(ewma, Ordering::Relaxed);
        let next_k = if ewma > 180 {
            self.config.storm_admission_k
        } else {
            self.config.base_admission_k
        };
        self.active_admission_k.store(next_k as u64, Ordering::Relaxed);
    }

    fn sum_hit_miss(&self) -> (u64, u64) {
        let mut h = 0u64;
        let mut m = 0u64;
        for s in self.stripes.iter() {
            h = h.saturating_add(s.hits.load(Ordering::Relaxed));
            m = m.saturating_add(s.misses.load(Ordering::Relaxed));
        }
        (h, m)
    }

    fn sum_cold_bypasses(&self) -> u64 {
        let mut b = 0u64;
        for s in self.stripes.iter() {
            b = b.saturating_add(s.cold_bypasses.load(Ordering::Relaxed));
        }
        b
    }

    /// Returns a consistent live telemetry snapshot of the vault.
    pub fn metrics(&self) -> NodeVaultMetrics {
        let (hits, misses) = self.sum_hit_miss();
        let total = hits.saturating_add(misses);
        let hit_rate_permille = if total == 0 {
            0
        } else {
            hits.saturating_mul(1000) / total
        };
        let cold_pm = if total == 0 {
            0
        } else {
            let ewma = self.cold_ratio_permille.load(Ordering::Relaxed);
            if ewma > 0 {
                ewma
            } else {
                misses.saturating_mul(1000) / total
            }
        };
        let active_regime = if cold_pm > 180 {
            VaultRegime::ColdScanStorm
        } else if cold_pm > 100 {
            VaultRegime::WorkingSetRotation
        } else {
            VaultRegime::SteadyHot
        };
        NodeVaultMetrics {
            active_regime,
            num_regions: self.regions.len(),
            resident_nodes: self.resident_nodes.load(Ordering::Relaxed),
            peak_resident_nodes: self.peak_resident_nodes.load(Ordering::Relaxed),
            max_resident_nodes: self.config.max_resident_nodes,
            resident_bytes: self.resident_bytes.load(Ordering::Relaxed),
            max_resident_bytes: self.config.max_resident_bytes,
            hits,
            misses,
            evictions: self.evictions.load(Ordering::Relaxed),
            cold_bypasses: self.sum_cold_bypasses(),
            active_admission_k: self.active_admission_k.load(Ordering::Relaxed) as u8,
            cold_ratio_permille: cold_pm,
            hit_rate_permille,
            markov2_predictions: self.markov2_predictions.load(Ordering::Relaxed),
            markov2_prefetches: self.markov2_prefetches.load(Ordering::Relaxed),
            markov2_prefetch_hits: self.markov2_prefetch_hits.load(Ordering::Relaxed),
        }
    }
}

/// Cold-storage entry describing one on-demand Qi rule/brain node.
struct ColdArtifactEntry {
    fn_name: String,
    artifact_bytes: Arc<[u8]>,
}

/// Ready-to-run resident Qi node holding a verified [`Program`] and pre-bound [`BoundFunction`].
pub struct ResidentQiNode {
    pub program: Program,
    pub bound: BoundFunction,
}

/// Concrete Qi multi-node runtime pool combining cold `.lybc` artifact storage
/// with the Regime-Adaptive [`NodeVault`] bounded hot-rotation engine.
///
/// Hosts can register thousands of cold rule cartridges (`register_artifact`)
/// while strictly bounding resident memory to `max_resident_nodes` hot programs
/// executed on the zero-JSON POD hot path (`invoke_pod`).
pub struct QiNodeVault {
    vault: NodeVault<ResidentQiNode>,
    cold_store: RwLock<HashMap<String, ColdArtifactEntry>>,
}

impl QiNodeVault {
    pub fn new(config: NodeVaultConfig) -> Self {
        Self {
            vault: NodeVault::new(config),
            cold_store: RwLock::new(HashMap::new()),
        }
    }

    /// Registers (or replaces) a cold `.lybc` artifact under `node_id` with default entry `fn_name`.
    pub fn register_artifact(
        &self,
        node_id: &str,
        fn_name: &str,
        artifact_bytes: Vec<u8>,
    ) -> Result<(), String> {
        if node_id.is_empty() || fn_name.is_empty() {
            return Err("node_id and fn_name must be non-empty".to_owned());
        }
        let entry = ColdArtifactEntry {
            fn_name: fn_name.to_owned(),
            artifact_bytes: Arc::from(artifact_bytes.into_boxed_slice()),
        };
        let mut guard = self.cold_store.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(node_id.to_owned(), entry);
        Ok(())
    }

    /// Returns total number of cold nodes registered in the vault.
    pub fn registered_node_count(&self) -> usize {
        self.cold_store
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    /// Executes `node_id` directly on the zero-JSON POD hot path with automatic
    /// TinyLFU hot promotion and strict bounded resident capacity.
    pub fn invoke_pod(
        &self,
        node_id: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<MeasuredPodInvocation, HostError> {
        let key = hash_str_id(node_id);
        let result = self.vault.access_with(
            key,
            || -> Result<(Arc<ResidentQiNode>, usize), HostError> {
                let (fn_name, bytes) = {
                    let guard = self.cold_store.read().unwrap_or_else(|e| e.into_inner());
                    let Some(entry) = guard.get(node_id) else {
                        return Err(HostError {
                            stage: Stage::Bind,
                            kind: HostErrorKind::Binding(format!(
                                "unknown NodeVault node `{node_id}`"
                            )),
                            location: None,
                            backtrace: Vec::new(),
                            usage: OperationUsage::default(),
                        });
                    };
                    (entry.fn_name.clone(), Arc::clone(&entry.artifact_bytes))
                };
                let est_bytes = bytes.len().max(1024);
                let program = Program::from_artifact_bytes(&bytes)?;
                let bound = program.bind_any(&fn_name)?;
                Ok((Arc::new(ResidentQiNode { program, bound }), est_bytes))
            },
            |node| node.program.invoke_pod(&node.bound, in_bytes, out_buf, limits),
        )?;
        result
    }

    /// Executes `node_id` on the zero-JSON POD hot path with bounded 2nd-order Markov prefetching
    /// for predictable multi-step rule/agent pipelines (strictly honoring resident hard caps).
    pub fn invoke_pod_prefetch(
        &self,
        node_id: &str,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<MeasuredPodInvocation, HostError> {
        let key = hash_str_id(node_id);
        let result = self.vault.access_with_prefetch(
            key,
            |k| self.load_cold_by_hash(k),
            |node| node.program.invoke_pod(&node.bound, in_bytes, out_buf, limits),
        )?;
        result
    }

    fn load_cold_by_hash(&self, key_hash: u64) -> Result<(Arc<ResidentQiNode>, usize), HostError> {
        let (fn_name, bytes) = {
            let guard = self.cold_store.read().unwrap_or_else(|e| e.into_inner());
            let Some((_, entry)) = guard.iter().find(|(id, _)| hash_str_id(id) == key_hash) else {
                return Err(HostError {
                    stage: Stage::Bind,
                    kind: HostErrorKind::Binding(format!("unknown NodeVault key hash {key_hash:#x}")),
                    location: None,
                    backtrace: Vec::new(),
                    usage: OperationUsage::default(),
                });
            };
            (entry.fn_name.clone(), Arc::clone(&entry.artifact_bytes))
        };
        let est_bytes = bytes.len().max(1024);
        let program = Program::from_artifact_bytes(&bytes)?;
        let bound = program.bind_any(&fn_name)?;
        Ok((Arc::new(ResidentQiNode { program, bound }), est_bytes))
    }

    pub fn metrics(&self) -> NodeVaultMetrics {
        self.vault.metrics()
    }
}

// ============================================================================
// Tiered Linkage: `HadamardBitPlaneVault` (Cold Recall) + `NodeVault` (Hot Execution)
// ============================================================================

/// Combined telemetry for [`SemanticVaultRouter`] and [`QiSemanticVaultRouter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticVaultMetrics {
    pub total_registered_nodes: usize,
    pub coarse_index_bytes: usize,
    pub semantic_queries: u64,
    pub hot_tier_hits: u64,
    pub semantic_lookahead_prefetches: u64,
    pub vault: NodeVaultMetrics,
}

/// Result of routing a high-D semantic query through `HadamardBitPlaneVault` into `NodeVault`.
#[derive(Debug, Clone)]
pub struct SemanticRouteOutcome<R> {
    pub winner_index: usize,
    pub winner_score: f32,
    pub top_k: Vec<(usize, f32)>,
    pub value: R,
}

/// Generic `#![forbid(unsafe_code)]` hot/cold tiered router linking:
/// - **Cold semantic layer**: [`HadamardBitPlaneVault`] (FWHT 2-bit bit-plane index, 16x smaller
///   than FP32, zero-float POPCNT coarse screen + mandatory exact FP32 Top-K rerank).
/// - **Hot execution layer**: [`NodeVault`] (strict `max_resident_nodes`/`max_resident_bytes`
///   hard cap + L1 TLS snapshot + bounded 2nd-order Markov & Top-2 lookahead prefetching).
pub struct SemanticVaultRouter<V: Send + Sync + 'static> {
    index: HadamardBitPlaneVault,
    vault: NodeVault<V>,
    query_stripes: Box<[PaddedCounter; VAULT_COUNTER_STRIPES]>,
    semantic_lookahead_prefetches: AtomicU64,
    lookahead_k: usize,
}

impl<V: Send + Sync + 'static> SemanticVaultRouter<V> {
    pub fn new(
        dim: usize,
        seed: u64,
        vault_config: NodeVaultConfig,
        prefetch_cfg: Markov2PrefetchConfig,
    ) -> Result<Self, String> {
        let index = HadamardBitPlaneVault::new(dim, seed)?;
        let lookahead_k = prefetch_cfg.max_lookahead.clamp(1, 4);
        Ok(Self {
            index,
            vault: NodeVault::with_markov2_prefetch(vault_config, prefetch_cfg),
            query_stripes: Box::new(std::array::from_fn(|_| PaddedCounter::default())),
            semantic_lookahead_prefetches: AtomicU64::new(0),
            lookahead_k,
        })
    }

    #[inline]
    fn record_query_metric(&self, hot_hit: bool) {
        let idx = TLS_VAULT
            .try_with(|c| c.try_borrow().map(|b| b.stripe).unwrap_or(0))
            .unwrap_or(0);
        self.query_stripes[idx].hits.fetch_add(1, Ordering::Relaxed);
        if hot_hit {
            // `misses` field of the padded per-stripe counter tracks L1 hot-tier semantic hits.
            self.query_stripes[idx].misses.fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Inserts one node's semantic embedding vector; returns its assigned `usize` node index.
    pub fn push_embedding(&mut self, embedding: &[f32]) -> usize {
        let idx = self.index.len();
        self.index.push(embedding);
        idx
    }

    /// Batch-inserts flat embeddings (`n * dim` floats).
    pub fn extend_embeddings_flat(&mut self, flat: &[f32]) {
        self.index.extend_flat(flat);
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub fn dim(&self) -> usize {
        self.index.dim()
    }

    /// True 2-tier Hot→Cold nanosecond semantic router (`L1 Hot Exact Probe` → `Cold 2-bit FWHT`):
    /// 1. First probes only the `<= max_resident_nodes` hot resident entries directly inside
    ///    `NodeVault`'s zero-lock L1 TLS snapshot using exact FP32 dot products (`exact_dot`).
    ///    If the best resident node reaches `hot_accept_score` (e.g., `>= 0.985` on unit vectors),
    ///    executes `f(&val)` immediately in the **nanosecond tier** (0 FWHT, 0 cold scan, 0 locks).
    /// 2. Otherwise transparently falls through to [`Self::query_and_execute_fast`] (full 2-bit
    ///    FWHT scan over all cold vectors + exact FP32 rerank + bounded TinyLFU promotion).
    pub fn query_and_execute_tiered<R, E>(
        &self,
        query: &[f32],
        hot_accept_score: f32,
        top_k: usize,
        shortlist_size: usize,
        loader: impl FnMut(usize) -> Result<(Arc<V>, usize), E>,
        f: impl FnOnce(&V) -> R,
    ) -> Result<Option<(usize, f32, R)>, E> {
        if self.index.is_empty() || top_k == 0 {
            return Ok(None);
        }
        assert_eq!(query.len(), self.index.dim());
        let mut f_opt = Some(f);
        let n = self.index.len();
        if let Some(hit) = self.vault.try_execute_best_resident(
            hot_accept_score,
            |key| {
                if key == 0 {
                    return f32::NEG_INFINITY;
                }
                let idx = (key - 1) as usize;
                if idx < n {
                    self.index.exact_dot(idx, query)
                } else {
                    f32::NEG_INFINITY
                }
            },
            |key, score, val| {
                let cb = f_opt.take().expect("callback unused");
                ((key - 1) as usize, score, cb(val))
            },
        ) {
            self.record_query_metric(true);
            return Ok(Some(hit));
        }
        self.query_and_execute_fast(
            query,
            top_k,
            shortlist_size,
            loader,
            f_opt.take().expect("callback unused"),
        )
    }

    /// Zero-allocation full-index fast path: retrieves exact Top-K across all cold vectors via
    /// `HadamardBitPlaneVault::search_top_k_into`, executes the Top-1 winner through
    /// `NodeVault::access_with_prefetch` (strict hard cap + Markov-2), and warms runner-up
    /// candidates without allocating any heap `Vec` on the hot path.
    pub fn query_and_execute_fast<R, E>(
        &self,
        query: &[f32],
        top_k: usize,
        shortlist_size: usize,
        mut loader: impl FnMut(usize) -> Result<(Arc<V>, usize), E>,
        f: impl FnOnce(&V) -> R,
    ) -> Result<Option<(usize, f32, R)>, E> {
        if self.index.is_empty() || top_k == 0 {
            return Ok(None);
        }
        self.record_query_metric(false);
        let mut hits_buf = [(0usize, 0.0f32); 8];
        let k = top_k.clamp(1, 8);
        let found = self
            .index
            .search_top_k_into(query, shortlist_size, &mut hits_buf[..k]);
        if found == 0 {
            return Ok(None);
        }
        let (winner_idx, winner_score) = hits_buf[0];
        let winner_key = (winner_idx as u64).wrapping_add(1);
        let val = self.vault.access_with_prefetch(
            winner_key,
            |key| loader((key - 1) as usize),
            f,
        )?;
        for &(cand_idx, _) in hits_buf[1..found].iter().take(self.lookahead_k) {
            let cand_key = (cand_idx as u64).wrapping_add(1);
            if self.vault.prefetch_key(cand_key, |key| loader((key - 1) as usize)) {
                self.semantic_lookahead_prefetches
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
        Ok(Some((winner_idx, winner_score, val)))
    }

    /// Retrieves exact Top-K candidates via `HadamardBitPlaneVault`, executes the Top-1 winner
    /// through `NodeVault::access_with_prefetch` (Markov-2 lookahead), and warms runner-up
    /// semantic candidates (`top_k[1..=lookahead_k]`) strictly inside the resident hard cap.
    pub fn query_and_execute<R, E>(
        &self,
        query: &[f32],
        top_k: usize,
        shortlist_size: usize,
        mut loader: impl FnMut(usize) -> Result<(Arc<V>, usize), E>,
        f: impl FnOnce(&V) -> R,
    ) -> Result<Option<SemanticRouteOutcome<R>>, E> {
        if self.index.is_empty() || top_k == 0 {
            return Ok(None);
        }
        self.record_query_metric(false);
        let mut hits_buf = [(0usize, 0.0f32); 16];
        let hits: Vec<(usize, f32)> = if top_k <= 16 {
            let n = self
                .index
                .search_top_k_into(query, shortlist_size, &mut hits_buf[..top_k]);
            hits_buf[..n].to_vec()
        } else {
            self.index.search_top_k(query, top_k.max(1), shortlist_size)
        };
        let Some(&(winner_idx, winner_score)) = hits.first() else {
            return Ok(None);
        };
        let winner_key = (winner_idx as u64).wrapping_add(1);
        let val = self.vault.access_with_prefetch(
            winner_key,
            |k| loader((k - 1) as usize),
            f,
        )?;

        // Warm top semantic runner-ups strictly within hard resident caps.
        for &(cand_idx, _) in hits.iter().skip(1).take(self.lookahead_k) {
            let cand_key = (cand_idx as u64).wrapping_add(1);
            if self.vault.prefetch_key(cand_key, |k| loader((k - 1) as usize)) {
                self.semantic_lookahead_prefetches
                    .fetch_add(1, Ordering::Relaxed);
            }
        }

        Ok(Some(SemanticRouteOutcome {
            winner_index: winner_idx,
            winner_score,
            top_k: hits,
            value: val,
        }))
    }

    pub fn metrics(&self) -> SemanticVaultMetrics {
        let mut total_q = 0u64;
        let mut hot_hits = 0u64;
        for s in self.query_stripes.iter() {
            total_q = total_q.saturating_add(s.hits.load(Ordering::Relaxed));
            hot_hits = hot_hits.saturating_add(s.misses.load(Ordering::Relaxed));
        }
        SemanticVaultMetrics {
            total_registered_nodes: self.index.len(),
            coarse_index_bytes: self.index.coarse_index_bytes(),
            semantic_queries: total_q,
            hot_tier_hits: hot_hits,
            semantic_lookahead_prefetches: self
                .semantic_lookahead_prefetches
                .load(Ordering::Relaxed),
            vault: self.vault.metrics(),
        }
    }
}

/// Concrete Qi hot/cold semantic rule router combining `HadamardBitPlaneVault` (cold recall of
/// thousands of `.lybc` rule cartridges) with `NodeVault` (bounded zero-JSON POD execution +
/// 2nd-order Markov & Top-2 semantic lookahead prefetching).
pub struct QiSemanticVaultRouter {
    router: SemanticVaultRouter<ResidentQiNode>,
    cold_nodes: Vec<ColdArtifactEntry>,
}

impl QiSemanticVaultRouter {
    pub fn new(
        dim: usize,
        seed: u64,
        vault_config: NodeVaultConfig,
        prefetch_cfg: Markov2PrefetchConfig,
    ) -> Result<Self, String> {
        Ok(Self {
            router: SemanticVaultRouter::new(dim, seed, vault_config, prefetch_cfg)?,
            cold_nodes: Vec::new(),
        })
    }

    pub fn register_artifact(
        &mut self,
        embedding: &[f32],
        fn_name: &str,
        artifact_bytes: Vec<u8>,
    ) -> Result<usize, String> {
        if embedding.len() != self.router.dim() {
            return Err(format!(
                "embedding dim {} != router dim {}",
                embedding.len(),
                self.router.dim()
            ));
        }
        if fn_name.is_empty() {
            return Err("fn_name must be non-empty".to_owned());
        }
        let idx = self.router.push_embedding(embedding);
        self.cold_nodes.push(ColdArtifactEntry {
            fn_name: fn_name.to_owned(),
            artifact_bytes: Arc::from(artifact_bytes.into_boxed_slice()),
        });
        Ok(idx)
    }

    /// Routes `query` through 2-bit FWHT + exact FP32 rerank and executes the top-matched
    /// Qi cartridge on the zero-JSON POD hot path (with Markov-2 + Top-2 lookahead warming).
    pub fn route_and_invoke_pod(
        &self,
        query: &[f32],
        top_k: usize,
        shortlist_size: usize,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<Option<SemanticRouteOutcome<MeasuredPodInvocation>>, HostError> {
        let out = self.router.query_and_execute(
            query,
            top_k,
            shortlist_size,
            |idx| -> Result<(Arc<ResidentQiNode>, usize), HostError> {
                let Some(entry) = self.cold_nodes.get(idx) else {
                    return Err(HostError {
                        stage: Stage::Bind,
                        kind: HostErrorKind::Binding(format!("invalid semantic node index {idx}")),
                        location: None,
                        backtrace: Vec::new(),
                        usage: OperationUsage::default(),
                    });
                };
                let est_bytes = entry.artifact_bytes.len().max(1024);
                let program = Program::from_artifact_bytes(&entry.artifact_bytes)?;
                let bound = program.bind_any(&entry.fn_name)?;
                Ok((Arc::new(ResidentQiNode { program, bound }), est_bytes))
            },
            |node| node.program.invoke_pod(&node.bound, in_bytes, out_buf, limits),
        )?;
        match out {
            Some(outcome) => Ok(Some(SemanticRouteOutcome {
                winner_index: outcome.winner_index,
                winner_score: outcome.winner_score,
                top_k: outcome.top_k,
                value: outcome.value?,
            })),
            None => Ok(None),
        }
    }

    /// Tiered nanosecond-fast route & invoke: checks L1 hot resident nodes via exact FP32 dot
    /// product first (`score >= hot_accept_score`), seamlessly falling back to the full cold
    /// 2-bit FWHT + FP32 rerank scan for novel/cold queries.
    pub fn route_and_invoke_pod_tiered(
        &self,
        query: &[f32],
        hot_accept_score: f32,
        top_k: usize,
        shortlist_size: usize,
        in_bytes: &[u8],
        out_buf: &mut [u8],
        limits: &OperationLimits,
    ) -> Result<Option<(usize, f32, MeasuredPodInvocation)>, HostError> {
        let out = self.router.query_and_execute_tiered(
            query,
            hot_accept_score,
            top_k,
            shortlist_size,
            |idx| -> Result<(Arc<ResidentQiNode>, usize), HostError> {
                let Some(entry) = self.cold_nodes.get(idx) else {
                    return Err(HostError {
                        stage: Stage::Bind,
                        kind: HostErrorKind::Binding(format!("invalid semantic node index {idx}")),
                        location: None,
                        backtrace: Vec::new(),
                        usage: OperationUsage::default(),
                    });
                };
                let est_bytes = entry.artifact_bytes.len().max(1024);
                let program = Program::from_artifact_bytes(&entry.artifact_bytes)?;
                let bound = program.bind_any(&entry.fn_name)?;
                Ok((Arc::new(ResidentQiNode { program, bound }), est_bytes))
            },
            |node| node.program.invoke_pod(&node.bound, in_bytes, out_buf, limits),
        )?;
        match out {
            Some((idx, score, inv)) => Ok(Some((idx, score, inv?))),
            None => Ok(None),
        }
    }

    pub fn metrics(&self) -> SemanticVaultMetrics {
        self.router.metrics()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_vault_enforces_hard_cap_and_rotates_smoothly_under_32_threads() {
        let cfg = NodeVaultConfig {
            max_resident_nodes: 32,
            max_resident_bytes: 0,
            base_admission_k: 3,
            storm_admission_k: 5,
            aging_window: 1024,
        };
        let vault = Arc::new(NodeVault::<u64>::new(cfg));

        // Phase 1: 95% hot (0..24), 5% cold (100..500) across 16 threads.
        std::thread::scope(|s| {
            for t in 0..16u64 {
                let v = Arc::clone(&vault);
                s.spawn(move || {
                    let mut rng = t.wrapping_mul(6364136223846793005).wrapping_add(1);
                    for _ in 0..2000 {
                        rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                        let key = if (rng >> 32) % 100 < 95 {
                            (rng >> 16) % 24
                        } else {
                            100 + ((rng >> 16) % 400)
                        };
                        let val = v
                            .access_with(key, || Ok::<_, ()>((Arc::new(key * 10), 64)), |x| *x)
                            .unwrap();
                        assert_eq!(val, key * 10);
                    }
                });
            }
        });

        let m1 = vault.metrics();
        assert_eq!(m1.num_regions, 1, "cap<=256 must select Unified S=1");
        assert!(
            m1.peak_resident_nodes <= 32,
            "strict hard cap violated: peak={}",
            m1.peak_resident_nodes
        );
        assert!(
            m1.hit_rate_permille >= 850,
            "expected >=85% hit rate in steady hot regime, got {}‰",
            m1.hit_rate_permille
        );

        // Phase 2: Complete working-set rotation to 500..524 (with aging_window=1024, ~45 rounds triggers aging & 100% smooth swap).
        for _ in 0..48 {
            for k in 500..524u64 {
                let val = vault
                    .access_with(k, || Ok::<_, ()>((Arc::new(k * 10), 64)), |x| *x)
                    .unwrap();
                assert_eq!(val, k * 10);
            }
        }
        // After warm-up on the new hot set, every key in 500..524 should be resident!
        let hits_before = vault.metrics().hits;
        for k in 500..524u64 {
            let _ = vault
                .access_with(k, || Ok::<_, ()>((Arc::new(k * 10), 64)), |x| *x)
                .unwrap();
        }
        let hits_after = vault.metrics().hits;
        assert_eq!(
            hits_after - hits_before,
            24,
            "100% of rotated working set must reside in unified S=1 pool"
        );
        assert!(vault.metrics().peak_resident_nodes <= 32);
    }

    #[test]
    fn node_vault_selects_multi_region_for_large_capacity() {
        let vault = NodeVault::<u64>::new(NodeVaultConfig {
            max_resident_nodes: 512,
            ..NodeVaultConfig::default()
        });
        assert_eq!(vault.metrics().num_regions, 4);
    }

    #[test]
    fn markov2_disambiguates_branching_chains_and_enforces_hard_cap() {
        let cfg = NodeVaultConfig {
            max_resident_nodes: 8,
            max_resident_bytes: 0,
            base_admission_k: 2,
            storm_admission_k: 4,
            aging_window: 512,
        };
        let pf = Markov2PrefetchConfig {
            table_buckets: 64,
            min_confidence: 2,
            max_lookahead: 1,
        };
        let vault = NodeVault::<u64>::with_markov2_prefetch(cfg, pf);

        // Two branching sequences sharing identical immediate predecessor `20`:
        //   Branch 1: 10 -> 20 -> 30
        //   Branch 2: 40 -> 20 -> 50
        // A 1st-order Markov predictor fails at `20`; 2nd-order distinguishes `(10,20)->30`
        // from `(40,20)->50` with 100% accuracy!
        let seq = [10u64, 20, 30, 40, 20, 50];
        for _ in 0..8 {
            for &k in &seq {
                let v = vault
                    .access_with_prefetch(k, |id| Ok::<_, ()>((Arc::new(id * 3), 64)), |x| *x)
                    .unwrap();
                assert_eq!(v, k * 3);
            }
        }

        assert_eq!(vault.predict_next_key(10, 20).map(|(k, _)| k), Some(30));
        assert_eq!(vault.predict_next_key(40, 20).map(|(k, _)| k), Some(50));

        // Now force eviction of 30 & 50 by cycling unrelated keys, then walk Branch 1 & Branch 2:
        // hitting `(10, 20)` must prefetch `30` BEFORE `30` is requested!
        for _ in 0..6 {
            for k in 1000..1016u64 {
                let _ = vault
                    .access_with_prefetch(k, |id| Ok::<_, ()>((Arc::new(id * 3), 64)), |x| *x)
                    .unwrap();
            }
        }
        let m_before = vault.metrics();
        for &k in &seq {
            let v = vault
                .access_with_prefetch(k, |id| Ok::<_, ()>((Arc::new(id * 3), 64)), |x| *x)
                .unwrap();
            assert_eq!(v, k * 3);
        }
        let m_after = vault.metrics();
        assert!(
            m_after.peak_resident_nodes <= 8,
            "hard cap violated under Markov-2 prefetch: peak={}",
            m_after.peak_resident_nodes
        );
        assert!(m_after.markov2_predictions > m_before.markov2_predictions);
        assert!(m_after.markov2_prefetches > m_before.markov2_prefetches);
        assert!(
            m_after.markov2_prefetch_hits > m_before.markov2_prefetch_hits,
            "expected Markov-2 prefetch hits on branching sequence, got before={} after={}",
            m_before.markov2_prefetch_hits,
            m_after.markov2_prefetch_hits
        );
    }

    #[test]
    fn qi_semantic_vault_router_links_hadamard_2bit_recall_with_bounded_pod_node_vault() {
        let dim = 64usize;
        let num_nodes = 128usize;
        let mut router = QiSemanticVaultRouter::new(
            dim,
            0x2026_1800,
            NodeVaultConfig {
                max_resident_nodes: 16,
                max_resident_bytes: 0,
                base_admission_k: 2,
                storm_admission_k: 4,
                aging_window: 512,
            },
            Markov2PrefetchConfig {
                table_buckets: 64,
                min_confidence: 2,
                max_lookahead: 1,
            },
        )
        .expect("create QiSemanticVaultRouter");

        // Compile one shared `@layout(c)` POD artifact template per node (encoding node tag)
        let mut embeddings: Vec<Vec<f32>> = Vec::with_capacity(num_nodes);
        let mut seed = 0x1234_5678_9abc_def0u64;
        for i in 0..num_nodes {
            let mut vec = vec![0.0f32; dim];
            let mut norm2 = 0.0f32;
            for d in 0..dim {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                let v = (((seed >> 40) as f32) / ((1u64 << 24) as f32)) * 2.0 - 1.0;
                vec[d] = v;
                norm2 += v * v;
            }
            let inv = 1.0 / norm2.sqrt();
            for v in &mut vec {
                *v *= inv;
            }
            let src = format!(
                "@layout(c, size = 8)\nstruct Req {{ x: Int }}\n@layout(c, size = 8)\nstruct Resp {{ y: Int }}\npub fun eval_node(r: Req) -> Resp {{ return Resp(y: r.x + {i}) }}\nfun main() {{}}\n"
            );
            let prog = Program::compile(&format!("node_{i}.qi"), &src).expect("compile node");
            let art = prog.to_artifact_bytes().expect("artifact bytes");
            let idx = router
                .register_artifact(&vec, "eval_node", art)
                .expect("register semantic node");
            assert_eq!(idx, i);
            embeddings.push(vec);
        }

        let limits = OperationLimits::default();
        let req_bytes = 100i64.to_le_bytes();
        let mut out_buf = [0u8; 8];

        // Repeatedly traverse a 3-node semantic workflow: node 7 -> node 42 -> node 99
        let chain = [7usize, 42, 99];
        for _ in 0..5 {
            for &target in &chain {
                let outcome = router
                    .route_and_invoke_pod(&embeddings[target], 4, 32, &req_bytes, &mut out_buf, &limits)
                    .expect("route_and_invoke_pod")
                    .expect("non-empty outcome");
                assert_eq!(outcome.winner_index, target);
                assert!(outcome.winner_score > 0.999);
                let y = i64::from_le_bytes(out_buf);
                assert_eq!(y, 100 + target as i64);
            }
        }

        let m = router.metrics();
        assert_eq!(m.total_registered_nodes, num_nodes);
        assert!(m.coarse_index_bytes < num_nodes * dim * 4 / 8);
        assert_eq!(m.semantic_queries, 15);
        assert!(
            m.vault.peak_resident_nodes <= 16,
            "strict hard cap violated: peak={}",
            m.vault.peak_resident_nodes
        );
        assert!(m.vault.hits >= 9, "expected hot hits after warming, got {}", m.vault.hits);
        assert!(m.semantic_lookahead_prefetches > 0);

        // Tiered hot→cold check:
        // 1) Hot node 42 hits directly inside L1 TLS snapshot without scanning all 128 cold nodes.
        let (hot_idx, hot_score, _) = router
            .route_and_invoke_pod_tiered(&embeddings[42], 0.98, 4, 24, &req_bytes, &mut out_buf, &limits)
            .expect("tiered hot")
            .expect("some");
        assert_eq!(hot_idx, 42);
        assert!(hot_score > 0.999);
        assert_eq!(i64::from_le_bytes(out_buf), 142);
        assert_eq!(router.metrics().hot_tier_hits, 1);

        // 2) Brand-new cold node 115 misses hot tier and falls back transparently to full 2-bit FWHT + FP32.
        let (cold_idx, cold_score, _) = router
            .route_and_invoke_pod_tiered(&embeddings[115], 0.98, 4, 24, &req_bytes, &mut out_buf, &limits)
            .expect("tiered cold fallback")
            .expect("some");
        assert_eq!(cold_idx, 115);
        assert!(cold_score > 0.999);
        assert_eq!(i64::from_le_bytes(out_buf), 215);
        let m2 = router.metrics();
        assert_eq!(m2.hot_tier_hits, 1, "cold miss must not increment hot_tier_hits");
        assert!(m2.vault.peak_resident_nodes <= 16);
    }
}
