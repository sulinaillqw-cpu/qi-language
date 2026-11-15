//! Boolean and aggregate operators expressed through the existing typed IR.
use super::*;

impl Analyzer<'_, '_> {
    pub(super) fn short_circuit_call(
        &mut self,
        module: ModuleId,
        span: Span,
        op: BinOp,
        left: TypedExpr,
        mut right: TypedExpr,
    ) -> Result<TypedExpr, SemanticError> {
        let mut captures = Vec::new();
        capture_expression(&mut right, &mut captures, &mut HashMap::new(), self.observe)?;
        let next = self
            .signatures
            .len()
            .checked_add(self.comparison_helpers.len())
            .ok_or_else(|| function_id_limit_error(span))?;
        let id = checked_function_id(next, span)?;
        let mut parameters = vec![TypedParameter::new(
            ParameterId::new(0),
            "left",
            span,
            Type::Bool,
        )];
        let mut arguments = vec![left];
        for (index, (_, value)) in captures.into_iter().enumerate() {
            parameters.push(TypedParameter::new(
                ParameterId::new(index as u32 + 1),
                format!("capture{index}"),
                value.span,
                value.ty.clone(),
            ));
            arguments.push(value);
        }
        let condition = TypedExpr::parameter(span, ParameterId::new(0), Type::Bool);
        let (then_value, else_value) = if op == BinOp::And {
            (right, TypedExpr::boolean(span, false))
        } else {
            (TypedExpr::boolean(span, true), right)
        };
        let body = vec![TypedStmt::conditional(
            span,
            condition,
            TypedBlock::new(span, vec![TypedStmt::return_value(span, then_value)]),
            Some(TypedBlock::new(
                span,
                vec![TypedStmt::return_value(span, else_value)],
            )),
        )];
        self.comparison_helpers.push(TypedFunction::new(
            id,
            module,
            format!("$qi$logical${}", id.raw()),
            span,
            parameters,
            Type::Bool,
            body,
        ));
        Ok(TypedExpr::call_with_type(
            span,
            Type::Bool,
            CallTarget::Function(id),
            arguments,
        ))
    }

    pub(super) fn aggregate_equality_call(
        &mut self,
        module: ModuleId,
        span: Span,
        left: TypedExpr,
        right: TypedExpr,
    ) -> Result<TypedExpr, SemanticError> {
        self.equality_expression(module, span, left, right, &mut Vec::new())
    }

    fn equality_expression(
        &mut self,
        module: ModuleId,
        span: Span,
        left: TypedExpr,
        right: TypedExpr,
        helpers: &mut Vec<(Type, FunctionId)>,
    ) -> Result<TypedExpr, SemanticError> {
        self.observe()?;
        let ty = left.ty.clone();
        match &ty {
            Type::Float => {
                return Ok(TypedExpr::binary(
                    span,
                    BinaryOperator::FloatEqual,
                    left,
                    right,
                ))
            }
            Type::Int => return Ok(TypedExpr::binary(span, BinaryOperator::Equal, left, right)),
            Type::String => {
                return Ok(TypedExpr::call_with_type(
                    span,
                    Type::Bool,
                    CallTarget::Stdlib(StdlibFunction::StringEquals),
                    vec![left, right],
                ))
            }
            Type::Bool => {
                return self.comparison_helper_call(
                    module,
                    span,
                    ComparisonHelper::Equal,
                    vec![left, right],
                )
            }
            Type::Named(_) | Type::List(_) => {}
            _ => {
                return Err(semantic(
                    "QI4201",
                    "this value type does not support structural equality",
                    span,
                ))
            }
        }
        if let Some((_, id)) = helpers.iter().find(|(candidate, _)| *candidate == ty) {
            return Ok(TypedExpr::call_with_type(
                span,
                Type::Bool,
                CallTarget::Function(*id),
                vec![left, right],
            ));
        }
        let slot = self.comparison_helpers.len();
        let next = self
            .signatures
            .len()
            .checked_add(slot)
            .ok_or_else(|| function_id_limit_error(span))?;
        let id = checked_function_id(next, span)?;
        let parameters = vec![
            TypedParameter::new(ParameterId::new(0), "left", span, ty.clone()),
            TypedParameter::new(ParameterId::new(1), "right", span, ty.clone()),
        ];
        // Reserve this identity before building helpers for member types.
        self.comparison_helpers.push(TypedFunction::new(
            id,
            module,
            format!("$qi$aggregate_eq${}", id.raw()),
            span,
            parameters.clone(),
            Type::Bool,
            Vec::new(),
        ));
        helpers.push((ty.clone(), id));
        let parameter = |raw| TypedExpr::parameter(span, ParameterId::new(raw), ty.clone());
        let mut locals = Vec::new();
        let body = match &ty {
            Type::Named(named) => {
                let declaration = self
                    .schema
                    .as_ref()
                    .unwrap()
                    .declaration(named)
                    .unwrap()
                    .clone();
                match declaration.kind {
                    RawDeclKind::Function { .. } => {
                        return Err(semantic(
                            "QI4201",
                            "function values do not support equality",
                            span,
                        ))
                    }
                    RawDeclKind::Struct(fields) => {
                        if declaration.name.starts_with("_qi_generic_type_map_") {
                            let body = self.map_equality_body(
                                module,
                                span,
                                &ty,
                                &fields,
                                &mut locals,
                                helpers,
                            )?;
                            self.comparison_helpers[slot] = TypedFunction::with_locals(
                                id,
                                module,
                                format!("$qi$aggregate_eq${}", id.raw()),
                                span,
                                parameters,
                                locals,
                                Type::Bool,
                                body,
                            );
                            return Ok(TypedExpr::call_with_type(
                                span,
                                Type::Bool,
                                CallTarget::Function(id),
                                vec![left, right],
                            ));
                        }
                        let mut body = Vec::new();
                        for (index, field) in fields.iter().enumerate() {
                            let field_type = member_type(field.ty, self.schema.as_ref().unwrap());
                            let read = |raw| TypedExpr {
                                span,
                                ty: field_type.clone(),
                                kind: TypedExprKind::FieldRead {
                                    value: Box::new(parameter(raw)),
                                    field: index,
                                    field_span: span,
                                },
                            };
                            let equal =
                                self.equality_expression(module, span, read(0), read(1), helpers)?;
                            body.push(reject_unequal(span, equal));
                        }
                        body.push(return_boolean(span, true));
                        body
                    }
                    RawDeclKind::Enum(variants) => {
                        let mut arms = Vec::new();
                        for (variant, declaration) in variants.iter().enumerate() {
                            let mut left_bindings = Vec::new();
                            let mut right_bindings = Vec::new();
                            let mut body = Vec::new();
                            for (payload, raw_type) in declaration.payloads.iter().enumerate() {
                                let payload_type =
                                    member_type(*raw_type, self.schema.as_ref().unwrap());
                                let first = LocalId::new(locals.len() as u32);
                                let second = LocalId::new(locals.len() as u32 + 1);
                                locals.push(TypedLocal::pattern(
                                    first,
                                    format!("left{}", first.raw()),
                                    span,
                                    payload_type.clone(),
                                    named.clone(),
                                    variant,
                                    payload,
                                ));
                                locals.push(TypedLocal::pattern(
                                    second,
                                    format!("right{}", second.raw()),
                                    span,
                                    payload_type.clone(),
                                    named.clone(),
                                    variant,
                                    payload,
                                ));
                                left_bindings.push(Some(first));
                                right_bindings.push(Some(second));
                                let equal = self.equality_expression(
                                    module,
                                    span,
                                    TypedExpr::local(span, first, payload_type.clone()),
                                    TypedExpr::local(span, second, payload_type),
                                    helpers,
                                )?;
                                body.push(reject_unequal(span, equal));
                            }
                            body.push(return_boolean(span, true));
                            let mut right_arms = vec![TypedMatchArm {
                                span,
                                pattern: TypedMatchPattern::Variant {
                                    variant,
                                    bindings: right_bindings,
                                },
                                body: TypedBlock::new(span, body),
                            }];
                            if variants.len() > 1 {
                                right_arms.push(TypedMatchArm {
                                    span,
                                    pattern: TypedMatchPattern::Wildcard,
                                    body: TypedBlock::new(span, vec![return_boolean(span, false)]),
                                });
                            }
                            arms.push(TypedMatchArm {
                                span,
                                pattern: TypedMatchPattern::Variant {
                                    variant,
                                    bindings: left_bindings,
                                },
                                body: TypedBlock::new(
                                    span,
                                    vec![TypedStmt {
                                        span,
                                        kind: TypedStmtKind::Match {
                                            scrutinee: parameter(1),
                                            arms: right_arms,
                                        },
                                    }],
                                ),
                            });
                        }
                        vec![TypedStmt {
                            span,
                            kind: TypedStmtKind::Match {
                                scrutinee: parameter(0),
                                arms,
                            },
                        }]
                    }
                }
            }
            Type::List(list_type) => {
                let element = list_element_type(
                    self.schema
                        .as_ref()
                        .unwrap()
                        .list_element(list_type)
                        .unwrap(),
                    self.schema.as_ref().unwrap(),
                );
                let length = LocalId::new(0);
                let index = LocalId::new(1);
                locals.push(TypedLocal::new(length, "length", span, Type::Int));
                locals.push(TypedLocal::new(index, "index", span, Type::Int));
                let list_length = |raw| TypedExpr {
                    span,
                    ty: Type::Int,
                    kind: TypedExprKind::ListLength {
                        ty: list_type.clone(),
                        value: Box::new(parameter(raw)),
                    },
                };
                let local = |id| TypedExpr::local(span, id, Type::Int);
                let item = |raw| TypedExpr {
                    span,
                    ty: element.clone(),
                    kind: TypedExprKind::ListGet {
                        ty: list_type.clone(),
                        value: Box::new(parameter(raw)),
                        index: Box::new(local(index)),
                    },
                };
                let equal = self.equality_expression(module, span, item(0), item(1), helpers)?;
                vec![
                    TypedStmt::let_binding(span, length, list_length(0)),
                    reject_unequal(
                        span,
                        TypedExpr::binary(
                            span,
                            BinaryOperator::Equal,
                            local(length),
                            list_length(1),
                        ),
                    ),
                    TypedStmt::let_binding(span, index, TypedExpr::integer(span, 0)),
                    TypedStmt::loop_stmt(
                        span,
                        TypedExpr::binary(
                            span,
                            BinaryOperator::LessThan,
                            local(index),
                            local(length),
                        ),
                        TypedBlock::new(
                            span,
                            vec![
                                reject_unequal(span, equal),
                                TypedStmt::let_binding(
                                    span,
                                    index,
                                    TypedExpr::binary(
                                        span,
                                        BinaryOperator::Add,
                                        local(index),
                                        TypedExpr::integer(span, 1),
                                    ),
                                ),
                            ],
                        ),
                    ),
                    return_boolean(span, true),
                ]
            }
            _ => unreachable!("scalar equality returned above"),
        };
        self.comparison_helpers[slot] = TypedFunction::with_locals(
            id,
            module,
            format!("$qi$aggregate_eq${}", id.raw()),
            span,
            parameters,
            locals,
            Type::Bool,
            body,
        );
        Ok(TypedExpr::call_with_type(
            span,
            Type::Bool,
            CallTarget::Function(id),
            vec![left, right],
        ))
    }

    fn map_equality_body(
        &mut self,
        module: ModuleId,
        span: Span,
        map_type: &Type,
        fields: &[RawField],
        locals: &mut Vec<TypedLocal>,
        helpers: &mut Vec<(Type, FunctionId)>,
    ) -> Result<Vec<TypedStmt>, SemanticError> {
        let schema = self.schema.as_ref().unwrap().clone();
        let Type::List(entries_type) = member_type(fields[0].ty, &schema) else {
            unreachable!()
        };
        let entry_type = list_element_type(schema.list_element(&entries_type).unwrap(), &schema);
        let Type::Named(entry_id) = &entry_type else {
            unreachable!()
        };
        let RawDeclKind::Struct(entry_fields) = &schema.declaration(entry_id).unwrap().kind else {
            unreachable!()
        };
        let key_type = member_type(entry_fields[0].ty, &schema);
        let value_type = member_type(entry_fields[1].ty, &schema);
        let outer = LocalId::new(0);
        let inner = LocalId::new(1);
        let found = LocalId::new(2);
        let left_entry = LocalId::new(3);
        let right_entry = LocalId::new(4);
        locals.extend([
            TypedLocal::new(outer, "outer", span, Type::Int),
            TypedLocal::new(inner, "inner", span, Type::Int),
            TypedLocal::new(found, "found", span, Type::Bool),
            TypedLocal::new(left_entry, "left_entry", span, entry_type.clone()),
            TypedLocal::new(right_entry, "right_entry", span, entry_type.clone()),
        ]);
        let local = |id, ty| TypedExpr::local(span, id, ty);
        let index = |id| local(id, Type::Int);
        let entries = |raw| TypedExpr {
            span,
            ty: Type::List(entries_type.clone()),
            kind: TypedExprKind::FieldRead {
                value: Box::new(TypedExpr::parameter(
                    span,
                    ParameterId::new(raw),
                    map_type.clone(),
                )),
                field: 0,
                field_span: span,
            },
        };
        let length = |raw| TypedExpr {
            span,
            ty: Type::Int,
            kind: TypedExprKind::ListLength {
                ty: entries_type.clone(),
                value: Box::new(entries(raw)),
            },
        };
        let entry = |raw, offset| TypedExpr {
            span,
            ty: entry_type.clone(),
            kind: TypedExprKind::ListGet {
                ty: entries_type.clone(),
                value: Box::new(entries(raw)),
                index: Box::new(index(offset)),
            },
        };
        let member = |id, field, ty| TypedExpr {
            span,
            ty,
            kind: TypedExprKind::FieldRead {
                value: Box::new(local(id, entry_type.clone())),
                field,
                field_span: span,
            },
        };
        let keys_equal = self.equality_expression(
            module,
            span,
            member(left_entry, 0, key_type.clone()),
            member(right_entry, 0, key_type),
            helpers,
        )?;
        let values_equal = self.equality_expression(
            module,
            span,
            member(left_entry, 1, value_type.clone()),
            member(right_entry, 1, value_type),
            helpers,
        )?;
        let bump = |id| {
            TypedStmt::let_binding(
                span,
                id,
                TypedExpr::binary(
                    span,
                    BinaryOperator::Add,
                    index(id),
                    TypedExpr::integer(span, 1),
                ),
            )
        };
        let search = TypedStmt::loop_stmt(
            span,
            TypedExpr::binary(span, BinaryOperator::LessThan, index(inner), length(1)),
            TypedBlock::new(
                span,
                vec![
                    TypedStmt::let_binding(span, right_entry, entry(1, inner)),
                    TypedStmt::conditional(
                        span,
                        keys_equal,
                        TypedBlock::new(
                            span,
                            vec![
                                reject_unequal(span, values_equal),
                                TypedStmt::let_binding(span, found, TypedExpr::boolean(span, true)),
                                TypedStmt::break_stmt(span),
                            ],
                        ),
                        None,
                    ),
                    bump(inner),
                ],
            ),
        );
        Ok(vec![
            reject_unequal(
                span,
                TypedExpr::binary(span, BinaryOperator::Equal, length(0), length(1)),
            ),
            TypedStmt::let_binding(span, outer, TypedExpr::integer(span, 0)),
            TypedStmt::loop_stmt(
                span,
                TypedExpr::binary(span, BinaryOperator::LessThan, index(outer), length(0)),
                TypedBlock::new(
                    span,
                    vec![
                        TypedStmt::let_binding(span, left_entry, entry(0, outer)),
                        TypedStmt::let_binding(span, inner, TypedExpr::integer(span, 0)),
                        TypedStmt::let_binding(span, found, TypedExpr::boolean(span, false)),
                        search,
                        reject_unequal(span, local(found, Type::Bool)),
                        bump(outer),
                    ],
                ),
            ),
            return_boolean(span, true),
        ])
    }
}

fn return_boolean(span: Span, value: bool) -> TypedStmt {
    TypedStmt::return_value(span, TypedExpr::boolean(span, value))
}

fn reject_unequal(span: Span, equal: TypedExpr) -> TypedStmt {
    TypedStmt::conditional(
        span,
        equal,
        TypedBlock::new(span, Vec::new()),
        Some(TypedBlock::new(span, vec![return_boolean(span, false)])),
    )
}

/// Capture reads, leaving all calls, indexing and other RHS work inside the
/// conditional helper. Capturing a local never evaluates its initializer again.
fn capture_expression(
    expression: &mut TypedExpr,
    captures: &mut Vec<((bool, u32), TypedExpr)>,
    indices: &mut HashMap<(bool, u32), usize>,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(), SemanticError> {
    observe_semantic(observe, expression.span)?;
    let key = match &expression.kind {
        TypedExprKind::Parameter(id) => Some((true, id.raw())),
        TypedExprKind::Local(id) => Some((false, id.raw())),
        _ => None,
    };
    if let Some(key) = key {
        let index = match indices.get(&key) {
            Some(index) => *index,
            None => {
                indices.insert(key, captures.len());
                captures.push((key, expression.clone()));
                captures.len() - 1
            }
        };
        expression.kind = TypedExprKind::Parameter(ParameterId::new(index as u32 + 1));
        return Ok(());
    }
    match &mut expression.kind {
        TypedExprKind::ListLength { value, .. }
        | TypedExprKind::FieldRead { value, .. }
        | TypedExprKind::Unary { operand: value, .. }
        | TypedExprKind::Try { container: value } => {
            capture_expression(value, captures, indices, observe)?
        }
        TypedExprKind::ListGet { value, index, .. }
        | TypedExprKind::ListRemove { value, index, .. } => {
            capture_expression(value, captures, indices, observe)?;
            capture_expression(index, captures, indices, observe)?;
        }
        TypedExprKind::ListSet {
            value, index, item, ..
        } => {
            capture_expression(value, captures, indices, observe)?;
            capture_expression(index, captures, indices, observe)?;
            capture_expression(item, captures, indices, observe)?;
        }
        TypedExprKind::ListAppend { value, item, .. }
        | TypedExprKind::ListFindKey {
            value, key: item, ..
        } => {
            capture_expression(value, captures, indices, observe)?;
            capture_expression(item, captures, indices, observe)?;
        }
        TypedExprKind::Binary { left, right, .. } => {
            capture_expression(left, captures, indices, observe)?;
            capture_expression(right, captures, indices, observe)?;
        }
        TypedExprKind::Call { arguments, .. }
        | TypedExprKind::SystemCall { arguments, .. }
        | TypedExprKind::EnumConstruct {
            payloads: arguments,
            ..
        } => {
            for argument in arguments {
                capture_expression(argument, captures, indices, observe)?;
            }
        }
        TypedExprKind::CallIndirect { callee, arguments } => {
            capture_expression(callee, captures, indices, observe)?;
            for argument in arguments {
                capture_expression(argument, captures, indices, observe)?;
            }
        }
        TypedExprKind::Closure {
            captures: values, ..
        } => {
            for value in values {
                capture_expression(value, captures, indices, observe)?;
            }
        }
        TypedExprKind::StructConstruct { fields, .. } => {
            for field in fields {
                capture_expression(&mut field.value, captures, indices, observe)?;
            }
        }
        _ => {}
    }
    Ok(())
}
