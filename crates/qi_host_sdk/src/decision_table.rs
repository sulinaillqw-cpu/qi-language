#![forbid(unsafe_code)]

//! Deterministic Policy Decision-Table Compiler (画面 C) & Standardized
//! Two-Stage Qi → Jin Security Collaboration Protocol (`P2-2`).
//!
//! - **P2-2 Standard Protocol (`SecurityVerdict` & `SecurityDecisionPod`)**:
//!   Qi acts as the deterministic microsecond hard-rule ECU, returning one of
//!   three canonical verdicts in a 32-byte C99 `#[repr(C)]` POD structure:
//!   - `0` (`Allow`): hard-rule clear, safe to proceed immediately.
//!   - `1` (`Deny`): hard-rule violation (SSRF / DLP / SQLi / JWT / ReDoS / ACL).
//!   - `2` (`EscalateGrayZone`): ambiguous semantic payload routed via zero-JSON
//!     POD directly to Jin's lightweight semantic classifier for second-stage review.
//! - **画面 C Decision-Table Compiler (`DecisionTableCompiler` -> `CompiledDecisionTree`)**:
//!   Performs compile-time static verification to catch:
//!   1. **Contradicting Rules (Conflicts)**: two rules with overlapping condition
//!      space producing different actions (when `strict_no_conflict` is enabled).
//!   2. **Shadowed Dead Rules**: an earlier rule strictly subsumes a later rule so
//!      the later rule can never fire.
//!   Compiles verified rule tables into a flat, L1-cache-resident decision tree
//!   evaluated in O(depth) integer/boolean checks with zero heap allocation.

/// Standardized 3-state verdict for Qi hard-rule fast filter → Jin semantic escalation.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecurityVerdict {
    /// Deterministic pass — no further semantic check required.
    Allow = 0,
    /// Deterministic block — hard rule violated.
    Deny = 1,
    /// Ambiguous gray zone — dispatch via POD to Jin lightweight semantic classifier.
    EscalateGrayZone = 2,
}

impl SecurityVerdict {
    pub fn from_i32(raw: i32) -> Option<Self> {
        match raw {
            0 => Some(Self::Allow),
            1 => Some(Self::Deny),
            2 => Some(Self::EscalateGrayZone),
            _ => None,
        }
    }
}

/// Canonical 32-byte `#[repr(C)]` POD wire format for `QI_JIN_SECURITY_PROTOCOL_V1`.
///
/// Matches Qi declaration:
/// ```qi
/// @repr(c, size = 32)
/// struct SecurityDecisionPod {
///     verdict: Int          // 0=Allow, 1=Deny, 2=EscalateGrayZone
///     reason_code: Int      // deterministic rule / policy reason ID
///     risk_score_bp: Int    // basis points 0..=10000 (100.00%)
///     flags: Int            // bitmask: bit0=hard_dlp, bit1=net_ssrf, bit2=gray_semantic, bit3=audit_required
/// }
/// ```
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecurityDecisionPod {
    pub verdict: i64,
    pub reason_code: i64,
    pub risk_score_bp: i64,
    pub flags: i64,
}

impl SecurityDecisionPod {
    pub const BYTE_SIZE: usize = 32;
    pub const FLAG_HARD_DLP: i64 = 1 << 0;
    pub const FLAG_NET_SSRF: i64 = 1 << 1;
    pub const FLAG_GRAY_SEMANTIC: i64 = 1 << 2;
    pub const FLAG_AUDIT_REQUIRED: i64 = 1 << 3;

    pub const fn allow(reason_code: i64) -> Self {
        Self {
            verdict: SecurityVerdict::Allow as i64,
            reason_code,
            risk_score_bp: 0,
            flags: 0,
        }
    }

    pub const fn deny(reason_code: i64, risk_score_bp: i64, flags: i64) -> Self {
        Self {
            verdict: SecurityVerdict::Deny as i64,
            reason_code,
            risk_score_bp,
            flags: flags | Self::FLAG_AUDIT_REQUIRED,
        }
    }

    pub const fn escalate_gray_zone(reason_code: i64, risk_score_bp: i64, flags: i64) -> Self {
        Self {
            verdict: SecurityVerdict::EscalateGrayZone as i64,
            reason_code,
            risk_score_bp,
            flags: flags | Self::FLAG_GRAY_SEMANTIC | Self::FLAG_AUDIT_REQUIRED,
        }
    }

    pub fn verdict_enum(&self) -> Option<SecurityVerdict> {
        i32::try_from(self.verdict)
            .ok()
            .and_then(SecurityVerdict::from_i32)
    }

    pub fn to_le_bytes(&self) -> [u8; Self::BYTE_SIZE] {
        let mut out = [0u8; Self::BYTE_SIZE];
        out[0..8].copy_from_slice(&self.verdict.to_le_bytes());
        out[8..16].copy_from_slice(&self.reason_code.to_le_bytes());
        out[16..24].copy_from_slice(&self.risk_score_bp.to_le_bytes());
        out[24..32].copy_from_slice(&self.flags.to_le_bytes());
        out
    }

    pub fn from_le_bytes(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.len() != Self::BYTE_SIZE {
            return Err("SecurityDecisionPod requires exactly 32 bytes");
        }
        let verdict = i64::from_le_bytes(bytes[0..8].try_into().unwrap());
        if !(0..=2).contains(&verdict) {
            return Err("SecurityDecisionPod verdict must be 0 (Allow), 1 (Deny), or 2 (EscalateGrayZone)");
        }
        Ok(Self {
            verdict,
            reason_code: i64::from_le_bytes(bytes[8..16].try_into().unwrap()),
            risk_score_bp: i64::from_le_bytes(bytes[16..24].try_into().unwrap()),
            flags: i64::from_le_bytes(bytes[24..32].try_into().unwrap()),
        })
    }
}

/// Inclusive integer range `[lo, hi]` for one feature column in a decision table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureRange {
    pub lo: i64,
    pub hi: i64,
}

impl FeatureRange {
    pub const ANY: Self = Self {
        lo: i64::MIN,
        hi: i64::MAX,
    };

    pub const fn exact(v: i64) -> Self {
        Self { lo: v, hi: v }
    }

    pub const fn between(lo: i64, hi: i64) -> Self {
        Self { lo, hi }
    }

    pub const fn at_least(lo: i64) -> Self {
        Self { lo, hi: i64::MAX }
    }

    pub const fn at_most(hi: i64) -> Self {
        Self { lo: i64::MIN, hi }
    }

    #[inline]
    pub const fn contains(&self, value: i64) -> bool {
        value >= self.lo && value <= self.hi
    }

    #[inline]
    pub const fn overlaps(&self, other: &Self) -> bool {
        self.lo <= other.hi && other.lo <= self.hi
    }

    #[inline]
    pub const fn subsumes(&self, other: &Self) -> bool {
        self.lo <= other.lo && self.hi >= other.hi
    }

    #[inline]
    pub const fn is_valid(&self) -> bool {
        self.lo <= self.hi
    }
}

/// One row in a declarative policy decision table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRule {
    pub name: String,
    pub conditions: Vec<FeatureRange>,
    pub decision: SecurityDecisionPod,
}

/// Static audit warning or compile error emitted by [`DecisionTableCompiler`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TableAuditFinding {
    /// Earlier rule `earlier_index` (`earlier_name`) completely covers `shadowed_index` (`shadowed_name`).
    ShadowedDeadRule {
        earlier_index: usize,
        earlier_name: String,
        shadowed_index: usize,
        shadowed_name: String,
    },
    /// Rules `rule_a` and `rule_b` overlap in input space but assign different verdicts/decisions.
    ConflictingRules {
        rule_a_index: usize,
        rule_a_name: String,
        rule_b_index: usize,
        rule_b_name: String,
    },
}

/// Static audit report produced before emitting an L1-flat decision tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableAuditReport {
    pub rule_count: usize,
    pub feature_count: usize,
    pub findings: Vec<TableAuditFinding>,
}

impl TableAuditReport {
    pub fn has_dead_rules(&self) -> bool {
        self.findings
            .iter()
            .any(|f| matches!(f, TableAuditFinding::ShadowedDeadRule { .. }))
    }

    pub fn has_conflicts(&self) -> bool {
        self.findings
            .iter()
            .any(|f| matches!(f, TableAuditFinding::ConflictingRules { .. }))
    }
}

#[derive(Debug, Clone, Copy)]
enum TreeNode {
    /// Branch: if `features[feature_idx] < threshold`, go to `left`, else `right`.
    Split {
        feature_idx: u16,
        threshold: i64,
        left: u32,
        right: u32,
    },
    /// Leaf: evaluate a tiny bounded slice of candidate rules (`rules[start..end]`) in priority order,
    /// falling back to `default_decision`.
    Leaf {
        cand_start: u32,
        cand_len: u16,
    },
}

/// Flat, L1-cache-friendly compiled policy decision tree.
#[derive(Debug, Clone)]
pub struct CompiledDecisionTree {
    feature_count: usize,
    nodes: Vec<TreeNode>,
    candidate_indices: Vec<u16>,
    rules: Vec<DecisionRule>,
    default_decision: SecurityDecisionPod,
    audit: TableAuditReport,
}

impl CompiledDecisionTree {
    /// Evaluates the decision tree on a slice of integer feature values (`len == feature_count`).
    /// Zero heap allocation, strictly bounded O(depth) comparisons.
    #[inline]
    pub fn evaluate(&self, features: &[i64]) -> SecurityDecisionPod {
        debug_assert_eq!(features.len(), self.feature_count);
        if features.len() != self.feature_count || self.nodes.is_empty() {
            return self.default_decision;
        }
        let mut idx = 0usize;
        loop {
            match self.nodes[idx] {
                TreeNode::Split {
                    feature_idx,
                    threshold,
                    left,
                    right,
                } => {
                    idx = if features[feature_idx as usize] < threshold {
                        left as usize
                    } else {
                        right as usize
                    };
                }
                TreeNode::Leaf {
                    cand_start,
                    cand_len,
                } => {
                    let start = cand_start as usize;
                    let end = start + cand_len as usize;
                    for &ridx in &self.candidate_indices[start..end] {
                        let rule = &self.rules[ridx as usize];
                        let mut ok = true;
                        for (c, &val) in rule.conditions.iter().zip(features.iter()) {
                            if !c.contains(val) {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            return rule.decision;
                        }
                    }
                    return self.default_decision;
                }
            }
        }
    }

    /// Reference first-match linear scan (oracle verifying 100% tree equivalence).
    pub fn evaluate_linear_oracle(&self, features: &[i64]) -> SecurityDecisionPod {
        if features.len() != self.feature_count {
            return self.default_decision;
        }
        for rule in &self.rules {
            if rule
                .conditions
                .iter()
                .zip(features.iter())
                .all(|(c, &v)| c.contains(v))
            {
                return rule.decision;
            }
        }
        self.default_decision
    }

    pub fn audit_report(&self) -> &TableAuditReport {
        &self.audit
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
}

/// Compiler turning declarative policy tables into verified L1-flat decision trees.
pub struct DecisionTableCompiler {
    feature_count: usize,
    rules: Vec<DecisionRule>,
    default_decision: SecurityDecisionPod,
    reject_dead_rules: bool,
    reject_conflicts: bool,
}

impl DecisionTableCompiler {
    pub fn new(feature_count: usize, default_decision: SecurityDecisionPod) -> Self {
        Self {
            feature_count,
            rules: Vec::new(),
            default_decision,
            reject_dead_rules: true,
            reject_conflicts: false,
        }
    }

    pub fn reject_dead_rules(mut self, enabled: bool) -> Self {
        self.reject_dead_rules = enabled;
        self
    }

    pub fn reject_conflicts(mut self, enabled: bool) -> Self {
        self.reject_conflicts = enabled;
        self
    }

    pub fn add_rule(mut self, rule: DecisionRule) -> Result<Self, String> {
        if rule.conditions.len() != self.feature_count {
            return Err(format!(
                "rule `{}` has {} conditions, expected {}",
                rule.name,
                rule.conditions.len(),
                self.feature_count
            ));
        }
        for (i, cond) in rule.conditions.iter().enumerate() {
            if !cond.is_valid() {
                return Err(format!(
                    "rule `{}` feature {i} has inverted range [{}..{}]",
                    rule.name, cond.lo, cond.hi
                ));
            }
        }
        if self.rules.len() >= u16::MAX as usize {
            return Err("decision table exceeds 65,535 rules".to_owned());
        }
        self.rules.push(rule);
        Ok(self)
    }

    /// Runs static conflict & shadowed-dead-rule analysis without building the tree.
    pub fn audit(&self) -> TableAuditReport {
        let mut findings = Vec::new();
        for j in 0..self.rules.len() {
            for i in 0..j {
                let a = &self.rules[i];
                let b = &self.rules[j];
                let subsumed = a
                    .conditions
                    .iter()
                    .zip(b.conditions.iter())
                    .all(|(ca, cb)| ca.subsumes(cb));
                if subsumed {
                    findings.push(TableAuditFinding::ShadowedDeadRule {
                        earlier_index: i,
                        earlier_name: a.name.clone(),
                        shadowed_index: j,
                        shadowed_name: b.name.clone(),
                    });
                    continue;
                }
                let overlaps = a
                    .conditions
                    .iter()
                    .zip(b.conditions.iter())
                    .all(|(ca, cb)| ca.overlaps(cb));
                if overlaps && a.decision != b.decision {
                    findings.push(TableAuditFinding::ConflictingRules {
                        rule_a_index: i,
                        rule_a_name: a.name.clone(),
                        rule_b_index: j,
                        rule_b_name: b.name.clone(),
                    });
                }
            }
        }
        TableAuditReport {
            rule_count: self.rules.len(),
            feature_count: self.feature_count,
            findings,
        }
    }

    /// Audits and compiles the decision table into an L1-flat `CompiledDecisionTree`.
    pub fn compile(self) -> Result<CompiledDecisionTree, String> {
        let audit = self.audit();
        if self.reject_dead_rules && audit.has_dead_rules() {
            return Err(format!(
                "decision table rejected: shadowed dead rule(s) detected: {:?}",
                audit.findings
            ));
        }
        if self.reject_conflicts && audit.has_conflicts() {
            return Err(format!(
                "decision table rejected: conflicting rule(s) detected: {:?}",
                audit.findings
            ));
        }
        let mut nodes = Vec::new();
        let mut candidate_indices = Vec::new();
        let all: Vec<u16> = (0..self.rules.len() as u16).collect();
        build_node(
            &self.rules,
            self.feature_count,
            &all,
            0,
            &mut nodes,
            &mut candidate_indices,
        );
        Ok(CompiledDecisionTree {
            feature_count: self.feature_count,
            nodes,
            candidate_indices,
            rules: self.rules,
            default_decision: self.default_decision,
            audit,
        })
    }
}

fn build_node(
    rules: &[DecisionRule],
    feature_count: usize,
    candidates: &[u16],
    depth: usize,
    nodes: &mut Vec<TreeNode>,
    candidate_indices: &mut Vec<u16>,
) -> u32 {
    if candidates.len() <= 2 || depth >= 16 || feature_count == 0 {
        let start = candidate_indices.len() as u32;
        candidate_indices.extend_from_slice(candidates);
        let id = nodes.len() as u32;
        nodes.push(TreeNode::Leaf {
            cand_start: start,
            cand_len: candidates.len() as u16,
        });
        return id;
    }

    // Choose the (feature, threshold) split minimizing max(|left|, |right|) and total duplication.
    let mut best: Option<(usize, i64, Vec<u16>, Vec<u16>, usize)> = None;
    let cur_len = candidates.len();

    for f in 0..feature_count {
        let mut thresholds = Vec::new();
        for &ridx in candidates {
            let c = rules[ridx as usize].conditions[f];
            if c.lo > i64::MIN {
                thresholds.push(c.lo);
            }
            if c.hi < i64::MAX {
                thresholds.push(c.hi.saturating_add(1));
            }
        }
        thresholds.sort_unstable();
        thresholds.dedup();

        for thresh in thresholds {
            let mut left = Vec::new();
            let mut right = Vec::new();
            for &ridx in candidates {
                let c = rules[ridx as usize].conditions[f];
                if c.lo < thresh {
                    left.push(ridx);
                }
                if c.hi >= thresh {
                    right.push(ridx);
                }
            }
            let worst = left.len().max(right.len());
            if worst >= cur_len {
                continue; // split made no progress
            }
            let score = worst * 4 + (left.len() + right.len());
            if best.as_ref().is_none_or(|b| score < b.4) {
                best = Some((f, thresh, left, right, score));
            }
        }
    }

    let Some((best_f, best_t, left_cands, right_cands, _)) = best else {
        let start = candidate_indices.len() as u32;
        candidate_indices.extend_from_slice(candidates);
        let id = nodes.len() as u32;
        nodes.push(TreeNode::Leaf {
            cand_start: start,
            cand_len: candidates.len() as u16,
        });
        return id;
    };

    let id = nodes.len() as u32;
    nodes.push(TreeNode::Leaf {
        cand_start: 0,
        cand_len: 0,
    });
    let left_id = build_node(
        rules,
        feature_count,
        &left_cands,
        depth + 1,
        nodes,
        candidate_indices,
    );
    let right_id = build_node(
        rules,
        feature_count,
        &right_cands,
        depth + 1,
        nodes,
        candidate_indices,
    );
    nodes[id as usize] = TreeNode::Split {
        feature_idx: best_f as u16,
        threshold: best_t,
        left: left_id,
        right: right_id,
    };
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decision_table_catches_shadowed_dead_rules_and_conflicts() {
        let compiler = DecisionTableCompiler::new(2, SecurityDecisionPod::allow(0))
            .reject_dead_rules(true)
            .add_rule(DecisionRule {
                name: "broad_deny".into(),
                conditions: vec![FeatureRange::at_least(500), FeatureRange::ANY],
                decision: SecurityDecisionPod::deny(10, 9000, SecurityDecisionPod::FLAG_HARD_DLP),
            })
            .unwrap()
            .add_rule(DecisionRule {
                name: "dead_specific".into(),
                conditions: vec![FeatureRange::between(600, 700), FeatureRange::exact(1)],
                decision: SecurityDecisionPod::escalate_gray_zone(20, 6000, 0),
            })
            .unwrap();

        let report = compiler.audit();
        assert!(report.has_dead_rules());
        assert!(compiler.compile().is_err());
    }

    #[test]
    fn compiled_decision_tree_matches_linear_oracle_and_pod_roundtrip() {
        let mut compiler = DecisionTableCompiler::new(3, SecurityDecisionPod::allow(0))
            .reject_dead_rules(true)
            .reject_conflicts(true);
        // Features: [risk_bp, has_dlp_flag, is_external_url]
        compiler = compiler
            .add_rule(DecisionRule {
                name: "hard_dlp_block".into(),
                conditions: vec![FeatureRange::ANY, FeatureRange::exact(1), FeatureRange::ANY],
                decision: SecurityDecisionPod::deny(100, 10000, SecurityDecisionPod::FLAG_HARD_DLP),
            })
            .unwrap()
            .add_rule(DecisionRule {
                name: "high_risk_block".into(),
                conditions: vec![
                    FeatureRange::at_least(8000),
                    FeatureRange::exact(0),
                    FeatureRange::ANY,
                ],
                decision: SecurityDecisionPod::deny(101, 9000, 0),
            })
            .unwrap()
            .add_rule(DecisionRule {
                name: "gray_zone_semantic_escalate".into(),
                conditions: vec![
                    FeatureRange::between(4000, 7999),
                    FeatureRange::exact(0),
                    FeatureRange::ANY,
                ],
                decision: SecurityDecisionPod::escalate_gray_zone(200, 6000, 0),
            })
            .unwrap()
            .add_rule(DecisionRule {
                name: "external_ssrf_escalate".into(),
                conditions: vec![
                    FeatureRange::at_most(3999),
                    FeatureRange::exact(0),
                    FeatureRange::exact(1),
                ],
                decision: SecurityDecisionPod::escalate_gray_zone(
                    201,
                    3500,
                    SecurityDecisionPod::FLAG_NET_SSRF,
                ),
            })
            .unwrap();

        let tree = compiler.compile().expect("clean disjoint policy table");
        assert!(!tree.audit_report().has_dead_rules());
        assert!(!tree.audit_report().has_conflicts());

        for risk in [0, 1500, 3999, 4000, 6500, 7999, 8000, 9999] {
            for dlp in [0, 1] {
                for ext in [0, 1] {
                    let f = [risk, dlp, ext];
                    let fast = tree.evaluate(&f);
                    let oracle = tree.evaluate_linear_oracle(&f);
                    assert_eq!(fast, oracle, "mismatch at features {f:?}");
                    let bytes = fast.to_le_bytes();
                    assert_eq!(SecurityDecisionPod::from_le_bytes(&bytes).unwrap(), fast);
                }
            }
        }
    }
}
