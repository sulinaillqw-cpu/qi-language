//! Token-aware canonical Qi formatter.
//!
//! Normalizes indentation, inter-token spacing (`a + b`, `f(a, b)`, `x: Int`,
//! `fun foo(a: Int) -> Int { ... }`), and excessive blank lines while strictly
//! preserving every token spelling, string literal, comment, and trailing
//! line-ending contract. Verifies exact lexical token identity before returning.

use std::fs;
use std::path::Path;

use lyi_diagnostics::SourceId;
use qi_frontend::lexer::{lex, Token, TokenKind};

use crate::{project, CliError};

pub(crate) fn format_file(path: &Path, check: bool) -> Result<String, CliError> {
    let original = fs::read_to_string(path).map_err(|error| {
        CliError::InvalidProject(format!("cannot read `{}`: {error}", path.display()))
    })?;
    let formatted = format_text(&original)?;
    if format_text(&formatted)? != formatted {
        return Err(CliError::InvalidProject(format!(
            "formatter is not idempotent for `{}`",
            path.display()
        )));
    }
    let changed = original != formatted;
    if check && changed {
        return Err(CliError::Diagnostics {
            rendered: format!("format changes required:\n{}", path.display()),
        });
    }
    if changed {
        fs::write(path, &formatted).map_err(|error| {
            CliError::InvalidProject(format!("cannot write `{}`: {error}", path.display()))
        })?;
    }
    Ok(format!(
        "format {}: {} file(s)",
        if check { "ok" } else { "complete" },
        usize::from(changed)
    ))
}

fn is_keyword(kind: &TokenKind) -> bool {
    matches!(
        kind,
        TokenKind::KwFun
            | TokenKind::KwModule
            | TokenKind::KwImport
            | TokenKind::KwStruct
            | TokenKind::KwEnum
            | TokenKind::KwMatch
            | TokenKind::KwLet
            | TokenKind::KwReturn
            | TokenKind::KwIf
            | TokenKind::KwElse
            | TokenKind::KwWhile
            | TokenKind::KwFor
            | TokenKind::KwIn
            | TokenKind::KwBreak
            | TokenKind::KwContinue
            | TokenKind::KwTrue
            | TokenKind::KwFalse
    ) || matches!(kind, TokenKind::Ident(s) if matches!(s.as_str(), "pub" | "priv" | "as"))
}

fn is_spaced_binary_or_assign(kind: &TokenKind) -> bool {
    matches!(
        kind,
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
            | TokenKind::Arrow
            | TokenKind::FatArrow
            | TokenKind::Plus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::EqEq
            | TokenKind::BangEq
            | TokenKind::Le
            | TokenKind::Ge
            | TokenKind::AndAnd
            | TokenKind::OrOr
            | TokenKind::Amp
            | TokenKind::Pipe
            | TokenKind::Caret
            | TokenKind::Shl
    )
}

fn is_unary_minus_context(prev_prev: Option<&TokenKind>) -> bool {
    match prev_prev {
        None => true,
        Some(k) => matches!(
            k,
            TokenKind::LParen
                | TokenKind::LBracket
                | TokenKind::LBrace
                | TokenKind::Comma
                | TokenKind::Colon
                | TokenKind::DotDot
                | TokenKind::Minus
                | TokenKind::Lt
                | TokenKind::Gt
                | TokenKind::Bang
                | TokenKind::Tilde
                | TokenKind::KwReturn
                | TokenKind::KwIf
                | TokenKind::KwWhile
                | TokenKind::KwMatch
                | TokenKind::KwIn
        ) || is_spaced_binary_or_assign(k),
    }
}

fn looks_like_generic_open(
    prev_prev: Option<&TokenKind>,
    prev: &Token,
    curr: &Token,
    next: Option<&Token>,
) -> bool {
    if curr.kind != TokenKind::Lt {
        return false;
    }
    let TokenKind::Ident(name) = &prev.kind else {
        return false;
    };
    if matches!(
        prev_prev,
        Some(TokenKind::KwFun | TokenKind::KwStruct | TokenKind::KwEnum)
    ) {
        return true;
    }
    if name.starts_with(|c: char| c.is_ascii_uppercase()) {
        return true;
    }
    // Generic function call like `id<Int>(1)` written tightly without space before `<`.
    if prev.span.end() == curr.span.start() {
        if let Some(n) = next {
            if matches!(&n.kind, TokenKind::Ident(s) if s.starts_with(|c: char| c.is_ascii_uppercase()))
                || matches!(n.kind, TokenKind::KwFun)
            {
                return true;
            }
        }
    }
    false
}

fn format_line_tokens(text: &str, line_tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut angle_depth = 0usize;

    for i in 0..line_tokens.len() {
        let curr = &line_tokens[i];
        let curr_slice = &text[curr.span.start() as usize..curr.span.end() as usize];
        if i == 0 {
            out.push_str(curr_slice);
            continue;
        }
        let prev = &line_tokens[i - 1];
        let prev_prev = if i >= 2 {
            Some(&line_tokens[i - 2].kind)
        } else {
            None
        };
        let next = line_tokens.get(i + 1);
        let gap = &text[prev.span.end() as usize..curr.span.start() as usize];

        // Preserve any non-whitespace gap (defensive guard; Qi only has line comments).
        if !gap.bytes().all(|b| b == b' ' || b == b'\t') {
            out.push_str(gap);
            out.push_str(curr_slice);
            continue;
        }

        // Preserve contiguous `>>` / `>>=` and nested generic `>>`.
        if prev.kind == TokenKind::Gt
            && matches!(curr.kind, TokenKind::Gt | TokenKind::Ge)
            && prev.span.end() == curr.span.start()
        {
            if angle_depth > 0 && curr.kind == TokenKind::Gt {
                angle_depth = angle_depth.saturating_sub(1);
            }
            out.push_str(curr_slice);
            continue;
        }

        let is_gen_open = looks_like_generic_open(prev_prev, prev, curr, next);
        let mut need_space = true;

        if is_gen_open {
            angle_depth += 1;
            need_space = false;
        } else if angle_depth > 0 && curr.kind == TokenKind::Gt {
            angle_depth = angle_depth.saturating_sub(1);
            need_space = false;
        } else if prev.kind == TokenKind::Lt && angle_depth > 0 {
            need_space = false;
        } else if matches!(
            curr.kind,
            TokenKind::Comma
                | TokenKind::RParen
                | TokenKind::RBracket
                | TokenKind::Dot
                | TokenKind::ColonColon
                | TokenKind::DotDot
                | TokenKind::Question
                | TokenKind::Colon
        ) {
            need_space = false;
        } else if matches!(
            prev.kind,
            TokenKind::LParen
                | TokenKind::LBracket
                | TokenKind::Dot
                | TokenKind::ColonColon
                | TokenKind::DotDot
                | TokenKind::Bang
                | TokenKind::Tilde
        ) {
            need_space = false;
        } else if prev.kind == TokenKind::Minus && is_unary_minus_context(prev_prev) {
            need_space = false;
        } else if prev.kind == TokenKind::LBrace && curr.kind == TokenKind::RBrace {
            need_space = false;
        } else if matches!(curr.kind, TokenKind::LParen | TokenKind::LBracket) {
            // Keep calls/indexing tight (`foo(x)`, `arr[0]`, `fun(x: Int)`) and keywords spaced (`if (x)`).
            if prev.kind == TokenKind::KwFun {
                need_space = false;
            } else if is_keyword(&prev.kind)
                || is_spaced_binary_or_assign(&prev.kind)
                || matches!(
                    prev.kind,
                    TokenKind::Comma
                        | TokenKind::Colon
                        | TokenKind::LBrace
                        | TokenKind::Minus
                        | TokenKind::Lt
                        | TokenKind::Gt
                )
            {
                need_space = prev.kind != TokenKind::Gt
                    || prev.span.end() != curr.span.start();
            } else {
                need_space = false;
            }
        } else if prev.kind == TokenKind::Gt && prev.span.end() == curr.span.start() {
            // Keep tight closing generic `>` before `(`, `::`, etc.
            if matches!(
                curr.kind,
                TokenKind::LParen | TokenKind::LBracket | TokenKind::ColonColon | TokenKind::Dot
            ) {
                need_space = false;
            }
        } else if curr.kind == TokenKind::LBrace
            && matches!(prev.kind, TokenKind::LBrace | TokenKind::LParen | TokenKind::LBracket)
        {
            need_space = false;
        }

        // Preserve `..base` struct update syntax tight when written after `,` or `(`.
        if prev.kind == TokenKind::DotDot {
            need_space = false;
        }
        // Keep `0..n` tight around `..`, except when `..` is struct update after `,`.
        if curr.kind == TokenKind::DotDot && prev.kind == TokenKind::Comma {
            need_space = true;
        }

        if need_space {
            out.push(' ');
        }
        out.push_str(curr_slice);
    }
    out
}

pub(crate) fn format_text(text: &str) -> Result<String, CliError> {
    let tokens = lex(SourceId::new(0), text).map_err(|error| CliError::Diagnostics {
        rendered: format!("{}: {}", error.code, error.message),
    })?;
    let mut output = String::with_capacity(text.len() + 64);
    let mut depth = 0usize;
    let mut offset = 0usize;
    let mut token_index = 0usize;
    let mut consecutive_blank_lines = 0usize;

    for line in text.split_inclusive('\n') {
        let end = offset + line.len();
        let first = token_index;
        while token_index < tokens.len() && (tokens[token_index].span.start() as usize) < end {
            token_index += 1;
        }
        let line_tokens: Vec<Token> = tokens[first..token_index]
            .iter()
            .filter(|t| !matches!(t.kind, TokenKind::Newline | TokenKind::Eof))
            .cloned()
            .collect();
        let closing = line_tokens
            .iter()
            .take_while(|token| matches!(token.kind, TokenKind::RBrace | TokenKind::RBracket))
            .count();
        let indentation = depth.saturating_sub(closing);
        let content = line.trim_start_matches([' ', '\t']);

        if content.trim_matches(['\r', '\n']).is_empty() {
            consecutive_blank_lines += 1;
            if consecutive_blank_lines <= 2 {
                output.push_str(content);
            }
        } else {
            consecutive_blank_lines = 0;
            output.push_str(&"    ".repeat(indentation));
            if line_tokens.is_empty() {
                // Pure comment line: keep exact comment text & trailing spaces/line ending.
                output.push_str(content);
            } else {
                let first_start = line_tokens.first().unwrap().span.start() as usize;
                let last_end = line_tokens.last().unwrap().span.end() as usize;
                if first_start >= offset && last_end <= end {
                    let formatted_core = format_line_tokens(text, &line_tokens);
                    output.push_str(&formatted_core);
                    // Preserve inline comment, trailing spaces (contract tested by toolchain_cli), and EOL.
                    output.push_str(&text[last_end..end]);
                } else {
                    // Fallback for multi-line string literals spanning this line.
                    output.push_str(content);
                }
            }
        }
        for token in &line_tokens {
            match token.kind {
                TokenKind::LBrace | TokenKind::LBracket => depth += 1,
                TokenKind::RBrace | TokenKind::RBracket => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
        offset = end;
    }

    let formatted_tokens =
        lex(SourceId::new(0), &output).map_err(|error| CliError::Diagnostics {
            rendered: format!(
                "formatter output failed lexical verification: {}",
                error.message
            ),
        })?;
    let equal = tokens.len() == formatted_tokens.len()
        && tokens.iter().zip(&formatted_tokens).all(|(before, after)| {
            before.kind == after.kind
                && text[before.span.start() as usize..before.span.end() as usize]
                    == output[after.span.start() as usize..after.span.end() as usize]
        });
    if !equal {
        return Err(CliError::InvalidProject(
            "formatter refused a token-changing transformation".into(),
        ));
    }
    Ok(output)
}

pub(crate) fn format_project(check: bool) -> Result<String, CliError> {
    let root =
        fs::canonicalize(".").map_err(|error| CliError::InvalidProject(error.to_string()))?;
    let package = project::load(&root)?;
    let mut paths = package.own_paths;
    if root.join("tests").is_dir() {
        paths.extend(project::source_paths(&root, &root.join("tests"))?);
    }
    let mut changes = Vec::new();
    // Complete all lexical and idempotence checks before writing any source.
    for path in paths {
        let original = fs::read_to_string(&path)
            .map_err(|error| CliError::InvalidProject(error.to_string()))?;
        let formatted = format_text(&original)?;
        if format_text(&formatted)? != formatted {
            return Err(CliError::InvalidProject(format!(
                "formatter is not idempotent for `{}`",
                path.display()
            )));
        }
        if original != formatted {
            changes.push((path, original, formatted));
        }
    }
    if check && !changes.is_empty() {
        return Err(CliError::Diagnostics {
            rendered: format!(
                "format changes required:\n{}",
                changes
                    .iter()
                    .map(|(path, _, _)| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        });
    }
    for (path, original, formatted) in &changes {
        if fs::read_to_string(path).map_err(|error| CliError::InvalidProject(error.to_string()))?
            != *original
        {
            return Err(CliError::InvalidProject(format!(
                "`{}` changed during formatting",
                path.display()
            )));
        }
        fs::write(path, formatted).map_err(|error| {
            CliError::InvalidProject(format!("cannot write `{}`: {error}", path.display()))
        })?;
    }
    Ok(format!(
        "format {}: {} file(s)",
        if check { "ok" } else { "complete" },
        changes.len()
    ))
}
