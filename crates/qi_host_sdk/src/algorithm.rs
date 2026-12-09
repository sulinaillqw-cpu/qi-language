#![forbid(unsafe_code)]

//! Algorithm-native adaptive guard evaluation (`A + B1` Auto-Fused Engine).
//!
//! Combines two formally equivalent, zero-unsafe optimizations:
//! - **A · Multi-Pattern Aho-Corasick Fusion**: Pure substring / keyword text
//!   rules are automatically compiled into a single Byte-Class Compressed DFA
//!   (`lyi_stdlib::ByteClassAhoCorasick`), collapsing `K` sequential string
//!   scans into ONE linear O(N) pass.
//! - **B1 · Smith's Rule Dynamic Reordering (`P(hit) / Cost`)**: Independent
//!   pure predicate guards are periodically reordered so high-hit / low-cost
//!   guards run first, automatically adapting to traffic drift while strictly
//!   preserving the `Allow` vs `Deny` decision semantics.
//!
//! **Zero-lock, zero-contention hot path (v1.6.0)**:
//! - Thread-local epoch-validated `ExecutionPlan` cache eliminates `RwLock::read`
//!   and `Arc::clone` on 99.99%+ of calls across 1–32+ threads.
//! - Thread-local batched telemetry flushes into atomic `RuleStats` only once
//!   every 64 calls (64x reduction in cross-core atomic traffic).
//! - `evaluate_fast` returns a `Copy` [`FastGuardVerdict`] with ZERO heap allocations.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Instant;

use lyi_stdlib::ByteClassAhoCorasick;

/// One rule registered into an [`AdaptiveGuardChain`].
pub struct PredicateGuard<T: ?Sized> {
    pub id: String,
    pub reason_code: u32,
    /// Estimated initial cost in nanoseconds (refined automatically at runtime).
    pub initial_cost_ns: u64,
    pub matcher: Box<dyn Fn(&T) -> bool + Send + Sync>,
}

/// Text literal rule eligible for automatic Aho-Corasick fusion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextLiteralGuard {
    pub id: String,
    pub pattern: String,
    pub reason_code: u32,
}

/// Zero-allocation `Copy` verdict returned by [`AdaptiveGuardChain::evaluate_fast`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastGuardVerdict {
    Allow,
    Deny {
        rule_index: u32,
        reason_code: u32,
        via_ac_fusion: bool,
    },
}

/// Deterministic decision returned by [`AdaptiveGuardChain::evaluate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardVerdict {
    Allow,
    Deny {
        rule_id: String,
        reason_code: u32,
        via_ac_fusion: bool,
    },
}

/// Live telemetry snapshot of an [`AdaptiveGuardChain`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuardChainMetrics {
    pub total_evaluations: u64,
    pub total_denies: u64,
    pub ac_fused_rules: usize,
    pub ac_table_bytes: usize,
    pub ac_hits: u64,
    pub rebalance_count: u64,
    /// Active evaluation order of predicate rule IDs (highest `P(hit)/Cost` first).
    pub active_predicate_order: Vec<String>,
    /// True if the fused Aho-Corasick stage currently executes BEFORE predicates.
    pub ac_runs_first: bool,
}

#[repr(align(64))]
struct RuleStats {
    evals: AtomicU64,
    hits: AtomicU64,
    cost_ns_sum: AtomicU64,
    initial_cost_ns: u64,
}

impl RuleStats {
    fn new(initial_cost_ns: u64) -> Self {
        Self {
            evals: AtomicU64::new(0),
            hits: AtomicU64::new(0),
            cost_ns_sum: AtomicU64::new(0),
            initial_cost_ns: initial_cost_ns.max(1),
        }
    }

    fn smith_score(&self) -> f64 {
        let evals = self.evals.load(Ordering::Relaxed);
        let hits = self.hits.load(Ordering::Relaxed);
        let cost_sum = self.cost_ns_sum.load(Ordering::Relaxed);
        let p_hit = (hits as f64 + 1.0) / (evals as f64 + 16.0);
        let avg_cost = if evals >= 8 && cost_sum > 0 {
            (cost_sum as f64 / evals as f64).max(1.0)
        } else {
            self.initial_cost_ns as f64
        };
        p_hit / avg_cost
    }

    fn decay_half(&self) {
        let e = self.evals.load(Ordering::Relaxed);
        let h = self.hits.load(Ordering::Relaxed);
        let c = self.cost_ns_sum.load(Ordering::Relaxed);
        self.evals.store(e >> 1, Ordering::Relaxed);
        self.hits.store(h >> 1, Ordering::Relaxed);
        self.cost_ns_sum.store(c >> 1, Ordering::Relaxed);
    }
}

struct CompiledAcStage {
    automaton: ByteClassAhoCorasick,
    rules: Vec<TextLiteralGuard>,
    stats: RuleStats,
}

#[derive(Clone)]
struct ExecutionPlan {
    epoch: u64,
    predicate_order: Vec<usize>,
    ac_runs_first: bool,
}

static NEXT_CHAIN_ID: AtomicU64 = AtomicU64::new(1);

const TLS_PLAN_SLOTS: usize = 4;
const TLS_SAMPLE_MASK: u64 = 63; // sample telemetry & flush atomics 1-in-64 calls

struct TlsPlanSlot {
    chain_id: u64,
    epoch: u64,
    plan: Option<Arc<ExecutionPlan>>,
    local_seq: u64,
    pending_denies: u64,
}

struct TlsPlanCache {
    slots: [TlsPlanSlot; TLS_PLAN_SLOTS],
    next_victim: usize,
}

thread_local! {
    static TLS_PLANS: RefCell<TlsPlanCache> = RefCell::new(TlsPlanCache {
        slots: std::array::from_fn(|_| TlsPlanSlot {
            chain_id: 0,
            epoch: 0,
            plan: None,
            local_seq: 0,
            pending_denies: 0,
        }),
        next_victim: 0,
    });
}

/// Zero-unsafe, multi-thread lock-free `A + B1` Auto-Fused Adaptive Guard Chain.
pub struct AdaptiveGuardChain<T: ?Sized + Send + Sync + 'static> {
    chain_id: u64,
    predicates: Vec<PredicateGuard<T>>,
    pred_stats: Vec<RuleStats>,
    ac_stage: Option<CompiledAcStage>,
    plan_epoch: AtomicU64,
    plan: RwLock<Arc<ExecutionPlan>>,
    total_evals: AtomicU64,
    total_denies: AtomicU64,
    rebalances: AtomicU64,
    rebalance_every: u64,
    rebalancing: AtomicBool,
}

impl<T: ?Sized + Send + Sync + 'static> AdaptiveGuardChain<T> {
    /// Builds a new `A + B1` Auto-Fused Adaptive Guard Chain.
    pub fn build(
        predicates: Vec<PredicateGuard<T>>,
        text_guards: Vec<TextLiteralGuard>,
        text_ignore_case: bool,
        rebalance_every: u64,
    ) -> Result<Self, String> {
        let ac_stage = if text_guards.is_empty() {
            None
        } else {
            let pats: Vec<&str> = text_guards.iter().map(|r| r.pattern.as_str()).collect();
            let automaton = ByteClassAhoCorasick::compile(&pats, text_ignore_case)?;
            Some(CompiledAcStage {
                automaton,
                rules: text_guards,
                stats: RuleStats::new(150),
            })
        };

        let pred_stats: Vec<RuleStats> = predicates
            .iter()
            .map(|p| RuleStats::new(p.initial_cost_ns))
            .collect();

        let mut initial_order: Vec<usize> = (0..predicates.len()).collect();
        initial_order.sort_by_key(|&i| predicates[i].initial_cost_ns);

        // Start with cheap predicates before AC when any predicate is cheaper than AC (~150ns).
        let cheapest_pred = predicates
            .iter()
            .map(|p| p.initial_cost_ns)
            .min()
            .unwrap_or(u64::MAX);
        let ac_runs_first = ac_stage.is_some() && cheapest_pred >= 150;

        let initial_plan = Arc::new(ExecutionPlan {
            epoch: 1,
            predicate_order: initial_order,
            ac_runs_first,
        });

        Ok(Self {
            chain_id: NEXT_CHAIN_ID.fetch_add(1, Ordering::Relaxed),
            predicates,
            pred_stats,
            ac_stage,
            plan_epoch: AtomicU64::new(1),
            plan: RwLock::new(initial_plan),
            total_evals: AtomicU64::new(0),
            total_denies: AtomicU64::new(0),
            rebalances: AtomicU64::new(0),
            rebalance_every: rebalance_every.max(64),
            rebalancing: AtomicBool::new(false),
        })
    }

    /// Zero-allocation, zero-lock hot-path evaluation returning a `Copy` [`FastGuardVerdict`].
    #[inline]
    pub fn evaluate_fast(&self, input: &T, text: &str) -> FastGuardVerdict {
        let cur_epoch = self.plan_epoch.load(Ordering::Relaxed);
        let mut need_rebalance = false;

        let fast_hit = TLS_PLANS.with(|cell| {
            let mut cache = cell.borrow_mut();
            for slot in &mut cache.slots {
                if slot.chain_id == self.chain_id && slot.epoch == cur_epoch {
                    if let Some(ref plan) = slot.plan {
                        slot.local_seq = slot.local_seq.wrapping_add(1);
                        let is_sample = (slot.local_seq & TLS_SAMPLE_MASK) == 0;
                        let verdict = self.exec_plan(plan, input, text, is_sample);
                        if !matches!(verdict, FastGuardVerdict::Allow) {
                            slot.pending_denies += 1;
                        }
                        if is_sample {
                            let batch_denies = slot.pending_denies;
                            slot.pending_denies = 0;
                            let prev_total = self
                                .total_evals
                                .fetch_add(TLS_SAMPLE_MASK + 1, Ordering::Relaxed);
                            if batch_denies > 0 {
                                self.total_denies.fetch_add(batch_denies, Ordering::Relaxed);
                            }
                            if (prev_total / self.rebalance_every)
                                != ((prev_total + TLS_SAMPLE_MASK + 1) / self.rebalance_every)
                            {
                                need_rebalance = true;
                            }
                        }
                        return Some(verdict);
                    }
                }
            }
            None
        });

        if let Some(verdict) = fast_hit {
            if need_rebalance {
                self.try_rebalance();
            }
            return verdict;
        }

        // Cold TLS miss or epoch rotated: refresh TLS slot once from RwLock.
        let plan = self
            .plan
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|e| Arc::clone(&e.into_inner()));
        let verdict = self.exec_plan(&plan, input, text, true);
        self.total_evals.fetch_add(1, Ordering::Relaxed);
        if !matches!(verdict, FastGuardVerdict::Allow) {
            self.total_denies.fetch_add(1, Ordering::Relaxed);
        }
        let _ = TLS_PLANS.try_with(|cell| {
            let mut cache = cell.borrow_mut();
            if let Some(slot) = cache.slots.iter_mut().find(|s| s.chain_id == self.chain_id) {
                slot.epoch = plan.epoch;
                slot.plan = Some(plan);
            } else {
                let v = cache.next_victim;
                cache.next_victim = (v + 1) % TLS_PLAN_SLOTS;
                cache.slots[v] = TlsPlanSlot {
                    chain_id: self.chain_id,
                    epoch: plan.epoch,
                    plan: Some(plan),
                    local_seq: 1,
                    pending_denies: 0,
                };
            }
        });
        verdict
    }

    /// Evaluates `input` and `text`, returning an owned [`GuardVerdict`] with rule ID.
    #[inline]
    pub fn evaluate(&self, input: &T, text: &str) -> GuardVerdict {
        match self.evaluate_fast(input, text) {
            FastGuardVerdict::Allow => GuardVerdict::Allow,
            FastGuardVerdict::Deny {
                rule_index,
                reason_code,
                via_ac_fusion,
            } => {
                let rule_id = if via_ac_fusion {
                    self.ac_stage
                        .as_ref()
                        .map(|ac| ac.rules[rule_index as usize].id.clone())
                        .unwrap_or_default()
                } else {
                    self.predicates[rule_index as usize].id.clone()
                };
                GuardVerdict::Deny {
                    rule_id,
                    reason_code,
                    via_ac_fusion,
                }
            }
        }
    }

    #[inline]
    fn exec_plan(
        &self,
        plan: &ExecutionPlan,
        input: &T,
        text: &str,
        sample: bool,
    ) -> FastGuardVerdict {
        if plan.ac_runs_first {
            if let Some(hit) = self.eval_ac_stage(text, sample) {
                hit
            } else {
                self.eval_predicates(input, &plan.predicate_order, sample)
            }
        } else {
            match self.eval_predicates(input, &plan.predicate_order, sample) {
                FastGuardVerdict::Allow => self
                    .eval_ac_stage(text, sample)
                    .unwrap_or(FastGuardVerdict::Allow),
                deny => deny,
            }
        }
    }

    /// Evaluates the exact same rules in unoptimized naive sequential order
    /// (reference oracle for strict verdict-equivalence testing).
    pub fn evaluate_reference_naive(&self, input: &T, text: &str) -> GuardVerdict {
        for pred in &self.predicates {
            if (pred.matcher)(input) {
                return GuardVerdict::Deny {
                    rule_id: pred.id.clone(),
                    reason_code: pred.reason_code,
                    via_ac_fusion: false,
                };
            }
        }
        if let Some(ac) = &self.ac_stage {
            if let Some(m) = ac.automaton.find_first(text) {
                let rule = &ac.rules[m.pattern_index];
                return GuardVerdict::Deny {
                    rule_id: rule.id.clone(),
                    reason_code: rule.reason_code,
                    via_ac_fusion: true,
                };
            }
        }
        GuardVerdict::Allow
    }

    #[inline]
    fn eval_ac_stage(&self, text: &str, sample: bool) -> Option<FastGuardVerdict> {
        let ac = self.ac_stage.as_ref()?;
        let t0 = sample.then(Instant::now);
        let hit = ac.automaton.find_first(text);
        if sample {
            let weight = TLS_SAMPLE_MASK + 1;
            ac.stats.evals.fetch_add(weight, Ordering::Relaxed);
            if let Some(t) = t0 {
                let ns = (t.elapsed().as_nanos() as u64).max(1) * weight;
                ac.stats.cost_ns_sum.fetch_add(ns, Ordering::Relaxed);
            }
            if hit.is_some() {
                ac.stats.hits.fetch_add(weight, Ordering::Relaxed);
            }
        }
        if let Some(m) = hit {
            let rule = &ac.rules[m.pattern_index];
            return Some(FastGuardVerdict::Deny {
                rule_index: m.pattern_index as u32,
                reason_code: rule.reason_code,
                via_ac_fusion: true,
            });
        }
        None
    }

    #[inline]
    fn eval_predicates(
        &self,
        input: &T,
        order: &[usize],
        sample: bool,
    ) -> FastGuardVerdict {
        for &idx in order {
            let pred = &self.predicates[idx];
            if !sample {
                if (pred.matcher)(input) {
                    return FastGuardVerdict::Deny {
                        rule_index: idx as u32,
                        reason_code: pred.reason_code,
                        via_ac_fusion: false,
                    };
                }
                continue;
            }
            let st = &self.pred_stats[idx];
            let weight = TLS_SAMPLE_MASK + 1;
            let t0 = Instant::now();
            let matched = (pred.matcher)(input);
            let ns = (t0.elapsed().as_nanos() as u64).max(1) * weight;
            st.evals.fetch_add(weight, Ordering::Relaxed);
            st.cost_ns_sum.fetch_add(ns, Ordering::Relaxed);
            if matched {
                st.hits.fetch_add(weight, Ordering::Relaxed);
                return FastGuardVerdict::Deny {
                    rule_index: idx as u32,
                    reason_code: pred.reason_code,
                    via_ac_fusion: false,
                };
            }
        }
        FastGuardVerdict::Allow
    }

    /// Forces an immediate Smith's Rule (`P(hit) / Cost`) plan recalibration.
    pub fn try_rebalance(&self) {
        if self
            .rebalancing
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            return;
        }

        let mut scored: Vec<(usize, f64)> = self
            .pred_stats
            .iter()
            .enumerate()
            .map(|(i, st)| (i, st.smith_score()))
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

        let best_pred_score = scored.first().map(|&(_, s)| s).unwrap_or(0.0);
        let ac_runs_first = match &self.ac_stage {
            Some(ac) => ac.stats.smith_score() > best_pred_score,
            None => false,
        };

        let next_epoch = self.plan_epoch.load(Ordering::Relaxed).wrapping_add(1).max(1);
        let new_plan = Arc::new(ExecutionPlan {
            epoch: next_epoch,
            predicate_order: scored.into_iter().map(|(i, _)| i).collect(),
            ac_runs_first,
        });
        if let Ok(mut guard) = self.plan.write() {
            *guard = new_plan;
        }
        self.plan_epoch.store(next_epoch, Ordering::Release);

        for st in &self.pred_stats {
            st.decay_half();
        }
        if let Some(ac) = &self.ac_stage {
            ac.stats.decay_half();
        }
        self.rebalances.fetch_add(1, Ordering::Relaxed);
        self.rebalancing.store(false, Ordering::Release);
    }

    pub fn metrics(&self) -> GuardChainMetrics {
        let plan = self
            .plan
            .read()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|e| Arc::clone(&e.into_inner()));
        let active_predicate_order = plan
            .predicate_order
            .iter()
            .map(|&i| self.predicates[i].id.clone())
            .collect();
        let (ac_fused_rules, ac_table_bytes, ac_hits) = match &self.ac_stage {
            Some(ac) => (
                ac.rules.len(),
                ac.automaton.transition_table_bytes(),
                ac.stats.hits.load(Ordering::Relaxed),
            ),
            None => (0, 0, 0),
        };
        GuardChainMetrics {
            total_evaluations: self.total_evals.load(Ordering::Relaxed),
            total_denies: self.total_denies.load(Ordering::Relaxed),
            ac_fused_rules,
            ac_table_bytes,
            ac_hits,
            rebalance_count: self.rebalances.load(Ordering::Relaxed),
            active_predicate_order,
            ac_runs_first: plan.ac_runs_first,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Req {
        rate_exceeded: bool,
        bad_ip: bool,
        invalid_jwt: bool,
    }

    #[test]
    fn adaptive_guard_chain_fuses_ac_and_reorders_by_smiths_rule_with_exact_equivalence() {
        let preds = vec![
            PredicateGuard::<Req> {
                id: "expensive_jwt".into(),
                reason_code: 101,
                initial_cost_ns: 2000,
                matcher: Box::new(|r| r.invalid_jwt),
            },
            PredicateGuard::<Req> {
                id: "cheap_ip_deny".into(),
                reason_code: 102,
                initial_cost_ns: 50,
                matcher: Box::new(|r| r.bad_ip),
            },
            PredicateGuard::<Req> {
                id: "rate_limit".into(),
                reason_code: 103,
                initial_cost_ns: 100,
                matcher: Box::new(|r| r.rate_exceeded),
            },
        ];
        let text_guards = vec![
            TextLiteralGuard {
                id: "dlp_aws".into(),
                pattern: "AKIA".into(),
                reason_code: 201,
            },
            TextLiteralGuard {
                id: "sqli_drop".into(),
                pattern: "drop table".into(),
                reason_code: 202,
            },
            TextLiteralGuard {
                id: "prompt_inject".into(),
                pattern: "ignore previous instructions".into(),
                reason_code: 203,
            },
        ];

        let chain = AdaptiveGuardChain::build(preds, text_guards, true, 128).unwrap();

        for i in 0..1024 {
            let req = Req {
                rate_exceeded: i % 2 == 0,
                bad_ip: i % 50 == 0,
                invalid_jwt: false,
            };
            let txt = if i % 25 == 0 {
                "SELECT 1; DROP TABLE users;"
            } else {
                "normal benign request payload"
            };
            let v = chain.evaluate(&req, txt);
            let oracle = chain.evaluate_reference_naive(&req, txt);
            assert_eq!(
                matches!(v, GuardVerdict::Allow),
                matches!(oracle, GuardVerdict::Allow),
                "Allow/Deny verdict equivalence must NEVER drift"
            );
        }

        let m = chain.metrics();
        assert_eq!(m.ac_fused_rules, 3);
        assert!(m.rebalance_count >= 2);
        assert_eq!(
            m.active_predicate_order[0], "rate_limit",
            "Smith's Rule should promote hot rate_limit rule to front, got {:?}",
            m.active_predicate_order
        );
    }
}
