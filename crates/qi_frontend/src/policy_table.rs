//! First-class `policy table` static audit (`QI4801`–`QI4803`) and balanced
//! `O(log R)` BSP decision-tree lowering (`#![forbid(unsafe_code)]`).
//!
//! Runs right after `consts::lower_units` so compile-time `const` thresholds
//! inside `when` predicates are already folded to exact `i64` bounds.
//!
//! Compile-time guarantees:
//! - `QI4801`: Invalid table shape (non-`Int` parameter, unknown parameter,
//!   non-constant predicate bound, or empty/contradictory interval `lo > hi`).
//! - `QI4802`: Shadowed / dead rule — proved completely subsumed by earlier
//!   rules (checks both single-rule dominance and exact multi-rule box union!).
//! - `QI4803`: Missing required `default => <expr>` arm (ensures 100% total
//!   deterministic decision coverage).
//!
//! Lowering emits a regular `FnDecl` containing nested `if param < split`
//! branches, inheriting full type checking, VM metering, `qi_wasm`, `qi bindgen`,
//! and unboxed register-native x86-64 / AArch64 Frame JIT automatically.

use std::collections::HashMap;

use lyi_diagnostics::Span;

use super::*;

const MAX_POLICY_DIMS: usize = 16;
const MAX_POLICY_RULES: usize = 512;
const MAX_BSP_DEPTH: usize = 24;
const MAX_SUBTRACT_FRAGMENTS: usize = 4_096;

#[derive(Debug, Clone)]
struct CompiledRule {
    bounds: Vec<(i64, i64)>,
    result: Expr,
    span: Span,
}

pub(super) fn lower_units(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Option<Vec<SourceUnit>>, SemanticError> {
    if units.iter().all(|u| u.policy_tables.is_empty()) {
        return Ok(None);
    }

    let mut cloned = units.to_vec();
    for unit in &mut cloned {
        let tables = std::mem::take(&mut unit.policy_tables);
        for table in tables {
            observe_semantic(observe, table.span)?;
            let lowered_fn = lower_policy_table(table, observe)?;
            unit.functions.push(lowered_fn);
        }
    }
    Ok(Some(cloned))
}

fn eval_const_int_bound(expr: &Expr) -> Result<i64, SemanticError> {
    match &expr.kind {
        ExprKind::Int(v) => Ok(*v),
        ExprKind::Unary {
            op: UnOp::Neg,
            expr: inner,
        } => {
            let v = eval_const_int_bound(inner)?;
            v.checked_neg().ok_or_else(|| {
                semantic(
                    "QI4801",
                    "policy table integer bound overflow",
                    expr.span,
                )
            })
        }
        ExprKind::Binary { op, left, right } => {
            let a = eval_const_int_bound(left)?;
            let b = eval_const_int_bound(right)?;
            match op {
                BinOp::Add => a.checked_add(b),
                BinOp::Sub => a.checked_sub(b),
                BinOp::Mul => a.checked_mul(b),
                BinOp::Div if b != 0 => a.checked_div(b),
                _ => None,
            }
            .ok_or_else(|| {
                semantic(
                    "QI4801",
                    "policy table predicate bound must be a valid constant `Int` expression",
                    expr.span,
                )
            })
        }
        _ => Err(semantic(
            "QI4801",
            "policy table predicate bound must be a compile-time `Int` constant",
            expr.span,
        )),
    }
}

fn lower_policy_table(
    table: PolicyTableDecl,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<FnDecl, SemanticError> {
    if table.params.is_empty() || table.params.len() > MAX_POLICY_DIMS {
        return Err(semantic(
            "QI4801",
            format!(
                "policy table `{}` must declare between 1 and {MAX_POLICY_DIMS} `Int` parameters",
                table.name
            ),
            table.span,
        ));
    }
    if table.rules.len() > MAX_POLICY_RULES {
        return Err(semantic(
            "QI4801",
            format!(
                "policy table `{}` exceeds maximum of {MAX_POLICY_RULES} rules",
                table.name
            ),
            table.span,
        ));
    }
    let Some((default_expr, _default_span)) = table.default_result else {
        return Err(semantic(
            "QI4803",
            format!(
                "policy table `{}` requires a `default => <expr>` fallback arm for total deterministic coverage",
                table.name
            ),
            table.span,
        ));
    };

    let mut param_index: HashMap<&str, usize> = HashMap::with_capacity(table.params.len());
    for (idx, p) in table.params.iter().enumerate() {
        if p.ty != TypeName::Int {
            return Err(semantic(
                "QI4801",
                format!(
                    "policy table `{}` parameter `{}` must have type `Int`",
                    table.name, p.name
                ),
                p.span,
            ));
        }
        if param_index.insert(p.name.as_str(), idx).is_some() {
            return Err(semantic(
                "QI4801",
                format!(
                    "duplicate parameter `{}` in policy table `{}`",
                    p.name, table.name
                ),
                p.span,
            ));
        }
    }

    let dims = table.params.len();
    let mut compiled: Vec<CompiledRule> = Vec::with_capacity(table.rules.len());

    // 1. Parse intervals and check QI4801 (impossible/empty rules) & QI4802 (dead/shadowed rules).
    for (rule_idx, rule) in table.rules.into_iter().enumerate() {
        observe_semantic(observe, rule.span)?;
        let mut bounds = vec![(i64::MIN, i64::MAX); dims];
        for pred in &rule.predicates {
            let Some(&d) = param_index.get(pred.param.as_str()) else {
                return Err(semantic(
                    "QI4801",
                    format!(
                        "unknown parameter `{}` in policy table `{}` rule #{}",
                        pred.param, table.name, rule_idx
                    ),
                    pred.param_span,
                ));
            };
            let v = eval_const_int_bound(&pred.rhs)?;
            let (p_lo, p_hi) = match pred.op {
                PolicyPredOp::Eq => (v, v),
                PolicyPredOp::Ge => (v, i64::MAX),
                PolicyPredOp::Gt => {
                    if v == i64::MAX {
                        (1, 0) // empty
                    } else {
                        (v + 1, i64::MAX)
                    }
                }
                PolicyPredOp::Le => (i64::MIN, v),
                PolicyPredOp::Lt => {
                    if v == i64::MIN {
                        (1, 0) // empty
                    } else {
                        (i64::MIN, v - 1)
                    }
                }
                PolicyPredOp::InRange => {
                    let hi_excl = eval_const_int_bound(pred.rhs_end.as_ref().ok_or_else(|| {
                        semantic("QI4801", "missing upper bound in `in lo..hi`", pred.span)
                    })?)?;
                    if hi_excl <= v {
                        (1, 0) // empty half-open interval
                    } else {
                        (v, hi_excl - 1)
                    }
                }
            };
            let cur = &mut bounds[d];
            cur.0 = cur.0.max(p_lo);
            cur.1 = cur.1.min(p_hi);
        }

        if bounds.iter().any(|&(lo, hi)| lo > hi) {
            return Err(semantic(
                "QI4801",
                format!(
                    "policy table `{}` rule #{} has an empty/contradictory predicate interval",
                    table.name, rule_idx
                ),
                rule.span,
            ));
        }

        // Exact dead/shadowed rule audit (QI4802):
        // Check single-rule subsumption first, then exact multi-rule union coverage via box subtraction.
        if let Some(shadow_by) = compiled
            .iter()
            .position(|earlier| box_covers(&earlier.bounds, &bounds))
        {
            return Err(semantic(
                "QI4802",
                format!(
                    "dead/shadowed rule #{} in policy table `{}` is completely subsumed by earlier rule #{}",
                    rule_idx, table.name, shadow_by
                ),
                rule.span,
            ));
        }
        if is_box_covered_by_union(&bounds, &compiled) {
            return Err(semantic(
                "QI4802",
                format!(
                    "dead/shadowed rule #{} in policy table `{}` is completely covered by the union of earlier rules",
                    rule_idx, table.name
                ),
                rule.span,
            ));
        }

        compiled.push(CompiledRule {
            bounds,
            result: rule.result,
            span: rule.span,
        });
    }

    // 2. Compile into an O(log R) balanced BSP decision tree function body.
    let active: Vec<usize> = (0..compiled.len()).collect();
    let domain = vec![(i64::MIN, i64::MAX); dims];
    let body_block = build_bsp_block(
        &table.params,
        &compiled,
        &default_expr,
        &active,
        &domain,
        0,
        table.span,
        observe,
    )?;

    Ok(FnDecl {
        name: table.name,
        name_span: table.name_span,
        type_params: Vec::new(),
        span: table.span,
        params: table.params,
        declared_return: Some(table.return_type),
        body: body_block,
        is_private: table.is_private,
    })
}

fn box_covers(outer: &[(i64, i64)], inner: &[(i64, i64)]) -> bool {
    outer
        .iter()
        .zip(inner.iter())
        .all(|(&(olo, ohi), &(ilo, ihi))| olo <= ilo && ohi >= ihi)
}

fn boxes_overlap(a: &[(i64, i64)], b: &[(i64, i64)]) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(&(alo, ahi), &(blo, bhi))| alo <= bhi && blo <= ahi)
}

/// Exact geometric box subtraction: returns `true` iff `target` is 100% covered
/// by the union of `earlier` rule boxes (within bounded fragment budget).
fn is_box_covered_by_union(target: &[(i64, i64)], earlier: &[CompiledRule]) -> bool {
    let overlapping: Vec<&[(i64, i64)]> = earlier
        .iter()
        .map(|r| r.bounds.as_slice())
        .filter(|b| boxes_overlap(target, b))
        .collect();
    if overlapping.is_empty() {
        return false;
    }

    let mut remaining: Vec<Vec<(i64, i64)>> = vec![target.to_vec()];
    for cov in overlapping {
        let mut next_rem = Vec::with_capacity(remaining.len());
        for frag in remaining {
            if !boxes_overlap(&frag, cov) {
                next_rem.push(frag);
                continue;
            }
            if box_covers(cov, &frag) {
                continue; // completely covered!
            }
            // Subtract `cov` from `frag` axis-by-axis into disjoint leftover slabs.
            let mut cur = frag;
            for d in 0..cur.len() {
                let (flo, fhi) = cur[d];
                let (clo, chi) = cov[d];
                if clo > flo {
                    let mut left = cur.clone();
                    left[d] = (flo, clo - 1);
                    next_rem.push(left);
                    cur[d].0 = clo;
                }
                if chi < fhi {
                    let mut right = cur.clone();
                    right[d] = (chi + 1, fhi);
                    next_rem.push(right);
                    cur[d].1 = chi;
                }
                if next_rem.len() > MAX_SUBTRACT_FRAGMENTS {
                    // Conservative bail-out: never emit false positive QI4802.
                    return false;
                }
            }
        }
        remaining = next_rem;
        if remaining.is_empty() {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn build_bsp_block(
    params: &[Param],
    rules: &[CompiledRule],
    default_expr: &Expr,
    active: &[usize],
    domain: &[(i64, i64)],
    depth: usize,
    fallback_span: Span,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Block, SemanticError> {
    observe_semantic(observe, fallback_span)?;

    // Filter active rules overlapping current domain box.
    let live: Vec<usize> = active
        .iter()
        .copied()
        .filter(|&idx| boxes_overlap(&rules[idx].bounds, domain))
        .collect();

    if live.is_empty() {
        return Ok(Block {
            span: default_expr.span,
            stmts: vec![Stmt::Return {
                span: default_expr.span,
                value: Some(default_expr.clone()),
            }],
        });
    }

    // Highest-priority rule dominates the whole domain -> immediate leaf return!
    let top = &rules[live[0]];
    if box_covers(&top.bounds, domain) {
        return Ok(Block {
            span: top.span,
            stmts: vec![Stmt::Return {
                span: top.span,
                value: Some(top.result.clone()),
            }],
        });
    }

    // Small leaf or depth limit -> clean linear checks for the few surviving rules.
    if depth >= MAX_BSP_DEPTH || live.len() <= 2 {
        return build_linear_leaf(params, rules, default_expr, &live, domain);
    }

    // Choose axis-aligned split `(best_dim, best_split)` such that `param < best_split`
    // partitions `live` into `[dom_lo, split - 1]` and `[split, dom_hi]` minimizing worst branch.
    let mut best: Option<(usize, i64, usize, usize)> = None;
    for d in 0..params.len() {
        let (dlo, dhi) = domain[d];
        if dlo >= dhi {
            continue;
        }
        let mut candidates: Vec<i64> = Vec::with_capacity(live.len() * 2);
        for &r_idx in &live {
            let (rlo, rhi) = rules[r_idx].bounds[d];
            if rlo > dlo && rlo <= dhi {
                candidates.push(rlo);
            }
            if rhi >= dlo && rhi < dhi {
                candidates.push(rhi + 1);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        // Evaluate up to 16 evenly spaced candidate splits per axis to stay fast & balanced.
        let step = (candidates.len() / 16).max(1);
        for &split in candidates.iter().step_by(step) {
            let mut left_n = 0usize;
            let mut right_n = 0usize;
            for &r_idx in &live {
                let (rlo, rhi) = rules[r_idx].bounds[d];
                if rlo <= split - 1 {
                    left_n += 1;
                }
                if rhi >= split {
                    right_n += 1;
                }
            }
            if left_n == live.len() && right_n == live.len() {
                continue; // split doesn't simplify either side
            }
            let worst = left_n.max(right_n);
            let total = left_n + right_n;
            let better = match best {
                None => true,
                Some((_, _, bw, bt)) => worst < bw || (worst == bw && total < bt),
            };
            if better {
                best = Some((d, split, worst, total));
            }
        }
    }

    let Some((dim, split, _, _)) = best else {
        return build_linear_leaf(params, rules, default_expr, &live, domain);
    };

    let mut left_domain = domain.to_vec();
    left_domain[dim].1 = split - 1;
    let mut right_domain = domain.to_vec();
    right_domain[dim].0 = split;

    let then_block = build_bsp_block(
        params,
        rules,
        default_expr,
        &live,
        &left_domain,
        depth + 1,
        fallback_span,
        observe,
    )?;
    let else_block = build_bsp_block(
        params,
        rules,
        default_expr,
        &live,
        &right_domain,
        depth + 1,
        fallback_span,
        observe,
    )?;

    let p = &params[dim];
    let cond = Expr {
        span: p.span,
        kind: ExprKind::Binary {
            op: BinOp::Lt,
            left: Box::new(Expr {
                span: p.span,
                kind: ExprKind::Ident(p.name.clone()),
            }),
            right: Box::new(Expr {
                span: p.span,
                kind: ExprKind::Int(split),
            }),
        },
    };
    Ok(Block {
        span: fallback_span,
        stmts: vec![Stmt::If {
            span: fallback_span,
            cond,
            then_block,
            else_block: Some(else_block),
        }],
    })
}

fn build_linear_leaf(
    params: &[Param],
    rules: &[CompiledRule],
    default_expr: &Expr,
    live: &[usize],
    domain: &[(i64, i64)],
) -> Result<Block, SemanticError> {
    let mut stmts = Vec::with_capacity(live.len() + 1);
    for &r_idx in live {
        let rule = &rules[r_idx];
        let mut cond: Option<Expr> = None;
        for (d, &(rlo, rhi)) in rule.bounds.iter().enumerate() {
            let (dlo, dhi) = domain[d];
            let p = &params[d];
            if rlo == rhi && (dlo < rlo || dhi > rhi) {
                let eq_expr = Expr {
                    span: rule.span,
                    kind: ExprKind::Binary {
                        op: BinOp::Eq,
                        left: Box::new(Expr {
                            span: p.span,
                            kind: ExprKind::Ident(p.name.clone()),
                        }),
                        right: Box::new(Expr {
                            span: rule.span,
                            kind: ExprKind::Int(rlo),
                        }),
                    },
                };
                cond = Some(and_expr(cond, eq_expr, rule.span));
            } else {
                if rlo > dlo {
                    let ge_expr = Expr {
                        span: rule.span,
                        kind: ExprKind::Binary {
                            op: BinOp::Ge,
                            left: Box::new(Expr {
                                span: p.span,
                                kind: ExprKind::Ident(p.name.clone()),
                            }),
                            right: Box::new(Expr {
                                span: rule.span,
                                kind: ExprKind::Int(rlo),
                            }),
                        },
                    };
                    cond = Some(and_expr(cond, ge_expr, rule.span));
                }
                if rhi < dhi {
                    let le_expr = Expr {
                        span: rule.span,
                        kind: ExprKind::Binary {
                            op: BinOp::Le,
                            left: Box::new(Expr {
                                span: p.span,
                                kind: ExprKind::Ident(p.name.clone()),
                            }),
                            right: Box::new(Expr {
                                span: rule.span,
                                kind: ExprKind::Int(rhi),
                            }),
                        },
                    };
                    cond = Some(and_expr(cond, le_expr, rule.span));
                }
            }
        }
        match cond {
            None => {
                stmts.push(Stmt::Return {
                    span: rule.span,
                    value: Some(rule.result.clone()),
                });
                return Ok(Block {
                    span: rule.span,
                    stmts,
                });
            }
            Some(c) => {
                stmts.push(Stmt::If {
                    span: rule.span,
                    cond: c,
                    then_block: Block {
                        span: rule.span,
                        stmts: vec![Stmt::Return {
                            span: rule.span,
                            value: Some(rule.result.clone()),
                        }],
                    },
                    else_block: None,
                });
            }
        }
    }
    stmts.push(Stmt::Return {
        span: default_expr.span,
        value: Some(default_expr.clone()),
    });
    Ok(Block {
        span: default_expr.span,
        stmts,
    })
}

fn and_expr(acc: Option<Expr>, rhs: Expr, span: Span) -> Expr {
    match acc {
        None => rhs,
        Some(lhs) => Expr {
            span,
            kind: ExprKind::Binary {
                op: BinOp::And,
                left: Box::new(lhs),
                right: Box::new(rhs),
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use lyi_diagnostics::SourceMap;
    use crate::{analyze, QiSourceFile};

    fn compile_src(src: &str) -> Result<lyi_hir::TypedProgram, Vec<lyi_diagnostics::Diagnostic>> {
        let mut map = SourceMap::new();
        let id = map.add_source("src/main.qi".to_owned(), src.to_owned());
        analyze(
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: src.to_owned(),
            }],
            &[id],
        )
    }

    #[test]
    fn policy_table_compiles_with_const_bounds_ranges_and_frame_return() {
        let ok = compile_src(
            r#"
const HIGH_SCORE: Int = 900

@layout(c, size = 16)
struct RiskOut {
    code: Int
    ver: Int
}

pub policy table evaluate_risk(score: Int, tier: Int, amount: Int) -> RiskOut {
    when score >= HIGH_SCORE => RiskOut(code: 2, ver: 1)
    when score >= 700, tier == 2, amount > 10000 => RiskOut(code: 2, ver: 2)
    when score in 500..700, tier >= 1 => RiskOut(code: 1, ver: 3)
    when score >= 400, amount in 5000..20000 => RiskOut(code: 1, ver: 4)
    default => RiskOut(code: 0, ver: 0)
}

fun main() {
    let r = evaluate_risk(950, 0, 10)
    assert(r.code == 2)
}
"#,
        );
        assert!(ok.is_ok(), "policy table compile failed: {:?}", ok.err());
    }

    #[test]
    fn policy_table_static_audit_catches_empty_shadowed_union_and_missing_default() {
        // QI4801: empty/contradictory interval
        let empty = compile_src(
            r#"
policy table bad_empty(x: Int) -> Int {
    when x >= 100, x <= 50 => 1
    default => 0
}
fun main() {}
"#,
        );
        assert!(empty.unwrap_err().iter().any(|d| d.code() == "QI4801"));

        // QI4802: direct single-rule shadowing
        let dead_single = compile_src(
            r#"
policy table bad_shadow(x: Int, y: Int) -> Int {
    when x >= 100 => 2
    when x >= 200, y == 1 => 1
    default => 0
}
fun main() {}
"#,
        );
        assert!(dead_single.unwrap_err().iter().any(|d| d.code() == "QI4802"));

        // QI4802: multi-rule union shadowing (x < 50 U x >= 50 covers all x!)
        let dead_union = compile_src(
            r#"
policy table bad_union(x: Int) -> Int {
    when x < 50 => 1
    when x >= 50 => 2
    when x in 10..90 => 3
    default => 0
}
fun main() {}
"#,
        );
        assert!(dead_union.unwrap_err().iter().any(|d| d.code() == "QI4802"));

        // QI4803: missing default arm
        let no_def = compile_src(
            r#"
policy table bad_no_default(x: Int) -> Int {
    when x > 0 => 1
}
fun main() {}
"#,
        );
        assert!(no_def.unwrap_err().iter().any(|d| d.code() == "QI4803"));

        // `&&` conjunction separator inside `when` predicates parses and lowers cleanly.
        let and_sep = compile_src(
            r#"
const LO: Int = 10
const HI: Int = 50
pub policy table and_table(x: Int, y: Int) -> Int {
    when x >= LO && x <= HI && y > 0 && y < 100 => 7
    default => 0
}
fun main() {
    assert(and_table(20, 5) == 7)
}
"#,
        );
        assert!(and_sep.is_ok(), "&& separator policy table failed: {:?}", and_sep.err());
    }
}
