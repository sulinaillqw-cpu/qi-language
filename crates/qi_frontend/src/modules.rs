//! Source namespaces are resolved before semantic typing. The shared HIR stays
//! unchanged, and legacy direct source files retain their original identities.
use super::*;
use std::collections::BTreeMap;

struct Symbol {
    canonical: String,
    is_type: bool,
    is_const: bool,
    is_private: bool,
}

struct Namespace {
    name: String,
    package: Option<String>,
    qualified: bool,
    symbols: BTreeMap<String, Symbol>,
}

pub(super) fn resolve_units(
    units: &[SourceUnit],
    observe: Option<&dyn Fn(u64) -> bool>,
    definitions: Option<&DefinitionIndex>,
) -> Result<Option<Vec<SourceUnit>>, SemanticError> {
    let paths: Vec<_> = units
        .iter()
        .map(|unit| source_module(unit))
        .collect::<Result<_, _>>()?;
    let flat = units.iter().zip(&paths).all(|(unit, (_, package))| {
        unit.module.is_none()
            && unit.imports.is_empty()
            && package.is_none()
            && !implicit_nested(unit)
    });
    if flat && definitions.is_none() {
        return Ok(None);
    }
    let resolved = resolve_namespaces(units, paths, observe, definitions);
    // Legacy compilation does not run the namespace rewrite. Optional editor
    // recording can visit the same resolver without changing that compiler path
    // or replacing its existing diagnostics.
    if flat {
        if resolved.is_err() {
            if let Some(index) = definitions {
                index.mark_incomplete();
            }
        }
        return Ok(None);
    }
    resolved.map(Some)
}

fn resolve_namespaces(
    units: &[SourceUnit],
    paths: Vec<(String, Option<String>)>,
    observe: Option<&dyn Fn(u64) -> bool>,
    definitions: Option<&DefinitionIndex>,
) -> Result<Vec<SourceUnit>, SemanticError> {
    let mut namespaces = Vec::new();
    let mut by_name = BTreeMap::new();
    let mut legacy = BTreeMap::new();
    for (index, (unit, (derived, package))) in units.iter().zip(paths).enumerate() {
        observe_semantic(observe, unit_span(unit))?;
        let mut name = unit
            .module
            .as_ref()
            .map(|module| module.name.clone())
            .unwrap_or(derived);
        if let Some(package) = &package {
            if name != *package && !name.starts_with(&format!("{package}.")) {
                name = format!("{package}.{name}");
            }
        }
        if by_name.insert(name.clone(), index).is_some() {
            return Err(semantic(
                "QI4302",
                format!("duplicate source module `{name}`"),
                unit_span(unit),
            ));
        }
        let qualified = unit.module.is_some() || package.is_some() || implicit_nested(unit);
        let mut symbols = BTreeMap::new();
        for (short, span, is_type, is_const, is_private) in unit
            .functions
            .iter()
            .map(|decl| (&decl.name, decl.name_span, false, false, decl.is_private))
            .chain(
                unit.policy_tables
                    .iter()
                    .map(|decl| (&decl.name, decl.name_span, false, false, decl.is_private)),
            )
            .chain(
                unit.consts
                    .iter()
                    .map(|decl| (&decl.name, decl.name_span, false, true, decl.is_private)),
            )
            .chain(
                unit.types
                    .iter()
                    .map(|decl| (&decl.name, decl.name_span, true, false, decl.is_private)),
            )
            .chain(
                unit.interfaces
                    .iter()
                    .map(|decl| (&decl.name, decl.name_span, true, false, decl.is_private)),
            )
        {
            observe_semantic(observe, span)?;
            if is_reserved_name(short)
                || (is_scalar_type_name(short) && !(is_type && qualified && short == "BytesView"))
            {
                return Err(semantic(
                    "QI4005",
                    format!("declaration `{short}` collides with a reserved name"),
                    span,
                ));
            }
            let entry = package.is_none()
                && !is_type
                && !is_const
                && matches!(short.as_str(), "main" | "app_main");
            let flat_prelude_shadow = !qualified
                && is_type
                && matches!(short.as_str(), "Option" | "Result")
                && (is_private || units.len() > 1);
            let canonical = if (!qualified && !flat_prelude_shadow) || entry {
                short.clone()
            } else if is_type {
                crate::schema_type_name(Some(&name), short)
            } else {
                format!("{name}.{short}")
            };
            if let Some(definitions) = definitions {
                definitions.declare(&canonical, span);
            }
            if symbols
                .insert(
                    short.clone(),
                    Symbol {
                        canonical: canonical.clone(),
                        is_type,
                        is_const,
                        is_private,
                    },
                )
                .is_some()
            {
                return Err(semantic(
                    "QI4003",
                    format!("duplicate declaration `{short}`"),
                    span,
                ));
            }
            if !qualified && !is_private {
                if legacy.insert(short.clone(), (canonical, is_type)).is_some() {
                    return Err(semantic(
                        "QI4003",
                        format!("duplicate declaration `{short}`"),
                        span,
                    ));
                }
            }
        }
        namespaces.push(Namespace {
            name,
            package,
            qualified,
            symbols,
        });
    }
    let mut resolved = units.to_vec();
    for (index, unit) in resolved.iter_mut().enumerate() {
        let namespace = &namespaces[index];
        let mut imports = BTreeMap::new();
        let mut aliases = BTreeMap::new();
        for import in &unit.imports {
            observe_semantic(observe, import.span)?;
            let relative = namespace
                .package
                .as_ref()
                .map(|package| format!("{package}.{}", import.module));
            let target = relative
                .as_ref()
                .and_then(|name| by_name.get(name))
                .or_else(|| by_name.get(&import.module))
                .copied()
                .ok_or_else(|| {
                    semantic(
                        "QI4301",
                        format!("imported module `{}` was not supplied", import.module),
                        import.span,
                    )
                })?;
            if namespace.symbols.contains_key(&import.alias)
                || imports.insert(import.alias.clone(), target).is_some()
            {
                return Err(semantic(
                    "QI4303",
                    format!(
                        "import alias `{}` conflicts with another name",
                        import.alias
                    ),
                    import.span,
                ));
            }
            if let Some(span) = definitions.and_then(|index| index.import(import.span)) {
                aliases.insert(import.alias.clone(), span);
            }
        }
        let mut resolver = Resolver {
            namespace,
            namespaces: &namespaces,
            imports,
            aliases,
            legacy: &legacy,
            observe,
            definitions,
            type_params: std::collections::HashSet::new(),
            type_definitions: None,
            local_names: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        for declaration in &mut unit.types {
            resolver.set_type_parameters(&declaration.type_params);
            declaration.name = namespace.symbols[&declaration.name].canonical.clone();
            match &mut declaration.kind {
                TypeDeclKind::Struct(fields) => {
                    for field in fields {
                        if let Some(index) = definitions {
                            index.member_declaration(field.span);
                        }
                        resolver.ty(&mut field.ty)?;
                    }
                }
                TypeDeclKind::Enum(variants) => {
                    for variant in variants {
                        if let Some(index) = definitions {
                            index.member_declaration(variant.span);
                        }
                        for ty in &mut variant.payloads {
                            resolver.ty(ty)?;
                        }
                    }
                }
            }
        }
        for iface in &mut unit.interfaces {
            resolver.set_type_parameters(&[]);
            iface.name = namespace.symbols[&iface.name].canonical.clone();
            for method in &mut iface.methods {
                for parameter in &mut method.params {
                    resolver.ty(&mut parameter.ty)?;
                }
                if let Some(ty) = &mut method.declared_return {
                    resolver.ty(ty)?;
                }
            }
        }
        for imp in &mut unit.impls {
            if let Some((iface_name, iface_span)) = &mut imp.interface_name {
                resolver.name(iface_name, *iface_span, true)?;
            }
            resolver.name(&mut imp.target_name, imp.target_span, true)?;
            for method in &mut imp.methods {
                resolver.local_names.borrow_mut().clear();
                resolver.set_type_parameters(&method.decl.type_params);
                for parameter in &mut method.decl.params {
                    resolver.ty(&mut parameter.ty)?;
                    resolver
                        .local_names
                        .borrow_mut()
                        .insert(parameter.name.clone());
                }
                if let Some(ty) = &mut method.decl.declared_return {
                    resolver.ty(ty)?;
                }
                resolver.block(&mut method.decl.body, 0)?;
            }
        }
        for decl in &mut unit.consts {
            resolver.local_names.borrow_mut().clear();
            resolver.set_type_parameters(&[]);
            decl.name = namespace.symbols[&decl.name].canonical.clone();
            if let Some(ty) = &mut decl.ty {
                resolver.ty(ty)?;
            }
            resolver.expression(&mut decl.value, 0)?;
        }
        for table in &mut unit.policy_tables {
            resolver.local_names.borrow_mut().clear();
            resolver.set_type_parameters(&[]);
            table.name = namespace.symbols[&table.name].canonical.clone();
            for parameter in &mut table.params {
                resolver.ty(&mut parameter.ty)?;
                resolver
                    .local_names
                    .borrow_mut()
                    .insert(parameter.name.clone());
            }
            resolver.ty(&mut table.return_type)?;
            for rule in &mut table.rules {
                for pred in &mut rule.predicates {
                    resolver.expression(&mut pred.rhs, 0)?;
                    if let Some(end) = &mut pred.rhs_end {
                        resolver.expression(end, 0)?;
                    }
                }
                resolver.expression(&mut rule.result, 0)?;
            }
            if let Some((def_expr, _)) = &mut table.default_result {
                resolver.expression(def_expr, 0)?;
            }
        }
        for function in &mut unit.functions {
            resolver.local_names.borrow_mut().clear();
            resolver.set_type_parameters(&function.type_params);
            function.name = namespace.symbols[&function.name].canonical.clone();
            for parameter in &mut function.params {
                resolver.ty(&mut parameter.ty)?;
                resolver
                    .local_names
                    .borrow_mut()
                    .insert(parameter.name.clone());
            }
            if let Some(ty) = &mut function.declared_return {
                resolver.ty(ty)?;
            }
            resolver.block(&mut function.body, 0)?;
        }
        if namespace.qualified {
            unit.module = Some(ModuleDecl {
                name: namespace.name.clone(),
                span: unit_span(unit),
            });
        }
    }
    Ok(resolved)
}

fn source_module(unit: &SourceUnit) -> Result<(String, Option<String>), SemanticError> {
    let path = unit.path.replace('\\', "/");
    let (relative, package) = if let Some(dependency) = path.strip_prefix("deps/") {
        let (package, relative) = dependency.split_once("/src/").ok_or_else(|| {
            semantic(
                "QI4305",
                "dependency sources require deps/<alias>/src/<module>.qi",
                unit_span(unit),
            )
        })?;
        (relative, Some(package.to_owned()))
    } else {
        (
            path.strip_prefix("src/")
                .unwrap_or_else(|| path.rsplit('/').next().unwrap_or(&path)),
            None,
        )
    };
    let relative = relative.strip_suffix(".qi").unwrap_or(relative);
    let name = unit
        .module
        .as_ref()
        .map(|module| module.name.clone())
        .unwrap_or_else(|| relative.replace('/', "."));
    let must_validate = unit.module.is_some() || package.is_some() || relative.contains('/');
    if must_validate
        && name
            .split('.')
            .chain(package.iter().map(String::as_str))
            .any(|part| {
                let mut bytes = part.bytes();
                !bytes
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                    || !bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            })
    {
        return Err(semantic(
            "QI4305",
            format!(
                "source path `{}` cannot form an identifier namespace",
                unit.path
            ),
            unit_span(unit),
        ));
    }
    let name = package
        .as_ref()
        .map(|package| format!("{package}.{name}"))
        .unwrap_or(name);
    Ok((name, package))
}

fn implicit_nested(unit: &SourceUnit) -> bool {
    unit.path
        .replace('\\', "/")
        .strip_prefix("src/")
        .is_some_and(|relative| relative.contains('/'))
}

fn unit_span(unit: &SourceUnit) -> Span {
    unit.module
        .as_ref()
        .map(|module| module.span)
        .or_else(|| unit.imports.first().map(|import| import.span))
        .or_else(|| unit.consts.first().map(|decl| decl.name_span))
        .or_else(|| unit.policy_tables.first().map(|decl| decl.name_span))
        .or_else(|| unit.functions.first().map(|function| function.name_span))
        .or_else(|| unit.types.first().map(|declaration| declaration.name_span))
        .or_else(|| unit.interfaces.first().map(|iface| iface.name_span))
        .or_else(|| unit.impls.first().map(|imp| imp.span))
        .unwrap_or_else(control_span)
}

struct Resolver<'a> {
    namespace: &'a Namespace,
    namespaces: &'a [Namespace],
    imports: BTreeMap<String, usize>,
    aliases: BTreeMap<String, Span>,
    legacy: &'a BTreeMap<String, (String, bool)>,
    observe: Option<&'a dyn Fn(u64) -> bool>,
    definitions: Option<&'a DefinitionIndex>,
    type_params: std::collections::HashSet<String>,
    type_definitions: Option<HashMap<String, Span>>,
    local_names: std::cell::RefCell<std::collections::HashSet<String>>,
}

impl Resolver<'_> {
    fn set_type_parameters(&mut self, parameters: &[TypeParam]) {
        self.type_params = parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect();
        self.type_definitions = self.definitions.map(|index| {
            parameters
                .iter()
                .map(|parameter| {
                    index.record(parameter.span, parameter.span);
                    (parameter.name.clone(), parameter.span)
                })
                .collect()
        });
    }

    fn record_name(&self, original: &str, canonical: &str, span: Span) {
        if let Some(index) = self.definitions {
            index.named(canonical, span);
            if let Some((alias, member)) = original.split_once('.') {
                let uses_alias = self.imports.get(alias).is_some_and(|namespace| {
                    self.namespaces[*namespace].symbols.contains_key(member)
                });
                if uses_alias {
                    if let (Some(declaration), Some(token)) =
                        (self.aliases.get(alias), index.identifier(span, false))
                    {
                        index.record(token, *declaration);
                    }
                }
            }
        }
    }

    fn name(&self, name: &mut String, span: Span, require_type: bool) -> Result<(), SemanticError> {
        observe_semantic(self.observe, span)?;
        if !require_type
            && self
                .local_names
                .borrow()
                .contains(name.split('.').next().unwrap_or(name))
        {
            if let Some(index) = self.definitions {
                index.call_members(span);
            }
            return Ok(());
        }
        if require_type && self.type_params.contains(name.as_str()) {
            if let (Some(index), Some(parameters)) = (self.definitions, &self.type_definitions) {
                if let Some(declaration) = parameters.get(name.as_str()) {
                    index.record(span, *declaration);
                }
            }
            return Ok(());
        }
        let symbol = if let Some((prefix, member)) = name.split_once('.') {
            let found: Option<(&Namespace, &Symbol)> = self
                .imports
                .get(prefix)
                .and_then(|index| {
                    let ns = &self.namespaces[*index];
                    ns.symbols.get(member).map(|sym| (ns, sym))
                })
                .or_else(|| {
                    name.strip_prefix(&format!("{}.", self.namespace.name))
                        .and_then(|member| {
                            self.namespace
                                .symbols
                                .get(member)
                                .map(|sym| (self.namespace, sym))
                        })
                })
                .or_else(|| {
                    // Full module names are accepted only when that module was imported.
                    self.imports.values().find_map(|index| {
                        let ns = &self.namespaces[*index];
                        name.strip_prefix(&format!("{}.", ns.name))
                            .and_then(|member| ns.symbols.get(member).map(|sym| (ns, sym)))
                    })
                });
            let (target_ns, sym) = found.ok_or_else(|| {
                let suggestion = self
                    .imports
                    .get(prefix)
                    .map(|idx| &self.namespaces[*idx])
                    .and_then(|ns| {
                        let candidates = ns.symbols.iter().filter_map(|(k, v)| {
                            if (!v.is_private || ns.name == self.namespace.name)
                                && (!require_type || v.is_type)
                            {
                                Some(k.as_str())
                            } else {
                                None
                            }
                        });
                        super::suggest_closest(member, candidates)
                    });
                let suffix = match suggestion {
                    Some(best) => format!("; did you mean `{prefix}.{best}`?"),
                    None => String::new(),
                };
                semantic(
                    "QI4304",
                    format!(
                        "namespace member `{name}` is unavailable; import its module and check the member name{suffix}"
                    ),
                    span,
                )
            })?;
            if sym.is_private && target_ns.name != self.namespace.name {
                return Err(semantic(
                    "QI4306",
                    format!(
                        "member `{name}` is private to module `{}`",
                        target_ns.name
                    ),
                    span,
                ));
            }
            sym
        } else if let Some(symbol) = self.namespace.symbols.get(name) {
            symbol
        } else if !self.namespace.qualified && self.legacy.contains_key(name) {
            let (canonical, is_type) = &self.legacy[name];
            if require_type && !*is_type {
                return Err(semantic("QI4101", format!("`{name}` is not a type"), span));
            }
            self.record_name(name, canonical, span);
            *name = canonical.clone();
            return Ok(());
        } else if is_reserved_name(name)
            || is_scalar_type_name(name)
            || matches!(name.as_str(), "Option" | "Result" | "view_len" | "load_view_u8")
        {
            return Ok(());
        } else {
            return Err(semantic(
                if require_type { "QI4101" } else { "QI4004" },
                format!(
                    "unknown {} `{name}` in module `{}`",
                    if require_type { "type" } else { "function" },
                    self.namespace.name
                ),
                span,
            ));
        };
        if require_type && !symbol.is_type {
            return Err(semantic(
                "QI4304",
                format!("namespace member `{name}` is not a type"),
                span,
            ));
        }
        self.record_name(name, &symbol.canonical, span);
        *name = symbol.canonical.clone();
        Ok(())
    }

    fn ty(&self, ty: &mut TypeName) -> Result<(), SemanticError> {
        match ty {
            TypeName::Function {
                parameters,
                return_type,
                ..
            } => {
                for parameter in parameters {
                    self.ty(parameter)?;
                }
                if let Some(ty) = return_type {
                    self.ty(ty)?;
                }
                Ok(())
            }
            TypeName::Applied {
                name,
                name_span,
                args,
                ..
            } => {
                self.name(name, *name_span, true)?;
                for argument in args {
                    self.ty(argument)?;
                }
                Ok(())
            }
            TypeName::List { element, .. } | TypeName::FixedArray { element, .. } => {
                self.ty(element)
            }
            TypeName::Named { name, span } => self.name(name, *span, true),
            _ => Ok(()),
        }
    }

    fn block(&self, block: &mut Block, depth: usize) -> Result<(), SemanticError> {
        observe_semantic(self.observe, block.span)?;
        if depth >= 128 {
            return Err(semantic(
                "QI4102",
                "module resolution recursion exceeds 128",
                block.span,
            ));
        }
        let inherited = self.local_names.borrow().clone();
        for statement in &mut block.stmts {
            match statement {
                Stmt::Let {
                    name, ty, value, ..
                } => {
                    if let Some(ty) = ty {
                        self.ty(ty)?;
                    }
                    self.expression(value, depth + 1)?;
                    self.local_names.borrow_mut().insert(name.clone());
                }
                Stmt::Assign {
                    name,
                    name_span,
                    value,
                    ..
                } => {
                    if !self.local_names.borrow().contains(name.as_str())
                        && self
                            .namespace
                            .symbols
                            .get(name.as_str())
                            .is_some_and(|s| s.is_const)
                    {
                        return Err(semantic(
                            "QI4704",
                            format!("cannot assign to constant `{name}`"),
                            *name_span,
                        ));
                    }
                    self.expression(value, depth + 1)?;
                }
                Stmt::Yield { value, .. } | Stmt::Expr { expr: value, .. } => {
                    self.expression(value, depth + 1)?;
                }
                Stmt::Return { value, .. } => {
                    if let Some(value) = value {
                        self.expression(value, depth + 1)?;
                    }
                }
                Stmt::If {
                    cond,
                    then_block,
                    else_block,
                    ..
                } => {
                    self.expression(cond, depth + 1)?;
                    self.block(then_block, depth + 1)?;
                    if let Some(block) = else_block {
                        self.block(block, depth + 1)?;
                    }
                }
                Stmt::While { cond, body, .. } => {
                    self.expression(cond, depth + 1)?;
                    self.block(body, depth + 1)?;
                }
                Stmt::For {
                    var,
                    start,
                    end,
                    body,
                    ..
                } => {
                    self.expression(start, depth + 1)?;
                    self.expression(end, depth + 1)?;
                    let before = self.local_names.borrow().clone();
                    self.local_names.borrow_mut().insert(var.clone());
                    self.block(body, depth + 1)?;
                    *self.local_names.borrow_mut() = before;
                }
                Stmt::ForEach {
                    var,
                    iterable,
                    body,
                    ..
                } => {
                    self.expression(iterable, depth + 1)?;
                    let before = self.local_names.borrow().clone();
                    self.local_names.borrow_mut().insert(var.clone());
                    self.block(body, depth + 1)?;
                    *self.local_names.borrow_mut() = before;
                }
                Stmt::Match {
                    scrutinee, arms, ..
                } => {
                    self.expression(scrutinee, depth + 1)?;
                    for arm in arms {
                        let before = self.local_names.borrow().clone();
                        if let MatchPattern::Variant {
                            ty,
                            ty_span,
                            type_args,
                            bindings,
                            variant_span,
                            ..
                        } = &mut arm.pattern
                        {
                            if let Some(index) = self.definitions {
                                index.member(*variant_span);
                            }
                            self.name(ty, *ty_span, true)?;
                            for argument in type_args {
                                self.ty(argument)?;
                            }
                            for (name, _) in bindings.iter().flatten() {
                                self.local_names.borrow_mut().insert(name.clone());
                            }
                        }
                        if let Some(guard) = &mut arm.guard {
                            self.expression(guard, depth + 1)?;
                        }
                        self.block(&mut arm.body, depth + 1)?;
                        *self.local_names.borrow_mut() = before;
                    }
                }
                Stmt::Break { .. } | Stmt::Continue { .. } => {}
            }
        }
        *self.local_names.borrow_mut() = inherited;
        Ok(())
    }

    fn expression(&self, expression: &mut Expr, depth: usize) -> Result<(), SemanticError> {
        observe_semantic(self.observe, expression.span)?;
        if depth >= 128 {
            return Err(semantic(
                "QI4102",
                "module expression recursion exceeds 128",
                expression.span,
            ));
        }
        if let Some(mut name) = qualified_value_name(expression) {
            let root = name.split('.').next().unwrap_or(&name);
            let namespace_value = !self.local_names.borrow().contains(root)
                && (self.imports.contains_key(root)
                    || name.starts_with(&format!("{}.", self.namespace.name))
                    || self.imports.values().any(|index| {
                        name.starts_with(&format!("{}.", self.namespaces[*index].name))
                    }));
            if namespace_value {
                self.name(&mut name, expression.span, false)?;
                expression.kind = ExprKind::Ident(name);
                return Ok(());
            }
        }
        match &mut expression.kind {
            ExprKind::Specialize { type_args, value } => {
                for argument in type_args {
                    self.ty(argument)?;
                }
                self.expression(value, depth + 1)?;
            }
            ExprKind::Closure {
                params,
                declared_return,
                body,
            } => {
                let before = self.local_names.borrow().clone();
                for parameter in params {
                    self.ty(&mut parameter.ty)?;
                    self.local_names.borrow_mut().insert(parameter.name.clone());
                }
                if let Some(ty) = declared_return {
                    self.ty(ty)?;
                }
                self.block(body, depth + 1)?;
                *self.local_names.borrow_mut() = before;
            }
            ExprKind::ListNew { ty } => self.ty(ty)?,
            ExprKind::ListLiteral { elements } => {
                for element in elements {
                    self.expression(element, depth + 1)?;
                }
            }
            ExprKind::FixedArrayRepeat { value, .. } => {
                self.expression(value, depth + 1)?;
            }
            ExprKind::ListInit { ty, elements } => {
                self.ty(ty)?;
                for element in elements {
                    self.expression(element, depth + 1)?;
                }
            }
            ExprKind::MapLiteral { entries } => {
                for (key, value) in entries {
                    self.expression(key, depth + 1)?;
                    self.expression(value, depth + 1)?;
                }
            }
            ExprKind::MapInit(init) => {
                self.ty(&mut init.ty)?;
                for (key, value) in &mut init.entries {
                    self.expression(key, depth + 1)?;
                    self.expression(value, depth + 1)?;
                }
            }
            ExprKind::FormatString { parts } => {
                for part in parts {
                    if let crate::ast::FormatPart::Expr(inner) = part {
                        self.expression(inner, depth + 1)?;
                    }
                }
            }
            ExprKind::Call {
                callee,
                callee_span,
                args,
            } => {
                let root = callee.split('.').next().unwrap_or(callee);
                let is_local_method_or_callable = self.local_names.borrow().contains(root);
                if !is_local_method_or_callable {
                    self.name(callee, *callee_span, false)?;
                }
                for argument in args {
                    self.expression(argument, depth + 1)?;
                }
            }
            ExprKind::Invoke { callee, args } => {
                self.expression(callee, depth + 1)?;
                for argument in args {
                    self.expression(argument, depth + 1)?;
                }
            }
            ExprKind::StructConstruct {
                name,
                name_span,
                fields,
                base,
            } => {
                self.name(name, *name_span, true)?;
                for (_, span, value) in fields {
                    if let Some(index) = self.definitions {
                        index.member(*span);
                    }
                    self.expression(value, depth + 1)?;
                }
                if let Some(base_expr) = base {
                    self.expression(base_expr, depth + 1)?;
                }
            }
            ExprKind::EnumConstruct {
                name,
                name_span,
                variant_span,
                payloads,
                ..
            } => {
                self.name(name, *name_span, true)?;
                if let Some(index) = self.definitions {
                    index.member(*variant_span);
                }
                for value in payloads.iter_mut().flatten() {
                    self.expression(value, depth + 1)?;
                }
            }
            ExprKind::FieldRead {
                value, field_span, ..
            } => {
                if let Some(index) = self.definitions {
                    index.member(*field_span);
                }
                self.expression(value, depth + 1)?;
            }
            ExprKind::Unary { expr, .. } | ExprKind::Try { expr } => {
                self.expression(expr, depth + 1)?
            }
            ExprKind::ValueBlock { block } => {
                let before = self.local_names.borrow().clone();
                self.block(block, depth + 1)?;
                *self.local_names.borrow_mut() = before;
            }
            ExprKind::Binary { left, right, .. } => {
                self.expression(left, depth + 1)?;
                self.expression(right, depth + 1)?;
            }
            ExprKind::Ident(name) => {
                if !self.local_names.borrow().contains(name.as_str())
                    && (self.namespace.symbols.contains_key(name.as_str())
                        || self.legacy.contains_key(name.as_str()))
                {
                    self.name(name, expression.span, false)?;
                }
            }
            ExprKind::Str(_) | ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) => {}
        }
        Ok(())
    }
}

fn qualified_value_name(expression: &Expr) -> Option<String> {
    let mut parts = Vec::new();
    let mut value = expression;
    while let ExprKind::FieldRead {
        value: parent,
        field,
        ..
    } = &value.kind
    {
        parts.push(field.as_str());
        value = parent;
    }
    if parts.is_empty() {
        return None;
    }
    let ExprKind::Ident(root) = &value.kind else {
        return None;
    };
    parts.push(root.as_str());
    parts.reverse();
    Some(parts.join("."))
}
