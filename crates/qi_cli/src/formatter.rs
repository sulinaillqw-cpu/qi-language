//! Conservative indentation formatter. Token and comment text stay intact.

use std::fs;
use std::path::Path;

use lyi_diagnostics::SourceId;
use qi_frontend::lexer::{lex, TokenKind};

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

pub(crate) fn format_text(text: &str) -> Result<String, CliError> {
    let tokens = lex(SourceId::new(0), text).map_err(|error| CliError::Diagnostics {
        rendered: format!("{}: {}", error.code, error.message),
    })?;
    let mut output = String::with_capacity(text.len());
    let mut depth = 0usize;
    let mut offset = 0usize;
    let mut token_index = 0usize;
    for line in text.split_inclusive('\n') {
        let end = offset + line.len();
        let first = token_index;
        while token_index < tokens.len() && (tokens[token_index].span.start() as usize) < end {
            token_index += 1;
        }
        let line_tokens = &tokens[first..token_index];
        let closing = line_tokens
            .iter()
            .take_while(|token| matches!(token.kind, TokenKind::RBrace | TokenKind::RBracket))
            .count();
        let indentation = depth.saturating_sub(closing);
        let content = line.trim_start_matches([' ', '\t']);
        if content.trim_matches(['\r', '\n']).is_empty() {
            output.push_str(content);
        } else {
            output.push_str(&"    ".repeat(indentation));
            output.push_str(content);
        }
        for token in line_tokens {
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
