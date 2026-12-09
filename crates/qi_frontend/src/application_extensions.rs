//! Optional Application services. Old source retains the original prelude shape.
use super::*;

pub(super) fn is_operation(name: &str) -> bool {
    matches!(
        name,
        "sys_now_millis" | "sys_json_get" | "sys_http_get" | "sys_db_query"
    )
}

pub(super) fn is_symbol(name: &str) -> bool {
    is_operation(name)
        || matches!(
            name,
            "SysServiceError"
                | "SysTimeResult"
                | "SysJsonResult"
                | "SysHttpResponse"
                | "SysHttpResult"
                | "SysDbResult"
        )
}

pub(super) fn prelude() -> Vec<TypeDecl> {
    let span = control_span();
    let named = |name: &str| TypeName::Named {
        name: name.into(),
        span,
    };
    let structure = |name: &str, fields: Vec<(&str, TypeName)>| TypeDecl {
        name: name.into(),
        name_span: span,
        type_params: Vec::new(),
        kind: TypeDeclKind::Struct(
            fields
                .into_iter()
                .map(|(name, ty)| FieldDecl {
                    name: name.into(),
                    span,
                    ty,
                })
                .collect(),
        ),
        is_private: false,
        repr: None,
    };
    let enumeration = |name: &str, variants: Vec<(&str, Vec<TypeName>)>| TypeDecl {
        name: name.into(),
        name_span: span,
        type_params: Vec::new(),
        kind: TypeDeclKind::Enum(
            variants
                .into_iter()
                .map(|(name, payloads)| VariantDecl {
                    name: name.into(),
                    span,
                    payloads,
                })
                .collect(),
        ),
        is_private: false,
        repr: None,
    };
    vec![
        structure(
            "SysServiceError",
            vec![("code", TypeName::String), ("message", TypeName::String)],
        ),
        enumeration(
            "SysTimeResult",
            vec![
                ("Ok", vec![TypeName::Int]),
                ("Err", vec![named("SysServiceError")]),
            ],
        ),
        enumeration(
            "SysJsonResult",
            vec![
                ("Found", vec![TypeName::String]),
                ("Missing", vec![]),
                ("Err", vec![named("SysServiceError")]),
            ],
        ),
        structure(
            "SysHttpResponse",
            vec![
                ("status", TypeName::Int),
                ("headers_json", TypeName::String),
                ("body", TypeName::String),
            ],
        ),
        enumeration(
            "SysHttpResult",
            vec![
                ("Ok", vec![named("SysHttpResponse")]),
                ("Err", vec![named("SysServiceError")]),
            ],
        ),
        enumeration(
            "SysDbResult",
            vec![
                ("Rows", vec![TypeName::String]),
                ("Err", vec![named("SysServiceError")]),
            ],
        ),
    ]
}

pub(super) fn needed(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<bool, SemanticError> {
    enum Visit<'a> {
        Type(&'a TypeName),
        Block(&'a Block),
        Expression(&'a Expr),
    }
    let mut pending = Vec::new();
    for unit in units {
        for declaration in &unit.types {
            match &declaration.kind {
                TypeDeclKind::Struct(fields) => {
                    pending.extend(fields.iter().map(|field| Visit::Type(&field.ty)))
                }
                TypeDeclKind::Enum(variants) => {
                    for variant in variants {
                        pending.extend(variant.payloads.iter().map(Visit::Type));
                    }
                }
            }
        }
        for function in &unit.functions {
            pending.extend(
                function
                    .params
                    .iter()
                    .map(|parameter| Visit::Type(&parameter.ty)),
            );
            if let Some(ty) = &function.declared_return {
                pending.push(Visit::Type(ty));
            }
            pending.push(Visit::Block(&function.body));
        }
    }
    while let Some(visit) = pending.pop() {
        observe_semantic(observe, control_span())?;
        match visit {
            Visit::Type(TypeName::Named { name, .. }) => {
                if is_symbol(name) {
                    return Ok(true);
                }
            }
            Visit::Type(TypeName::Applied { name, args, .. }) => {
                if is_symbol(name) {
                    return Ok(true);
                }
                pending.extend(args.iter().map(Visit::Type));
            }
            Visit::Type(TypeName::List { element, .. }) => pending.push(Visit::Type(element)),
            Visit::Type(TypeName::Function {
                parameters,
                return_type,
                ..
            }) => {
                pending.extend(parameters.iter().map(Visit::Type));
                if let Some(ty) = return_type {
                    pending.push(Visit::Type(ty));
                }
            }
            Visit::Type(_) => {}
            Visit::Block(block) => {
                for statement in &block.stmts {
                    match statement {
                        Stmt::Let { value, .. }
                        | Stmt::Assign { value, .. }
                        | Stmt::Yield { value, .. }
                        | Stmt::Expr { expr: value, .. } => pending.push(Visit::Expression(value)),
                        Stmt::Return { value, .. } => {
                            if let Some(value) = value {
                                pending.push(Visit::Expression(value));
                            }
                        }
                        Stmt::If {
                            cond,
                            then_block,
                            else_block,
                            ..
                        } => {
                            pending.push(Visit::Expression(cond));
                            pending.push(Visit::Block(then_block));
                            if let Some(block) = else_block {
                                pending.push(Visit::Block(block));
                            }
                        }
                        Stmt::While { cond, body, .. } => {
                            pending.push(Visit::Expression(cond));
                            pending.push(Visit::Block(body));
                        }
                        Stmt::For {
                            start, end, body, ..
                        } => {
                            pending.push(Visit::Expression(start));
                            pending.push(Visit::Expression(end));
                            pending.push(Visit::Block(body));
                        }
                        Stmt::ForEach { iterable, body, .. } => {
                            pending.push(Visit::Expression(iterable));
                            pending.push(Visit::Block(body));
                        }
                        Stmt::Match {
                            scrutinee, arms, ..
                        } => {
                            pending.push(Visit::Expression(scrutinee));
                            for arm in arms {
                                if let MatchPattern::Variant { ty, type_args, .. } = &arm.pattern {
                                    if is_symbol(ty) {
                                        return Ok(true);
                                    }
                                    pending.extend(type_args.iter().map(Visit::Type));
                                }
                                if let Some(guard) = &arm.guard {
                                    pending.push(Visit::Expression(guard));
                                }
                                pending.push(Visit::Block(&arm.body));
                            }
                        }
                        Stmt::Break { .. } | Stmt::Continue { .. } => {}
                    }
                }
            }
            Visit::Expression(expression) => match &expression.kind {
                ExprKind::Call { callee, args, .. } => {
                    if is_operation(callee) {
                        return Ok(true);
                    }
                    pending.extend(args.iter().map(Visit::Expression));
                }
                ExprKind::Invoke { callee, args } => {
                    pending.push(Visit::Expression(callee));
                    pending.extend(args.iter().map(Visit::Expression));
                }
                ExprKind::ListNew { ty } => pending.push(Visit::Type(ty)),
                ExprKind::ListLiteral { elements } | ExprKind::ListInit { elements, .. } => {
                    pending.extend(elements.iter().map(Visit::Expression));
                }
                ExprKind::MapLiteral { entries } => {
                    for (key, value) in entries {
                        pending.push(Visit::Expression(key));
                        pending.push(Visit::Expression(value));
                    }
                }
                ExprKind::MapInit(init) => {
                    for (key, value) in &init.entries {
                        pending.push(Visit::Expression(key));
                        pending.push(Visit::Expression(value));
                    }
                }
                ExprKind::FormatString { parts } => {
                    for part in parts {
                        if let crate::ast::FormatPart::Expr(inner) = part {
                            pending.push(Visit::Expression(inner));
                        }
                    }
                }
                ExprKind::StructConstruct {
                    name, fields, base, ..
                } => {
                    if is_symbol(name) {
                        return Ok(true);
                    }
                    pending.extend(fields.iter().map(|(_, _, value)| Visit::Expression(value)));
                    if let Some(base_expr) = base {
                        pending.push(Visit::Expression(base_expr));
                    }
                }
                ExprKind::EnumConstruct { name, payloads, .. } => {
                    if is_symbol(name) {
                        return Ok(true);
                    }
                    pending.extend(payloads.iter().flatten().map(Visit::Expression));
                }
                ExprKind::Specialize { type_args, value } => {
                    pending.extend(type_args.iter().map(Visit::Type));
                    pending.push(Visit::Expression(value));
                }
                ExprKind::Unary { expr, .. }
                | ExprKind::Try { expr }
                | ExprKind::FieldRead { value: expr, .. } => {
                    pending.push(Visit::Expression(expr))
                }
                ExprKind::Binary { left, right, .. } => {
                    pending.push(Visit::Expression(left));
                    pending.push(Visit::Expression(right));
                }
                ExprKind::Closure {
                    params,
                    declared_return,
                    body,
                } => {
                    pending.extend(params.iter().map(|parameter| Visit::Type(&parameter.ty)));
                    if let Some(ty) = declared_return {
                        pending.push(Visit::Type(ty));
                    }
                    pending.push(Visit::Block(body));
                }
                ExprKind::ValueBlock { block } => {
                    pending.push(Visit::Block(block));
                }
                _ => {}
            },
        }
    }
    Ok(false)
}
