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
        let mut callee = self.type_expr(context, callee)?;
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
