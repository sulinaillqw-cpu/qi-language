//! AI-Native developer & coding-agent workflows for Qi:
//! - `qi spec --ai [--json] [--module NAME]`: ultra-compact machine reference (`llms.txt`)
//! - Self-healing diagnostic fix extraction (`fixes` in `qi check --json`)
//! - `qi fix [FILE.qi] [--dry-run] [--json]`: automated import/typo/syntax repair + formatting
//! - `qi mcp`: zero-unsafe, zero-cold-start native Stdio JSON-RPC 2.0 MCP server for coding agents

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use lyi_diagnostics::{Diagnostic, LabelStyle, SourceMap};
use qi_frontend::{analyze_with_dce, lexer, parser, DcePolicy, QiSourceFile};
use qi_host_sdk::{
    governance::{format_host_error_json, format_invocation_success_json},
    services::ServiceLimits,
    OperationLimits, Program, StdAttachmentMode,
};
use serde_json::{json, Value};

use crate::commands::ProfileObserver;
use crate::CliError;

pub(crate) const LLMS_TXT: &str = include_str!("../../../llms.txt");

pub(crate) const KNOWN_STD_MODULES: &[&str] = &[
    "bytes", "codec", "datetime", "decimal", "hash", "jin_abi", "json", "jwt", "list", "math",
    "net", "pattern", "set", "text",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SuggestedEdit {
    pub(crate) kind: &'static str,
    pub(crate) title: String,
    pub(crate) path: String,
    pub(crate) start_byte: usize,
    pub(crate) end_byte: usize,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) replacement: String,
}

impl SuggestedEdit {
    pub(crate) fn to_json(&self) -> Value {
        json!({
            "kind": self.kind,
            "title": self.title,
            "path": self.path,
            "start_byte": self.start_byte,
            "end_byte": self.end_byte,
            "line": self.line,
            "column": self.column,
            "replacement": self.replacement,
        })
    }
}

/// Extracts machine-applicable, unambiguous fixes from compiler diagnostics.
pub(crate) fn suggested_edits_for_diagnostic(
    map: &SourceMap,
    diagnostic: &Diagnostic,
) -> Vec<SuggestedEdit> {
    let mut edits = Vec::new();
    let label = diagnostic
        .labels()
        .iter()
        .find(|l| l.style() == LabelStyle::Primary)
        .or_else(|| diagnostic.labels().first());
    let Some(label) = label else {
        return edits;
    };
    let span = label.span();
    let Some(source) = map.source(span.source_id()) else {
        return edits;
    };
    let pos = map.span_start(span);
    let line = pos.map(|p| p.line).unwrap_or(1);
    let column = pos.map(|p| p.column).unwrap_or(1);
    let path = source.name().to_owned();
    let text = source.text();
    let start_byte = span.start() as usize;
    let end_byte = span.end() as usize;
    let msg = diagnostic.message();

    // 1. Spelling correction (`did you mean \`candidate\``)
    if let Some(after) = msg.split("did you mean `").nth(1) {
        if let Some(candidate) = after.split('`').next() {
            if !candidate.is_empty() && start_byte < end_byte && end_byte <= text.len() {
                let current = &text[start_byte..end_byte];
                // Preserve module prefix if qualified (e.g., `hash.sha255` -> `hash.sha256`).
                let replacement = if let Some((prefix, _)) = current.rsplit_once('.') {
                    if candidate.contains('.') {
                        candidate.to_owned()
                    } else {
                        format!("{prefix}.{candidate}")
                    }
                } else {
                    candidate.to_owned()
                };
                if replacement != current {
                    edits.push(SuggestedEdit {
                        kind: "typo_fix",
                        title: format!("Replace `{current}` with `{replacement}`"),
                        path: path.clone(),
                        start_byte,
                        end_byte,
                        line,
                        column,
                        replacement,
                    });
                }
            }
        }
    }

    // 2. Missing embedded `qi_std.*` import
    if let Some(mod_name) = extract_missing_std_module(msg, text) {
        let import_line = format!("import qi_std.{mod_name} as {mod_name}\n");
        if !has_active_std_import(text, mod_name) {
            let ins = import_insert_byte_offset(text);
            let ins_line = text[..ins].bytes().filter(|&b| b == b'\n').count() + 1;
            edits.push(SuggestedEdit {
                kind: "auto_import",
                title: format!("Add `import qi_std.{mod_name} as {mod_name}`"),
                path,
                start_byte: ins,
                end_byte: ins,
                line: ins_line,
                column: 1,
                replacement: import_line,
            });
        }
    }

    edits
}

/// Returns true iff `source` actually declares a `fun main(...)` function (ignoring comments/strings).
pub(crate) fn has_main_function(source: &str) -> bool {
    let Ok(tokens) = lexer::lex(lyi_diagnostics::SourceId::new(0), source) else {
        return false;
    };
    let code: Vec<&qi_frontend::lexer::TokenKind> = tokens
        .iter()
        .map(|t| &t.kind)
        .filter(|k| !matches!(k, qi_frontend::lexer::TokenKind::Newline | qi_frontend::lexer::TokenKind::Eof))
        .collect();
    for win in code.windows(3) {
        if matches!(win[0], qi_frontend::lexer::TokenKind::KwFun)
            && matches!(win[1], qi_frontend::lexer::TokenKind::Ident(name) if name == "main")
            && matches!(win[2], qi_frontend::lexer::TokenKind::LParen)
        {
            return true;
        }
    }
    false
}

fn has_active_std_import(text: &str, mod_name: &str) -> bool {
    let exact_std = format!("import qi_std.{mod_name} as {mod_name}");
    let exact_plain = format!("import {mod_name}");
    for line in text.lines() {
        let code = line.split("//").next().unwrap_or("").trim();
        if code == exact_std || code == exact_plain {
            return true;
        }
    }
    false
}

fn uses_module_qualifier(text: &str, mod_name: &str) -> bool {
    let Ok(tokens) = lexer::lex(lyi_diagnostics::SourceId::new(0), text) else {
        return text.contains(&format!("{mod_name}."));
    };
    for win in tokens.windows(2) {
        if matches!(&win[0].kind, qi_frontend::lexer::TokenKind::Ident(s) if s == mod_name)
            && matches!(win[1].kind, qi_frontend::lexer::TokenKind::Dot)
        {
            return true;
        }
    }
    false
}
fn extract_missing_std_module(message: &str, source: &str) -> Option<&'static str> {
    let qualified_patterns = [
        "namespace member `",
        "unknown module `",
        "module `",
        "unknown function `",
        "unknown type `",
    ];
    for pat in qualified_patterns {
        if let Some(rest) = message.split(pat).nth(1) {
            if let Some(raw) = rest.split('`').next() {
                let head = raw.split('.').next().unwrap_or(raw);
                if let Some(&known) = KNOWN_STD_MODULES.iter().find(|&&m| m == head) {
                    if raw.contains('.') || uses_module_qualifier(source, known) {
                        return Some(known);
                    }
                }
            }
        }
    }
    if let Some(rest) = message.split("unknown variable `").nth(1) {
        if let Some(raw) = rest.split('`').next() {
            if let Some(&known) = KNOWN_STD_MODULES.iter().find(|&&m| m == raw) {
                if uses_module_qualifier(source, known) {
                    return Some(known);
                }
            }
        }
    }
    None
}

fn import_insert_byte_offset(text: &str) -> usize {
    let mut running = 0usize;
    let mut insert_at = 0usize;
    let mut seen_header = false;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        running += line.len();
        if trimmed.starts_with("module ") || trimmed.starts_with("import ") {
            seen_header = true;
            insert_at = running;
        } else if trimmed.is_empty() || (!seen_header && trimmed.starts_with("//")) {
            continue;
        } else {
            break;
        }
    }
    debug_assert!(text.is_char_boundary(insert_at));
    insert_at
}

fn looks_like_fn_declaration_rest(rest: &str) -> bool {
    let mut chars = rest.trim_start().chars().peekable();
    let Some(&first) = chars.peek() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    while let Some(&c) = chars.peek() {
        if c.is_ascii_alphanumeric() || c == '_' {
            chars.next();
        } else {
            break;
        }
    }
    while let Some(&c) = chars.peek() {
        if c == ' ' || c == '\t' {
            chars.next();
        } else {
            break;
        }
    }
    matches!(chars.peek(), Some('(' | '<'))
}

/// Finds the byte offset of the first `//` comment outside string literals on a single line.
fn find_line_comment_start(line: &str) -> Option<usize> {
    let bytes = line.as_bytes();
    let mut i = 0usize;
    let mut in_str = false;
    let mut esc = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            in_str = true;
        } else if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Repairs common AI-hallucinated syntax patterns outside strings/comments:
/// - `fn name(` -> `fun name(` at declaration start (never rewrites variables named `fn`)
/// - trailing `;` at end of code portion (preserving URLs in strings and inline `//` comments)
fn repair_common_ai_syntax(source: &str) -> (String, Vec<Value>) {
    let mut out = String::with_capacity(source.len());
    let mut fixes = Vec::new();
    for (idx, line) in source.split_inclusive('\n').enumerate() {
        let line_no = idx + 1;
        let (body, nl) = if let Some(b) = line.strip_suffix("\r\n") {
            (b, "\r\n")
        } else if let Some(b) = line.strip_suffix('\n') {
            (b, "\n")
        } else {
            (line, "")
        };
        let mut working = body.to_owned();

        // Replace leading `fn <ident>(` / `pub fn <ident>(` / `priv fn <ident>(` with `fun`
        let trimmed_start = working.trim_start();
        let indent_len = working.len() - trimmed_start.len();
        if let Some(rest) = trimmed_start.strip_prefix("fn ") {
            if looks_like_fn_declaration_rest(rest) {
                working = format!("{}fun {}", &working[..indent_len], rest);
                fixes.push(json!({
                    "kind": "syntax_fix",
                    "line": line_no,
                    "title": "Replace `fn` with Qi keyword `fun`",
                }));
            }
        } else if let Some(rest) = trimmed_start.strip_prefix("pub fn ") {
            if looks_like_fn_declaration_rest(rest) {
                working = format!("{}pub fun {}", &working[..indent_len], rest);
                fixes.push(json!({
                    "kind": "syntax_fix",
                    "line": line_no,
                    "title": "Replace `pub fn` with `pub fun`",
                }));
            }
        } else if let Some(rest) = trimmed_start.strip_prefix("priv fn ") {
            if looks_like_fn_declaration_rest(rest) {
                working = format!("{}priv fun {}", &working[..indent_len], rest);
                fixes.push(json!({
                    "kind": "syntax_fix",
                    "line": line_no,
                    "title": "Replace `priv fn` with `priv fun`",
                }));
            }
        }

        // Strip trailing `;` at end of code before any `//` comment (handles `"https://..."` safely).
        let (code_part, comment_part) = match find_line_comment_start(&working) {
            Some(pos) => (&working[..pos], &working[pos..]),
            None => (working.as_str(), ""),
        };
        let trimmed_code = code_part.trim_end();
        if let Some(without_semi) = trimmed_code.strip_suffix(';') {
            let ws_before_comment = &code_part[trimmed_code.len()..];
            working = format!("{without_semi}{ws_before_comment}{comment_part}");
            fixes.push(json!({
                "kind": "syntax_fix",
                "line": line_no,
                "title": "Remove unsupported trailing semicolon `;`",
            }));
        }

        out.push_str(&working);
        out.push_str(nl);
    }
    (out, fixes)
}

fn apply_edits_to_text(text: &str, edits: &[SuggestedEdit]) -> (String, Vec<Value>) {
    let mut sorted: Vec<&SuggestedEdit> = edits.iter().collect();
    // Deduplicate identical byte ranges/replacements
    sorted.sort_by(|a, b| {
        b.start_byte
            .cmp(&a.start_byte)
            .then_with(|| b.end_byte.cmp(&a.end_byte))
            .then_with(|| a.replacement.cmp(&b.replacement))
    });
    let mut applied = Vec::new();
    let mut result = text.to_owned();
    let mut last_start = usize::MAX;
    let mut seen_imports = BTreeSet::new();

    for edit in sorted {
        if edit.kind == "auto_import" && !seen_imports.insert(edit.replacement.clone()) {
            continue;
        }
        if edit.end_byte > result.len()
            || edit.start_byte > edit.end_byte
            || !result.is_char_boundary(edit.start_byte)
            || !result.is_char_boundary(edit.end_byte)
        {
            continue;
        }
        // Reject overlapping edits (allow multiple zero-width inserts at the same offset).
        if edit.end_byte > last_start && !(edit.start_byte == edit.end_byte && edit.end_byte == last_start) {
            continue;
        }
        result.replace_range(edit.start_byte..edit.end_byte, &edit.replacement);
        last_start = edit.start_byte;
        applied.push(edit.to_json());
    }
    (result, applied)
}

/// Self-heals one standalone Qi source string in memory (syntax repairs + auto-imports +
/// unique typo fixes + canonical formatting) and returns the healed source + audit report.
/// When `allow_library` is true (e.g. MCP rule-library mode), files without `fun main()` are
/// checked with a synthetic entry stub just like `qi_host_sdk::Program::compile_with_std`.
pub(crate) fn self_heal_source(name: &str, original: &str, allow_library: bool) -> Value {
    let mut current = original.to_owned();
    let mut all_applied: Vec<Value> = Vec::new();

    let load_for_check = |src: &str| {
        let mut loaded = crate::load_standalone_source(name, src.to_owned());
        if allow_library && !has_main_function(src) {
            let entry_file = QiSourceFile {
                name: "src/__qi_mcp_entry.qi".to_owned(),
                text: "fun main() {}\n".to_owned(),
            };
            let id = loaded
                .map
                .add_source(entry_file.name.clone(), entry_file.text.clone());
            loaded.sources.push(crate::LoadedSource {
                file: entry_file,
                source_id: id,
            });
        }
        loaded
    };

    // Pass 0: repair common AI syntax hallucinations ONLY if initial lex/parse fails (QI3xxx)
    let initial_loaded = load_for_check(&current);
    let init_files: Vec<_> = initial_loaded.sources.iter().map(|s| s.file.clone()).collect();
    let init_ids: Vec<_> = initial_loaded.sources.iter().map(|s| s.source_id).collect();
    if let Err(diags) = analyze_with_dce(&init_files, &init_ids, DcePolicy::PruneQiStd) {
        let has_lex_or_parse_error = diags.iter().any(|d| d.code().starts_with("QI3"));
        if has_lex_or_parse_error {
            let (repaired, syntax_fixes) = repair_common_ai_syntax(&current);
            if !syntax_fixes.is_empty() {
                current = repaired;
                all_applied.extend(syntax_fixes);
            }
        }
    }

    // Passes 1..=4: iterative compiler-driven auto-import and typo repair
    for _ in 0..4 {
        let loaded = load_for_check(&current);
        let files: Vec<_> = loaded.sources.iter().map(|s| s.file.clone()).collect();
        let ids: Vec<_> = loaded.sources.iter().map(|s| s.source_id).collect();
        match analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd) {
            Ok(_) => break,
            Err(diags) => {
                let mut edits = Vec::new();
                for d in &diags {
                    for e in suggested_edits_for_diagnostic(&loaded.map, d) {
                        if e.path == name {
                            edits.push(e);
                        }
                    }
                }
                if edits.is_empty() {
                    break;
                }
                let (next, applied) = apply_edits_to_text(&current, &edits);
                if applied.is_empty() || next == current {
                    break;
                }
                current = next;
                all_applied.extend(applied);
            }
        }
    }

    // Canonical format if lexically valid
    let mut formatted_changed = false;
    if let Ok(formatted) = crate::formatter::format_text(&current) {
        if formatted != current {
            current = formatted;
            formatted_changed = true;
        }
    }

    // Final check
    let final_loaded = load_for_check(&current);
    let final_files: Vec<_> = final_loaded.sources.iter().map(|s| s.file.clone()).collect();
    let final_ids: Vec<_> = final_loaded.sources.iter().map(|s| s.source_id).collect();
    match analyze_with_dce(&final_files, &final_ids, DcePolicy::PruneQiStd) {
        Ok((_, fn_count)) => json!({
            "ok": true,
            "changed": current != original,
            "formatted": formatted_changed,
            "edits_applied": all_applied,
            "function_count": fn_count,
            "fixed_source": current,
            "diagnostics": [],
        }),
        Err(diags) => {
            let items: Vec<Value> = diags
                .iter()
                .map(|d| diagnostic_entry_json(&final_loaded.map, d))
                .collect();
            json!({
                "ok": false,
                "changed": current != original,
                "formatted": formatted_changed,
                "edits_applied": all_applied,
                "fixed_source": current,
                "diagnostics": items,
            })
        }
    }
}

pub(crate) fn diagnostic_entry_json(map: &SourceMap, diagnostic: &Diagnostic) -> Value {
    let labels: Vec<_> = diagnostic
        .labels()
        .iter()
        .map(|label| {
            let span = label.span();
            let position = map.span_start(span);
            json!({
                "path": map.source(span.source_id()).map(|source| source.name()),
                "start_byte": span.start(),
                "end_byte": span.end(),
                "line": position.map(|position| position.line),
                "column": position.map(|position| position.column),
                "message": label.message(),
                "style": format!("{:?}", label.style()).to_lowercase(),
            })
        })
        .collect();
    let fixes: Vec<Value> = suggested_edits_for_diagnostic(map, diagnostic)
        .into_iter()
        .map(|e| e.to_json())
        .collect();
    json!({
        "severity": diagnostic.severity().as_str(),
        "code": diagnostic.code(),
        "message": diagnostic.message(),
        "labels": labels,
        "notes": diagnostic.notes(),
        "fixes": fixes,
    })
}

/// `qi spec --ai [--json] [--module NAME]`
pub(crate) fn spec_command(args: &[String]) -> Result<String, CliError> {
    let mut as_json = false;
    let mut module_filter: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--ai" => {
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            "--module" => {
                let name = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`qi spec --module` requires a module name".into())
                })?;
                module_filter = Some(name.clone());
                i += 2;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown option `{other}` for `qi spec`; try `qi spec --ai [--json] [--module NAME]`"
                )));
            }
        }
    }

    let text = filter_llms_txt(module_filter.as_deref());
    if as_json {
        Ok(json!({
            "spec_format_version": 1,
            "language": "Qi",
            "version": env!("CARGO_PKG_VERSION"),
            "latest_artifact_format": lyi_build::LATEST_ARTIFACT_FORMAT_VERSION,
            "stdlib_modules": KNOWN_STD_MODULES,
            "module_filter": module_filter,
            "llms_txt": text,
        })
        .to_string())
    } else {
        Ok(text)
    }
}

fn filter_llms_txt(module: Option<&str>) -> String {
    let Some(module) = module else {
        return LLMS_TXT.to_owned();
    };
    let needle = format!("`qi_std.{module}`");
    let mut lines = Vec::new();
    for line in LLMS_TXT.lines() {
        if line.starts_with('#') || line.contains(&needle) || line.starts_with("- **") {
            lines.push(line);
        }
    }
    if lines.is_empty() {
        LLMS_TXT.to_owned()
    } else {
        lines.join("\n") + "\n"
    }
}

/// `qi fix [FILE.qi] [--dry-run] [--json]`
pub(crate) fn fix_command(args: &[String]) -> Result<String, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut dry_run = false;
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--dry-run" => dry_run = true,
            "--json" => as_json = true,
            other if !other.starts_with('-') => {
                if file.is_some() {
                    return Err(CliError::Usage(
                        "`qi fix` accepts at most one `.qi` file path".into(),
                    ));
                }
                file = Some(PathBuf::from(other));
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown option `{other}` for `qi fix`; use `qi fix [FILE.qi] [--dry-run] [--json]`"
                )));
            }
        }
    }

    let target = match file {
        Some(p) => p,
        None => {
            let main_qi = PathBuf::from("src/main.qi");
            if main_qi.is_file() {
                main_qi
            } else {
                return Err(CliError::Usage(
                    "`qi fix` requires a `.qi` file path or a project with `src/main.qi`".into(),
                ));
            }
        }
    };
    let original = fs::read_to_string(&target).map_err(|e| {
        CliError::InvalidProject(format!("cannot read `{}`: {e}", target.display()))
    })?;
    let name = target.to_string_lossy().replace('\\', "/");
    let report = self_heal_source(&name, &original, false);
    let fixed_source = report["fixed_source"].as_str().unwrap_or(&original);
    let changed = report["changed"].as_bool().unwrap_or(false);
    let ok = report["ok"].as_bool().unwrap_or(false);

    if !dry_run && changed {
        fs::write(&target, fixed_source).map_err(|e| {
            CliError::InvalidProject(format!("cannot write `{}`: {e}", target.display()))
        })?;
    }

    if as_json {
        let mut out = report;
        out["path"] = json!(target.to_string_lossy());
        out["dry_run"] = json!(dry_run);
        if ok {
            Ok(out.to_string())
        } else {
            Err(CliError::Diagnostics {
                rendered: out.to_string(),
            })
        }
    } else {
        let count = report["edits_applied"]
            .as_array()
            .map(|a| a.len())
            .unwrap_or(0);
        let formatted = report["formatted"].as_bool().unwrap_or(false);
        let status = if ok { "ok" } else { "remaining errors" };
        let mode = if dry_run { "dry-run " } else { "" };
        let summary = format!(
            "qi fix ({mode}{status}): {} — {count} edit(s){}",
            target.display(),
            if formatted { ", formatted" } else { "" }
        );
        if ok {
            Ok(summary)
        } else {
            Err(CliError::Diagnostics { rendered: summary })
        }
    }
}

const MAX_MCP_LINE_BYTES: usize = 16 * 1024 * 1024;

fn read_bounded_mcp_line(reader: &mut impl BufRead, out: &mut String) -> Result<Option<usize>, CliError> {
    out.clear();
    let mut total = 0usize;
    loop {
        let buf = reader
            .fill_buf()
            .map_err(|e| CliError::InvalidProject(format!("qi mcp stdin read error: {e}")))?;
        if buf.is_empty() {
            return Ok(if total == 0 { None } else { Some(total) });
        }
        let nl_pos = buf.iter().position(|&b| b == b'\n');
        let take = nl_pos.map(|p| p + 1).unwrap_or(buf.len());
        if total + take > MAX_MCP_LINE_BYTES {
            // Drain rest of oversized line to keep stream aligned and reject cleanly.
            let mut consume_len = take;
            reader.consume(consume_len);
            if nl_pos.is_none() {
                loop {
                    let rest = reader.fill_buf().map_err(|e| {
                        CliError::InvalidProject(format!("qi mcp stdin read error: {e}"))
                    })?;
                    if rest.is_empty() {
                        break;
                    }
                    if let Some(p) = rest.iter().position(|&b| b == b'\n') {
                        reader.consume(p + 1);
                        break;
                    }
                    consume_len = rest.len();
                    reader.consume(consume_len);
                }
            }
            return Err(CliError::Usage("qi mcp request exceeds 16 MiB limit".into()));
        }
        let chunk = std::str::from_utf8(&buf[..take])
            .map_err(|e| CliError::Usage(format!("qi mcp invalid UTF-8 input: {e}")))?;
        out.push_str(chunk);
        total += take;
        reader.consume(take);
        if nl_pos.is_some() {
            return Ok(Some(total));
        }
    }
}

/// Native zero-unsafe Stdio JSON-RPC 2.0 MCP Server (`qi mcp`) for AI Coding Agents.
pub(crate) fn serve_mcp() -> Result<String, CliError> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = io::BufReader::new(stdin.lock());
    let mut writer = stdout.lock();
    // Tiny in-memory compiled program cache keyed by source text (max 16 entries) for µs hot re-runs.
    let mut program_cache: BTreeMap<String, Program> = BTreeMap::new();

    let mut line = String::new();
    loop {
        match read_bounded_mcp_line(&mut reader, &mut line) {
            Ok(None) => break,
            Ok(Some(_)) => {}
            Err(CliError::Usage(msg)) => {
                write_jsonrpc_line(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": {"code": -32600, "message": msg}
                    }),
                )?;
                continue;
            }
            Err(other) => return Err(other),
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                write_jsonrpc_line(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": {"code": -32700, "message": format!("parse error: {e}")}
                    }),
                )?;
                continue;
            }
        };
        let Some(req_obj) = req.as_object() else {
            write_jsonrpc_line(
                &mut writer,
                &json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": {"code": -32600, "message": "invalid JSON-RPC request: expected object"}
                }),
            )?;
            continue;
        };
        let id = req_obj.get("id").cloned();
        let Some(method) = req_obj.get("method").and_then(Value::as_str).filter(|m| !m.is_empty()) else {
            write_jsonrpc_line(
                &mut writer,
                &json!({
                    "jsonrpc": "2.0",
                    "id": id.unwrap_or(Value::Null),
                    "error": {"code": -32600, "message": "invalid JSON-RPC request: missing `method`"}
                }),
            )?;
            continue;
        };
        let params = req_obj.get("params").cloned().unwrap_or_else(|| json!({}));

        // Notifications have no `id` and expect no reply.
        if id.is_none() {
            continue;
        }
        let id = id.unwrap();
        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": {
                        "tools": {},
                        "resources": {}
                    },
                    "serverInfo": {
                        "name": "qi-mcp",
                        "version": env!("CARGO_PKG_VERSION")
                    }
                }
            }),
            "ping" => json!({"jsonrpc": "2.0", "id": id, "result": {}}),
            "resources/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "resources": [{
                        "uri": "qi://llms.txt",
                        "name": "Qi Language AI Reference Card",
                        "description": "Compact syntax, anti-hallucination rules, and qi_std signature index",
                        "mimeType": "text/markdown"
                    }]
                }
            }),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                if uri == "qi://llms.txt" {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": [{
                                "uri": "qi://llms.txt",
                                "mimeType": "text/markdown",
                                "text": LLMS_TXT
                            }]
                        }
                    })
                } else {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32602, "message": format!("unknown resource uri `{uri}`")}
                    })
                }
            }
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {"tools": mcp_tool_definitions()}
            }),
            "tools/call" => {
                let tool_name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let tool_args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let payload = dispatch_mcp_tool(tool_name, &tool_args, &mut program_cache);
                let is_err = payload.get("mcp_unknown_tool").is_some();
                if is_err {
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "error": {"code": -32601, "message": format!("unknown tool `{tool_name}`")}
                    })
                } else {
                    let tool_failed = payload.get("ok").and_then(Value::as_bool) == Some(false);
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": payload.to_string()
                            }],
                            "structuredContent": payload,
                            "isError": tool_failed
                        }
                    })
                }
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": {"code": -32601, "message": format!("method `{method}` not found")}
            }),
        };
        write_jsonrpc_line(&mut writer, &response)?;
    }
    Ok(String::new())
}

fn write_jsonrpc_line(writer: &mut impl Write, value: &Value) -> Result<(), CliError> {
    let encoded = serde_json::to_string(value)
        .map_err(|e| CliError::InvalidProject(format!("JSON encode error: {e}")))?;
    writer
        .write_all(encoded.as_bytes())
        .and_then(|_| writer.write_all(b"\n"))
        .and_then(|_| writer.flush())
        .map_err(|e| CliError::InvalidProject(format!("qi mcp stdout write error: {e}")))
}

fn mcp_tool_definitions() -> Value {
    json!([
        {
            "name": "qi_spec",
            "description": "Return the compact Qi language & qi_std AI reference card (llms.txt). Call first to avoid syntax/API hallucinations.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "module": {"type": "string", "description": "Optional qi_std module filter (e.g. jwt, hash, json, decimal, net)"}
                }
            }
        },
        {
            "name": "qi_check",
            "description": "Compile and typecheck Qi source code in memory (with embedded qi_std), returning structured diagnostics and machine-applicable auto-fix edits.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "Qi source code"}
                },
                "required": ["source"]
            }
        },
        {
            "name": "qi_fix_and_format",
            "description": "Self-heal Qi source (auto-import missing qi_std modules, fix typos & common syntax mistakes, format canonically) and re-check.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "Qi source code to repair and format"}
                },
                "required": ["source"]
            }
        },
        {
            "name": "qi_run",
            "description": "Execute Qi code in a deterministic, zero-unsafe bounded sandbox (in-memory cached for microsecond re-runs).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string"},
                    "function": {"type": "string", "default": "main"},
                    "args": {"type": "array", "default": []},
                    "max_instructions": {"type": "integer", "default": 500000},
                    "timeout_ms": {"type": "integer", "default": 1000},
                    "profile": {"type": "boolean", "default": false}
                },
                "required": ["source"]
            }
        },
        {
            "name": "qi_bench",
            "description": "Micro-benchmark a Qi function across JSON argument rows, returning deterministic instruction count and P50/P95 latency in microseconds.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string"},
                    "function": {"type": "string"},
                    "dataset": {"type": "array", "items": {"type": "array"}},
                    "iterations": {"type": "integer", "default": 10}
                },
                "required": ["source", "function", "dataset"]
            }
        },
        {
            "name": "qi_shadow_diff",
            "description": "Compile baseline and candidate Qi rules in memory and run shadow dual-run diff over test inputs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "baseline_source": {"type": "string"},
                    "candidate_source": {"type": "string"},
                    "function": {"type": "string"},
                    "inputs": {"type": "array", "items": {"type": "array"}}
                },
                "required": ["baseline_source", "candidate_source", "function", "inputs"]
            }
        },
        {
            "name": "qi_audit",
            "description": "One-command security & reliability audit: compiles Qi policy/code, replays golden cases with latency/instruction telemetry, and runs deterministic adversarial boundary fuzzing.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "source": {"type": "string", "description": "Qi source code to audit"},
                    "function": {"type": "string", "description": "Optional target function name (auto-detected if omitted)"},
                    "dataset": {
                        "type": "array",
                        "description": "Optional inline golden cases [{id?, function?, args, expected?}]",
                        "items": {"type": "object"}
                    },
                    "fuzz_iters": {"type": "integer", "default": 40},
                    "max_instructions": {"type": "integer", "default": 500000},
                    "timeout_ms": {"type": "integer", "default": 1000}
                },
                "required": ["source"]
            }
        }
    ])
}

fn mcp_source_files(source: &str) -> Vec<QiSourceFile> {
    let mut files = vec![QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    }];
    if !has_main_function(source) {
        files.push(QiSourceFile {
            name: "src/__qi_mcp_entry.qi".to_owned(),
            text: "fun main() {}\n".to_owned(),
        });
    }
    files
}

fn compile_cached<'a>(
    cache: &'a mut BTreeMap<String, Program>,
    source: &str,
) -> Result<&'a Program, Value> {
    if !cache.contains_key(source) {
        let files = mcp_source_files(source);
        let program = Program::compile_with_std(&files, StdAttachmentMode::Auto).map_err(|err| {
            let mut val = format_host_error_json(&err, None);
            val["error"] = Value::String(err.describe(None));
            val
        })?;
        if cache.len() >= 16 {
            cache.clear();
        }
        cache.insert(source.to_owned(), program);
    }
    Ok(cache.get(source).expect("just inserted"))
}

fn mcp_limits(args: &Value) -> OperationLimits {
    let mut limits = OperationLimits::default();
    let max_ins = args
        .get("max_instructions")
        .and_then(Value::as_u64)
        .unwrap_or(500_000)
        .clamp(1_000, 5_000_000);
    let timeout_ms = args
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(1_000)
        .clamp(10, 5_000);
    limits.execution.execution.max_instructions = max_ins;
    limits.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(timeout_ms));
    limits
}

fn extract_declared_functions(source: &str) -> Vec<Value> {
    let Ok(tokens) = lexer::lex(lyi_diagnostics::SourceId::new(0), source) else {
        return Vec::new();
    };
    let Ok(unit) = parser::parse(lyi_diagnostics::SourceId::new(0), "mcp.qi", &tokens) else {
        return Vec::new();
    };
    unit.functions
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "arity": f.params.len(),
                "private": f.is_private,
            })
        })
        .collect()
}

fn dispatch_mcp_tool(
    name: &str,
    args: &Value,
    cache: &mut BTreeMap<String, Program>,
) -> Value {
    match name {
        "qi_spec" => {
            let module = args.get("module").and_then(Value::as_str);
            json!({
                "ok": true,
                "version": env!("CARGO_PKG_VERSION"),
                "latest_artifact_format": lyi_build::LATEST_ARTIFACT_FORMAT_VERSION,
                "spec": filter_llms_txt(module),
            })
        }
        "qi_check" => {
            let Some(source) = args.get("source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing required `source`"});
            };
            let mut loaded = crate::load_standalone_source("mcp.qi", source.to_owned());
            if !has_main_function(source) {
                let entry_file = QiSourceFile {
                    name: "src/__qi_mcp_entry.qi".to_owned(),
                    text: "fun main() {}\n".to_owned(),
                };
                let id = loaded
                    .map
                    .add_source(entry_file.name.clone(), entry_file.text.clone());
                loaded.sources.push(crate::LoadedSource {
                    file: entry_file,
                    source_id: id,
                });
            }
            let files: Vec<_> = loaded.sources.iter().map(|s| s.file.clone()).collect();
            let ids: Vec<_> = loaded.sources.iter().map(|s| s.source_id).collect();
            let functions = extract_declared_functions(source);
            match analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd) {
                Ok((_, fn_count)) => json!({
                    "ok": true,
                    "function_count": fn_count,
                    "functions": functions,
                    "diagnostics": [],
                }),
                Err(diags) => {
                    let items: Vec<Value> = diags
                        .iter()
                        .map(|d| diagnostic_entry_json(&loaded.map, d))
                        .collect();
                    json!({
                        "ok": false,
                        "functions": functions,
                        "diagnostics": items,
                    })
                }
            }
        }
        "qi_fix_and_format" => {
            let Some(source) = args.get("source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing required `source`"});
            };
            self_heal_source("mcp.qi", source, true)
        }
        "qi_run" => {
            let Some(source) = args.get("source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing required `source`"});
            };
            let func = args
                .get("function")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("main");
            let args_bytes = args
                .get("args")
                .map(|v| serde_json::to_vec(v).unwrap_or_else(|_| b"[]".to_vec()))
                .unwrap_or_else(|| b"[]".to_vec());
            let with_profile = args
                .get("profile")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let limits = mcp_limits(args);
            let program = match compile_cached(cache, source) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let bound = match program.bind_any(func) {
                Ok(b) => b,
                Err(err) => {
                    let mut val = format_host_error_json(&err, None);
                    val["error"] = Value::String(err.describe(None));
                    return val;
                }
            };
            if with_profile {
                let fn_names = program.function_names();
                let mut obs = ProfileObserver::new(fn_names.len());
                match program.invoke_json_bytes_with_observer(
                    &bound,
                    &args_bytes,
                    &limits,
                    &ServiceLimits::default(),
                    &mut obs,
                ) {
                    Ok(inv) => {
                        let total_ins = obs
                            .total_observed()
                            .max(inv.usage.execution.map(|e| e.instructions).unwrap_or(0));
                        let mut val = format_invocation_success_json(&inv);
                        val["instructions"] = json!(total_ins);
                        val["latency_us"] = json!(inv.timings.total_us);
                        val["profile"] = Value::Array(obs.functions_json(&fn_names, total_ins));
                        val
                    }
                    Err(err) => {
                        let total_ins = obs
                            .total_observed()
                            .max(err.usage.execution.map(|e| e.instructions).unwrap_or(0));
                        let mut val = format_host_error_json(&err, None);
                        val["error"] = Value::String(err.describe(None));
                        val["instructions"] = json!(total_ins);
                        val["profile"] = Value::Array(obs.functions_json(&fn_names, total_ins));
                        val
                    }
                }
            } else {
                match program.invoke_json_bytes(&bound, &args_bytes, &limits, &ServiceLimits::default()) {
                    Ok(inv) => {
                        let mut val = format_invocation_success_json(&inv);
                        val["instructions"] =
                            json!(inv.usage.execution.map(|e| e.instructions).unwrap_or(0));
                        val["latency_us"] = json!(inv.timings.total_us);
                        val
                    }
                    Err(err) => {
                        let mut val = format_host_error_json(&err, None);
                        val["error"] = Value::String(err.describe(None));
                        val
                    }
                }
            }
        }
        "qi_bench" => {
            let Some(source) = args.get("source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing required `source`"});
            };
            let Some(func) = args.get("function").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing required `function`"});
            };
            let Some(dataset) = args.get("dataset").and_then(Value::as_array) else {
                return json!({"ok": false, "error": "missing required `dataset` array"});
            };
            let iters = args
                .get("iterations")
                .and_then(Value::as_u64)
                .unwrap_or(10)
                .clamp(1, 100) as usize;
            let program = match compile_cached(cache, source) {
                Ok(p) => p,
                Err(e) => return e,
            };
            let bound = match program.bind_any(func) {
                Ok(b) => b,
                Err(err) => {
                    let mut val = format_host_error_json(&err, None);
                    val["error"] = Value::String(err.describe(None));
                    return val;
                }
            };
            let mut cases_out = Vec::new();
            let mut total_ins = 0u64;
            for (idx, row) in dataset.iter().enumerate() {
                let row_bytes = serde_json::to_vec(row).unwrap_or_else(|_| b"[]".to_vec());
                let mut lats = Vec::with_capacity(iters);
                let mut ins = 0u64;
                for _ in 0..iters {
                    let limits = mcp_limits(args);
                    match program.invoke_json_bytes(&bound, &row_bytes, &limits, &ServiceLimits::default()) {
                        Ok(inv) => {
                            ins = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
                            lats.push(inv.timings.total_us);
                        }
                        Err(err) => {
                            let mut val = format_host_error_json(&err, None);
                            val["error"] = Value::String(err.describe(None));
                            val["case_index"] = json!(idx);
                            return val;
                        }
                    }
                }
                lats.sort_unstable();
                let p50 = lats[lats.len() / 2];
                let p95 = lats[((lats.len() * 95) / 100).min(lats.len() - 1)];
                total_ins = total_ins.saturating_add(ins);
                cases_out.push(json!({
                    "case_index": idx,
                    "instructions": ins,
                    "p50_us": p50,
                    "p95_us": p95,
                }));
            }
            json!({
                "ok": true,
                "function": func,
                "iterations": iters,
                "total_instructions": total_ins,
                "cases": cases_out,
            })
        }
        "qi_shadow_diff" => {
            let Some(base_src) = args.get("baseline_source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing `baseline_source`"});
            };
            let Some(cand_src) = args.get("candidate_source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing `candidate_source`"});
            };
            let Some(func) = args.get("function").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing `function`"});
            };
            let Some(inputs) = args.get("inputs").and_then(Value::as_array) else {
                return json!({"ok": false, "error": "missing `inputs` array"});
            };
            let base_files = mcp_source_files(base_src);
            let base_prog = match Program::compile_with_std(&base_files, StdAttachmentMode::Auto) {
                Ok(p) => p,
                Err(err) => return json!({"ok": false, "stage": "baseline_compile", "error": err.describe(None)}),
            };
            let cand_files = mcp_source_files(cand_src);
            let cand_prog = match Program::compile_with_std(&cand_files, StdAttachmentMode::Auto) {
                Ok(p) => p,
                Err(err) => return json!({"ok": false, "stage": "candidate_compile", "error": err.describe(None)}),
            };
            let base_fn = match base_prog.bind_any(func) {
                Ok(b) => b,
                Err(err) => return json!({"ok": false, "stage": "baseline_bind", "error": err.describe(None)}),
            };
            let cand_fn = match cand_prog.bind_any(func) {
                Ok(b) => b,
                Err(err) => return json!({"ok": false, "stage": "candidate_bind", "error": err.describe(None)}),
            };
            let mut matched = 0usize;
            let mut diverged = 0usize;
            let mut cases = Vec::new();
            for (idx, input) in inputs.iter().enumerate() {
                let row_bytes = serde_json::to_vec(input).unwrap_or_else(|_| b"[]".to_vec());
                let lim1 = mcp_limits(args);
                let lim2 = mcp_limits(args);
                let b_res = base_prog.invoke_json_bytes(&base_fn, &row_bytes, &lim1, &ServiceLimits::default());
                let c_res = cand_prog.invoke_json_bytes(&cand_fn, &row_bytes, &lim2, &ServiceLimits::default());
                let (b_json, b_ins) = match b_res {
                    Ok(inv) => (
                        format_invocation_success_json(&inv),
                        inv.usage.execution.map(|e| e.instructions).unwrap_or(0),
                    ),
                    Err(err) => (
                        json!({"ok": false, "error": err.describe(None)}),
                        err.usage.execution.map(|e| e.instructions).unwrap_or(0),
                    ),
                };
                let (c_json, c_ins) = match c_res {
                    Ok(inv) => (
                        format_invocation_success_json(&inv),
                        inv.usage.execution.map(|e| e.instructions).unwrap_or(0),
                    ),
                    Err(err) => (
                        json!({"ok": false, "error": err.describe(None)}),
                        err.usage.execution.map(|e| e.instructions).unwrap_or(0),
                    ),
                };
                let b_ok = b_json.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let c_ok = c_json.get("ok").and_then(Value::as_bool).unwrap_or(false);
                let same = if b_ok && c_ok {
                    b_json.get("value") == c_json.get("value")
                } else if !b_ok && !c_ok {
                    b_json.get("error") == c_json.get("error")
                } else {
                    false
                };
                if same {
                    matched += 1;
                } else {
                    diverged += 1;
                }
                cases.push(json!({
                    "case_index": idx,
                    "matched": same,
                    "baseline_ok": b_ok,
                    "candidate_ok": c_ok,
                    "baseline_value": b_json.get("value"),
                    "candidate_value": c_json.get("value"),
                    "baseline_error": b_json.get("error"),
                    "candidate_error": c_json.get("error"),
                    "baseline_instructions": b_ins,
                    "candidate_instructions": c_ins,
                    "instruction_delta": (c_ins as i64) - (b_ins as i64),
                }));
            }
            json!({
                "ok": true,
                "total": inputs.len(),
                "matched": matched,
                "diverged": diverged,
                "cases": cases,
            })
        }
        "qi_audit" => {
            let Some(source) = args.get("source").and_then(Value::as_str) else {
                return json!({"ok": false, "error": "missing required `source`"});
            };
            let func_opt = args
                .get("function")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty());
            let dataset_rows: Vec<Value> = args
                .get("dataset")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let fuzz_iters = args
                .get("fuzz_iters")
                .and_then(Value::as_u64)
                .unwrap_or(40)
                .clamp(0, 500) as usize;
            let max_ins = args
                .get("max_instructions")
                .and_then(Value::as_u64)
                .unwrap_or(500_000)
                .clamp(1_000, 5_000_000);
            let timeout_ms = args
                .get("timeout_ms")
                .and_then(Value::as_u64)
                .unwrap_or(1_000)
                .clamp(10, 5_000);
            run_audit_in_memory("mcp.qi", source, func_opt, &dataset_rows, fuzz_iters, max_ins, timeout_ms)
        }
        _ => json!({"mcp_unknown_tool": true}),
    }
}

/// Runs unified static check + golden dataset replay + seeded adversarial fuzzing in memory.
pub(crate) fn run_audit_in_memory(
    source_name: &str,
    source: &str,
    function_override: Option<&str>,
    dataset_rows: &[Value],
    fuzz_iters: usize,
    max_instructions: u64,
    timeout_ms: u64,
) -> Value {
    let started = Instant::now();
    // 1. Static compile & type check
    let mut loaded = crate::load_standalone_source(source_name, source.to_owned());
    if !has_main_function(source) {
        let entry_file = QiSourceFile {
            name: "src/__qi_audit_entry.qi".to_owned(),
            text: "fun main() {}\n".to_owned(),
        };
        let id = loaded
            .map
            .add_source(entry_file.name.clone(), entry_file.text.clone());
        loaded.sources.push(crate::LoadedSource {
            file: entry_file,
            source_id: id,
        });
    }
    let files: Vec<_> = loaded.sources.iter().map(|s| s.file.clone()).collect();
    let ids: Vec<_> = loaded.sources.iter().map(|s| s.source_id).collect();
    let declared = extract_declared_functions(source);

    let (typed, fn_count) = match analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd) {
        Ok(ok) => ok,
        Err(diags) => {
            let items: Vec<Value> = diags
                .iter()
                .map(|d| diagnostic_entry_json(&loaded.map, d))
                .collect();
            return json!({
                "ok": false,
                "source": source_name,
                "static_check": {
                    "ok": false,
                    "diagnostics": items,
                },
                "replay": Value::Null,
                "fuzz": Value::Null,
                "elapsed_ms": (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            });
        }
    };

    let audit_sha = crate::cache::compute_key("audit", DcePolicy::PruneQiStd, &files);
    let program = match Program::from_typed_program(&typed, loaded.map, audit_sha) {
        Ok(p) => p,
        Err(err) => {
            return json!({
                "ok": false,
                "source": source_name,
                "static_check": {
                    "ok": false,
                    "error": err.describe(None),
                },
                "replay": Value::Null,
                "fuzz": Value::Null,
                "elapsed_ms": (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
            });
        }
    };

    // Determine default target function: explicit > dataset row > first non-main declared > main
    let inferred_fn = function_override
        .map(str::to_owned)
        .or_else(|| {
            dataset_rows
                .first()
                .and_then(|r| r.get("function"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| {
            declared
                .iter()
                .filter_map(|f| f.get("name").and_then(Value::as_str))
                .find(|&n| n != "main")
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "main".to_owned());

    // 2. Golden Dataset Replay (if rows provided)
    let mut replay_ok = true;
    let replay_json = if dataset_rows.is_empty() {
        json!({
            "skipped": true,
            "total": 0,
            "matched": 0,
            "changed": 0,
            "errors": 0,
        })
    } else {
        let mut matched = 0usize;
        let mut changed = 0usize;
        let mut errors = 0usize;
        let mut latencies_us: Vec<u64> = Vec::with_capacity(dataset_rows.len());
        let mut total_ins: u64 = 0;
        let mut max_ins: u64 = 0;
        let mut failures: Vec<Value> = Vec::new();

        for (idx, row) in dataset_rows.iter().enumerate() {
            let row_id = row
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("row-{idx}"));
            let fn_name = function_override
                .or_else(|| row.get("function").and_then(Value::as_str))
                .unwrap_or(inferred_fn.as_str());
            let row_args = row.get("args").cloned().unwrap_or_else(|| json!([]));
            let args_bytes = serde_json::to_vec(&row_args).unwrap_or_else(|_| b"[]".to_vec());

            let mut limits = OperationLimits::default();
            limits.execution.execution.max_instructions = max_instructions;
            limits.execution.execution.deadline =
                Some(Instant::now() + Duration::from_millis(timeout_ms));

            match program.bind_any(fn_name).and_then(|bound| {
                program.invoke_json_bytes(&bound, &args_bytes, &limits, &ServiceLimits::default())
            }) {
                Ok(inv) => {
                    let ins = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
                    total_ins = total_ins.saturating_add(ins);
                    max_ins = max_ins.max(ins);
                    latencies_us.push(inv.timings.total_us);
                    if let Some(expected) = row.get("expected") {
                        if &inv.value == expected {
                            matched += 1;
                        } else {
                            changed += 1;
                            if failures.len() < 8 {
                                failures.push(json!({
                                    "id": row_id,
                                    "function": fn_name,
                                    "expected": expected,
                                    "actual": inv.value,
                                }));
                            }
                        }
                    } else {
                        matched += 1;
                    }
                }
                Err(err) => {
                    errors += 1;
                    if failures.len() < 8 {
                        failures.push(json!({
                            "id": row_id,
                            "function": fn_name,
                            "error": err.describe(None),
                        }));
                    }
                }
            }
        }
        latencies_us.sort_unstable();
        let p50_us = if latencies_us.is_empty() {
            0
        } else {
            latencies_us[latencies_us.len() / 2]
        };
        let p95_us = if latencies_us.is_empty() {
            0
        } else {
            latencies_us[((latencies_us.len() * 95) / 100).min(latencies_us.len() - 1)]
        };
        replay_ok = changed == 0 && errors == 0;
        json!({
            "ok": replay_ok,
            "total": dataset_rows.len(),
            "matched": matched,
            "changed": changed,
            "errors": errors,
            "total_instructions": total_ins,
            "max_instructions": max_ins,
            "p50_us": p50_us,
            "p95_us": p95_us,
            "failures": failures,
        })
    };

    // 3. Seeded Adversarial & Boundary Fuzzing
    let (fuzz_ok, fuzz_json) = if fuzz_iters == 0 {
        (true, json!({"skipped": true, "iterations": 0}))
    } else {
        match crate::fuzz::run_fuzz_in_memory(
            &program,
            &inferred_fn,
            fuzz_iters,
            0x5149_A0D1_0001_0200,
            max_instructions,
            timeout_ms,
        ) {
            Ok(report) => {
                let ok = report.get("ok").and_then(Value::as_bool).unwrap_or(false);
                (ok, report)
            }
            Err(reason) => (true, json!({"skipped": true, "reason": reason})),
        }
    };

    let overall_ok = replay_ok && fuzz_ok;
    json!({
        "ok": overall_ok,
        "source": source_name,
        "sha256": program.sha256(),
        "target_function": inferred_fn,
        "static_check": {
            "ok": true,
            "function_count": fn_count,
            "diagnostics": [],
        },
        "replay": replay_json,
        "fuzz": fuzz_json,
        "elapsed_ms": (started.elapsed().as_secs_f64() * 1000.0 * 100.0).round() / 100.0,
    })
}

/// CLI entrypoint for `qi audit FILE.qi [--dataset FILE.jsonl] [--function NAME] [--fuzz-iters N] [--max-instructions N] [--timeout-ms N] [--json]`.
pub(crate) fn audit_command(args: &[String]) -> Result<String, CliError> {
    let mut source_path: Option<PathBuf> = None;
    let mut dataset_path: Option<PathBuf> = None;
    let mut function_override: Option<String> = None;
    let mut fuzz_iters: usize = 50;
    let mut max_instructions: u64 = 1_000_000;
    let mut timeout_ms: u64 = 1_000;
    let mut as_json = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dataset" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi audit --dataset` requires a JSONL path".into()))?;
                dataset_path = Some(PathBuf::from(v));
                i += 1;
            }
            "--function" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi audit --function` requires a name".into()))?;
                function_override = Some(v.clone());
                i += 1;
            }
            "--fuzz-iters" => {
                i += 1;
                let v = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi audit --fuzz-iters` requires an integer".into())
                })?;
                fuzz_iters = v
                    .parse::<usize>()
                    .map_err(|_| CliError::Usage(format!("invalid --fuzz-iters `{v}`")))?;
                i += 1;
            }
            "--max-instructions" => {
                i += 1;
                let v = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi audit --max-instructions` requires an integer".into())
                })?;
                max_instructions = v
                    .parse::<u64>()
                    .map_err(|_| CliError::Usage(format!("invalid --max-instructions `{v}`")))?;
                i += 1;
            }
            "--timeout-ms" => {
                i += 1;
                let v = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi audit --timeout-ms` requires milliseconds".into())
                })?;
                timeout_ms = v
                    .parse::<u64>()
                    .map_err(|_| CliError::Usage(format!("invalid --timeout-ms `{v}`")))?;
                i += 1;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            arg if !arg.starts_with('-') && source_path.is_none() => {
                source_path = Some(PathBuf::from(arg));
                i += 1;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown `qi audit` argument `{other}`"
                )));
            }
        }
    }

    let path = source_path
        .ok_or_else(|| CliError::Usage("`qi audit` requires a `.qi` source file path".into()))?;
    let source_text = fs::read_to_string(&path)
        .map_err(|e| CliError::InvalidProject(format!("cannot read `{}`: {e}", path.display())))?;

    let mut dataset_rows: Vec<Value> = Vec::new();
    if let Some(ds_path) = &dataset_path {
        let raw = fs::read_to_string(ds_path).map_err(|e| {
            CliError::InvalidProject(format!("cannot read dataset `{}`: {e}", ds_path.display()))
        })?;
        for (line_idx, line) in raw.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let parsed: Value = serde_json::from_str(trimmed).map_err(|e| {
                CliError::InvalidProject(format!(
                    "invalid JSONL in `{}` line {}: {e}",
                    ds_path.display(),
                    line_idx + 1
                ))
            })?;
            dataset_rows.push(parsed);
        }
    }

    let report = run_audit_in_memory(
        &path.to_string_lossy(),
        &source_text,
        function_override.as_deref(),
        &dataset_rows,
        fuzz_iters,
        max_instructions,
        timeout_ms,
    );
    let ok = report.get("ok").and_then(Value::as_bool).unwrap_or(false);

    if as_json {
        if ok {
            Ok(report.to_string())
        } else {
            Err(CliError::Diagnostics {
                rendered: report.to_string(),
            })
        }
    } else {
        let sha_short = report
            .get("sha256")
            .and_then(Value::as_str)
            .map(|s| &s[..s.len().min(12)])
            .unwrap_or("n/a");
        let replay_summary = if report["replay"]["skipped"].as_bool() == Some(true) {
            "replay=skipped".to_owned()
        } else {
            format!(
                "replay={}/{} matched (p50={}us, max_ins={})",
                report["replay"]["matched"].as_u64().unwrap_or(0),
                report["replay"]["total"].as_u64().unwrap_or(0),
                report["replay"]["p50_us"].as_u64().unwrap_or(0),
                report["replay"]["max_instructions"].as_u64().unwrap_or(0),
            )
        };
        let fuzz_summary = if report["fuzz"]["skipped"].as_bool() == Some(true) {
            "fuzz=skipped".to_owned()
        } else {
            format!(
                "fuzz={}/{} passed (faults={}, max_ins={})",
                report["fuzz"]["passed"].as_u64().unwrap_or(0),
                report["fuzz"]["iterations"].as_u64().unwrap_or(0),
                report["fuzz"]["runtime_errors"].as_u64().unwrap_or(0)
                    + report["fuzz"]["limit_exceeded"].as_u64().unwrap_or(0),
                report["fuzz"]["max_instructions"].as_u64().unwrap_or(0),
            )
        };
        let status = if ok { "PASS" } else { "FAIL" };
        let summary = format!(
            "qi audit [{status}]: {} (sha256={sha_short}, fn={})\n  static_check={} | {replay_summary} | {fuzz_summary}",
            path.display(),
            report["target_function"].as_str().unwrap_or("?"),
            if report["static_check"]["ok"].as_bool() == Some(true) {
                "ok"
            } else {
                "failed"
            },
        );
        if ok {
            Ok(summary)
        } else {
            Err(CliError::Diagnostics { rendered: summary })
        }
    }
}
