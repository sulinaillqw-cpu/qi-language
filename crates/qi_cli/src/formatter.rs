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
            | TokenKind::KwConst
            | TokenKind::KwModule
            | TokenKind::KwImport
            | TokenKind::KwStruct
            | TokenKind::KwEnum
            | TokenKind::KwInterface
            | TokenKind::KwImpl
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
    )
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

fn compute_generic_angle_indices(
    tokens: &[Token],
) -> (std::collections::HashSet<usize>, std::collections::HashSet<usize>) {
    use std::collections::HashSet;
    // Build index list of non-newline, non-EOF tokens into `tokens`.
    let code: Vec<usize> = (0..tokens.len())
        .filter(|&i| !matches!(tokens[i].kind, TokenKind::Newline | TokenKind::Eof))
        .collect();
    let mut opens = HashSet::new();
    let mut closes = HashSet::new();

    for pos in 1..code.len() {
        let lt_idx = code[pos];
        if tokens[lt_idx].kind != TokenKind::Lt {
            continue;
        }
        let prev_idx = code[pos - 1];
        if !matches!(tokens[prev_idx].kind, TokenKind::Ident(_)) {
            continue;
        }
        let prev_prev_kind = pos.checked_sub(2).map(|p| &tokens[code[p]].kind);
        let is_decl_generic = matches!(
            prev_prev_kind,
            Some(TokenKind::KwFun | TokenKind::KwStruct | TokenKind::KwEnum)
        );
        let is_type_pos = is_decl_generic
            || matches!(
                prev_prev_kind,
                Some(TokenKind::Colon | TokenKind::Arrow | TokenKind::Lt)
            )
            || (prev_prev_kind == Some(&TokenKind::Comma) && opens.contains(&prev_idx));

        // First token inside `<...>` must start a type (`Ident` or `fun`).
        let Some(&first_inner_idx) = code.get(pos + 1) else {
            continue;
        };
        if !matches!(tokens[first_inner_idx].kind, TokenKind::Ident(_) | TokenKind::KwFun) {
            continue;
        }

        // Scan forward for matching `>` across valid type-argument tokens.
        let mut depth = 1usize;
        let mut paren_depth = 0usize;
        let mut saw_comma_at_top = false;
        let mut match_pos: Option<usize> = None;
        let mut cur = pos + 1;
        while cur < code.len() {
            let ti = code[cur];
            let tk = &tokens[ti].kind;
            match tk {
                TokenKind::Lt => {
                    depth += 1;
                }
                TokenKind::Gt => {
                    // Reject shift-right `>>` when closing the outermost depth=1 unless a nested `<` was opened.
                    if depth == 1 {
                        if let Some(&next_ti) = code.get(cur + 1) {
                            if matches!(tokens[next_ti].kind, TokenKind::Gt | TokenKind::Ge)
                                && tokens[ti].span.end() == tokens[next_ti].span.start()
                            {
                                // Contiguous `>>` or `>>=` while only 1 `<` is open -> shift operator, not generic!
                                break;
                            }
                        }
                        if paren_depth == 0 {
                            match_pos = Some(cur);
                        }
                        break;
                    }
                    depth -= 1;
                }
                TokenKind::LParen => {
                    // `(` inside type arguments is only valid for `fun(...) -> ...`.
                    let prev_in = &tokens[code[cur - 1]].kind;
                    if !matches!(prev_in, TokenKind::KwFun) && paren_depth == 0 {
                        break;
                    }
                    paren_depth += 1;
                }
                TokenKind::RParen => {
                    if paren_depth == 0 {
                        break;
                    }
                    paren_depth -= 1;
                }
                TokenKind::Comma => {
                    if depth == 1 && paren_depth == 0 {
                        saw_comma_at_top = true;
                    }
                }
                TokenKind::Ident(_)
                | TokenKind::KwFun
                | TokenKind::Dot
                | TokenKind::Colon
                | TokenKind::Arrow => {}
                _ => {
                    // Any expression operator/literal/keyword (`+`, `-`, `&&`, `10`, etc.) rejects generic!
                    break;
                }
            }
            cur += 1;
        }

        let Some(gt_pos) = match_pos else {
            continue;
        };
        let gt_idx = code[gt_pos];
        let after_kind = code.get(gt_pos + 1).map(|&i| &tokens[i].kind);

        let valid_after = if is_decl_generic {
            matches!(
                after_kind,
                Some(TokenKind::LParen | TokenKind::LBrace)
            )
        } else if is_type_pos {
            matches!(
                after_kind,
                None | Some(
                    TokenKind::LParen
                        | TokenKind::RParen
                        | TokenKind::LBrace
                        | TokenKind::RBrace
                        | TokenKind::RBracket
                        | TokenKind::Comma
                        | TokenKind::Eq
                        | TokenKind::ColonColon
                        | TokenKind::Gt
                        | TokenKind::Arrow
                        | TokenKind::Question
                        | TokenKind::KwLet
                        | TokenKind::KwFun
                        | TokenKind::KwReturn
                        | TokenKind::KwIf
                        | TokenKind::KwMatch
                        | TokenKind::KwWhile
                        | TokenKind::KwFor
                        | TokenKind::Ident(_)
                )
            )
        } else {
            // Expression position: e.g. `List<Int>()`, `Option<Int>::None`, `id<t>(x)`, `Result<Int, String>::Ok(1)`.
            // Disallow `if A < B {` (`{` after `>`), and disallow `take(a < b, c > (d))` (spaced `<` with comma before `(`).
            let tight_lt = tokens[prev_idx].span.end() == tokens[lt_idx].span.start();
            match after_kind {
                Some(TokenKind::ColonColon) => true,
                Some(TokenKind::LParen) => tight_lt || !saw_comma_at_top,
                Some(TokenKind::Gt | TokenKind::Comma | TokenKind::RParen | TokenKind::RBracket) => {
                    // Only inside an already-opened outer generic (e.g. `Result<Option<Int>, String>`).
                    tight_lt
                        && matches!(
                            prev_prev_kind,
                            Some(TokenKind::Lt | TokenKind::Comma | TokenKind::Colon | TokenKind::Arrow)
                        )
                }
                _ => false,
            }
        };

        if valid_after {
            opens.insert(lt_idx);
            closes.insert(gt_idx);
        }
    }

    (opens, closes)
}

fn format_line_tokens(
    text: &str,
    tokens: &[Token],
    line_indices: &[usize],
    gen_opens: &std::collections::HashSet<usize>,
    gen_closes: &std::collections::HashSet<usize>,
) -> String {
    let mut out = String::new();

    for i in 0..line_indices.len() {
        let curr_idx = line_indices[i];
        let curr = &tokens[curr_idx];
        let curr_slice = &text[curr.span.start() as usize..curr.span.end() as usize];
        if i == 0 {
            out.push_str(curr_slice);
            continue;
        }
        let prev_idx = line_indices[i - 1];
        let prev = &tokens[prev_idx];
        let prev_prev = if i >= 2 {
            Some(&tokens[line_indices[i - 2]].kind)
        } else {
            None
        };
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
            out.push_str(curr_slice);
            continue;
        }

        let mut need_space = true;

        if gen_opens.contains(&curr_idx)
            || gen_closes.contains(&curr_idx)
            || gen_opens.contains(&prev_idx)
        {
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
                | TokenKind::At
                | TokenKind::Bang
                | TokenKind::Tilde
        ) {
            need_space = false;
        } else if prev.kind == TokenKind::Minus && is_unary_minus_context(prev_prev) {
            need_space = false;
        } else if prev.kind == TokenKind::LBrace && curr.kind == TokenKind::RBrace {
            need_space = false;
        } else if matches!(curr.kind, TokenKind::LParen | TokenKind::LBracket) {
            // Keep calls/indexing tight (`foo(x)`, `arr[0]`, `fun(x: Int)`, `id<Int>(x)`),
            // and keep binary operators & keywords spaced (`if (x)`, `x > (a + b)`, `a >> (b)`).
            if prev.kind == TokenKind::KwFun || gen_closes.contains(&prev_idx) {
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
                need_space = true;
            } else {
                need_space = false;
            }
        } else if gen_closes.contains(&prev_idx) {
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

/// Collapses runs of consecutive `Newline` tokens to a single `Newline` sentinel so
/// blank-line normalization passes lexical equivalence while still guaranteeing that
/// statement-separating line breaks can never be dropped or merged.
fn normalize_tokens_for_verify<'a>(text: &'a str, tokens: &[Token]) -> Vec<(TokenKind, &'a str)> {
    let mut out = Vec::with_capacity(tokens.len());
    let mut prev_was_nl = false;
    for tok in tokens {
        if tok.kind == TokenKind::Newline {
            if !prev_was_nl {
                out.push((TokenKind::Newline, "\n"));
                prev_was_nl = true;
            }
        } else {
            prev_was_nl = false;
            let slice = &text[tok.span.start() as usize..tok.span.end() as usize];
            out.push((tok.kind.clone(), slice));
        }
    }
    out
}

pub(crate) fn format_text(text: &str) -> Result<String, CliError> {
    let tokens = lex(SourceId::new(0), text).map_err(|error| CliError::Diagnostics {
        rendered: format!("{}: {}", error.code, error.message),
    })?;
    let (gen_opens, gen_closes) = compute_generic_angle_indices(&tokens);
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
        let line_indices: Vec<usize> = (first..token_index)
            .filter(|&i| !matches!(tokens[i].kind, TokenKind::Newline | TokenKind::Eof))
            .collect();
        let closing = line_indices
            .iter()
            .take_while(|&&i| matches!(tokens[i].kind, TokenKind::RBrace | TokenKind::RBracket))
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
            if line_indices.is_empty() {
                // Pure comment line: keep exact comment text & trailing spaces/line ending.
                output.push_str(content);
            } else {
                let first_start = tokens[*line_indices.first().unwrap()].span.start() as usize;
                let last_end = tokens[*line_indices.last().unwrap()].span.end() as usize;
                if first_start >= offset && last_end <= end {
                    let formatted_core =
                        format_line_tokens(text, &tokens, &line_indices, &gen_opens, &gen_closes);
                    output.push_str(&formatted_core);
                    // Preserve inline comment, trailing spaces (contract tested by toolchain_cli), and EOL.
                    output.push_str(&text[last_end..end]);
                } else {
                    // Fallback for multi-line string literals spanning this line.
                    output.push_str(content);
                }
            }
        }
        for &i in &line_indices {
            match tokens[i].kind {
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
    let before_norm = normalize_tokens_for_verify(text, &tokens);
    let after_norm = normalize_tokens_for_verify(&output, &formatted_tokens);
    if before_norm != after_norm {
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
