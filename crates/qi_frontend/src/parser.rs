#![forbid(unsafe_code)]

//! Recursive-descent qi parser.
//!
//! Newline policy (no semicolons in qi):
//! - a statement ends at a newline or `}`;
//! - an expression may continue onto the next line only *after* an operator
//!   or inside parentheses, where newlines are skipped.

use lyi_diagnostics::{Diagnostic, SourceId, Span};

use crate::ast::*;
use crate::lexer::{self, Token, TokenKind};

/// Syntax failure converted later into one rendered diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    /// Stable qi code, currently always `QI3002`.
    pub code: &'static str,
    /// Human-readable explanation.
    pub message: String,
    /// Offending byte range.
    pub span: Span,
}

/// Span of any statement shape, for block-span covering.
fn stmt_span(stmt: &Stmt) -> Span {
    match stmt {
        Stmt::Let { span, .. }
        | Stmt::Return { span, .. }
        | Stmt::Yield { span, .. }
        | Stmt::If { span, .. }
        | Stmt::Match { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. }
        | Stmt::ForEach { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::Expr { span, .. } => *span,
    }
}

/// Parses one token stream into a [`SourceUnit`] for `path`.
pub fn parse(source_id: SourceId, path: &str, tokens: &[Token]) -> Result<SourceUnit, ParseError> {
    parse_observed(source_id, path, tokens, None)
}

pub(crate) fn parse_observed(
    source_id: SourceId,
    path: &str,
    tokens: &[Token],
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<SourceUnit, ParseError> {
    Parser {
        source_id,
        tokens,
        pos: 0,
        observe,
        recursion_depth: 0,
    }
    .parse_program(path)
}

struct Parser<'t, 'o> {
    source_id: SourceId,
    tokens: &'t [Token],
    pos: usize,
    observe: Option<&'o dyn Fn(u64) -> bool>,
    recursion_depth: usize,
}

impl<'t> Parser<'t, '_> {
    fn observe(&self) -> Result<(), ParseError> {
        if self.observe.is_some_and(|observe| !observe(1)) {
            return Err(self.error("compilation control aborted parsing", self.span_ahead()));
        }
        Ok(())
    }

    fn with_depth<T>(
        &mut self,
        visit: impl FnOnce(&mut Self) -> Result<T, ParseError>,
    ) -> Result<T, ParseError> {
        self.observe()?;
        if self.recursion_depth >= 128 {
            return Err(self.error("controlled parser recursion exceeds 128", self.span_ahead()));
        }
        self.recursion_depth += 1;
        let result = visit(self);
        self.recursion_depth -= 1;
        result
    }

    fn check_chain(&self, length: usize) -> Result<(), ParseError> {
        self.observe()?;
        if length > 128 {
            return Err(self.error("controlled expression chain exceeds 128", self.span_ahead()));
        }
        Ok(())
    }

    fn check_expression(&self, expression: &Expr) -> Result<(), ParseError> {
        let mut pending = vec![(expression, 1usize)];
        while let Some((value, depth)) = pending.pop() {
            self.observe()?;
            if depth > 128 {
                return Err(self.error("controlled expression depth exceeds 128", value.span));
            }
            match &value.kind {
                ExprKind::Specialize { value, .. } => pending.push((value, depth + 1)),
                ExprKind::Closure { .. } | ExprKind::ValueBlock { .. } => {}
                ExprKind::Binary { left, right, .. } => {
                    pending.push((left, depth + 1));
                    pending.push((right, depth + 1));
                }
                ExprKind::Unary { expr, .. }
                | ExprKind::Try { expr }
                | ExprKind::FieldRead { value: expr, .. } => {
                    pending.push((expr, depth + 1));
                }
                ExprKind::ListLiteral { elements } | ExprKind::ListInit { elements, .. } => {
                    pending.extend(elements.iter().map(|elem| (elem, depth + 1)));
                }
                ExprKind::MapLiteral { entries } => {
                    for (k, v) in entries {
                        pending.push((k, depth + 1));
                        pending.push((v, depth + 1));
                    }
                }
                ExprKind::MapInit(init) => {
                    for (k, v) in &init.entries {
                        pending.push((k, depth + 1));
                        pending.push((v, depth + 1));
                    }
                }
                ExprKind::FormatString { parts } => {
                    for part in parts {
                        if let crate::ast::FormatPart::Expr(inner) = part {
                            pending.push((inner, depth + 1));
                        }
                    }
                }
                ExprKind::Call { args, .. } => {
                    pending.extend(args.iter().map(|arg| (arg, depth + 1)));
                }
                ExprKind::Invoke { callee, args } => {
                    pending.push((callee, depth + 1));
                    pending.extend(args.iter().map(|arg| (arg, depth + 1)));
                }
                ExprKind::StructConstruct { fields, base, .. } => {
                    pending.extend(fields.iter().map(|(_, _, value)| (value, depth + 1)));
                    if let Some(base_expr) = base {
                        pending.push((base_expr, depth + 1));
                    }
                }
                ExprKind::EnumConstruct { payloads, .. } => {
                    pending.extend(payloads.iter().flatten().map(|value| (value, depth + 1)));
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn error(&self, message: impl Into<String>, span: Span) -> ParseError {
        ParseError {
            code: "QI3002",
            message: message.into(),
            span,
        }
    }

    fn peek(&self) -> Option<&'t Token> {
        self.tokens.get(self.pos)
    }

    fn peek_kind(&self) -> Option<&'t TokenKind> {
        self.tokens.get(self.pos).map(|token| &token.kind)
    }

    fn next(&mut self) -> Option<&'t Token> {
        let token = self.tokens.get(self.pos);
        if token.is_some() {
            self.pos += 1;
        }
        token
    }

    fn span_ahead(&self) -> Span {
        self.peek()
            .map(|token| token.span)
            .unwrap_or_else(|| Span::empty(self.source_id, 0))
    }

    fn skip_newlines(&mut self) -> Result<(), ParseError> {
        while matches!(self.peek_kind(), Some(TokenKind::Newline)) {
            self.observe()?;
            self.pos += 1;
        }
        Ok(())
    }

    /// True at the EOF sentinel; the lexer always appends one.
    fn at_end(&self) -> bool {
        matches!(self.peek_kind(), Some(TokenKind::Eof))
    }

    fn expect(&mut self, kind: TokenKind, what: &str) -> Result<Span, ParseError> {
        self.observe()?;
        match self.peek_kind() {
            Some(actual) if *actual == kind => Ok(self.next().unwrap().span),
            _ => Err(self.error(
                format!(
                    "expected {what}, found {}",
                    lexer::describe(self.peek_kind())
                ),
                self.span_ahead(),
            )),
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), ParseError> {
        self.observe()?;
        match self.peek_kind() {
            Some(TokenKind::Ident(_)) => {
                let token = self.next().unwrap();
                let TokenKind::Ident(name) = &token.kind else {
                    unreachable!("matched ident arm");
                };
                Ok((name.clone(), token.span))
            }
            _ => Err(self.error(
                format!(
                    "expected {what}, found {}",
                    lexer::describe(self.peek_kind())
                ),
                self.span_ahead(),
            )),
        }
    }

    fn qualified_name(&mut self, what: &str) -> Result<(String, Span), ParseError> {
        let (mut name, mut span) = self.expect_ident(what)?;
        while matches!(self.peek_kind(), Some(TokenKind::Dot)) {
            self.pos += 1;
            let (part, end) = self.expect_ident("name after `.`")?;
            name.push('.');
            name.push_str(&part);
            span = span.cover(end).unwrap_or(span);
        }
        Ok((name, span))
    }

    /// Program := Module? Import* (FunDecl | TypeDecl)* EOF
    fn parse_program(&mut self, path: &str) -> Result<SourceUnit, ParseError> {
        self.observe()?;
        self.skip_newlines()?;
        let module = if matches!(self.peek_kind(), Some(TokenKind::KwModule)) {
            self.pos += 1;
            let (name, span) = self.qualified_name("module name")?;
            self.end_of_statement()?;
            Some(ModuleDecl { name, span })
        } else {
            None
        };
        let mut imports = Vec::new();
        self.skip_newlines()?;
        while matches!(self.peek_kind(), Some(TokenKind::KwImport)) {
            self.pos += 1;
            let (module, span) = self.qualified_name("imported module")?;
            let alias = if matches!(self.peek_kind(), Some(TokenKind::Ident(name)) if name == "as")
            {
                self.pos += 1;
                self.expect_ident("import alias")?.0
            } else {
                module.rsplit('.').next().unwrap().to_owned()
            };
            self.end_of_statement()?;
            imports.push(ImportDecl {
                module,
                alias,
                span,
            });
            self.skip_newlines()?;
        }
        let mut consts = Vec::new();
        let mut policy_tables = Vec::new();
        let mut functions = Vec::new();
        let mut types = Vec::new();
        let mut interfaces = Vec::new();
        let mut impls = Vec::new();
        loop {
            self.skip_newlines()?;
            if self.at_end() {
                break;
            }
            let repr_attr = if matches!(self.peek_kind(), Some(TokenKind::At)) {
                let attr = self.parse_repr_attr()?;
                self.skip_newlines()?;
                Some(attr)
            } else {
                None
            };
            let next_is_policy_table = |pos: usize| {
                matches!(
                    self.tokens.get(pos).map(|t| &t.kind),
                    Some(TokenKind::Ident(w)) if w == "policy"
                ) && matches!(
                    self.tokens.get(pos + 1).map(|t| &t.kind),
                    Some(TokenKind::Ident(w)) if w == "table"
                )
            };
            let (vis_span, is_private) = match self.peek_kind() {
                Some(TokenKind::Ident(word))
                    if matches!(word.as_str(), "pub" | "priv")
                        && (matches!(
                            self.tokens.get(self.pos + 1).map(|t| &t.kind),
                            Some(
                                TokenKind::KwFun
                                    | TokenKind::KwConst
                                    | TokenKind::KwStruct
                                    | TokenKind::KwEnum
                                    | TokenKind::KwInterface
                            )
                        ) || next_is_policy_table(self.pos + 1)) =>
                {
                    let is_priv = word == "priv";
                    let span = self.next().unwrap().span;
                    (Some(span), is_priv)
                }
                _ => (None, false),
            };
            if next_is_policy_table(self.pos) {
                if let Some(attr) = repr_attr {
                    return Err(self.error(
                        "`@layout(c)` / `@repr(c)` is only supported on `struct` declarations, not `policy table`",
                        attr.span,
                    ));
                }
                policy_tables.push(self.parse_policy_table_decl(vis_span, is_private)?);
                continue;
            }
            match self.peek_kind() {
                Some(TokenKind::KwStruct) => {
                    types.push(self.parse_type_decl(is_private, repr_attr)?)
                }
                Some(TokenKind::KwConst) => {
                    if let Some(attr) = repr_attr {
                        return Err(self.error(
                            "`@layout(c)` / `@repr(c)` is only supported on `struct` declarations, not `const`",
                            attr.span,
                        ));
                    }
                    consts.push(self.parse_const_decl(vis_span, is_private)?)
                }
                Some(TokenKind::KwEnum) => {
                    if let Some(attr) = repr_attr {
                        return Err(self.error(
                            "`@layout(c)` / `@repr(c)` is only supported on `struct` declarations, not `enum`",
                            attr.span,
                        ));
                    }
                    types.push(self.parse_type_decl(is_private, None)?)
                }
                Some(TokenKind::KwInterface) => {
                    if let Some(attr) = repr_attr {
                        return Err(self.error(
                            "`@layout(c)` / `@repr(c)` is only supported on `struct` declarations, not `interface`",
                            attr.span,
                        ));
                    }
                    interfaces.push(self.parse_interface_decl(vis_span, is_private)?)
                }
                Some(TokenKind::KwImpl) => {
                    if let Some(attr) = repr_attr {
                        return Err(self.error(
                            "`@layout(c)` / `@repr(c)` is only supported on `struct` declarations, not `impl`",
                            attr.span,
                        ));
                    }
                    impls.push(self.parse_impl_decl()?)
                }
                _ => {
                    if let Some(attr) = repr_attr {
                        return Err(self.error(
                            "`@layout(c)` / `@repr(c)` must immediately precede a `struct` declaration",
                            attr.span,
                        ));
                    }
                    functions.push(self.parse_fun(vis_span, is_private)?)
                }
            }
        }
        Ok(SourceUnit {
            path: path.to_string(),
            module,
            imports,
            consts,
            policy_tables,
            functions,
            types,
            interfaces,
            impls,
        })
    }

    /// PolicyTableDecl := (`pub` | `priv`)? `policy` `table` Ident `(` ParamList `)` `->` Type `{` Rule* `}`
    fn parse_policy_table_decl(
        &mut self,
        vis_span: Option<Span>,
        is_private: bool,
    ) -> Result<PolicyTableDecl, ParseError> {
        self.observe()?;
        let (_, policy_span) = self.expect_ident("`policy`")?;
        let (_, _table_span) = self.expect_ident("`table`")?;
        let start_span = vis_span.unwrap_or(policy_span);
        let (name, name_span) = self.expect_ident("policy table name")?;
        self.expect(TokenKind::LParen, "`(` after policy table name")?;
        self.skip_newlines()?;
        let mut params = Vec::new();
        if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            loop {
                self.skip_newlines()?;
                let (pname, pspan) = self.expect_ident("parameter name")?;
                self.expect(TokenKind::Colon, "`:` after parameter name")?;
                let pty = self.parse_type()?;
                params.push(Param {
                    name: pname,
                    span: pspan,
                    ty: pty,
                });
                self.skip_newlines()?;
                if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                    self.pos += 1;
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                        break;
                    }
                } else {
                    break;
                }
            }
        }
        self.expect(TokenKind::RParen, "`)` after policy table parameters")?;
        self.expect(TokenKind::Arrow, "`->` return type on policy table")?;
        let return_type = self.parse_type()?;
        self.skip_newlines()?;
        self.expect(TokenKind::LBrace, "`{` to open policy table body")?;

        let mut rules = Vec::new();
        let mut default_result: Option<(Expr, Span)> = None;
        let end_span;
        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                end_span = self.next().unwrap().span;
                break;
            }
            let (kw, kw_span) = self.expect_ident("`when` or `default` inside policy table")?;
            if kw == "default" {
                if default_result.is_some() {
                    return Err(self.error(
                        "duplicate `default` arm in `policy table`",
                        kw_span,
                    ));
                }
                self.expect(TokenKind::FatArrow, "`=>` after `default`")?;
                let expr = self.parse_expr()?;
                let arm_span = kw_span.cover(expr.span).unwrap_or(kw_span);
                default_result = Some((expr, arm_span));
                self.end_of_statement()?;
                continue;
            }
            if kw != "when" {
                return Err(self.error(
                    format!("expected `when` or `default` inside `policy table`, found `{kw}`"),
                    kw_span,
                ));
            }
            let mut predicates = Vec::new();
            loop {
                self.skip_newlines()?;
                let (pname, pspan) = self.expect_ident("parameter name or `_` in `when` predicate")?;
                if pname != "_" {
                    let (op, rhs, rhs_end, pred_end) = match self.peek_kind() {
                        Some(TokenKind::EqEq) => {
                            self.pos += 1;
                            let r = self.parse_policy_bound()?;
                            let sp = r.span;
                            (PolicyPredOp::Eq, r, None, sp)
                        }
                        Some(TokenKind::Ge) => {
                            self.pos += 1;
                            let r = self.parse_policy_bound()?;
                            let sp = r.span;
                            (PolicyPredOp::Ge, r, None, sp)
                        }
                        Some(TokenKind::Gt) => {
                            self.pos += 1;
                            let r = self.parse_policy_bound()?;
                            let sp = r.span;
                            (PolicyPredOp::Gt, r, None, sp)
                        }
                        Some(TokenKind::Le) => {
                            self.pos += 1;
                            let r = self.parse_policy_bound()?;
                            let sp = r.span;
                            (PolicyPredOp::Le, r, None, sp)
                        }
                        Some(TokenKind::Lt) => {
                            self.pos += 1;
                            let r = self.parse_policy_bound()?;
                            let sp = r.span;
                            (PolicyPredOp::Lt, r, None, sp)
                        }
                        Some(TokenKind::KwIn) => {
                            self.pos += 1;
                            let lo = self.parse_policy_bound()?;
                            self.expect(TokenKind::DotDot, "`..` in `in lo..hi` range predicate")?;
                            let hi = self.parse_policy_bound()?;
                            let sp = hi.span;
                            (PolicyPredOp::InRange, lo, Some(hi), sp)
                        }
                        _ => {
                            return Err(self.error(
                                "expected `==`, `>=`, `>`, `<=`, `<`, or `in lo..hi` in `policy table` predicate",
                                self.span_ahead(),
                            ));
                        }
                    };
                    predicates.push(PolicyPredicate {
                        param: pname,
                        param_span: pspan,
                        op,
                        rhs,
                        rhs_end,
                        span: pspan.cover(pred_end).unwrap_or(pspan),
                    });
                }
                if matches!(self.peek_kind(), Some(TokenKind::Comma | TokenKind::AndAnd)) {
                    self.pos += 1;
                    continue;
                }
                break;
            }
            self.expect(TokenKind::FatArrow, "`=>` after `when` predicates")?;
            let result = self.parse_expr()?;
            let rule_span = kw_span.cover(result.span).unwrap_or(kw_span);
            rules.push(PolicyRuleDecl {
                span: rule_span,
                predicates,
                result,
            });
            self.end_of_statement()?;
        }

        Ok(PolicyTableDecl {
            name,
            name_span,
            span: start_span.cover(end_span).unwrap_or(start_span),
            params,
            return_type,
            rules,
            default_result,
            is_private,
        })
    }

    /// ConstDecl := (`pub` | `priv`)? `const` Ident (`:` Type)? `=` Expr
    fn parse_const_decl(
        &mut self,
        vis_span: Option<Span>,
        is_private: bool,
    ) -> Result<ConstDecl, ParseError> {
        self.observe()?;
        let kw_span = self.expect(TokenKind::KwConst, "`const`")?;
        let start_span = vis_span.unwrap_or(kw_span);
        let (name, name_span) = self.expect_ident("constant name")?;
        let ty = if matches!(self.peek_kind(), Some(TokenKind::Colon)) {
            self.pos += 1;
            Some(self.parse_type()?)
        } else {
            None
        };
        self.expect(TokenKind::Eq, "`=` after constant name")?;
        let value = self.parse_expr()?;
        self.end_of_statement()?;
        Ok(ConstDecl {
            name,
            name_span,
            span: start_span.cover(value.span).unwrap_or(start_span),
            ty,
            value,
            is_private,
        })
    }

    /// ReprAttr := `@` (`layout` | `repr`) `(` `c` (`,` `size` `=` Int)? `)`
    fn parse_repr_attr(&mut self) -> Result<StructRepr, ParseError> {
        self.observe()?;
        let start = self.expect(TokenKind::At, "`@`")?;
        let (attr_name, attr_span) =
            self.expect_ident("attribute name (expected `layout` or `repr`)")?;
        if attr_name != "layout" && attr_name != "repr" {
            return Err(self.error(
                format!(
                    "unknown attribute `@{attr_name}`; only `@layout(c)` / `@repr(c)` and `size = N` are supported"
                ),
                attr_span,
            ));
        }
        self.expect(TokenKind::LParen, &format!("`(` after `@{attr_name}`"))?;
        let (abi, abi_span) = self.expect_ident("layout ABI (`c`)")?;
        if abi != "c" {
            return Err(self.error(
                format!(
                    "unsupported `@{attr_name}({abi})`; expected `@{attr_name}(c)` or `@{attr_name}(c, size = N)`"
                ),
                abi_span,
            ));
        }
        let mut expected_size = None;
        if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
            self.pos += 1;
            let (key, key_span) = self.expect_ident("`size`")?;
            if key != "size" {
                return Err(self.error(
                    format!(
                        "unknown `@{attr_name}(c, ...)` option `{key}`; expected `size = N`"
                    ),
                    key_span,
                ));
            }
            self.expect(TokenKind::Eq, "`=` after `size`")?;
            match self.next() {
                Some(Token {
                    kind: TokenKind::Int { value, .. },
                    span,
                }) => {
                    let parsed = usize::try_from(*value).map_err(|_| {
                        self.error(
                            format!("`@{attr_name}(c, size = N)` requires a non-negative byte size"),
                            *span,
                        )
                    })?;
                    expected_size = Some(parsed);
                }
                _ => {
                    return Err(self.error(
                        "expected integer byte size after `size =`",
                        self.span_ahead(),
                    ));
                }
            }
        }
        let end = self.expect(TokenKind::RParen, &format!("`)` after `@{attr_name}(...)`"))?;
        self.end_of_statement()?;
        Ok(StructRepr {
            expected_size,
            span: start.cover(end).unwrap_or(start),
        })
    }

    fn parse_type_decl(
        &mut self,
        is_private: bool,
        repr: Option<StructRepr>,
    ) -> Result<TypeDecl, ParseError> {
        self.observe()?;
        let is_struct = matches!(self.next().unwrap().kind, TokenKind::KwStruct);
        let (name, name_span) = self.expect_ident("type name")?;
        let type_params = self.parse_type_params()?;
        self.skip_newlines()?;
        self.expect(TokenKind::LBrace, "`{` after type name")?;
        let mut fields = Vec::new();
        let mut variants = Vec::new();
        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                self.pos += 1;
                break;
            }
            let (member, span) = self.expect_ident("member name")?;
            if is_struct {
                self.expect(TokenKind::Colon, "`:` after field name")?;
                fields.push(FieldDecl {
                    name: member,
                    span,
                    ty: self.parse_type()?,
                });
            } else {
                let mut payloads = Vec::new();
                if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
                    self.pos += 1;
                    self.skip_newlines()?;
                    // Payload-free variants use their bare name.
                    payloads.push(self.parse_type()?);
                    self.skip_newlines()?;
                    while matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        self.pos += 1;
                        self.skip_newlines()?;
                        payloads.push(self.parse_type()?);
                        self.skip_newlines()?;
                    }
                    self.expect(TokenKind::RParen, "`)` after variant payload types")?;
                }
                variants.push(VariantDecl {
                    name: member,
                    span,
                    payloads,
                });
            }
            self.end_of_statement()?;
        }
        Ok(TypeDecl {
            name,
            name_span,
            type_params,
            kind: if is_struct {
                TypeDeclKind::Struct(fields)
            } else {
                TypeDeclKind::Enum(variants)
            },
            is_private,
            repr,
        })
    }

    /// InterfaceDecl := (`pub` | `priv`)? `interface` Ident `{` InterfaceMethod* `}`
    fn parse_interface_decl(
        &mut self,
        vis_span: Option<Span>,
        is_private: bool,
    ) -> Result<InterfaceDecl, ParseError> {
        self.observe()?;
        let kw_span = self.expect(TokenKind::KwInterface, "`interface`")?;
        let start_span = vis_span.unwrap_or(kw_span);
        let (name, name_span) = self.expect_ident("interface name")?;
        self.skip_newlines()?;
        self.expect(TokenKind::LBrace, "`{` after interface name")?;
        let mut methods = Vec::new();
        let end_span;
        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                end_span = self.next().unwrap().span;
                break;
            }
            let fun_span = self.expect(TokenKind::KwFun, "`fun` method signature inside `interface`")?;
            let (mname, mname_span) = self.expect_ident("interface method name")?;
            self.expect(TokenKind::LParen, "`(`")?;
            self.skip_newlines()?;
            let mut has_self = false;
            let mut params = Vec::new();
            if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                // Allow leading `self` parameter (optionally followed by `,` and typed params).
                if matches!(self.peek_kind(), Some(TokenKind::Ident(s)) if s == "self")
                    && !matches!(
                        self.tokens.get(self.pos + 1).map(|t| &t.kind),
                        Some(TokenKind::Colon)
                    )
                {
                    has_self = true;
                    self.pos += 1;
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        self.pos += 1;
                        self.skip_newlines()?;
                    }
                }
                while !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                        break;
                    }
                    let (param_name, param_span) = self.expect_ident("parameter name")?;
                    self.expect(TokenKind::Colon, "`:` after parameter name")?;
                    let ty = self.parse_type()?;
                    params.push(Param {
                        name: param_name,
                        span: param_span,
                        ty,
                    });
                    self.skip_newlines()?;
                    match self.peek_kind() {
                        Some(TokenKind::Comma) => {
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
            }
            let mut m_end = self.expect(TokenKind::RParen, "`)`")?;
            let declared_return = if matches!(self.peek_kind(), Some(TokenKind::Arrow)) {
                self.pos += 1;
                let ret = self.parse_type()?;
                m_end = self.tokens[self.pos - 1].span;
                Some(ret)
            } else {
                None
            };
            self.end_of_statement()?;
            methods.push(InterfaceMethodDecl {
                name: mname,
                name_span: mname_span,
                span: fun_span.cover(m_end).unwrap_or(fun_span),
                has_self,
                params,
                declared_return,
            });
        }
        Ok(InterfaceDecl {
            name,
            name_span,
            span: start_span.cover(end_span).unwrap_or(start_span),
            methods,
            is_private,
        })
    }

    /// ImplDecl := `impl` QualifiedName (`for` QualifiedName)? `{` ImplMethod* `}`
    fn parse_impl_decl(&mut self) -> Result<ImplDecl, ParseError> {
        self.observe()?;
        let start_span = self.expect(TokenKind::KwImpl, "`impl`")?;
        let (first_name, first_span) = self.qualified_name("type or interface name after `impl`")?;
        let (interface_name, target_name, target_span) =
            if matches!(self.peek_kind(), Some(TokenKind::KwFor)) {
                self.pos += 1;
                let (target, tspan) = self.qualified_name("target type name after `for`")?;
                (Some((first_name, first_span)), target, tspan)
            } else {
                (None, first_name, first_span)
            };
        self.skip_newlines()?;
        self.expect(TokenKind::LBrace, "`{` after `impl` header")?;
        let mut methods = Vec::new();
        let end_span;
        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                end_span = self.next().unwrap().span;
                break;
            }
            let (vis_span, is_private) = match self.peek_kind() {
                Some(TokenKind::Ident(word))
                    if matches!(word.as_str(), "pub" | "priv")
                        && matches!(
                            self.tokens.get(self.pos + 1).map(|t| &t.kind),
                            Some(TokenKind::KwFun)
                        ) =>
                {
                    let is_priv = word == "priv";
                    let span = self.next().unwrap().span;
                    (Some(span), is_priv)
                }
                _ => (None, false),
            };
            let fun_span = self.expect(TokenKind::KwFun, "`fun` method inside `impl`")?;
            let m_start = vis_span.unwrap_or(fun_span);
            let (mname, mname_span) = self.expect_ident("method name")?;
            let type_params = self.parse_type_params()?;
            self.expect(TokenKind::LParen, "`(`")?;
            self.skip_newlines()?;
            let mut has_self = false;
            let mut self_span = None;
            let mut params = Vec::new();
            if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                if matches!(self.peek_kind(), Some(TokenKind::Ident(s)) if s == "self") {
                    let s_span = self.next().unwrap().span;
                    has_self = true;
                    self_span = Some(s_span);
                    let self_ty = if matches!(self.peek_kind(), Some(TokenKind::Colon)) {
                        self.pos += 1;
                        self.parse_type()?
                    } else {
                        TypeName::Named {
                            name: target_name.clone(),
                            span: target_span,
                        }
                    };
                    params.push(Param {
                        name: "self".to_owned(),
                        span: s_span,
                        ty: self_ty,
                    });
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        self.pos += 1;
                        self.skip_newlines()?;
                    }
                }
                while !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                        break;
                    }
                    let (param_name, param_span) = self.expect_ident("parameter name")?;
                    self.expect(TokenKind::Colon, "`:` after parameter name")?;
                    let ty = self.parse_type()?;
                    params.push(Param {
                        name: param_name,
                        span: param_span,
                        ty,
                    });
                    self.skip_newlines()?;
                    match self.peek_kind() {
                        Some(TokenKind::Comma) => {
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
            }
            self.expect(TokenKind::RParen, "`)`")?;
            let declared_return = if matches!(self.peek_kind(), Some(TokenKind::Arrow)) {
                self.pos += 1;
                Some(self.parse_type()?)
            } else {
                None
            };
            let body = self.parse_block()?;
            let decl = FnDecl {
                name: mname,
                name_span: mname_span,
                type_params,
                span: m_start.cover(body.span).unwrap_or(m_start),
                params,
                declared_return,
                body,
                is_private,
            };
            methods.push(ImplMethodDecl {
                has_self,
                self_span,
                decl,
            });
        }
        Ok(ImplDecl {
            span: start_span.cover(end_span).unwrap_or(start_span),
            interface_name,
            target_name,
            target_span,
            methods,
        })
    }

    /// FunDecl := (`pub` | `priv`)? `fun` Ident `(` Params? `)` (`->` Type)? Block
    fn parse_fun(
        &mut self,
        vis_span: Option<Span>,
        is_private: bool,
    ) -> Result<FnDecl, ParseError> {
        self.observe()?;
        let fun_span = self.expect(TokenKind::KwFun, "`fun`")?;
        let start_span = vis_span.unwrap_or(fun_span);
        let (name, name_span) = self.expect_ident("function name")?;
        let type_params = self.parse_type_params()?;
        self.expect(TokenKind::LParen, "`(`")?;

        let mut params = Vec::new();
        self.skip_newlines()?;
        if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            loop {
                self.skip_newlines()?;
                let (param_name, param_span) = self.expect_ident("parameter name")?;
                self.expect(TokenKind::Colon, "`:` after parameter name")?;
                let ty = self.parse_type()?;
                params.push(Param {
                    name: param_name,
                    span: param_span,
                    ty,
                });
                self.skip_newlines()?;
                match self.peek_kind() {
                    Some(TokenKind::Comma) => {
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
        }
        self.expect(TokenKind::RParen, "`)`")?;

        let declared_return = if matches!(self.peek_kind(), Some(TokenKind::Arrow)) {
            self.pos += 1;
            Some(self.parse_type()?)
        } else {
            None
        };

        let body = self.parse_block()?;
        Ok(FnDecl {
            name,
            name_span,
            type_params,
            span: start_span.cover(body.span).unwrap_or(start_span),
            params,
            declared_return,
            body,
            is_private,
        })
    }

    /// Type := `String` | `Bool` | `Int`
    fn parse_type(&mut self) -> Result<TypeName, ParseError> {
        self.with_depth(|parser| parser.parse_type_inner())
    }

    fn parse_type_inner(&mut self) -> Result<TypeName, ParseError> {
        self.observe()?;
        let span = self.span_ahead();
        match self.peek_kind() {
            Some(TokenKind::LBracket) => {
                self.pos += 1;
                let element = self.parse_type()?;
                self.expect(
                    TokenKind::Semicolon,
                    "`;` and constant array length in fixed-size array type `[T; N]`",
                )?;
                let len_span = self.span_ahead();
                let len = match self.peek_kind().cloned() {
                    Some(TokenKind::Int {
                        value,
                        overflow_min: false,
                    }) if (1..=(crate::MAX_FIXED_ARRAY_LEN as u64)).contains(&value) => {
                        self.pos += 1;
                        value as usize
                    }
                    _ => {
                        return Err(self.error(
                            format!(
                                "fixed-size array length must be an integer between 1 and {}",
                                crate::MAX_FIXED_ARRAY_LEN
                            ),
                            len_span,
                        ))
                    }
                };
                let end = self.expect(TokenKind::RBracket, "`]` after fixed-size array length")?;
                Ok(TypeName::FixedArray {
                    element: Box::new(element),
                    len,
                    span: span.cover(end).unwrap_or(span),
                })
            }
            Some(TokenKind::KwFun) => {
                self.pos += 1;
                self.expect(TokenKind::LParen, "`(` after function type `fun`")?;
                self.skip_newlines()?;
                let mut parameters = Vec::new();
                while !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                    parameters.push(self.parse_type()?);
                    self.skip_newlines()?;
                    if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        break;
                    }
                    self.pos += 1;
                    self.skip_newlines()?;
                }
                let mut end =
                    self.expect(TokenKind::RParen, "`)` after function parameter types")?;
                let return_type = if matches!(self.peek_kind(), Some(TokenKind::Arrow)) {
                    self.pos += 1;
                    let ty = self.parse_type()?;
                    end = self.tokens[self.pos - 1].span;
                    Some(Box::new(ty))
                } else {
                    None
                };
                Ok(TypeName::Function {
                    parameters,
                    return_type,
                    span: span.cover(end).unwrap_or(span),
                })
            }
            Some(TokenKind::Ident(name)) => {
                if name == "List" {
                    self.pos += 1;
                    return self.parse_list_type(span);
                }
                let ty = match name.as_str() {
                    "String" => TypeName::String,
                    "Bool" => TypeName::Bool,
                    "Int" => TypeName::Int,
                    "Float" => TypeName::Float,
                    _ => {
                        let (name, name_span) = self.qualified_name("type name")?;
                        if matches!(self.peek_kind(), Some(TokenKind::Lt)) {
                            let args = self.parse_type_arguments()?;
                            let end = self.tokens[self.pos - 1].span;
                            return Ok(TypeName::Applied {
                                name,
                                name_span,
                                args,
                                span: name_span.cover(end).unwrap_or(name_span),
                            });
                        }
                        return Ok(TypeName::Named {
                            name,
                            span: name_span,
                        });
                    }
                };
                self.pos += 1;
                Ok(ty)
            }
            _ => Err(self.error(
                format!(
                    "expected a type name, found {}",
                    lexer::describe(self.peek_kind())
                ),
                span,
            )),
        }
    }

    /// Block := `{` newline* (Stmt (newline+ | `}` lookahead)) * `}`
    fn parse_list_type(&mut self, start: Span) -> Result<TypeName, ParseError> {
        self.observe()?;
        self.expect(TokenKind::Lt, "`<` and an explicit List element type")?;
        // Reject nested List before recursing, including maliciously deep input.
        if matches!(self.peek_kind(), Some(TokenKind::Ident(name)) if name == "List") {
            return Err(self.error("direct List<List<T>> is not supported", self.span_ahead()));
        }
        let element = self.parse_type()?;
        let end = self.expect(TokenKind::Gt, "`>` after List element type")?;
        Ok(TypeName::List {
            element: Box::new(element),
            span: start.cover(end).unwrap_or(start),
        })
    }

    fn parse_type_params(&mut self) -> Result<Vec<TypeParam>, ParseError> {
        if !matches!(self.peek_kind(), Some(TokenKind::Lt)) {
            return Ok(Vec::new());
        }
        self.pos += 1;
        let mut parameters = Vec::new();
        loop {
            self.skip_newlines()?;
            let (name, span) = self.expect_ident("type parameter")?;
            parameters.push(TypeParam { name, span });
            self.skip_newlines()?;
            if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                break;
            }
            self.pos += 1;
        }
        self.expect(TokenKind::Gt, "`>` after type parameters")?;
        Ok(parameters)
    }

    fn parse_type_arguments(&mut self) -> Result<Vec<TypeName>, ParseError> {
        self.expect(TokenKind::Lt, "`<` before type arguments")?;
        let mut arguments = Vec::new();
        loop {
            self.skip_newlines()?;
            arguments.push(self.parse_type()?);
            self.skip_newlines()?;
            if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                break;
            }
            self.pos += 1;
        }
        self.expect(TokenKind::Gt, "`>` after type arguments")?;
        Ok(arguments)
    }

    fn type_arguments_followed_by_call(&self, start: usize) -> bool {
        let Some(lt_tok) = self.tokens.get(start) else {
            return false;
        };
        if lt_tok.kind != TokenKind::Lt {
            return false;
        }
        if !matches!(
            self.tokens.get(start + 1).map(|t| &t.kind),
            Some(TokenKind::Ident(_) | TokenKind::KwFun)
        ) {
            return false;
        }
        let tight_lt = start
            .checked_sub(1)
            .and_then(|i| self.tokens.get(i))
            .is_some_and(|prev| prev.span.end() == lt_tok.span.start());
        let mut depth = 0usize;
        let mut paren_depth = 0usize;
        let mut saw_comma = false;
        for (index, token) in self.tokens.iter().enumerate().skip(start) {
            match &token.kind {
                TokenKind::Lt => depth += 1,
                TokenKind::Gt if depth > 0 => {
                    if depth == 1 {
                        if let Some(next_tok) = self.tokens.get(index + 1) {
                            if matches!(next_tok.kind, TokenKind::Gt | TokenKind::Ge)
                                && token.span.end() == next_tok.span.start()
                            {
                                // Contiguous `>>` / `>>=` while only one `<` is open is a shift, not generic close.
                                return false;
                            }
                        }
                    }
                    depth -= 1;
                    if depth == 0 {
                        if paren_depth != 0 {
                            return false;
                        }
                        let after = self.tokens.get(index + 1).map(|token| &token.kind);
                        return match after {
                            Some(TokenKind::ColonColon) => true,
                            Some(TokenKind::LParen) => tight_lt || !saw_comma,
                            Some(
                                TokenKind::Comma
                                | TokenKind::RParen
                                | TokenKind::RBrace
                                | TokenKind::RBracket
                                | TokenKind::Newline,
                            )
                            | None => tight_lt,
                            _ => false,
                        };
                    }
                }
                TokenKind::LParen => {
                    let prev_is_fun = index
                        .checked_sub(1)
                        .and_then(|i| self.tokens.get(i))
                        .is_some_and(|t| t.kind == TokenKind::KwFun);
                    if !prev_is_fun && paren_depth == 0 {
                        return false;
                    }
                    paren_depth += 1;
                }
                TokenKind::RParen => {
                    if paren_depth == 0 {
                        return false;
                    }
                    paren_depth -= 1;
                }
                TokenKind::Comma => {
                    if depth == 1 && paren_depth == 0 {
                        saw_comma = true;
                    }
                }
                TokenKind::Ident(_) | TokenKind::Dot | TokenKind::KwFun | TokenKind::Arrow => {}
                _ => return false,
            }
        }
        false
    }

    fn parse_block(&mut self) -> Result<Block, ParseError> {
        self.with_depth(|parser| parser.parse_block_inner())
    }

    fn parse_block_inner(&mut self) -> Result<Block, ParseError> {
        self.observe()?;
        self.skip_newlines()?;
        let open = self.expect(TokenKind::LBrace, "`{`")?;
        let mut stmts = Vec::new();

        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                let close = self.next().unwrap().span;
                return Ok(Block {
                    span: open.cover(close).unwrap_or(open),
                    stmts,
                });
            }
            if self.at_end() {
                return Err(self.error("block is missing its closing `}`", self.span_ahead()));
            }
            stmts.push(self.parse_stmt()?);
            self.end_of_statement()?;
        }
    }

    /// Requires a newline, `}`, or EOF after each statement; consumes the
    /// newline so the next statement starts clean.
    fn end_of_statement(&mut self) -> Result<(), ParseError> {
        self.observe()?;
        match self.peek_kind() {
            Some(TokenKind::Newline) => {
                self.skip_newlines()?;
                Ok(())
            }
            Some(TokenKind::RBrace) | Some(TokenKind::Eof) => Ok(()),
            _ => Err(self.error(
                format!(
                    "expected a new line after the statement, found {}",
                    lexer::describe(self.peek_kind())
                ),
                self.span_ahead(),
            )),
        }
    }

    fn parse_stmt(&mut self) -> Result<Stmt, ParseError> {
        self.observe()?;
        match self.peek_kind().cloned() {
            Some(TokenKind::KwLet) => {
                let start = self.next().unwrap().span;
                let (name, name_span) = self.expect_ident("binding name")?;
                let ty = if matches!(self.peek_kind(), Some(TokenKind::Colon)) {
                    self.pos += 1;
                    Some(self.parse_type()?)
                } else {
                    None
                };
                self.expect(TokenKind::Eq, "`=` in `let`")?;
                let value = self.parse_expr()?;
                let span = start.cover(value.span).unwrap_or(start);
                Ok(Stmt::Let {
                    name,
                    name_span,
                    ty,
                    span,
                    value,
                })
            }
            Some(TokenKind::KwReturn) => {
                let start = self.next().unwrap().span;
                // `return match ...` and `return if ...` lower directly into returning
                // statements with zero extra local overhead when no trailing binary/postfix
                // operator follows; otherwise rewind and parse as a full return expression.
                if matches!(self.peek_kind(), Some(TokenKind::KwMatch | TokenKind::KwIf)) {
                    let saved_pos = self.pos;
                    let fast = if matches!(self.peek_kind(), Some(TokenKind::KwMatch)) {
                        self.parse_value_match_stmt(start, false)
                    } else {
                        self.parse_value_if_stmt(start, false)
                    };
                    if let Ok(stmt) = fast {
                        if matches!(
                            self.peek_kind(),
                            Some(TokenKind::Newline | TokenKind::RBrace | TokenKind::Eof) | None
                        ) {
                            return Ok(stmt);
                        }
                    }
                    self.pos = saved_pos;
                }
                // Preserve bare returns here so sema can validate them.
                let value = match self.peek_kind() {
                    Some(TokenKind::Newline) | Some(TokenKind::RBrace) | None => None,
                    _ => Some(self.parse_expr()?),
                };
                let span = match &value {
                    Some(expr) => start.cover(expr.span).unwrap_or(start),
                    None => start,
                };
                Ok(Stmt::Return { span, value })
            }
            Some(TokenKind::KwIf) => self.parse_if(),
            Some(TokenKind::KwMatch) => self.parse_match(),
            Some(TokenKind::KwWhile) => self.parse_while(),
            Some(TokenKind::KwFor) => self.parse_for(),
            Some(TokenKind::KwBreak) => {
                let span = self.next().unwrap().span;
                Ok(Stmt::Break { span })
            }
            Some(TokenKind::KwContinue) => {
                let span = self.next().unwrap().span;
                Ok(Stmt::Continue { span })
            }
            // `name = value` or `name (+=|-=|*=|/=) value` assignment; anything else
            // falls back to the expression-statement grammar.
            Some(TokenKind::Ident(_)) if self.next_is_assign_op() => self.parse_assign(),
            _ => {
                let expr = self.parse_expr()?;
                let span = expr.span;
                Ok(Stmt::Expr { span, expr })
            }
        }
    }

    fn parse_match_pattern(&mut self) -> Result<(MatchPattern, Span), ParseError> {
        let ahead_span = self.span_ahead();
        match self.peek_kind().cloned() {
            Some(TokenKind::Int {
                value,
                overflow_min,
            }) => {
                self.pos += 1;
                if overflow_min {
                    return Err(self.error(
                        "integer literal 9223372036854775808 is out of Int range; write -9223372036854775808 for the minimum",
                        ahead_span,
                    ));
                }
                return Ok((MatchPattern::Int(value as i64), ahead_span));
            }
            Some(TokenKind::Minus) => {
                self.pos += 1;
                let num_span = self.span_ahead();
                match self.peek_kind().cloned() {
                    Some(TokenKind::Int {
                        value,
                        overflow_min,
                    }) => {
                        self.pos += 1;
                        let val = if overflow_min {
                            i64::MIN
                        } else {
                            -(value as i64)
                        };
                        return Ok((
                            MatchPattern::Int(val),
                            ahead_span.cover(num_span).unwrap_or(ahead_span),
                        ));
                    }
                    _ => {
                        return Err(self.error(
                            "expected integer literal after `-` in match pattern",
                            num_span,
                        ));
                    }
                }
            }
            Some(TokenKind::Str(text)) => {
                self.pos += 1;
                return Ok((MatchPattern::Str(text), ahead_span));
            }
            Some(TokenKind::KwTrue) => {
                self.pos += 1;
                return Ok((MatchPattern::Bool(true), ahead_span));
            }
            Some(TokenKind::KwFalse) => {
                self.pos += 1;
                return Ok((MatchPattern::Bool(false), ahead_span));
            }
            _ => {}
        }
        let (ty, mut ty_span) = self.qualified_name("enum variant, scalar literal, or `_`")?;
        let type_args = if matches!(self.peek_kind(), Some(TokenKind::Lt)) {
            let args = self.parse_type_arguments()?;
            ty_span = ty_span
                .cover(self.tokens[self.pos - 1].span)
                .unwrap_or(ty_span);
            args
        } else {
            Vec::new()
        };
        if ty == "_" {
            if !type_args.is_empty() {
                return Err(self.error("wildcard pattern `_` cannot take type arguments", ty_span));
            }
            return Ok((MatchPattern::Wildcard, ty_span));
        }
        self.expect(TokenKind::ColonColon, "`::` in enum pattern")?;
        let (variant, variant_span) = self.expect_ident("variant name")?;
        let mut pat_span = ty_span.cover(variant_span).unwrap_or(ty_span);
        let bindings = if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
            self.pos += 1;
            self.skip_newlines()?;
            let mut names = Vec::new();
            if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                loop {
                    names.push(self.expect_ident("payload binding or `_`")?);
                    self.skip_newlines()?;
                    if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        break;
                    }
                    self.pos += 1;
                    self.skip_newlines()?;
                }
            }
            let rparen = self.expect(TokenKind::RParen, "`)` after payload bindings")?;
            pat_span = pat_span.cover(rparen).unwrap_or(pat_span);
            Some(names)
        } else {
            None
        };
        Ok((
            MatchPattern::Variant {
                ty,
                ty_span,
                type_args,
                variant,
                variant_span,
                bindings,
            },
            pat_span,
        ))
    }

    fn parse_match_patterns(&mut self) -> Result<(Vec<(MatchPattern, Span)>, Span), ParseError> {
        let first = self.parse_match_pattern()?;
        let mut combined_span = first.1;
        let mut patterns = vec![first];
        while matches!(self.peek_kind(), Some(TokenKind::Pipe)) {
            self.pos += 1;
            self.skip_newlines()?;
            let next = self.parse_match_pattern()?;
            combined_span = combined_span.cover(next.1).unwrap_or(combined_span);
            patterns.push(next);
        }
        if patterns.len() > 1 {
            for (pat, span) in &patterns {
                match pat {
                    MatchPattern::Wildcard => {
                        return Err(ParseError {
                            code: "QI3002",
                            message: "wildcard `_` cannot be combined inside an or-pattern (`|`)".into(),
                            span: *span,
                        });
                    }
                    MatchPattern::Variant { bindings, .. } => {
                        if let Some(names) = bindings {
                            if let Some((_, bind_span)) = names.iter().find(|(n, _)| n != "_") {
                                return Err(ParseError {
                                    code: "QI3002",
                                    message: "or-pattern alternatives (`|`) cannot bind variables; use `_` for ignored payloads or separate arms".into(),
                                    span: *bind_span,
                                });
                            }
                        }
                    }
                    MatchPattern::Int(_) | MatchPattern::Str(_) | MatchPattern::Bool(_) => {}
                }
            }
        }
        Ok((patterns, combined_span))
    }

    /// Parses a value-producing `match scrutinee { Pat => expr | { ...; expr }, ... }`
    /// as a `Stmt::Match` whose arms return their yielded value.
    fn parse_value_match_stmt(&mut self, outer_start: Span, use_yield: bool) -> Result<Stmt, ParseError> {
        self.observe()?;
        let _match_kw = self.expect(TokenKind::KwMatch, "`match`")?;
        let scrutinee = self.parse_expr()?;
        self.skip_newlines()?;
        self.expect(TokenKind::LBrace, "`{` after match value")?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                let end = self.next().unwrap().span;
                return Ok(Stmt::Match {
                    span: outer_start.cover(end).unwrap_or(outer_start),
                    scrutinee,
                    arms,
                });
            }
            let (patterns, _) = self.parse_match_patterns()?;
            let guard = if matches!(self.peek_kind(), Some(TokenKind::KwIf)) {
                self.pos += 1;
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(TokenKind::FatArrow, "`=>` after match pattern")?;
            let body = if matches!(self.peek_kind(), Some(TokenKind::LBrace)) {
                self.parse_value_block(use_yield)?
            } else {
                let expr = self.parse_expr()?;
                let expr_span = expr.span;
                let tail_stmt = if use_yield {
                    Stmt::Yield {
                        span: expr_span,
                        value: expr,
                    }
                } else {
                    Stmt::Return {
                        span: expr_span,
                        value: Some(expr),
                    }
                };
                Block {
                    span: expr_span,
                    stmts: vec![tail_stmt],
                }
            };
            if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                self.pos += 1;
            }
            for (pattern, pat_span) in patterns {
                arms.push(MatchArm {
                    span: pat_span.cover(body.span).unwrap_or(pat_span),
                    pattern,
                    guard: guard.clone(),
                    body: body.clone(),
                    synthetic_fallback: false,
                });
            }
        }
    }

    fn parse_value_block(&mut self, use_yield: bool) -> Result<Block, ParseError> {
        let mut block = self.parse_block()?;
        if use_yield {
            rewrite_tail_yield(&mut block);
        } else {
            rewrite_tail_return(&mut block);
        }
        Ok(block)
    }

    fn parse_value_if_stmt(&mut self, outer_start: Span, use_yield: bool) -> Result<Stmt, ParseError> {
        self.with_depth(|parser| parser.parse_value_if_stmt_inner(outer_start, use_yield))
    }

    fn parse_value_if_stmt_inner(
        &mut self,
        outer_start: Span,
        use_yield: bool,
    ) -> Result<Stmt, ParseError> {
        self.observe()?;
        let _if_kw = self.expect(TokenKind::KwIf, "`if`")?;
        if matches!(self.peek_kind(), Some(TokenKind::KwLet)) {
            self.pos += 1;
            let (patterns, _) = self.parse_match_patterns()?;
            self.expect(TokenKind::Eq, "`=` after `if let` pattern")?;
            let scrutinee = self.parse_expr()?;
            let then_block = self.parse_value_block(use_yield)?;
            self.skip_newlines()?;
            if !matches!(self.peek_kind(), Some(TokenKind::KwElse)) {
                return Err(self.error(
                    "`if` expression requires an `else` branch",
                    self.span_ahead(),
                ));
            }
            self.pos += 1;
            let else_block = if matches!(self.peek_kind(), Some(TokenKind::KwIf)) {
                let nested_start = self.span_ahead();
                let nested = self.parse_value_if_stmt(nested_start, use_yield)?;
                let nested_span = stmt_span(&nested);
                Block {
                    span: nested_span,
                    stmts: vec![nested],
                }
            } else {
                self.parse_value_block(use_yield)?
            };
            let span = outer_start.cover(else_block.span).unwrap_or(outer_start);
            let mut arms: Vec<MatchArm> = patterns
                .into_iter()
                .map(|(pattern, pat_span)| MatchArm {
                    span: pat_span.cover(then_block.span).unwrap_or(pat_span),
                    pattern,
                    guard: None,
                    body: then_block.clone(),
                    synthetic_fallback: false,
                })
                .collect();
            let fallback_span = else_block.span;
            arms.push(MatchArm {
                span: fallback_span,
                pattern: MatchPattern::Wildcard,
                guard: None,
                body: else_block,
                synthetic_fallback: true,
            });
            return Ok(Stmt::Match {
                span,
                scrutinee,
                arms,
            });
        }

        let cond = self.parse_expr()?;
        let then_block = self.parse_value_block(use_yield)?;
        self.skip_newlines()?;
        if !matches!(self.peek_kind(), Some(TokenKind::KwElse)) {
            return Err(self.error(
                "`if` expression requires an `else` branch",
                self.span_ahead(),
            ));
        }
        self.pos += 1;
        let else_block = if matches!(self.peek_kind(), Some(TokenKind::KwIf)) {
            let nested_start = self.span_ahead();
            let nested = self.parse_value_if_stmt(nested_start, use_yield)?;
            let nested_span = stmt_span(&nested);
            Block {
                span: nested_span,
                stmts: vec![nested],
            }
        } else {
            self.parse_value_block(use_yield)?
        };
        let span = outer_start.cover(else_block.span).unwrap_or(outer_start);
        Ok(Stmt::If {
            span,
            cond,
            then_block,
            else_block: Some(else_block),
        })
    }

    fn parse_if_expr(&mut self) -> Result<Expr, ParseError> {
        let start = self.span_ahead();
        let if_stmt = self.parse_value_if_stmt(start, true)?;
        let span = stmt_span(&if_stmt);
        Ok(Expr {
            span,
            kind: ExprKind::ValueBlock {
                block: Block {
                    span,
                    stmts: vec![if_stmt],
                },
            },
        })
    }

    fn parse_match_expr(&mut self) -> Result<Expr, ParseError> {
        let start = self.span_ahead();
        let match_stmt = self.parse_value_match_stmt(start, true)?;
        let span = stmt_span(&match_stmt);
        Ok(Expr {
            span,
            kind: ExprKind::ValueBlock {
                block: Block {
                    span,
                    stmts: vec![match_stmt],
                },
            },
        })
    }

    fn parse_match(&mut self) -> Result<Stmt, ParseError> {
        self.observe()?;
        let start = self.expect(TokenKind::KwMatch, "`match`")?;
        let scrutinee = self.parse_expr()?;
        self.skip_newlines()?;
        self.expect(TokenKind::LBrace, "`{` after match value")?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                let end = self.next().unwrap().span;
                return Ok(Stmt::Match {
                    span: start.cover(end).unwrap_or(start),
                    scrutinee,
                    arms,
                });
            }
            let (patterns, _) = self.parse_match_patterns()?;
            let guard = if matches!(self.peek_kind(), Some(TokenKind::KwIf)) {
                self.pos += 1;
                Some(self.parse_expr()?)
            } else {
                None
            };
            self.expect(TokenKind::FatArrow, "`=>` after match pattern")?;
            let body = self.parse_block()?;
            for (pattern, pat_span) in patterns {
                arms.push(MatchArm {
                    span: pat_span.cover(body.span).unwrap_or(pat_span),
                    pattern,
                    guard: guard.clone(),
                    body: body.clone(),
                    synthetic_fallback: false,
                });
            }
        }
    }

    /// Looks ahead one token past the cursor for `=`, `+=`, `-=`, `*=`, `/=`, `%=`,
    /// `&=`, `|=`, `^=`, `<<=`, or `>>=`.
    fn next_is_assign_op(&self) -> bool {
        if matches!(
            self.tokens.get(self.pos + 1).map(|token| &token.kind),
            Some(
                TokenKind::Eq
                    | TokenKind::PlusEq
                    | TokenKind::MinusEq
                    | TokenKind::StarEq
                    | TokenKind::SlashEq
                    | TokenKind::PercentEq
                    | TokenKind::AmpEq
                    | TokenKind::PipeEq
                    | TokenKind::CaretEq
                    | TokenKind::ShlEq
            )
        ) {
            return true;
        }
        if let (Some(a), Some(b)) = (self.tokens.get(self.pos + 1), self.tokens.get(self.pos + 2)) {
            if matches!(a.kind, TokenKind::Gt)
                && matches!(b.kind, TokenKind::Ge)
                && a.span.source_id() == b.span.source_id()
                && a.span.end() == b.span.start()
            {
                return true;
            }
        }
        false
    }

    /// Assign := Ident (`=` | `+=` | `-=` | `*=` | `/=` | `%=` | `&=` | `|=` | `^=` | `<<=` | `>>=`) Expr
    fn parse_assign(&mut self) -> Result<Stmt, ParseError> {
        self.observe()?;
        let (name, name_span) = self.expect_ident("a name")?;
        let compound_op = match self.peek_kind() {
            Some(TokenKind::Eq) => {
                self.pos += 1;
                None
            }
            Some(TokenKind::PlusEq) => {
                self.pos += 1;
                Some(BinOp::Add)
            }
            Some(TokenKind::MinusEq) => {
                self.pos += 1;
                Some(BinOp::Sub)
            }
            Some(TokenKind::StarEq) => {
                self.pos += 1;
                Some(BinOp::Mul)
            }
            Some(TokenKind::SlashEq) => {
                self.pos += 1;
                Some(BinOp::Div)
            }
            Some(TokenKind::PercentEq) => {
                self.pos += 1;
                Some(BinOp::Rem)
            }
            Some(TokenKind::AmpEq) => {
                self.pos += 1;
                Some(BinOp::BitAnd)
            }
            Some(TokenKind::PipeEq) => {
                self.pos += 1;
                Some(BinOp::BitOr)
            }
            Some(TokenKind::CaretEq) => {
                self.pos += 1;
                Some(BinOp::BitXor)
            }
            Some(TokenKind::ShlEq) => {
                self.pos += 1;
                Some(BinOp::Shl)
            }
            Some(TokenKind::Gt)
                if self
                    .tokens
                    .get(self.pos + 1)
                    .is_some_and(|next| {
                        matches!(next.kind, TokenKind::Ge)
                            && self.tokens[self.pos].span.source_id() == next.span.source_id()
                            && self.tokens[self.pos].span.end() == next.span.start()
                    }) =>
            {
                self.pos += 2;
                Some(BinOp::Shr)
            }
            _ => {
                return Err(self.error(
                    format!(
                        "expected `=` in assignment, found {}",
                        lexer::describe(self.peek_kind())
                    ),
                    self.span_ahead(),
                ));
            }
        };
        let rhs = self.parse_expr()?;
        let span = name_span.cover(rhs.span).unwrap_or(name_span);
        let value = match compound_op {
            None => rhs,
            Some(op) => Expr {
                span,
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(Expr {
                        span: name_span,
                        kind: ExprKind::Ident(name.clone()),
                    }),
                    right: Box::new(rhs),
                },
            },
        };
        Ok(Stmt::Assign {
            span,
            name,
            name_span,
            value,
        })
    }

    /// If := `if` Expr Block (`else` (If | Block))?
    fn parse_if(&mut self) -> Result<Stmt, ParseError> {
        self.with_depth(|parser| parser.parse_if_inner())
    }

    fn parse_if_inner(&mut self) -> Result<Stmt, ParseError> {
        self.observe()?;
        let start = self.expect(TokenKind::KwIf, "`if`")?;
        if matches!(self.peek_kind(), Some(TokenKind::KwLet)) {
            self.pos += 1;
            let (patterns, _) = self.parse_match_patterns()?;
            self.expect(TokenKind::Eq, "`=` after `if let` pattern")?;
            let scrutinee = self.parse_expr()?;
            let then_block = self.parse_block()?;
            let mut span = start.cover(then_block.span).unwrap_or(start);
            let else_block = if matches!(self.peek_kind(), Some(TokenKind::KwElse)) {
                self.pos += 1;
                if matches!(self.peek_kind(), Some(TokenKind::KwIf)) {
                    let nested = self.parse_if()?;
                    let nested_span = stmt_span(&nested);
                    Block {
                        span: nested_span,
                        stmts: vec![nested],
                    }
                } else {
                    self.parse_block()?
                }
            } else {
                Block {
                    span: then_block.span,
                    stmts: Vec::new(),
                }
            };
            span = span.cover(else_block.span).unwrap_or(span);
            let mut arms: Vec<MatchArm> = patterns
                .into_iter()
                .map(|(pattern, pat_span)| MatchArm {
                    span: pat_span.cover(then_block.span).unwrap_or(pat_span),
                    pattern,
                    guard: None,
                    body: then_block.clone(),
                    synthetic_fallback: false,
                })
                .collect();
            let fallback_span = else_block.span;
            arms.push(MatchArm {
                span: fallback_span,
                pattern: MatchPattern::Wildcard,
                guard: None,
                body: else_block,
                synthetic_fallback: true,
            });
            return Ok(Stmt::Match {
                span,
                scrutinee,
                arms,
            });
        }
        let cond = self.parse_expr()?;
        let then_block = self.parse_block()?;

        let mut span = start.cover(then_block.span).unwrap_or(start);
        let else_block = if matches!(self.peek_kind(), Some(TokenKind::KwElse)) {
            self.pos += 1;
            if matches!(self.peek_kind(), Some(TokenKind::KwIf)) {
                // `else if` sugar: lower to a block holding one nested `if`.
                let nested = self.parse_if()?;
                let nested_span = stmt_span(&nested);
                Some(Block {
                    span: nested_span,
                    stmts: vec![nested],
                })
            } else {
                Some(self.parse_block()?)
            }
        } else {
            None
        };
        if let Some(else_block) = &else_block {
            span = span.cover(else_block.span).unwrap_or(span);
        }

        Ok(Stmt::If {
            span,
            cond,
            then_block,
            else_block,
        })
    }

    /// While := `while` Expr Block
    fn parse_while(&mut self) -> Result<Stmt, ParseError> {
        self.observe()?;
        let start = self.expect(TokenKind::KwWhile, "`while`")?;
        let cond = self.parse_expr()?;
        let body = self.parse_block()?;
        let span = start.cover(body.span).unwrap_or(start);
        Ok(Stmt::While { span, cond, body })
    }

    /// For := `for` Ident `in` Expr (`..` Expr)? Block
    fn parse_for(&mut self) -> Result<Stmt, ParseError> {
        self.observe()?;
        let start = self.expect(TokenKind::KwFor, "`for`")?;
        let (var, var_span) = self.expect_ident("loop variable name")?;
        self.expect(TokenKind::KwIn, "`in` after the loop variable")?;
        let first = self.parse_expr()?;
        if matches!(self.peek_kind(), Some(TokenKind::DotDot)) {
            self.pos += 1;
            let range_end = self.parse_expr()?;
            let body = self.parse_block()?;
            let span = start.cover(body.span).unwrap_or(start);
            Ok(Stmt::For {
                span,
                var,
                var_span,
                start: first,
                end: range_end,
                body,
            })
        } else {
            let body = self.parse_block()?;
            let span = start.cover(body.span).unwrap_or(start);
            Ok(Stmt::ForEach {
                span,
                var,
                var_span,
                iterable: first,
                body,
            })
        }
    }

    fn binary_op_prec(kind: Option<&TokenKind>) -> Option<(BinOp, u8)> {
        match kind {
            Some(TokenKind::OrOr) => Some((BinOp::Or, 1)),
            Some(TokenKind::AndAnd) => Some((BinOp::And, 2)),
            Some(TokenKind::EqEq) => Some((BinOp::Eq, 3)),
            Some(TokenKind::BangEq) => Some((BinOp::Ne, 3)),
            Some(TokenKind::Lt) => Some((BinOp::Lt, 3)),
            Some(TokenKind::Le) => Some((BinOp::Le, 3)),
            Some(TokenKind::Gt) => Some((BinOp::Gt, 3)),
            Some(TokenKind::Ge) => Some((BinOp::Ge, 3)),
            Some(TokenKind::Pipe) => Some((BinOp::BitOr, 4)),
            Some(TokenKind::Caret) => Some((BinOp::BitXor, 5)),
            Some(TokenKind::Amp) => Some((BinOp::BitAnd, 6)),
            Some(TokenKind::Shl) => Some((BinOp::Shl, 7)),
            Some(TokenKind::Plus) => Some((BinOp::Add, 8)),
            Some(TokenKind::Minus) => Some((BinOp::Sub, 8)),
            Some(TokenKind::Star) => Some((BinOp::Mul, 9)),
            Some(TokenKind::Slash) => Some((BinOp::Div, 9)),
            Some(TokenKind::Percent) => Some((BinOp::Rem, 9)),
            _ => None,
        }
    }

    fn peek_binary_op(&self) -> Option<(BinOp, u8, usize)> {
        if let (Some(a), Some(b)) = (self.tokens.get(self.pos), self.tokens.get(self.pos + 1)) {
            if matches!(a.kind, TokenKind::Gt)
                && matches!(b.kind, TokenKind::Gt)
                && a.span.source_id() == b.span.source_id()
                && a.span.end() == b.span.start()
            {
                return Some((BinOp::Shr, 7, 2));
            }
        }
        Self::binary_op_prec(self.peek_kind()).map(|(op, prec)| (op, prec, 1))
    }

    /// Expression := Binary(prec >= 1)
    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        let value = self.parse_binary_prec(1)?;
        self.check_expression(&value)?;
        Ok(value)
    }

    /// Policy table bound expression: stops before `&&`, `||`, and comparison operators.
    fn parse_policy_bound(&mut self) -> Result<Expr, ParseError> {
        let value = self.parse_binary_prec(4)?;
        self.check_expression(&value)?;
        Ok(value)
    }

    fn parse_binary_prec(&mut self, min_prec: u8) -> Result<Expr, ParseError> {
        self.observe()?;
        if self.recursion_depth >= 128 {
            return Err(self.error("controlled parser recursion exceeds 128", self.span_ahead()));
        }
        self.recursion_depth += 1;
        let result = self.parse_binary_prec_inner(min_prec);
        self.recursion_depth -= 1;
        result
    }

    fn parse_binary_prec_inner(&mut self, min_prec: u8) -> Result<Expr, ParseError> {
        let left = self.parse_unary()?;
        if self.peek_binary_op().is_some_and(|(_, prec, _)| prec >= min_prec) {
            return self.parse_binary_tail(left, min_prec);
        }
        Ok(left)
    }

    #[inline(never)]
    fn parse_binary_tail(&mut self, mut left: Expr, min_prec: u8) -> Result<Expr, ParseError> {
        let mut chain_length = 0usize;
        while let Some((op, prec, token_count)) = self.peek_binary_op() {
            if prec < min_prec {
                break;
            }
            chain_length += 1;
            self.check_chain(chain_length)?;
            self.pos += token_count;
            // Continuation may start on the next line only after an operator.
            self.skip_newlines()?;
            let right = self.parse_binary_prec(prec + 1)?;
            let span = left.span.cover(right.span).unwrap_or(left.span);
            left = Expr {
                span,
                kind: ExprKind::Binary {
                    op,
                    left: Box::new(left),
                    right: Box::new(right),
                },
            };
        }
        Ok(left)
    }

    /// Unary := (`-` | `!` | `~`) Unary | Postfix
    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        self.observe()?;
        if matches!(
            self.peek_kind(),
            Some(TokenKind::Bang | TokenKind::Minus | TokenKind::Tilde)
        ) {
            return self.parse_unary_op();
        }
        self.parse_postfix()
    }

    #[inline(never)]
    fn parse_unary_op(&mut self) -> Result<Expr, ParseError> {
        if self.recursion_depth >= 128 {
            return Err(self.error("controlled parser recursion exceeds 128", self.span_ahead()));
        }
        self.recursion_depth += 1;
        let result = self.parse_unary_op_inner();
        self.recursion_depth -= 1;
        result
    }

    fn parse_unary_op_inner(&mut self) -> Result<Expr, ParseError> {
        if matches!(self.peek_kind(), Some(TokenKind::Bang)) {
            let start = self.next().unwrap().span;
            self.skip_newlines()?;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: start.cover(expr.span).unwrap_or(start),
                kind: ExprKind::Unary {
                    op: UnOp::Not,
                    expr: Box::new(expr),
                },
            });
        }
        if matches!(self.peek_kind(), Some(TokenKind::Tilde)) {
            let start = self.next().unwrap().span;
            self.skip_newlines()?;
            let expr = self.parse_unary()?;
            return Ok(Expr {
                span: start.cover(expr.span).unwrap_or(start),
                kind: ExprKind::Unary {
                    op: UnOp::BitNot,
                    expr: Box::new(expr),
                },
            });
        }
        let start = self.next().unwrap().span;
        self.skip_newlines()?;

        // The magnitude 2^63 has no positive i64 value; it is legal only
        // as the operand of this minus, forming i64::MIN.
        if matches!(
            self.peek_kind(),
            Some(TokenKind::Int {
                overflow_min: true,
                ..
            })
        ) {
            let end = self.next().unwrap().span;
            let span = start.cover(end).unwrap_or(start);
            return Ok(Expr {
                span,
                kind: ExprKind::Int(i64::MIN),
            });
        }

        let expr = self.parse_unary()?;
        let span = start.cover(expr.span).unwrap_or(start);
        Ok(Expr {
            span,
            kind: ExprKind::Unary {
                op: UnOp::Neg,
                expr: Box::new(expr),
            },
        })
    }

    fn parse_postfix(&mut self) -> Result<Expr, ParseError> {
        self.observe()?;
        let value = self.parse_primary()?;
        if matches!(
            self.peek_kind(),
            Some(
                TokenKind::Dot
                    | TokenKind::LParen
                    | TokenKind::LBracket
                    | TokenKind::Question
            )
        ) {
            return self.parse_postfix_tail(value);
        }
        Ok(value)
    }

    #[inline(never)]
    fn parse_postfix_tail(&mut self, mut value: Expr) -> Result<Expr, ParseError> {
        let mut chain_length = 0;
        while matches!(
            self.peek_kind(),
            Some(
                TokenKind::Dot
                    | TokenKind::LParen
                    | TokenKind::LBracket
                    | TokenKind::Question
            )
        ) {
            chain_length += 1;
            self.check_chain(chain_length)?;
            let span = value.span;
            if matches!(self.peek_kind(), Some(TokenKind::Question)) {
                let qspan = self.next().unwrap().span;
                value = Expr {
                    span: span.cover(qspan).unwrap_or(span),
                    kind: ExprKind::Try {
                        expr: Box::new(value),
                    },
                };
            } else if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
                self.pos += 1;
                let (args, end) = self.parse_args()?;
                value = Expr {
                    span: span.cover(end).unwrap_or(span),
                    kind: ExprKind::Invoke {
                        callee: Box::new(value),
                        args,
                    },
                };
            } else if matches!(self.peek_kind(), Some(TokenKind::LBracket)) {
                let open = self.next().unwrap().span;
                self.skip_newlines()?;
                let index = self.parse_expr()?;
                self.skip_newlines()?;
                let close = self.expect(TokenKind::RBracket, "`]` after list index")?;
                value = Expr {
                    span: span.cover(close).unwrap_or(span),
                    kind: ExprKind::Call {
                        callee: "list_get".to_owned(),
                        callee_span: open,
                        args: vec![value, index],
                    },
                };
            } else {
                self.pos += 1;
                let (field, field_span) = self.expect_ident("field name after `.`")?;
                value = Expr {
                    span: span.cover(field_span).unwrap_or(span),
                    kind: ExprKind::FieldRead {
                        value: Box::new(value),
                        field,
                        field_span,
                    },
                };
            }
        }
        Ok(value)
    }

    /// Primary := Int | Str | Bool | Ident | Ident `(` Args `)` | `(` Expr `)`
    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        self.observe()?;
        let span = self.span_ahead();
        match self.peek_kind().cloned() {
            Some(TokenKind::Float(value)) => {
                self.pos += 1;
                Ok(Expr { span, kind: ExprKind::Float(value) })
            }
            Some(TokenKind::Int {
                value,
                overflow_min,
            }) => {
                self.pos += 1;
                if overflow_min {
                    return Err(self.error(
                        "integer literal 9223372036854775808 is out of Int range; write -9223372036854775808 for the minimum",
                        span,
                    ));
                }
                // The magnitude was checked in the lexer to fit i64 here.
                Ok(Expr {
                    span,
                    kind: ExprKind::Int(value as i64),
                })
            }
            Some(TokenKind::Str(value)) => {
                self.pos += 1;
                Ok(Expr {
                    span,
                    kind: ExprKind::Str(value),
                })
            }
            Some(TokenKind::FStr(segments)) => {
                self.pos += 1;
                self.parse_format_string(segments, span)
            }
            Some(TokenKind::KwTrue) => {
                self.pos += 1;
                Ok(Expr {
                    span,
                    kind: ExprKind::Bool(true),
                })
            }
            Some(TokenKind::KwFalse) => {
                self.pos += 1;
                Ok(Expr {
                    span,
                    kind: ExprKind::Bool(false),
                })
            }
            Some(TokenKind::KwFun) => self.parse_closure(),
            Some(TokenKind::KwIf) => self.parse_if_expr(),
            Some(TokenKind::KwMatch) => self.parse_match_expr(),
            Some(TokenKind::Ident(_)) => self.parse_primary_ident(),
            Some(TokenKind::LBracket) => self.parse_list_literal(span),
            Some(TokenKind::LParen) => {
                self.pos += 1;
                self.skip_newlines()?;
                let inner = self.parse_expr()?;
                self.skip_newlines()?;
                let close = self.expect(TokenKind::RParen, "`)`")?;
                let span = span.cover(close).unwrap_or(span);
                Ok(Expr { span, ..inner })
            }
            Some(TokenKind::KwReserved(word)) => Err(self.error(
                format!(
                    "`{word}` is reserved for a planned qi release; loops are available via `while` and `for`"
                ),
                span,
            )),
            _ => Err(self.error(
                format!(
                    "expected an expression, found {}",
                    lexer::describe(self.peek_kind())
                ),
                span,
            )),
        }
    }

    #[inline(never)]
    fn parse_format_string(
        &mut self,
        segments: Vec<lexer::FStrSegment>,
        span: Span,
    ) -> Result<Expr, ParseError> {
        if self.recursion_depth >= 128 {
            return Err(self.error("controlled parser recursion exceeds 128", span));
        }
        let mut parts = Vec::with_capacity(segments.len());
        for segment in segments {
            match segment {
                lexer::FStrSegment::Literal(text) => {
                    parts.push(crate::ast::FormatPart::Literal(text));
                }
                lexer::FStrSegment::Expr { source, rel_offset } => {
                    let start_offset = span.start().saturating_add(rel_offset);
                    let mut sub_tokens =
                        lexer::lex_observed(self.source_id, &source, self.observe).map_err(
                            |err| {
                                let shifted = Span::new(
                                    self.source_id,
                                    err.span.start().saturating_add(start_offset),
                                    err.span.end().saturating_add(start_offset),
                                );
                                ParseError {
                                    code: err.code,
                                    message: err.message,
                                    span: shifted,
                                }
                            },
                        )?;
                    for tok in &mut sub_tokens {
                        tok.span = Span::new(
                            self.source_id,
                            tok.span.start().saturating_add(start_offset),
                            tok.span.end().saturating_add(start_offset),
                        );
                    }
                    let mut sub_parser = Parser {
                        source_id: self.source_id,
                        tokens: &sub_tokens,
                        pos: 0,
                        observe: self.observe,
                        recursion_depth: self.recursion_depth + 1,
                    };
                    sub_parser.skip_newlines()?;
                    let expr = sub_parser.parse_expr()?;
                    sub_parser.skip_newlines()?;
                    if !matches!(sub_parser.peek_kind(), Some(TokenKind::Eof) | None) {
                        return Err(sub_parser.error(
                            format!(
                                "unexpected {} inside format string expression",
                                lexer::describe(sub_parser.peek_kind())
                            ),
                            sub_parser.span_ahead(),
                        ));
                    }
                    parts.push(crate::ast::FormatPart::Expr(expr));
                }
            }
        }
        Ok(Expr {
            span,
            kind: ExprKind::FormatString { parts },
        })
    }

    #[inline(never)]
    fn parse_primary_ident(&mut self) -> Result<Expr, ParseError> {
        let (mut name, mut name_span) = self.expect_ident("a name")?;
        // Dotted calls and enum constructors denote namespace members.
        // A dotted value read continues through the ordinary field path.
        let mut end = self.pos;
        while matches!(
            self.tokens.get(end).map(|token| &token.kind),
            Some(TokenKind::Dot)
        ) && matches!(
            self.tokens.get(end + 1).map(|token| &token.kind),
            Some(TokenKind::Ident(_))
        ) {
            end += 2;
        }
        if end > self.pos
            && (matches!(
                self.tokens.get(end).map(|token| &token.kind),
                Some(TokenKind::LParen | TokenKind::ColonColon)
            ) || self.type_arguments_followed_by_call(end))
        {
            while self.pos < end {
                self.pos += 1;
                let (part, span) = self.expect_ident("namespace member")?;
                name.push('.');
                name.push_str(&part);
                name_span = name_span.cover(span).unwrap_or(name_span);
            }
        }
        if name == "List" && matches!(self.peek_kind(), Some(TokenKind::Lt)) {
            let ty = self.parse_list_type(name_span)?;
            self.expect(TokenKind::LParen, "`(` after List<T>")?;
            self.skip_newlines()?;
            let end = self.expect(TokenKind::RParen, "`)` in empty List<T>()")?;
            return Ok(Expr {
                span: name_span.cover(end).unwrap_or(name_span),
                kind: ExprKind::ListNew { ty },
            });
        }
        if name == "Map" && matches!(self.peek_kind(), Some(TokenKind::LBrace)) {
            self.pos += 1;
            let mut entries = Vec::new();
            self.skip_newlines()?;
            if !matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                loop {
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::RBrace)) {
                        break;
                    }
                    let key = self.parse_expr()?;
                    self.skip_newlines()?;
                    self.expect(TokenKind::Colon, "`:` between Map literal key and value")?;
                    self.skip_newlines()?;
                    let val = self.parse_expr()?;
                    entries.push((key, val));
                    self.skip_newlines()?;
                    if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        break;
                    }
                    self.pos += 1;
                }
            }
            self.skip_newlines()?;
            let end = self.expect(TokenKind::RBrace, "`}` after Map literal entries")?;
            return Ok(Expr {
                span: name_span.cover(end).unwrap_or(name_span),
                kind: ExprKind::MapLiteral { entries },
            });
        }
        let type_args = if self.type_arguments_followed_by_call(self.pos) {
            Some(self.parse_type_arguments()?)
        } else {
            None
        };
        let value: Result<Expr, ParseError> =
            if matches!(self.peek_kind(), Some(TokenKind::ColonColon)) {
                self.pos += 1;
                let (variant, variant_span) = self.expect_ident("variant name")?;
                let (payloads, end) = if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
                    self.pos += 1;
                    let (args, end) = self.parse_args()?;
                    (Some(args), end)
                } else {
                    (None, variant_span)
                };
                Ok(Expr {
                    span: name_span.cover(end).unwrap_or(name_span),
                    kind: ExprKind::EnumConstruct {
                        name,
                        name_span,
                        variant,
                        variant_span,
                        payloads,
                    },
                })
            } else if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
                self.pos += 1;
                self.skip_newlines()?;
                let starts_struct_update = matches!(self.peek_kind(), Some(TokenKind::DotDot));
                let starts_named_field = matches!(self.peek_kind(), Some(TokenKind::Ident(_)))
                    && matches!(
                        self.tokens.get(self.pos + 1).map(|t| &t.kind),
                        Some(TokenKind::Colon)
                    );
                if starts_named_field || starts_struct_update {
                    let mut fields = Vec::new();
                    let mut base: Option<Box<Expr>> = None;
                    loop {
                        self.skip_newlines()?;
                        if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
                            break;
                        }
                        if matches!(self.peek_kind(), Some(TokenKind::DotDot)) {
                            self.pos += 1;
                            self.skip_newlines()?;
                            base = Some(Box::new(self.parse_expr()?));
                            self.skip_newlines()?;
                            if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                                self.pos += 1;
                                self.skip_newlines()?;
                            }
                            break;
                        }
                        let (field, field_span) = self.expect_ident("field argument name")?;
                        self.expect(TokenKind::Colon, "`:` after field argument name")?;
                        self.skip_newlines()?;
                        fields.push((field, field_span, self.parse_expr()?));
                        self.skip_newlines()?;
                        if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                            break;
                        }
                        self.pos += 1;
                    }
                    let end = self.expect(TokenKind::RParen, "`)` after field arguments")?;
                    let value = Expr {
                        span: name_span.cover(end).unwrap_or(name_span),
                        kind: ExprKind::StructConstruct {
                            name,
                            name_span,
                            fields,
                            base,
                        },
                    };
                    return Ok(Self::specialized(value, type_args));
                }
                let (args, end) = self.parse_args()?;
                let span = name_span.cover(end).unwrap_or(name_span);
                Ok(Expr {
                    span,
                    kind: ExprKind::Call {
                        callee: name,
                        callee_span: name_span,
                        args,
                    },
                })
            } else {
                Ok(Expr {
                    span: name_span,
                    kind: ExprKind::Ident(name),
                })
            };
        Ok(Self::specialized(value?, type_args))
    }

    #[inline(never)]
    fn parse_list_literal(&mut self, span: Span) -> Result<Expr, ParseError> {
        self.pos += 1;
        let mut elements = Vec::new();
        self.skip_newlines()?;
        if !matches!(self.peek_kind(), Some(TokenKind::RBracket)) {
            let first = self.parse_expr()?;
            self.skip_newlines()?;
            if matches!(self.peek_kind(), Some(TokenKind::Semicolon)) {
                self.pos += 1;
                self.skip_newlines()?;
                let len_span = self.span_ahead();
                let len = match self.peek_kind().cloned() {
                    Some(TokenKind::Int {
                        value,
                        overflow_min: false,
                    }) if (1..=(crate::MAX_FIXED_ARRAY_LEN as u64)).contains(&value) => {
                        self.pos += 1;
                        value as usize
                    }
                    _ => {
                        return Err(self.error(
                            format!(
                                "fixed-size array repeat length must be an integer between 1 and {}",
                                crate::MAX_FIXED_ARRAY_LEN
                            ),
                            len_span,
                        ))
                    }
                };
                self.skip_newlines()?;
                let close = self.expect(TokenKind::RBracket, "`]` after fixed-size array length")?;
                return Ok(Expr {
                    span: span.cover(close).unwrap_or(span),
                    kind: ExprKind::FixedArrayRepeat {
                        value: Box::new(first),
                        len,
                    },
                });
            }
            elements.push(first);
            if matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                self.pos += 1;
                loop {
                    self.skip_newlines()?;
                    if matches!(self.peek_kind(), Some(TokenKind::RBracket)) {
                        break;
                    }
                    elements.push(self.parse_expr()?);
                    self.skip_newlines()?;
                    if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                        break;
                    }
                    self.pos += 1;
                }
            }
        }
        self.skip_newlines()?;
        let close = self.expect(TokenKind::RBracket, "`,` or `]` in list literal")?;
        Ok(Expr {
            span: span.cover(close).unwrap_or(span),
            kind: ExprKind::ListLiteral { elements },
        })
    }

    /// Args := newline* (Expr (newline* `,` newline* Expr)* newline*)? newline* `)`
    /// Returns the consumed closing parenthesis so a call does not absorb the
    /// next token into its source span, including nested and empty calls.
    fn parse_args(&mut self) -> Result<(Vec<Expr>, Span), ParseError> {
        self.observe()?;
        let mut args = Vec::new();
        self.skip_newlines()?;
        if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            let close = self.next().unwrap().span;
            return Ok((args, close));
        }
        loop {
            self.skip_newlines()?;
            args.push(self.parse_expr()?);
            self.skip_newlines()?;
            match self.peek_kind() {
                Some(TokenKind::Comma) => {
                    self.pos += 1;
                }
                _ => break,
            }
        }
        self.skip_newlines()?;
        let close = self.expect(TokenKind::RParen, "`,` or `)` in the argument list")?;
        Ok((args, close))
    }

    fn specialized(value: Expr, arguments: Option<Vec<TypeName>>) -> Expr {
        match arguments {
            Some(type_args) => Expr {
                span: value.span,
                kind: ExprKind::Specialize {
                    type_args,
                    value: Box::new(value),
                },
            },
            None => value,
        }
    }

    fn parse_closure(&mut self) -> Result<Expr, ParseError> {
        let start = self.expect(TokenKind::KwFun, "`fun`")?;
        self.expect(TokenKind::LParen, "`(` after closure `fun`")?;
        let mut params = Vec::new();
        self.skip_newlines()?;
        if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            loop {
                let (name, span) = self.expect_ident("closure parameter")?;
                self.expect(TokenKind::Colon, "`:` after closure parameter")?;
                let ty = self.parse_type()?;
                params.push(Param { name, span, ty });
                self.skip_newlines()?;
                if !matches!(self.peek_kind(), Some(TokenKind::Comma)) {
                    break;
                }
                self.pos += 1;
                self.skip_newlines()?;
            }
        }
        self.expect(TokenKind::RParen, "`)` after closure parameters")?;
        let declared_return = if matches!(self.peek_kind(), Some(TokenKind::Arrow)) {
            self.pos += 1;
            Some(self.parse_type()?)
        } else {
            None
        };
        let body = self.parse_block()?;
        Ok(Expr {
            span: start.cover(body.span).unwrap_or(start),
            kind: ExprKind::Closure {
                params,
                declared_return,
                body,
            },
        })
    }
}

fn rewrite_tail_return(block: &mut Block) {
    match block.stmts.last_mut() {
        Some(Stmt::Expr { .. }) => {
            if let Some(Stmt::Expr { span, expr }) = block.stmts.pop() {
                block.stmts.push(Stmt::Return {
                    span,
                    value: Some(expr),
                });
            }
        }
        Some(Stmt::If {
            then_block,
            else_block,
            ..
        }) => {
            rewrite_tail_return(then_block);
            if let Some(else_blk) = else_block {
                rewrite_tail_return(else_blk);
            }
        }
        Some(Stmt::Match { arms, .. }) => {
            for arm in arms {
                rewrite_tail_return(&mut arm.body);
            }
        }
        _ => {}
    }
}

fn rewrite_tail_yield(block: &mut Block) {
    match block.stmts.last_mut() {
        Some(Stmt::Expr { .. }) => {
            if let Some(Stmt::Expr { span, expr }) = block.stmts.pop() {
                block.stmts.push(Stmt::Yield { span, value: expr });
            }
        }
        Some(Stmt::If {
            then_block,
            else_block,
            ..
        }) => {
            rewrite_tail_yield(then_block);
            if let Some(else_blk) = else_block {
                rewrite_tail_yield(else_blk);
            }
        }
        Some(Stmt::Match { arms, .. }) => {
            for arm in arms {
                rewrite_tail_yield(&mut arm.body);
            }
        }
        _ => {}
    }
}

/// Convenience wrapper used by the analyzer for one file's diagnostics.
pub fn parse_error_diagnostic(error: &ParseError) -> Diagnostic {
    Diagnostic::error(error.code, error.message.clone())
        .with_label(lyi_diagnostics::Label::primary(error.span))
}
