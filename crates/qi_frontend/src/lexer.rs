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

/// Token kinds produced for qi v0.3.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenKind {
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
    /// String literal with escapes resolved.
    Str(String),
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
    /// `,`
    Comma,
    /// `:`
    Colon,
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
    /// `=`
    Eq,
    /// `fun`
    KwFun,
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
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut index = 0usize;

    // Scan loop: whitespace and comments fall through, everything else is
    // matched longest-first so `==` wins over `=` and `->` wins over `-`.
    while index < bytes.len() {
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
                    index += 1;
                }
            }
            b'(' => push(&mut tokens, TokenKind::LParen, source_id, start, &mut index, 1),
            b')' => push(&mut tokens, TokenKind::RParen, source_id, start, &mut index, 1),
            b'{' => push(&mut tokens, TokenKind::LBrace, source_id, start, &mut index, 1),
            b'}' => push(&mut tokens, TokenKind::RBrace, source_id, start, &mut index, 1),
            b',' => push(&mut tokens, TokenKind::Comma, source_id, start, &mut index, 1),
            b':' => push(&mut tokens, TokenKind::Colon, source_id, start, &mut index, 1),
            b'.' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'.' {
                    push(&mut tokens, TokenKind::DotDot, source_id, start, &mut index, 2);
                } else {
                    return Err(LexError {
                        code: "QI3001",
                        message: "unexpected `.`; qi has no floats (did you mean `..`?)".into(),
                        span: Span::new(source_id, start as u32, (start + 1) as u32),
                    });
                }
            }
            b'+' => push(&mut tokens, TokenKind::Plus, source_id, start, &mut index, 1),
            b'*' => push(&mut tokens, TokenKind::Star, source_id, start, &mut index, 1),
            b'-' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'>' {
                    push(&mut tokens, TokenKind::Arrow, source_id, start, &mut index, 2);
                } else {
                    push(&mut tokens, TokenKind::Minus, source_id, start, &mut index, 1);
                }
            }
            b'/' => push(&mut tokens, TokenKind::Slash, source_id, start, &mut index, 1),
            b'<' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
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
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(&mut tokens, TokenKind::EqEq, source_id, start, &mut index, 2);
                } else {
                    push(&mut tokens, TokenKind::Eq, source_id, start, &mut index, 1);
                }
            }
            b'!' => {
                if index + 1 < bytes.len() && bytes[index + 1] == b'=' {
                    push(&mut tokens, TokenKind::BangEq, source_id, start, &mut index, 2);
                } else {
                    return Err(LexError {
                        code: "QI3001",
                        message: "unexpected character `!`; only `!=` is valid in qi".into(),
                        span: Span::new(source_id, start as u32, (start + 1) as u32),
                    });
                }
            }
            b'"' => {
                let (token, next_index) = lex_string(source_id, text, start)?;
                index = next_index;
                tokens.push(token);
            }
            b'0'..=b'9' => {
                let mut value: u64 = 0;
                while index < bytes.len() && bytes[index].is_ascii_digit() {
                    // Keep the magnitude in u64 so the single legal overflow
                    // value `i64::MIN`'s magnitude survives for the parser.
                    value = match value
                        .checked_mul(10)
                        .and_then(|shifted| shifted.checked_add((bytes[index] - b'0') as u64))
                    {
                        Some(next) => next,
                        None => {
                            return Err(LexError {
                                code: "QI3001",
                                message: "integer literal is too large for qi Int".into(),
                                span: Span::new(source_id, start as u32, index as u32),
                            });
                        }
                    };
                    index += 1;
                }
                let overflow_min = value == (i64::MAX as u64) + 1;
                tokens.push(Token {
                    kind: TokenKind::Int {
                        value,
                        overflow_min,
                    },
                    span: Span::new(source_id, start as u32, index as u32),
                });
            }
            _ if is_ident_start(byte) => {
                while index < bytes.len() && is_ident_continue(bytes[index]) {
                    index += 1;
                }
                let word = &text[start..index];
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
fn lex_string(source_id: SourceId, text: &str, open: usize) -> Result<(Token, usize), LexError> {
    let bytes = text.as_bytes();
    let mut value = String::new();
    let mut index = open + 1;

    while index < bytes.len() {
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
                let resolved = match bytes.get(index) {
                    Some(b'"') => '"',
                    Some(b'\\') => '\\',
                    Some(b'n') => '\n',
                    Some(b't') => '\t',
                    _ => {
                        return Err(LexError {
                            code: "QI3001",
                            message: "unknown string escape; qi supports \\\" \\\\ \\n \\t".into(),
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

fn is_ident_start(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphabetic()
}

fn is_ident_continue(byte: u8) -> bool {
    byte == b'_' || byte.is_ascii_alphanumeric()
}

/// Splits reserved words from plain identifiers. Reserved loop keywords get a
/// dedicated token so the parser can point at qi's roadmap in its error.
fn keyword_or_ident(word: &str) -> TokenKind {
    match word {
        "fun" => TokenKind::KwFun,
        "let" => TokenKind::KwLet,
        "return" => TokenKind::KwReturn,
        "if" => TokenKind::KwIf,
        "else" => TokenKind::KwElse,
        "while" => TokenKind::KwWhile,
        "for" => TokenKind::KwFor,
        "in" => TokenKind::KwIn,
        "break" => TokenKind::KwBreak,
        "continue" => TokenKind::KwContinue,
        "true" => TokenKind::KwTrue,
        "false" => TokenKind::KwFalse,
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
        Some(TokenKind::Str(_)) => "a string literal".to_string(),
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
        TokenKind::Comma => ",",
        TokenKind::Colon => ":",
        TokenKind::Arrow => "->",
        TokenKind::DotDot => "..",
        TokenKind::Plus => "+",
        TokenKind::Minus => "-",
        TokenKind::Star => "*",
        TokenKind::Slash => "/",
        TokenKind::Lt => "<",
        TokenKind::Le => "<=",
        TokenKind::Gt => ">",
        TokenKind::Ge => ">=",
        TokenKind::EqEq => "==",
        TokenKind::BangEq => "!=",
        TokenKind::Eq => "=",
        TokenKind::KwFun => "fun",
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
