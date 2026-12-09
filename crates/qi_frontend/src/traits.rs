//! Desugaring and conformance checking for `interface`, inherent `impl Type`,
//! and runtime-polymorphic `impl Interface for Type`.
//!
//! Runs after namespace resolution (`modules::resolve_units`) and before
//! generic monomorphization (`generics::specialize_units`) so:
//! - `interface I { fun m(self, p: T) -> R }` lowers to a nominal vtable
//!   `struct I { m: fun(T) -> R }`, automatically gaining `List<I>`,
//!   `Option<I>`, `Map<K, I>`, and checked `CallIndirect` metering with ZERO
//!   shared-HIR or bytecode changes (`v10–v16` unchanged, `#![forbid(unsafe_code)]`).
//! - Inherent `impl T { fun m(self, ...) -> R }` lowers to direct static
//!   functions (`$qi$m$<T>$<m>` for instance methods, `$qi$s$<T>$<m>` for
//!   associated static methods) with zero closure/vtable overhead.
//! - `impl I for T { ... }` validates complete signature conformance (`QI4701`,
//!   `QI4702`, `QI4703`), lowers concrete methods to `$qi$im$<I>$<T>$<m>`, and
//!   synthesizes a zero-unsafe closure-vtable boxer `$qi$box$<I>$<T>(self: T) -> I`.

use std::collections::{HashMap, HashSet};

use super::*;

#[derive(Debug, Default, Clone)]
pub(super) struct TraitRegistry {
    /// Canonical names of all lowered `interface` declarations.
    pub interfaces: HashSet<String>,
    /// `(canonical_type_name, method_name) -> mangled top-level fn name` for `self` methods.
    pub inherent_methods: HashMap<(String, String), String>,
    /// `(canonical_type_name, method_name) -> mangled top-level fn name` for static methods.
    pub static_methods: HashMap<(String, String), String>,
    /// `(concrete_type_name, method_name) -> Vec<(iface_name, mangled impl fn name)>`
    /// for devirtualized direct method calls `concrete.method(...)`.
    pub iface_methods: HashMap<(String, String), Vec<(String, String)>>,
    /// `(iface_name, concrete_type_name) -> mangled boxer fn name` (`$qi$box$I$T`).
    pub iface_boxers: HashMap<(String, String), String>,
}

pub(super) fn lower_units(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(Option<Vec<SourceUnit>>, TraitRegistry), SemanticError> {
    let has_any = units
        .iter()
        .any(|u| !u.interfaces.is_empty() || !u.impls.is_empty());
    if !has_any {
        return Ok((None, TraitRegistry::default()));
    }

    let mut registry = TraitRegistry::default();
    let mut concrete_types: HashMap<String, (Span, bool)> = HashMap::new(); // name -> (span, is_generic)
    let mut interface_decls: HashMap<String, InterfaceDecl> = HashMap::new();

    for unit in units {
        for ty in &unit.types {
            observe_semantic(observe, ty.name_span)?;
            concrete_types.insert(ty.name.clone(), (ty.name_span, !ty.type_params.is_empty()));
        }
    }

    // 1. Validate & collect all interface declarations.
    for unit in units {
        for iface in &unit.interfaces {
            observe_semantic(observe, iface.span)?;
            if is_reserved_name(&iface.name) || is_scalar_type_name(&iface.name) {
                return Err(semantic(
                    "QI4005",
                    format!("interface `{}` collides with a reserved name", iface.name),
                    iface.name_span,
                ));
            }
            if concrete_types.contains_key(&iface.name) || interface_decls.contains_key(&iface.name)
            {
                return Err(semantic(
                    "QI4003",
                    format!("duplicate type or interface name `{}`", iface.name),
                    iface.name_span,
                ));
            }
            let mut seen_methods = HashSet::new();
            for method in &iface.methods {
                observe_semantic(observe, method.span)?;
                if !method.has_self {
                    return Err(semantic(
                        "QI4702",
                        format!(
                            "interface method `{}.{}` must take `self` as its first parameter",
                            display_type_name(&iface.name),
                            method.name
                        ),
                        method.name_span,
                    ));
                }
                if !seen_methods.insert(method.name.clone()) {
                    return Err(semantic(
                        "QI4703",
                        format!(
                            "duplicate method `{}` in interface `{}`",
                            method.name,
                            display_type_name(&iface.name)
                        ),
                        method.name_span,
                    ));
                }
            }
            registry.interfaces.insert(iface.name.clone());
            interface_decls.insert(iface.name.clone(), iface.clone());
        }
    }

    // 2. Lower interfaces into vtable structs and impl blocks into functions.
    let mut lowered_units = units.to_vec();
    for unit in &mut lowered_units {
        let interfaces = std::mem::take(&mut unit.interfaces);
        for iface in interfaces {
            let fields = if iface.methods.is_empty() {
                vec![FieldDecl {
                    name: "$qi$marker".to_owned(),
                    span: iface.name_span,
                    ty: TypeName::Bool,
                }]
            } else {
                iface
                    .methods
                    .iter()
                    .map(|m| FieldDecl {
                        name: m.name.clone(),
                        span: m.name_span,
                        ty: TypeName::Function {
                            parameters: m.params.iter().map(|p| p.ty.clone()).collect(),
                            return_type: m.declared_return.clone().map(Box::new),
                            span: m.span,
                        },
                    })
                    .collect()
            };
            unit.types.push(TypeDecl {
                name: iface.name,
                name_span: iface.name_span,
                type_params: Vec::new(),
                kind: TypeDeclKind::Struct(fields),
                is_private: iface.is_private,
                repr: None,
            });
        }

        let impls = std::mem::take(&mut unit.impls);
        for imp in impls {
            observe_semantic(observe, imp.span)?;
            match &imp.interface_name {
                None => {
                    // Inherent `impl Target { ... }`
                    let Some((_, is_generic)) = concrete_types.get(&imp.target_name) else {
                        return Err(semantic(
                            "QI4703",
                            format!(
                                "cannot define inherent `impl` for unknown or interface type `{}`",
                                display_type_name(&imp.target_name)
                            ),
                            imp.target_span,
                        ));
                    };
                    if *is_generic {
                        return Err(semantic(
                            "QI4703",
                            format!(
                                "`impl` blocks are only supported on concrete types, not generic template `{}`",
                                display_type_name(&imp.target_name)
                            ),
                            imp.target_span,
                        ));
                    }
                    for method in imp.methods {
                        observe_semantic(observe, method.decl.span)?;
                        if !method.decl.type_params.is_empty() {
                            return Err(semantic(
                                "QI4703",
                                format!(
                                    "generic type parameters on `impl` method `{}` are not supported; use a top-level generic `fun`",
                                    method.decl.name
                                ),
                                method.decl.name_span,
                            ));
                        }
                        let key = (imp.target_name.clone(), method.decl.name.clone());
                        if registry.inherent_methods.contains_key(&key)
                            || registry.static_methods.contains_key(&key)
                        {
                            return Err(semantic(
                                "QI4703",
                                format!(
                                    "duplicate method `{}` in `impl {}`",
                                    method.decl.name,
                                    display_type_name(&imp.target_name)
                                ),
                                method.decl.name_span,
                            ));
                        }
                        let mangled = if method.has_self {
                            let name = format!("$qi$m${}${}", imp.target_name, method.decl.name);
                            registry.inherent_methods.insert(key, name.clone());
                            name
                        } else {
                            let name = format!("$qi$s${}${}", imp.target_name, method.decl.name);
                            registry.static_methods.insert(key, name.clone());
                            name
                        };
                        let mut fn_decl = method.decl;
                        fn_decl.name = mangled;
                        unit.functions.push(fn_decl);
                    }
                }
                Some((iface_name, iface_span)) => {
                    // Interface implementation `impl Iface for Target { ... }`
                    let Some(iface) = interface_decls.get(iface_name) else {
                        return Err(semantic(
                            "QI4703",
                            format!("unknown interface `{}`", display_type_name(iface_name)),
                            *iface_span,
                        ));
                    };
                    let Some((_, is_generic)) = concrete_types.get(&imp.target_name) else {
                        return Err(semantic(
                            "QI4703",
                            format!(
                                "cannot implement interface `{}` for unknown or non-concrete type `{}`",
                                display_type_name(iface_name),
                                display_type_name(&imp.target_name)
                            ),
                            imp.target_span,
                        ));
                    };
                    if *is_generic {
                        return Err(semantic(
                            "QI4703",
                            format!(
                                "cannot implement interface `{}` for generic template `{}`",
                                display_type_name(iface_name),
                                display_type_name(&imp.target_name)
                            ),
                            imp.target_span,
                        ));
                    }
                    let pair = (iface_name.clone(), imp.target_name.clone());
                    if registry.iface_boxers.contains_key(&pair) {
                        return Err(semantic(
                            "QI4703",
                            format!(
                                "duplicate `impl {} for {}`",
                                display_type_name(iface_name),
                                display_type_name(&imp.target_name)
                            ),
                            imp.span,
                        ));
                    }

                    let iface_methods_by_name: HashMap<&str, &InterfaceMethodDecl> = iface
                        .methods
                        .iter()
                        .map(|m| (m.name.as_str(), m))
                        .collect();
                    let mut provided: HashMap<String, String> = HashMap::new();

                    for method in imp.methods {
                        observe_semantic(observe, method.decl.span)?;
                        if !method.decl.type_params.is_empty() {
                            return Err(semantic(
                                "QI4703",
                                format!(
                                    "generic type parameters on interface method `{}` are not supported",
                                    method.decl.name
                                ),
                                method.decl.name_span,
                            ));
                        }
                        let Some(expected) = iface_methods_by_name.get(method.decl.name.as_str())
                        else {
                            return Err(semantic(
                                "QI4701",
                                format!(
                                    "method `{}` is not declared by interface `{}`",
                                    method.decl.name,
                                    display_type_name(iface_name)
                                ),
                                method.decl.name_span,
                            ));
                        };
                        if provided.contains_key(&method.decl.name) {
                            return Err(semantic(
                                "QI4703",
                                format!(
                                    "duplicate method `{}` in `impl {} for {}`",
                                    method.decl.name,
                                    display_type_name(iface_name),
                                    display_type_name(&imp.target_name)
                                ),
                                method.decl.name_span,
                            ));
                        }
                        if !method.has_self {
                            return Err(semantic(
                                "QI4702",
                                format!(
                                    "method `{}` in `impl {} for {}` must take `self` as its first parameter",
                                    method.decl.name,
                                    display_type_name(iface_name),
                                    display_type_name(&imp.target_name)
                                ),
                                method.decl.name_span,
                            ));
                        }
                        let non_self_params = &method.decl.params[1..];
                        if non_self_params.len() != expected.params.len() {
                            return Err(semantic(
                                "QI4702",
                                format!(
                                    "method `{}` in `impl {} for {}` expects {} parameter(s) (besides `self`), found {}",
                                    method.decl.name,
                                    display_type_name(iface_name),
                                    display_type_name(&imp.target_name),
                                    expected.params.len(),
                                    non_self_params.len()
                                ),
                                method.decl.name_span,
                            ));
                        }
                        for (idx, (actual_p, expected_p)) in
                            non_self_params.iter().zip(&expected.params).enumerate()
                        {
                            if !type_names_equal(&actual_p.ty, &expected_p.ty) {
                                return Err(semantic(
                                    "QI4702",
                                    format!(
                                        "parameter {} (`{}`) of `{}` does not match interface `{}`",
                                        idx + 1,
                                        actual_p.name,
                                        method.decl.name,
                                        display_type_name(iface_name)
                                    ),
                                    actual_p.span,
                                ));
                            }
                        }
                        if !return_types_equal(
                            method.decl.declared_return.as_ref(),
                            expected.declared_return.as_ref(),
                        ) {
                            return Err(semantic(
                                "QI4702",
                                format!(
                                    "return type of `{}` in `impl {} for {}` does not match interface `{}`",
                                    method.decl.name,
                                    display_type_name(iface_name),
                                    display_type_name(&imp.target_name),
                                    display_type_name(iface_name)
                                ),
                                method.decl.name_span,
                            ));
                        }

                        let mangled = format!(
                            "$qi$im${}${}${}",
                            iface_name, imp.target_name, method.decl.name
                        );
                        provided.insert(method.decl.name.clone(), mangled.clone());
                        registry
                            .iface_methods
                            .entry((imp.target_name.clone(), method.decl.name.clone()))
                            .or_default()
                            .push((iface_name.clone(), mangled.clone()));

                        let mut fn_decl = method.decl;
                        fn_decl.name = mangled;
                        unit.functions.push(fn_decl);
                    }

                    // Ensure every required interface method was implemented.
                    for required in &iface.methods {
                        if !provided.contains_key(&required.name) {
                            return Err(semantic(
                                "QI4701",
                                format!(
                                    "`impl {} for {}` is missing required method `{}`",
                                    display_type_name(iface_name),
                                    display_type_name(&imp.target_name),
                                    required.name
                                ),
                                imp.span,
                            ));
                        }
                    }

                    // Synthesize the zero-unsafe vtable boxer function:
                    //   fun $qi$box$I$T(self: T) -> I {
                    //       return I(m1: fun(p0: A0, ...) -> R { return $qi$im$I$T$m1(self, p0, ...) }, ...)
                    //   }
                    let boxer_name = format!("$qi$box${}${}", iface_name, imp.target_name);
                    let field_inits: Vec<(String, Span, Expr)> = if iface.methods.is_empty() {
                        vec![(
                            "$qi$marker".to_owned(),
                            imp.span,
                            Expr {
                                span: imp.span,
                                kind: ExprKind::Bool(true),
                            },
                        )]
                    } else {
                        iface
                            .methods
                            .iter()
                            .map(|m| {
                                let impl_fn = provided[&m.name].clone();
                                let closure_params: Vec<Param> = m
                                    .params
                                    .iter()
                                    .enumerate()
                                    .map(|(i, p)| Param {
                                        name: format!("$qi$arg{i}"),
                                        span: m.span,
                                        ty: p.ty.clone(),
                                    })
                                    .collect();
                                let mut call_args = Vec::with_capacity(m.params.len() + 1);
                                call_args.push(Expr {
                                    span: imp.span,
                                    kind: ExprKind::Ident("self".to_owned()),
                                });
                                for i in 0..m.params.len() {
                                    call_args.push(Expr {
                                        span: m.span,
                                        kind: ExprKind::Ident(format!("$qi$arg{i}")),
                                    });
                                }
                                let call_expr = Expr {
                                    span: m.span,
                                    kind: ExprKind::Call {
                                        callee: impl_fn,
                                        callee_span: m.name_span,
                                        args: call_args,
                                    },
                                };
                                let returns_unit = is_unit_return(m.declared_return.as_ref());
                                let body_stmt = if returns_unit {
                                    Stmt::Expr {
                                        span: m.span,
                                        expr: call_expr,
                                    }
                                } else {
                                    Stmt::Return {
                                        span: m.span,
                                        value: Some(call_expr),
                                    }
                                };
                                let closure_expr = Expr {
                                    span: m.span,
                                    kind: ExprKind::Closure {
                                        params: closure_params,
                                        declared_return: m.declared_return.clone(),
                                        body: Block {
                                            span: m.span,
                                            stmts: vec![body_stmt],
                                        },
                                    },
                                };
                                (m.name.clone(), m.name_span, closure_expr)
                            })
                            .collect()
                    };

                    let construct_vtable = Expr {
                        span: imp.span,
                        kind: ExprKind::StructConstruct {
                            name: iface_name.clone(),
                            name_span: *iface_span,
                            fields: field_inits,
                            base: None,
                        },
                    };
                    let boxer_fn = FnDecl {
                        name: boxer_name.clone(),
                        name_span: imp.span,
                        type_params: Vec::new(),
                        span: imp.span,
                        params: vec![Param {
                            name: "self".to_owned(),
                            span: imp.target_span,
                            ty: TypeName::Named {
                                name: imp.target_name.clone(),
                                span: imp.target_span,
                            },
                        }],
                        declared_return: Some(TypeName::Named {
                            name: iface_name.clone(),
                            span: *iface_span,
                        }),
                        body: Block {
                            span: imp.span,
                            stmts: vec![Stmt::Return {
                                span: imp.span,
                                value: Some(construct_vtable),
                            }],
                        },
                        is_private: false,
                    };
                    unit.functions.push(boxer_fn);
                    registry.iface_boxers.insert(pair, boxer_name);
                }
            }
        }
    }

    Ok((Some(lowered_units), registry))
}

pub(super) fn display_type_name(raw: &str) -> String {
    let (module, short) = crate::decode_schema_type_name(raw);
    match module {
        Some(m) => format!("{m}.{short}"),
        None => short,
    }
}

fn is_unit_return(ty: Option<&TypeName>) -> bool {
    match ty {
        None => true,
        Some(TypeName::Named { name, .. }) if name == "Unit" => true,
        _ => false,
    }
}

fn return_types_equal(a: Option<&TypeName>, b: Option<&TypeName>) -> bool {
    if is_unit_return(a) && is_unit_return(b) {
        return true;
    }
    match (a, b) {
        (Some(x), Some(y)) => type_names_equal(x, y),
        _ => false,
    }
}

fn type_names_equal(a: &TypeName, b: &TypeName) -> bool {
    match (a, b) {
        (TypeName::Int, TypeName::Int)
        | (TypeName::Float, TypeName::Float)
        | (TypeName::Bool, TypeName::Bool)
        | (TypeName::String, TypeName::String) => true,
        (TypeName::Named { name: na, .. }, TypeName::Named { name: nb, .. }) => na == nb,
        (TypeName::List { element: ea, .. }, TypeName::List { element: eb, .. }) => {
            type_names_equal(ea, eb)
        }
        (
            TypeName::Applied {
                name: na, args: aa, ..
            },
            TypeName::Applied {
                name: nb, args: ab, ..
            },
        ) => {
            na == nb
                && aa.len() == ab.len()
                && aa
                    .iter()
                    .zip(ab)
                    .all(|(x, y)| type_names_equal(x, y))
        }
        (
            TypeName::Function {
                parameters: pa,
                return_type: ra,
                ..
            },
            TypeName::Function {
                parameters: pb,
                return_type: rb,
                ..
            },
        ) => {
            pa.len() == pb.len()
                && pa.iter().zip(pb).all(|(x, y)| type_names_equal(x, y))
                && return_types_equal(ra.as_deref(), rb.as_deref())
        }
        _ => false,
    }
}
