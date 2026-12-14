//! Structural function signatures and immutable, program-owned function values.
use super::*;
use std::collections::{BTreeSet, HashSet};

pub(super) fn signature_key(ty: &TypeName) -> String {
    format!("$qi$signature${}", generics::type_key(ty))
}

pub(super) fn schema_limits() -> SchemaLimits {
    SchemaLimits {
        max_declarations: 1024,
        max_fields_per_struct: 1024,
        max_variants_per_enum: 1024,
        max_payloads_per_variant: 1024,
        max_total_members: 16_384,
        max_name_bytes: 256,
        max_total_name_bytes: 1_048_576,
        max_depth: 64,
        max_validation_work: 10_000_000,
    }
}

pub(super) fn list_schema_limits() -> ListSchemaLimits {
    ListSchemaLimits {
        max_raw_list_descriptors: 32_768,
        max_list_descriptors: 1028,
        max_combined_type_nodes: 2052,
        max_combined_type_edges: 65_536,
        max_combined_type_depth: 128,
        max_list_resolution_work: 10_000_000,
    }
}

pub(super) fn reserve_signatures<'a>(
    mentions: &[&'a TypeName],
    first_id: usize,
    names: &mut HashMap<String, u32>,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Vec<(u32, &'a TypeName)>, SemanticError> {
    let mut pending = Vec::new();
    for ty in mentions {
        observe_semantic(observe, control_span())?;
        let key = signature_key(ty);
        if !names.contains_key(&key) {
            let index = first_id
                .checked_add(pending.len())
                .ok_or_else(|| function_id_limit_error(control_span()))?;
            let id = u32::try_from(index).map_err(|_| function_id_limit_error(control_span()))?;
            names.insert(key, id);
            pending.push((id, *ty));
        }
    }
    Ok(pending)
}

pub(super) fn append_signatures(
    pending: &[(u32, &TypeName)],
    raw: &mut Vec<RawDecl>,
    names: &HashMap<String, u32>,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(), SemanticError> {
    for (id, ty) in pending {
        let TypeName::Function {
            parameters,
            return_type,
            span,
        } = ty
        else {
            unreachable!()
        };
        observe_semantic(observe, *span)?;
        let parameters = parameters
            .iter()
            .map(|ty| raw_type(ty, names))
            .collect::<Result<Vec<_>, _>>()?;
        let return_type = match return_type.as_deref() {
            None => None,
            Some(TypeName::Named { name, .. }) if name == "Unit" => None,
            Some(ty) => Some(raw_type(ty, names)?),
        };
        let mut name = format!("_qi_function_type_{id}");
        while names.contains_key(&name) {
            name.push('_');
        }
        raw.push(RawDecl {
            id: *id,
            name,
            kind: RawDeclKind::Function {
                parameters,
                return_type,
            },
        });
    }
    Ok(())
}

fn raw_value_type(ty: &Type, schema: &Schema, span: Span) -> Result<RawType, SemanticError> {
    Ok(match ty {
        Type::String => RawType::String,
        Type::Bool => RawType::Bool,
        Type::Int => RawType::Int,
        Type::Float => RawType::Float,
        Type::OptionInt => RawType::OptionInt,
        Type::ResultInt => RawType::ResultInt,
        Type::Named(id) => RawType::Named(
            schema
                .declaration(id)
                .map_err(|error| semantic("QI4102", error.to_string(), span))?
                .id,
        ),
        Type::Function(id) => RawType::Function(
            schema
                .declaration(id)
                .map_err(|error| semantic("QI4102", error.to_string(), span))?
                .id,
        ),
        Type::List(id) => RawType::List(
            schema
                .list_element(id)
                .map_err(|error| semantic("QI4102", error.to_string(), span))?,
        ),
        Type::BytesView => {
            return Err(semantic(
                "QI4603",
                "`BytesView` is a non-escaping read-only view and cannot be captured or stored in function types",
                span,
            ))
        }
        Type::Unit => {
            return Err(semantic(
                "QI4102",
                "Unit cannot be a function parameter or stored value",
                span,
            ))
        }
    })
}

impl Analyzer<'_, '_> {
    pub(super) fn intern_function_type(
        &mut self,
        parameters: &[Type],
        return_type: &Type,
        span: Span,
    ) -> Result<lyi_hir::schema::SchemaTypeId, SemanticError> {
        self.observe()?;
        if self.schema.is_none() {
            self.schema = Some(
                Schema::validate_with_lists(&[], &[], &schema_limits(), &list_schema_limits())
                    .map_err(|error| semantic("QI4102", error.to_string(), span))?,
            );
        }
        let schema = self.schema.as_ref().unwrap();
        let parameters = parameters
            .iter()
            .map(|ty| raw_value_type(ty, schema, span))
            .collect::<Result<Vec<_>, _>>()?;
        let return_type = if *return_type == Type::Unit {
            None
        } else {
            Some(raw_value_type(return_type, schema, span)?)
        };
        let id = self
            .schema
            .as_mut()
            .unwrap()
            .intern_function(
                parameters,
                return_type,
                &schema_limits(),
                &list_schema_limits(),
            )
            .map_err(|error| {
                semantic(
                    "QI4102",
                    format!("invalid function signature: {error}"),
                    span,
                )
            })?;
        self.observe()?;
        Ok(id)
    }

    pub(super) fn type_function_reference(
        &mut self,
        context: &FnContext,
        name: &str,
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        if self.application && matches!(name, "print" | "println" | "read_line") {
            return Err(semantic(
                "QI4005",
                "application output and input require the Application services",
                span,
            ));
        }
        let (target, parameters, return_type) = if let Some(index) = self.by_name.get(name).copied()
        {
            let signature = self.signatures[index].clone();
            let return_type = match signature.declared_return {
                Some(ty) => ty,
                None => self.ensure_typed(index)?,
            };
            (
                checked_function_id(index, span)?,
                signature.params,
                return_type,
            )
        } else if let Some(function) = StdlibFunction::from_name(name) {
            let parameters = (0..function.arity())
                .map(|index| {
                    function.argument_type(index).ok_or_else(|| {
                        semantic(
                            "QI4410",
                            "use a typed closure to choose this operation's argument types",
                            span,
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let return_type = function.return_type();
            let target = self.function_adapter(
                context.module,
                span,
                CallTarget::Stdlib(function),
                &parameters,
                &return_type,
            )?;
            (target, parameters, return_type)
        } else if name == "assert" {
            let parameters = vec![Type::Bool];
            let return_type = Type::Unit;
            let target = self.function_adapter(
                context.module,
                span,
                CallTarget::Builtin(Builtin::Assert),
                &parameters,
                &return_type,
            )?;
            (target, parameters, return_type)
        } else {
            return Err(semantic(
                "QI4101",
                format!(
                    "unknown function value `{name}`; overloaded operations need a typed closure"
                ),
                span,
            ));
        };
        let ty = self.intern_function_type(&parameters, &return_type, span)?;
        Ok(TypedExpr {
            span,
            ty: Type::Function(ty.clone()),
            kind: TypedExprKind::Closure {
                ty,
                target,
                captures: Vec::new(),
            },
        })
    }

    fn function_adapter(
        &mut self,
        module: ModuleId,
        span: Span,
        target: CallTarget,
        parameters: &[Type],
        return_type: &Type,
    ) -> Result<FunctionId, SemanticError> {
        let id = checked_function_id(
            self.signatures
                .len()
                .checked_add(self.comparison_helpers.len())
                .ok_or_else(|| function_id_limit_error(span))?,
            span,
        )?;
        let arguments = parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                TypedExpr::parameter(span, ParameterId::new(index as u32), ty.clone())
            })
            .collect();
        let expression = TypedExpr::call_with_type(span, return_type.clone(), target, arguments);
        let body = if *return_type == Type::Unit {
            vec![TypedStmt {
                span,
                kind: TypedStmtKind::Expression(expression),
            }]
        } else {
            vec![TypedStmt::return_value(span, expression)]
        };
        let parameters = parameters
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                TypedParameter::new(
                    ParameterId::new(index as u32),
                    format!("argument{index}"),
                    span,
                    ty.clone(),
                )
            })
            .collect();
        self.comparison_helpers.push(TypedFunction::new(
            id,
            module,
            format!("$qi$function_adapter${}", id.raw()),
            span,
            parameters,
            return_type.clone(),
            body,
        ));
        Ok(id)
    }

    pub(super) fn type_indirect_call(
        &mut self,
        context: &mut FnContext,
        callee: &Expr,
        args: &[Expr],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        // Fast path for immediately-invoked zero-arg closures (such as desugared
        // `match` expressions): call the synthesized helper directly so scalar-only
        // programs do not allocate a closure object or require a function schema.
        if args.is_empty() {
            if let ExprKind::Closure {
                params,
                declared_return: None,
                body,
            } = &callee.kind
            {
                if params.is_empty() {
                    return self.type_direct_iife(context, callee.span, body, span);
                }
            }
        }
        // Method-call dispatch for `receiver.method(args...)`:
        // 1. If receiver is a struct with a field named `method` (including
        //    interface vtable structs!), invoke the field via `CallIndirect`.
        // 2. Otherwise dispatch statically to inherent `impl Type` methods or a
        //    uniquely-matching `impl Interface for Type` method with zero closure overhead.
        if let ExprKind::FieldRead {
            value: receiver_expr,
            field: method_name,
            field_span,
        } = &callee.kind
        {
            let typed_recv = self.type_expr(context, receiver_expr)?;
            if let Type::Named(type_id) = &typed_recv.ty {
                let decl_info = self
                    .schema
                    .as_ref()
                    .and_then(|s| s.declaration(type_id).ok())
                    .map(|d| {
                        let field_match = match &d.kind {
                            RawDeclKind::Struct(fields) => fields
                                .iter()
                                .enumerate()
                                .find(|(_, f)| f.name == *method_name)
                                .map(|(idx, f)| {
                                    (idx, member_type(f.ty, self.schema.as_ref().unwrap()))
                                }),
                            _ => None,
                        };
                        (d.name.clone(), field_match)
                    });
                if let Some((canonical_name, field_match)) = decl_info {
                    if let Some((field_idx, field_ty)) = field_match {
                        self.record_field(&canonical_name, method_name, *field_span);
                        let callee_expr = TypedExpr {
                            span: callee.span,
                            ty: field_ty,
                            kind: TypedExprKind::FieldRead {
                                value: Box::new(typed_recv),
                                field: field_idx,
                                field_span: *field_span,
                            },
                        };
                        return self.type_indirect_call_typed(context, callee_expr, args, span);
                    }
                    // Look up inherent method first, then uniquely-matching interface impl method.
                    let resolved_fn = if let Some(mangled) = self
                        .traits
                        .inherent_methods
                        .get(&(canonical_name.clone(), method_name.clone()))
                    {
                        Some(mangled.clone())
                    } else if let Some(candidates) = self
                        .traits
                        .iface_methods
                        .get(&(canonical_name.clone(), method_name.clone()))
                    {
                        if candidates.len() == 1 {
                            Some(candidates[0].1.clone())
                        } else {
                            let names = candidates
                                .iter()
                                .map(|(iface, _)| traits::display_type_name(iface))
                                .collect::<Vec<_>>()
                                .join("`, `");
                            return Err(semantic(
                                "QI4705",
                                format!(
                                    "ambiguous method `{method_name}` on `{}` (implemented by interfaces `{names}`); disambiguate with `Interface::from(value).{method_name}(...)`",
                                    traits::display_type_name(&canonical_name)
                                ),
                                *field_span,
                            ));
                        }
                    } else {
                        None
                    };
                    if let Some(mangled) = resolved_fn {
                        return self.type_method_call(
                            context,
                            typed_recv,
                            &mangled,
                            method_name,
                            *field_span,
                            args,
                            span,
                        );
                    }
                    return Err(semantic(
                        "QI4101",
                        format!(
                            "unknown field or method `{method_name}` on `{}`",
                            traits::display_type_name(&canonical_name)
                        ),
                        *field_span,
                    ));
                }
            }
            if typed_recv.ty == Type::BytesView {
                if let Some(result) = self.type_bytes_view_method(
                    context,
                    typed_recv.clone(),
                    method_name,
                    *field_span,
                    args,
                    span,
                )? {
                    return Ok(result);
                }
            }
            if typed_recv.ty == Type::String {
                if let Some(result) = self.type_string_method(
                    context,
                    typed_recv.clone(),
                    method_name,
                    *field_span,
                    args,
                    span,
                )? {
                    return Ok(result);
                }
            }
            if let Type::List(list_id) = typed_recv.ty.clone() {
                if let Some(result) = self.type_list_method(
                    context,
                    typed_recv.clone(),
                    list_id,
                    method_name,
                    *field_span,
                    args,
                    span,
                )? {
                    return Ok(result);
                }
            }
            return Err(semantic(
                "QI4102",
                format!(
                    "cannot call method `{method_name}` on value of type {}",
                    typed_recv.ty.name()
                ),
                *field_span,
            ));
        }
        let callee = self.type_expr(context, callee)?;
        self.type_indirect_call_typed(context, callee, args, span)
    }

    #[allow(clippy::too_many_arguments)]
    fn type_bytes_view_method(
        &mut self,
        context: &mut FnContext,
        recv: TypedExpr,
        method: &str,
        _method_span: Span,
        args: &[Expr],
        span: Span,
    ) -> Result<Option<TypedExpr>, SemanticError> {
        match method {
            "len" => {
                if !args.is_empty() {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `len` on BytesView takes 0 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                Ok(Some(TypedExpr::view_len(span, recv)))
            }
            "is_empty" => {
                if !args.is_empty() {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `is_empty` on BytesView takes 0 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                Ok(Some(TypedExpr::binary(
                    span,
                    BinaryOperator::Equal,
                    TypedExpr::view_len(span, recv),
                    TypedExpr::integer(span, 0),
                )))
            }
            "byte_at" => {
                if args.len() != 1 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `byte_at` on BytesView takes 1 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let before = context.pending_stmts.len();
                let idx = self.type_expr(context, &args[0])?;
                let mut prev = vec![recv];
                if context.pending_stmts.len() > before {
                    self.spill_earlier_exprs(context, before, &mut prev);
                }
                let recv = prev.pop().unwrap();
                if idx.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        format!(
                            "method `byte_at` on BytesView expects Int argument, found {}",
                            idx.ty.name()
                        ),
                        args[0].span,
                    ));
                }
                Ok(Some(TypedExpr::load_view_u8(span, recv, idx)))
            }
            "contains" => {
                if args.len() != 1 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `contains` on BytesView takes 1 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let ExprKind::Str(lit) = &args[0].kind else {
                    return Err(semantic(
                        "QI4102",
                        "method `contains` on BytesView requires a compile-time String literal pattern (for zero-alloc .rodata_tbl DFA lowering)",
                        args[0].span,
                    ));
                };
                if lit.is_empty() {
                    return Ok(Some(TypedExpr::boolean(span, true)));
                }
                let table_id = self
                    .intern_rodata_ac_table(&[lit.as_str()], span)?;
                Ok(Some(TypedExpr::scan_rodata_ac(span, table_id, recv)))
            }
            _ => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn type_string_method(
        &mut self,
        context: &mut FnContext,
        recv: TypedExpr,
        method: &str,
        _method_span: Span,
        args: &[Expr],
        span: Span,
    ) -> Result<Option<TypedExpr>, SemanticError> {
        let std_unary = |f: StdlibFunction, ret: Type| -> Result<Option<TypedExpr>, SemanticError> {
            if !args.is_empty() {
                return Err(semantic(
                    "QI4006",
                    format!(
                        "method `{method}` on String takes 0 argument(s), found {}",
                        args.len()
                    ),
                    span,
                ));
            }
            Ok(Some(TypedExpr::call_with_type(
                span,
                ret,
                CallTarget::Stdlib(f),
                vec![recv.clone()],
            )))
        };
        match method {
            "len" => std_unary(StdlibFunction::StringLength, Type::Int),
            "is_empty" => std_unary(StdlibFunction::StringIsEmpty, Type::Bool),
            "upper" | "to_upper" | "to_upper_ascii" => {
                std_unary(StdlibFunction::StringToUpperAscii, Type::String)
            }
            "lower" | "to_lower" | "to_lower_ascii" => {
                std_unary(StdlibFunction::StringToLowerAscii, Type::String)
            }
            "trim" | "trim_ascii" => std_unary(StdlibFunction::StringTrimAscii, Type::String),
            "contains" | "equals" | "starts_with" | "ends_with" => {
                if args.len() != 1 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `{method}` on String takes 1 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let before = context.pending_stmts.len();
                let arg = self.type_expr(context, &args[0])?;
                let mut prev = vec![recv];
                if context.pending_stmts.len() > before {
                    self.spill_earlier_exprs(context, before, &mut prev);
                }
                let recv = prev.pop().unwrap();
                if arg.ty != Type::String {
                    return Err(semantic(
                        "QI4102",
                        format!(
                            "method `{method}` on String expects String argument, found {}",
                            arg.ty.name()
                        ),
                        args[0].span,
                    ));
                }
                match method {
                    "contains" => Ok(Some(TypedExpr::call_with_type(
                        span,
                        Type::Bool,
                        CallTarget::Stdlib(StdlibFunction::StringContains),
                        vec![recv, arg],
                    ))),
                    "equals" => Ok(Some(TypedExpr::call_with_type(
                        span,
                        Type::Bool,
                        CallTarget::Stdlib(StdlibFunction::StringEquals),
                        vec![recv, arg],
                    ))),
                    "starts_with" => {
                        let idx = TypedExpr::call_with_type(
                            span,
                            Type::Int,
                            CallTarget::Stdlib(StdlibFunction::StringIndexOf),
                            vec![recv, arg, TypedExpr::integer(span, 0)],
                        );
                        Ok(Some(TypedExpr::binary(
                            span,
                            BinaryOperator::Equal,
                            idx,
                            TypedExpr::integer(span, 0),
                        )))
                    }
                    "ends_with" => {
                        let s_id = LocalId::new(context.next_local);
                        context.next_local += 1;
                        context.locals.push(TypedLocal::new(
                            s_id,
                            format!("$qi$ew_s${}", s_id.raw()),
                            span,
                            Type::String,
                        ));
                        context.pending_stmts.push(TypedStmt::let_binding(span, s_id, recv));

                        let t_id = LocalId::new(context.next_local);
                        context.next_local += 1;
                        context.locals.push(TypedLocal::new(
                            t_id,
                            format!("$qi$ew_t${}", t_id.raw()),
                            span,
                            Type::String,
                        ));
                        context.pending_stmts.push(TypedStmt::let_binding(span, t_id, arg));

                        let sl_id = LocalId::new(context.next_local);
                        context.next_local += 1;
                        context.locals.push(TypedLocal::new(
                            sl_id,
                            format!("$qi$ew_sl${}", sl_id.raw()),
                            span,
                            Type::Int,
                        ));
                        context.pending_stmts.push(TypedStmt::let_binding(
                            span,
                            sl_id,
                            TypedExpr::call_with_type(
                                span,
                                Type::Int,
                                CallTarget::Stdlib(StdlibFunction::StringLength),
                                vec![TypedExpr::local(span, s_id, Type::String)],
                            ),
                        ));

                        let tl_id = LocalId::new(context.next_local);
                        context.next_local += 1;
                        context.locals.push(TypedLocal::new(
                            tl_id,
                            format!("$qi$ew_tl${}", tl_id.raw()),
                            span,
                            Type::Int,
                        ));
                        context.pending_stmts.push(TypedStmt::let_binding(
                            span,
                            tl_id,
                            TypedExpr::call_with_type(
                                span,
                                Type::Int,
                                CallTarget::Stdlib(StdlibFunction::StringLength),
                                vec![TypedExpr::local(span, t_id, Type::String)],
                            ),
                        ));

                        let sl = TypedExpr::local(span, sl_id, Type::Int);
                        let tl = TypedExpr::local(span, tl_id, Type::Int);
                        let ge = TypedExpr::binary(
                            span,
                            BinaryOperator::GreaterOrEqual,
                            sl.clone(),
                            tl.clone(),
                        );
                        let start = TypedExpr::binary(span, BinaryOperator::Subtract, sl.clone(), tl);
                        let tail = TypedExpr::call_with_type(
                            span,
                            Type::String,
                            CallTarget::Stdlib(StdlibFunction::StringSliceChars),
                            vec![TypedExpr::local(span, s_id, Type::String), start, sl],
                        );
                        let eq = TypedExpr::call_with_type(
                            span,
                            Type::Bool,
                            CallTarget::Stdlib(StdlibFunction::StringEquals),
                            vec![tail, TypedExpr::local(span, t_id, Type::String)],
                        );
                        let res_id = LocalId::new(context.next_local);
                        context.next_local += 1;
                        context.locals.push(TypedLocal::new(
                            res_id,
                            format!("$qi$ew_r${}", res_id.raw()),
                            span,
                            Type::Bool,
                        ));
                        context.pending_stmts.push(TypedStmt::let_binding(
                            span,
                            res_id,
                            TypedExpr::boolean(span, false),
                        ));
                        context.pending_stmts.push(TypedStmt::conditional(
                            span,
                            ge,
                            TypedBlock::new(span, vec![TypedStmt::let_binding(span, res_id, eq)]),
                            None,
                        ));
                        Ok(Some(TypedExpr::local(span, res_id, Type::Bool)))
                    }
                    _ => unreachable!(),
                }
            }
            "char_at" => {
                if args.len() != 1 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `char_at` on String takes 1 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let before = context.pending_stmts.len();
                let idx = self.type_expr(context, &args[0])?;
                let mut prev = vec![recv];
                if context.pending_stmts.len() > before {
                    self.spill_earlier_exprs(context, before, &mut prev);
                }
                let recv = prev.pop().unwrap();
                if idx.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        format!("method `char_at` expects Int index, found {}", idx.ty.name()),
                        args[0].span,
                    ));
                }
                Ok(Some(TypedExpr::call_with_type(
                    span,
                    Type::Int,
                    CallTarget::Stdlib(StdlibFunction::StringCharAt),
                    vec![recv, idx],
                )))
            }
            "index_of" => {
                if args.is_empty() || args.len() > 2 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `index_of` on String takes 1 or 2 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let mut evals = vec![recv];
                let mut typed_args = Vec::with_capacity(args.len());
                for arg in args {
                    let before = context.pending_stmts.len();
                    let val = self.type_expr(context, arg)?;
                    if context.pending_stmts.len() > before {
                        self.spill_earlier_exprs(context, before, &mut evals);
                        self.spill_earlier_exprs(context, before, &mut typed_args);
                    }
                    typed_args.push(val);
                }
                let recv = evals.pop().unwrap();
                if typed_args[0].ty != Type::String {
                    return Err(semantic(
                        "QI4102",
                        format!(
                            "method `index_of` expects String needle, found {}",
                            typed_args[0].ty.name()
                        ),
                        args[0].span,
                    ));
                }
                let from = if typed_args.len() == 2 {
                    if typed_args[1].ty != Type::Int {
                        return Err(semantic(
                            "QI4102",
                            format!(
                                "method `index_of` expects Int start index, found {}",
                                typed_args[1].ty.name()
                            ),
                            args[1].span,
                        ));
                    }
                    typed_args.pop().unwrap()
                } else {
                    TypedExpr::integer(span, 0)
                };
                let needle = typed_args.pop().unwrap();
                Ok(Some(TypedExpr::call_with_type(
                    span,
                    Type::Int,
                    CallTarget::Stdlib(StdlibFunction::StringIndexOf),
                    vec![recv, needle, from],
                )))
            }
            "slice" => {
                if args.len() != 2 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `slice` on String takes 2 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let mut evals = vec![recv];
                let mut typed_args = Vec::with_capacity(2);
                for arg in args {
                    let before = context.pending_stmts.len();
                    let val = self.type_expr(context, arg)?;
                    if context.pending_stmts.len() > before {
                        self.spill_earlier_exprs(context, before, &mut evals);
                        self.spill_earlier_exprs(context, before, &mut typed_args);
                    }
                    typed_args.push(val);
                }
                let recv = evals.pop().unwrap();
                if typed_args[0].ty != Type::Int || typed_args[1].ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        "method `slice` on String expects two Int indices",
                        span,
                    ));
                }
                let end = typed_args.pop().unwrap();
                let start = typed_args.pop().unwrap();
                Ok(Some(TypedExpr::call_with_type(
                    span,
                    Type::String,
                    CallTarget::Stdlib(StdlibFunction::StringSliceChars),
                    vec![recv, start, end],
                )))
            }
            _ => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn type_list_method(
        &mut self,
        context: &mut FnContext,
        recv: TypedExpr,
        list_id: lyi_hir::schema::ListTypeId,
        method: &str,
        _method_span: Span,
        args: &[Expr],
        span: Span,
    ) -> Result<Option<TypedExpr>, SemanticError> {
        let elem_ty = {
            let schema = self.schema.as_ref().unwrap();
            list_element_type(schema.list_element(&list_id).unwrap(), schema)
        };
        match method {
            "len" => {
                if !args.is_empty() {
                    return Err(semantic(
                        "QI4006",
                        format!("method `len` on List takes 0 argument(s), found {}", args.len()),
                        span,
                    ));
                }
                Ok(Some(TypedExpr {
                    span,
                    ty: Type::Int,
                    kind: TypedExprKind::ListLength {
                        ty: list_id,
                        value: Box::new(recv),
                    },
                }))
            }
            "is_empty" => {
                if !args.is_empty() {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `is_empty` on List takes 0 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let len = TypedExpr {
                    span,
                    ty: Type::Int,
                    kind: TypedExprKind::ListLength {
                        ty: list_id,
                        value: Box::new(recv),
                    },
                };
                Ok(Some(TypedExpr::binary(
                    span,
                    BinaryOperator::Equal,
                    len,
                    TypedExpr::integer(span, 0),
                )))
            }
            "push" | "append" => {
                if args.len() != 1 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `{method}` on List takes 1 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let before = context.pending_stmts.len();
                let item = self.type_expr(context, &args[0])?;
                let mut prev = vec![recv];
                if context.pending_stmts.len() > before {
                    self.spill_earlier_exprs(context, before, &mut prev);
                }
                let recv = prev.pop().unwrap();
                let item = self.coerce_to_expected(item, &elem_ty, args[0].span)?;
                if item.ty != elem_ty {
                    return Err(semantic(
                        "QI4102",
                        format!(
                            "method `{method}` expects List element type {}, found {}",
                            elem_ty.name(),
                            item.ty.name()
                        ),
                        args[0].span,
                    ));
                }
                Ok(Some(TypedExpr {
                    span,
                    ty: Type::List(list_id.clone()),
                    kind: TypedExprKind::ListAppend {
                        ty: list_id,
                        value: Box::new(recv),
                        item: Box::new(item),
                    },
                }))
            }
            "get" | "remove" => {
                if args.len() != 1 {
                    return Err(semantic(
                        "QI4006",
                        format!(
                            "method `{method}` on List takes 1 argument(s), found {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let before = context.pending_stmts.len();
                let index = self.type_expr(context, &args[0])?;
                let mut prev = vec![recv];
                if context.pending_stmts.len() > before {
                    self.spill_earlier_exprs(context, before, &mut prev);
                }
                let recv = prev.pop().unwrap();
                if index.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        format!(
                            "method `{method}` expects Int index, found {}",
                            index.ty.name()
                        ),
                        args[0].span,
                    ));
                }
                if method == "get" {
                    Ok(Some(TypedExpr {
                        span,
                        ty: elem_ty,
                        kind: TypedExprKind::ListGet {
                            ty: list_id,
                            value: Box::new(recv),
                            index: Box::new(index),
                        },
                    }))
                } else {
                    Ok(Some(TypedExpr {
                        span,
                        ty: Type::List(list_id.clone()),
                        kind: TypedExprKind::ListRemove {
                            ty: list_id,
                            value: Box::new(recv),
                            index: Box::new(index),
                        },
                    }))
                }
            }
            "set" => {
                if args.len() != 2 {
                    return Err(semantic(
                        "QI4006",
                        format!("method `set` on List takes 2 argument(s), found {}", args.len()),
                        span,
                    ));
                }
                let mut evals = vec![recv];
                let mut typed_args = Vec::with_capacity(2);
                for arg in args {
                    let before = context.pending_stmts.len();
                    let val = self.type_expr(context, arg)?;
                    if context.pending_stmts.len() > before {
                        self.spill_earlier_exprs(context, before, &mut evals);
                        self.spill_earlier_exprs(context, before, &mut typed_args);
                    }
                    typed_args.push(val);
                }
                let recv = evals.pop().unwrap();
                let item = typed_args.pop().unwrap();
                let index = typed_args.pop().unwrap();
                if index.ty != Type::Int {
                    return Err(semantic(
                        "QI4102",
                        format!("method `set` expects Int index, found {}", index.ty.name()),
                        args[0].span,
                    ));
                }
                let item = self.coerce_to_expected(item, &elem_ty, args[1].span)?;
                if item.ty != elem_ty {
                    return Err(semantic(
                        "QI4102",
                        format!(
                            "method `set` expects List element type {}, found {}",
                            elem_ty.name(),
                            item.ty.name()
                        ),
                        args[1].span,
                    ));
                }
                Ok(Some(TypedExpr {
                    span,
                    ty: Type::List(list_id.clone()),
                    kind: TypedExprKind::ListSet {
                        ty: list_id,
                        value: Box::new(recv),
                        index: Box::new(index),
                        item: Box::new(item),
                    },
                }))
            }
            _ => Ok(None),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn type_method_call(
        &mut self,
        context: &mut FnContext,
        receiver: TypedExpr,
        mangled_callee: &str,
        method_name: &str,
        method_span: Span,
        args: &[Expr],
        call_span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let index = *self.by_name.get(mangled_callee).ok_or_else(|| {
            semantic(
                "QI4004",
                format!("unknown method `{method_name}`"),
                method_span,
            )
        })?;
        let sig = self.signatures[index].clone();
        let expected_non_self = sig.params.len().saturating_sub(1);
        if args.len() != expected_non_self {
            return Err(SemanticError {
                code: "QI4006",
                message: format!(
                    "method `{method_name}` takes {expected_non_self} argument(s), found {}",
                    args.len()
                ),
                span: call_span,
            });
        }
        let mut typed_args = Vec::with_capacity(args.len() + 1);
        typed_args.push(receiver);
        for (pos, arg) in args.iter().enumerate() {
            let before = context.pending_stmts.len();
            let typed = self.type_expr(context, arg)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_exprs(context, before, &mut typed_args);
            }
            let expected_ty = &sig.params[pos + 1];
            let typed = self.coerce_to_expected(typed, expected_ty, arg.span)?;
            if typed.ty != *expected_ty {
                return Err(SemanticError {
                    code: "QI4102",
                    message: format!(
                        "argument {} of method `{method_name}` must be {}, found {}",
                        pos + 1,
                        expected_ty.name(),
                        typed.ty.name()
                    ),
                    span: arg.span,
                });
            }
            typed_args.push(typed);
        }
        let return_type = match sig.declared_return {
            Some(declared) => declared,
            None => self.ensure_typed(index)?,
        };
        Ok(TypedExpr::call_with_type(
            call_span,
            return_type,
            CallTarget::Function(FunctionId::new(index as u32)),
            typed_args,
        ))
    }

    fn type_indirect_call_typed(
        &mut self,
        context: &mut FnContext,
        mut callee: TypedExpr,
        args: &[Expr],
        span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let Type::Function(ty) = &callee.ty else {
            return Err(semantic(
                "QI4102",
                "called value must have a function type",
                callee.span,
            ));
        };
        let schema = self.schema.as_ref().unwrap();
        let (parameters, result) = schema
            .function_signature(ty)
            .map_err(|error| semantic("QI4102", error.to_string(), span))?;
        let parameters = parameters
            .iter()
            .map(|ty| member_type(*ty, schema))
            .collect::<Vec<_>>();
        let return_type = result
            .map(|ty| member_type(ty, schema))
            .unwrap_or(Type::Unit);
        if parameters.len() != args.len() {
            return Err(semantic(
                "QI4006",
                format!(
                    "function value takes {} arguments, found {}",
                    parameters.len(),
                    args.len()
                ),
                span,
            ));
        }
        let mut arguments: Vec<TypedExpr> = Vec::with_capacity(args.len());
        for (argument, expected) in args.iter().zip(parameters) {
            let before = context.pending_stmts.len();
            let value = self.type_expr(context, argument)?;
            if context.pending_stmts.len() > before {
                self.spill_earlier_expr(context, before, &mut callee);
                self.spill_earlier_exprs(context, before, &mut arguments);
            }
            let value = self.coerce_to_expected(value, &expected, argument.span)?;
            if value.ty != expected {
                return Err(semantic(
                    "QI4102",
                    format!(
                        "function argument must be {}, found {}",
                        expected.name(),
                        value.ty.name()
                    ),
                    argument.span,
                ));
            }
            arguments.push(value);
        }
        Ok(TypedExpr {
            span,
            ty: return_type,
            kind: TypedExprKind::CallIndirect {
                callee: Box::new(callee),
                arguments,
            },
        })
    }

    pub(super) fn type_closure_value(
        &mut self,
        context: &FnContext,
        expression: &Expr,
    ) -> Result<TypedExpr, SemanticError> {
        let ExprKind::Closure {
            params,
            declared_return,
            body,
        } = &expression.kind
        else {
            unreachable!()
        };
        let mut free = BTreeSet::new();
        let bound = params
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect();
        closures::collect_free_block(body, &bound, &mut free, self.observe)?;
        let mut nested = FnContext {
            module: context.module,
            params: Vec::new(),
            capture_definitions: HashMap::new(),
            locals: Vec::new(),
            next_local: 0,
            scopes: vec![HashMap::new()],
            return_type: declared_return
                .as_ref()
                .map(|ty| resolve_type(ty, self.schema.as_ref(), &self.type_names))
                .transpose()?,
            loop_depth: 0,
            pending_stmts: Vec::new(),
            yield_targets: Vec::new(),
        };
        let mut captures = Vec::new();
        for name in free {
            self.observe()?;
            let Some((binding, ty)) = self.lookup(context, &name) else {
                continue;
            };
            if ty == Type::BytesView {
                return Err(semantic(
                    "QI4603",
                    format!(
                        "closure cannot capture non-escaping `BytesView` `{name}`"
                    ),
                    expression.span,
                ));
            }
            let value = match binding {
                Binding::Param(id) => TypedExpr::parameter(expression.span, id, ty.clone()),
                Binding::Local(id) | Binding::Pattern(id) => {
                    TypedExpr::local(expression.span, id, ty.clone())
                }
            };
            let id = ParameterId::new(nested.params.len() as u32);
            if self.definitions.is_some() {
                nested
                    .capture_definitions
                    .insert(id, Self::binding_definition(context, binding));
            }
            nested
                .params
                .push(TypedParameter::new(id, &name, expression.span, ty.clone()));
            nested.scopes[0].insert(name, (Binding::Param(id), ty));
            captures.push(value);
        }
        let mut parameters = Vec::new();
        for parameter in params {
            if is_reserved_name(&parameter.name) || nested.scopes[0].contains_key(&parameter.name) {
                return Err(semantic(
                    "QI4104",
                    "duplicate or reserved closure parameter",
                    parameter.span,
                ));
            }
            let ty = resolve_type(&parameter.ty, self.schema.as_ref(), &self.type_names)?;
            if ty == Type::BytesView {
                return Err(semantic(
                    "QI4603",
                    "`BytesView` is a non-escaping read-only view and cannot be a closure parameter",
                    parameter.span,
                ));
            }
            if ty == Type::Unit {
                return Err(semantic(
                    "QI4102",
                    "Unit cannot be a closure parameter",
                    parameter.span,
                ));
            }
            let id = ParameterId::new(nested.params.len() as u32);
            nested.params.push(TypedParameter::new(
                id,
                &parameter.name,
                parameter.span,
                ty.clone(),
            ));
            nested.scopes[0].insert(parameter.name.clone(), (Binding::Param(id), ty.clone()));
            self.record_definition(parameter.span, parameter.span);
            self.record_binding_type(parameter.span, &ty, false);
            parameters.push(ty);
        }
        let slot = self.comparison_helpers.len();
        let target = checked_function_id(
            self.signatures
                .len()
                .checked_add(slot)
                .ok_or_else(|| function_id_limit_error(expression.span))?,
            expression.span,
        )?;
        self.comparison_helpers.push(TypedFunction::new(
            target,
            context.module,
            format!("$qi$closure${}", target.raw()),
            expression.span,
            Vec::new(),
            Type::Unit,
            Vec::new(),
        ));
        let statements = self.type_stmts(&mut nested, &body.stmts)?;
        let return_type = nested.return_type.unwrap_or(Type::Unit);
        if return_type != Type::Unit && !block_returns(&body.stmts) {
            return Err(semantic(
                "QI4108",
                "every reachable closure path must return its value",
                body.span,
            ));
        }
        self.comparison_helpers[slot] = TypedFunction::with_locals(
            target,
            context.module,
            format!("$qi$closure${}", target.raw()),
            expression.span,
            nested.params,
            nested.locals,
            return_type.clone(),
            statements,
        );
        let ty = self.intern_function_type(&parameters, &return_type, expression.span)?;
        Ok(TypedExpr {
            span: expression.span,
            ty: Type::Function(ty.clone()),
            kind: TypedExprKind::Closure {
                ty,
                target,
                captures,
            },
        })
    }

    fn type_direct_iife(
        &mut self,
        context: &FnContext,
        closure_span: Span,
        body: &Block,
        call_span: Span,
    ) -> Result<TypedExpr, SemanticError> {
        let mut free = BTreeSet::new();
        let bound = HashSet::new();
        closures::collect_free_block(body, &bound, &mut free, self.observe)?;
        let mut nested = FnContext {
            module: context.module,
            params: Vec::new(),
            capture_definitions: HashMap::new(),
            locals: Vec::new(),
            next_local: 0,
            scopes: vec![HashMap::new()],
            return_type: None,
            loop_depth: 0,
            pending_stmts: Vec::new(),
            yield_targets: Vec::new(),
        };
        let mut captures = Vec::new();
        for name in free {
            self.observe()?;
            let Some((binding, ty)) = self.lookup(context, &name) else {
                continue;
            };
            let value = match binding {
                Binding::Param(id) => TypedExpr::parameter(closure_span, id, ty.clone()),
                Binding::Local(id) | Binding::Pattern(id) => {
                    TypedExpr::local(closure_span, id, ty.clone())
                }
            };
            let id = ParameterId::new(nested.params.len() as u32);
            if self.definitions.is_some() {
                nested
                    .capture_definitions
                    .insert(id, Self::binding_definition(context, binding));
            }
            nested
                .params
                .push(TypedParameter::new(id, &name, closure_span, ty.clone()));
            nested.scopes[0].insert(name, (Binding::Param(id), ty));
            captures.push(value);
        }
        let slot = self.comparison_helpers.len();
        let target = checked_function_id(
            self.signatures
                .len()
                .checked_add(slot)
                .ok_or_else(|| function_id_limit_error(closure_span))?,
            closure_span,
        )?;
        self.comparison_helpers.push(TypedFunction::new(
            target,
            context.module,
            format!("$qi$iife${}", target.raw()),
            closure_span,
            Vec::new(),
            Type::Unit,
            Vec::new(),
        ));
        let statements = self.type_stmts(&mut nested, &body.stmts)?;
        let return_type = nested.return_type.unwrap_or(Type::Unit);
        if return_type != Type::Unit && !block_returns(&body.stmts) {
            return Err(semantic(
                "QI4108",
                "every reachable match arm must produce a value",
                body.span,
            ));
        }
        self.comparison_helpers[slot] = TypedFunction::with_locals(
            target,
            context.module,
            format!("$qi$iife${}", target.raw()),
            closure_span,
            nested.params,
            nested.locals,
            return_type.clone(),
            statements,
        );
        Ok(TypedExpr::call_with_type(
            call_span,
            return_type,
            CallTarget::Function(target),
            captures,
        ))
    }
}
