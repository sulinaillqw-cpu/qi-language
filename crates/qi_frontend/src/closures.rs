//! Lexical free-name analysis for immutable closure captures.
use super::*;
use std::collections::{BTreeSet, HashSet};

pub(super) fn collect_free_block(
    block: &Block,
    inherited: &HashSet<String>,
    free: &mut BTreeSet<String>,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(), SemanticError> {
    let mut bound = inherited.clone();
    for statement in &block.stmts {
        observe_semantic(observe, block.span)?;
        match statement {
            Stmt::Let { name, value, .. } => {
                collect_free_expression(value, &bound, free, observe)?;
                bound.insert(name.clone());
            }
            Stmt::Assign { name, value, .. } => {
                if !bound.contains(name) {
                    free.insert(name.clone());
                }
                collect_free_expression(value, &bound, free, observe)?;
            }
            Stmt::Expr { expr, .. } | Stmt::Yield { value: expr, .. } => {
                collect_free_expression(expr, &bound, free, observe)?
            }
            Stmt::Return { value, .. } => {
                if let Some(value) = value {
                    collect_free_expression(value, &bound, free, observe)?;
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                collect_free_expression(cond, &bound, free, observe)?;
                collect_free_block(then_block, &bound, free, observe)?;
                if let Some(block) = else_block {
                    collect_free_block(block, &bound, free, observe)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                collect_free_expression(cond, &bound, free, observe)?;
                collect_free_block(body, &bound, free, observe)?;
            }
            Stmt::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                collect_free_expression(start, &bound, free, observe)?;
                collect_free_expression(end, &bound, free, observe)?;
                let mut nested = bound.clone();
                nested.insert(var.clone());
                collect_free_block(body, &nested, free, observe)?;
            }
            Stmt::ForEach {
                var,
                iterable,
                body,
                ..
            } => {
                collect_free_expression(iterable, &bound, free, observe)?;
                let mut nested = bound.clone();
                nested.insert(var.clone());
                collect_free_block(body, &nested, free, observe)?;
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                collect_free_expression(scrutinee, &bound, free, observe)?;
                for arm in arms {
                    let mut nested = bound.clone();
                    if let MatchPattern::Variant { bindings, .. } = &arm.pattern {
                        for (name, _) in bindings.iter().flatten() {
                            nested.insert(name.clone());
                        }
                    }
                    if let Some(guard) = &arm.guard {
                        collect_free_expression(guard, &nested, free, observe)?;
                    }
                    collect_free_block(&arm.body, &nested, free, observe)?;
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
        }
    }
    Ok(())
}

fn collect_free_expression(
    expression: &Expr,
    bound: &HashSet<String>,
    free: &mut BTreeSet<String>,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(), SemanticError> {
    observe_semantic(observe, expression.span)?;
    match &expression.kind {
        ExprKind::Ident(name) => {
            if !bound.contains(name) {
                free.insert(name.clone());
            }
        }
        ExprKind::Call { callee, args, .. } => {
            let root = callee.split('.').next().unwrap_or(callee);
            if !bound.contains(root) {
                free.insert(root.to_owned());
            }
            for argument in args {
                collect_free_expression(argument, bound, free, observe)?;
            }
        }
        ExprKind::Invoke { callee, args } => {
            collect_free_expression(callee, bound, free, observe)?;
            for argument in args {
                collect_free_expression(argument, bound, free, observe)?;
            }
        }
        ExprKind::StructConstruct { fields, base, .. } => {
            for (_, _, value) in fields {
                collect_free_expression(value, bound, free, observe)?;
            }
            if let Some(base_expr) = base {
                collect_free_expression(base_expr, bound, free, observe)?;
            }
        }
        ExprKind::EnumConstruct { payloads, .. } => {
            for value in payloads.iter().flatten() {
                collect_free_expression(value, bound, free, observe)?;
            }
        }
        ExprKind::Specialize { value, .. }
        | ExprKind::Unary { expr: value, .. }
        | ExprKind::Try { expr: value }
        | ExprKind::FieldRead { value, .. }
        | ExprKind::FixedArrayRepeat { value, .. } => {
            collect_free_expression(value, bound, free, observe)?
        }
        ExprKind::Binary { left, right, .. } => {
            collect_free_expression(left, bound, free, observe)?;
            collect_free_expression(right, bound, free, observe)?;
        }
        ExprKind::Closure { params, body, .. } => {
            let mut nested = bound.clone();
            nested.extend(params.iter().map(|parameter| parameter.name.clone()));
            collect_free_block(body, &nested, free, observe)?;
        }
        ExprKind::ValueBlock { block } => {
            collect_free_block(block, bound, free, observe)?;
        }
        ExprKind::ListLiteral { elements } | ExprKind::ListInit { elements, .. } => {
            for element in elements {
                collect_free_expression(element, bound, free, observe)?;
            }
        }
        ExprKind::MapLiteral { entries } => {
            for (key, value) in entries {
                collect_free_expression(key, bound, free, observe)?;
                collect_free_expression(value, bound, free, observe)?;
            }
        }
        ExprKind::MapInit(init) => {
            for (key, value) in &init.entries {
                collect_free_expression(key, bound, free, observe)?;
                collect_free_expression(value, bound, free, observe)?;
            }
        }
        ExprKind::FormatString { parts } => {
            for part in parts {
                if let crate::ast::FormatPart::Expr(inner) = part {
                    collect_free_expression(inner, bound, free, observe)?;
                }
            }
        }
        ExprKind::ListNew { .. }
        | ExprKind::Str(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_) => {}
    }
    Ok(())
}
