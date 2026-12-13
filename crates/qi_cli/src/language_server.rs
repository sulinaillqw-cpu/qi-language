//! Bounded stdio JSON-RPC and in-memory source-oriented editor services.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread;

use lyi_diagnostics::{LabelStyle, SourceId, SourceMap};
use qi_frontend::{
    analyze_with_navigation_controlled, lexer, parser, syntax_controlled, CompileAbort,
    CompileControl, ControlledCompileError, QiSourceFile,
};
use serde_json::{json, Value};

use crate::project;

#[path = "language_server_refactor.rs"]
mod refactor;

// Analysis and refactoring validation must enumerate the same project graph,
// including dependency sources and new documents that have not reached disk.
fn load_project_sources(
    root: &Path,
    documents: &BTreeMap<PathBuf, Arc<Document>>,
) -> Result<project::Package, crate::CliError> {
    let mut package = match project::load(root) {
        Ok(package) => package,
        Err(error) => {
            // Standalone `.qi` file mode: when there is no `qi.toml` at workspace
            // root, analyze open documents directly with auto-attached `qi_std`.
            if !root.join("qi.toml").exists() && !documents.is_empty() {
                let mut sources = Vec::with_capacity(documents.len());
                let mut physical_paths = BTreeMap::new();
                for (index, (path, document)) in documents.iter().enumerate() {
                    let logical_name = if documents.len() == 1 {
                        "src/main.qi".to_owned()
                    } else {
                        format!("src/standalone_{index}.qi")
                    };
                    physical_paths.insert(logical_name.clone(), path.clone());
                    sources.push(QiSourceFile {
                        name: logical_name,
                        text: document.text.clone(),
                    });
                }
                let mut attached = qi_host_sdk::stdlib::attach_qi_std(
                    &sources,
                    qi_host_sdk::StdAttachmentMode::Auto,
                );
                attached.sort_by(|left, right| left.name.cmp(&right.name));
                return Ok(project::Package {
                    name: "standalone".to_owned(),
                    sources: attached,
                    own_paths: Vec::new(),
                    manifests: Vec::new(),
                    physical_paths,
                    has_explicit_qi_std: false,
                });
            }
            return Err(error);
        }
    };
    for file in &mut package.sources {
        if let Some(document) = package
            .physical_paths
            .get(&file.name)
            .and_then(|path| documents.get(&normalize_path(path)))
        {
            file.text = document.text.clone();
        }
    }
    let root = normalize_path(root);
    for (path, document) in documents {
        if package
            .physical_paths
            .values()
            .any(|loaded| normalize_path(loaded) == *path)
        {
            continue;
        }
        let Ok(relative) = path.strip_prefix(&root) else {
            continue;
        };
        let name = relative.to_string_lossy().replace('\\', "/");
        if name.starts_with("src/") && name.ends_with(".qi") {
            package.physical_paths.insert(name.clone(), path.clone());
            package.sources.push(QiSourceFile {
                name,
                text: document.text.clone(),
            });
        }
    }
    package
        .sources
        .sort_by(|left, right| left.name.cmp(&right.name));
    Ok(package)
}

const MAX_HEADER: usize = 8192;
const MAX_BODY: usize = 8 * 1_048_576;
const MAX_PENDING_QUERIES: usize = 64;
const MAX_PENDING_QUERY_BYTES: usize = 1_048_576;

fn protocol_error(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}

pub(crate) fn read_message(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut header_bytes = 0usize;
    let mut length = None;
    loop {
        let mut line = Vec::new();
        let remaining = MAX_HEADER.saturating_sub(header_bytes);
        let read = reader
            .by_ref()
            .take((remaining + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if read == 0 && header_bytes == 0 {
            return Ok(None);
        }
        header_bytes += read;
        if read == 0 || header_bytes > MAX_HEADER || !line.ends_with(b"\r\n") || !line.is_ascii() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid or oversized LSP header",
            ));
        }
        if line == b"\r\n" {
            break;
        }
        let header = std::str::from_utf8(&line[..line.len() - 2]).map_err(protocol_error)?;
        let (name, value) = header
            .split_once(':')
            .ok_or_else(|| protocol_error("malformed LSP header"))?;
        if name.eq_ignore_ascii_case("Content-Length") {
            if length.is_some()
                || value.trim().is_empty()
                || !value.trim().bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(protocol_error("invalid or duplicate Content-Length"));
            }
            let size = value.trim().parse::<usize>().map_err(protocol_error)?;
            if size > MAX_BODY {
                return Err(protocol_error("LSP message exceeds 8 MiB"));
            }
            length = Some(size);
        }
    }
    let length = length.ok_or_else(|| protocol_error("Content-Length is required"))?;
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(Some(body))
}

pub(crate) fn send(writer: &mut impl Write, message: &Value) -> io::Result<()> {
    let body = serde_json::to_vec(message).map_err(protocol_error)?;
    if body.len() > MAX_BODY {
        return Err(protocol_error("LSP response exceeds 8 MiB"));
    }
    write!(writer, "Content-Length: {}\r\n\r\n", body.len())?;
    writer.write_all(&body)?;
    writer.flush()
}

fn percent_decode(text: &str) -> Option<String> {
    let mut output = Vec::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let pair = text.get(index + 1..index + 3)?;
            output.push(u8::from_str_radix(pair, 16).ok()?);
            index += 3;
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(output).ok()
}

fn uri_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    if rest.contains(['?', '#']) {
        return None;
    }
    let mut path = percent_decode(rest)?;
    if path.starts_with("localhost/") {
        path = path[9..].to_owned();
    }
    if cfg!(windows) && path.starts_with('/') && path.as_bytes().get(2) == Some(&b':') {
        path.remove(0);
    } else if !path.starts_with('/') {
        if cfg!(windows) {
            path = format!("//{path}");
        } else {
            return None;
        }
    }
    let path = PathBuf::from(path);
    if path.is_absolute() {
        Some(normalize_path(&path))
    } else {
        None
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    if let Ok(path) = fs::canonicalize(path) {
        return path;
    }
    // Unsaved files do not exist yet. Preserve the canonical parent identity
    // (including Windows extended path prefixes) when matching workspace roots.
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        if let Ok(parent) = fs::canonicalize(parent) {
            return parent.join(name);
        }
    }
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            component => result.push(component.as_os_str()),
        }
    }
    result
}

fn file_uri(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('\\', "/");
    if let Some(stripped) = text.strip_prefix("//?/") {
        text = stripped.to_owned();
    }
    if let Some(stripped) = text.strip_prefix("UNC/") {
        text = format!("//{stripped}");
    }
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    if encoded.starts_with("//") {
        format!("file:{encoded}")
    } else if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

/// LSP characters count UTF-16 code units. Compiler spans count UTF-8 bytes.
struct SourcePositions<'a> {
    text: &'a str,
    lines: Vec<usize>,
}

impl<'a> SourcePositions<'a> {
    fn new(text: &'a str) -> Self {
        let mut lines = vec![0];
        lines.extend(
            text.bytes()
                .enumerate()
                .filter_map(|(index, byte)| (byte == b'\n').then_some(index + 1)),
        );
        Self { text, lines }
    }

    fn position(&self, byte: usize) -> Value {
        Self::position_in(self.text, &self.lines, byte)
    }

    fn position_in(text: &str, lines: &[usize], byte: usize) -> Value {
        let mut byte = byte.min(text.len());
        while !text.is_char_boundary(byte) {
            byte -= 1;
        }
        let line = lines.partition_point(|start| *start <= byte) - 1;
        let character = text[lines[line]..byte].encode_utf16().count();
        json!({"line": line, "character": character})
    }
}

fn offset(text: &str, value: &Value) -> Option<usize> {
    let line = usize::try_from(value["line"].as_u64()?).ok()?;
    let column = usize::try_from(value["character"].as_u64()?).ok()?;
    let mut start = 0;
    for _ in 0..line {
        start += text.get(start..)?.find('\n')? + 1;
    }
    let tail = text
        .get(start..)?
        .split('\n')
        .next()?
        .trim_end_matches('\r');
    let mut units = 0;
    for (index, character) in tail.char_indices() {
        if units == column {
            return Some(start + index);
        }
        units += character.len_utf16();
        if units > column {
            return None;
        }
    }
    if units == column {
        Some(start + tail.len())
    } else {
        None
    }
}

struct Document {
    uri: String,
    text: String,
    version: i64,
}
#[derive(Clone)]
struct Context {
    module: String,
    package: Option<String>,
    imports: BTreeMap<String, String>,
    flat: bool,
}
#[derive(Clone)]
struct Symbol {
    name: String,
    module: String,
    path: PathBuf,
    detail: String,
    doc: Option<String>,
    fields: Vec<(String, String)>,
    location: Value,
    kind: u32,
    flat: bool,
    is_private: bool,
}

#[derive(Clone)]
struct CachedBindingType {
    name: String,
    start: usize,
    end: usize,
    /// Raw resolved schema type name (may be `_qi_module_...` or `List<...>` or scalar).
    type_name: String,
    show_inlay_hint: bool,
}

fn display_type_name(raw: &str) -> String {
    if let Some(inner) = raw.strip_prefix("List<").and_then(|s| s.strip_suffix('>')) {
        return format!("List<{}>", display_type_name(inner));
    }
    let (_, short) = qi_frontend::decode_schema_type_name(raw);
    short
}

const KNOWN_STDLIB_MODULES: &[&str] = &[
    "codec", "datetime", "decimal", "hash", "json", "jwt", "list", "net", "pattern", "text",
];

fn extract_missing_stdlib_import(message: &str, text: &str) -> Option<&'static str> {
    let ident = message.split('`').nth(1)?;
    let root = ident.split('.').next().unwrap_or(ident);
    let &matched = KNOWN_STDLIB_MODULES.iter().find(|&&m| m == root)?;
    let needle_a = format!("import qi_std.{matched}");
    let needle_b = format!("import {matched}");
    if text.lines().any(|line| {
        let t = line.trim_start();
        t.starts_with(&needle_a) || t.starts_with(&needle_b)
    }) {
        return None;
    }
    Some(matched)
}

fn import_insert_line(text: &str) -> usize {
    let mut insert_line = 0usize;
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.starts_with("module ") || trimmed.starts_with("import ") {
            insert_line = idx + 1;
        } else {
            break;
        }
    }
    insert_line
}

fn format_type_name(ty: &qi_frontend::ast::TypeName) -> String {
    use qi_frontend::ast::TypeName;
    match ty {
        TypeName::Int => "Int".to_owned(),
        TypeName::Float => "Float".to_owned(),
        TypeName::Bool => "Bool".to_owned(),
        TypeName::String => "String".to_owned(),
        TypeName::Named { name, .. } => name.clone(),
        TypeName::List { element, .. } => format!("List<{}>", format_type_name(element)),
        TypeName::FixedArray { element, len, .. } => {
            format!("[{}; {len}]", format_type_name(element))
        }
        TypeName::Applied { name, args, .. } => {
            let rendered: Vec<String> = args.iter().map(format_type_name).collect();
            format!("{name}<{}>", rendered.join(", "))
        }
        TypeName::Function {
            parameters,
            return_type,
            ..
        } => {
            let params: Vec<String> = parameters.iter().map(format_type_name).collect();
            match return_type {
                Some(ret) => format!("fun({}) -> {}", params.join(", "), format_type_name(ret)),
                None => format!("fun({})", params.join(", ")),
            }
        }
    }
}

fn extract_did_you_mean(message: &str) -> Option<&str> {
    let rest = message.split("did you mean `").nth(1)?;
    let suggestion = rest.split('`').next()?;
    if suggestion.is_empty() {
        None
    } else {
        Some(suggestion)
    }
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn extract_type_token(raw: &str) -> Option<String> {
    let trimmed = raw.trim_start();
    let end = trimmed
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(*b, b'_' | b'.'))
        .count();
    if end == 0 {
        None
    } else {
        Some(trimmed[..end].to_owned())
    }
}

fn infer_local_var_type(
    text: &str,
    at: usize,
    var_name: &str,
    symbols: &[Symbol],
    path: &Path,
    context: Option<&Context>,
    resolve_module: &dyn Fn(&Context, &str) -> Option<String>,
) -> Option<String> {
    let prefix = text.get(..at.min(text.len()))?;
    // Scope search to the enclosing `fun ...` block when present.
    let fn_start = prefix
        .match_indices("fun ")
        .map(|(idx, _)| idx)
        .filter(|&idx| idx == 0 || !is_ident_byte(prefix.as_bytes()[idx - 1]))
        .last()
        .unwrap_or(0);
    let scope_text = &prefix[fn_start..];

    // 1. Check `let <var_name> = ...` bindings from latest to earliest before cursor.
    for line in scope_text.lines().rev() {
        let trimmed = line.trim();
        let Some(after_let) = trimmed.strip_prefix("let ") else {
            continue;
        };
        let Some(rest) = after_let.strip_prefix(var_name) else {
            continue;
        };
        if rest.as_bytes().first().is_some_and(|b| is_ident_byte(*b)) {
            continue;
        }
        let Some(rhs) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let rhs = rhs.trim_start();
        if let Some(ctor_or_call) = extract_type_token(rhs) {
            let after_tok = rhs[ctor_or_call.len()..].trim_start();
            // Handle generic constructor `Pair<Int>(...)` or plain `User(...)` / `mod.User(...)`.
            let is_call_like = after_tok.starts_with('(') || after_tok.starts_with('<');
            if is_call_like {
                // Direct struct constructor?
                let last_seg = ctor_or_call.rsplit('.').next().unwrap_or(&ctor_or_call);
                if last_seg
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_uppercase())
                {
                    return Some(ctor_or_call);
                }
                // Function call returning a struct (`fun make() -> User` or `mod.make() -> mod.User`)?
                let matching_fn = if let Some((alias, fn_name)) = ctor_or_call.split_once('.') {
                    context
                        .and_then(|ctx| resolve_module(ctx, alias))
                        .and_then(|module| {
                            symbols
                                .iter()
                                .find(|s| s.kind == 3 && s.module == module && s.name == fn_name)
                        })
                } else {
                    symbols
                        .iter()
                        .find(|s| s.kind == 3 && (s.path == path || s.flat) && s.name == ctor_or_call)
                };
                if let Some(sym) = matching_fn {
                    if let Some((_, ret_part)) = sym.detail.split_once("->") {
                        if let Some(ret_ty) = extract_type_token(ret_part) {
                            // Preserve module qualifier when function belongs to an imported alias.
                            if !ret_ty.contains('.') {
                                if let Some((alias, _)) = ctor_or_call.split_once('.') {
                                    return Some(format!("{alias}.{ret_ty}"));
                                }
                            }
                            return Some(ret_ty);
                        }
                    }
                }
            }
        }
    }

    // 2. Check enclosing function parameter list `fun name(a: TypeA, b: mod.TypeB)`.
    if let Some(open_paren) = scope_text.find('(') {
        if let Some(close_rel) = scope_text[open_paren + 1..].find(')') {
            let params_str = &scope_text[open_paren + 1..open_paren + 1 + close_rel];
            for param in params_str.split(',') {
                let param = param.trim();
                let Some((pname, ptype)) = param.split_once(':') else {
                    continue;
                };
                if pname.trim() == var_name {
                    return extract_type_token(ptype);
                }
            }
        }
    }
    None
}

/// Extracts contiguous `///` doc-comment lines immediately preceding the
/// declaration line at `decl_offset` (UTF-8 byte offset inside `text`).
fn extract_doc_comment(text: &str, decl_offset: usize) -> Option<String> {
    let clamped = decl_offset.min(text.len());
    let prefix = text.get(..clamped)?;
    let line_start = prefix.rfind('\n').map_or(0, |pos| pos + 1);
    let before = text.get(..line_start)?;
    let mut lines: Vec<&str> = Vec::new();
    for raw_line in before.lines().rev() {
        let trimmed = raw_line.trim_start_matches([' ', '\t']).trim_end_matches('\r');
        if let Some(rest) = trimmed.strip_prefix("///") {
            if rest.starts_with('/') {
                break;
            }
            lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        } else {
            break;
        }
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    let doc = lines.join("\n").trim().to_owned();
    if doc.is_empty() {
        None
    } else {
        Some(doc)
    }
}

fn completion_item(symbol: &Symbol) -> Value {
    let mut item = json!({
        "label": symbol.name,
        "kind": symbol.kind,
        "detail": symbol.detail,
    });
    if let Some(doc) = &symbol.doc {
        item["documentation"] = json!({"kind": "markdown", "value": doc});
    }
    item
}

#[derive(Clone)]
struct ResolvedDefinition {
    start: usize,
    end: usize,
    location: Value,
}

struct Server {
    root: PathBuf,
    initialized: bool,
    shutdown: bool,
    documents: BTreeMap<PathBuf, Arc<Document>>,
    published: BTreeSet<String>,
    symbols: Vec<Symbol>,
    contexts: BTreeMap<PathBuf, Context>,
    definitions: BTreeMap<PathBuf, Vec<ResolvedDefinition>>,
    binding_types: BTreeMap<PathBuf, Vec<CachedBindingType>>,
    snapshot: Option<Arc<refactor::Snapshot>>,
    generation: u64,
    analyzed_generation: u64,
    analysis_dirty: bool,
    analysis_failed: bool,
}

struct AnalysisJob {
    generation: u64,
    root: PathBuf,
    documents: BTreeMap<PathBuf, Arc<Document>>,
}

struct CompletedAnalysis {
    symbols: Vec<Symbol>,
    contexts: BTreeMap<PathBuf, Context>,
    definitions: BTreeMap<PathBuf, Vec<ResolvedDefinition>>,
    binding_types: BTreeMap<PathBuf, Vec<CachedBindingType>>,
    snapshot: Option<Arc<refactor::Snapshot>>,
    diagnostics: BTreeMap<String, Vec<Value>>,
}

enum Event {
    Input(io::Result<Option<Vec<u8>>>),
    Analysis {
        generation: u64,
        result: Result<CompletedAnalysis, ()>,
    },
    Query {
        ticket: u64,
        generation: u64,
        result: refactor::QueryResult,
    },
}

struct QueryJob {
    ticket: u64,
    generation: u64,
    snapshot: Arc<refactor::Snapshot>,
    method: String,
    params: Value,
    path: PathBuf,
    at: usize,
    cancelled: Arc<AtomicBool>,
}

#[derive(Default)]
struct WorkQueue {
    analysis: Option<AnalysisJob>,
    queries: VecDeque<QueryJob>,
}

enum Work {
    Analysis(AnalysisJob),
    Query(QueryJob),
}

struct AnalysisQueue {
    latest: AtomicU64,
    active: AtomicU64,
    stopped: AtomicBool,
    pending: Mutex<WorkQueue>,
    active_query: AtomicU64,
    ready: Condvar,
}

struct AnalysisWorker {
    queue: Arc<AnalysisQueue>,
}

struct GenerationControl<'a> {
    queue: &'a AnalysisQueue,
    generation: u64,
}

struct QueryControl<'a> {
    generation: GenerationControl<'a>,
    cancelled: &'a AtomicBool,
}

impl CompileControl for QueryControl<'_> {
    fn observe(&self, work: u64) -> Result<(), CompileAbort> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(CompileAbort::Cancelled);
        }
        self.generation.observe(work)
    }
}

impl CompileControl for GenerationControl<'_> {
    fn observe(&self, _work: u64) -> Result<(), CompileAbort> {
        if self.queue.stopped.load(Ordering::Acquire)
            || self.queue.latest.load(Ordering::Acquire) != self.generation
        {
            Err(CompileAbort::Cancelled)
        } else {
            Ok(())
        }
    }
}

impl AnalysisWorker {
    fn new(root: PathBuf, sender: mpsc::SyncSender<Event>) -> io::Result<Self> {
        let queue = Arc::new(AnalysisQueue {
            latest: AtomicU64::new(0),
            active: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
            pending: Mutex::new(WorkQueue::default()),
            active_query: AtomicU64::new(0),
            ready: Condvar::new(),
        });
        let shared = queue.clone();
        // Workers only read project data. The executable may finish while stdin
        // or an OS file read is blocked, so process shutdown never joins them.
        thread::Builder::new()
            .name("qi-lsp-analysis".into())
            .spawn(move || {
                let mut analysis = Server::at_root(root);
                loop {
                    let job = {
                        let mut pending = shared.pending.lock().unwrap();
                        loop {
                            if shared.stopped.load(Ordering::Acquire) {
                                return;
                            }
                            if let Some(job) = pending.analysis.take() {
                                break Work::Analysis(job);
                            }
                            if let Some(job) = pending.queries.pop_front() {
                                break Work::Query(job);
                            }
                            pending = shared.ready.wait(pending).unwrap();
                        }
                    };
                    let job = match job {
                        Work::Analysis(job) => job,
                        Work::Query(job) => {
                            let control = QueryControl {
                                generation: GenerationControl {
                                    queue: &shared,
                                    generation: job.generation,
                                },
                                cancelled: &job.cancelled,
                            };
                            if control.observe(0).is_err() {
                                continue;
                            }
                            shared.active_query.store(job.ticket, Ordering::Release);
                            let result =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    job.snapshot.request(
                                        &job.method,
                                        &job.path,
                                        job.at,
                                        &job.params,
                                        &control,
                                    )
                                }))
                                .unwrap_or(Err((-32603, "editor query failed")));
                            shared.active_query.store(0, Ordering::Release);
                            if control.observe(0).is_ok()
                                && sender
                                    .send(Event::Query {
                                        ticket: job.ticket,
                                        generation: job.generation,
                                        result,
                                    })
                                    .is_err()
                            {
                                return;
                            }
                            continue;
                        }
                    };
                    let generation = job.generation;
                    shared.active.store(generation, Ordering::Release);
                    analysis.root = job.root;
                    analysis.documents = job.documents;
                    let control = GenerationControl {
                        queue: &shared,
                        generation,
                    };
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        analysis.analyze(&control)
                    }));
                    let result = match outcome {
                        Ok(Some(diagnostics)) => Ok(CompletedAnalysis {
                            symbols: analysis.symbols.clone(),
                            contexts: analysis.contexts.clone(),
                            definitions: analysis.definitions.clone(),
                            binding_types: analysis.binding_types.clone(),
                            snapshot: analysis.snapshot.clone(),
                            diagnostics,
                        }),
                        Ok(None) => {
                            shared.active.store(0, Ordering::Release);
                            continue;
                        }
                        Err(_) => {
                            analysis = Server::at_root(analysis.root.clone());
                            Err(())
                        }
                    };
                    shared.active.store(0, Ordering::Release);
                    if control.observe(0).is_err() {
                        continue;
                    }
                    if sender.send(Event::Analysis { generation, result }).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { queue })
    }

    fn submit(&self, server: &Server) {
        self.queue
            .latest
            .store(server.generation, Ordering::Release);
        let mut pending = self.queue.pending.lock().unwrap();
        pending.queries.clear();
        pending.analysis = Some(AnalysisJob {
            generation: server.generation,
            root: server.root.clone(),
            documents: server.documents.clone(),
        });
        self.queue.ready.notify_one();
    }

    fn stop(&self) {
        self.queue.stopped.store(true, Ordering::Release);
        let mut pending = self.queue.pending.lock().unwrap();
        pending.analysis.take();
        pending.queries.clear();
        self.queue.ready.notify_one();
    }

    fn status(&self, server: &Server, pending_queries: usize) -> Value {
        let pending = self.queue.pending.lock().unwrap();
        json!({
            "generation": server.generation, "analyzedGeneration": server.analyzed_generation,
            "activeGeneration": self.queue.active.load(Ordering::Acquire),
            "queuedGeneration": pending.analysis.as_ref().map(|job| job.generation),
            "activeQuery": self.queue.active_query.load(Ordering::Acquire), "queuedQueries": pending.queries.len(),
            "pendingQueries": pending_queries, "maxPendingQueries": MAX_PENDING_QUERIES,
            "maxPendingQueryBytes": MAX_PENDING_QUERY_BYTES,
        })
    }

    fn query(&self, server: &Server, query: &PendingQuery) -> Result<(), (i64, &'static str)> {
        let (path, document, _) = server
            .selected(&query.params)
            .ok_or((-32602, "document or UTF-16 position is invalid"))?;
        let at = offset(&document.text, &query.params["position"]).unwrap();
        let snapshot = server
            .snapshot
            .clone()
            .ok_or((-32803, "the current project has no checked source snapshot"))?;
        let mut pending = self.queue.pending.lock().unwrap();
        // Cancelled queued jobs are removed before accepting another request.
        pending
            .queries
            .retain(|job| !job.cancelled.load(Ordering::Acquire));
        pending.queries.push_back(QueryJob {
            ticket: query.ticket,
            generation: server.generation,
            snapshot,
            method: query.method.clone(),
            params: query.params.clone(),
            path: path.clone(),
            at,
            cancelled: query.cancelled.clone(),
        });
        self.queue.ready.notify_one();
        Ok(())
    }
}

impl Drop for AnalysisWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

struct PendingQuery {
    ticket: u64,
    id: Value,
    method: String,
    params: Value,
    bytes: usize,
    cancelled: Arc<AtomicBool>,
    dispatched: bool,
}

fn module_name(file: &QiSourceFile, declared: Option<&str>) -> (String, bool) {
    let (package, relative) = if let Some(dependency) = file.name.strip_prefix("deps/") {
        let (alias, relative) = dependency.split_once('/').unwrap_or((dependency, ""));
        (Some(alias), relative)
    } else {
        (None, file.name.as_str())
    };
    let derived = relative
        .strip_prefix("src/")
        .unwrap_or(relative)
        .trim_end_matches(".qi")
        .replace('/', ".");
    let mut module = declared.unwrap_or(&derived).to_owned();
    if let Some(package) = package {
        if module != package && !module.starts_with(&format!("{package}.")) {
            module = format!("{package}.{module}");
        }
    }
    let flat = package.is_none()
        && declared.is_none()
        && !relative
            .strip_prefix("src/")
            .unwrap_or(relative)
            .contains('/');
    (module, flat)
}

fn source_context(file: &QiSourceFile, unit: &qi_frontend::ast::SourceUnit) -> Context {
    let (module, flat) = module_name(
        file,
        unit.module
            .as_ref()
            .map(|declaration| declaration.name.as_str()),
    );
    let package = file
        .name
        .strip_prefix("deps/")
        .and_then(|path| path.split_once('/'))
        .map(|(alias, _)| alias.to_owned());
    Context {
        module,
        package,
        flat,
        imports: unit
            .imports
            .iter()
            .map(|import| (import.alias.clone(), import.module.clone()))
            .collect(),
    }
}

fn incomplete_context(
    file: &QiSourceFile,
    id: SourceId,
    tokens: &[lexer::Token],
) -> Option<Context> {
    let end = tokens.iter().position(|token| {
        matches!(
            token.kind,
            lexer::TokenKind::KwFun
                | lexer::TokenKind::KwConst
                | lexer::TokenKind::KwStruct
                | lexer::TokenKind::KwEnum
                | lexer::TokenKind::KwInterface
                | lexer::TokenKind::KwImpl
                | lexer::TokenKind::Eof
        )
    })?;
    let mut header = tokens[..end].to_vec();
    header.push(lexer::Token {
        kind: lexer::TokenKind::Eof,
        span: lyi_diagnostics::Span::empty(id, tokens[end].span.start()),
    });
    parser::parse(id, &file.name, &header)
        .ok()
        .map(|unit| source_context(file, &unit))
}

impl Server {
    fn new() -> io::Result<Self> {
        Ok(Self::at_root(std::env::current_dir()?))
    }

    fn at_root(root: PathBuf) -> Self {
        Self {
            root,
            initialized: false,
            shutdown: false,
            documents: BTreeMap::new(),
            published: BTreeSet::new(),
            symbols: Vec::new(),
            contexts: BTreeMap::new(),
            definitions: BTreeMap::new(),
            binding_types: BTreeMap::new(),
            snapshot: None,
            generation: 0,
            analyzed_generation: 0,
            analysis_dirty: false,
            analysis_failed: false,
        }
    }

    fn index(
        &mut self,
        files: &[QiSourceFile],
        paths: &BTreeMap<String, PathBuf>,
        control: &dyn CompileControl,
    ) -> bool {
        let previous_symbols = std::mem::take(&mut self.symbols);
        let previous_contexts = std::mem::take(&mut self.contexts);
        for (index, file) in files.iter().enumerate() {
            if control.observe(0).is_err() {
                return false;
            }
            let (path, uri) = match paths.get(&file.name) {
                Some(p) => {
                    let normalized = normalize_path(p);
                    (normalized.clone(), file_uri(&normalized))
                }
                None if file.name.starts_with("deps/qi_std/") => {
                    (PathBuf::from(&file.name), format!("qi-std:///{}", file.name))
                }
                None => continue,
            };
            let id = SourceId::new(index as u32);
            let (tokens, unit) = match syntax_controlled(id, &file.name, &file.text, control) {
                Ok(syntax) => (Some(syntax.tokens), syntax.unit.ok()),
                Err(ControlledCompileError::Abort(_)) => return false,
                Err(ControlledCompileError::Diagnostics(_)) => (None, None),
            };
            let Some(unit) = unit else {
                self.symbols.extend(
                    previous_symbols
                        .iter()
                        .filter(|symbol| symbol.path == path)
                        .cloned(),
                );
                let context = tokens
                    .as_ref()
                    .and_then(|tokens| incomplete_context(file, id, tokens))
                    .or_else(|| previous_contexts.get(&path).cloned());
                if let Some(context) = context {
                    self.contexts.insert(path, context);
                }
                continue;
            };
            let context = source_context(file, &unit);
            let module = context.module.clone();
            let flat = context.flat;
            self.contexts.insert(path.clone(), context);
            let positions = SourcePositions::new(&file.text);
            for function in unit.functions {
                if control.observe(0).is_err() {
                    return false;
                }
                let detail = file.text
                    [function.span.start() as usize..function.body.span.start() as usize]
                    .trim()
                    .to_owned();
                let range = json!({"start": positions.position(function.name_span.start() as usize), "end": positions.position(function.name_span.end() as usize)});
                let doc = extract_doc_comment(&file.text, function.span.start() as usize);
                self.symbols.push(Symbol {
                    name: function.name,
                    module: module.clone(),
                    path: path.clone(),
                    detail,
                    doc,
                    fields: Vec::new(),
                    location: json!({"uri": uri, "range": range}),
                    kind: 3,
                    flat,
                    is_private: function.is_private,
                });
            }
            for declaration in unit.types {
                if control.observe(0).is_err() {
                    return false;
                }
                let (kind, fields) = match &declaration.kind {
                    qi_frontend::ast::TypeDeclKind::Struct(members) => (
                        "struct",
                        members
                            .iter()
                            .map(|f| (f.name.clone(), format_type_name(&f.ty)))
                            .collect(),
                    ),
                    qi_frontend::ast::TypeDeclKind::Enum(_) => ("enum", Vec::new()),
                };
                let range = json!({"start": positions.position(declaration.name_span.start() as usize), "end": positions.position(declaration.name_span.end() as usize)});
                let doc = extract_doc_comment(&file.text, declaration.name_span.start() as usize);
                self.symbols.push(Symbol {
                    detail: format!("{kind} {}", declaration.name),
                    doc,
                    fields,
                    name: declaration.name,
                    module: module.clone(),
                    path: path.clone(),
                    location: json!({"uri": uri, "range": range}),
                    kind: 7,
                    flat,
                    is_private: declaration.is_private,
                });
            }
        }
        control.observe(0).is_ok()
    }

    fn analyze(&mut self, control: &dyn CompileControl) -> Option<BTreeMap<String, Vec<Value>>> {
        let mut diagnostics: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for document in self.documents.values() {
            diagnostics.entry(document.uri.clone()).or_default();
        }
        match load_project_sources(&self.root, &self.documents) {
            Ok(package) => {
                if control.observe(0).is_err() {
                    return None;
                }
                let files = package.sources;
                let paths = package.physical_paths;
                if !self.index(&files, &paths, control) {
                    return None;
                }
                let mut map = SourceMap::new();
                let ids: Vec<_> = files
                    .iter()
                    .map(|file| map.add_source(&file.name, &file.text))
                    .collect();
                let positions: HashMap<_, _> = ids
                    .iter()
                    .copied()
                    .zip(files.iter().map(|file| SourcePositions::new(&file.text)))
                    .collect();
                let (analysis, navigation) =
                    analyze_with_navigation_controlled(&files, &ids, control);
                if let Err(ControlledCompileError::Abort(_)) = &analysis {
                    return None;
                }
                let valid = analysis.is_ok();
                // Filesystem identities belong to source files, so resolve them
                // once instead of performing I/O for each identifier binding.
                let mut source_locations = HashMap::new();
                for (file, id) in files.iter().zip(&ids) {
                    if control.observe(1).is_err() {
                        return None;
                    }
                    let Some(path) = paths.get(&file.name) else {
                        continue;
                    };
                    let path = normalize_path(path);
                    let uri = self
                        .documents
                        .get(&path)
                        .map(|document| document.uri.clone())
                        .unwrap_or_else(|| file_uri(&path));
                    source_locations.insert(*id, (path, uri));
                }
                self.definitions.clear();
                for definition in &navigation.definitions {
                    if control.observe(1).is_err() {
                        return None;
                    }
                    let (Some((source_path, _)), Some((_, uri))) = (
                        source_locations.get(&definition.occurrence.source_id()),
                        source_locations.get(&definition.declaration.source_id()),
                    ) else {
                        continue;
                    };
                    let range = json!({
                        "start": positions[&definition.declaration.source_id()].position(definition.declaration.start() as usize),
                        "end": positions[&definition.declaration.source_id()].position(definition.declaration.end() as usize),
                    });
                    self.definitions
                        .entry(source_path.clone())
                        .or_default()
                        .push(ResolvedDefinition {
                            start: definition.occurrence.start() as usize,
                            end: definition.occurrence.end() as usize,
                            location: json!({"uri": uri, "range": range}),
                        });
                }
                let mut source_texts: HashMap<SourceId, &str> = HashMap::new();
                for (file, id) in files.iter().zip(&ids) {
                    source_texts.insert(*id, file.text.as_str());
                }
                let mut next_binding_types: BTreeMap<PathBuf, Vec<CachedBindingType>> =
                    BTreeMap::new();
                let mut seen_bindings: std::collections::HashSet<(SourceId, usize, usize)> =
                    std::collections::HashSet::with_capacity(navigation.binding_types.len());
                for bt in &navigation.binding_types {
                    if control.observe(1).is_err() {
                        return None;
                    }
                    let Some((source_path, _)) = source_locations.get(&bt.declaration.source_id())
                    else {
                        continue;
                    };
                    let start = bt.declaration.start() as usize;
                    let end = bt.declaration.end() as usize;
                    if !seen_bindings.insert((bt.declaration.source_id(), start, end)) {
                        continue;
                    }
                    let Some(name) = source_texts
                        .get(&bt.declaration.source_id())
                        .and_then(|text| text.get(start..end))
                    else {
                        continue;
                    };
                    if name.is_empty() || name.starts_with("$qi$") {
                        continue;
                    }
                    next_binding_types
                        .entry(source_path.clone())
                        .or_default()
                        .push(CachedBindingType {
                            name: name.to_owned(),
                            start,
                            end,
                            type_name: bt.type_name.clone(),
                            show_inlay_hint: bt.show_inlay_hint,
                        });
                }
                if analysis.is_ok() {
                    self.binding_types = next_binding_types;
                } else {
                    let active_paths: std::collections::HashSet<&PathBuf> =
                        source_locations.values().map(|(path, _)| path).collect();
                    self.binding_types
                        .retain(|path, _| active_paths.contains(path));
                    for (path, entries) in next_binding_types {
                        self.binding_types.insert(path, entries);
                    }
                }
                if let Err(ControlledCompileError::Diagnostics(errors)) = analysis {
                    for error in errors {
                        if control.observe(1).is_err() {
                            return None;
                        }
                        let label = error
                            .labels()
                            .iter()
                            .find(|label| label.style() == LabelStyle::Primary)
                            .or_else(|| error.labels().first());
                        let Some(label) = label else {
                            continue;
                        };
                        let span = label.span();
                        let Some((_, uri)) = source_locations.get(&span.source_id()) else {
                            continue;
                        };
                        diagnostics.entry(uri.clone()).or_default().push(json!({
                            "range": {"start": positions[&span.source_id()].position(span.start() as usize), "end": positions[&span.source_id()].position(span.end() as usize)},
                            "severity": 1, "source": "qi", "code": error.code(), "message": error.message(),
                        }));
                    }
                }
                drop(positions);
                self.snapshot = Some(Arc::new(refactor::Snapshot::new(
                    &self.root,
                    files,
                    ids,
                    &paths,
                    &self.documents,
                    &package.manifests,
                    navigation,
                    valid,
                    control,
                )?));
            }
            Err(error) => {
                self.symbols.clear();
                self.contexts.clear();
                self.definitions.clear();
                self.binding_types.clear();
                self.binding_types.clear();
                self.snapshot = None;
                for values in diagnostics.values_mut() {
                    values.push(json!({"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "severity": 1, "source": "qi", "code": "QI0002", "message": error.render()}));
                }
            }
        }
        if control.observe(0).is_err() {
            return None;
        }
        Some(diagnostics)
    }

    fn publish(
        &mut self,
        mut diagnostics: BTreeMap<String, Vec<Value>>,
        writer: &mut impl Write,
    ) -> io::Result<()> {
        for old in &self.published {
            diagnostics.entry(old.clone()).or_default();
        }
        self.published = diagnostics
            .iter()
            .filter(|(_, values)| !values.is_empty())
            .map(|(uri, _)| uri.clone())
            .collect();
        for (uri, values) in diagnostics {
            let version = uri_path(&uri)
                .and_then(|path| self.documents.get(&path))
                .map(|document| document.version);
            send(
                writer,
                &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "version": version, "diagnostics": values}}),
            )?;
        }
        Ok(())
    }

    fn has_open_document(&self, params: &Value) -> bool {
        params["textDocument"]["uri"]
            .as_str()
            .and_then(uri_path)
            .is_some_and(|path| self.documents.contains_key(&path))
    }

    fn selected(&self, params: &Value) -> Option<(&PathBuf, &Document, String)> {
        let path = uri_path(params["textDocument"]["uri"].as_str()?)?;
        let (stored, document) = self.documents.get_key_value(&path)?;
        let at = offset(&document.text, &params["position"])?;
        let bytes = document.text.as_bytes();
        let part = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.';
        let mut start = at;
        let mut end = at;
        while start > 0 && part(bytes[start - 1]) {
            start -= 1;
        }
        while end < bytes.len() && part(bytes[end]) {
            end += 1;
        }
        Some((
            stored,
            document.as_ref(),
            document.text.get(start..end)?.to_owned(),
        ))
    }

    fn imported_module(&self, context: &Context, alias: &str) -> Option<String> {
        let module = context.imports.get(alias)?;
        if let Some(package) = &context.package {
            let local = format!("{package}.{module}");
            if self.symbols.iter().any(|symbol| symbol.module == local) {
                return Some(local);
            }
        }
        Some(module.clone())
    }

    fn candidates(&self, path: &Path, word: &str) -> Vec<&Symbol> {
        let Some(context) = self.contexts.get(path) else {
            return Vec::new();
        };
        if let Some((alias, name)) = word.split_once('.') {
            let Some(module) = self.imported_module(context, alias) else {
                return Vec::new();
            };
            return self
                .symbols
                .iter()
                .filter(|symbol| {
                    symbol.module == module && symbol.name == name && !symbol.is_private
                })
                .collect();
        }
        let local: Vec<_> = self
            .symbols
            .iter()
            .filter(|symbol| symbol.path == path && symbol.name == word)
            .collect();
        if !local.is_empty() {
            return local;
        }
        if context.flat {
            return self
                .symbols
                .iter()
                .filter(|symbol| symbol.flat && !symbol.is_private && symbol.name == word)
                .collect();
        }
        Vec::new()
    }

    fn lookup_struct_symbol(&self, path: &Path, type_name: &str) -> Option<&Symbol> {
        let context = self.contexts.get(path);
        let (decoded_mod, decoded_short) = qi_frontend::decode_schema_type_name(type_name);
        if let Some(module) = decoded_mod {
            if let Some(sym) = self.symbols.iter().find(|s| {
                s.kind == 7 && !s.fields.is_empty() && s.module == module && s.name == decoded_short
            }) {
                return Some(sym);
            }
        }
        if let Some((alias, name)) = type_name.split_once('.') {
            if let Some(module) = context.and_then(|ctx| self.imported_module(ctx, alias)) {
                if let Some(sym) = self
                    .symbols
                    .iter()
                    .find(|s| s.kind == 7 && !s.fields.is_empty() && s.module == module && s.name == name)
                {
                    return Some(sym);
                }
            }
        }
        self.symbols
            .iter()
            .find(|s| s.kind == 7 && !s.fields.is_empty() && s.path == path && s.name == decoded_short)
            .or_else(|| {
                let is_flat = context.is_some_and(|ctx| ctx.flat);
                if is_flat {
                    self.symbols.iter().find(|s| {
                        s.kind == 7 && !s.fields.is_empty() && s.flat && s.name == decoded_short
                    })
                } else {
                    None
                }
            })
            .or_else(|| {
                let bare = decoded_short.rsplit('.').next().unwrap_or(&decoded_short);
                self.symbols
                    .iter()
                    .find(|s| s.kind == 7 && !s.fields.is_empty() && s.name == bare)
            })
    }

    fn semantic_var_type(&self, path: &Path, text: &str, at: usize, var_name: &str) -> Option<String> {
        let entries = self.binding_types.get(path)?;
        let prefix = text.get(..at.min(text.len()))?;
        let fn_start = prefix
            .match_indices("fun ")
            .map(|(idx, _)| idx)
            .filter(|&idx| idx == 0 || !is_ident_byte(prefix.as_bytes()[idx - 1]))
            .last()
            .unwrap_or(0);
        entries
            .iter()
            .filter(|e| e.name == var_name && e.start >= fn_start && e.start <= at)
            .max_by_key(|e| e.start)
            .map(|e| e.type_name.clone())
    }

    fn complete_struct_fields(&self, path: &Path, document: &Document, at: usize, word: &str) -> Vec<Value> {
        let segments: Vec<&str> = word.split('.').collect();
        if segments.len() < 2 {
            return Vec::new();
        }
        let root_var = segments[0];
        if root_var.is_empty() {
            return Vec::new();
        }
        let context = self.contexts.get(path);
        let Some(mut current_type) = self
            .semantic_var_type(path, &document.text, at, root_var)
            .or_else(|| {
                infer_local_var_type(
                    &document.text,
                    at,
                    root_var,
                    &self.symbols,
                    path,
                    context,
                    &|ctx, alias| self.imported_module(ctx, alias),
                )
            })
        else {
            return Vec::new();
        };
        // Walk intermediate field accesses `seg[1..len-1]` (excluding the partial tail being completed).
        for &field_seg in &segments[1..segments.len() - 1] {
            let Some(sym) = self.lookup_struct_symbol(path, &current_type) else {
                return Vec::new();
            };
            let Some((_, next_ty)) = sym.fields.iter().find(|(fname, _)| fname == field_seg) else {
                return Vec::new();
            };
            current_type = next_ty.clone();
        }
        let Some(sym) = self.lookup_struct_symbol(path, &current_type) else {
            return Vec::new();
        };
        sym.fields
            .iter()
            .map(|(fname, ftype)| {
                json!({
                    "label": fname,
                    "kind": 5,
                    "detail": format!("{fname}: {ftype}"),
                })
            })
            .collect()
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, (i64, &'static str)> {
        if method == "initialize" {
            if self.initialized {
                return Err((-32600, "initialize already completed"));
            }
            if let Some(uri) = params["rootUri"]
                .as_str()
                .or_else(|| params["workspaceFolders"][0]["uri"].as_str())
            {
                self.root = uri_path(uri).ok_or((-32602, "workspace root must be a file URI"))?;
            }
            self.initialized = true;
            return Ok(
                json!({"capabilities": {"positionEncoding": "utf-16", "textDocumentSync": {"openClose": true, "change": 1},
                "completionProvider": {"triggerCharacters": ["."]}, "hoverProvider": true, "definitionProvider": true,
                "referencesProvider": true, "renameProvider": {"prepareProvider": true},
                "documentFormattingProvider": true, "codeActionProvider": true, "inlayHintProvider": true,
                "semanticTokensProvider": {
                    "legend": {
                        "tokenTypes": [
                            "keyword", "type", "function", "parameter", "variable",
                            "property", "enumMember", "string", "number", "comment", "operator"
                        ],
                        "tokenModifiers": []
                    },
                    "full": true
                }},
                "serverInfo": {"name": "qi", "version": env!("CARGO_PKG_VERSION")}}),
            );
        }
        if !self.initialized {
            return Err((-32002, "server is not initialized"));
        }
        if self.shutdown {
            return Err((-32600, "server has shut down"));
        }
        match method {
            "shutdown" => {
                self.shutdown = true;
                Ok(Value::Null)
            }
            "textDocument/completion" => {
                let (path, document, word) = self
                    .selected(params)
                    .ok_or((-32602, "document or UTF-16 position is invalid"))?;
                let at = offset(&document.text, &params["position"]).unwrap_or(0);
                let mut items: Vec<Value> = Vec::new();
                if let Some((alias, _)) = word.split_once('.') {
                    let mut matched_module = false;
                    if let Some(context) = self.contexts.get(path) {
                        if let Some(module) = self.imported_module(context, alias) {
                            matched_module = true;
                            items.extend(
                                self.symbols
                                    .iter()
                                    .filter(|symbol| symbol.module == module && !symbol.is_private)
                                    .map(completion_item),
                            );
                        }
                    }
                    if !matched_module {
                        items.extend(self.complete_struct_fields(path, document, at, &word));
                    }
                } else {
                    items.extend(
                        BUILTINS.iter().map(
                            |(name, detail)| json!({"label": name, "kind": 3, "detail": detail}),
                        ),
                    );
                    items.extend(
                        self.symbols
                            .iter()
                            .filter(|symbol| {
                                symbol.path == *path || (symbol.flat && !symbol.is_private)
                            })
                            .map(completion_item),
                    );
                    if let Some(context) = self.contexts.get(path) {
                        items.extend(context.imports.iter().map(|(alias, module)| json!({"label": alias, "kind": 9, "detail": format!("import {module}")})));
                    }
                }
                items.sort_by_key(|item| item["label"].as_str().unwrap_or("").to_owned());
                items.dedup_by(|left, right| left["label"] == right["label"]);
                Ok(json!({"isIncomplete": false, "items": items}))
            }
            "textDocument/hover" => {
                let (path, _, word) = self
                    .selected(params)
                    .ok_or((-32602, "document or UTF-16 position is invalid"))?;
                let matched = self.candidates(path, &word);
                if matched.is_empty() {
                    let detail = BUILTINS
                        .iter()
                        .find(|(name, _)| *name == word)
                        .map(|(_, detail)| (*detail).to_owned());
                    return Ok(detail
                        .map(|detail| json!({"contents": {"kind": "plaintext", "value": detail}}))
                        .unwrap_or(Value::Null));
                }
                let has_doc = matched.iter().any(|symbol| symbol.doc.is_some());
                if has_doc {
                    let sections: Vec<String> = matched
                        .iter()
                        .map(|symbol| match &symbol.doc {
                            Some(doc) => format!("```qi\n{}\n```\n\n{doc}", symbol.detail),
                            None => format!("```qi\n{}\n```", symbol.detail),
                        })
                        .collect();
                    Ok(json!({"contents": {"kind": "markdown", "value": sections.join("\n\n---\n\n")}}))
                } else {
                    let details: Vec<_> = matched
                        .iter()
                        .map(|symbol| symbol.detail.as_str())
                        .collect();
                    Ok(json!({"contents": {"kind": "plaintext", "value": details.join("\n")}}))
                }
            }
            "textDocument/definition" => {
                let (path, document, word) = self
                    .selected(params)
                    .ok_or((-32602, "document or UTF-16 position is invalid"))?;
                let at = offset(&document.text, &params["position"]).unwrap();
                let word_start = document.text.as_bytes()[..at]
                    .iter()
                    .rposition(|byte| {
                        !(byte.is_ascii_alphanumeric() || *byte == b'_' || *byte == b'.')
                    })
                    .map_or(0, |previous| previous + 1);
                if let Some(resolutions) = self.definitions.get(path) {
                    let resolution = resolutions
                        .iter()
                        .find(|resolution| resolution.start <= at && at < resolution.end)
                        .or_else(|| resolutions.iter().find(|resolution| resolution.end == at));
                    if let Some(resolution) = resolution {
                        return Ok(json!([resolution.location]));
                    }
                    // A checked local qualifier takes precedence over an import
                    // alias, including when its requested field is invalid.
                    if let Some((root, _)) = word.split_once('.') {
                        if resolutions.iter().any(|resolution| {
                            resolution.start == word_start
                                && resolution.end == word_start + root.len()
                        }) {
                            return Ok(json!([]));
                        }
                    }
                }
                if document.text[..word_start].trim_end().ends_with('.') {
                    return Ok(json!([]));
                }
                Ok(Value::Array(
                    self.candidates(path, &word)
                        .iter()
                        .map(|symbol| symbol.location.clone())
                        .collect(),
                ))
            }
            "textDocument/formatting" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .ok_or((-32602, "document URI is required"))?;
                let path = uri_path(uri).ok_or((-32602, "document URI must be a file URI"))?;
                let document = self
                    .documents
                    .get(&path)
                    .ok_or((-32602, "document is not open"))?;
                let formatted = crate::formatter::format_text(&document.text)
                    .map_err(|_| (-32603, "document contains lexical errors and cannot be formatted"))?;
                if formatted == document.text {
                    return Ok(json!([]));
                }
                let positions = SourcePositions::new(&document.text);
                let end = positions.position(document.text.len());
                Ok(json!([{
                    "range": {
                        "start": {"line": 0, "character": 0},
                        "end": end,
                    },
                    "newText": formatted,
                }]))
            }
            "textDocument/codeAction" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .ok_or((-32602, "document URI is required"))?;
                let path = uri_path(uri).ok_or((-32602, "document URI must be a file URI"))?;
                let document = self
                    .documents
                    .get(&path)
                    .ok_or((-32602, "document is not open"))?;
                let mut actions: Vec<Value> = Vec::new();
                let mut offered_imports: BTreeSet<&str> = BTreeSet::new();
                if let Some(diags) = params["context"]["diagnostics"].as_array() {
                    for diag in diags {
                        let Some(message) = diag["message"].as_str() else {
                            continue;
                        };
                        if let Some(suggestion) = extract_did_you_mean(message) {
                            if diag["range"].is_object() {
                                actions.push(json!({
                                    "title": format!("Replace with `{suggestion}`"),
                                    "kind": "quickfix",
                                    "isPreferred": true,
                                    "diagnostics": [diag],
                                    "edit": {
                                        "changes": {
                                            uri: [{
                                                "range": diag["range"],
                                                "newText": suggestion,
                                            }]
                                        }
                                    }
                                }));
                            }
                        }
                        if let Some(std_mod) = extract_missing_stdlib_import(message, &document.text) {
                            if offered_imports.insert(std_mod) {
                                let line = import_insert_line(&document.text);
                                actions.push(json!({
                                    "title": format!("Add `import qi_std.{std_mod} as {std_mod}`"),
                                    "kind": "quickfix",
                                    "isPreferred": true,
                                    "diagnostics": [diag],
                                    "edit": {
                                        "changes": {
                                            uri: [{
                                                "range": {
                                                    "start": {"line": line, "character": 0},
                                                    "end": {"line": line, "character": 0},
                                                },
                                                "newText": format!("import qi_std.{std_mod} as {std_mod}\n"),
                                            }]
                                        }
                                    }
                                }));
                            }
                        }
                    }
                }
                Ok(Value::Array(actions))
            }
            "textDocument/inlayHint" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .ok_or((-32602, "document URI is required"))?;
                let path = uri_path(uri).ok_or((-32602, "document URI must be a file URI"))?;
                let document = self
                    .documents
                    .get(&path)
                    .ok_or((-32602, "document is not open"))?;
                let range_start = offset(&document.text, &params["range"]["start"]).unwrap_or(0);
                let range_end =
                    offset(&document.text, &params["range"]["end"]).unwrap_or(document.text.len());
                let positions = SourcePositions::new(&document.text);
                let mut hints: Vec<Value> = Vec::new();
                if let Some(entries) = self.binding_types.get(&path) {
                    for entry in entries {
                        if !entry.show_inlay_hint
                            || entry.end > document.text.len()
                            || entry.end < range_start
                            || entry.start > range_end
                        {
                            continue;
                        }
                        let ty_label = display_type_name(&entry.type_name);
                        hints.push(json!({
                            "position": positions.position(entry.end),
                            "label": format!(": {ty_label}"),
                            "kind": 1,
                            "paddingLeft": false,
                            "paddingRight": false,
                        }));
                    }
                }
                Ok(Value::Array(hints))
            }
            "textDocument/semanticTokens/full" => {
                let uri = params["textDocument"]["uri"]
                    .as_str()
                    .ok_or((-32602, "document URI is required"))?;
                let path = uri_path(uri).ok_or((-32602, "document URI must be a file URI"))?;
                let document = self
                    .documents
                    .get(&path)
                    .ok_or((-32602, "document is not open"))?;
                let data = compute_semantic_tokens(&document.text);
                Ok(json!({ "data": data }))
            }
            _ => Err((-32601, "method is not supported")),
        }
    }

    fn notify(
        &mut self,
        method: &str,
        params: &Value,
        writer: &mut impl Write,
    ) -> io::Result<Option<u8>> {
        if method == "exit" {
            return Ok(Some(if self.shutdown { 0 } else { 1 }));
        }
        if !self.initialized || self.shutdown {
            return Ok(None);
        }
        match method {
            "textDocument/didOpen" => {
                let document = &params["textDocument"];
                if let (Some(uri), Some(text), Some(version)) = (
                    document["uri"].as_str(),
                    document["text"].as_str(),
                    document["version"].as_i64(),
                ) {
                    if let Some(path) = uri_path(uri) {
                        if self
                            .documents
                            .get(&path)
                            .is_some_and(|current| version <= current.version)
                        {
                            return Ok(None);
                        }
                        self.documents.insert(
                            path,
                            Arc::new(Document {
                                uri: uri.to_owned(),
                                text: text.to_owned(),
                                version,
                            }),
                        );
                        self.analysis_dirty = true;
                    }
                }
            }
            "textDocument/didChange" => {
                let path = params["textDocument"]["uri"].as_str().and_then(uri_path);
                let version = params["textDocument"]["version"].as_i64();
                if let (Some(path), Some(version), Some(changes)) =
                    (path, version, params["contentChanges"].as_array())
                {
                    if let Some(document) = self.documents.get(&path) {
                        if version <= document.version {
                            return Ok(None);
                        }
                        let mut candidate = document.text.clone();
                        for change in changes {
                            let Some(text) = change["text"].as_str() else {
                                return Ok(None);
                            };
                            if change["range"].is_object() {
                                let (Some(start), Some(end)) = (
                                    offset(&candidate, &change["range"]["start"]),
                                    offset(&candidate, &change["range"]["end"]),
                                ) else {
                                    return Ok(None);
                                };
                                if start > end {
                                    return Ok(None);
                                }
                                candidate.replace_range(start..end, text);
                            } else {
                                candidate = text.to_owned();
                            }
                            if candidate.len() > MAX_BODY {
                                return Ok(None);
                            }
                        }
                        let uri = document.uri.clone();
                        self.documents.insert(
                            path,
                            Arc::new(Document {
                                uri,
                                text: candidate,
                                version,
                            }),
                        );
                        self.analysis_dirty = true;
                    }
                }
            }
            "textDocument/didClose" => {
                if let Some(uri) = params["textDocument"]["uri"].as_str() {
                    if let Some(path) = uri_path(uri) {
                        self.documents.remove(&path);
                    }
                    send(
                        writer,
                        &json!({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "diagnostics": []}}),
                    )?;
                    self.analysis_dirty = true;
                }
            }
            _ => {}
        }
        Ok(None)
    }
}

const BUILTINS: &[(&str, &str)] = &[
    (
        "println",
        "println(value) prints a scalar followed by a newline",
    ),
    ("print", "print(value) prints a scalar"),
    (
        "assert",
        "assert(condition: Bool) fails when condition is false",
    ),
    ("List", "List<T>() creates an immutable empty list (or use [a, b, c])"),
    ("list_length", "list_length(values: List<T>) -> Int"),
    (
        "list_append",
        "list_append(values: List<T>, value: T) -> List<T>",
    ),
    ("list_get", "list_get(values: List<T>, index: Int) -> T (or values[index])"),
    ("list_set", "list_set(values: List<T>, index: Int, value: T) -> List<T>"),
    ("list_remove", "list_remove(values: List<T>, index: Int) -> List<T>"),
    ("Map", "Map<K, V>() creates an empty map (or use Map { k: v })"),
    ("map_new", "map_new<K, V>() -> Map<K, V>"),
    ("map_length", "map_length<K, V>(map: Map<K, V>) -> Int"),
    ("map_contains", "map_contains<K, V>(map: Map<K, V>, key: K) -> Bool"),
    ("map_get", "map_get<K, V>(map: Map<K, V>, key: K, fallback: V) -> V"),
    ("map_put", "map_put<K, V>(map: Map<K, V>, key: K, value: V) -> Map<K, V>"),
    ("map_remove", "map_remove<K, V>(map: Map<K, V>, key: K) -> Map<K, V>"),
    ("int_to_string", "int_to_string(value: Int) -> String"),
    ("int_from_string", "int_from_string(value: String) -> ResultInt"),
    ("int_to_float", "int_to_float(value: Int) -> Float"),
    ("float_to_int", "float_to_int(value: Float) -> Int"),
    ("float_to_string", "float_to_string(value: Float) -> String"),
    ("float_from_string", "float_from_string(value: String) -> ResultFloat"),
    ("string_length", "string_length(value: String) -> Int"),
    ("string_char_at", "string_char_at(value: String, index: Int) -> Int"),
    ("string_from_char", "string_from_char(codepoint: Int) -> String"),
    ("string_contains", "string_contains(haystack: String, needle: String) -> Bool"),
    ("string_equals", "string_equals(left: String, right: String) -> Bool"),
    ("string_is_empty", "string_is_empty(value: String) -> Bool"),
    ("crypto_sha256", "crypto_sha256(text: String) -> String"),
    (
        "crypto_hmac_sha256",
        "crypto_hmac_sha256(key: String, message: String) -> String",
    ),
    (
        "crypto_constant_time_eq",
        "crypto_constant_time_eq(left: String, right: String) -> Bool",
    ),
    (
        "read_line",
        "read_line() -> String, interactive scalar runtime only",
    ),
];

fn response(
    server: &mut Server,
    id: &Value,
    method: &str,
    params: &Value,
    writer: &mut impl Write,
) -> io::Result<()> {
    let result = if server.analysis_failed
        && server.initialized
        && !server.shutdown
        && is_editor_query(method)
    {
        Err((-32603, "editor analysis failed"))
    } else {
        server.request(method, params)
    };
    send_result(id, result, writer)
}

fn send_result(
    id: &Value,
    result: refactor::QueryResult,
    writer: &mut impl Write,
) -> io::Result<()> {
    let mut message = match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, detail)) => {
            json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": detail}})
        }
    };
    if serde_json::to_vec(&message).map_or(true, |bytes| bytes.len() > MAX_BODY) {
        message = json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32803, "message": "editor result exceeds the response size limit"}});
    }
    send(writer, &message)
}

fn is_refactoring_query(method: &str) -> bool {
    matches!(
        method,
        "textDocument/references" | "textDocument/prepareRename" | "textDocument/rename"
    )
}

fn is_editor_query(method: &str) -> bool {
    is_refactoring_query(method)
        || matches!(
            method,
            "textDocument/completion"
                | "textDocument/hover"
                | "textDocument/definition"
                | "textDocument/inlayHint"
        )
}

fn dispatch_queries(
    server: &mut Server,
    worker: &AnalysisWorker,
    pending: &mut Vec<PendingQuery>,
    writer: &mut impl Write,
) -> io::Result<()> {
    for mut query in std::mem::take(pending) {
        if query.dispatched {
            pending.push(query);
        } else if is_refactoring_query(&query.method) {
            match worker.query(server, &query) {
                Ok(()) => {
                    query.dispatched = true;
                    pending.push(query);
                }
                Err(error) => send_result(&query.id, Err(error), writer)?,
            }
        } else {
            response(server, &query.id, &query.method, &query.params, writer)?;
        }
    }
    Ok(())
}

fn reject_queries(
    pending: &mut Vec<PendingQuery>,
    code: i64,
    detail: &str,
    writer: &mut impl Write,
) -> io::Result<()> {
    for query in pending.drain(..) {
        query.cancelled.store(true, Ordering::Release);
        send(
            writer,
            &json!({"jsonrpc": "2.0", "id": query.id, "error": {"code": code, "message": detail}}),
        )?;
    }
    Ok(())
}

fn submit_analysis(
    server: &mut Server,
    worker: &AnalysisWorker,
    pending: &mut Vec<PendingQuery>,
    writer: &mut impl Write,
) -> io::Result<()> {
    if server.analysis_dirty {
        server.analysis_dirty = false;
        server.generation = server
            .generation
            .checked_add(1)
            .ok_or_else(|| protocol_error("analysis generation exhausted"))?;
        server.analysis_failed = false;
        reject_queries(pending, -32801, "document content changed", writer)?;
        worker.submit(server);
    }
    Ok(())
}

fn protocol_loop(
    mut reader: impl BufRead + Send + 'static,
    writer: &mut impl Write,
) -> io::Result<u8> {
    let mut server = Server::new()?;
    // One queued frame applies input backpressure while allowing analysis
    // completion to wake the protocol loop without another stdin message.
    let (sender, receiver) = mpsc::sync_channel(1);
    let input_sender = sender.clone();
    thread::Builder::new()
        .name("qi-lsp-input".into())
        .spawn(move || loop {
            let frame = read_message(&mut reader);
            let finished = !matches!(&frame, Ok(Some(_)));
            if input_sender.send(Event::Input(frame)).is_err() || finished {
                break;
            }
        })?;
    let worker = AnalysisWorker::new(server.root.clone(), sender)?;
    let mut pending: Vec<PendingQuery> = Vec::new();
    let mut next_ticket = 0u64;
    while let Ok(event) = receiver.recv() {
        let body = match event {
            Event::Query {
                ticket,
                generation,
                result,
            } => {
                if generation == server.generation && !server.shutdown {
                    if let Some(index) = pending.iter().position(|query| query.ticket == ticket) {
                        let query = pending.remove(index);
                        let refresh = matches!(&result, Err((-32801, _)));
                        send_result(&query.id, result, writer)?;
                        if refresh {
                            server.analysis_dirty = true;
                            submit_analysis(&mut server, &worker, &mut pending, writer)?;
                        }
                    }
                }
                continue;
            }
            Event::Analysis { generation, result } => {
                if generation != server.generation || server.shutdown {
                    continue;
                }
                server.analyzed_generation = generation;
                match result {
                    Ok(analysis) => {
                        server.analysis_failed = false;
                        server.symbols = analysis.symbols;
                        server.contexts = analysis.contexts;
                        server.definitions = analysis.definitions;
                        server.binding_types = analysis.binding_types;
                        server.snapshot = analysis.snapshot;
                        server.publish(analysis.diagnostics, writer)?;
                    }
                    Err(()) => {
                        server.analysis_failed = true;
                        server.symbols.clear();
                        server.contexts.clear();
                        server.definitions.clear();
                        server.binding_types.clear();
                        server.snapshot = None;
                        let diagnostics = server.documents.values().map(|document| (
                            document.uri.clone(), vec![json!({
                                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                                "severity": 1, "source": "qi", "code": "QI0002", "message": "editor analysis failed",
                            })])).collect();
                        server.publish(diagnostics, writer)?;
                    }
                }
                dispatch_queries(&mut server, &worker, &mut pending, writer)?;
                continue;
            }
            Event::Input(frame) => match frame? {
                Some(body) => body,
                None => break,
            },
        };
        let message: Value = match serde_json::from_slice(&body) {
            Ok(message) => message,
            Err(_) => {
                send(
                    writer,
                    &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "invalid JSON"}}),
                )?;
                continue;
            }
        };
        if message["jsonrpc"] != "2.0" || !message["method"].is_string() {
            send(
                writer,
                &json!({"jsonrpc": "2.0", "id": message.get("id").cloned().unwrap_or(Value::Null), "error": {"code": -32600, "message": "invalid JSON-RPC request"}}),
            )?;
            continue;
        }
        let method = message["method"].as_str().unwrap();
        let params = &message["params"];
        if let Some(id) = message.get("id") {
            if method == "qi/analysisStatus" && server.initialized && !server.shutdown {
                send(
                    writer,
                    &json!({"jsonrpc": "2.0", "id": id, "result": worker.status(&server, pending.len())}),
                )?;
                continue;
            }
            let query = is_editor_query(method);
            if query
                && server.initialized
                && !server.shutdown
                && (server.analyzed_generation != server.generation || is_refactoring_query(method))
            {
                let valid_target = if method == "textDocument/inlayHint" {
                    server.has_open_document(params)
                } else {
                    server.selected(params).is_some()
                };
                if !valid_target {
                    send(
                        writer,
                        &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32602, "message": "document or UTF-16 position is invalid"}}),
                    )?;
                } else if pending.len() == MAX_PENDING_QUERIES
                    || pending.iter().map(|query| query.bytes).sum::<usize>() + body.len()
                        > MAX_PENDING_QUERY_BYTES
                {
                    send(
                        writer,
                        &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32803, "message": "editor query queue is full"}}),
                    )?;
                } else if pending.iter().any(|query| query.id == *id) {
                    send(
                        writer,
                        &json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32600, "message": "duplicate pending request id"}}),
                    )?;
                } else {
                    next_ticket = next_ticket
                        .checked_add(1)
                        .ok_or_else(|| protocol_error("editor query ticket exhausted"))?;
                    pending.push(PendingQuery {
                        ticket: next_ticket,
                        id: id.clone(),
                        method: method.into(),
                        params: params.clone(),
                        bytes: body.len(),
                        cancelled: Arc::new(AtomicBool::new(false)),
                        dispatched: false,
                    });
                    if server.analyzed_generation == server.generation {
                        dispatch_queries(&mut server, &worker, &mut pending, writer)?;
                    }
                }
                continue;
            }
            response(&mut server, id, method, params, writer)?;
            if server.shutdown {
                worker.stop();
                reject_queries(&mut pending, -32800, "server is shutting down", writer)?;
            }
        } else if method == "$/cancelRequest" {
            if let Some(index) = pending.iter().position(|query| query.id == params["id"]) {
                let query = pending.remove(index);
                query.cancelled.store(true, Ordering::Release);
                send(
                    writer,
                    &json!({"jsonrpc": "2.0", "id": query.id, "error": {"code": -32800, "message": "request cancelled"}}),
                )?;
            }
        } else if let Some(status) = server.notify(method, params, writer)? {
            return Ok(status);
        }
        submit_analysis(&mut server, &worker, &mut pending, writer)?;
    }
    Ok(if server.shutdown { 0 } else { 1 })
}

/// Computes LSP 3.17 delta-encoded semantic tokens matching the legend advertised
/// in `initialize`:
/// 0: keyword, 1: type, 2: function, 3: parameter, 4: variable,
/// 5: property, 6: enumMember, 7: string, 8: number, 9: comment, 10: operator.
fn compute_semantic_tokens(text: &str) -> Vec<u32> {
    use qi_frontend::lexer::{lex, TokenKind};
    let Ok(tokens) = lex(SourceId::new(0), text) else {
        return Vec::new();
    };
    let positions = SourcePositions::new(text);
    // Collect (line, col_utf16, len_utf16, token_type) sorted by position.
    let mut raw: Vec<(u32, u32, u32, u32)> = Vec::with_capacity(tokens.len());

    // Emit single-line comments exclusively from inter-token gaps produced by the
    // real Qi lexer. This handles raw strings (`r"..."`, `r#"..."#`) and nested
    // format-string quotes (`f"...{"..."}"`) accurately and guarantees zero overlap.
    let mut emit_gap_comments = |gap_start: usize, gap_end: usize| {
        if gap_start >= gap_end || gap_end > text.len() {
            return;
        }
        let gap = &text[gap_start..gap_end];
        let mut rel = 0usize;
        for chunk in gap.split_inclusive('\n') {
            if let Some(c_pos) = chunk.find("//") {
                let abs_start = gap_start + rel + c_pos;
                let rest = &chunk[c_pos..];
                // Stop before any `\r` or `\n` so bare `\r` never spans multiple LSP lines.
                let comment_len = rest
                    .find(|ch| ch == '\r' || ch == '\n')
                    .unwrap_or(rest.len());
                let comment_slice = &rest[..comment_len];
                let len_u16 = comment_slice.encode_utf16().count() as u32;
                if len_u16 > 0 {
                    let pos = positions.position(abs_start);
                    let line = pos["line"].as_u64().unwrap_or(0) as u32;
                    let col = pos["character"].as_u64().unwrap_or(0) as u32;
                    raw.push((line, col, len_u16, 9));
                }
            }
            rel += chunk.len();
        }
    };
    let mut cursor = 0usize;
    for tok in &tokens {
        let start = tok.span.start() as usize;
        let end = tok.span.end() as usize;
        if start > cursor {
            emit_gap_comments(cursor, start);
        }
        if end > cursor {
            cursor = end;
        }
    }
    if cursor < text.len() {
        emit_gap_comments(cursor, text.len());
    }

    for idx in 0..tokens.len() {
        let tok = &tokens[idx];
        let start = tok.span.start() as usize;
        let end = tok.span.end() as usize;
        if start >= end || end > text.len() {
            continue;
        }
        let slice = &text[start..end];
        // LSP semantic tokens must be single-line; skip multi-line tokens or bare `\r`.
        if slice.contains('\n') || slice.contains('\r') {
            continue;
        }
        let prev = idx.checked_sub(1).map(|p| &tokens[p].kind);
        let next = tokens.get(idx + 1).map(|n| &n.kind);
        let token_type: Option<u32> = match &tok.kind {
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
            | TokenKind::KwFalse => Some(0),
            TokenKind::Ident(s)
                if matches!(
                    s.as_str(),
                    "pub" | "priv" | "as" | "policy" | "table" | "when" | "default"
                ) =>
            {
                Some(0)
            }
            TokenKind::Ident(s) => {
                if matches!(prev, Some(TokenKind::ColonColon)) {
                    Some(6) // enumMember
                } else if matches!(prev, Some(TokenKind::Dot)) {
                    if matches!(next, Some(TokenKind::LParen | TokenKind::Lt)) {
                        Some(2) // module.func()
                    } else {
                        Some(5) // field property
                    }
                } else if matches!(prev, Some(TokenKind::KwFun))
                    || matches!(next, Some(TokenKind::LParen))
                {
                    if s.starts_with(|c: char| c.is_ascii_uppercase()) {
                        Some(1) // Struct / List / Map constructor
                    } else {
                        Some(2) // function
                    }
                } else if s.starts_with(|c: char| c.is_ascii_uppercase())
                    || matches!(
                        s.as_str(),
                        "Int" | "Float" | "Bool" | "String" | "Unit" | "OptionInt" | "ResultInt"
                    )
                {
                    Some(1) // type
                } else if matches!(next, Some(TokenKind::Colon))
                    && !matches!(prev, Some(TokenKind::KwLet))
                {
                    Some(3) // parameter or struct field name
                } else {
                    Some(4) // variable
                }
            }
            TokenKind::Str(_) | TokenKind::FStr(_) => Some(7),
            TokenKind::Int { .. } | TokenKind::Float(_) => Some(8),
            TokenKind::Plus
            | TokenKind::Minus
            | TokenKind::Star
            | TokenKind::Slash
            | TokenKind::Percent
            | TokenKind::Lt
            | TokenKind::Le
            | TokenKind::Gt
            | TokenKind::Ge
            | TokenKind::EqEq
            | TokenKind::BangEq
            | TokenKind::Bang
            | TokenKind::AndAnd
            | TokenKind::OrOr
            | TokenKind::Amp
            | TokenKind::Pipe
            | TokenKind::Caret
            | TokenKind::Shl
            | TokenKind::Tilde
            | TokenKind::Question
            | TokenKind::Eq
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
            | TokenKind::DotDot => Some(10),
            _ => None,
        };
        if let Some(ty) = token_type {
            let pos = positions.position(start);
            let line = pos["line"].as_u64().unwrap_or(0) as u32;
            let col = pos["character"].as_u64().unwrap_or(0) as u32;
            let len_u16 = slice.encode_utf16().count() as u32;
            if len_u16 > 0 {
                raw.push((line, col, len_u16, ty));
            }
        }
    }

    raw.sort_by_key(|&(line, col, len, _)| (line, col, len));
    let mut data = Vec::with_capacity(raw.len() * 5);
    let mut prev_line = 0u32;
    let mut prev_col = 0u32;
    let mut prev_end_col = 0u32;
    let mut has_prev = false;
    for (line, col, len, ty) in raw {
        // Strictly enforce LSP 3.17 non-overlapping token invariant.
        if has_prev && line == prev_line && col < prev_end_col {
            continue;
        }
        let delta_line = line.saturating_sub(prev_line);
        let delta_start = if has_prev && delta_line == 0 {
            col.saturating_sub(prev_col)
        } else {
            col
        };
        data.push(delta_line);
        data.push(delta_start);
        data.push(len);
        data.push(ty);
        data.push(0); // modifiers
        prev_line = line;
        prev_col = col;
        prev_end_col = col.saturating_add(len);
        has_prev = true;
    }
    data
}

pub(crate) fn serve() -> u8 {
    match protocol_loop(io::BufReader::new(io::stdin()), &mut io::stdout().lock()) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("qi lsp: {error}");
            1
        }
    }
}
