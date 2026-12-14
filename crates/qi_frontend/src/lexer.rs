#![forbid(unsafe_code)]

//! Handwritten qi lexer.
//!
//! Newlines are significant tokens because qi has no semicolons; the parser
//! treats them as statement separators and skips them only after operators or
//! inside parentheses. Spans are byte offsets into the originating source file
//! so diagnostics can share one `lyi_diagnostics::SourceMap` with the CLI.

use lyi_diagnostics::{Diagnostic, SourceId, Span};

/// Lexical failure converted later into one rendered diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexError {
    /// Stable qi code, currently always `QI3001`.
    pub code: &'static str,
    /// Human-readable explanation.
    pub message: String,
    /// Offending byte range.
    pub span: Span,
}

/// One piece of an interpolated format string literal (`f"hello {name}"`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FStrSegment {
    /// Decoded literal text between `{...}` holes.
    Literal(String),
    /// Raw source slice inside `{...}`, with its byte offset relative to the `f"..."` token start.
    Expr { source: String, rel_offset: u32 },
}

/// Token kinds produced by the Qi lexer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
    Float(String),
    /// Identifier or contextual keyword spelled as a word.
    Ident(String),
    /// Decimal integer literal. `overflow_min` marks the one out-of-range
    /// magnitude `9223372036854775808` that is legal only under unary minus.
    Int {
        /// Parsed magnitude.
        value: u64,
        /// Whether this is exactly `i64::MIN`'s magnitude.
        overflow_min: bool,
    },
    /// String literal (regular or raw `r"..."` / `r#"..."#`) with escapes resolved.
    Str(String),
    /// Formatted string literal `f"..."` with decoded text and `{expr}` slices.
    FStr(Vec<FStrSegment>),
    /// Line break; statement separator.
    Newline,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `{`
    LBrace,
    /// `}`
    RBrace,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `,`
    Comma,
    /// `;` (used inside fixed-size array types `[T; N]` and repeat literals `[v; N]`)
    Semicolon,
    /// `:`
    Colon,
    /// `::`
    ColonColon,
    /// `.`
    Dot,
    /// `=>`
    FatArrow,
    /// `->`
    Arrow,
    /// `..` range separator in `for i in a..b`
    DotDot,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `%`
    Percent,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `==`
    EqEq,
    /// `!=`
    BangEq,
    /// `!`
    Bang,
    /// `&&`
    AndAnd,
    /// `||`
    OrOr,
    /// `&`
    Amp,
    /// `|` (bitwise OR and match or-pattern separator)
    Pipe,
    /// `^`
    Caret,
    /// `<<`
    Shl,
    /// `~`
    Tilde,
    /// `?`
    Question,
    /// `@` (declaration attributes such as `@repr(c, size = 80)`)
    At,
    /// `=`
    Eq,
    /// `+=`
    PlusEq,
    /// `-=`
    MinusEq,
    /// `*=`
    StarEq,
    /// `/=`
    SlashEq,
    /// `%=`
    PercentEq,
    /// `&=`
    AmpEq,
    /// `|=`
    PipeEq,
    /// `^=`
    CaretEq,
    /// `<<=`
    ShlEq,
    /// `fun`
    KwFun,
    /// `const`
    KwConst,
    KwModule,
    KwImport,
    KwStruct,
    KwEnum,
    KwInterface,
    KwImpl,
    KwMatch,
    /// `let`
    KwLet,
    /// `return`
    KwReturn,
    /// `if`
    KwIf,
    /// `else`
    KwElse,
    /// `while` (shared loop statement)
    KwWhile,
    /// `for` (range sugar over the shared loop statement)
    KwFor,
    /// `in` (range separator inside `for`)
    KwIn,
    /// `break` (shared Break statement)
    KwBreak,
    /// `continue` (shared Continue statement)
    KwContinue,
    /// `true`
    KwTrue,
    /// `false`
    KwFalse,
    /// Reserved for a later qi release; rejected with a friendly message.
    KwReserved(&'static str),
    /// End-of-file sentinel at span `(len, len)`; never produced mid-stream.
    Eof,
}

/// One lexed token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    /// Token shape.
    pub kind: TokenKind,
    /// Byte range in the source file.
    pub span: Span,
}

/// Converts one lexical failure into a renderable diagnostic.
pub fn lex_error_diagnostic(error: &LexError) -> Diagnostic {
    Diagnostic::error(error.code, error.message.clone())
        .with_label(lyi_diagnostics::Label::primary(error.span))
}

/// Tokenizes one source file. Comments (`//`) and whitespace between tokens
/// are skipped; every line break becomes one [`TokenKind::Newline`].
pub fn lex(source_id: SourceId, text: &str) -> Result<Vec<Token>, LexError> {
    lex_observed(source_id, text, None)
}

pub(crate) fn lex_observed(
    source_id: SourceId,
    text: &str,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Vec<Token>, LexError> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;

    // Scan loop: whitespace and comments fall through, everything else is
    // matched longest-first so `==` wins over `=` and `->` wins over `-`.
    while index < bytes.len() {
        observe_scan(observe, source_id, index, 1)?;
        let start = index;
        let byte = bytes[index];

        match byte {
            b' ' | b'\t' | b'\r' => {
                index += 1;
            }
            b'\n' => {
                index += 1;
                tokens.push(Token {
                    kind: TokenKind::Newline,
                    span: Span::new(source_id, start as u32, index as u32),
                });
            }
            b'/' if index + 1 < bytes.len() && bytes[index + 1] == b'/' => {
                // Comment: consume up to but not including the line break so
                // the newline still separates statements.
                while index < bytes.len() && bytes[index] != b'\n' {
                    observe_scan(observe, source_id, index, 1)?;
                    index += 1;
                }
            }
            b'(' => push(
                &mut tokens,
                TokenKind::LParen,
                source_id,
                start,
                &mut index,
                1,
            ),
            b')' => push(
                &mut tokens,
                TokenKind::RParen,
                source_id,
                start,
                &mut index,
                1,
            ),
            b'{' => push(
                &mut tokens,
                TokenKind::LBrace,
                source_id,
                start,
                &mut index,
                1,
            ),
            b'}' => push(
                &mut tokens,
                TokenKind::RBrace,
                source_id,
                start,
                &mut index,
                1,
            ),
            b'[' => push(
                &mut tokens,
                TokenKind::LBracket,
                source_id,
                start,
                &mut index,
                1,
            ),
            b']' => push(
                &mut tokens,
                TokenKind::RBracket,
                source_id,
                start,
                &mut index,
                1,
            ),
            b',' => push(
                &mut tokens,
                TokenKind::Comma,
                source_id,
                start,
                &mut index,
                1,
            ),
            b';' => push(
                &mut tokens,
                TokenKind::Semicolon,
                source_id,
                start,
                &mut index,
                1,
            ),
            b':' => {
                let double = bytes.get(index + 1) == Some(&b':');
                push(
                    &mut tokens,
                    if double {
                        TokenKind::ColonColon
                    } else {
                        TokenKind::Colon
                    },
                    source_id,
                    start,
                    &mut index,
                    if double { 2 } else { 1 },
                );
            }
            b'.' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'.' {
                    push(
                        &mut tokens,
                        TokenKind::DotDot,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(&mut tokens, TokenKind::Dot, source_id, start, &mut index, 1);
                }
            }
            b'+' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::PlusEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Plus,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'*' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::StarEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Star,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'-' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'>' {
                    push(
                        &mut tokens,
                        TokenKind::Arrow,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::MinusEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Minus,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'/' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::SlashEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Slash,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'%' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::PercentEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Percent,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'<' => {
                if bytes.get(index + 1) == Some(&b'<') && bytes.get(index + 2) == Some(&b'=') {
                    push(
                        &mut tokens,
                        TokenKind::ShlEq,
                        source_id,
                        start,
                        &mut index,
                        3,
                    );
                } else if bytes.get(index + 1) == Some(&b'<') {
                    push(&mut tokens, TokenKind::Shl, source_id, start, &mut index, 2);
                } else if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(&mut tokens, TokenKind::Le, source_id, start, &mut index, 2);
                } else {
                    push(&mut tokens, TokenKind::Lt, source_id, start, &mut index, 1);
                }
            }
            b'>' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(&mut tokens, TokenKind::Ge, source_id, start, &mut index, 2);
                } else {
                    push(&mut tokens, TokenKind::Gt, source_id, start, &mut index, 1);
                }
            }
            b'=' => {
                if bytes.get(index + 1) == Some(&b'>') {
                    push(
                        &mut tokens,
                        TokenKind::FatArrow,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::EqEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(&mut tokens, TokenKind::Eq, source_id, start, &mut index, 1);
                }
            }
            b'!' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(
                        &mut tokens,
                        TokenKind::BangEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Bang,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'&' if bytes.get(index + 1) == Some(&b'&') => {
                push(
                    &mut tokens,
                    TokenKind::AndAnd,
                    source_id,
                    start,
                    &mut index,
                    2,
                );
            }
            b'&' if bytes.get(index + 1) == Some(&b'=') => {
                push(
                    &mut tokens,
                    TokenKind::AmpEq,
                    source_id,
                    start,
                    &mut index,
                    2,
                );
            }
            b'&' => {
                push(&mut tokens, TokenKind::Amp, source_id, start, &mut index, 1);
            }
            b'|' if bytes.get(index + 1) == Some(&b'|') => {
                push(
                    &mut tokens,
                    TokenKind::OrOr,
                    source_id,
                    start,
                    &mut index,
                    2,
                );
            }
            b'|' if bytes.get(index + 1) == Some(&b'=') => {
                push(
                    &mut tokens,
                    TokenKind::PipeEq,
                    source_id,
                    start,
                    &mut index,
                    2,
                );
            }
            b'|' => {
                push(
                    &mut tokens,
                    TokenKind::Pipe,
                    source_id,
                    start,
                    &mut index,
                    1,
                );
            }
            b'^' => {
                if bytes.get(index + 1) == Some(&b'=') {
                    push(
                        &mut tokens,
                        TokenKind::CaretEq,
                        source_id,
                        start,
                        &mut index,
                        2,
                    );
                } else {
                    push(
                        &mut tokens,
                        TokenKind::Caret,
                        source_id,
                        start,
                        &mut index,
                        1,
                    );
                }
            }
            b'~' => {
                push(
                    &mut tokens,
                    TokenKind::Tilde,
                    source_id,
                    start,
                    &mut index,
                    1,
                );
            }
            b'?' => {
                push(
                    &mut tokens,
                    TokenKind::Question,
                    source_id,
                    start,
                    &mut index,
                    1,
                );
            }
            b'@' => {
                push(
                    &mut tokens,
                    TokenKind::At,
                    source_id,
                    start,
                    &mut index,
                    1,
                );
            }
            b'"' => {
                let (token, next_index) = lex_string(source_id, text, start, observe)?;
                index = next_index;
                tokens.push(token);
            }
            b'r' if matches!(bytes.get(index + 1), Some(b'"' | b'#')) => {
                if let Some((token, next_index)) =
                    try_lex_raw_string(source_id, text, start, observe)?
                {
                    index = next_index;
                    tokens.push(token);
                } else {
                    while let Some(width) = ident_continue_width(text, index) {
                        observe_scan(observe, source_id, index, 1)?;
                        index += width;
                    }
                    let word = &text[start..index];
                    let kind = keyword_or_ident(word);
                    tokens.push(Token {
                        kind,
                        span: Span::new(source_id, start as u32, index as u32),
                    });
                }
            }
            b'f' if bytes.get(index + 1) == Some(&b'"') => {
                let (token, next_index) = lex_format_string(source_id, text, start, observe)?;
                index = next_index;
                tokens.push(token);
            }
            b'0'..=b'9' => {
                // Support 0x/0X hex, 0b/0B binary, and 0o/0O octal integer literals
                // with optional `_` digit separators.
                if byte == b'0'
                    && matches!(bytes.get(index + 1), Some(b'x' | b'X' | b'b' | b'B' | b'o' | b'O'))
                {
                    let prefix = bytes[index + 1];
                    let (radix, label): (u32, &str) = match prefix {
                        b'x' | b'X' => (16, "hexadecimal"),
                        b'b' | b'B' => (2, "binary"),
                        _ => (8, "octal"),
                    };
                    index += 2;
                    let mut digits = String::new();
                    let mut last_was_underscore = false;
                    while index < bytes.len() {
                        let ch = bytes[index];
                        let valid_digit = match radix {
                            16 => ch.is_ascii_hexdigit(),
                            8 => (b'0'..=b'7').contains(&ch),
                            _ => ch == b'0' || ch == b'1',
                        };
                        if valid_digit {
                            observe_scan(observe, source_id, index, 1)?;
                            digits.push(ch as char);
                            last_was_underscore = false;
                            index += 1;
                        } else if ch == b'_' {
                            observe_scan(observe, source_id, index, 1)?;
                            last_was_underscore = true;
                            index += 1;
                        } else if ch.is_ascii_alphanumeric() {
                            return Err(LexError {
                                code: "QI3001",
                                message: format!("invalid digit `{}` in {label} integer literal", ch as char),
                                span: Span::new(source_id, start as u32, (index + 1) as u32),
                            });
                        } else {
                            break;
                        }
                    }
                    if digits.is_empty() {
                        return Err(LexError {
                            code: "QI3001",
                            message: format!("{label} integer literal requires at least one digit"),
                            span: Span::new(source_id, start as u32, index as u32),
                        });
                    }
                    if last_was_underscore {
                        return Err(LexError {
                            code: "QI3001",
                            message: "numeric literal cannot end with `_`".into(),
                            span: Span::new(source_id, start as u32, index as u32),
                        });
                    }
                    let value = u64::from_str_radix(&digits, radix)
                        .ok()
                        .filter(|value| *value <= i64::MAX as u64 + 1)
                        .ok_or_else(|| LexError {
                            code: "QI3001",
                            message: "integer literal is too large for qi Int".into(),
                            span: Span::new(source_id, start as u32, index as u32),
                        })?;
                    let overflow_min = value == (i64::MAX as u64) + 1;
                    tokens.push(Token {
                        kind: TokenKind::Int {
                            value,
                            overflow_min,
                        },
                        span: Span::new(source_id, start as u32, index as u32),
                    });
                    continue;
                }

                let mut clean = String::new();
                let mut last_was_underscore = false;
                while index < bytes.len()
                    && (bytes[index].is_ascii_digit() || bytes[index] == b'_')
                {
                    observe_scan(observe, source_id, index, 1)?;
                    if bytes[index] == b'_' {
                        last_was_underscore = true;
                    } else {
                        clean.push(bytes[index] as char);
                        last_was_underscore = false;
                    }
                    index += 1;
                }
                if last_was_underscore {
                    return Err(LexError {
                        code: "QI3001",
                        message: "numeric literal cannot end with `_`".into(),
                        span: Span::new(source_id, start as u32, index as u32),
                    });
                }
                let mut floating = false;
                if bytes.get(index) == Some(&b'.')
                    && bytes.get(index + 1).is_some_and(u8::is_ascii_digit)
                {
                    floating = true;
                    clean.push('.');
                    index += 1;
                    let mut frac_underscore = false;
                    while bytes
                        .get(index)
                        .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
                    {
                        observe_scan(observe, source_id, index, 1)?;
                        if bytes[index] == b'_' {
                            frac_underscore = true;
                        } else {
                            clean.push(bytes[index] as char);
                            frac_underscore = false;
                        }
                        index += 1;
                    }
                    if frac_underscore {
                        return Err(LexError {
                            code: "QI3001",
                            message: "numeric literal cannot end with `_`".into(),
                            span: Span::new(source_id, start as u32, index as u32),
                        });
                    }
                }
                if matches!(bytes.get(index), Some(b'e' | b'E')) {
                    floating = true;
                    clean.push(bytes[index] as char);
                    index += 1;
                    if matches!(bytes.get(index), Some(b'+' | b'-')) {
                        clean.push(bytes[index] as char);
                        index += 1;
                    }
                    let mut exp_digits = 0usize;
                    let mut exp_underscore = false;
                    while bytes
                        .get(index)
                        .is_some_and(|b| b.is_ascii_digit() || *b == b'_')
                    {
                        observe_scan(observe, source_id, index, 1)?;
                        if bytes[index] == b'_' {
                            exp_underscore = true;
                        } else {
                            clean.push(bytes[index] as char);
                            exp_digits += 1;
                            exp_underscore = false;
                        }
                        index += 1;
                    }
                    if exp_digits == 0 {
                        return Err(LexError {
                            code: "QI3001",
                            message: "Float exponent requires decimal digits".into(),
                            span: Span::new(source_id, start as u32, index as u32),
                        });
                    }
                    if exp_underscore {
                        return Err(LexError {
                            code: "QI3001",
                            message: "numeric literal cannot end with `_`".into(),
                            span: Span::new(source_id, start as u32, index as u32),
                        });
                    }
                }
                if floating {
                    tokens.push(Token {
                        kind: TokenKind::Float(clean),
                        span: Span::new(source_id, start as u32, index as u32),
                    });
                    continue;
                }
                let value = clean
                    .parse::<u64>()
                    .ok()
                    .filter(|value| *value <= i64::MAX as u64 + 1)
                    .ok_or_else(|| LexError {
                        code: "QI3001",
                        message: "integer literal is too large for qi Int".into(),
                        span: Span::new(source_id, start as u32, index as u32),
                    })?;
                let overflow_min = value == (i64::MAX as u64) + 1;
                tokens.push(Token {
                    kind: TokenKind::Int {
                        value,
                        overflow_min,
                    },
                    span: Span::new(source_id, start as u32, index as u32),
                });
            }
            _ if is_ident_start_at(text, index) => {
                while index < bytes.len() {
                    if let Some(width) = ident_continue_width(text, index) {
                        observe_scan(observe, source_id, index, 1)?;
                        index += width;
                    } else {
                        break;
                    }
                }
                let word = &text[start..index];
                if word.starts_with("_qi_generic_type_") {
                    return Err(LexError {
                        code: "QI3001",
                        message:
                            "`_qi_generic_type_` is reserved for compiler-generated concrete types"
                                .into(),
                        span: Span::new(source_id, start as u32, index as u32),
                    });
                }
                let kind = keyword_or_ident(word);
                tokens.push(Token {
                    kind,
                    span: Span::new(source_id, start as u32, index as u32),
                });
            }
            _ => {
                // Advance one full UTF-8 character for a clean error span.
                let mut end = index + 1;
                while end < bytes.len() && !text.is_char_boundary(end) {
                    end += 1;
                }
                return Err(LexError {
                    code: "QI3001",
                    message: format!("unexpected character `{}`", &text[index..end]),
                    span: Span::new(source_id, index as u32, end as u32),
                });
            }
        }
    }

    // End-of-file sentinel: gives the parser a natural span for "unexpected
    // end of file" diagnostics without exposing private Span fields.
    tokens.push(Token {
        kind: TokenKind::Eof,
        span: Span::new(source_id, text.len() as u32, text.len() as u32),
    });

    Ok(tokens)
}

/// Emits one single- or multi-character punctuation token.
fn push(
    tokens: &mut Vec<Token>,
    kind: TokenKind,
    source_id: SourceId,
    start: usize,
    index: &mut usize,
    width: usize,
) {
    *index += width;
    tokens.push(Token {
        kind,
        span: Span::new(source_id, start as u32, *index as u32),
    });
}

/// Reads a double-quoted string literal starting at `open`. Returns the token
/// plus the byte index just past its closing quote.
fn lex_string(
    source_id: SourceId,
    text: &str,
    open: usize,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(Token, usize), LexError> {
    let bytes = text.as_bytes();
    let mut value = String::new();
    let mut index = open + 1;

    while index < bytes.len() {
        observe_scan(observe, source_id, index, 1)?;
        let byte = bytes[index];
        match byte {
            b'"' => {
                let token = Token {
                    kind: TokenKind::Str(value),
                    span: Span::new(source_id, open as u32, (index + 1) as u32),
                };
                return Ok((token, index + 1));
            }
            b'\n' => break,
            b'\\' => {
                let escape_start = index;
                index += 1;
                observe_scan(observe, source_id, index, 1)?;
                let resolved = match bytes.get(index) {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'n') => '\n',
                    Some(b'r') => '\r',
                    Some(b't') => '\t',
                    Some(b'u') => {
                        let (character, next) =
                            lex_unicode_escape(source_id, text, escape_start, observe)?;
                        value.push(character);
                        index = next;
                        continue;
                    }
                    _ => {
                        return Err(LexError {
                            code: "QI3001",
                            message: "unknown string escape; qi supports \\\" \\\\ \\n \\r \\t and Unicode escapes".into(),
                            span: Span::new(
                                source_id,
                                escape_start as u32,
                                (escape_start + 2).min(text.len()) as u32,
                            ),
                        });
                    }
                };
                value.push(resolved);
                index += 1;
            }
            _ => {
                // Copy one whole UTF-8 character.
                let mut end = index + 1;
                while end < bytes.len() && !text.is_char_boundary(end) {
                    observe_scan(observe, source_id, end, 1)?;
                    end += 1;
                }
                value.push_str(&text[index..end]);
                index = end;
            }
        }
    }

    Err(LexError {
        code: "QI3001",
        message: "string literal is missing its closing quote".into(),
        span: Span::new(source_id, open as u32, text.len() as u32),
    })
}

/// Attempts to lex a raw string literal `r"..."` or `r#"..."#` starting at `start`.
/// Returns `Ok(None)` if `r` + `#*` is not immediately followed by `"`.
fn try_lex_raw_string(
    source_id: SourceId,
    text: &str,
    start: usize,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<Option<(Token, usize)>, LexError> {
    let bytes = text.as_bytes();
    let mut hashes = 0usize;
    let mut index = start + 1;
    while bytes.get(index) == Some(&b'#') {
        hashes += 1;
        if hashes > 16 {
            return Err(LexError {
                code: "QI3001",
                message: "raw string delimiter exceeds 16 `#` characters".into(),
                span: Span::new(source_id, start as u32, (index + 1) as u32),
            });
        }
        index += 1;
    }
    if bytes.get(index) != Some(&b'"') {
        return Ok(None);
    }
    index += 1;
    let content_start = index;
    while index < bytes.len() {
        observe_scan(observe, source_id, index, 1)?;
        let byte = bytes[index];
        if byte == b'\n' {
            break;
        }
        if byte == b'"' {
            let mut matched = 0usize;
            while matched < hashes && bytes.get(index + 1 + matched) == Some(&b'#') {
                matched += 1;
            }
            if matched == hashes {
                let value = text[content_start..index].to_owned();
                let end = index + 1 + hashes;
                return Ok(Some((
                    Token {
                        kind: TokenKind::Str(value),
                        span: Span::new(source_id, start as u32, end as u32),
                    },
                    end,
                )));
            }
        }
        let mut next = index + 1;
        while next < bytes.len() && !text.is_char_boundary(next) {
            observe_scan(observe, source_id, next, 1)?;
            next += 1;
        }
        index = next;
    }
    Err(LexError {
        code: "QI3001",
        message: "raw string literal is missing its closing quote".into(),
        span: Span::new(source_id, start as u32, text.len() as u32),
    })
}

/// Lexes an interpolated format string `f"hello {name}, {{braces}}"` starting at `start` (`f`).
fn lex_format_string(
    source_id: SourceId,
    text: &str,
    start: usize,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(Token, usize), LexError> {
    let bytes = text.as_bytes();
    let mut segments = Vec::new();
    let mut literal = String::new();
    let mut index = start + 2; // skip `f"`

    while index < bytes.len() {
        observe_scan(observe, source_id, index, 1)?;
        let byte = bytes[index];
        match byte {
            b'"' => {
                if !literal.is_empty() {
                    segments.push(FStrSegment::Literal(literal));
                }
                let end = index + 1;
                return Ok((
                    Token {
                        kind: TokenKind::FStr(segments),
                        span: Span::new(source_id, start as u32, end as u32),
                    },
                    end,
                ));
            }
            b'\n' => break,
            b'\\' => {
                let escape_start = index;
                index += 1;
                observe_scan(observe, source_id, index, 1)?;
                let resolved = match bytes.get(index) {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'n') => '\n',
                    Some(b'r') => '\r',
                    Some(b't') => '\t',
                    Some(b'u') => {
                        let (character, next) =
                            lex_unicode_escape(source_id, text, escape_start, observe)?;
                        literal.push(character);
                        index = next;
                        continue;
                    }
                    _ => {
                        return Err(LexError {
                            code: "QI3001",
                            message: "unknown string escape; qi supports \\\" \\\\ \\n \\r \\t and Unicode escapes".into(),
                            span: Span::new(
                                source_id,
                                escape_start as u32,
                                (escape_start + 2).min(text.len()) as u32,
                            ),
                        });
                    }
                };
                literal.push(resolved);
                index += 1;
            }
            b'{' => {
                if bytes.get(index + 1) == Some(&b'{') {
                    literal.push('{');
                    index += 2;
                    continue;
                }
                if !literal.is_empty() {
                    segments.push(FStrSegment::Literal(std::mem::take(&mut literal)));
                }
                let open_brace = index;
                index += 1;
                let expr_start = index;
                let mut brace_depth = 1usize;
                let mut found_close = false;
                while index < bytes.len() {
                    observe_scan(observe, source_id, index, 1)?;
                    let ch = bytes[index];
                    if ch == b'\n' {
                        break;
                    }
                    if ch == b'"' {
                        // Skip over nested quoted string inside `{...}`
                        let (_, next_idx) = lex_string(source_id, text, index, observe)?;
                        index = next_idx;
                        continue;
                    }
                    if ch == b'r' && matches!(bytes.get(index + 1), Some(b'"' | b'#')) {
                        if let Some((_, next_idx)) =
                            try_lex_raw_string(source_id, text, index, observe)?
                        {
                            index = next_idx;
                            continue;
                        }
                    }
                    if ch == b'{' {
                        brace_depth += 1;
                        index += 1;
                        continue;
                    }
                    if ch == b'}' {
                        brace_depth -= 1;
                        if brace_depth == 0 {
                            let expr_src = &text[expr_start..index];
                            if expr_src.trim().is_empty() {
                                return Err(LexError {
                                    code: "QI3001",
                                    message: "empty `{}` interpolation in format string".into(),
                                    span: Span::new(
                                        source_id,
                                        open_brace as u32,
                                        (index + 1) as u32,
                                    ),
                                });
                            }
                            segments.push(FStrSegment::Expr {
                                source: expr_src.to_owned(),
                                rel_offset: (expr_start - start) as u32,
                            });
                            index += 1;
                            found_close = true;
                            break;
                        }
                        index += 1;
                        continue;
                    }
                    let mut next = index + 1;
                    while next < bytes.len() && !text.is_char_boundary(next) {
                        observe_scan(observe, source_id, next, 1)?;
                        next += 1;
                    }
                    index = next;
                }
                if !found_close {
                    return Err(LexError {
                        code: "QI3001",
                        message: "unclosed `{` interpolation in format string".into(),
                        span: Span::new(source_id, open_brace as u32, index as u32),
                    });
                }
            }
            b'}' => {
                if bytes.get(index + 1) == Some(&b'}') {
                    literal.push('}');
                    index += 2;
                    continue;
                }
                return Err(LexError {
                    code: "QI3001",
                    message: "unmatched `}` in format string; write `}}` for a literal brace"
                        .into(),
                    span: Span::new(source_id, index as u32, (index + 1) as u32),
                });
            }
            _ => {
                let mut end = index + 1;
                while end < bytes.len() && !text.is_char_boundary(end) {
                    observe_scan(observe, source_id, end, 1)?;
                    end += 1;
                }
                literal.push_str(&text[index..end]);
                index = end;
            }
        }
    }

    Err(LexError {
        code: "QI3001",
        message: "format string literal is missing its closing quote".into(),
        span: Span::new(source_id, start as u32, text.len() as u32),
    })
}

/// Accepts `\uXXXX` (including paired UTF-16 surrogates) and `\u{H...}`.
/// Both spellings produce exactly one Unicode scalar and preserve source spans.
fn lex_unicode_escape(
    source_id: SourceId,
    text: &str,
    start: usize,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(char, usize), LexError> {
    let bytes = text.as_bytes();
    let error = |end: usize| {
        let mut end = end.min(text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        LexError {
            code: "QI3001",
            message: "invalid Unicode escape; expected a Unicode scalar in \\uXXXX or \\u{H...}"
                .into(),
            span: Span::new(source_id, start as u32, end as u32),
        }
    };
    let mut index = start + 2;
    let braced = bytes.get(index) == Some(&b'{');
    if braced {
        index += 1;
    }
    let mut scalar = 0u32;
    let mut digits = 0;
    while let Some(byte) = bytes.get(index) {
        if braced && *byte == b'}' {
            break;
        }
        if !braced && digits == 4 {
            break;
        }
        observe_scan(observe, source_id, index, 1)?;
        let digit = (*byte as char)
            .to_digit(16)
            .ok_or_else(|| error(index + 1))?;
        digits += 1;
        if digits > 6 {
            return Err(error(index + 1));
        }
        scalar = scalar * 16 + digit;
        index += 1;
    }
    if braced {
        if digits == 0 || bytes.get(index) != Some(&b'}') {
            return Err(error(index));
        }
        index += 1;
    } else {
        if digits != 4 {
            return Err(error(index));
        }
        if (0xD800..=0xDBFF).contains(&scalar) {
            if bytes.get(index..index + 2) != Some(b"\\u") {
                return Err(error(index));
            }
            index += 2;
            let mut low = 0u32;
            for _ in 0..4 {
                observe_scan(observe, source_id, index, 1)?;
                let digit = bytes
                    .get(index)
                    .and_then(|byte| (*byte as char).to_digit(16))
                    .ok_or_else(|| error(index + 1))?;
                low = low * 16 + digit;
                index += 1;
            }
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(error(index));
            }
            scalar = 0x10000 + ((scalar - 0xD800) << 10) + low - 0xDC00;
        }
    }
    char::from_u32(scalar)
        .map(|character| (character, index))
        .ok_or_else(|| error(index))
}

fn observe_scan(
    observe: Option<&dyn Fn(u64) -> bool>,
    source_id: SourceId,
    index: usize,
    work: u64,
) -> Result<(), LexError> {
    if observe.is_some_and(|observe| !observe(work)) {
        return Err(LexError {
            code: "QI3001",
            message: "compilation control aborted lexical analysis".into(),
            span: Span::empty(source_id, index as u32),
        });
    }
    Ok(())
}

fn is_cjk_ident_char(ch: char) -> bool {
    let cp = ch as u32;
    cp == 0x3007
        || (0x3400..=0x4DBF).contains(&cp)
        || (0x4E00..=0x9FFF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0x20000..=0x2EE5F).contains(&cp)
}

fn is_ident_start_at(text: &str, index: usize) -> bool {
    let bytes = text.as_bytes();
    if index >= bytes.len() {
        return false;
    }
    let byte = bytes[index];
    if byte < 0x80 {
        return byte == b'_' || byte.is_ascii_alphabetic();
    }
    text[index..]
        .chars()
        .next()
        .is_some_and(is_cjk_ident_char)
}

fn ident_continue_width(text: &str, index: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if index >= bytes.len() {
        return None;
    }
    let byte = bytes[index];
    if byte < 0x80 {
        if byte == b'_' || byte.is_ascii_alphanumeric() {
            return Some(1);
        }
        return None;
    }
    text[index..]
        .chars()
        .next()
        .filter(|ch| is_cjk_ident_char(*ch))
        .map(char::len_utf8)
}

/// Splits reserved words from plain identifiers. Supports deterministic bilingual
/// Chinese keywords mapping directly onto the exact same AST/token representation.
fn keyword_or_ident(word: &str) -> TokenKind {
    match word {
        "fun" | "函数" => TokenKind::KwFun,
        "const" | "常量" => TokenKind::KwConst,
        "module" | "模块" => TokenKind::KwModule,
        "import" | "导入" => TokenKind::KwImport,
        "struct" | "结构" => TokenKind::KwStruct,
        "enum" | "枚举" => TokenKind::KwEnum,
        "interface" | "接口" => TokenKind::KwInterface,
        "impl" | "实现" => TokenKind::KwImpl,
        "match" | "匹配" => TokenKind::KwMatch,
        "let" | "令" => TokenKind::KwLet,
        "return" | "返回" => TokenKind::KwReturn,
        "if" | "如果" => TokenKind::KwIf,
        "else" | "否则" => TokenKind::KwElse,
        "while" | "循环" => TokenKind::KwWhile,
        "for" | "遍历" => TokenKind::KwFor,
        "in" | "在" => TokenKind::KwIn,
        "break" | "跳出" => TokenKind::KwBreak,
        "continue" | "继续" => TokenKind::KwContinue,
        "true" | "真" => TokenKind::KwTrue,
        "false" | "假" => TokenKind::KwFalse,
        "公开" => TokenKind::Ident("pub".to_string()),
        "私有" => TokenKind::Ident("priv".to_string()),
        "loop" => TokenKind::KwReserved("loop"),
        _ => TokenKind::Ident(word.to_string()),
    }
}

/// Human-readable token description for diagnostics.
pub fn describe(kind: Option<&TokenKind>) -> String {
    match kind {
        None | Some(TokenKind::Eof) => "end of file".to_string(),
        Some(TokenKind::Newline) => "end of line".to_string(),
        Some(TokenKind::Ident(name)) => format!("`{name}`"),
        Some(TokenKind::Int { value, .. }) => format!("`{value}`"),
        Some(TokenKind::Float(value)) => format!("`{value}`"),
        Some(TokenKind::Str(_)) => "a string literal".to_string(),
        Some(TokenKind::FStr(_)) => "a format string literal".to_string(),
        Some(TokenKind::KwReserved(word)) => format!("reserved word `{word}`"),
        Some(other) => format!("`{}`", punctuation_spelling(other)),
    }
}

fn punctuation_spelling(kind: &TokenKind) -> &'static str {
    match kind {
        TokenKind::LParen => "(",
        TokenKind::RParen => ")",
        TokenKind::LBrace => "{",
        TokenKind::RBrace => "}",
        TokenKind::LBracket => "[",
        TokenKind::RBracket => "]",
        TokenKind::Comma => ",",
        TokenKind::Semicolon => ";",
        TokenKind::Colon => ":",
        TokenKind::ColonColon => "::",
        TokenKind::Dot => ".",
        TokenKind::FatArrow => "=>",
        TokenKind::Arrow => "->",
        TokenKind::DotDot => "..",
        TokenKind::Plus => "+",
        TokenKind::Minus => "-",
        TokenKind::Star => "*",
        TokenKind::Slash => "/",
        TokenKind::Percent => "%",
        TokenKind::Lt => "<",
        TokenKind::Le => "<=",
        TokenKind::Gt => ">",
        TokenKind::Ge => ">=",
        TokenKind::EqEq => "==",
        TokenKind::BangEq => "!=",
        TokenKind::Bang => "!",
        TokenKind::AndAnd => "&&",
        TokenKind::OrOr => "||",
        TokenKind::Amp => "&",
        TokenKind::Pipe => "|",
        TokenKind::Caret => "^",
        TokenKind::Shl => "<<",
        TokenKind::Tilde => "~",
        TokenKind::Question => "?",
        TokenKind::At => "@",
        TokenKind::Eq => "=",
        TokenKind::PlusEq => "+=",
        TokenKind::MinusEq => "-=",
        TokenKind::StarEq => "*=",
        TokenKind::SlashEq => "/=",
        TokenKind::PercentEq => "%=",
        TokenKind::AmpEq => "&=",
        TokenKind::PipeEq => "|=",
        TokenKind::CaretEq => "^=",
        TokenKind::ShlEq => "<<=",
        TokenKind::KwFun => "fun",
        TokenKind::KwConst => "const",
        TokenKind::KwModule => "module",
        TokenKind::KwImport => "import",
        TokenKind::KwStruct => "struct",
        TokenKind::KwEnum => "enum",
        TokenKind::KwInterface => "interface",
        TokenKind::KwImpl => "impl",
        TokenKind::KwMatch => "match",
        TokenKind::KwLet => "let",
        TokenKind::KwReturn => "return",
        TokenKind::KwIf => "if",
        TokenKind::KwElse => "else",
        TokenKind::KwWhile => "while",
        TokenKind::KwFor => "for",
        TokenKind::KwIn => "in",
        TokenKind::KwBreak => "break",
        TokenKind::KwContinue => "continue",
        TokenKind::KwTrue => "true",
        TokenKind::KwFalse => "false",
        _ => "token",
    }
}

#[cfg(test)]
mod bilingual_zh_tests {
    use super::*;

    #[test]
    fn bilingual_chinese_keywords_and_identifiers_match_english_tokens() {
        let sid = SourceId::new(0);
        let zh = "公开 函数 计算和(甲: Int, 乙: Int) -> Int {\n    令 结果 = 甲 + 乙\n    如果 结果 > 10 {\n        返回 结果\n    } 否则 {\n        返回 0\n    }\n}\n";
        let en = "pub fun sum_it(a: Int, b: Int) -> Int {\n    let res = a + b\n    if res > 10 {\n        return res\n    } else {\n        return 0\n    }\n}\n";
        let tz = lex(sid, zh).expect("chinese qi source should lex cleanly");
        let te = lex(sid, en).expect("english qi source should lex cleanly");
        assert_eq!(tz.len(), te.len());
        assert_eq!(tz[0].kind, TokenKind::Ident("pub".to_string()));
        assert_eq!(tz[1].kind, TokenKind::KwFun);
        assert_eq!(tz[2].kind, TokenKind::Ident("计算和".to_string()));
        assert_eq!(tz[16].kind, TokenKind::KwLet);
        assert_eq!(tz[17].kind, TokenKind::Ident("结果".to_string()));
        // Verify full-width punctuation is deterministically rejected (never merged into ident)
        let bad = lex(sid, "令 甲，乙 = 1");
        assert!(bad.is_err(), "full-width comma must fail lexing cleanly");
    }
}
