#![forbid(unsafe_code)]

//! Official Embeddable AI-to-Qi Closed-Loop Engine (`agent_loop`).
//!
//! Eliminates hundreds of lines of ad-hoc host glue (like stale hardcoded AI
//! syntax cards, regex repair scripts, and manual Shadow harnesses) by exposing
//! a single zero-`unsafe`, bounded-resource pipeline:
//!   1. Always-synced AI Spec Card (`QI_AI_SPEC_CARD`, directly from `llms.txt`)
//!   2. Bounded multi-round deterministic auto-heal (LLM reflex normalization +
//!      compiler-guided missing `qi_std.*` import & typo repair)
//!   3. Mandatory Shadow dry-run verification under strict cooperative limits
//!      (with optional baseline comparison diff)
//!   4. One-call Ed25519 `.qicart` v2 commercial cartridge sealing

use std::sync::Arc;
use std::time::{Duration, Instant};

use lyi_diagnostics::{Diagnostic, LabelStyle, SourceId, SourceMap};
use qi_frontend::{analyze_with_dce, lexer, DcePolicy, QiSourceFile};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cartridge_v2::{pack_qicart_v2, QicartBuildMeta, QicartV2};
use crate::limits::{OperationLimits, OperationUsage};
use crate::program::Program;
use crate::services::ServiceLimits;
use crate::stdlib::{attach_qi_std, StdAttachmentMode};
use sha2::{Digest, Sha256};

/// Always-up-to-date AI coding-agent reference card (single source of truth).
pub const QI_AI_SPEC_CARD: &str = include_str!("../../../llms.txt");

const KNOWN_STD_MODULES: &[&str] = &[
    "bytes", "codec", "datetime", "decimal", "hash", "jin_abi", "json", "jwt", "list", "math",
    "net", "pattern", "set", "text",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentShadowCase {
    pub label: String,
    pub args: Value,
    #[serde(default = "default_true")]
    pub expect_ok: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentShadowOutcome {
    pub label: String,
    pub ok: bool,
    pub matched_expectation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub instructions: u64,
    pub elapsed_us: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub baseline_matched: Option<bool>,
}

#[derive(Debug, Clone)]
pub struct AgentLoopRequest {
    pub source: String,
    pub entry_function: String,
    pub max_heal_rounds: usize,
    pub shadow_cases: Vec<AgentShadowCase>,
    pub max_instructions: u64,
    pub timeout_ms: u64,
    pub baseline_program: Option<Arc<Program>>,
    pub cartridge_meta: Option<QicartBuildMeta>,
    pub sign_pkcs8: Option<Vec<u8>>,
}

impl Default for AgentLoopRequest {
    fn default() -> Self {
        Self {
            source: String::new(),
            entry_function: "main".to_owned(),
            max_heal_rounds: 4,
            shadow_cases: Vec::new(),
            max_instructions: 500_000,
            timeout_ms: 500,
            baseline_program: None,
            cartridge_meta: None,
            sign_pkcs8: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentLoopReport {
    pub ok: bool,
    pub rounds_used: usize,
    pub repair_notes: Vec<String>,
    pub final_source: String,
    pub diagnostics: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_sha256: Option<String>,
    pub shadow_outcomes: Vec<AgentShadowOutcome>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cartridge: Option<QicartV2>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seal_error: Option<String>,
}

/// Strips accidental markdown fences (` ```qi ... ``` `) emitted by LLMs.
fn strip_markdown_fences(src: &str, notes: &mut Vec<String>) -> String {
    let trimmed = src.trim();
    if !trimmed.starts_with("```") {
        return src.to_owned();
    }
    let mut lines: Vec<&str> = trimmed.lines().collect();
    if let Some(first) = lines.first() {
        if first.trim_start().starts_with("```") {
            lines.remove(0);
        }
    }
    if let Some(last) = lines.last() {
        if last.trim() == "```" {
            lines.pop();
        }
    }
    notes.push("stripped markdown code fence".to_owned());
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

/// Performs syntax-safe LLM reflex repairs outside string literals and `//` comments:
/// - trailing `;` removal
/// - `fn ` -> `fun `
/// - `let mut ` / `var ` -> `let `
/// - `elif ` -> `else if `
fn normalize_llm_syntax(src: &str, notes: &mut Vec<String>) -> String {
    let mut changed_semi = false;
    let mut changed_fn = false;
    let mut changed_var = false;
    let mut changed_elif = false;
    let mut out = String::with_capacity(src.len() + 16);

    for raw_line in src.lines() {
        let mut line = String::with_capacity(raw_line.len());
        let bytes = raw_line.as_bytes();
        let mut i = 0usize;
        let mut in_str = false;
        let mut escape = false;
        let mut code_end = bytes.len();

        // Find comment start outside strings.
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if escape {
                    escape = false;
                } else if b == b'\\' {
                    escape = true;
                } else if b == b'"' {
                    in_str = false;
                }
                i += 1;
                continue;
            }
            if b == b'"' {
                in_str = true;
                i += 1;
                continue;
            }
            if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                code_end = i;
                break;
            }
            i += 1;
        }

        let code_part = &raw_line[..code_end];
        let comment_part = &raw_line[code_end..];

        // Strip trailing semicolons in the code portion (outside strings).
        let trimmed_code = code_part.trim_end();
        let code_clean = if let Some(stripped) = trimmed_code.strip_suffix(';') {
            changed_semi = true;
            stripped
        } else {
            code_part
        };

        // Token-boundary keyword repairs at leading/statement positions outside strings.
        let leading_ws_len = code_clean.len() - code_clean.trim_start().len();
        let ws = &code_clean[..leading_ws_len];
        let mut body = code_clean[leading_ws_len..].to_owned();

        if let Some(rest) = body.strip_prefix("pub fn ") {
            body = format!("pub fun {rest}");
            changed_fn = true;
        } else if let Some(rest) = body.strip_prefix("priv fn ") {
            body = format!("priv fun {rest}");
            changed_fn = true;
        } else if let Some(rest) = body.strip_prefix("fn ") {
            body = format!("fun {rest}");
            changed_fn = true;
        }

        if let Some(rest) = body.strip_prefix("let mut ") {
            body = format!("let {rest}");
            changed_var = true;
        } else if let Some(rest) = body.strip_prefix("var ") {
            body = format!("let {rest}");
            changed_var = true;
        } else if let Some(rest) = body.strip_prefix("const ") {
            // Valid top-level const; leave untouched.
            let _ = rest;
        }

        if let Some(rest) = body.strip_prefix("} elif ") {
            body = format!("}} else if {rest}");
            changed_elif = true;
        } else if let Some(rest) = body.strip_prefix("elif ") {
            body = format!("else if {rest}");
            changed_elif = true;
        }

        line.push_str(ws);
        line.push_str(&body);
        line.push_str(comment_part);
        out.push_str(&line);
        out.push('\n');
    }

    if changed_semi {
        notes.push("removed trailing semicolons `;`".to_owned());
    }
    if changed_fn {
        notes.push("repaired `fn` keyword to `fun`".to_owned());
    }
    if changed_var {
        notes.push("repaired `var`/`let mut` binding to `let`".to_owned());
    }
    if changed_elif {
        notes.push("repaired `elif` to `else if`".to_owned());
    }
    out
}

fn has_main_function(source: &str) -> bool {
    let Ok(tokens) = lexer::lex(SourceId::new(0), source) else {
        return false;
    };
    let code: Vec<&qi_frontend::lexer::TokenKind> = tokens
        .iter()
        .map(|t| &t.kind)
        .filter(|k| {
            !matches!(
                k,
                qi_frontend::lexer::TokenKind::Newline | qi_frontend::lexer::TokenKind::Eof
            )
        })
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

fn import_insert_offset(text: &str) -> usize {
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") || t.starts_with("module ") || t.starts_with("import ") {
            offset += line.len();
        } else {
            break;
        }
    }
    offset
}

fn apply_diagnostic_repairs(
    source: &str,
    map: &SourceMap,
    diagnostics: &[Diagnostic],
    notes: &mut Vec<String>,
) -> Option<String> {
    let mut edits: Vec<(usize, usize, String, String)> = Vec::new();
    let mut added_imports = std::collections::BTreeSet::new();

    for diag in diagnostics {
        let msg = diag.message();
        // 1. Missing `fun main()` entry point
        if diag.code() == "QI4001" && !has_main_function(source) {
            let mut next = source.to_owned();
            if !next.ends_with('\n') {
                next.push('\n');
            }
            next.push_str("\nfun main() {}\n");
            notes.push("appended empty `fun main() {}` entry stub".to_owned());
            return Some(next);
        }

        // 2. Missing `qi_std.<mod>` import
        for &m in KNOWN_STD_MODULES {
            let needle = format!("`{m}`");
            let dot = format!("{m}.");
            if (msg.contains(&needle) || msg.contains(&dot))
                && source.contains(&dot)
                && !source.contains(&format!("import qi_std.{m}"))
                && added_imports.insert(m)
            {
                let ins = import_insert_offset(source);
                edits.push((
                    ins,
                    ins,
                    format!("import qi_std.{m} as {m}\n"),
                    format!("auto-imported `qi_std.{m} as {m}`"),
                ));
            }
        }

        // 3. Unambiguous `did you mean \`candidate\`` typo fix
        if let Some(after) = msg.split("did you mean `").nth(1) {
            if let Some(candidate) = after.split('`').next() {
                let label = diag
                    .labels()
                    .iter()
                    .find(|l| l.style() == LabelStyle::Primary)
                    .or_else(|| diag.labels().first());
                if let Some(label) = label {
                    let span = label.span();
                    if let Some(src_entry) = map.source(span.source_id()) {
                        if src_entry.name() == "src/main.qi" {
                            let s = span.start() as usize;
                            let e = span.end() as usize;
                            if s < e && e <= source.len() {
                                let cur = &source[s..e];
                                let rep = if let Some((pfx, _)) = cur.rsplit_once('.') {
                                    if candidate.contains('.') {
                                        candidate.to_owned()
                                    } else {
                                        format!("{pfx}.{candidate}")
                                    }
                                } else {
                                    candidate.to_owned()
                                };
                                if rep != cur {
                                    edits.push((
                                        s,
                                        e,
                                        rep.clone(),
                                        format!("replaced typo `{cur}` -> `{rep}`"),
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if edits.is_empty() {
        return None;
    }
    // Sort descending by start offset to apply non-overlapping edits cleanly.
    edits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut next = source.to_owned();
    let mut last_start = usize::MAX;
    let mut applied_any = false;
    for (s, e, rep, note) in edits {
        if e <= last_start && e <= next.len() && s <= e {
            next.replace_range(s..e, &rep);
            last_start = s;
            notes.push(note);
            applied_any = true;
        }
    }
    if applied_any { Some(next) } else { None }
}

/// Runs the complete embeddable AI-to-Qi closed loop:
///   Source -> Multi-Round Deterministic Auto-Heal -> Compile -> Shadow Dry-Run -> Ed25519 `.qicart` v2 Seal.
pub fn run_agent_heal_and_pack(req: &AgentLoopRequest) -> AgentLoopReport {
    let max_rounds = req.max_heal_rounds.clamp(1, 8);
    let mut repair_notes = Vec::new();
    let mut current = strip_markdown_fences(&req.source, &mut repair_notes);
    current = normalize_llm_syntax(&current, &mut repair_notes);
    if !has_main_function(&current) {
        if !current.ends_with('\n') {
            current.push('\n');
        }
        current.push_str("\nfun main() {}\n");
        repair_notes.push("appended empty `fun main() {}` entry stub".to_owned());
    }

    let mut rounds_used = 0usize;
    let mut final_diags = Vec::new();
    let mut compiled_prog: Option<Program> = None;

    for round in 1..=max_rounds {
        rounds_used = round;
        let base = vec![QiSourceFile {
            name: "src/main.qi".to_owned(),
            text: current.clone(),
        }];
        let files = attach_qi_std(&base, StdAttachmentMode::Auto);
        let mut map = SourceMap::new();
        let mut ids = Vec::with_capacity(files.len());
        for f in &files {
            ids.push(map.add_source(f.name.clone(), f.text.clone()));
        }

        match analyze_with_dce(&files, &ids, DcePolicy::PruneQiStd) {
            Ok(_) => {
                match Program::compile_with_std(&base, StdAttachmentMode::Auto) {
                    Ok(prog) => {
                        compiled_prog = Some(prog);
                        final_diags.clear();
                        break;
                    }
                    Err(err) => {
                        final_diags = vec![err.describe(None)];
                        break;
                    }
                }
            }
            Err(diags) => {
                final_diags = diags.iter().map(|d| d.render(&map)).collect();
                if round < max_rounds {
                    if let Some(repaired) = apply_diagnostic_repairs(&current, &map, &diags, &mut repair_notes) {
                        current = repaired;
                        continue;
                    }
                }
                break;
            }
        }
    }

    let Some(prog) = compiled_prog else {
        return AgentLoopReport {
            ok: false,
            rounds_used,
            repair_notes,
            final_source: current,
            diagnostics: final_diags,
            program_sha256: None,
            shadow_outcomes: Vec::new(),
            cartridge: None,
            seal_error: None,
        };
    };

    let program_sha256 = prog.to_artifact_bytes().ok().map(|b| {
        let d = Sha256::digest(&b);
        let mut s = String::with_capacity(64);
        for &byte in d.as_slice() {
            use std::fmt::Write as _;
            let _ = write!(&mut s, "{byte:02x}");
        }
        s
    });

    // Bind requested entry function.
    let bound = match prog.bind_any(&req.entry_function) {
        Ok(b) => b,
        Err(err) => {
            return AgentLoopReport {
                ok: false,
                rounds_used,
                repair_notes,
                final_source: current,
                diagnostics: vec![format!(
                    "entry function `{}` unavailable: {}",
                    req.entry_function,
                    err.describe(None)
                )],
                program_sha256,
                shadow_outcomes: Vec::new(),
                cartridge: None,
                seal_error: None,
            };
        }
    };

    let base_bound = req
        .baseline_program
        .as_ref()
        .and_then(|bp| bp.bind_any(&req.entry_function).ok());

    let mut limits = OperationLimits::default();
    limits.execution.execution.max_instructions = req.max_instructions.max(1_000);
    let timeout_dur = Duration::from_millis(req.timeout_ms.clamp(1, 30_000));
    let svc_limits = ServiceLimits::default();

    let mut shadow_outcomes = Vec::with_capacity(req.shadow_cases.len());
    let mut all_shadow_ok = true;

    for case in &req.shadow_cases {
        let mut case_limits = limits.clone();
        case_limits.execution.execution.deadline = Some(Instant::now() + timeout_dur);
        let t0 = Instant::now();
        match prog.invoke_json_value(
            &bound,
            &case.args,
            &case_limits,
            &svc_limits,
            t0,
            OperationUsage::default(),
        ) {
            Ok(inv) => {
                let elapsed_us = t0.elapsed().as_micros() as u64;
                let baseline_matched = match (&req.baseline_program, &base_bound) {
                    (Some(bp), Some(bb)) => Some(
                        bp.invoke_json_value(
                            bb,
                            &case.args,
                            &case_limits,
                            &svc_limits,
                            Instant::now(),
                            OperationUsage::default(),
                        )
                        .is_ok_and(|b| b.value == inv.value),
                    ),
                    _ => None,
                };
                let matched_expectation = case.expect_ok;
                if !matched_expectation {
                    all_shadow_ok = false;
                }
                shadow_outcomes.push(AgentShadowOutcome {
                    label: case.label.clone(),
                    ok: true,
                    matched_expectation,
                    value: Some(inv.value),
                    error: None,
                    instructions: inv.usage.execution.as_ref().map_or(0, |e| e.instructions),
                    elapsed_us,
                    baseline_matched,
                });
            }
            Err(err) => {
                let elapsed_us = t0.elapsed().as_micros() as u64;
                let matched_expectation = !case.expect_ok;
                if !matched_expectation {
                    all_shadow_ok = false;
                }
                shadow_outcomes.push(AgentShadowOutcome {
                    label: case.label.clone(),
                    ok: false,
                    matched_expectation,
                    value: None,
                    error: Some(err.describe(None)),
                    instructions: 0,
                    elapsed_us,
                    baseline_matched: None,
                });
            }
        }
    }

    let mut cartridge = None;
    let mut seal_error = None;
    if all_shadow_ok {
        if let (Some(meta), Some(pkcs8)) = (&req.cartridge_meta, &req.sign_pkcs8) {
            match pack_qicart_v2(meta, &prog, pkcs8) {
                Ok(c) => cartridge = Some(c),
                Err(e) => seal_error = Some(e),
            }
        }
    }

    AgentLoopReport {
        ok: all_shadow_ok && seal_error.is_none(),
        rounds_used,
        repair_notes,
        final_source: current,
        diagnostics: Vec::new(),
        program_sha256,
        shadow_outcomes,
        cartridge,
        seal_error,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cartridge_v2::{generate_ed25519_keypair, verify_qicart_v2, QicartVerifyPolicy};
    use serde_json::json;

    #[test]
    fn agent_loop_auto_heals_llm_reflexes_shadow_runs_and_seals_qicart_v2() {
        let (pkcs8, pub_hex, _) = generate_ed25519_keypair().unwrap();
        // Deliberately broken LLM output: markdown fence, `fn`, `var`, trailing `;`,
        // missing `import qi_std.json`, and missing `fun main()`.
        let llm_code = r#"```qi
pub fn plan_domain(raw: String) -> String {
    var doc_res = json.parse(raw);
    if let json.JsonParseResult::Ok(doc) = doc_res {
        var dom = json.path_string_or(doc, "domain", "modeling");
        return dom;
    }
    return "fallback";
}
```"#;

        let req = AgentLoopRequest {
            source: llm_code.to_owned(),
            entry_function: "plan_domain".to_owned(),
            max_heal_rounds: 4,
            shadow_cases: vec![
                AgentShadowCase {
                    label: "photo_domain".to_owned(),
                    args: json!([r#"{"domain":"photo"}"#]),
                    expect_ok: true,
                },
                AgentShadowCase {
                    label: "invalid_json_fallback".to_owned(),
                    args: json!(["{bad"]),
                    expect_ok: true,
                },
            ],
            max_instructions: 200_000,
            timeout_ms: 500,
            baseline_program: None,
            cartridge_meta: Some(QicartBuildMeta {
                id: "psr.ai.domain".to_owned(),
                name: "PSR AI Domain Planner".to_owned(),
                author: "PSR Agent".to_owned(),
                version: "2.0.0".to_owned(),
                version_seq: 1,
                domain: "psr-creative".to_owned(),
                description: "Auto-healed domain planner".to_owned(),
                tags: vec!["ai".to_owned()],
                permissions: vec!["photo".to_owned(), "modeling".to_owned()],
                entry_function: "plan_domain".to_owned(),
                max_instructions: 200_000,
                timeout_ms: 500,
                abi: "QI_BIN_ABI_V1".to_owned(),
            }),
            sign_pkcs8: Some(pkcs8),
        };

        let rep = run_agent_heal_and_pack(&req);
        assert!(rep.ok, "agent loop failed: {:?}", rep.diagnostics);
        assert!(!rep.repair_notes.is_empty());
        assert_eq!(rep.shadow_outcomes.len(), 2);
        assert_eq!(rep.shadow_outcomes[0].value, Some(json!("photo")));
        assert_eq!(rep.shadow_outcomes[1].value, Some(json!("fallback")));
        let cart = rep.cartridge.expect("sealed .qicart v2");

        let verified = verify_qicart_v2(
            &cart,
            &QicartVerifyPolicy {
                trusted_public_keys_hex: vec![pub_hex],
                min_version_seq: 1,
                allowed_permissions: Some(vec!["modeling".to_owned(), "photo".to_owned()]),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(verified.manifest.entry_function, "plan_domain");
    }
}
