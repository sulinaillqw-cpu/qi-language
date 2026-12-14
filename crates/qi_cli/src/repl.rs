//! Interactive Qi terminal REPL (`qi repl`).
//!
//! Maintains persistent `import`, top-level `fun`/`struct`/`enum` declarations,
//! and committed `let`/assignment statements across prompts while executing
//! every evaluation inside the bounded checked VM with `qi_std` auto-attached.

use std::fs;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use lyi_bytecode::schema::{RawDeclKind, Schema, SchemaLimits};
use lyi_bytecode::{FunctionId, VerifiedProgram};
use lyi_diagnostics::SourceId;
use lyi_vm::{
    run_checked_function, run_checked_function_with_lists, CheckedExecution,
    CheckedExecutionLimits, CheckedValue, CheckedValueKind, ListPolicy, ValueContext, ValueLimits,
};
use qi_frontend::{lexer, parser};

use crate::{artifact, CliError};

const DEFAULT_REPL_MAX_INSTRUCTIONS: u64 = 250_000;
const MAX_REPL_INSTRUCTIONS: u64 = 10_000_000;
const REPL_DEADLINE_MS: u64 = 2_000;
const FORMAT_MAX_DEPTH: usize = 6;
const FORMAT_MAX_ITEMS: usize = 32;

struct ReplSession {
    imports: Vec<(String, String)>, // (alias, full import statement)
    decls: Vec<(String, String)>,   // (decl_key e.g. "fun:foo", declaration source)
    stmts: Vec<String>,             // committed statements inside main
    committed_stdout_len: usize,
    max_instructions: u64,
}

impl ReplSession {
    fn new() -> Self {
        Self {
            imports: Vec::new(),
            decls: Vec::new(),
            stmts: Vec::new(),
            committed_stdout_len: 0,
            max_instructions: DEFAULT_REPL_MAX_INSTRUCTIONS,
        }
    }

    fn reset(&mut self) {
        self.imports.clear();
        self.decls.clear();
        self.stmts.clear();
        self.committed_stdout_len = 0;
    }

    fn limits(&self) -> CheckedExecutionLimits {
        let mut limits = crate::checked_limits();
        limits.execution.max_instructions = self.max_instructions;
        limits.execution.deadline = Some(Instant::now() + Duration::from_millis(REPL_DEADLINE_MS));
        limits
    }

    fn list_policy() -> ListPolicy {
        ListPolicy {
            max_list_elements: 100_000,
            max_array_request_bytes: 67_108_864,
            checkpoint_batch_elements: 256,
        }
    }

    fn assemble_source(
        imports: &[(String, String)],
        decls: &[(String, String)],
        stmts: &[String],
        extra_main_stmt: Option<&str>,
        eval_expr: Option<&str>,
    ) -> String {
        let mut source = String::new();
        for (_, import_stmt) in imports {
            source.push_str(import_stmt);
            source.push('\n');
        }
        if !imports.is_empty() {
            source.push('\n');
        }
        for (_, decl) in decls {
            source.push_str(decl);
            source.push_str("\n\n");
        }
        if let Some(expr) = eval_expr {
            source.push_str("fun __qi_repl_eval() {\n");
            for stmt in stmts {
                for line in stmt.lines() {
                    source.push_str("    ");
                    source.push_str(line);
                    source.push('\n');
                }
            }
            source.push_str("    return (");
            source.push_str(expr);
            source.push_str(")\n}\n\nfun main() {\n}\n");
        } else {
            source.push_str("fun main() {\n");
            for stmt in stmts {
                for line in stmt.lines() {
                    source.push_str("    ");
                    source.push_str(line);
                    source.push('\n');
                }
            }
            if let Some(extra) = extra_main_stmt {
                for line in extra.lines() {
                    source.push_str("    ");
                    source.push_str(line);
                    source.push('\n');
                }
            }
            source.push_str("}\n");
        }
        source
    }

    fn compile_and_run(
        &self,
        source: String,
        target_function: &str,
    ) -> Result<(VerifiedProgram, CheckedExecution), CliError> {
        let loaded = crate::load_standalone_source("<repl>", source);
        let analyzed = crate::analyze_loaded_project(loaded)?;
        let prepared = artifact::prepare(&analyzed)?;
        let limits = self.limits();
        let entry_id = prepared
            .program()
            .functions
            .iter()
            .enumerate()
            .find(|(_, f)| f.name == target_function)
            .map(|(idx, _)| FunctionId::new(idx as u32))
            .unwrap_or(prepared.program().entry);
        let has_lists = prepared
            .program()
            .schema()
            .is_some_and(|schema| schema.list_type_count() > 0);
        let execution = if has_lists {
            let policy = Self::list_policy();
            run_checked_function_with_lists(&prepared, entry_id, &[], &limits, &policy)
                .map(|result| result.execution)
                .map_err(|failure| crate::checked_error(&analyzed.map, &failure.error))?
        } else {
            run_checked_function(&prepared, entry_id, &[], &limits)
                .map_err(|error| crate::checked_error(&analyzed.map, &error))?
        };
        Ok((prepared, execution))
    }

    fn compile_only(&self, source: String) -> Result<(), CliError> {
        let loaded = crate::load_standalone_source("<repl>", source);
        let analyzed = crate::analyze_loaded_project(loaded)?;
        let _ = artifact::prepare(&analyzed)?;
        Ok(())
    }

    fn upsert_import(imports: &mut Vec<(String, String)>, alias: String, text: String) {
        if let Some(existing) = imports.iter_mut().find(|(a, _)| a == &alias) {
            existing.1 = text;
        } else {
            imports.push((alias, text));
        }
    }

    fn upsert_decl(decls: &mut Vec<(String, String)>, key: String, text: String) {
        if let Some(existing) = decls.iter_mut().find(|(k, _)| k == &key) {
            existing.1 = text;
        } else {
            decls.push((key, text));
        }
    }

    fn apply_top_level(&mut self, text: &str, out: &mut impl Write) -> io::Result<()> {
        let id = SourceId::new(0);
        let tokens = match lexer::lex(id, text) {
            Ok(tokens) => tokens,
            Err(error) => {
                writeln!(out, "error ({}): {}", error.code, error.message)?;
                return Ok(());
            }
        };
        let unit = match parser::parse(id, "<repl>", &tokens) {
            Ok(unit) => unit,
            Err(error) => {
                writeln!(out, "error ({}): {}", error.code, error.message)?;
                return Ok(());
            }
        };
        let mut next_imports = self.imports.clone();
        let mut next_decls = self.decls.clone();
        let mut added = 0usize;

        for import in &unit.imports {
            let stmt = format!("import {} as {}", import.module, import.alias);
            Self::upsert_import(&mut next_imports, import.alias.clone(), stmt);
            added += 1;
        }
        for ty in &unit.types {
            if let Some((start, end)) = type_decl_byte_range(&tokens, ty.name_span.start()) {
                let slice = text[start..end].trim();
                Self::upsert_decl(
                    &mut next_decls,
                    format!("type:{}", ty.name),
                    slice.to_owned(),
                );
                added += 1;
            }
        }
        for func in &unit.functions {
            if func.name == "main" {
                continue;
            }
            let slice = text[func.span.start() as usize..func.span.end() as usize].trim();
            Self::upsert_decl(
                &mut next_decls,
                format!("fun:{}", func.name),
                slice.to_owned(),
            );
            added += 1;
        }

        if added == 0 {
            writeln!(
                out,
                "note: skipped `fun main` declaration; call helper functions directly in the REPL"
            )?;
            return Ok(());
        }

        let source = Self::assemble_source(&next_imports, &next_decls, &self.stmts, None, None);
        match self.compile_only(source) {
            Ok(()) => {
                self.imports = next_imports;
                self.decls = next_decls;
            }
            Err(error) => {
                writeln!(out, "{}", error.render())?;
            }
        }
        Ok(())
    }

    fn eval_input(&mut self, raw: &str, out: &mut impl Write) -> io::Result<()> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let id = SourceId::new(0);
        let tokens = match lexer::lex(id, trimmed) {
            Ok(tokens) => tokens,
            Err(error) => {
                writeln!(out, "error ({}): {}", error.code, error.message)?;
                return Ok(());
            }
        };
        let first = tokens.first().map(|t| &t.kind);
        if matches!(first, Some(lexer::TokenKind::Eof)) {
            return Ok(());
        }

        // Top-level imports and declarations (`import`, `const`, `policy table`, `fun`, `struct`, `enum`, `@layout(c)`).
        let is_policy_table = matches!(first, Some(lexer::TokenKind::Ident(w)) if w == "policy")
            && matches!(tokens.get(1).map(|t| &t.kind), Some(lexer::TokenKind::Ident(w)) if w == "table");
        if is_policy_table
            || matches!(
                first,
                Some(
                    lexer::TokenKind::KwImport
                        | lexer::TokenKind::KwConst
                        | lexer::TokenKind::KwFun
                        | lexer::TokenKind::KwStruct
                        | lexer::TokenKind::KwEnum
                        | lexer::TokenKind::KwInterface
                        | lexer::TokenKind::KwImpl
                        | lexer::TokenKind::At
                )
            )
        {
            return self.apply_top_level(trimmed, out);
        }

        // Stateful statements (`let`, assignments, `while`, `for`, `if`, `match`, `assert`).
        let is_assignment = matches!(first, Some(lexer::TokenKind::Ident(_)))
            && (matches!(
                tokens.get(1).map(|t| &t.kind),
                Some(
                    lexer::TokenKind::Eq
                        | lexer::TokenKind::PlusEq
                        | lexer::TokenKind::MinusEq
                        | lexer::TokenKind::StarEq
                        | lexer::TokenKind::SlashEq
                        | lexer::TokenKind::PercentEq
                        | lexer::TokenKind::AmpEq
                        | lexer::TokenKind::PipeEq
                        | lexer::TokenKind::CaretEq
                        | lexer::TokenKind::ShlEq
                )
            ) || matches!(
                (tokens.get(1), tokens.get(2)),
                (Some(a), Some(b))
                    if matches!(a.kind, lexer::TokenKind::Gt)
                        && matches!(b.kind, lexer::TokenKind::Ge)
                        && a.span.end() == b.span.start()
            ));
        let is_transient_builtin_stmt = matches!(
            first,
            Some(lexer::TokenKind::Ident(name)) if name == "println" || name == "print" || name == "assert"
        );
        let is_stateful_stmt = is_assignment
            || matches!(
                first,
                Some(
                    lexer::TokenKind::KwLet
                        | lexer::TokenKind::KwWhile
                        | lexer::TokenKind::KwFor
                        | lexer::TokenKind::KwIf
                        | lexer::TokenKind::KwMatch
                )
            );

        if is_stateful_stmt {
            let source =
                Self::assemble_source(&self.imports, &self.decls, &self.stmts, Some(trimmed), None);
            match self.compile_and_run(source, "main") {
                Ok((_, execution)) => {
                    let delta = stdout_delta(&execution.stdout, self.committed_stdout_len);
                    if !delta.is_empty() {
                        write!(out, "{delta}")?;
                        if !delta.ends_with('\n') {
                            writeln!(out)?;
                        }
                    }
                    self.committed_stdout_len = execution.stdout.len();
                    self.stmts.push(trimmed.to_owned());
                }
                Err(error) => {
                    let rendered = error.render();
                    writeln!(out, "{rendered}")?;
                    if matches!(first, Some(lexer::TokenKind::KwLet))
                        && rendered.contains("QI4104")
                    {
                        writeln!(
                            out,
                            "hint: reassign an existing variable with `name = expr`, or run `:reset` to clear bindings"
                        )?;
                    }
                }
            }
            return Ok(());
        }

        if is_transient_builtin_stmt {
            let source =
                Self::assemble_source(&self.imports, &self.decls, &self.stmts, Some(trimmed), None);
            match self.compile_and_run(source, "main") {
                Ok((_, execution)) => {
                    let delta = stdout_delta(&execution.stdout, self.committed_stdout_len);
                    if !delta.is_empty() {
                        write!(out, "{delta}")?;
                        if !delta.ends_with('\n') {
                            writeln!(out)?;
                        }
                    }
                }
                Err(error) => {
                    writeln!(out, "{}", error.render())?;
                }
            }
            return Ok(());
        }

        // Bare expression: compile inside `fun __qi_repl_eval() { <stmts>; return (<expr>) }`
        // so ANY Qi value type (Int, Float, Bool, String, List, Map, Struct, Enum) is returned
        // and formatted directly. If the expression has type Unit, fall back to statement form.
        let expr_source =
            Self::assemble_source(&self.imports, &self.decls, &self.stmts, None, Some(trimmed));
        match self.compile_and_run(expr_source, "__qi_repl_eval") {
            Ok((prepared, execution)) => {
                let delta = stdout_delta(&execution.stdout, self.committed_stdout_len);
                if !delta.is_empty() {
                    write!(out, "{delta}")?;
                    if !delta.ends_with('\n') {
                        writeln!(out)?;
                    }
                }
                if let Some(value) = &execution.return_value {
                    let rendered = format_checked_value(&prepared, value, &self.limits());
                    writeln!(out, "=> {rendered}")?;
                }
            }
            Err(expr_err) => {
                // Retry as a Unit expression statement (e.g. calling a Unit-returning helper).
                let stmt_source = Self::assemble_source(
                    &self.imports,
                    &self.decls,
                    &self.stmts,
                    Some(trimmed),
                    None,
                );
                match self.compile_and_run(stmt_source, "main") {
                    Ok((_, execution)) => {
                        let delta = stdout_delta(&execution.stdout, self.committed_stdout_len);
                        if !delta.is_empty() {
                            write!(out, "{delta}")?;
                            if !delta.ends_with('\n') {
                                writeln!(out)?;
                            }
                        }
                    }
                    Err(_) => {
                        writeln!(out, "{}", expr_err.render())?;
                    }
                }
            }
        }
        Ok(())
    }

    fn load_file(&mut self, path_str: &str, out: &mut impl Write) -> io::Result<()> {
        let path = Path::new(path_str.trim());
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                writeln!(out, "error (QI0002): cannot read `{}`: {error}", path.display())?;
                return Ok(());
            }
        };
        let before_imports = self.imports.len();
        let before_decls = self.decls.len();
        self.apply_top_level(&text, out)?;
        let id = SourceId::new(0);
        if let Ok(tokens) = lexer::lex(id, &text) {
            if let Ok(unit) = parser::parse(id, path_str, &tokens) {
                let fn_count = unit.functions.iter().filter(|f| f.name != "main").count();
                let ty_count = unit.types.len();
                let imp_count = unit.imports.len();
                if self.imports.len() >= before_imports && self.decls.len() >= before_decls {
                    writeln!(
                        out,
                        "loaded `{}` ({imp_count} import(s), {ty_count} type(s), {fn_count} function(s))",
                        path.display()
                    )?;
                }
            }
        }
        Ok(())
    }

    fn show_state(&self, out: &mut impl Write) -> io::Result<()> {
        writeln!(
            out,
            "=== Qi REPL Session (max_instructions: {}) ===",
            self.max_instructions
        )?;
        if self.imports.is_empty() && self.decls.is_empty() && self.stmts.is_empty() {
            writeln!(out, "(empty session)")?;
            return Ok(());
        }
        if !self.imports.is_empty() {
            writeln!(out, "-- imports --")?;
            for (_, imp) in &self.imports {
                writeln!(out, "{imp}")?;
            }
        }
        if !self.decls.is_empty() {
            writeln!(out, "-- declarations --")?;
            for (_, decl) in &self.decls {
                writeln!(out, "{decl}")?;
            }
        }
        if !self.stmts.is_empty() {
            writeln!(out, "-- statements --")?;
            for stmt in &self.stmts {
                writeln!(out, "{stmt}")?;
            }
        }
        Ok(())
    }
}

fn type_decl_byte_range(tokens: &[lexer::Token], name_start: u32) -> Option<(usize, usize)> {
    let idx = tokens
        .iter()
        .position(|token| token.span.start() == name_start)?;
    let kw_idx = idx.checked_sub(1)?;
    let start = tokens[kw_idx].span.start() as usize;
    let mut depth = 0usize;
    let mut seen_open = false;
    for token in &tokens[idx..] {
        match token.kind {
            lexer::TokenKind::LBrace => {
                depth += 1;
                seen_open = true;
            }
            lexer::TokenKind::RBrace => {
                depth = depth.saturating_sub(1);
                if seen_open && depth == 0 {
                    return Some((start, token.span.end() as usize));
                }
            }
            _ => {}
        }
    }
    None
}

fn stdout_delta(stdout: &str, committed_len: usize) -> &str {
    if committed_len <= stdout.len() && stdout.is_char_boundary(committed_len) {
        &stdout[committed_len..]
    } else {
        stdout
    }
}

fn format_checked_value(
    verified: &VerifiedProgram,
    value: &CheckedValue,
    limits: &CheckedExecutionLimits,
) -> String {
    let schema = match verified.program().schema() {
        Some(schema) => schema.clone(),
        None => match Schema::validate(
            &[],
            &SchemaLimits {
                max_declarations: 0,
                max_fields_per_struct: 0,
                max_variants_per_enum: 0,
                max_payloads_per_variant: 0,
                max_total_members: 0,
                max_name_bytes: 1,
                max_total_name_bytes: 0,
                max_depth: 1,
                max_validation_work: 100,
            },
        ) {
            Ok(schema) => schema,
            Err(_) => return format!("<{:?}>", value.kind()),
        },
    };
    let val_limits = ValueLimits {
        max_string_bytes: 65_536,
        max_logical_nodes: 100_000,
        max_logical_slots: 100_000,
        max_logical_string_bytes: 1_048_576,
        max_depth: 64,
        max_stored_nodes: 100_000,
        max_stored_slots: 100_000,
        max_stored_string_bytes: 1_048_576,
        max_reference_copies: 100_000,
        max_work: 500_000,
    };
    let mut ctx = if schema.list_type_count() == 0 {
        ValueContext::new(schema.clone(), val_limits)
    } else {
        match ValueContext::new_with_lists(
            schema.clone(),
            val_limits,
            ReplSession::list_policy(),
            &limits.execution,
        ) {
            Ok(ctx) => ctx,
            Err(_) => return format!("<{:?}>", value.kind()),
        }
    };
    format_value_inner(&mut ctx, &schema, verified, value, 0)
}

fn format_value_inner(
    ctx: &mut ValueContext,
    schema: &Schema,
    verified: &VerifiedProgram,
    value: &CheckedValue,
    depth: usize,
) -> String {
    if depth >= FORMAT_MAX_DEPTH {
        return "...".to_owned();
    }
    match value.kind() {
        CheckedValueKind::Int => ctx
            .as_int(value)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "<Int>".to_owned()),
        CheckedValueKind::Float => ctx
            .as_float(value)
            .map(|v| {
                let s = v.to_string();
                if s.contains('.') || s.contains('e') || s.contains('E') {
                    s
                } else {
                    format!("{s}.0")
                }
            })
            .unwrap_or_else(|_| "<Float>".to_owned()),
        CheckedValueKind::Bool => ctx
            .as_bool(value)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| "<Bool>".to_owned()),
        CheckedValueKind::String => ctx
            .as_string(value)
            .map(|s| serde_json::to_string(&s).unwrap_or_else(|_| format!("\"{s}\"")))
            .unwrap_or_else(|_| "<String>".to_owned()),
        CheckedValueKind::OptionInt => ctx
            .as_option_int(value)
            .map(|v| format!("{v:?}"))
            .unwrap_or_else(|_| "<OptionInt>".to_owned()),
        CheckedValueKind::ResultInt => match ctx.as_result_int(value) {
            Ok(Ok(v)) => format!("Ok({v})"),
            Ok(Err((code, msg))) => format!("Err({code:?}, {msg:?})"),
            Err(_) => "<ResultInt>".to_owned(),
        },
        CheckedValueKind::Function => match ctx.function_parts(value, verified.identity()) {
            Ok((target, captures, _)) => {
                let name = verified
                    .program()
                    .function(target)
                    .map(|f| f.name.as_str())
                    .unwrap_or("<fn>");
                format!("fun {name} ({} capture(s))", captures.len())
            }
            Err(_) => "<Function>".to_owned(),
        },
        CheckedValueKind::List => {
            let Ok(len) = ctx.list_length(value) else {
                return "<List>".to_owned();
            };
            let len = len as usize;
            let shown = len.min(FORMAT_MAX_ITEMS);
            let mut parts = Vec::with_capacity(shown + 1);
            for idx in 0..shown {
                match ctx.list_get(value, idx as i64) {
                    Ok(item) => {
                        parts.push(format_value_inner(ctx, schema, verified, &item, depth + 1));
                    }
                    Err(_) => parts.push("?".to_owned()),
                }
            }
            if len > shown {
                parts.push(format!("... (+{} more)", len - shown));
            }
            format!("[{}]", parts.join(", "))
        }
        CheckedValueKind::Struct => {
            let Some(ty) = value.nominal_type() else {
                return "<Struct>".to_owned();
            };
            let Ok(decl) = schema.declaration(ty) else {
                return "<Struct>".to_owned();
            };
            let RawDeclKind::Struct(fields) = &decl.kind else {
                return decl.name.clone();
            };
            let mut parts = Vec::new();
            for (idx, field) in fields.iter().enumerate().take(FORMAT_MAX_ITEMS) {
                let rendered = match ctx.field(value, idx) {
                    Ok(child) => format_value_inner(ctx, schema, verified, &child, depth + 1),
                    Err(_) => "?".to_owned(),
                };
                parts.push(format!("{}: {rendered}", field.name));
            }
            if fields.len() > FORMAT_MAX_ITEMS {
                parts.push(format!("... (+{} more)", fields.len() - FORMAT_MAX_ITEMS));
            }
            format!("{} {{ {} }}", decl.name, parts.join(", "))
        }
        CheckedValueKind::Enum => {
            let Some(ty) = value.nominal_type() else {
                return "<Enum>".to_owned();
            };
            let Ok(decl) = schema.declaration(ty) else {
                return "<Enum>".to_owned();
            };
            let RawDeclKind::Enum(variants) = &decl.kind else {
                return decl.name.clone();
            };
            let Ok(variant_idx) = ctx.variant(value) else {
                return decl.name.clone();
            };
            let Some(variant) = variants.get(variant_idx) else {
                return decl.name.clone();
            };
            if variant.payloads.is_empty() {
                return format!("{}::{}", decl.name, variant.name);
            }
            let mut parts = Vec::new();
            for idx in 0..variant.payloads.len().min(FORMAT_MAX_ITEMS) {
                let rendered = match ctx.payload(value, idx) {
                    Ok(child) => format_value_inner(ctx, schema, verified, &child, depth + 1),
                    Err(_) => "?".to_owned(),
                };
                parts.push(rendered);
            }
            format!("{}::{}({})", decl.name, variant.name, parts.join(", "))
        }
        CheckedValueKind::BytesView => {
            let len = ctx.as_view_bytes(value).map(|b| b.len()).unwrap_or(0);
            format!("BytesView({len} bytes)")
        }
    }
}

/// Computes net unclosed delimiter depth (`{`, `(`, `[`) while ignoring comments
/// and string literals (normal, raw `r"..."` / `r#"..."#`, and format `f"..."`).
fn delimiter_depth(text: &str) -> i32 {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0i32;
    while i < bytes.len() {
        let b = bytes[i];
        // Line comment `// ...`
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Raw string `r"..."` or `r#"..."#`
        if b == b'r' {
            let mut j = i + 1;
            let mut hashes = 0usize;
            while j < bytes.len() && bytes[j] == b'#' {
                hashes += 1;
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'"' {
                i = j + 1;
                while i < bytes.len() {
                    if bytes[i] == b'"' {
                        let mut k = i + 1;
                        let mut matched = 0usize;
                        while matched < hashes && k < bytes.len() && bytes[k] == b'#' {
                            matched += 1;
                            k += 1;
                        }
                        if matched == hashes {
                            i = k;
                            break;
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        // Normal or format string `"..."` / `f"..."`
        if b == b'"' || (b == b'f' && bytes.get(i + 1) == Some(&b'"')) {
            i += if b == b'f' { 2 } else { 1 };
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 2;
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        match b {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    depth
}

fn repl_help() -> &'static str {
    concat!(
        "Qi REPL commands:\n",
        "  :help, :h          Show this help message\n",
        "  :show              Show current imports, declarations, and statements\n",
        "  :load <FILE.qi>    Load imports, types, and functions from a .qi file\n",
        "  :limit <N>         Set instruction limit per evaluation (default 250000)\n",
        "  :reset             Clear all bindings, declarations, and imports\n",
        "  :quit, :exit, :q   Exit the REPL\n",
        "\n",
        "Tips:\n",
        "  - Standard library modules auto-attach on import (e.g. `import qi_std.json as json`)\n",
        "  - Unclosed `{`, `(`, `[` automatically continue on the next line\n",
        "  - Every evaluation runs in the bounded checked VM (safe against infinite loops)\n",
    )
}

pub(crate) fn run() -> u8 {
    let interactive = io::stdin().is_terminal();
    let stdin = io::stdin();
    let mut reader = stdin.lock();
    let stdout = io::stdout();
    let mut out = stdout.lock();

    if interactive {
        let _ = writeln!(
            out,
            "Qi v{} REPL — type :help for commands, :quit to exit (qi_std auto-attached)",
            env!("CARGO_PKG_VERSION")
        );
    }

    let mut session = ReplSession::new();
    let mut buffer = String::new();
    let mut line = String::new();

    loop {
        if interactive {
            let prompt = if buffer.is_empty() { "qi> " } else { "... " };
            if write!(out, "{prompt}").is_err() || out.flush().is_err() {
                break;
            }
        }
        line.clear();
        let read = match reader.read_line(&mut line) {
            Ok(n) => n,
            Err(error) => {
                eprintln!("qi repl: {error}");
                return 1;
            }
        };
        if read == 0 {
            if !buffer.trim().is_empty() {
                let _ = session.eval_input(&buffer, &mut out);
                let _ = out.flush();
            }
            if interactive {
                let _ = writeln!(out);
            }
            break;
        }

        let trimmed = line.trim();
        if buffer.is_empty() && trimmed.starts_with(':') {
            let mut parts = trimmed.splitn(2, char::is_whitespace);
            let cmd = parts.next().unwrap_or("");
            let arg = parts.next().unwrap_or("").trim();
            match cmd {
                ":quit" | ":exit" | ":q" => break,
                ":help" | ":h" => {
                    let _ = write!(out, "{}", repl_help());
                }
                ":show" => {
                    let _ = session.show_state(&mut out);
                }
                ":reset" => {
                    session.reset();
                    let _ = writeln!(out, "session cleared");
                }
                ":load" => {
                    if arg.is_empty() {
                        let _ = writeln!(out, "usage: :load <FILE.qi>");
                    } else {
                        let _ = session.load_file(arg, &mut out);
                    }
                }
                ":limit" => {
                    match arg.parse::<u64>() {
                        Ok(n) if (1..=MAX_REPL_INSTRUCTIONS).contains(&n) => {
                            session.max_instructions = n;
                            let _ = writeln!(out, "instruction limit set to {n}");
                        }
                        _ => {
                            let _ = writeln!(
                                out,
                                "usage: :limit <N> (integer between 1 and {MAX_REPL_INSTRUCTIONS})"
                            );
                        }
                    }
                }
                _ => {
                    let _ = writeln!(
                        out,
                        "unknown REPL command `{cmd}`; type :help for available commands"
                    );
                }
            }
            let _ = out.flush();
            continue;
        }

        if buffer.is_empty() && trimmed.is_empty() {
            continue;
        }

        if !buffer.is_empty() {
            buffer.push('\n');
        }
        buffer.push_str(line.trim_end_matches(&['\r', '\n'][..]));

        if delimiter_depth(&buffer) > 0 {
            continue;
        }

        let input = std::mem::take(&mut buffer);
        let _ = session.eval_input(&input, &mut out);
        let _ = out.flush();
    }

    0
}
