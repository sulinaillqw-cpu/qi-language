//! Compiler-level Auto-AC Fusion (`#![forbid(unsafe_code)]`).
//!
//! Automatically detects `||`-chains containing `>= 4` literal substring checks
//! (`s.contains("...")` or `string_contains(s, "...")`) against the same pure
//! `String` target expression and fuses each contiguous run into a single
//! linear-time Byte-Class Compressed DFA Aho-Corasick call (`pattern_exec_native`
//! mode `10`), eliminating both `N - 1` nested short-circuit helper calls and
//! `N - 1` redundant linear rescans of the haystack with zero user code changes.

use std::collections::HashSet;

use lyi_diagnostics::Span;
use lyi_hir::{CallTarget, StdlibFunction, Type, TypedBlock, TypedExpr, TypedStmt};

use super::*;

const AUTO_AC_MIN_LITERALS: usize = 4;
const AUTO_AC_MAX_PACKED_BYTES: usize = 32_768;
const AC_SEP: char = '\x1F';

/// Pure side-effect-free path of a target expression (`ident` or `ident.f1.f2...`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct PurePath {
    root: String,
    fields: Vec<String>,
}

enum ContainsMatch<'a> {
    Literal {
        path: PurePath,
        target_expr: Expr,
        literal: &'a str,
        span: Span,
    },
    Other,
}

fn extract_pure_path(expr: &Expr) -> Option<PurePath> {
    let mut fields = Vec::new();
    let mut cur = expr;
    while let ExprKind::FieldRead { value, field, .. } = &cur.kind {
        fields.push(field.clone());
        cur = value;
    }
    if let ExprKind::Ident(root) = &cur.kind {
        fields.reverse();
        Some(PurePath {
            root: root.clone(),
            fields,
        })
    } else {
        None
    }
}

fn match_contains_literal<'a>(expr: &'a Expr) -> ContainsMatch<'a> {
    match &expr.kind {
        // `string_contains(target, "lit")`
        ExprKind::Call { callee, args, .. } if callee == "string_contains" && args.len() == 2 => {
            if let ExprKind::Str(lit) = &args[1].kind {
                if let Some(path) = extract_pure_path(&args[0]) {
                    return ContainsMatch::Literal {
                        path,
                        target_expr: args[0].clone(),
                        literal: lit.as_str(),
                        span: expr.span,
                    };
                }
            }
        }
        // `s.contains("lit")` parsed as dotted Call callee `"s.contains"` (or `"a.b.contains"`)
        ExprKind::Call {
            callee,
            callee_span,
            args,
        } if args.len() == 1 => {
            if let Some(recv_dotted) = callee.strip_suffix(".contains") {
                if let ExprKind::Str(lit) = &args[0].kind {
                    let mut parts = recv_dotted.split('.');
                    if let Some(root) = parts.next() {
                        let fields: Vec<String> = parts.map(str::to_owned).collect();
                        let mut target_expr = Expr {
                            span: *callee_span,
                            kind: ExprKind::Ident(root.to_owned()),
                        };
                        for field in &fields {
                            target_expr = Expr {
                                span: *callee_span,
                                kind: ExprKind::FieldRead {
                                    value: Box::new(target_expr),
                                    field: field.clone(),
                                    field_span: *callee_span,
                                },
                            };
                        }
                        return ContainsMatch::Literal {
                            path: PurePath {
                                root: root.to_owned(),
                                fields,
                            },
                            target_expr,
                            literal: lit.as_str(),
                            span: expr.span,
                        };
                    }
                }
            }
        }
        // `target.contains("lit")` parsed as `Invoke { callee: FieldRead { value, field: "contains" }, args: [Str] }`
        ExprKind::Invoke { callee, args } if args.len() == 1 => {
            if let ExprKind::FieldRead { value, field, .. } = &callee.kind {
                if field == "contains" {
                    if let ExprKind::Str(lit) = &args[0].kind {
                        if let Some(path) = extract_pure_path(value) {
                            return ContainsMatch::Literal {
                                path,
                                target_expr: (**value).clone(),
                                literal: lit.as_str(),
                                span: expr.span,
                            };
                        }
                    }
                }
            }
        }
        _ => {}
    }
    ContainsMatch::Other
}

fn flatten_or_chain<'a>(expr: &'a Expr, out: &mut Vec<&'a Expr>, depth: usize) {
    if depth >= 128 {
        out.push(expr);
        return;
    }
    if let ExprKind::Binary {
        op: BinOp::Or,
        left,
        right,
    } = &expr.kind
    {
        flatten_or_chain(left, out, depth + 1);
        flatten_or_chain(right, out, depth + 1);
    } else {
        out.push(expr);
    }
}

fn is_valid_ac_literal(s: &str) -> bool {
    !s.is_empty() && !s.contains(AC_SEP)
}

impl Analyzer<'_, '_> {
    /// Attempts to fuse any maximal contiguous run of `>= 4` literal `contains`
    /// checks on the same pure `String` target inside an `||`-chain into a single
    /// linear-time Byte-Class AC DFA call (`pattern_exec_native(..., 10) == "1"`).
    ///
    /// Returns `Ok(None)` when no eligible run exists so normal short-circuit
    /// typing runs unchanged.
    pub(super) fn try_fuse_or_contains_chain(
        &mut self,
        context: &mut FnContext,
        left: &Expr,
        right: &Expr,
        whole_span: Span,
    ) -> Result<Option<TypedExpr>, SemanticError> {
        let mut terms: Vec<&Expr> = Vec::new();
        flatten_or_chain(left, &mut terms, 0);
        flatten_or_chain(right, &mut terms, 0);
        if terms.len() < AUTO_AC_MIN_LITERALS {
            return Ok(None);
        }

        let matched: Vec<ContainsMatch<'_>> =
            terms.iter().map(|e| match_contains_literal(e)).collect();

        // Quick scan: check if any contiguous run of >= 4 valid literals exists on the same path.
        let mut has_candidate_run = false;
        let mut i = 0usize;
        while i < matched.len() {
            if let ContainsMatch::Literal { path, literal, .. } = &matched[i] {
                if is_valid_ac_literal(literal) {
                    let mut j = i + 1;
                    let mut seen: HashSet<&str> = HashSet::new();
                    seen.insert(*literal);
                    while j < matched.len() {
                        if let ContainsMatch::Literal {
                            path: p2,
                            literal: l2,
                            ..
                        } = &matched[j]
                        {
                            if p2 == path && is_valid_ac_literal(l2) {
                                seen.insert(*l2);
                                j += 1;
                                continue;
                            }
                        }
                        break;
                    }
                    if seen.len() >= AUTO_AC_MIN_LITERALS {
                        has_candidate_run = true;
                        break;
                    }
                    i = j;
                    continue;
                }
            }
            i += 1;
        }
        if !has_candidate_run {
            return Ok(None);
        }

        // Build fused term sequence (each element is either a fused AC `TypedExpr`
        // or an untouched original `&Expr`), preserving exact left-to-right short-circuit order.
        enum Segment<'a> {
            Fused(TypedExpr),
            Raw(&'a Expr),
        }

        let mut segments: Vec<Segment<'_>> = Vec::new();
        let mut fused_any = false;
        let mut idx = 0usize;
        while idx < matched.len() {
            if let ContainsMatch::Literal {
                path,
                target_expr,
                literal,
                span: first_span,
            } = &matched[idx]
            {
                if is_valid_ac_literal(literal) {
                    let mut end = idx + 1;
                    let mut unique: Vec<&str> = vec![*literal];
                    let mut seen: HashSet<&str> = HashSet::new();
                    seen.insert(*literal);
                    let mut total_bytes = literal.len();
                    let mut last_span = *first_span;

                    while end < matched.len() {
                        if let ContainsMatch::Literal {
                            path: p2,
                            literal: l2,
                            span: sp2,
                            ..
                        } = &matched[end]
                        {
                            if p2 == path && is_valid_ac_literal(l2) {
                                let added = if seen.contains(*l2) { 0 } else { l2.len() + 1 };
                                if total_bytes + added <= AUTO_AC_MAX_PACKED_BYTES {
                                    if seen.insert(*l2) {
                                        unique.push(*l2);
                                        total_bytes += added;
                                    }
                                    last_span = *sp2;
                                    end += 1;
                                    continue;
                                }
                            }
                        }
                        break;
                    }

                    if unique.len() >= AUTO_AC_MIN_LITERALS {
                        // Type-check target once: only fuse if target is `Type::String` or `Type::BytesView`!
                        // (Never accidentally fuse `Map<String, V>.contains(...)` or custom impl methods.)
                        let pending_mark = context.pending_stmts.len();
                        let typed_target_res = self.type_expr(context, target_expr);
                        let target_hoisted = context.pending_stmts.len() != pending_mark;
                        if let Ok(typed_target) = typed_target_res {
                            if matches!(typed_target.ty, Type::String | Type::BytesView)
                                && !target_hoisted
                            {
                                let run_span = first_span.cover(last_span).unwrap_or(whole_span);
                                // Shared v17 (RFC-QI-01): compile Byte-Class Compressed DFA ONCE at
                                // compile time into `.rodata_tbl` and emit `ScanRodataAc { table_id }`!
                                // When `--artifact-version 16` (`emit_rodata_ac == false`) is requested
                                // on a `String` target, fall through cleanly to v16 `PatternExecNative`.
                                let try_v17_rodata =
                                    self.emit_rodata_ac || typed_target.ty == Type::BytesView;
                                if try_v17_rodata {
                                    if let Ok(table_id) =
                                        self.intern_rodata_ac_table(&unique, run_span)
                                    {
                                        let is_hit = TypedExpr::scan_rodata_ac(
                                            run_span,
                                            table_id,
                                            typed_target,
                                        );
                                        segments.push(Segment::Fused(is_hit));
                                        fused_any = true;
                                        idx = end;
                                        continue;
                                    }
                                }
                                if typed_target.ty == Type::String {
                                    // v16-compatible Auto-AC (`PatternExecNative` mode 10, 4-section `.lybc v16`)
                                    let packed = unique.join("\x1F");
                                    let ac_call = TypedExpr::call_with_type(
                                        run_span,
                                        Type::String,
                                        CallTarget::Stdlib(StdlibFunction::PatternExecNative),
                                        vec![
                                            TypedExpr::string(run_span, packed),
                                            typed_target,
                                            TypedExpr::integer(run_span, 10),
                                        ],
                                    );
                                    let is_hit = TypedExpr::call_with_type(
                                        run_span,
                                        Type::Bool,
                                        CallTarget::Stdlib(StdlibFunction::StringEquals),
                                        vec![ac_call, TypedExpr::string(run_span, "1".to_owned())],
                                    );
                                    segments.push(Segment::Fused(is_hit));
                                    fused_any = true;
                                    idx = end;
                                    continue;
                                }
                            }
                        }
                        // Roll back any pending statements if target wasn't a plain String/BytesView.
                        context.pending_stmts.truncate(pending_mark);
                    }
                }
            }
            segments.push(Segment::Raw(terms[idx]));
            idx += 1;
        }

        if !fused_any {
            return Ok(None);
        }

        // Fold segments left-to-right preserving exact Qi short-circuit `||` semantics.
        let mut iter = segments.into_iter();
        let first = match iter.next().expect("non-empty segments") {
            Segment::Fused(expr) => expr,
            Segment::Raw(expr) => self.type_expr(context, expr)?,
        };
        if first.ty != Type::Bool {
            return Err(semantic(
                "QI4201",
                "logical operators require two Bool operands",
                whole_span,
            ));
        }

        let mut acc = first;
        for seg in iter {
            let right_pending_start = context.pending_stmts.len();
            let rhs = match seg {
                Segment::Fused(expr) => expr,
                Segment::Raw(expr) => self.type_expr(context, expr)?,
            };
            let right_hoisted: Vec<TypedStmt> =
                context.pending_stmts.drain(right_pending_start..).collect();
            if rhs.ty != Type::Bool {
                return Err(semantic(
                    "QI4201",
                    "logical operators require two Bool operands",
                    whole_span,
                ));
            }
            let step_span = acc.span.cover(rhs.span).unwrap_or(whole_span);
            if right_hoisted.is_empty() && !typed_expr_contains_try(&rhs) {
                acc = self.short_circuit_call(context.module, step_span, BinOp::Or, acc, rhs)?;
            } else {
                let res_id = LocalId::new(context.next_local);
                context.next_local += 1;
                context.locals.push(TypedLocal::new(
                    res_id,
                    format!("$logic${}", res_id.raw()),
                    step_span,
                    Type::Bool,
                ));
                context.pending_stmts.push(TypedStmt::let_binding(
                    step_span,
                    res_id,
                    TypedExpr::boolean(step_span, true),
                ));
                let mut branch_stmts = right_hoisted;
                branch_stmts.push(TypedStmt::let_binding(step_span, res_id, rhs));
                let cond = self.comparison_helper_call(
                    context.module,
                    step_span,
                    ComparisonHelper::Not,
                    vec![acc],
                )?;
                context.pending_stmts.push(TypedStmt::conditional(
                    step_span,
                    cond,
                    TypedBlock::new(step_span, branch_stmts),
                    None,
                ));
                acc = TypedExpr::local(step_span, res_id, Type::Bool);
            }
        }

        Ok(Some(acc))
    }
}

#[cfg(test)]
mod tests {
    use lyi_diagnostics::SourceMap;
    use lyi_hir::{CallTarget, StdlibFunction, TypedBlock, TypedExpr, TypedExprKind, TypedStmtKind};

    use crate::{analyze, QiSourceFile};

    fn compile_one(src: &str) -> lyi_hir::TypedProgram {
        let mut map = SourceMap::new();
        let id = map.add_source("src/main.qi".to_owned(), src.to_owned());
        analyze(
            &[QiSourceFile {
                name: "src/main.qi".to_owned(),
                text: src.to_owned(),
            }],
            &[id],
        )
        .expect("compile")
    }

    fn count_stdlib_calls_expr(e: &TypedExpr, target: StdlibFunction) -> usize {
        match &e.kind {
            TypedExprKind::Call {
                target: CallTarget::Stdlib(s),
                arguments,
            } => {
                usize::from(*s == target)
                    + arguments
                        .iter()
                        .map(|a| count_stdlib_calls_expr(a, target))
                        .sum::<usize>()
            }
            TypedExprKind::Call { arguments, .. } => arguments
                .iter()
                .map(|a| count_stdlib_calls_expr(a, target))
                .sum(),
            TypedExprKind::Unary { operand, .. } => count_stdlib_calls_expr(operand, target),
            TypedExprKind::Binary { left, right, .. } => {
                count_stdlib_calls_expr(left, target) + count_stdlib_calls_expr(right, target)
            }
            _ => 0,
        }
    }

    fn count_stdlib_calls_block(block: &TypedBlock, target: StdlibFunction) -> usize {
        let mut n = 0;
        for s in &block.statements {
            match &s.kind {
                TypedStmtKind::Let { initializer, .. } => {
                    n += count_stdlib_calls_expr(initializer, target)
                }
                TypedStmtKind::Return(v) => n += count_stdlib_calls_expr(v, target),
                TypedStmtKind::Conditional {
                    condition,
                    then_block,
                    else_block,
                } => {
                    n += count_stdlib_calls_expr(condition, target);
                    n += count_stdlib_calls_block(then_block, target);
                    if let Some(eb) = else_block {
                        n += count_stdlib_calls_block(eb, target);
                    }
                }
                _ => {}
            }
        }
        n
    }

    fn count_rodata_ac_expr(expr: &TypedExpr) -> usize {
        match &expr.kind {
            TypedExprKind::ScanRodataAc { view, .. } => 1 + count_rodata_ac_expr(view),
            TypedExprKind::Call { arguments, .. } => {
                arguments.iter().map(count_rodata_ac_expr).sum()
            }
            TypedExprKind::Binary { left, right, .. } => {
                count_rodata_ac_expr(left) + count_rodata_ac_expr(right)
            }
            TypedExprKind::Unary { operand, .. } => count_rodata_ac_expr(operand),
            _ => 0,
        }
    }

    fn count_rodata_ac_block(block: &TypedBlock) -> usize {
        let mut n = 0;
        for s in &block.statements {
            match &s.kind {
                TypedStmtKind::Let { initializer, .. } => n += count_rodata_ac_expr(initializer),
                TypedStmtKind::Return(v) => n += count_rodata_ac_expr(v),
                TypedStmtKind::Conditional {
                    condition,
                    then_block,
                    else_block,
                } => {
                    n += count_rodata_ac_expr(condition);
                    n += count_rodata_ac_block(then_block);
                    if let Some(eb) = else_block {
                        n += count_rodata_ac_block(eb);
                    }
                }
                _ => {}
            }
        }
        n
    }

    #[test]
    fn auto_ac_fuses_four_or_more_string_contains_into_one_native_ac_call() {
        let prog = compile_one(
            r#"
const P4: String = "xp_cmdshell"

pub fun is_sqli(s: String) -> Bool {
    return s.contains("DROP TABLE") || s.contains("UNION SELECT") || string_contains(s, "TRUNCATE ") || s.contains(P4)
}

pub fun is_sqli_view(v: BytesView) -> Bool {
    return v.contains("DROP TABLE") || v.contains("UNION SELECT") || v.contains("TRUNCATE ") || v.contains(P4)
}

fun main() {
    assert(is_sqli("foo UNION SELECT bar"))
    assert(!is_sqli("SELECT id FROM orders"))
}
"#,
        );
        // Both String and BytesView share the exact same deduplicated .rodata_tbl AcDfaV1 entry!
        assert_eq!(prog.rodata_tables().len(), 1);
        assert_eq!(
            prog.rodata_tables()[0].kind,
            lyi_hir::RodataTableKind::AcDfaV1
        );
        let f = prog.functions.iter().find(|f| f.name == "is_sqli").unwrap();
        let body = TypedBlock::new(f.span, f.body.clone());
        assert_eq!(count_rodata_ac_block(&body), 1);
        assert_eq!(count_stdlib_calls_block(&body, StdlibFunction::StringContains), 0);

        let fv = prog.functions.iter().find(|f| f.name == "is_sqli_view").unwrap();
        let body_v = TypedBlock::new(fv.span, fv.body.clone());
        assert_eq!(count_rodata_ac_block(&body_v), 1);
    }

    #[test]
    fn bytes_view_escape_into_struct_or_return_rejected_with_qi4603() {
        let check_err = |src: &str| {
            let mut map = SourceMap::new();
            let id = map.add_source("src/main.qi".to_owned(), src.to_owned());
            let err = analyze(
                &[QiSourceFile {
                    name: "src/main.qi".to_owned(),
                    text: src.to_owned(),
                }],
                &[id],
            )
            .unwrap_err();
            assert!(
                err.iter().any(|d| d.code() == "QI4603"),
                "expected QI4603, got {:?}",
                err
            );
        };
        check_err(
            r#"
pub fun leak(v: BytesView) -> BytesView {
    return v
}
fun main() {}
"#,
        );
        check_err(
            r#"
struct Bad {
    v: BytesView
}
fun main() {}
"#,
        );
        check_err(
            r#"
pub fun leak_closure(v: BytesView) -> Int {
    let f = fun(x: Int) -> Int { return v.len() + x }
    return f(1)
}
fun main() {}
"#,
        );
    }

    #[test]
    fn auto_ac_does_not_fuse_map_contains_or_fewer_than_four_literals() {
        let prog = compile_one(
            r#"
pub fun small_check(s: String) -> Bool {
    return s.contains("A") || s.contains("B") || s.contains("C")
}

pub fun map_check(m: Map<String, Int>) -> Bool {
    return m.contains("A") || m.contains("B") || m.contains("C") || m.contains("D")
}

fun main() {}
"#,
        );
        assert!(prog.rodata_tables().is_empty());
        let small = prog.functions.iter().find(|f| f.name == "small_check").unwrap();
        let small_body = TypedBlock::new(small.span, small.body.clone());
        assert_eq!(count_rodata_ac_block(&small_body), 0);

        let mc = prog.functions.iter().find(|f| f.name == "map_check").unwrap();
        let mc_body = TypedBlock::new(mc.span, mc.body.clone());
        assert_eq!(count_rodata_ac_block(&mc_body), 0);
    }
}
