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
        | Stmt::If { span, .. }
        | Stmt::While { span, .. }
        | Stmt::For { span, .. }
        | Stmt::Assign { span, .. }
        | Stmt::Break { span }
        | Stmt::Continue { span }
        | Stmt::Expr { span, .. } => *span,
    }
}

/// Parses one token stream into a [`SourceUnit`] for `path`.
pub fn parse(source_id: SourceId, path: &str, tokens: &[Token]) -> Result<SourceUnit, ParseError> {
    Parser {
        source_id,
        tokens,
        pos: 0,
    }
    .parse_program(path)
}

struct Parser<'t> {
    source_id: SourceId,
    tokens: &'t [Token],
    pos: usize,
}

impl<'t> Parser<'t> {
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

    fn skip_newlines(&mut self) {
        while matches!(self.peek_kind(), Some(TokenKind::Newline)) {
            self.pos += 1;
        }
    }

    /// True at the EOF sentinel; the lexer always appends one.
    fn at_end(&self) -> bool {
        matches!(self.peek_kind(), Some(TokenKind::Eof))
    }

    fn expect(&mut self, kind: TokenKind, what: &str) -> Result<Span, ParseError> {
        match self.peek_kind() {
            Some(actual) if *actual == kind => Ok(self.next().unwrap().span),
            _ => Err(self.error(
                format!("expected {what}, found {}", lexer::describe(self.peek_kind())),
                self.span_ahead(),
            )),
        }
    }

    fn expect_ident(&mut self, what: &str) -> Result<(String, Span), ParseError> {
        match self.peek_kind() {
            Some(TokenKind::Ident(_)) => {
                let token = self.next().unwrap();
                let TokenKind::Ident(name) = &token.kind else {
                    unreachable!("matched ident arm");
                };
                Ok((name.clone(), token.span))
            }
            _ => Err(self.error(
                format!("expected {what}, found {}", lexer::describe(self.peek_kind())),
                self.span_ahead(),
            )),
        }
    }

    /// Program := newline* (FunDecl)* EOF
    fn parse_program(&mut self, path: &str) -> Result<SourceUnit, ParseError> {
        let mut functions = Vec::new();
        loop {
            self.skip_newlines();
            if self.at_end() {
                break;
            }
            functions.push(self.parse_fun()?);
        }
        Ok(SourceUnit {
            path: path.to_string(),
            functions,
        })
    }

    /// FunDecl := `fun` Ident `(` Params? `)` (`->` Type)? Block
    fn parse_fun(&mut self) -> Result<FnDecl, ParseError> {
        let fun_span = self.expect(TokenKind::KwFun, "`fun`")?;
        let (name, name_span) = self.expect_ident("function name")?;
        self.expect(TokenKind::LParen, "`(`")?;

        let mut params = Vec::new();
        self.skip_newlines();
        if !matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            loop {
                self.skip_newlines();
                let (param_name, param_span) = self.expect_ident("parameter name")?;
                self.expect(TokenKind::Colon, "`:` after parameter name")?;
                let ty = self.parse_type()?;
                params.push(Param {
                    name: param_name,
                    span: param_span,
                    ty,
                });
                self.skip_newlines();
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
            span: fun_span.cover(body.span).unwrap_or(fun_span),
            params,
            declared_return,
            body,
        })
    }

    /// Type := `String` | `Bool` | `Int`
    fn parse_type(&mut self) -> Result<TypeName, ParseError> {
        let span = self.span_ahead();
        match self.peek_kind() {
            Some(TokenKind::Ident(name)) => {
                let ty = match name.as_str() {
                    "String" => TypeName::String,
                    "Bool" => TypeName::Bool,
                    "Int" => TypeName::Int,
                    other => {
                        return Err(self.error(
                            format!(
                                "`{other}` is not a qi v0 type; v0 admits String, Bool, and Int"
                            ),
                            span,
                        ));
                    }
                };
                self.pos += 1;
                Ok(ty)
            }
            _ => Err(self.error(
                format!("expected a type name, found {}", lexer::describe(self.peek_kind())),
                span,
            )),
        }
    }

    /// Block := `{` newline* (Stmt (newline+ | `}` lookahead)) * `}`
    fn parse_block(&mut self) -> Result<Block, ParseError> {
        self.skip_newlines();
        let open = self.expect(TokenKind::LBrace, "`{`")?;
        let mut stmts = Vec::new();

        loop {
            self.skip_newlines();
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
        match self.peek_kind() {
            Some(TokenKind::Newline) => {
                self.skip_newlines();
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
        match self.peek_kind().cloned() {
            Some(TokenKind::KwLet) => {
                let start = self.next().unwrap().span;
                let (name, name_span) = self.expect_ident("binding name")?;
                self.expect(TokenKind::Eq, "`=` in `let`")?;
                let value = self.parse_expr()?;
                let span = start.cover(value.span).unwrap_or(start);
                Ok(Stmt::Let {
                    name,
                    name_span,
                    span,
                    value,
                })
            }
            Some(TokenKind::KwReturn) => {
                let start = self.next().unwrap().span;
                // A `return` with nothing else on its line is a unit return.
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
            // `name = value` assignment (single `=`); anything else falls
            // back to the expression-statement grammar.
            Some(TokenKind::Ident(_)) if self.next_is_single_eq() => self.parse_assign(),
            _ => {
                let expr = self.parse_expr()?;
                let span = expr.span;
                Ok(Stmt::Expr { span, expr })
            }
        }
    }

    /// Looks ahead one token past the cursor for a single `=` (not `==`).
    fn next_is_single_eq(&self) -> bool {
        matches!(
            self.tokens.get(self.pos + 1).map(|token| &token.kind),
            Some(TokenKind::Eq)
        )
    }

    /// Assign := Ident `=` Expr
    fn parse_assign(&mut self) -> Result<Stmt, ParseError> {
        let (name, name_span) = self.expect_ident("a name")?;
        self.expect(TokenKind::Eq, "`=` in assignment")?;
        let value = self.parse_expr()?;
        let span = name_span.cover(value.span).unwrap_or(name_span);
        Ok(Stmt::Assign {
            span,
            name,
            name_span,
            value,
        })
    }

    /// If := `if` Expr Block (`else` (If | Block))?
    fn parse_if(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect(TokenKind::KwIf, "`if`")?;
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
        let start = self.expect(TokenKind::KwWhile, "`while`")?;
        let cond = self.parse_expr()?;
        let body = self.parse_block()?;
        let span = start.cover(body.span).unwrap_or(start);
        Ok(Stmt::While { span, cond, body })
    }

    /// For := `for` Ident `in` Expr `..` Expr Block
    fn parse_for(&mut self) -> Result<Stmt, ParseError> {
        let start = self.expect(TokenKind::KwFor, "`for`")?;
        let (var, var_span) = self.expect_ident("loop variable name")?;
        self.expect(TokenKind::KwIn, "`in` after the loop variable")?;
        let range_start = self.parse_expr()?;
        self.expect(TokenKind::DotDot, "`..` in the range")?;
        let range_end = self.parse_expr()?;
        let body = self.parse_block()?;
        let span = start.cover(body.span).unwrap_or(start);
        Ok(Stmt::For {
            span,
            var,
            var_span,
            start: range_start,
            end: range_end,
            body,
        })
    }

    /// Expression := Comparison
    fn parse_expr(&mut self) -> Result<Expr, ParseError> {
        self.parse_comparison()
    }

    /// Comparison := Additive ((== | != | < | <= | > | >=) Additive)*
    fn parse_comparison(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_additive()?;
        loop {
            let op = match self.peek_kind() {
                Some(TokenKind::EqEq) => BinOp::Eq,
                Some(TokenKind::BangEq) => BinOp::Ne,
                Some(TokenKind::Lt) => BinOp::Lt,
                Some(TokenKind::Le) => BinOp::Le,
                Some(TokenKind::Gt) => BinOp::Gt,
                Some(TokenKind::Ge) => BinOp::Ge,
                _ => break,
            };
            self.pos += 1;
            // Continuation may start on the next line only after an operator.
            self.skip_newlines();
            let right = self.parse_additive()?;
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

    /// Additive := Multiplicative ((+ | -) Multiplicative)*
    fn parse_additive(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_multiplicative()?;
        loop {
            let op = match self.peek_kind() {
                Some(TokenKind::Plus) => BinOp::Add,
                Some(TokenKind::Minus) => BinOp::Sub,
                _ => break,
            };
            self.pos += 1;
            self.skip_newlines();
            let right = self.parse_multiplicative()?;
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

    /// Multiplicative := Unary ((* | /) Unary)*
    fn parse_multiplicative(&mut self) -> Result<Expr, ParseError> {
        let mut left = self.parse_unary()?;
        loop {
            let op = match self.peek_kind() {
                Some(TokenKind::Star) => BinOp::Mul,
                Some(TokenKind::Slash) => BinOp::Div,
                _ => break,
            };
            self.pos += 1;
            self.skip_newlines();
            let right = self.parse_unary()?;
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

    /// Unary := `-` Unary | Primary
    fn parse_unary(&mut self) -> Result<Expr, ParseError> {
        if matches!(self.peek_kind(), Some(TokenKind::Minus)) {
            let start = self.next().unwrap().span;
            self.skip_newlines();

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
            return Ok(Expr {
                span,
                kind: ExprKind::Unary {
                    op: UnOp::Neg,
                    expr: Box::new(expr),
                },
            });
        }
        self.parse_primary()
    }

    /// Primary := Int | Str | Bool | Ident | Ident `(` Args `)` | `(` Expr `)`
    fn parse_primary(&mut self) -> Result<Expr, ParseError> {
        let span = self.span_ahead();
        match self.peek_kind().cloned() {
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
            Some(TokenKind::Ident(_)) => {
                let (name, name_span) = self.expect_ident("a name")?;
                if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
                    self.pos += 1;
                    let args = self.parse_args()?;
                    let end = self.span_ahead();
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
                }
            }
            Some(TokenKind::LParen) => {
                self.pos += 1;
                self.skip_newlines();
                let inner = self.parse_expr()?;
                self.skip_newlines();
                let close = self.expect(TokenKind::RParen, "`)`")?;
                let span = span.cover(close).unwrap_or(span);
                Ok(Expr {
                    span,
                    ..inner
                })
            }
            Some(TokenKind::KwReserved(word)) => Err(self.error(
                format!(
                    "`{word}` is reserved for a planned qi release; loops are available via `while` and `for`"
                ),
                span,
            )),
            _ => Err(self.error(
                format!("expected an expression, found {}", lexer::describe(self.peek_kind())),
                span,
            )),
        }
    }

    /// Args := newline* (Expr (newline* `,` newline* Expr)* newline*)? newline* `)`
    fn parse_args(&mut self) -> Result<Vec<Expr>, ParseError> {
        let mut args = Vec::new();
        self.skip_newlines();
        if matches!(self.peek_kind(), Some(TokenKind::RParen)) {
            self.pos += 1;
            return Ok(args);
        }
        loop {
            self.skip_newlines();
            args.push(self.parse_expr()?);
            self.skip_newlines();
            match self.peek_kind() {
                Some(TokenKind::Comma) => {
                    self.pos += 1;
                }
                _ => break,
            }
        }
        self.skip_newlines();
        self.expect(TokenKind::RParen, "`,` or `)` in the argument list")?;
        Ok(args)
    }
}

/// Convenience wrapper used by the analyzer for one file's diagnostics.
pub fn parse_error_diagnostic(error: &ParseError) -> Diagnostic {
    Diagnostic::error(error.code, error.message.clone())
        .with_label(lyi_diagnostics::Label::primary(error.span))
}
