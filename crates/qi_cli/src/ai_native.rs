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
use qi_frontend::{analyze_with_source_function_count, lexer, parser, QiSourceFile};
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
    "codec", "datetime", "decimal", "hash", "json", "jwt", "list", "net", "pattern", "text",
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
    if let Some(mod_name) = extract_missing_std_module(msg) {
        let import_line = format!("import qi_std.{mod_name} as {mod_name}\n");
        if !text.contains(&format!("import qi_std.{mod_name}"))
            && !text.contains(&format!("import {mod_name}\n"))
            && !text.contains(&format!("import {mod_name}\r\n"))
        {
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

fn extract_missing_std_module(message: &str) -> Option<&'static str> {
    let patterns = [
        "namespace member `",
        "unknown module `",
        "module `",
        "unknown variable `",
        "unknown function `",
        "unknown type `",
    ];
    for pat in patterns {
        if let Some(rest) = message.split(pat).nth(1) {
            if let Some(raw) = rest.split('`').next() {
                let head = raw.split('.').next().unwrap_or(raw);
                if let Some(&known) = KNOWN_STD_MODULES.iter().find(|&&m| m == head) {
                    return Some(known);
                }
            }
        }
    }
    None
}

fn import_insert_byte_offset(text: &str) -> usize {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with("module ") || trimmed.starts_with("import ") {
            offset += line.len();
        } else if trimmed.is_empty() && offset > 0 {
            continue;
        } else {
            break;
        }
    }
    offset
}

/// Repairs common AI-hallucinated syntax patterns outside strings/comments:
/// - `fn ` -> `fun ` at statement/declaration start
/// - trailing `;` at end of line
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

        // Replace leading `fn ` / `pub fn ` / `priv fn ` with `fun `
        let trimmed_start = working.trim_start();
        let indent_len = working.len() - trimmed_start.len();
        if trimmed_start.starts_with("fn ") {
            working = format!("{}fun {}", &working[..indent_len], &trimmed_start[3..]);
            fixes.push(json!({
                "kind": "syntax_fix",
                "line": line_no,
                "title": "Replace `fn` with Qi keyword `fun`",
            }));
        } else if trimmed_start.starts_with("pub fn ") {
            working = format!("{}pub fun {}", &working[..indent_len], &trimmed_start[7..]);
            fixes.push(json!({
                "kind": "syntax_fix",
                "line": line_no,
                "title": "Replace `pub fn` with `pub fun`",
            }));
        } else if trimmed_start.starts_with("priv fn ") {
            working = format!("{}priv fun {}", &working[..indent_len], &trimmed_start[8..]);
            fixes.push(json!({
                "kind": "syntax_fix",
                "line": line_no,
                "title": "Replace `priv fn` with `priv fun`",
            }));
        }

        // Strip trailing `;` before end-of-line (outside `//` comments)
        if !working.contains("//") {
            let trimmed_end = working.trim_end();
            if trimmed_end.ends_with(';') {
                working = trimmed_end[..trimmed_end.len() - 1].to_owned();
                fixes.push(json!({
                    "kind": "syntax_fix",
                    "line": line_no,
                    "title": "Remove unsupported trailing semicolon `;`",
                }));
            }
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
        if edit.end_byte > result.len() || edit.start_byte > edit.end_byte {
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
        if allow_library && !src.contains("fun main(") && !src.contains("fun main (") {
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

    // Pass 0: repair common AI syntax hallucinations only if initial lex/parse fails
    let initial_loaded = load_for_check(&current);
    let init_files: Vec<_> = initial_loaded.sources.iter().map(|s| s.file.clone()).collect();
    let init_ids: Vec<_> = initial_loaded.sources.iter().map(|s| s.source_id).collect();
    if analyze_with_source_function_count(&init_files, &init_ids).is_err() {
        let (repaired, syntax_fixes) = repair_common_ai_syntax(&current);
        if !syntax_fixes.is_empty() {
            current = repaired;
            all_applied.extend(syntax_fixes);
        }
    }

    // Passes 1..=4: iterative compiler-driven auto-import and typo repair
    for _ in 0..4 {
        let loaded = load_for_check(&current);
        let files: Vec<_> = loaded.sources.iter().map(|s| s.file.clone()).collect();
        let ids: Vec<_> = loaded.sources.iter().map(|s| s.source_id).collect();
        match analyze_with_source_function_count(&files, &ids) {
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
    match analyze_with_source_function_count(&final_files, &final_ids) {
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
        line.clear();
        let read = reader.read_line(&mut line).map_err(|e| {
            CliError::InvalidProject(format!("qi mcp stdin read error: {e}"))
        })?;
        if read == 0 {
            break;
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
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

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
                    json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "content": [{
                                "type": "text",
                                "text": payload.to_string()
                            }],
                            "structuredContent": payload,
                            "isError": false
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
        }
    ])
}

fn mcp_source_files(source: &str) -> Vec<QiSourceFile> {
    let mut files = vec![QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    }];
    if !source.contains("fun main(") && !source.contains("fun main (") {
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
            if !source.contains("fun main(") && !source.contains("fun main (") {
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
            match analyze_with_source_function_count(&files, &ids) {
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
                    Err(err) => (json!({"ok": false, "error": err.describe(None)}), 0),
                };
                let (c_json, c_ins) = match c_res {
                    Ok(inv) => (
                        format_invocation_success_json(&inv),
                        inv.usage.execution.map(|e| e.instructions).unwrap_or(0),
                    ),
                    Err(err) => (json!({"ok": false, "error": err.describe(None)}), 0),
                };
                let same = b_json.get("value") == c_json.get("value") && b_json.get("ok") == c_json.get("ok");
                if same {
                    matched += 1;
                } else {
                    diverged += 1;
                }
                cases.push(json!({
                    "case_index": idx,
                    "matched": same,
                    "baseline_value": b_json.get("value"),
                    "candidate_value": c_json.get("value"),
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
        _ => json!({"mcp_unknown_tool": true}),
    }
}
