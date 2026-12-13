//! Desugaring of bounded fixed-size C99 POD scalar arrays (`[Float; 8]`,
//! `[Int; 16]`, `[Bool; N]`, `1 <= N <= 64`).
//!
//! Runs immediately after namespace resolution (`modules::resolve_units`) and
//! before trait & generic lowering. Every `[Scalar; N]` type is lowered to a
//! canonical compiler-synthesized `@repr(c)` struct `_qi_arr_<Scalar>_<N>` with
//! fields `e0..e{N-1}`, achieving:
//! - Exact contiguous C99 array byte layout (`double[8]` / `int64_t[16]` / `uint8_t[N]`)
//! - Automatic zero-allocation unboxed x86-64 POD JIT support
//! - Zero shared bytecode v16 format breakage (`#![forbid(unsafe_code)]`)
//! - Native C99 / Rust / Jin array generation in `qi bindgen`

use std::collections::BTreeSet;

use super::*;
use crate::{fixed_array_struct_name, MAX_FIXED_ARRAY_LEN};

pub(super) fn synthesize_fixed_array_type_decl(
    elem_name: &str,
    len: usize,
    synth_span: Span,
) -> TypeDecl {
    let struct_name = fixed_array_struct_name(elem_name, len);
    let elem_ty = match elem_name {
        "Int" => TypeName::Int,
        "Float" => TypeName::Float,
        "Bool" => TypeName::Bool,
        _ => unreachable!("fixed-size POD array element must be Int, Float, or Bool"),
    };
    let elem_size = match elem_name {
        "Int" | "Float" => 8usize,
        "Bool" => 1usize,
        _ => unreachable!(),
    };
    let mut fields = Vec::with_capacity(len);
    for i in 0..len {
        fields.push(FieldDecl {
            name: format!("e{i}"),
            span: synth_span,
            ty: elem_ty.clone(),
        });
    }
    TypeDecl {
        name: struct_name,
        name_span: synth_span,
        type_params: Vec::new(),
        repr: Some(StructRepr {
            expected_size: Some(elem_size * len),
            span: synth_span,
        }),
        kind: TypeDeclKind::Struct(fields),
        is_private: false,
    }
}

pub(super) fn lower_units(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Option<Vec<SourceUnit>>, SemanticError> {
    let mut needed: BTreeSet<(&'static str, usize)> = BTreeSet::new();
    let mut has_any = false;
    for unit in units {
        if unit_has_fixed_arrays(unit) {
            has_any = true;
            break;
        }
    }
    if !has_any {
        return Ok(None);
    }

    let mut cloned = units.to_vec();
    for unit in &mut cloned {
        for ty_decl in &mut unit.types {
            observe_semantic(observe, ty_decl.name_span)?;
            match &mut ty_decl.kind {
                TypeDeclKind::Struct(fields) => {
                    for f in fields {
                        rewrite_type(&mut f.ty, &mut needed)?;
                    }
                }
                TypeDeclKind::Enum(variants) => {
                    for v in variants {
                        for p in &mut v.payloads {
                            rewrite_type(p, &mut needed)?;
                        }
                    }
                }
            }
        }
        for iface in &mut unit.interfaces {
            for m in &mut iface.methods {
                for p in &mut m.params {
                    rewrite_type(&mut p.ty, &mut needed)?;
                }
                if let Some(ret) = &mut m.declared_return {
                    rewrite_type(ret, &mut needed)?;
                }
            }
        }
        for imp in &mut unit.impls {
            for m in &mut imp.methods {
                rewrite_fn(&mut m.decl, &mut needed)?;
            }
        }
        for func in &mut unit.functions {
            observe_semantic(observe, func.span)?;
            rewrite_fn(func, &mut needed)?;
        }
    }

    if let Some(first) = cloned.first_mut() {
        let synth_span = first
            .types
            .first()
            .map(|t| t.name_span)
            .or_else(|| first.functions.first().map(|f| f.span))
            .unwrap_or_else(control_span);

        for (elem_name, len) in needed {
            let struct_name = fixed_array_struct_name(elem_name, len);
            if first.types.iter().any(|t| t.name == struct_name) {
                continue;
            }
            first
                .types
                .push(synthesize_fixed_array_type_decl(elem_name, len, synth_span));
        }
    }

    Ok(Some(cloned))
}

fn scalar_elem_name(ty: &TypeName) -> Option<&'static str> {
    match ty {
        TypeName::Int => Some("Int"),
        TypeName::Float => Some("Float"),
        TypeName::Bool => Some("Bool"),
        _ => None,
    }
}

fn rewrite_type(
    ty: &mut TypeName,
    needed: &mut BTreeSet<(&'static str, usize)>,
) -> Result<(), SemanticError> {
    match ty {
        TypeName::FixedArray { element, len, span } => {
            let len_val = *len;
            let sp = *span;
            if !(1..=MAX_FIXED_ARRAY_LEN).contains(&len_val) {
                return Err(semantic(
                    "QI4603",
                    format!(
                        "fixed-size POD array length {len_val} must be in 1..={MAX_FIXED_ARRAY_LEN}"
                    ),
                    sp,
                ));
            }
            let Some(elem_name) = scalar_elem_name(element.as_ref()) else {
                return Err(semantic(
                    "QI4603",
                    "fixed-size POD array `[T; N]` currently supports only scalar element types `Int`, `Float`, or `Bool`",
                    sp,
                ));
            };
            needed.insert((elem_name, len_val));
            *ty = TypeName::Named {
                name: fixed_array_struct_name(elem_name, len_val),
                span: sp,
            };
        }
        TypeName::List { element, .. } => rewrite_type(element, needed)?,
        TypeName::Applied { args, .. } => {
            for a in args {
                rewrite_type(a, needed)?;
            }
        }
        TypeName::Function {
            parameters,
            return_type,
            ..
        } => {
            for p in parameters {
                rewrite_type(p, needed)?;
            }
            if let Some(r) = return_type {
                rewrite_type(r, needed)?;
            }
        }
        TypeName::Int | TypeName::Float | TypeName::Bool | TypeName::String | TypeName::Named { .. } => {}
    }
    Ok(())
}

fn rewrite_fn(
    func: &mut FnDecl,
    needed: &mut BTreeSet<(&'static str, usize)>,
) -> Result<(), SemanticError> {
    for p in &mut func.params {
        rewrite_type(&mut p.ty, needed)?;
    }
    if let Some(ret) = &mut func.declared_return {
        rewrite_type(ret, needed)?;
    }
    rewrite_block(&mut func.body, needed)
}

fn rewrite_block(
    block: &mut Block,
    needed: &mut BTreeSet<(&'static str, usize)>,
) -> Result<(), SemanticError> {
    for stmt in &mut block.stmts {
        match stmt {
            Stmt::Let { ty, value, .. } => {
                if let Some(t) = ty {
                    rewrite_type(t, needed)?;
                }
                rewrite_expr(value, needed)?;
            }
            Stmt::Assign { value, .. }
            | Stmt::Yield { value, .. }
            | Stmt::Expr { expr: value, .. } => {
                rewrite_expr(value, needed)?;
            }
            Stmt::Return { value, .. } => {
                if let Some(v) = value {
                    rewrite_expr(v, needed)?;
                }
            }
            Stmt::If {
                cond,
                then_block,
                else_block,
                ..
            } => {
                rewrite_expr(cond, needed)?;
                rewrite_block(then_block, needed)?;
                if let Some(eb) = else_block {
                    rewrite_block(eb, needed)?;
                }
            }
            Stmt::While { cond, body, .. } => {
                rewrite_expr(cond, needed)?;
                rewrite_block(body, needed)?;
            }
            Stmt::For {
                start, end, body, ..
            } => {
                rewrite_expr(start, needed)?;
                rewrite_expr(end, needed)?;
                rewrite_block(body, needed)?;
            }
            Stmt::ForEach { iterable, body, .. } => {
                rewrite_expr(iterable, needed)?;
                rewrite_block(body, needed)?;
            }
            Stmt::Match {
                scrutinee, arms, ..
            } => {
                rewrite_expr(scrutinee, needed)?;
                for arm in arms {
                    if let MatchPattern::Variant { type_args, .. } = &mut arm.pattern {
                        for t in type_args {
                            rewrite_type(t, needed)?;
                        }
                    }
                    if let Some(g) = &mut arm.guard {
                        rewrite_expr(g, needed)?;
                    }
                    rewrite_block(&mut arm.body, needed)?;
                }
            }
            Stmt::Break { .. } | Stmt::Continue { .. } => {}
        }
    }
    Ok(())
}

fn rewrite_expr(
    expr: &mut Expr,
    needed: &mut BTreeSet<(&'static str, usize)>,
) -> Result<(), SemanticError> {
    match &mut expr.kind {
        ExprKind::FixedArrayRepeat { value, len } => {
            rewrite_expr(value, needed)?;
            let l = *len;
            if !(1..=MAX_FIXED_ARRAY_LEN).contains(&l) {
                return Err(semantic(
                    "QI4603",
                    format!("fixed-size POD array length {l} must be in 1..={MAX_FIXED_ARRAY_LEN}"),
                    expr.span,
                ));
            }
            match &value.kind {
                ExprKind::Int(_) => {
                    needed.insert(("Int", l));
                }
                ExprKind::Float(_) => {
                    needed.insert(("Float", l));
                }
                ExprKind::Bool(_) => {
                    needed.insert(("Bool", l));
                }
                _ => {}
            }
        }
        ExprKind::Specialize { type_args, value } => {
            for t in type_args {
                rewrite_type(t, needed)?;
            }
            rewrite_expr(value, needed)?;
        }
        ExprKind::Closure {
            params,
            declared_return,
            body,
        } => {
            for p in params {
                rewrite_type(&mut p.ty, needed)?;
            }
            if let Some(r) = declared_return {
                rewrite_type(r, needed)?;
            }
            rewrite_block(body, needed)?;
        }
        ExprKind::ListNew { ty } => rewrite_type(ty, needed)?,
        ExprKind::ListLiteral { elements } => {
            for e in elements {
                rewrite_expr(e, needed)?;
            }
        }
        ExprKind::ListInit { ty, elements } => {
            rewrite_type(ty, needed)?;
            for e in elements {
                rewrite_expr(e, needed)?;
            }
        }
        ExprKind::MapLiteral { entries } => {
            for (k, v) in entries {
                rewrite_expr(k, needed)?;
                rewrite_expr(v, needed)?;
            }
        }
        ExprKind::MapInit(m) => {
            rewrite_type(&mut m.ty, needed)?;
            for (k, v) in &mut m.entries {
                rewrite_expr(k, needed)?;
                rewrite_expr(v, needed)?;
            }
        }
        ExprKind::StructConstruct { fields, base, .. } => {
            for (_, _, e) in fields {
                rewrite_expr(e, needed)?;
            }
            if let Some(b) = base {
                rewrite_expr(b, needed)?;
            }
        }
        ExprKind::FieldRead { value, .. }
        | ExprKind::Unary { expr: value, .. }
        | ExprKind::Try { expr: value } => {
            rewrite_expr(value, needed)?;
        }
        ExprKind::EnumConstruct { payloads, .. } => {
            if let Some(ps) = payloads {
                for p in ps {
                    rewrite_expr(p, needed)?;
                }
            }
        }
        ExprKind::FormatString { parts } => {
            for part in parts {
                if let FormatPart::Expr(e) = part {
                    rewrite_expr(e, needed)?;
                }
            }
        }
        ExprKind::Call { args, .. } => {
            for a in args {
                rewrite_expr(a, needed)?;
            }
        }
        ExprKind::Invoke { callee, args } => {
            rewrite_expr(callee, needed)?;
            for a in args {
                rewrite_expr(a, needed)?;
            }
        }
        ExprKind::Binary { left, right, .. } => {
            rewrite_expr(left, needed)?;
            rewrite_expr(right, needed)?;
        }
        ExprKind::ValueBlock { block } => rewrite_block(block, needed)?,
        ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Int(_)
        | ExprKind::Bool(_)
        | ExprKind::Ident(_) => {}
    }
    Ok(())
}

fn type_has_fixed_array(ty: &TypeName) -> bool {
    match ty {
        TypeName::FixedArray { .. } => true,
        TypeName::List { element, .. } => type_has_fixed_array(element),
        TypeName::Applied { args, .. } => args.iter().any(type_has_fixed_array),
        TypeName::Function {
            parameters,
            return_type,
            ..
        } => {
            parameters.iter().any(type_has_fixed_array)
                || return_type.as_deref().is_some_and(type_has_fixed_array)
        }
        _ => false,
    }
}

fn expr_has_fixed_array(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::FixedArrayRepeat { .. } => true,
        ExprKind::Specialize { type_args, value } => {
            type_args.iter().any(type_has_fixed_array) || expr_has_fixed_array(value)
        }
        ExprKind::Closure {
            params,
            declared_return,
            body,
        } => {
            params.iter().any(|p| type_has_fixed_array(&p.ty))
                || declared_return.as_ref().is_some_and(type_has_fixed_array)
                || block_has_fixed_array(body)
        }
        ExprKind::ListNew { ty } => type_has_fixed_array(ty),
        ExprKind::ListLiteral { elements } => elements.iter().any(expr_has_fixed_array),
        ExprKind::ListInit { ty, elements } => {
            type_has_fixed_array(ty) || elements.iter().any(expr_has_fixed_array)
        }
        ExprKind::MapLiteral { entries } => entries
            .iter()
            .any(|(k, v)| expr_has_fixed_array(k) || expr_has_fixed_array(v)),
        ExprKind::MapInit(m) => {
            type_has_fixed_array(&m.ty)
                || m.entries
                    .iter()
                    .any(|(k, v)| expr_has_fixed_array(k) || expr_has_fixed_array(v))
        }
        ExprKind::StructConstruct { fields, base, .. } => {
            fields.iter().any(|(_, _, e)| expr_has_fixed_array(e))
                || base.as_deref().is_some_and(expr_has_fixed_array)
        }
        ExprKind::FieldRead { value, .. }
        | ExprKind::Unary { expr: value, .. }
        | ExprKind::Try { expr: value } => expr_has_fixed_array(value),
        ExprKind::EnumConstruct { payloads, .. } => payloads
            .as_ref()
            .is_some_and(|ps| ps.iter().any(expr_has_fixed_array)),
        ExprKind::FormatString { parts } => parts.iter().any(|p| match p {
            FormatPart::Expr(e) => expr_has_fixed_array(e),
            FormatPart::Literal(_) => false,
        }),
        ExprKind::Call { args, .. } => args.iter().any(expr_has_fixed_array),
        ExprKind::Invoke { callee, args } => {
            expr_has_fixed_array(callee) || args.iter().any(expr_has_fixed_array)
        }
        ExprKind::Binary { left, right, .. } => {
            expr_has_fixed_array(left) || expr_has_fixed_array(right)
        }
        ExprKind::ValueBlock { block } => block_has_fixed_array(block),
        _ => false,
    }
}

fn block_has_fixed_array(block: &Block) -> bool {
    block.stmts.iter().any(|s| match s {
        Stmt::Let { ty, value, .. } => {
            ty.as_ref().is_some_and(type_has_fixed_array) || expr_has_fixed_array(value)
        }
        Stmt::Assign { value, .. }
        | Stmt::Yield { value, .. }
        | Stmt::Expr { expr: value, .. } => expr_has_fixed_array(value),
        Stmt::Return { value, .. } => value.as_ref().is_some_and(expr_has_fixed_array),
        Stmt::If {
            cond,
            then_block,
            else_block,
            ..
        } => {
            expr_has_fixed_array(cond)
                || block_has_fixed_array(then_block)
                || else_block.as_ref().is_some_and(block_has_fixed_array)
        }
        Stmt::While { cond, body, .. } => {
            expr_has_fixed_array(cond) || block_has_fixed_array(body)
        }
        Stmt::For {
            start, end, body, ..
        } => {
            expr_has_fixed_array(start)
                || expr_has_fixed_array(end)
                || block_has_fixed_array(body)
        }
        Stmt::ForEach { iterable, body, .. } => {
            expr_has_fixed_array(iterable) || block_has_fixed_array(body)
        }
        Stmt::Match {
            scrutinee, arms, ..
        } => {
            expr_has_fixed_array(scrutinee)
                || arms.iter().any(|arm| {
                    let pat = match &arm.pattern {
                        MatchPattern::Variant { type_args, .. } => {
                            type_args.iter().any(type_has_fixed_array)
                        }
                        _ => false,
                    };
                    pat || arm.guard.as_ref().is_some_and(expr_has_fixed_array)
                        || block_has_fixed_array(&arm.body)
                })
        }
        Stmt::Break { .. } | Stmt::Continue { .. } => false,
    })
}

fn unit_has_fixed_arrays(unit: &SourceUnit) -> bool {
    unit.types.iter().any(|t| match &t.kind {
        TypeDeclKind::Struct(fs) => fs.iter().any(|f| type_has_fixed_array(&f.ty)),
        TypeDeclKind::Enum(vs) => vs
            .iter()
            .any(|v| v.payloads.iter().any(type_has_fixed_array)),
    }) || unit.interfaces.iter().any(|i| {
        i.methods.iter().any(|m| {
            m.params.iter().any(|p| type_has_fixed_array(&p.ty))
                || m.declared_return.as_ref().is_some_and(type_has_fixed_array)
        })
    }) || unit.impls.iter().any(|imp| {
        imp.methods.iter().any(|m| {
            m.decl.params.iter().any(|p| type_has_fixed_array(&p.ty))
                || m.decl
                    .declared_return
                    .as_ref()
                    .is_some_and(type_has_fixed_array)
                || block_has_fixed_array(&m.decl.body)
        })
    }) || unit.functions.iter().any(|f| {
        f.params.iter().any(|p| type_has_fixed_array(&p.ty))
            || f.declared_return.as_ref().is_some_and(type_has_fixed_array)
            || block_has_fixed_array(&f.body)
    })
}
