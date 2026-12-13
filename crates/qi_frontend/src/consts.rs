//! Compile-time evaluation and zero-overhead substitution of module-level
//! `const NAME [: Type] = EXPR` declarations.
//!
//! Runs immediately after namespace resolution (`modules::resolve_units`) and
//! before `arrays` / `traits` / `generics` / `Analyzer`, folding every
//! constant reference into its exact typed literal (`Int`, `Float`, `Bool`, or
//! `String`) with zero bytecode format changes and zero runtime overhead.

use std::collections::{HashMap, HashSet};

use lyi_diagnostics::Span;
use lyi_hir::FiniteFloat;

use super::*;

const MAX_CONST_STR_BYTES: usize = 64 * 1024;
const MAX_CONST_EVAL_DEPTH: usize = 128;

#[derive(Debug, Clone)]
enum ConstVal {
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(String),
}

impl ConstVal {
    fn type_name(&self) -> &'static str {
        match self {
            ConstVal::Int(_) => "Int",
            ConstVal::Float(_) => "Float",
            ConstVal::Bool(_) => "Bool",
            ConstVal::Str(_) => "String",
        }
    }

    fn matches_annotation(&self, ty: &TypeName) -> bool {
        matches!(
            (self, ty),
            (ConstVal::Int(_), TypeName::Int)
                | (ConstVal::Float(_), TypeName::Float)
                | (ConstVal::Bool(_), TypeName::Bool)
                | (ConstVal::Str(_), TypeName::String)
        )
    }

    fn to_expr_kind(&self) -> ExprKind {
        match self {
            ConstVal::Int(v) => ExprKind::Int(*v),
            ConstVal::Float(v) => ExprKind::Float(format!("{v:?}")),
            ConstVal::Bool(b) => ExprKind::Bool(*b),
            ConstVal::Str(s) => ExprKind::Str(s.clone()),
        }
    }
}

#[derive(Debug, Clone)]
enum EvalState {
    Pending,
    InProgress,
    Done(ConstVal),
}

pub(super) fn lower_units(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Option<Vec<SourceUnit>>, SemanticError> {
    if units.iter().all(|u| u.consts.is_empty()) {
        return Ok(None);
    }

    // 1. Collect all constant declarations and check collisions against reserved
    //    names, other constants, functions, types, and interfaces.
    let mut const_decls: HashMap<String, &ConstDecl> = HashMap::new();
    let mut non_const_names: HashSet<&str> = HashSet::new();
    for unit in units {
        for f in &unit.functions {
            non_const_names.insert(f.name.as_str());
        }
        for p in &unit.policy_tables {
            non_const_names.insert(p.name.as_str());
        }
        for t in &unit.types {
            non_const_names.insert(t.name.as_str());
        }
        for iface in &unit.interfaces {
            non_const_names.insert(iface.name.as_str());
        }
    }

    let mut ordered_names: Vec<String> = Vec::new();
    for unit in units {
        for decl in &unit.consts {
            observe_semantic(observe, decl.span)?;
            if is_reserved_name(&decl.name) || is_scalar_type_name(&decl.name) {
                return Err(semantic(
                    "QI4005",
                    format!(
                        "constant name `{}` collides with a reserved builtin or type name",
                        decl.name
                    ),
                    decl.name_span,
                ));
            }
            if non_const_names.contains(decl.name.as_str())
                || const_decls.insert(decl.name.clone(), decl).is_some()
            {
                return Err(semantic(
                    "QI4003",
                    format!("duplicate declaration `{}`", decl.name),
                    decl.name_span,
                ));
            }
            ordered_names.push(decl.name.clone());
        }
    }

    // 2. Evaluate all constants on demand with DFS cycle detection and checked arithmetic.
    let mut states: HashMap<String, EvalState> = ordered_names
        .iter()
        .map(|name| (name.clone(), EvalState::Pending))
        .collect();
    for name in &ordered_names {
        eval_const(name, &const_decls, &mut states, observe, 0)?;
    }

    let mut values: HashMap<String, ConstVal> = HashMap::with_capacity(ordered_names.len());
    for (name, state) in states {
        if let EvalState::Done(val) = state {
            values.insert(name, val);
        }
    }

    // 3. Substitute every unshadowed constant reference across all function and
    //    impl method bodies, rejecting illegal assignment or invocation of constants.
    let mut cloned = units.to_vec();
    for unit in &mut cloned {
        unit.consts.clear();
        for func in &mut unit.functions {
            substitute_fn(func, &values, observe)?;
        }
        for table in &mut unit.policy_tables {
            let mut locals: HashSet<String> =
                table.params.iter().map(|p| p.name.clone()).collect();
            for rule in &mut table.rules {
                for pred in &mut rule.predicates {
                    substitute_expr(&mut pred.rhs, &values, &mut locals, observe, 0)?;
                    if let Some(end) = &mut pred.rhs_end {
                        substitute_expr(end, &values, &mut locals, observe, 0)?;
                    }
                }
                substitute_expr(&mut rule.result, &values, &mut locals, observe, 0)?;
            }
            if let Some((def_expr, _)) = &mut table.default_result {
                substitute_expr(def_expr, &values, &mut locals, observe, 0)?;
            }
        }
        for imp in &mut unit.impls {
            for method in &mut imp.methods {
                substitute_fn(&mut method.decl, &values, observe)?;
            }
        }
    }

    Ok(Some(cloned))
}

fn eval_const(
    name: &str,
    decls: &HashMap<String, &ConstDecl>,
    states: &mut HashMap<String, EvalState>,
    observe: Option<&dyn Fn(u64) -> bool>,
    depth: usize,
) -> Result<ConstVal, SemanticError> {
    let decl = *decls.get(name).ok_or_else(|| {
        semantic(
            "QI4701",
            format!("unknown constant `{name}`"),
            control_span(),
        )
    })?;
    observe_semantic(observe, decl.span)?;
    if depth >= MAX_CONST_EVAL_DEPTH {
        return Err(semantic(
            "QI4702",
            format!("constant `{name}` evaluation depth exceeds {MAX_CONST_EVAL_DEPTH}"),
            decl.span,
        ));
    }
    match states.get(name) {
        Some(EvalState::Done(v)) => return Ok(v.clone()),
        Some(EvalState::InProgress) => {
            return Err(semantic(
                "QI4702",
                format!("cyclic constant dependency involving `{name}`"),
                decl.name_span,
            ));
        }
        _ => {}
    }
    states.insert(name.to_owned(), EvalState::InProgress);
    let val = eval_expr(&decl.value, decls, states, observe, depth + 1)?;
    if let Some(ty) = &decl.ty {
        if !val.matches_annotation(ty) {
            return Err(semantic(
                "QI4701",
                format!(
                    "constant `{name}` type mismatch: declared annotation does not match `{}` value",
                    val.type_name()
                ),
                decl.span,
            ));
        }
    }
    states.insert(name.to_owned(), EvalState::Done(val.clone()));
    Ok(val)
}

fn eval_expr(
    expr: &Expr,
    decls: &HashMap<String, &ConstDecl>,
    states: &mut HashMap<String, EvalState>,
    observe: Option<&dyn Fn(u64) -> bool>,
    depth: usize,
) -> Result<ConstVal, SemanticError> {
    observe_semantic(observe, expr.span)?;
    if depth >= MAX_CONST_EVAL_DEPTH {
        return Err(semantic(
            "QI4701",
            "constant expression nesting exceeds 128",
            expr.span,
        ));
    }
    match &expr.kind {
        ExprKind::Int(v) => Ok(ConstVal::Int(*v)),
        ExprKind::Bool(b) => Ok(ConstVal::Bool(*b)),
        ExprKind::Str(s) => Ok(ConstVal::Str(s.clone())),
        ExprKind::Float(raw) => {
            let parsed = FiniteFloat::parse(raw).map_err(|err| {
                semantic(
                    "QI4202",
                    format!("invalid finite Float constant literal: {err}"),
                    expr.span,
                )
            })?;
            Ok(ConstVal::Float(parsed.get()))
        }
        ExprKind::Ident(name) => {
            if decls.contains_key(name.as_str()) {
                eval_const(name, decls, states, observe, depth + 1)
            } else {
                Err(semantic(
                    "QI4701",
                    format!(
                        "constant initializer cannot reference non-constant `{name}`"
                    ),
                    expr.span,
                ))
            }
        }
        ExprKind::Unary { op, expr: inner } => {
            let v = eval_expr(inner, decls, states, observe, depth + 1)?;
            match (op, v) {
                (UnOp::Neg, ConstVal::Int(n)) => n.checked_neg().map(ConstVal::Int).ok_or_else(|| {
                    semantic("QI4701", "constant integer negation overflow", expr.span)
                }),
                (UnOp::Neg, ConstVal::Float(f)) => {
                    let out = -f;
                    if !out.is_finite() {
                        return Err(semantic(
                            "QI4701",
                            "constant float negation produced non-finite value",
                            expr.span,
                        ));
                    }
                    Ok(ConstVal::Float(out))
                }
                (UnOp::Not, ConstVal::Bool(b)) => Ok(ConstVal::Bool(!b)),
                (UnOp::BitNot, ConstVal::Int(n)) => Ok(ConstVal::Int(!n)),
                (_, other) => Err(semantic(
                    "QI4701",
                    format!(
                        "invalid unary operator on constant value of type `{}`",
                        other.type_name()
                    ),
                    expr.span,
                )),
            }
        }
        ExprKind::Binary { op, left, right } => {
            // Preserve short-circuit evaluation for constant boolean operators.
            if matches!(op, BinOp::And | BinOp::Or) {
                let lv = eval_expr(left, decls, states, observe, depth + 1)?;
                let ConstVal::Bool(lb) = lv else {
                    return Err(semantic(
                        "QI4701",
                        "logical operator in constant expression requires `Bool` operands",
                        left.span,
                    ));
                };
                if matches!(op, BinOp::And) && !lb {
                    return Ok(ConstVal::Bool(false));
                }
                if matches!(op, BinOp::Or) && lb {
                    return Ok(ConstVal::Bool(true));
                }
                let rv = eval_expr(right, decls, states, observe, depth + 1)?;
                let ConstVal::Bool(rb) = rv else {
                    return Err(semantic(
                        "QI4701",
                        "logical operator in constant expression requires `Bool` operands",
                        right.span,
                    ));
                };
                return Ok(ConstVal::Bool(rb));
            }
            let lv = eval_expr(left, decls, states, observe, depth + 1)?;
            let rv = eval_expr(right, decls, states, observe, depth + 1)?;
            eval_binary(*op, lv, rv, expr.span)
        }
        _ => Err(semantic(
            "QI4701",
            "constant initializer must be a compile-time constant expression of Int, Float, Bool, or String",
            expr.span,
        )),
    }
}

fn eval_binary(
    op: BinOp,
    left: ConstVal,
    right: ConstVal,
    span: Span,
) -> Result<ConstVal, SemanticError> {
    match (left, right) {
        (ConstVal::Int(a), ConstVal::Int(b)) => match op {
            BinOp::Add => a
                .checked_add(b)
                .map(ConstVal::Int)
                .ok_or_else(|| semantic("QI4701", "constant integer addition overflow", span)),
            BinOp::Sub => a
                .checked_sub(b)
                .map(ConstVal::Int)
                .ok_or_else(|| semantic("QI4701", "constant integer subtraction overflow", span)),
            BinOp::Mul => a
                .checked_mul(b)
                .map(ConstVal::Int)
                .ok_or_else(|| semantic("QI4701", "constant integer multiplication overflow", span)),
            BinOp::Div => {
                if b == 0 {
                    return Err(semantic("QI4701", "constant integer division by zero", span));
                }
                a.checked_div(b)
                    .map(ConstVal::Int)
                    .ok_or_else(|| semantic("QI4701", "constant integer division overflow", span))
            }
            BinOp::Rem => {
                if b == 0 {
                    return Err(semantic("QI4701", "constant integer remainder by zero", span));
                }
                a.checked_rem(b)
                    .map(ConstVal::Int)
                    .ok_or_else(|| semantic("QI4701", "constant integer remainder overflow", span))
            }
            BinOp::BitAnd => Ok(ConstVal::Int(a & b)),
            BinOp::BitOr => Ok(ConstVal::Int(a | b)),
            BinOp::BitXor => Ok(ConstVal::Int(a ^ b)),
            BinOp::Shl => {
                if !(0..=63).contains(&b) {
                    return Err(semantic(
                        "QI4701",
                        format!("constant left shift amount `{b}` out of range 0..=63"),
                        span,
                    ));
                }
                Ok(ConstVal::Int(a.wrapping_shl(b as u32)))
            }
            BinOp::Shr => {
                if !(0..=63).contains(&b) {
                    return Err(semantic(
                        "QI4701",
                        format!("constant right shift amount `{b}` out of range 0..=63"),
                        span,
                    ));
                }
                Ok(ConstVal::Int(a.wrapping_shr(b as u32)))
            }
            BinOp::Eq => Ok(ConstVal::Bool(a == b)),
            BinOp::Ne => Ok(ConstVal::Bool(a != b)),
            BinOp::Lt => Ok(ConstVal::Bool(a < b)),
            BinOp::Le => Ok(ConstVal::Bool(a <= b)),
            BinOp::Gt => Ok(ConstVal::Bool(a > b)),
            BinOp::Ge => Ok(ConstVal::Bool(a >= b)),
            BinOp::And | BinOp::Or => Err(semantic(
                "QI4701",
                "logical operator cannot be applied to `Int` constants",
                span,
            )),
        },
        (ConstVal::Float(a), ConstVal::Float(b)) => {
            let finite = |v: f64| -> Result<ConstVal, SemanticError> {
                if !v.is_finite() {
                    return Err(semantic(
                        "QI4701",
                        "constant float operation produced non-finite value",
                        span,
                    ));
                }
                Ok(ConstVal::Float(v))
            };
            match op {
                BinOp::Add => finite(a + b),
                BinOp::Sub => finite(a - b),
                BinOp::Mul => finite(a * b),
                BinOp::Div => {
                    if b == 0.0 {
                        return Err(semantic("QI4701", "constant float division by zero", span));
                    }
                    finite(a / b)
                }
                BinOp::Eq => Ok(ConstVal::Bool(a == b)),
                BinOp::Ne => Ok(ConstVal::Bool(a != b)),
                BinOp::Lt => Ok(ConstVal::Bool(a < b)),
                BinOp::Le => Ok(ConstVal::Bool(a <= b)),
                BinOp::Gt => Ok(ConstVal::Bool(a > b)),
                BinOp::Ge => Ok(ConstVal::Bool(a >= b)),
                _ => Err(semantic(
                    "QI4701",
                    "unsupported binary operator on `Float` constants",
                    span,
                )),
            }
        }
        (ConstVal::Bool(a), ConstVal::Bool(b)) => match op {
            BinOp::Eq => Ok(ConstVal::Bool(a == b)),
            BinOp::Ne => Ok(ConstVal::Bool(a != b)),
            _ => Err(semantic(
                "QI4701",
                "unsupported binary operator on `Bool` constants",
                span,
            )),
        },
        (ConstVal::Str(a), ConstVal::Str(b)) => match op {
            BinOp::Add => {
                if a.len().saturating_add(b.len()) > MAX_CONST_STR_BYTES {
                    return Err(semantic(
                        "QI4701",
                        format!("constant string exceeds {MAX_CONST_STR_BYTES} bytes"),
                        span,
                    ));
                }
                Ok(ConstVal::Str(format!("{a}{b}")))
            }
            BinOp::Eq => Ok(ConstVal::Bool(a == b)),
            BinOp::Ne => Ok(ConstVal::Bool(a != b)),
            _ => Err(semantic(
                "QI4701",
                "unsupported binary operator on `String` constants",
                span,
            )),
        },
        (l, r) => Err(semantic(
            "QI4701",
            format!(
                "constant binary operator type mismatch between `{}` and `{}`",
                l.type_name(),
                r.type_name()
            ),
            span,
        )),
    }
}

fn substitute_fn(
    func: &mut FnDecl,
    values: &HashMap<String, ConstVal>,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(), SemanticError> {
    let mut locals: HashSet<String> = func.params.iter().map(|p| p.name.clone()).collect();
    substitute_block(&mut func.body, values, &mut locals, observe, 0)
}

fn substitute_block(
    block: &mut Block,
    values: &HashMap<String, ConstVal>,
    locals: &mut HashSet<String>,
    observe: Option<&dyn Fn(u64) -> bool>,
    depth: usize,
) -> Result<(), SemanticError> {
    observe_semantic(observe, block.span)?;
    if depth >= 128 {
        return Err(semantic(
            "QI4102",
            "constant substitution recursion exceeds 128",
            block.span,
        ));
    }
    let inherited = locals.clone();
    for stmt in &mut block.stmts {
        match stmt {
            Stmt::Let { name, value, .. } => {
                substitute_expr(value, values, locals, observe, depth + 1)?;
                locals.insert(name.clone());
            }
            Stmt::Assign {
                name,
                name_span,
                value,
                ..
            } => {
                if !locals.contains(name.as_str()) && values.contains_key(name.as_str()) {
                    return Err(semantic(
                        "QI4704",
                        format!("cannot assign to constant `{name}`"),
                        *name_span,
                    ));
                }
                substitute_expr(value, values, locals, observe, depth + 1)?;
            }
            Stmt::Yield { value, .. } | Stmt::Expr { expr: value, .. } => {
                substitute_expr(value, values, locals, observe, depth + 1)?;
            }
            Stmt::Return { value, .. } => {
                if let Some(expr) = value {
                    substitute_expr(expr, values, locals, observe, depth + 1)?;
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                substitute_expr(cond, values, locals, observe, depth + 1)?;
                substitute_block(then_block, values, locals, observe, depth + 1)?;
                if let Some(eb) = else_block {
                    substitute_block(eb, values, locals, observe, depth + 1)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                substitute_expr(cond, values, locals, observe, depth + 1)?;
                substitute_block(body, values, locals, observe, depth + 1)?;
            }
            Stmt::For {
                var,
                start,
                end,
                body,
                ..
            } => {
                substitute_expr(start, values, locals, observe, depth + 1)?;
                substitute_expr(end, values, locals, observe, depth + 1)?;
                let before = locals.clone();
                locals.insert(var.clone());
                substitute_block(body, values, locals, observe, depth + 1)?;
                *locals = before;
            }
            Stmt::ForEach {
                var,
                iterable,
                body,
                ..
            } => {
                substitute_expr(iterable, values, locals, observe, depth + 1)?;
                let before = locals.clone();
                locals.insert(var.clone());
                substitute_block(body, values, locals, observe, depth + 1)?;
                *locals = before;
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                substitute_expr(scrutinee, values, locals, observe, depth + 1)?;
                for arm in arms {
                    let before = locals.clone();
                    if let MatchPattern::Variant { bindings, .. } = &arm.pattern {
                        for (bname, _) in bindings.iter().flatten() {
                            locals.insert(bname.clone());
                        }
                    }
                    if let Some(guard) = &mut arm.guard {
                        substitute_expr(guard, values, locals, observe, depth + 1)?;
                    }
                    substitute_block(&mut arm.body, values, locals, observe, depth + 1)?;
                    *locals = before;
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
        }
    }
    *locals = inherited;
    Ok(())
}

fn substitute_expr(
    expr: &mut Expr,
    values: &HashMap<String, ConstVal>,
    locals: &mut HashSet<String>,
    observe: Option<&dyn Fn(u64) -> bool>,
    depth: usize,
) -> Result<(), SemanticError> {
    observe_semantic(observe, expr.span)?;
    if depth >= 128 {
        return Err(semantic(
            "QI4102",
            "constant expression substitution recursion exceeds 128",
            expr.span,
        ));
    }
    match &mut expr.kind {
        ExprKind::Ident(name) => {
            if !locals.contains(name.as_str()) {
                if let Some(val) = values.get(name.as_str()) {
                    expr.kind = val.to_expr_kind();
                }
            }
        }
        ExprKind::Call {
            callee,
            callee_span,
            args,
        } => {
            if !locals.contains(callee.as_str()) && values.contains_key(callee.as_str()) {
                return Err(semantic(
                    "QI4703",
                    format!("cannot call constant `{callee}` as a function"),
                    *callee_span,
                ));
            }
            for arg in args {
                substitute_expr(arg, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::Invoke { callee, args } => {
            substitute_expr(callee, values, locals, observe, depth + 1)?;
            for arg in args {
                substitute_expr(arg, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::Specialize { value, .. } => {
            substitute_expr(value, values, locals, observe, depth + 1)?;
        }
        ExprKind::Closure { params, body, .. } => {
            let before = locals.clone();
            for p in params {
                locals.insert(p.name.clone());
            }
            substitute_block(body, values, locals, observe, depth + 1)?;
            *locals = before;
        }
        ExprKind::ListLiteral { elements } | ExprKind::ListInit { elements, .. } => {
            for elem in elements {
                substitute_expr(elem, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::FixedArrayRepeat { value, .. } => {
            substitute_expr(value, values, locals, observe, depth + 1)?;
        }
        ExprKind::MapLiteral { entries } => {
            for (k, v) in entries {
                substitute_expr(k, values, locals, observe, depth + 1)?;
                substitute_expr(v, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::MapInit(init) => {
            for (k, v) in &mut init.entries {
                substitute_expr(k, values, locals, observe, depth + 1)?;
                substitute_expr(v, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::FormatString { parts } => {
            for part in parts {
                if let FormatPart::Expr(inner) = part {
                    substitute_expr(inner, values, locals, observe, depth + 1)?;
                }
            }
        }
        ExprKind::StructConstruct { fields, base, .. } => {
            for (_, _, v) in fields {
                substitute_expr(v, values, locals, observe, depth + 1)?;
            }
            if let Some(b) = base {
                substitute_expr(b, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::FieldRead { value, .. } => {
            substitute_expr(value, values, locals, observe, depth + 1)?;
        }
        ExprKind::EnumConstruct { payloads, .. } => {
            for v in payloads.iter_mut().flatten() {
                substitute_expr(v, values, locals, observe, depth + 1)?;
            }
        }
        ExprKind::Unary { expr: inner, .. } | ExprKind::Try { expr: inner } => {
            substitute_expr(inner, values, locals, observe, depth + 1)?;
        }
        ExprKind::ValueBlock { block } => {
            substitute_block(block, values, locals, observe, depth + 1)?;
        }
        ExprKind::Binary { left, right, .. } => {
            substitute_expr(left, values, locals, observe, depth + 1)?;
            substitute_expr(right, values, locals, observe, depth + 1)?;
        }
        ExprKind::ListNew { .. }
        | ExprKind::Str(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_) => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use lyi_diagnostics::SourceMap;
    use crate::{analyze, QiSourceFile};

    fn compile_sources(sources: &[(&str, &str)]) -> Result<lyi_hir::TypedProgram, Vec<lyi_diagnostics::Diagnostic>> {
        let mut map = SourceMap::new();
        let mut files = Vec::new();
        let mut ids = Vec::new();
        for (name, text) in sources {
            let id = map.add_source((*name).to_owned(), (*text).to_owned());
            files.push(QiSourceFile {
                name: (*name).to_owned(),
                text: (*text).to_owned(),
            });
            ids.push(id);
        }
        analyze(&files, &ids)
    }

    #[test]
    fn module_const_folding_cross_module_and_shadowing() {
        let res = compile_sources(&[
            (
                "src/cfg.qi",
                r#"
module cfg

pub const MAGIC: Int = 0x3150544A
pub const SHIFTED: Int = (MAGIC & 0xFF) << 4
pub const PI_HALF: Float = 3.141592653589793 / 2.0
pub const NEG_EPS: Float = -0.0001
pub const TAG: String = "JTP" + "-1"
pub const ENABLED: Bool = true && !false
priv const SECRET: Int = 99

pub fun secret_plus(x: Int) -> Int {
    return x + SECRET
}
"#,
            ),
            (
                "src/main.qi",
                r#"
module app
import cfg as c

const LOCAL_K = 7

fun shadow_test(LOCAL_K: Int) -> Int {
    return LOCAL_K + 1
}

fun main() {
    let a = c.MAGIC + c.SHIFTED + LOCAL_K
    let b = c.PI_HALF + c.NEG_EPS
    let s = c.TAG
    let ok = c.ENABLED
    let r1 = shadow_test(a)
    let r2 = c.secret_plus(1)
    assert(r1 > 0 && r2 == 100 && b > 1.0 && s == "JTP-1" && ok)
}
"#,
            ),
        ]);
        assert!(res.is_ok(), "const compile failed: {:?}", res.err());
    }

    #[test]
    fn const_cycle_private_assign_and_call_rejected() {
        let cyc = compile_sources(&[(
            "src/main.qi",
            "const A: Int = B + 1\nconst B: Int = A + 1\nfun main() { let _ = A }\n",
        )]);
        assert!(cyc.is_err());
        assert!(cyc.unwrap_err().iter().any(|d| d.code() == "QI4702"));

        let assign_err = compile_sources(&[(
            "src/main.qi",
            "const K: Int = 10\nfun main() { K = 20 }\n",
        )]);
        assert!(assign_err.is_err());
        assert!(assign_err.unwrap_err().iter().any(|d| d.code() == "QI4704"));

        let call_err = compile_sources(&[(
            "src/main.qi",
            "const K: Int = 10\nfun main() { let _ = K() }\n",
        )]);
        assert!(call_err.is_err());
        assert!(call_err.unwrap_err().iter().any(|d| d.code() == "QI4703"));

        let priv_err = compile_sources(&[
            ("src/a.qi", "module a\npriv const HIDDEN: Int = 7\n"),
            ("src/main.qi", "module m\nimport a as a\nfun main() { let _ = a.HIDDEN }\n"),
        ]);
        assert!(priv_err.is_err());
        assert!(priv_err.unwrap_err().iter().any(|d| d.code() == "QI4306"));
    }

    #[test]
    fn layout_c_attribute_and_shr_assign() {
        let ok = compile_sources(&[(
            "src/main.qi",
            r#"
@layout(c, size = 16)
struct BallF64 {
    mid: Float
    rad: Float
}

fun shift_down(v: Int) -> Int {
    let x = v
    x >>= 3
    return x
}

fun main() {
    let b = BallF64(mid: 1.0, rad: 0.001)
    let s = shift_down(64)
    assert(s == 8 && b.mid == 1.0)
}
"#,
        )]);
        assert!(ok.is_ok(), "@layout(c) and >>= failed: {:?}", ok.err());

        let bad_size = compile_sources(&[(
            "src/main.qi",
            "@layout(c, size = 24)\nstruct BallF64 {\n    mid: Float\n    rad: Float\n}\nfun main() {}\n",
        )]);
        assert!(bad_size.is_err());
        assert!(bad_size.unwrap_err().iter().any(|d| d.code() == "QI4602"));
    }
}
