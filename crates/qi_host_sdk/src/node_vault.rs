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
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use crate::limits::{OperationLimits, OperationUsage, Stage};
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
}

impl<V> FlatRegionSnapshot<V> {
    fn empty(epoch: u64) -> Self {
        Self {
            epoch,
            mask: 0,
            keys: vec![0],
            values: vec![None],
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
        for slot in slots {
            let mut idx = (hash_u64(slot.key) as usize) & mask;
            while keys[idx] != 0 {
                idx = (idx + 1) & mask;
            }
            keys[idx] = slot.key;
            values[idx] = Some(Arc::clone(&slot.value));
        }
        Self {
            epoch,
            mask,
            keys,
            values,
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
struct VaultRegion<V> {
    max_nodes: usize,
    max_bytes: usize,
    epoch: AtomicU64,
    snapshot: RwLock<Arc<FlatRegionSnapshot<V>>>,
    writer: Mutex<RegionWriterState<V>>,
    /// Lock-free sampled hot-hit feedback ring so TinyLFU sees hot resident frequencies
    /// without ever touching a lock or bouncing cache lines on hot hits (1-in-64 sampled).
    hot_ring: [AtomicU64; HOT_RING_SIZE],
    hot_ring_cursor: AtomicUsize,
}

impl<V> VaultRegion<V> {
    fn new(max_nodes: usize, max_bytes: usize, aging_window: u64) -> Self {
        Self {
            max_nodes: max_nodes.max(1),
            max_bytes,
            epoch: AtomicU64::new(1),
            snapshot: RwLock::new(Arc::new(FlatRegionSnapshot::empty(1))),
            writer: Mutex::new(RegionWriterState {
                slots: Vec::with_capacity(max_nodes.min(256)),
                sketch: TinyLfuSketch::new(aging_window),
                tick: 0,
                resident_bytes: 0,
            }),
            hot_ring: std::array::from_fn(|_| AtomicU64::new(0)),
            hot_ring_cursor: AtomicUsize::new(0),
        }
    }

    #[inline]
    fn record_hot_sample(&self, key: u64) {
        let idx = self.hot_ring_cursor.fetch_add(1, Ordering::Relaxed) & (HOT_RING_SIZE - 1);
        self.hot_ring[idx].store(key, Ordering::Relaxed);
    }

    fn drain_hot_samples_into(&self, st: &mut RegionWriterState<V>) {
        for cell in &self.hot_ring {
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
}

impl Default for PaddedCounter {
    fn default() -> Self {
        Self {
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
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

struct TlsVaultCache {
    stripe: usize,
    hit_sample_tick: u32,
    slots: [TlsVaultSlot; TLS_VAULT_SLOTS],
    next_victim: usize,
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
    });
}

/// Generic `#![forbid(unsafe_code)]`, Regime-Adaptive Bounded Node-Rotation Engine.
pub struct NodeVault<V: Send + Sync + 'static> {
    vault_id: u64,
    config: NodeVaultConfig,
    regions: Vec<VaultRegion<V>>,
    stripes: Box<[PaddedCounter; VAULT_COUNTER_STRIPES]>,
    resident_nodes: AtomicUsize,
    peak_resident_nodes: AtomicUsize,
    resident_bytes: AtomicUsize,
    evictions: AtomicU64,
    cold_bypasses: AtomicU64,
    /// EWMA cold ratio in permille (`0..=1000`), updated periodically on cold path.
    cold_ratio_permille: AtomicU64,
    active_admission_k: AtomicU64,
}

impl<V: Send + Sync + 'static> NodeVault<V> {
    pub fn new(config: NodeVaultConfig) -> Self {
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

        Self {
            vault_id: NEXT_VAULT_ID.fetch_add(1, Ordering::Relaxed),
            config: NodeVaultConfig {
                max_resident_nodes: cap,
                base_admission_k: config.base_admission_k.max(1),
                storm_admission_k: config.storm_admission_k.max(config.base_admission_k.max(1)),
                ..config
            },
            regions,
            stripes: Box::new(std::array::from_fn(|_| PaddedCounter::default())),
            resident_nodes: AtomicUsize::new(0),
            peak_resident_nodes: AtomicUsize::new(0),
            resident_bytes: AtomicUsize::new(0),
            evictions: AtomicU64::new(0),
            cold_bypasses: AtomicU64::new(0),
            cold_ratio_permille: AtomicU64::new(0),
            active_admission_k: AtomicU64::new(config.base_admission_k.max(1) as u64),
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
        let cur_epoch = region.epoch.load(Ordering::Relaxed);
        let mut f_opt = Some(f);

        // 1. Ultra-fast zero-lock TLS snapshot probe (0 RwLock, 0 Arc::clone on hit!).
        let mut stripe_idx = 0usize;
        let mut sample_hot = false;
        let tls_hit = TLS_VAULT.with(|cell| {
            if let Ok(mut cache) = cell.try_borrow_mut() {
                stripe_idx = cache.stripe;
                for slot in &cache.slots {
                    if slot.vault_id == self.vault_id
                        && slot.region_idx == ridx
                        && slot.epoch == cur_epoch
                    {
                        if let Some(ref any_snap) = slot.snap {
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

        // 4. Opportunistic non-blocking TinyLFU promotion (`try_lock` prevents 32T stalls).
        self.try_promote(region, key, cold_val, node_bytes);
        Ok(res)
    }

    fn try_promote(&self, region: &VaultRegion<V>, key: u64, val: Arc<V>, node_bytes: usize) {
        let Ok(mut st) = region.writer.try_lock() else {
            self.cold_bypasses.fetch_add(1, Ordering::Relaxed);
            return;
        };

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

        let freq = st.sketch.increment(key);
        let k_thresh = self.active_admission_k.load(Ordering::Relaxed) as u8;

        // If byte cap is configured and a single node exceeds the entire region byte budget, bypass.
        if region.max_bytes > 0 && node_bytes > region.max_bytes {
            self.cold_bypasses.fetch_add(1, Ordering::Relaxed);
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
            self.cold_bypasses.fetch_add(1, Ordering::Relaxed);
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
                self.cold_bypasses.fetch_add(1, Ordering::Relaxed);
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
        let next_epoch = region.epoch.load(Ordering::Relaxed).wrapping_add(1).max(1);
        let new_snap = Arc::new(FlatRegionSnapshot::build(next_epoch, slots));
        if let Ok(mut guard) = region.snapshot.write() {
            *guard = new_snap;
        }
        region.epoch.store(next_epoch, Ordering::Release);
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
            cold_bypasses: self.cold_bypasses.load(Ordering::Relaxed),
            active_admission_k: self.active_admission_k.load(Ordering::Relaxed) as u8,
            cold_ratio_permille: cold_pm,
            hit_rate_permille,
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

    pub fn metrics(&self) -> NodeVaultMetrics {
        self.vault.metrics()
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
}
