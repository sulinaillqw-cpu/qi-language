//! Optional source resolutions emitted by the same scope and type checks as code generation.

use super::*;
use crate::lexer::{Token, TokenKind};
use lyi_diagnostics::SourceId;
use std::cell::{Cell, RefCell};

/// One checked identifier or field occurrence and its exact declaration token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceDefinition {
    pub occurrence: Span,
    pub declaration: Span,
}

/// An import alias has a distinct identity from the imported module path.
/// An implicit alias is renamed by inserting ` as name` after `module`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceImportAlias {
    pub declaration: Span,
    pub module: Span,
    pub implicit: bool,
}

/// One checked binding declaration and its resolved semantic type name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceBindingType {
    pub declaration: Span,
    pub type_name: String,
    pub show_inlay_hint: bool,
}

#[derive(Debug, Default)]
pub struct SourceNavigation {
    pub definitions: Vec<SourceDefinition>,
    pub imports: Vec<SourceImportAlias>,
    pub members: Vec<Span>,
    pub member_declarations: Vec<Span>,
    pub binding_types: Vec<SourceBindingType>,
    pub complete: bool,
}

#[derive(Default)]
pub(crate) struct DefinitionIndex {
    definitions: RefCell<Vec<SourceDefinition>>,
    identifiers: RefCell<HashMap<SourceId, Vec<Span>>>,
    imports: RefCell<Vec<SourceImportAlias>>,
    globals: RefCell<HashMap<String, Span>>,
    members: RefCell<Vec<Span>>,
    member_declarations: RefCell<Vec<Span>>,
    binding_types: RefCell<Vec<SourceBindingType>>,
    incomplete: Cell<bool>,
}

impl DefinitionIndex {
    pub(crate) fn record_tokens(&self, source: SourceId, tokens: &[Token]) {
        self.identifiers.borrow_mut().insert(
            source,
            tokens
                .iter()
                .filter(|token| matches!(token.kind, TokenKind::Ident(_)))
                .map(|token| token.span)
                .collect(),
        );
        let mut imports = self.imports.borrow_mut();
        for (index, token) in tokens.iter().enumerate() {
            if !matches!(token.kind, TokenKind::KwImport) {
                continue;
            }
            let Some(first) = tokens.get(index + 1) else {
                continue;
            };
            if !matches!(first.kind, TokenKind::Ident(_)) {
                continue;
            }
            let mut last = index + 1;
            while matches!(
                tokens.get(last + 1).map(|token| &token.kind),
                Some(TokenKind::Dot)
            ) && matches!(
                tokens.get(last + 2).map(|token| &token.kind),
                Some(TokenKind::Ident(_))
            ) {
                last += 2;
            }
            let explicit = matches!(tokens.get(last + 1).map(|token| &token.kind), Some(TokenKind::Ident(name)) if name == "as")
                && matches!(
                    tokens.get(last + 2).map(|token| &token.kind),
                    Some(TokenKind::Ident(_))
                );
            imports.push(SourceImportAlias {
                module: first.span.cover(tokens[last].span).unwrap_or(first.span),
                declaration: tokens[if explicit { last + 2 } else { last }].span,
                implicit: !explicit,
            });
        }
    }

    pub(crate) fn into_definitions(self) -> Vec<SourceDefinition> {
        self.definitions.into_inner()
    }

    pub(crate) fn into_navigation(self) -> SourceNavigation {
        SourceNavigation {
            definitions: self.definitions.into_inner(),
            imports: self.imports.into_inner(),
            members: self.members.into_inner(),
            member_declarations: self.member_declarations.into_inner(),
            binding_types: self.binding_types.into_inner(),
            complete: !self.incomplete.get(),
        }
    }

    pub(super) fn record_binding_type(
        &self,
        declaration: Span,
        type_name: String,
        show_inlay_hint: bool,
    ) {
        if !type_name.is_empty() {
            self.binding_types.borrow_mut().push(SourceBindingType {
                declaration,
                type_name,
                show_inlay_hint,
            });
        }
    }

    pub(super) fn mark_incomplete(&self) {
        self.incomplete.set(true);
    }

    pub(super) fn member(&self, span: Span) {
        self.members.borrow_mut().push(span);
    }

    pub(super) fn member_declaration(&self, span: Span) {
        self.member_declarations.borrow_mut().push(span);
        self.record(span, span);
    }

    pub(super) fn call_members(&self, span: Span) {
        let identifiers = self.identifiers.borrow();
        if let Some(tokens) = identifiers.get(&span.source_id()) {
            let start = tokens.partition_point(|token| token.start() < span.start());
            self.members.borrow_mut().extend(
                tokens[start..]
                    .iter()
                    .take_while(|token| token.end() <= span.end())
                    .skip(1)
                    .copied(),
            );
        }
    }

    pub(super) fn identifier(&self, span: Span, last: bool) -> Option<Span> {
        let identifiers = self.identifiers.borrow();
        let tokens = identifiers.get(&span.source_id())?;
        let start = tokens.partition_point(|token| token.start() < span.start());
        let end = tokens.partition_point(|token| token.end() <= span.end());
        if start >= end {
            return None;
        }
        Some(tokens[if last { end - 1 } else { start }])
    }

    pub(super) fn record(&self, occurrence: Span, declaration: Span) {
        let identifiers = self.identifiers.borrow();
        let valid = identifiers
            .get(&declaration.source_id())
            .is_some_and(|tokens| {
                tokens
                    .binary_search_by_key(&declaration.start(), |token| token.start())
                    .is_ok_and(|index| tokens[index] == declaration)
            });
        if valid {
            self.definitions.borrow_mut().push(SourceDefinition {
                occurrence,
                declaration,
            });
        }
    }

    pub(super) fn declare(&self, name: &str, declaration: Span) {
        self.globals
            .borrow_mut()
            .insert(name.to_owned(), declaration);
        self.record(declaration, declaration);
    }

    pub(super) fn named(&self, name: &str, occurrence: Span) {
        if let Some(declaration) = self.globals.borrow().get(name).copied() {
            if let Some(token) = self.identifier(occurrence, true) {
                self.record(token, declaration);
            }
        }
    }

    pub(super) fn import(&self, module: Span) -> Option<Span> {
        let declaration = self
            .imports
            .borrow()
            .iter()
            .find(|alias| alias.module == module)?
            .declaration;
        self.record(declaration, declaration);
        Some(declaration)
    }

    pub(super) fn len(&self) -> usize {
        self.definitions.borrow().len()
    }

    /// Dotted value calls use a joined callee in the AST. Map the checked
    /// components back to lexer tokens, including whitespace around each dot.
    pub(super) fn resolve_call_components(&self, callee: Span, first: usize) {
        let identifiers = self.identifiers.borrow();
        let Some(tokens) = identifiers.get(&callee.source_id()) else {
            return;
        };
        let start = tokens.partition_point(|token| token.start() < callee.start());
        let components = tokens[start..]
            .iter()
            .take_while(|token| token.end() <= callee.end());
        let mut definitions = self.definitions.borrow_mut();
        for (definition, token) in definitions[first..]
            .iter_mut()
            .filter(|definition| definition.occurrence == callee)
            .zip(components)
        {
            definition.occurrence = *token;
        }
    }
}

impl Analyzer<'_, '_> {
    pub(super) fn format_resolved_type(&self, ty: &Type) -> String {
        match ty {
            Type::Int => "Int".to_owned(),
            Type::Float => "Float".to_owned(),
            Type::Bool => "Bool".to_owned(),
            Type::String => "String".to_owned(),
            Type::BytesView => "BytesView".to_owned(),
            Type::Unit => "Unit".to_owned(),
            Type::OptionInt => "OptionInt".to_owned(),
            Type::ResultInt => "ResultInt".to_owned(),
            Type::Named(id) => self
                .schema
                .as_ref()
                .and_then(|schema| schema.declaration(id).ok())
                .map(|decl| decl.name.clone())
                .unwrap_or_else(|| "Named".to_owned()),
            Type::List(id) => {
                if let Some(schema) = self.schema.as_ref() {
                    if let Ok(elem) = schema.list_element(id) {
                        let elem_ty = list_element_type(elem, schema);
                        return format!("List<{}>", self.format_resolved_type(&elem_ty));
                    }
                }
                "List".to_owned()
            }
            Type::Function(_) => "fun(...)".to_owned(),
        }
    }

    pub(super) fn record_binding_type(
        &self,
        declaration: Span,
        ty: &Type,
        show_inlay_hint: bool,
    ) {
        if !show_inlay_hint && !matches!(ty, Type::Named(_)) {
            return;
        }
        if let Some(definitions) = self.definitions {
            let formatted = self.format_resolved_type(ty);
            definitions.record_binding_type(declaration, formatted, show_inlay_hint);
        }
    }

    pub(super) fn record_definition(&self, occurrence: Span, declaration: Span) {
        if let Some(definitions) = self.definitions {
            let identifiers = definitions.identifiers.borrow();
            let Some(declaration_tokens) = identifiers.get(&declaration.source_id()) else {
                return;
            };
            let declaration_index =
                declaration_tokens.partition_point(|token| token.start() < declaration.start());
            if declaration_tokens.get(declaration_index) != Some(&declaration) {
                return;
            }
            let occurrence = identifiers
                .get(&occurrence.source_id())
                .and_then(|tokens| {
                    let start = tokens.partition_point(|token| token.start() < occurrence.start());
                    let token = tokens.get(start)?;
                    if token.end() <= occurrence.end()
                        && tokens
                            .get(start + 1)
                            .is_none_or(|next| next.start() >= occurrence.end())
                    {
                        Some(*token)
                    } else {
                        None
                    }
                })
                .unwrap_or(occurrence);
            definitions.definitions.borrow_mut().push(SourceDefinition {
                occurrence,
                declaration,
            });
        }
    }

    pub(super) fn binding_definition(context: &FnContext, binding: Binding) -> Span {
        match binding {
            Binding::Param(id) => context
                .capture_definitions
                .get(&id)
                .copied()
                .unwrap_or(context.params[id.raw() as usize].span),
            Binding::Local(id) | Binding::Pattern(id) => context.locals[id.raw() as usize].span,
        }
    }

    pub(super) fn record_binding(&self, context: &FnContext, binding: Binding, occurrence: Span) {
        if self.definitions.is_some() {
            self.record_definition(occurrence, Self::binding_definition(context, binding));
        }
    }

    pub(super) fn record_field(&self, owner: &str, name: &str, occurrence: Span) {
        if self.definitions.is_none() {
            return;
        }
        let declaration = self
            .units
            .iter()
            .flat_map(|unit| &unit.types)
            .find(|declaration| declaration.name == owner);
        let Some(TypeDecl {
            kind: TypeDeclKind::Struct(fields),
            ..
        }) = declaration
        else {
            return;
        };
        if let Some(field) = fields.iter().find(|field| field.name == name) {
            self.record_definition(occurrence, field.span);
        }
    }

    pub(super) fn record_variant(&self, owner: &str, name: &str, occurrence: Span) {
        if self.definitions.is_none() {
            return;
        }
        let Some(TypeDecl {
            kind: TypeDeclKind::Enum(variants),
            ..
        }) = self
            .units
            .iter()
            .flat_map(|unit| &unit.types)
            .find(|declaration| declaration.name == owner)
        else {
            return;
        };
        if let Some(variant) = variants.iter().find(|variant| variant.name == name) {
            self.record_definition(occurrence, variant.span);
        }
    }
}
