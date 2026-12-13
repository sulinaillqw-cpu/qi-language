//! Budgeted source monomorphization, before the immutable shared schema closes.
use super::*;
use std::collections::{BTreeMap, HashSet, VecDeque};

#[path = "maps.rs"]
mod maps;

const MAX_INSTANCES: usize = 4096;
const MAX_INSTANCE_DEPTH: usize = 32;
const MAX_EXPANSION_WORK: u64 = 1_000_000;

#[derive(Clone)]
struct Template<T> {
    owner: usize,
    declaration: T,
    builtin: bool,
}

pub(super) fn specialize_units(
    units: &[SourceUnit],
    traits: &traits::TraitRegistry,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Option<Vec<SourceUnit>>, SemanticError> {
    if !needs_specialization(units, observe)? {
        return Ok(None);
    }
    let mut expander = Expander {
        units: units
            .iter()
            .map(|unit| SourceUnit {
                consts: Vec::new(),
                policy_tables: Vec::new(),
                functions: Vec::new(),
                types: Vec::new(),
                interfaces: Vec::new(),
                impls: Vec::new(),
                ..unit.clone()
            })
            .collect(),
        traits,
        types: BTreeMap::new(),
        functions: BTreeMap::new(),
        concrete_types: BTreeMap::new(),
        returns: BTreeMap::new(),
        function_params: BTreeMap::new(),
        function_types: BTreeMap::new(),
        primitive_map_bodies: BTreeMap::new(),
        type_instances: BTreeMap::new(),
        function_instances: BTreeMap::new(),
        origins: BTreeMap::new(),
        current_return_type: None,
        pending_instantiations: VecDeque::new(),
        observe,
        work: 0,
        depth: 0,
    };
    let mut declarations = HashSet::new();
    for (owner, unit) in units.iter().enumerate() {
        for declaration in &unit.types {
            if !declarations.insert(declaration.name.clone()) {
                return Err(semantic(
                    "QI4003",
                    "duplicate source declaration",
                    declaration.name_span,
                ));
            }
            validate_parameters(&declaration.type_params)?;
            if declaration.name == "Map" || declaration.name == "MapEntry" {
                return Err(semantic(
                    "QI4005",
                    "Map and MapEntry are reserved collection declarations",
                    declaration.name_span,
                ));
            }
            if !declaration.type_params.is_empty() {
                if let Some(repr) = &declaration.repr {
                    return Err(semantic(
                        "QI4601",
                        format!(
                            "`@repr(c)` struct `{}` cannot have generic type parameters",
                            declaration.name
                        ),
                        repr.span,
                    ));
                }
                if expander
                    .types
                    .insert(
                        declaration.name.clone(),
                        Template {
                            owner,
                            declaration: declaration.clone(),
                            builtin: false,
                        },
                    )
                    .is_some()
                {
                    return Err(semantic(
                        "QI4003",
                        "duplicate generic type",
                        declaration.name_span,
                    ));
                }
            }
        }
        for function in &unit.functions {
            if !declarations.insert(function.name.clone()) {
                return Err(semantic(
                    "QI4003",
                    "duplicate source declaration",
                    function.name_span,
                ));
            }
            validate_parameters(&function.type_params)?;
            if maps::is_function(&function.name) {
                return Err(semantic(
                    "QI4005",
                    "map operation names are reserved",
                    function.name_span,
                ));
            }
            if !function.type_params.is_empty() {
                if expander
                    .functions
                    .insert(
                        function.name.clone(),
                        Template {
                            owner,
                            declaration: function.clone(),
                            builtin: false,
                        },
                    )
                    .is_some()
                {
                    return Err(semantic(
                        "QI4003",
                        "duplicate generic function",
                        function.name_span,
                    ));
                }
            }
        }
    }
    let source_id = units
        .first()
        .and_then(|unit| unit.functions.first())
        .map(|function| function.span.source_id())
        .unwrap_or(lyi_diagnostics::SourceId::new(0));
    let tokens = crate::lexer::lex(source_id, maps::SOURCE)
        .map_err(|error| semantic(error.code, error.message, error.span))?;
    let builtins = crate::parser::parse(source_id, "<Map prelude>", &tokens)
        .map_err(|error| semantic(error.code, error.message, error.span))?;
    let tokens = crate::lexer::lex(source_id, maps::PRIMITIVE_SOURCE)
        .map_err(|error| semantic(error.code, error.message, error.span))?;
    let primitive = crate::parser::parse(source_id, "<primitive Map prelude>", &tokens)
        .map_err(|error| semantic(error.code, error.message, error.span))?;
    for mut declaration in primitive.functions {
        let Some(Stmt::Let { value, .. }) = declaration.body.stmts.first_mut() else {
            unreachable!()
        };
        let ExprKind::Call { callee, .. } = &mut value.kind else {
            unreachable!()
        };
        *callee = "$qi$map_find_key".into();
        expander
            .primitive_map_bodies
            .insert(declaration.name, declaration.body);
    }
    for declaration in builtins.types {
        expander.types.insert(
            declaration.name.clone(),
            Template {
                owner: 0,
                declaration,
                builtin: true,
            },
        );
    }
    let opt_res_tokens = crate::lexer::lex(source_id, maps::OPTION_RESULT_SOURCE)
        .map_err(|error| semantic(error.code, error.message, error.span))?;
    let opt_res = crate::parser::parse(source_id, "<Option/Result prelude>", &opt_res_tokens)
        .map_err(|error| semantic(error.code, error.message, error.span))?;
    for declaration in opt_res.types {
        if !declarations.contains(&declaration.name) {
            expander.types.entry(declaration.name.clone()).or_insert(Template {
                owner: 0,
                declaration,
                builtin: true,
            });
        }
    }
    for declaration in builtins.functions {
        expander.functions.insert(
            declaration.name.clone(),
            Template {
                owner: 0,
                declaration,
                builtin: true,
            },
        );
    }
    for (owner, unit) in units.iter().enumerate() {
        for declaration in unit
            .types
            .iter()
            .filter(|declaration| declaration.type_params.is_empty())
        {
            let mut declaration = declaration.clone();
            expander.declaration(&mut declaration, &BTreeMap::new(), None)?;
            expander
                .concrete_types
                .insert(declaration.name.clone(), declaration.clone());
            expander.units[owner].types.push(declaration);
        }
    }
    let mut pending = Vec::new();
    for (owner, unit) in units.iter().enumerate() {
        for function in unit
            .functions
            .iter()
            .filter(|function| function.type_params.is_empty())
        {
            let mut function = function.clone();
            expander.signature(&mut function, &BTreeMap::new(), None)?;
            expander
                .returns
                .insert(function.name.clone(), function.declared_return.clone());
            expander.function_params.insert(
                function.name.clone(),
                function.params.iter().map(|p| p.ty.clone()).collect(),
            );
            if function.declared_return.is_some() {
                expander
                    .function_types
                    .insert(function.name.clone(), function_type(&function));
            }
            pending.push((owner, function));
        }
    }
    // Expand helper functions before entry functions so unannotated helpers can
    // populate inferred return types before callers match on their results.
    pending.sort_by_key(|(_, f)| matches!(f.name.as_str(), "main" | "app_main"));
    for (owner, mut function) in pending {
        let mut environment = function
            .params
            .iter()
            .map(|parameter| (parameter.name.clone(), parameter.ty.clone()))
            .collect();
        let prev_ret = std::mem::replace(
            &mut expander.current_return_type,
            function.declared_return.clone(),
        );
        let block_res =
            expander.block(&mut function.body, &BTreeMap::new(), &mut environment, None);
        expander.current_return_type = prev_ret;
        block_res?;
        expander.drain_pending_instantiations()?;
        if function.declared_return.is_none() {
            if let Some(Some(inferred_ret)) = expander.infer_block_return(&function.body, &environment)
            {
                expander
                    .returns
                    .insert(function.name.clone(), Some(inferred_ret));
            }
        }
        expander.units[owner].functions.push(function);
    }
    Ok(Some(expander.units))
}

struct PendingFnInstantiation {
    owner: usize,
    function: FnDecl,
    substitutions: BTreeMap<String, TypeName>,
    origin: Option<Span>,
    depth: usize,
}

struct Expander<'a> {
    units: Vec<SourceUnit>,
    traits: &'a traits::TraitRegistry,
    types: BTreeMap<String, Template<TypeDecl>>,
    functions: BTreeMap<String, Template<FnDecl>>,
    concrete_types: BTreeMap<String, TypeDecl>,
    returns: BTreeMap<String, Option<TypeName>>,
    function_params: BTreeMap<String, Vec<TypeName>>,
    function_types: BTreeMap<String, TypeName>,
    primitive_map_bodies: BTreeMap<String, Block>,
    type_instances: BTreeMap<String, String>,
    function_instances: BTreeMap<String, String>,
    origins: BTreeMap<String, (String, Vec<TypeName>)>,
    current_return_type: Option<TypeName>,
    pending_instantiations: VecDeque<PendingFnInstantiation>,
    observe: Option<&'a dyn Fn(u64) -> bool>,
    work: u64,
    depth: usize,
}

impl Expander<'_> {
    fn step(&mut self, span: Span) -> Result<(), SemanticError> {
        observe_semantic(self.observe, span)?;
        self.work = self
            .work
            .checked_add(1)
            .ok_or_else(|| semantic("QI4403", "generic expansion work overflow", span))?;
        if self.work > MAX_EXPANSION_WORK
            || self.depth >= MAX_INSTANCE_DEPTH
            || self.type_instances.len() + self.function_instances.len() > MAX_INSTANCES
        {
            return Err(semantic(
                "QI4403",
                "generic expansion exceeds its work, depth, or instance budget",
                span,
            ));
        }
        Ok(())
    }

    fn ty(
        &mut self,
        ty: &mut TypeName,
        substitutions: &BTreeMap<String, TypeName>,
        origin: Option<Span>,
    ) -> Result<(), SemanticError> {
        self.step(type_span(ty))?;
        if origin.is_none()
            && matches!(ty, TypeName::Named { name, .. } | TypeName::Applied { name, .. } if name == "MapEntry")
        {
            return Err(semantic(
                "QI4401",
                "MapEntry is private to the Map implementation",
                type_span(ty),
            ));
        }
        if let TypeName::Named { name, .. } = ty {
            if let Some(concrete) = substitutions.get(name) {
                *ty = concrete.clone();
            }
        }
        if let TypeName::Named { name, span } = ty {
            if self.types.contains_key(name) {
                return Err(semantic(
                    "QI4402",
                    format!("generic type `{name}` requires explicit type arguments"),
                    *span,
                ));
            }
        }
        match ty {
            TypeName::Function {
                parameters,
                return_type,
                span,
            } => {
                if let Some(origin) = origin {
                    *span = origin;
                }
                for parameter in parameters {
                    self.ty(parameter, substitutions, origin)?;
                }
                if let Some(ty) = return_type {
                    self.ty(ty, substitutions, origin)?;
                }
            }
            TypeName::List { element, span } => {
                if let Some(origin) = origin {
                    *span = origin;
                }
                self.ty(element, substitutions, origin)?;
            }
            TypeName::Applied {
                name, args, span, ..
            } => {
                if let Some(origin) = origin {
                    *span = origin;
                }
                for argument in args.iter_mut() {
                    self.ty(argument, substitutions, origin)?;
                }
                let concrete = self.instantiate_type(name, args, *span)?;
                *ty = TypeName::Named {
                    name: concrete,
                    span: *span,
                };
            }
            TypeName::Named { span, .. } => {
                if let Some(origin) = origin {
                    *span = origin;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn instantiate_type(
        &mut self,
        name: &str,
        arguments: &[TypeName],
        span: Span,
    ) -> Result<String, SemanticError> {
        self.step(span)?;
        let key = instance_key(name, arguments);
        if let Some(name) = self.type_instances.get(&key) {
            return Ok(name.clone());
        }
        if self.type_instances.len() + self.function_instances.len() >= MAX_INSTANCES {
            return Err(semantic(
                "QI4403",
                "generic instance count exceeds 4096",
                span,
            ));
        }
        let template =
            self.types.get(name).cloned().ok_or_else(|| {
                semantic("QI4401", format!("`{name}` is not a generic type"), span)
            })?;
        let substitutions = substitutions(&template.declaration.type_params, arguments, span)?;
        let mut ordinal = self.type_instances.len();
        let concrete = loop {
            let name = if template.builtin && template.declaration.name == "Map" {
                format!("_qi_generic_type_map_{ordinal}")
            } else {
                format!("_qi_generic_type_{ordinal}")
            };
            if !self.concrete_types.contains_key(&name) && !self.types.contains_key(&name) {
                break name;
            }
            ordinal += 1;
        };
        self.type_instances.insert(key, concrete.clone());
        self.origins
            .insert(concrete.clone(), (name.to_owned(), arguments.to_vec()));
        let mut declaration = template.declaration;
        declaration.name = concrete.clone();
        declaration.type_params.clear();
        self.depth += 1;
        let result = self.declaration(
            &mut declaration,
            &substitutions,
            template.builtin.then_some(span),
        );
        self.depth -= 1;
        result?;
        self.concrete_types
            .insert(concrete.clone(), declaration.clone());
        self.units[template.owner].types.push(declaration);
        Ok(concrete)
    }

    fn declaration(
        &mut self,
        declaration: &mut TypeDecl,
        substitutions: &BTreeMap<String, TypeName>,
        origin: Option<Span>,
    ) -> Result<(), SemanticError> {
        if let Some(origin) = origin {
            declaration.name_span = origin;
        }
        match &mut declaration.kind {
            TypeDeclKind::Struct(fields) => {
                for field in fields {
                    if let Some(origin) = origin {
                        field.span = origin;
                    }
                    self.ty(&mut field.ty, substitutions, origin)?;
                }
            }
            TypeDeclKind::Enum(variants) => {
                for variant in variants {
                    if let Some(origin) = origin {
                        variant.span = origin;
                    }
                    for payload in &mut variant.payloads {
                        self.ty(payload, substitutions, origin)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn signature(
        &mut self,
        function: &mut FnDecl,
        substitutions: &BTreeMap<String, TypeName>,
        origin: Option<Span>,
    ) -> Result<(), SemanticError> {
        if let Some(origin) = origin {
            function.span = origin;
            function.name_span = origin;
        }
        for parameter in &mut function.params {
            if let Some(origin) = origin {
                parameter.span = origin;
            }
            self.ty(&mut parameter.ty, substitutions, origin)?;
        }
        if let Some(ty) = &mut function.declared_return {
            self.ty(ty, substitutions, origin)?;
        }
        Ok(())
    }

    fn instantiate_function(
        &mut self,
        name: &str,
        arguments: &[TypeName],
        span: Span,
    ) -> Result<String, SemanticError> {
        self.step(span)?;
        let key = instance_key(name, arguments);
        if let Some(name) = self.function_instances.get(&key) {
            return Ok(name.clone());
        }
        if self.type_instances.len() + self.function_instances.len() >= MAX_INSTANCES {
            return Err(semantic(
                "QI4403",
                "generic instance count exceeds 4096",
                span,
            ));
        }
        let template = self.functions.get(name).cloned().ok_or_else(|| {
            semantic(
                "QI4401",
                format!("`{name}` is not a generic function"),
                span,
            )
        })?;
        let substitutions = substitutions(&template.declaration.type_params, arguments, span)?;
        let concrete = format!("$qi$generic${}${}", self.function_instances.len(), name);
        self.function_instances.insert(key, concrete.clone());
        let mut function = template.declaration;
        if template.builtin
            && arguments.first().is_some_and(|ty| {
                matches!(
                    ty,
                    TypeName::Int | TypeName::Float | TypeName::Bool | TypeName::String
                )
            })
        {
            if let Some(body) = self.primitive_map_bodies.get(name) {
                function.body = body.clone();
            }
        }
        function.name = concrete.clone();
        function.type_params.clear();
        let origin = template.builtin.then_some(span);
        let child_depth = self.depth + 1;
        self.depth = child_depth;
        let sig_res = self.signature(&mut function, &substitutions, origin);
        self.depth = child_depth - 1;
        sig_res?;
        self.returns
            .insert(concrete.clone(), function.declared_return.clone());
        self.function_params.insert(
            concrete.clone(),
            function.params.iter().map(|p| p.ty.clone()).collect(),
        );
        if function.declared_return.is_some() {
            self.function_types
                .insert(concrete.clone(), function_type(&function));
        }
        self.pending_instantiations
            .push_back(PendingFnInstantiation {
                owner: template.owner,
                function,
                substitutions,
                origin,
                depth: child_depth,
            });
        Ok(concrete)
    }

    fn drain_pending_instantiations(&mut self) -> Result<(), SemanticError> {
        while let Some(mut item) = self.pending_instantiations.pop_front() {
            let prev_depth = std::mem::replace(&mut self.depth, item.depth);
            let prev_ret = std::mem::replace(
                &mut self.current_return_type,
                item.function.declared_return.clone(),
            );
            let mut environment = item
                .function
                .params
                .iter()
                .map(|parameter| (parameter.name.clone(), parameter.ty.clone()))
                .collect();
            let res = self.block(
                &mut item.function.body,
                &item.substitutions,
                &mut environment,
                item.origin,
            );
            self.current_return_type = prev_ret;
            self.depth = prev_depth;
            res?;
            self.units[item.owner].functions.push(item.function);
        }
        Ok(())
    }

    fn block(
        &mut self,
        block: &mut Block,
        substitutions: &BTreeMap<String, TypeName>,
        environment: &mut BTreeMap<String, TypeName>,
        origin: Option<Span>,
    ) -> Result<(), SemanticError> {
        self.block_expected(block, substitutions, environment, origin, None)
    }

    fn block_expected(
        &mut self,
        block: &mut Block,
        substitutions: &BTreeMap<String, TypeName>,
        environment: &mut BTreeMap<String, TypeName>,
        origin: Option<Span>,
        yield_expected: Option<&TypeName>,
    ) -> Result<(), SemanticError> {
        self.step(origin.unwrap_or(block.span))?;
        if let Some(origin) = origin {
            block.span = origin;
        }
        for statement in &mut block.stmts {
            if let Some(origin) = origin {
                *statement_span(statement) = origin;
            }
            match statement {
                Stmt::Let {
                    name,
                    name_span,
                    ty,
                    value,
                    ..
                } => {
                    if let Some(origin) = origin {
                        *name_span = origin;
                    }
                    if let Some(ann) = ty {
                        self.ty(ann, substitutions, origin)?;
                        self.expression_expected(
                            value,
                            substitutions,
                            environment,
                            origin,
                            Some(ann),
                        )?;
                        environment.insert(name.clone(), ann.clone());
                    } else {
                        self.expression(value, substitutions, environment, origin)?;
                        if let Some(inferred) = self.infer(value, environment) {
                            environment.insert(name.clone(), inferred);
                        } else {
                            environment.insert(
                                name.clone(),
                                TypeName::Named {
                                    name: "$qi$unknown_local".into(),
                                    span: value.span,
                                },
                            );
                        }
                    }
                }
                Stmt::Assign { name, value, .. } => {
                    let expected = environment.get(name).cloned();
                    self.expression_expected(
                        value,
                        substitutions,
                        environment,
                        origin,
                        expected.as_ref(),
                    )?;
                }
                Stmt::Expr { expr: value, .. } => {
                    self.expression(value, substitutions, environment, origin)?
                }
                Stmt::Yield { value, .. } => {
                    self.expression_expected(
                        value,
                        substitutions,
                        environment,
                        origin,
                        yield_expected,
                    )?;
                }
                Stmt::Return { value, .. } => {
                    if let Some(value) = value {
                        let expected = self.current_return_type.clone();
                        self.expression_expected(
                            value,
                            substitutions,
                            environment,
                            origin,
                            expected.as_ref(),
                        )?;
                    }
                }
                Stmt::If {
                    cond,
                    then_block,
                    else_block,
                    ..
                } => {
                    self.expression(cond, substitutions, environment, origin)?;
                    self.block_expected(
                        then_block,
                        substitutions,
                        &mut environment.clone(),
                        origin,
                        yield_expected,
                    )?;
                    if let Some(block) = else_block {
                        self.block_expected(
                            block,
                            substitutions,
                            &mut environment.clone(),
                            origin,
                            yield_expected,
                        )?;
                    }
                }
                Stmt::While { cond, body, .. } => {
                    self.expression(cond, substitutions, environment, origin)?;
                    self.block(body, substitutions, &mut environment.clone(), origin)?;
                }
                Stmt::For {
                    var,
                    start,
                    end,
                    body,
                    ..
                } => {
                    self.expression(start, substitutions, environment, origin)?;
                    self.expression(end, substitutions, environment, origin)?;
                    let mut nested = environment.clone();
                    nested.insert(var.clone(), TypeName::Int);
                    self.block(body, substitutions, &mut nested, origin)?;
                }
                Stmt::ForEach {
                    var,
                    iterable,
                    body,
                    ..
                } => {
                    self.expression(iterable, substitutions, environment, origin)?;
                    let mut nested = environment.clone();
                    match self.infer(iterable, environment) {
                        Some(TypeName::List { element, .. }) => {
                            nested.insert(var.clone(), *element);
                        }
                        Some(TypeName::Named { name, .. }) => {
                            if let Some((elem_name, _)) = crate::decode_fixed_array_struct_name(&name)
                            {
                                let elem_ty = match elem_name {
                                    "Int" => TypeName::Int,
                                    "Float" => TypeName::Float,
                                    "Bool" => TypeName::Bool,
                                    _ => TypeName::Named {
                                        name: "$qi$unknown_local".into(),
                                        span: iterable.span,
                                    },
                                };
                                nested.insert(var.clone(), elem_ty);
                            } else if let Some((origin_name, type_args)) = self.origins.get(&name) {
                                if origin_name == "Map" && !type_args.is_empty() {
                                    nested.insert(var.clone(), type_args[0].clone());
                                } else {
                                    nested.insert(
                                        var.clone(),
                                        TypeName::Named {
                                            name: "$qi$unknown_local".into(),
                                            span: iterable.span,
                                        },
                                    );
                                }
                            } else {
                                nested.insert(
                                    var.clone(),
                                    TypeName::Named {
                                        name: "$qi$unknown_local".into(),
                                        span: iterable.span,
                                    },
                                );
                            }
                        }
                        _ => {
                            nested.insert(
                                var.clone(),
                                TypeName::Named {
                                    name: "$qi$unknown_local".into(),
                                    span: iterable.span,
                                },
                            );
                        }
                    }
                    self.block(body, substitutions, &mut nested, origin)?;
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    self.expression(scrutinee, substitutions, environment, origin)?;
                    let scrutinee_type = self.infer(scrutinee, environment);
                    for arm in arms {
                        let mut nested = environment.clone();
                        if let MatchPattern::Variant {
                            ty,
                            ty_span,
                            type_args,
                            ..
                        } = &mut arm.pattern
                        {
                            for argument in type_args.iter_mut() {
                                self.ty(argument, substitutions, origin)?;
                            }
                            if !type_args.is_empty() {
                                *ty = self.instantiate_type(ty, type_args, *ty_span)?;
                                type_args.clear();
                            } else if self.types.contains_key(ty) {
                                if let Some(TypeName::Named { name, .. }) = &scrutinee_type {
                                    if self
                                        .origins
                                        .get(name)
                                        .is_some_and(|(template, _)| template == ty)
                                    {
                                        *ty = name.clone();
                                    }
                                }
                            }
                        }
                        self.bind_pattern_types(&arm.pattern, &mut nested);
                        if let Some(guard) = &mut arm.guard {
                            self.expression(guard, substitutions, &nested, origin)?;
                        }
                        self.block_expected(
                            &mut arm.body,
                            substitutions,
                            &mut nested,
                            origin,
                            yield_expected,
                        )?;
                    }
                }
                Stmt::Break { .. } | Stmt::Continue { .. } => {}
            }
        }
        Ok(())
    }

    fn expression(
        &mut self,
        expression: &mut Expr,
        substitutions: &BTreeMap<String, TypeName>,
        environment: &BTreeMap<String, TypeName>,
        origin: Option<Span>,
    ) -> Result<(), SemanticError> {
        self.expression_expected(expression, substitutions, environment, origin, None)
    }

    fn ensure_fixed_array_struct(&mut self, elem_name: &str, len: usize, span: Span) -> String {
        let name = crate::fixed_array_struct_name(elem_name, len);
        if !self.concrete_types.contains_key(&name) {
            let decl = arrays::synthesize_fixed_array_type_decl(elem_name, len, span);
            self.concrete_types.insert(name.clone(), decl.clone());
            if let Some(first) = self.units.first_mut() {
                first.types.push(decl);
            }
        }
        name
    }

    fn is_uninstantiated_generic_type(&self, ty: &TypeName) -> bool {
        matches!(ty, TypeName::Named { name, .. } if self.types.contains_key(name.as_str()))
    }

    fn expression_expected(
        &mut self,
        expression: &mut Expr,
        substitutions: &BTreeMap<String, TypeName>,
        environment: &BTreeMap<String, TypeName>,
        origin: Option<Span>,
        expected: Option<&TypeName>,
    ) -> Result<(), SemanticError> {
        self.step(origin.unwrap_or(expression.span))?;
        if let Some(origin) = origin {
            expression.span = origin;
        }
        if let ExprKind::Specialize { type_args, value } = &mut expression.kind {
            for argument in type_args.iter_mut() {
                self.ty(argument, substitutions, origin)?;
            }
            match &mut value.kind {
                ExprKind::Ident(name) => {
                    *name = self.instantiate_function(name, type_args, expression.span)?;
                }
                ExprKind::Call { callee, .. } => {
                    if callee == "Map" {
                        *callee = "map_new".into();
                    }
                    *callee = if self.types.contains_key(callee) {
                        self.instantiate_type(callee, type_args, expression.span)?
                    } else {
                        self.instantiate_function(callee, type_args, expression.span)?
                    };
                }
                ExprKind::StructConstruct { name, .. } | ExprKind::EnumConstruct { name, .. } => {
                    if origin.is_none() && matches!(name.as_str(), "Map" | "MapEntry") {
                        return Err(semantic(
                            "QI4401",
                            "use Map<K,V>() and map operations to construct a Map",
                            expression.span,
                        ));
                    }
                    *name = self.instantiate_type(name, type_args, expression.span)?;
                }
                _ => {
                    return Err(semantic(
                        "QI4401",
                        "type arguments require a function or nominal constructor",
                        expression.span,
                    ))
                }
            }
            let mut concrete = (**value).clone();
            concrete.span = expression.span;
            self.expression(&mut concrete, substitutions, environment, origin)?;
            *expression = concrete;
            return Ok(());
        }
        if matches!(
            &expression.kind,
            ExprKind::ListLiteral { .. }
                | ExprKind::MapLiteral { .. }
                | ExprKind::FixedArrayRepeat { .. }
        ) {
            let span = expression.span;
            let placeholder = Expr {
                span,
                kind: ExprKind::Bool(false),
            };
            let owned = std::mem::replace(expression, placeholder);
            match owned.kind {
                ExprKind::FixedArrayRepeat { mut value, len } => {
                    if !(1..=crate::MAX_FIXED_ARRAY_LEN).contains(&len) {
                        return Err(semantic(
                            "QI4603",
                            format!(
                                "fixed-size POD array length {len} must be in 1..={}",
                                crate::MAX_FIXED_ARRAY_LEN
                            ),
                            span,
                        ));
                    }
                    let expected_fixed = match expected {
                        Some(TypeName::Named { name, .. }) => {
                            crate::decode_fixed_array_struct_name(name)
                        }
                        _ => None,
                    };
                    if let Some((_, expected_len)) = expected_fixed {
                        if expected_len != len {
                            return Err(semantic(
                                "QI4603",
                                format!(
                                    "fixed-size array length mismatch: expected [{expected_len}], found [{len}]"
                                ),
                                span,
                            ));
                        }
                    }
                    let expected_elem_ty = expected_fixed.map(|(en, _)| match en {
                        "Int" => TypeName::Int,
                        "Float" => TypeName::Float,
                        "Bool" => TypeName::Bool,
                        _ => unreachable!(),
                    });
                    self.expression_expected(
                        &mut value,
                        substitutions,
                        environment,
                        origin,
                        expected_elem_ty.as_ref(),
                    )?;
                    let inferred_ty = expected_elem_ty
                        .or_else(|| self.infer(&value, environment))
                        .ok_or_else(|| {
                            semantic(
                                "QI4603",
                                "cannot infer element type for fixed-size array repeat `[value; N]`",
                                value.span,
                            )
                        })?;
                    let elem_name = match inferred_ty {
                        TypeName::Int => "Int",
                        TypeName::Float => "Float",
                        TypeName::Bool => "Bool",
                        _ => {
                            return Err(semantic(
                                "QI4603",
                                "fixed-size POD array `[value; N]` supports only `Int`, `Float`, or `Bool` elements",
                                value.span,
                            ));
                        }
                    };
                    let struct_name = self.ensure_fixed_array_struct(elem_name, len, span);
                    let is_pure_atom = matches!(
                        value.kind,
                        ExprKind::Int(_)
                            | ExprKind::Float(_)
                            | ExprKind::Bool(_)
                            | ExprKind::Ident(_)
                    );
                    if is_pure_atom {
                        let fields = (0..len)
                            .map(|i| (format!("e{i}"), span, (*value).clone()))
                            .collect();
                        *expression = Expr {
                            span,
                            kind: ExprKind::StructConstruct {
                                name: struct_name,
                                name_span: span,
                                fields,
                                base: None,
                            },
                        };
                    } else {
                        let tmp = format!("$qi$arr_fill_{}", span.start());
                        let fields = (0..len)
                            .map(|i| {
                                (
                                    format!("e{i}"),
                                    span,
                                    Expr {
                                        span,
                                        kind: ExprKind::Ident(tmp.clone()),
                                    },
                                )
                            })
                            .collect();
                        *expression = Expr {
                            span,
                            kind: ExprKind::ValueBlock {
                                block: Block {
                                    span,
                                    stmts: vec![
                                        Stmt::Let {
                                            name: tmp,
                                            name_span: span,
                                            ty: None,
                                            span,
                                            value: *value,
                                        },
                                        Stmt::Yield {
                                            span,
                                            value: Expr {
                                                span,
                                                kind: ExprKind::StructConstruct {
                                                    name: struct_name,
                                                    name_span: span,
                                                    fields,
                                                    base: None,
                                                },
                                            },
                                        },
                                    ],
                                },
                            },
                        };
                    }
                    return Ok(());
                }
                ExprKind::ListLiteral { mut elements } => {
                    if let Some(TypeName::Named { name, .. }) = expected {
                        if let Some((elem_name, expected_len)) =
                            crate::decode_fixed_array_struct_name(name)
                        {
                            if elements.len() != expected_len {
                                return Err(semantic(
                                    "QI4603",
                                    format!(
                                        "fixed-size array `[{elem_name}; {expected_len}]` expects {expected_len} element(s), found {}",
                                        elements.len()
                                    ),
                                    span,
                                ));
                            }
                            let elem_ty = match elem_name {
                                "Int" => TypeName::Int,
                                "Float" => TypeName::Float,
                                "Bool" => TypeName::Bool,
                                _ => unreachable!(),
                            };
                            for elem in &mut elements {
                                self.expression_expected(
                                    elem,
                                    substitutions,
                                    environment,
                                    origin,
                                    Some(&elem_ty),
                                )?;
                            }
                            let struct_name =
                                self.ensure_fixed_array_struct(elem_name, expected_len, span);
                            let fields = elements
                                .into_iter()
                                .enumerate()
                                .map(|(i, e)| (format!("e{i}"), e.span, e))
                                .collect();
                            *expression = Expr {
                                span,
                                kind: ExprKind::StructConstruct {
                                    name: struct_name,
                                    name_span: span,
                                    fields,
                                    base: None,
                                },
                            };
                            return Ok(());
                        }
                    }
                    if elements.is_empty() {
                        return Err(semantic(
                            "QI4102",
                            "empty list literal requires an explicit element type; write List<T>()",
                            span,
                        ));
                    }
                    let expected_elem = match expected {
                        Some(TypeName::List { element, .. }) => Some(element.as_ref()),
                        _ => None,
                    };
                    for elem in &mut elements {
                        self.expression_expected(
                            elem,
                            substitutions,
                            environment,
                            origin,
                            expected_elem,
                        )?;
                    }
                    let inferred_elem = expected_elem.cloned().or_else(|| {
                        elements.iter().find_map(|elem| {
                            self.infer(elem, environment)
                                .filter(|ty| !self.is_uninstantiated_generic_type(ty))
                        })
                    });
                    let mut elem_ty = inferred_elem.ok_or_else(|| {
                        semantic(
                            "QI4102",
                            "cannot infer list literal element type; annotate or use List<T>()",
                            elements[0].span,
                        )
                    })?;
                    self.ty(&mut elem_ty, &BTreeMap::new(), origin)?;
                    for elem in &mut elements {
                        if self
                            .infer(elem, environment)
                            .is_some_and(|t| self.is_uninstantiated_generic_type(&t))
                        {
                            self.expression_expected(
                                elem,
                                substitutions,
                                environment,
                                origin,
                                Some(&elem_ty),
                            )?;
                        }
                    }
                    if matches!(elem_ty, TypeName::List { .. }) {
                        return Err(semantic(
                            "QI4102",
                            "direct List<List<T>> is not supported",
                            span,
                        ));
                    }
                    let list_ty = TypeName::List {
                        element: Box::new(elem_ty),
                        span,
                    };
                    *expression = Expr {
                        span,
                        kind: ExprKind::ListInit {
                            ty: Box::new(list_ty),
                            elements,
                        },
                    };
                    return Ok(());
                }
                ExprKind::MapLiteral { mut entries } => {
                    if entries.is_empty() {
                        return Err(semantic(
                            "QI4102",
                            "empty Map literal requires explicit key and value types; write Map<K, V>()",
                            span,
                        ));
                    }
                    for (k, v) in &mut entries {
                        self.expression(k, substitutions, environment, origin)?;
                        self.expression(v, substitutions, environment, origin)?;
                    }
                    let mut key_ty = self.infer(&entries[0].0, environment).ok_or_else(|| {
                        semantic(
                            "QI4102",
                            "cannot infer Map literal key type; annotate or use Map<K, V>()",
                            entries[0].0.span,
                        )
                    })?;
                    let mut val_ty = self.infer(&entries[0].1, environment).ok_or_else(|| {
                        semantic(
                            "QI4102",
                            "cannot infer Map literal value type; annotate or use Map<K, V>()",
                            entries[0].1.span,
                        )
                    })?;
                    self.ty(&mut key_ty, &BTreeMap::new(), origin)?;
                    self.ty(&mut val_ty, &BTreeMap::new(), origin)?;
                    let type_args = vec![key_ty, val_ty];
                    let map_new_fn = self.instantiate_function("map_new", &type_args, span)?;
                    let map_put_fn = self.instantiate_function("map_put", &type_args, span)?;
                    let mut map_ty = TypeName::Applied {
                        name: "Map".into(),
                        name_span: span,
                        args: type_args,
                        span,
                    };
                    self.ty(&mut map_ty, &BTreeMap::new(), origin)?;
                    *expression = Expr {
                        span,
                        kind: ExprKind::MapInit(Box::new(crate::ast::MapInitExpr {
                            ty: map_ty,
                            map_new: map_new_fn,
                            map_put: map_put_fn,
                            entries,
                        })),
                    };
                    return Ok(());
                }
                _ => unreachable!(),
            }
        }
        match &mut expression.kind {
            ExprKind::ListNew { ty } => self.ty(ty, substitutions, origin)?,
            ExprKind::ListInit { ty, elements } => {
                self.ty(ty, substitutions, origin)?;
                for elem in elements {
                    self.expression(elem, substitutions, environment, origin)?;
                }
            }
            ExprKind::MapInit(init) => {
                self.ty(&mut init.ty, substitutions, origin)?;
                for (k, v) in &mut init.entries {
                    self.expression(k, substitutions, environment, origin)?;
                    self.expression(v, substitutions, environment, origin)?;
                }
            }
            ExprKind::ListLiteral { .. }
            | ExprKind::MapLiteral { .. }
            | ExprKind::FixedArrayRepeat { .. } => unreachable!(),
            ExprKind::Call {
                callee,
                callee_span,
                args,
            } => {
                if let Some(origin) = origin {
                    *callee_span = origin;
                }
                let concrete_param_tys = if !environment.contains_key(callee) {
                    self.function_params.get(callee).cloned()
                } else {
                    None
                };
                for (idx, argument) in args.iter_mut().enumerate() {
                    let exp = concrete_param_tys.as_ref().and_then(|ps| ps.get(idx));
                    self.expression_expected(argument, substitutions, environment, origin, exp)?;
                }
                // Desugar `map_var.method(...)` (or `obj.map_field.method(...)`) when the
                // receiver resolves to a monomorphized `Map<K, V>`.
                if callee.contains('.') {
                    let mut parts = callee.split('.');
                    let root = parts.next().unwrap_or(callee);
                    if environment.contains_key(root) {
                        let rest: Vec<&str> = parts.collect();
                        if let Some((&method, prefix)) = rest.split_last() {
                            let mut recv = Expr {
                                span: *callee_span,
                                kind: ExprKind::Ident(root.to_owned()),
                            };
                            for field in prefix {
                                recv = Expr {
                                    span: *callee_span,
                                    kind: ExprKind::FieldRead {
                                        value: Box::new(recv),
                                        field: (*field).to_owned(),
                                        field_span: *callee_span,
                                    },
                                };
                            }
                            if let Some(rewritten) = self.try_desugar_map_method(
                                recv,
                                method,
                                *callee_span,
                                args,
                                expression.span,
                                environment,
                            )? {
                                *expression = rewritten;
                                return Ok(());
                            }
                        }
                    }
                }
                if self.functions.contains_key(callee) && !environment.contains_key(callee) {
                    let template = self.functions[callee].declaration.clone();
                    if args.len() != template.params.len() {
                        return Err(semantic(
                            "QI4006",
                            format!(
                                "`{callee}` takes {} arguments, found {}",
                                template.params.len(),
                                args.len()
                            ),
                            expression.span,
                        ));
                    }
                    let mut inferred = BTreeMap::new();
                    for (parameter, argument) in template.params.iter().zip(args.iter()) {
                        if let Some(actual) = self.infer(argument, environment) {
                            if !self.is_uninstantiated_generic_type(&actual) {
                                self.unify(
                                    &parameter.ty,
                                    &actual,
                                    &template.type_params,
                                    &mut inferred,
                                );
                            }
                        }
                    }
                    let arguments = template
                        .type_params
                        .iter()
                        .map(|parameter| {
                            inferred.get(&parameter.name).cloned().ok_or_else(|| {
                                semantic(
                                    "QI4402",
                                    format!(
                                        "cannot infer `{}`; supply explicit type arguments",
                                        parameter.name
                                    ),
                                    expression.span,
                                )
                            })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    let mut subst_map = BTreeMap::new();
                    for (tp, arg_ty) in template.type_params.iter().zip(arguments.iter()) {
                        subst_map.insert(tp.name.clone(), arg_ty.clone());
                    }
                    for (parameter, argument) in template.params.iter().zip(args.iter_mut()) {
                        if self
                            .infer(argument, environment)
                            .is_some_and(|t| self.is_uninstantiated_generic_type(&t))
                        {
                            let mut expected_param = parameter.ty.clone();
                            self.ty(&mut expected_param, &subst_map, origin)?;
                            self.expression_expected(
                                argument,
                                substitutions,
                                environment,
                                origin,
                                Some(&expected_param),
                            )?;
                        }
                    }
                    *callee = self.instantiate_function(callee, &arguments, expression.span)?;
                }
            }
            ExprKind::Invoke { callee, args } => {
                self.expression(callee, substitutions, environment, origin)?;
                for argument in args.iter_mut() {
                    self.expression(argument, substitutions, environment, origin)?;
                }
                if let ExprKind::FieldRead {
                    value: recv,
                    field: method,
                    field_span,
                } = &callee.kind
                {
                    let recv_clone = (**recv).clone();
                    let method_clone = method.clone();
                    let mspan = *field_span;
                    if let Some(rewritten) = self.try_desugar_map_method(
                        recv_clone,
                        &method_clone,
                        mspan,
                        args,
                        expression.span,
                        environment,
                    )? {
                        *expression = rewritten;
                        return Ok(());
                    }
                }
            }
            ExprKind::StructConstruct {
                name,
                name_span,
                fields,
                base,
            } => {
                if let Some(origin) = origin {
                    *name_span = origin;
                }
                let field_types: Option<BTreeMap<String, TypeName>> =
                    self.concrete_types.get(name.as_str()).and_then(|decl| {
                        if let TypeDeclKind::Struct(members) = &decl.kind {
                            Some(
                                members
                                    .iter()
                                    .map(|m| (m.name.clone(), m.ty.clone()))
                                    .collect(),
                            )
                        } else {
                            None
                        }
                    });
                for (fname, span, value) in fields {
                    if let Some(origin) = origin {
                        *span = origin;
                    }
                    let exp = field_types.as_ref().and_then(|ft| ft.get(fname.as_str()));
                    self.expression_expected(value, substitutions, environment, origin, exp)?;
                }
                if let Some(base_expr) = base {
                    self.expression(base_expr, substitutions, environment, origin)?;
                }
            }
            ExprKind::EnumConstruct {
                name,
                name_span,
                variant,
                variant_span,
                payloads,
            } => {
                if let Some(origin) = origin {
                    *name_span = origin;
                    *variant_span = origin;
                }
                let mut expected_inst: Option<String> = None;
                let mut expected_payload_tys: Vec<TypeName> = Vec::new();
                if self.types.contains_key(name.as_str()) {
                    if let Some(TypeName::Named { name: exp_name, .. }) = expected {
                        if self
                            .origins
                            .get(exp_name)
                            .is_some_and(|(template, _)| template == name)
                        {
                            expected_inst = Some(exp_name.clone());
                            if let Some(decl) = self.concrete_types.get(exp_name) {
                                if let TypeDeclKind::Enum(variants) = &decl.kind {
                                    if let Some(v) = variants.iter().find(|v| v.name == *variant) {
                                        expected_payload_tys = v.payloads.clone();
                                    }
                                }
                            }
                        }
                    }
                } else if let Some(decl) = self.concrete_types.get(name.as_str()) {
                    if let TypeDeclKind::Enum(variants) = &decl.kind {
                        if let Some(v) = variants.iter().find(|v| v.name == *variant) {
                            expected_payload_tys = v.payloads.clone();
                        }
                    }
                }
                if let Some(args) = payloads.as_mut() {
                    for (idx, value) in args.iter_mut().enumerate() {
                        let exp = expected_payload_tys.get(idx);
                        self.expression_expected(value, substitutions, environment, origin, exp)?;
                    }
                }
                if self.types.contains_key(name.as_str()) {
                    let mut resolved_name = expected_inst;
                    if resolved_name.is_none() && name == "Option" && variant == "Some" {
                        if let Some(args) = payloads {
                            if args.len() == 1 {
                                if let Some(payload_ty) = self
                                    .infer(&args[0], environment)
                                    .filter(|ty| !self.is_uninstantiated_generic_type(ty))
                                {
                                    let inst = self.instantiate_type(
                                        "Option",
                                        &[payload_ty],
                                        *name_span,
                                    )?;
                                    resolved_name = Some(inst);
                                }
                            }
                        }
                    }
                    if let Some(concrete) = resolved_name {
                        *name = concrete;
                    }
                }
            }
            ExprKind::FieldRead {
                value, field_span, ..
            } => {
                if let Some(origin) = origin {
                    *field_span = origin;
                }
                self.expression(value, substitutions, environment, origin)?;
            }
            ExprKind::Unary { expr, .. } | ExprKind::Try { expr } => {
                self.expression(expr, substitutions, environment, origin)?
            }
            ExprKind::Binary { left, right, .. } => {
                self.expression(left, substitutions, environment, origin)?;
                self.expression(right, substitutions, environment, origin)?;
            }
            ExprKind::ValueBlock { block } => {
                let mut nested = environment.clone();
                self.block_expected(block, substitutions, &mut nested, origin, expected)?;
                if expected.is_none() {
                    if let Some(inferred_yield) = self.infer_block_yield(block, environment) {
                        let mut nested2 = environment.clone();
                        self.block_expected(
                            block,
                            substitutions,
                            &mut nested2,
                            origin,
                            Some(&inferred_yield),
                        )?;
                    }
                }
            }
            ExprKind::Closure {
                params,
                declared_return,
                body,
            } => {
                let mut nested = environment.clone();
                for parameter in params {
                    self.ty(&mut parameter.ty, substitutions, origin)?;
                    nested.insert(parameter.name.clone(), parameter.ty.clone());
                }
                if let Some(ty) = declared_return {
                    self.ty(ty, substitutions, origin)?;
                }
                let prev_ret = std::mem::replace(
                    &mut self.current_return_type,
                    declared_return.clone(),
                );
                let res = self.block(body, substitutions, &mut nested, origin);
                self.current_return_type = prev_ret;
                res?;
            }
            ExprKind::FormatString { parts } => {
                for part in parts {
                    if let crate::ast::FormatPart::Expr(inner) = part {
                        self.expression(inner, substitutions, environment, origin)?;
                    }
                }
            }
            ExprKind::Str(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Ident(_) => {}
            ExprKind::Specialize { .. } => unreachable!(),
        }
        Ok(())
    }

    fn infer(
        &self,
        expression: &Expr,
        environment: &BTreeMap<String, TypeName>,
    ) -> Option<TypeName> {
        let named = |name: &str| TypeName::Named {
            name: name.into(),
            span: expression.span,
        };
        match &expression.kind {
            ExprKind::Int(_) => Some(TypeName::Int),
            ExprKind::Float(_) => Some(TypeName::Float),
            ExprKind::Str(_) | ExprKind::FormatString { .. } => Some(TypeName::String),
            ExprKind::Bool(_) => Some(TypeName::Bool),
            ExprKind::Ident(name) => environment
                .get(name)
                .or_else(|| self.function_types.get(name))
                .filter(
                    |ty| !matches!(ty, TypeName::Named { name, .. } if name == "$qi$unknown_local"),
                )
                .cloned(),
            ExprKind::Closure {
                params,
                declared_return,
                body,
            } => {
                let mut nested = environment.clone();
                for parameter in params {
                    nested.insert(parameter.name.clone(), parameter.ty.clone());
                }
                let return_type = match declared_return {
                    Some(ty) => Some(ty.clone()),
                    None => self.infer_block_return(body, &nested)?,
                };
                Some(TypeName::Function {
                    parameters: params
                        .iter()
                        .map(|parameter| parameter.ty.clone())
                        .collect(),
                    return_type: return_type.map(Box::new),
                    span: expression.span,
                })
            }
            ExprKind::ListNew { ty } => Some(ty.clone()),
            ExprKind::ListInit { ty, .. } => Some((**ty).clone()),
            ExprKind::MapInit(init) => Some(init.ty.clone()),
            ExprKind::FixedArrayRepeat { value, len } => {
                let elem_name = match self.infer(value, environment)? {
                    TypeName::Int => "Int",
                    TypeName::Float => "Float",
                    TypeName::Bool => "Bool",
                    _ => return None,
                };
                Some(named(&crate::fixed_array_struct_name(elem_name, *len)))
            }
            ExprKind::ListLiteral { elements } => elements
                .first()
                .and_then(|elem| self.infer(elem, environment))
                .map(|element| TypeName::List {
                    element: Box::new(element),
                    span: expression.span,
                }),
            ExprKind::MapLiteral { entries } => entries.first().and_then(|(k, v)| {
                Some(TypeName::Applied {
                    name: "Map".into(),
                    name_span: expression.span,
                    args: vec![self.infer(k, environment)?, self.infer(v, environment)?],
                    span: expression.span,
                })
            }),
            ExprKind::StructConstruct { name, .. } => Some(named(name)),
            ExprKind::EnumConstruct { name, variant, .. } => {
                if let Some(mangled) = self
                    .traits
                    .static_methods
                    .get(&(name.clone(), variant.clone()))
                {
                    self.returns.get(mangled).cloned().flatten()
                } else {
                    Some(named(name))
                }
            }
            ExprKind::Call { callee, args, .. } => match callee.as_str() {
                "list_append" | "list_set" | "list_remove" => args
                    .first()
                    .and_then(|value| self.infer(value, environment)),
                "list_get" => match args
                    .first()
                    .and_then(|value| self.infer(value, environment))
                {
                    Some(TypeName::List { element, .. }) => Some(*element),
                    Some(TypeName::Named { name, .. }) => {
                        crate::decode_fixed_array_struct_name(&name).map(|(elem_name, _)| {
                            match elem_name {
                                "Int" => TypeName::Int,
                                "Float" => TypeName::Float,
                                "Bool" => TypeName::Bool,
                                _ => unreachable!(),
                            }
                        })
                    }
                    _ => None,
                },
                "list_length"
                | "string_length"
                | "string_char_at"
                | "string_index_of"
                | "float_to_int"
                | "option_unwrap_or_int"
                | "result_unwrap_or_int" => Some(TypeName::Int),
                "float_from_string" | "int_to_float" => Some(TypeName::Float),
                "string_concat"
                | "string_from_char"
                | "string_with_char_at"
                | "string_slice_chars"
                | "int_to_string"
                | "float_to_string"
                | "result_error_or_int"
                | "crypto_sha256"
                | "crypto_hmac_sha256"
                | "codec_base64url_encode"
                | "codec_base64url_decode"
                | "codec_hex_to_base64url"
                | "string_to_lower_ascii"
                | "string_to_upper_ascii"
                | "string_trim_ascii"
                | "pattern_exec_native"
                | "json_query_native"
                | "net_inspect_native"
                | "read_line" => Some(TypeName::String),
                "string_equals"
                | "string_is_empty"
                | "string_contains"
                | "path_is_absolute"
                | "option_is_some_int"
                | "result_is_ok_int"
                | "crypto_constant_time_eq" => Some(TypeName::Bool),
                "int_from_string"
                | "int_checked_divide"
                | "result_ok_int"
                | "result_err_int" => Some(named("ResultInt")),
                "option_some_int" | "option_none_int" => Some(named("OptionInt")),
                _ => {
                    let mut parts = callee.split('.');
                    let root = parts.next().unwrap_or(callee);
                    if environment.contains_key(root) {
                        let rest: Vec<&str> = parts.collect();
                        if rest.is_empty() {
                            let TypeName::Function { return_type, .. } =
                                environment.get(root)?.clone()
                            else {
                                return None;
                            };
                            return return_type.map(|ty| *ty);
                        }
                        let mut receiver = Expr {
                            span: expression.span,
                            kind: ExprKind::Ident(root.into()),
                        };
                        for field in &rest[..rest.len() - 1] {
                            receiver = Expr {
                                span: expression.span,
                                kind: ExprKind::FieldRead {
                                    value: Box::new(receiver),
                                    field: (*field).into(),
                                    field_span: expression.span,
                                },
                            };
                        }
                        let method = *rest.last().unwrap();
                        self.infer_method_or_field_call(&receiver, method, environment)
                    } else {
                        self.returns.get(callee).cloned().flatten()
                    }
                }
            },
            ExprKind::Invoke { callee, .. } => {
                if let ExprKind::FieldRead { value, field, .. } = &callee.kind {
                    if let Some(ret) = self.infer_method_or_field_call(value, field, environment) {
                        return Some(ret);
                    }
                }
                let TypeName::Function { return_type, .. } = self.infer(callee, environment)?
                else {
                    return None;
                };
                return_type.map(|ty| *ty)
            }
            ExprKind::FieldRead { value, field, .. } => {
                let TypeName::Named { name, .. } = self.infer(value, environment)? else {
                    return None;
                };
                let declaration = self.concrete_types.get(&name)?;
                let TypeDeclKind::Struct(fields) = &declaration.kind else {
                    return None;
                };
                fields
                    .iter()
                    .find(|member| member.name == *field)
                    .map(|member| member.ty.clone())
            }
            ExprKind::Unary { op: UnOp::Not, .. } => Some(TypeName::Bool),
            ExprKind::Unary { expr, .. } => self.infer(expr, environment),
            ExprKind::ValueBlock { block } => self.infer_block_yield(block, environment),
            ExprKind::Try { expr } => {
                let inner_ty = self.infer(expr, environment)?;
                match inner_ty {
                    TypeName::Named { name, .. }
                        if name == "ResultInt" || name == "OptionInt" =>
                    {
                        Some(TypeName::Int)
                    }
                    TypeName::Named { name, .. } => {
                        let decl = self.concrete_types.get(&name)?;
                        let TypeDeclKind::Enum(variants) = &decl.kind else {
                            return None;
                        };
                        variants
                            .iter()
                            .find(|v| matches!(v.name.as_str(), "Ok" | "Some") && v.payloads.len() == 1)
                            .map(|v| v.payloads[0].clone())
                    }
                    _ => None,
                }
            }
            ExprKind::Binary { op, left, .. } => match op {
                BinOp::Add
                | BinOp::Sub
                | BinOp::Mul
                | BinOp::Div
                | BinOp::Rem
                | BinOp::BitAnd
                | BinOp::BitOr
                | BinOp::BitXor
                | BinOp::Shl
                | BinOp::Shr => self.infer(left, environment),
                _ => Some(TypeName::Bool),
            },
            _ => None,
        }
    }

    fn try_desugar_map_method(
        &mut self,
        recv: Expr,
        method: &str,
        method_span: Span,
        args: &mut Vec<Expr>,
        span: Span,
        environment: &BTreeMap<String, TypeName>,
    ) -> Result<Option<Expr>, SemanticError> {
        let Some(TypeName::Named { name, .. }) = self.infer(&recv, environment) else {
            return Ok(None);
        };
        let Some((origin_name, type_args)) = self.origins.get(&name).cloned() else {
            return Ok(None);
        };
        if origin_name != "Map" || type_args.len() != 2 {
            return Ok(None);
        }
        let (fn_name, expected_args, is_empty_cmp) = match method {
            "len" => ("map_length", 0usize, false),
            "is_empty" => ("map_length", 0usize, true),
            "contains" => ("map_contains", 1, false),
            "get" => ("map_get", 2, false),
            "put" => ("map_put", 2, false),
            "remove" => ("map_remove", 1, false),
            "keys" => ("map_keys", 0, false),
            "values" => ("map_values", 0, false),
            _ => return Ok(None),
        };
        if args.len() != expected_args {
            return Err(semantic(
                "QI4006",
                format!(
                    "method `{method}` on Map takes {expected_args} argument(s), found {}",
                    args.len()
                ),
                span,
            ));
        }
        let instantiated = self.instantiate_function(fn_name, &type_args, span)?;
        let mut call_args = Vec::with_capacity(args.len() + 1);
        call_args.push(recv);
        call_args.append(args);
        let call_expr = Expr {
            span,
            kind: ExprKind::Call {
                callee: instantiated,
                callee_span: method_span,
                args: call_args,
            },
        };
        if is_empty_cmp {
            Ok(Some(Expr {
                span,
                kind: ExprKind::Binary {
                    op: BinOp::Eq,
                    left: Box::new(call_expr),
                    right: Box::new(Expr {
                        span,
                        kind: ExprKind::Int(0),
                    }),
                },
            }))
        } else {
            Ok(Some(call_expr))
        }
    }

    fn infer_method_or_field_call(
        &self,
        receiver: &Expr,
        method: &str,
        environment: &BTreeMap<String, TypeName>,
    ) -> Option<TypeName> {
        let recv_ty = self.infer(receiver, environment)?;
        match recv_ty {
            TypeName::String => {
                return match method {
                    "len" | "index_of" | "char_at" => Some(TypeName::Int),
                    "is_empty" | "contains" | "equals" | "starts_with" | "ends_with" => {
                        Some(TypeName::Bool)
                    }
                    "upper"
                    | "to_upper"
                    | "to_upper_ascii"
                    | "lower"
                    | "to_lower"
                    | "to_lower_ascii"
                    | "trim"
                    | "trim_ascii"
                    | "slice" => Some(TypeName::String),
                    _ => None,
                };
            }
            TypeName::List { element, .. } => {
                return match method {
                    "len" => Some(TypeName::Int),
                    "is_empty" => Some(TypeName::Bool),
                    "get" => Some(*element),
                    "push" | "append" | "set" | "remove" => Some(TypeName::List {
                        element,
                        span: receiver.span,
                    }),
                    _ => None,
                };
            }
            TypeName::Named { name, .. } => {
                if let Some((origin_name, type_args)) = self.origins.get(&name) {
                    if origin_name == "Map" && type_args.len() == 2 {
                        return match method {
                            "len" => Some(TypeName::Int),
                            "is_empty" | "contains" => Some(TypeName::Bool),
                            "get" => Some(type_args[1].clone()),
                            "put" | "remove" => Some(TypeName::Named {
                                name: name.clone(),
                                span: receiver.span,
                            }),
                            "keys" => Some(TypeName::List {
                                element: Box::new(type_args[0].clone()),
                                span: receiver.span,
                            }),
                            "values" => Some(TypeName::List {
                                element: Box::new(type_args[1].clone()),
                                span: receiver.span,
                            }),
                            _ => None,
                        };
                    }
                }
                if let Some(declaration) = self.concrete_types.get(&name) {
                    if let TypeDeclKind::Struct(fields) = &declaration.kind {
                        if let Some(member) = fields.iter().find(|f| f.name == method) {
                            if let TypeName::Function { return_type, .. } = &member.ty {
                                return return_type.clone().map(|ty| *ty);
                            }
                        }
                    }
                }
                if let Some(mangled) = self
                    .traits
                    .inherent_methods
                    .get(&(name.clone(), method.to_owned()))
                {
                    return self.returns.get(mangled).cloned().flatten();
                }
                if let Some(impls) = self
                    .traits
                    .iface_methods
                    .get(&(name, method.to_owned()))
                {
                    if impls.len() == 1 {
                        return self.returns.get(&impls[0].1).cloned().flatten();
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn infer_block_yield(
        &self,
        body: &Block,
        environment: &BTreeMap<String, TypeName>,
    ) -> Option<TypeName> {
        let mut pending = vec![(body, environment.clone())];
        while let Some((block, mut env)) = pending.pop() {
            for statement in &block.stmts {
                if self.observe.is_some_and(|observe| !observe(1)) {
                    return None;
                }
                match statement {
                    Stmt::Let {
                        name, ty, value, ..
                    } => {
                        if let Some(ann) = ty {
                            env.insert(name.clone(), ann.clone());
                        } else if let Some(inferred) = self.infer(value, &env) {
                            env.insert(name.clone(), inferred);
                        }
                    }
                    Stmt::Yield { value, .. } => {
                        if let Some(ty) = self.infer(value, &env) {
                            if !self.is_uninstantiated_generic_type(&ty) {
                                return Some(ty);
                            }
                        }
                    }
                    Stmt::If {
                        then_block,
                        else_block,
                        ..
                    } => {
                        pending.push((then_block, env.clone()));
                        if let Some(block) = else_block {
                            pending.push((block, env.clone()));
                        }
                    }
                    Stmt::Match { arms, .. } => {
                        for arm in arms {
                            let mut nested = env.clone();
                            self.bind_pattern_types(&arm.pattern, &mut nested);
                            pending.push((&arm.body, nested));
                        }
                    }
                    _ => {}
                }
            }
        }
        None
    }

    fn infer_block_return(
        &self,
        body: &Block,
        environment: &BTreeMap<String, TypeName>,
    ) -> Option<Option<TypeName>> {
        let mut pending = vec![(body, environment.clone())];
        let mut inferred = None;
        while let Some((block, mut environment)) = pending.pop() {
            for statement in &block.stmts {
                if self.observe.is_some_and(|observe| !observe(1)) {
                    return None;
                }
                match statement {
                    Stmt::Let {
                        name, ty, value, ..
                    } => {
                        if let Some(ann) = ty {
                            environment.insert(name.clone(), ann.clone());
                        } else if let Some(inferred) = self.infer(value, &environment) {
                            environment.insert(name.clone(), inferred);
                        }
                    }
                    Stmt::Return {
                        value: Some(value), ..
                    } => {
                        let ty = self.infer(value, &environment)?;
                        if inferred
                            .as_ref()
                            .is_some_and(|existing| type_key(existing) != type_key(&ty))
                        {
                            return None;
                        }
                        inferred = Some(ty);
                    }
                    Stmt::If {
                        then_block,
                        else_block,
                        ..
                    } => {
                        pending.push((then_block, environment.clone()));
                        if let Some(block) = else_block {
                            pending.push((block, environment.clone()));
                        }
                    }
                    Stmt::While { body, .. } => pending.push((body, environment.clone())),
                    Stmt::For { var, body, .. } => {
                        let mut nested = environment.clone();
                        nested.insert(var.clone(), TypeName::Int);
                        pending.push((body, nested));
                    }
                    Stmt::ForEach {
                        var,
                        iterable,
                        body,
                        ..
                    } => {
                        let mut nested = environment.clone();
                        if let Some(TypeName::List { element, .. }) =
                            self.infer(iterable, &environment)
                        {
                            nested.insert(var.clone(), *element);
                        }
                        pending.push((body, nested));
                    }
                    Stmt::Match { arms, .. } => {
                        for arm in arms {
                            let mut nested = environment.clone();
                            self.bind_pattern_types(&arm.pattern, &mut nested);
                            pending.push((&arm.body, nested));
                        }
                    }
                    _ => {}
                }
            }
        }
        Some(inferred)
    }

    fn bind_pattern_types(
        &self,
        pattern: &MatchPattern,
        environment: &mut BTreeMap<String, TypeName>,
    ) {
        let MatchPattern::Variant {
            ty,
            variant,
            bindings,
            ..
        } = pattern
        else {
            return;
        };
        let Some(declaration) = self.concrete_types.get(ty) else {
            return;
        };
        let TypeDeclKind::Enum(variants) = &declaration.kind else {
            return;
        };
        let Some(member) = variants.iter().find(|member| member.name == *variant) else {
            return;
        };
        for ((name, _), payload) in bindings.iter().flatten().zip(&member.payloads) {
            environment.insert(name.clone(), payload.clone());
        }
    }

    fn unify(
        &self,
        parameter: &TypeName,
        actual: &TypeName,
        parameters: &[TypeParam],
        inferred: &mut BTreeMap<String, TypeName>,
    ) {
        match parameter {
            TypeName::Function {
                parameters: expected,
                return_type: expected_return,
                ..
            } => {
                if let TypeName::Function {
                    parameters: actual,
                    return_type: actual_return,
                    ..
                } = actual
                {
                    if expected.len() == actual.len() {
                        for (parameter, actual) in expected.iter().zip(actual) {
                            self.unify(parameter, actual, parameters, inferred);
                        }
                        let unit = TypeName::Named {
                            name: "Unit".into(),
                            span: control_span(),
                        };
                        self.unify(
                            expected_return.as_deref().unwrap_or(&unit),
                            actual_return.as_deref().unwrap_or(&unit),
                            parameters,
                            inferred,
                        );
                    }
                }
            }
            TypeName::Named { name, .. }
                if parameters.iter().any(|parameter| parameter.name == *name) =>
            {
                inferred
                    .entry(name.clone())
                    .or_insert_with(|| actual.clone());
            }
            TypeName::List { element, .. } => {
                if let TypeName::List {
                    element: actual, ..
                } = actual
                {
                    self.unify(element, actual, parameters, inferred);
                }
            }
            TypeName::Applied { name, args, .. } => {
                if let TypeName::Named { name: actual, .. } = actual {
                    if let Some((template, actual_args)) = self.origins.get(actual) {
                        if template == name {
                            for (parameter, actual) in args.iter().zip(actual_args) {
                                self.unify(parameter, actual, parameters, inferred);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn function_type(function: &FnDecl) -> TypeName {
    TypeName::Function {
        parameters: function
            .params
            .iter()
            .map(|parameter| parameter.ty.clone())
            .collect(),
        return_type: function.declared_return.clone().map(Box::new),
        span: function.span,
    }
}

fn validate_parameters(parameters: &[TypeParam]) -> Result<(), SemanticError> {
    let mut seen = HashSet::new();
    for parameter in parameters {
        if is_scalar_type_name(&parameter.name)
            || is_reserved_name(&parameter.name)
            || !seen.insert(&parameter.name)
        {
            return Err(semantic(
                "QI4401",
                format!("invalid or duplicate type parameter `{}`", parameter.name),
                parameter.span,
            ));
        }
    }
    Ok(())
}

fn substitutions(
    parameters: &[TypeParam],
    arguments: &[TypeName],
    span: Span,
) -> Result<BTreeMap<String, TypeName>, SemanticError> {
    if parameters.len() != arguments.len() {
        return Err(semantic(
            "QI4402",
            format!(
                "generic declaration expects {} type arguments, found {}",
                parameters.len(),
                arguments.len()
            ),
            span,
        ));
    }
    Ok(parameters
        .iter()
        .zip(arguments)
        .map(|(parameter, argument)| (parameter.name.clone(), argument.clone()))
        .collect())
}

fn instance_key(name: &str, arguments: &[TypeName]) -> String {
    format!(
        "{name}<{}>",
        arguments.iter().map(type_key).collect::<Vec<_>>().join(",")
    )
}

pub(super) fn type_key(ty: &TypeName) -> String {
    match ty {
        TypeName::Function {
            parameters,
            return_type,
            ..
        } => format!(
            "fun({})->{}",
            parameters
                .iter()
                .map(type_key)
                .collect::<Vec<_>>()
                .join(","),
            return_type
                .as_deref()
                .map(type_key)
                .unwrap_or_else(|| "Unit".into()),
        ),
        TypeName::String => "String".into(),
        TypeName::Bool => "Bool".into(),
        TypeName::Int => "Int".into(),
        TypeName::Float => "Float".into(),
        TypeName::Named { name, .. } => name.clone(),
        TypeName::List { element, .. } => format!("List<{}>", type_key(element)),
        TypeName::FixedArray { element, len, .. } => format!("[{}; {}]", type_key(element), len),
        TypeName::Applied { name, args, .. } => instance_key(name, args),
    }
}

fn type_span(ty: &TypeName) -> Span {
    match ty {
        TypeName::Applied { span, .. }
        | TypeName::Function { span, .. }
        | TypeName::Named { span, .. }
        | TypeName::List { span, .. }
        | TypeName::FixedArray { span, .. } => *span,
        _ => control_span(),
    }
}

fn statement_span(statement: &mut Stmt) -> &mut Span {
    match statement {
        Stmt::Let { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::Expr { span, .. }
        | Stmt::Yield { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::If { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. }
        | Stmt::ForEach { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span } => span,
    }
}

fn needs_specialization(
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
            if !declaration.type_params.is_empty() {
                return Ok(true);
            }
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
            if !function.type_params.is_empty() {
                return Ok(true);
            }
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
            Visit::Type(TypeName::Applied { .. })
            | Visit::Expression(Expr {
                kind:
                    ExprKind::Specialize { .. }
                    | ExprKind::ListLiteral { .. }
                    | ExprKind::MapLiteral { .. }
                    | ExprKind::FixedArrayRepeat { .. },
                ..
            }) => return Ok(true),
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
                        Stmt::Let { ty, value, .. } => {
                            if let Some(ann) = ty {
                                pending.push(Visit::Type(ann));
                            }
                            pending.push(Visit::Expression(value));
                        }
                        Stmt::Assign { value, .. }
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
                                if let MatchPattern::Variant { type_args, .. } = &arm.pattern {
                                    if !type_args.is_empty() {
                                        return Ok(true);
                                    }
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
                    if maps::is_function(callee) || callee == "Map" {
                        return Ok(true);
                    }
                    pending.extend(args.iter().map(Visit::Expression));
                }
                ExprKind::Invoke { callee, args } => {
                    pending.push(Visit::Expression(callee));
                    pending.extend(args.iter().map(Visit::Expression));
                }
                ExprKind::ListNew { ty } => pending.push(Visit::Type(ty)),
                ExprKind::StructConstruct { fields, base, .. } => {
                    pending.extend(fields.iter().map(|(_, _, value)| Visit::Expression(value)));
                    if let Some(base_expr) = base {
                        pending.push(Visit::Expression(base_expr));
                    }
                }
                ExprKind::EnumConstruct { name, payloads, .. } => {
                    if matches!(name.as_str(), "Option" | "Result") {
                        return Ok(true);
                    }
                    pending.extend(payloads.iter().flatten().map(Visit::Expression))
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
                ExprKind::FormatString { parts } => {
                    for part in parts {
                        if let crate::ast::FormatPart::Expr(inner) = part {
                            pending.push(Visit::Expression(inner));
                        }
                    }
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
