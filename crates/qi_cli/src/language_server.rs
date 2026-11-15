//! Bounded stdio JSON-RPC and in-memory source-oriented editor services.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Component, Path, PathBuf};

use lyi_diagnostics::{LabelStyle, SourceId, SourceMap};
use qi_frontend::{analyze_with_source_function_count, lexer, parser, QiSourceFile};
use serde_json::{json, Value};

use crate::project;

const MAX_HEADER: usize = 8192;
const MAX_BODY: usize = 8 * 1_048_576;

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
fn position(text: &str, byte: usize) -> Value {
    let mut byte = byte.min(text.len());
    while !text.is_char_boundary(byte) {
        byte -= 1;
    }
    let prefix = &text[..byte];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count();
    let tail = prefix.rsplit('\n').next().unwrap_or("");
    json!({"line": line, "character": tail.encode_utf16().count()})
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
    location: Value,
    kind: u32,
    flat: bool,
}

struct Server {
    root: PathBuf,
    initialized: bool,
    shutdown: bool,
    documents: BTreeMap<PathBuf, Document>,
    published: BTreeSet<String>,
    symbols: Vec<Symbol>,
    contexts: BTreeMap<PathBuf, Context>,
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
                | lexer::TokenKind::KwStruct
                | lexer::TokenKind::KwEnum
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
        Ok(Self {
            root: std::env::current_dir()?,
            initialized: false,
            shutdown: false,
            documents: BTreeMap::new(),
            published: BTreeSet::new(),
            symbols: Vec::new(),
            contexts: BTreeMap::new(),
        })
    }

    fn index(&mut self, files: &[QiSourceFile], paths: &BTreeMap<String, PathBuf>) {
        let previous_symbols = std::mem::take(&mut self.symbols);
        let previous_contexts = std::mem::take(&mut self.contexts);
        for (index, file) in files.iter().enumerate() {
            let Some(path) = paths.get(&file.name) else {
                continue;
            };
            let path = normalize_path(path);
            let id = SourceId::new(index as u32);
            let tokens = lexer::lex(id, &file.text);
            let unit = tokens
                .as_ref()
                .ok()
                .and_then(|tokens| parser::parse(id, &file.name, tokens).ok());
            let Some(unit) = unit else {
                self.symbols.extend(
                    previous_symbols
                        .iter()
                        .filter(|symbol| symbol.path == path)
                        .cloned(),
                );
                let context = tokens
                    .as_ref()
                    .ok()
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
            for function in unit.functions {
                let detail = file.text
                    [function.span.start() as usize..function.body.span.start() as usize]
                    .trim()
                    .to_owned();
                let range = json!({"start": position(&file.text, function.name_span.start() as usize), "end": position(&file.text, function.name_span.end() as usize)});
                self.symbols.push(Symbol {
                    name: function.name,
                    module: module.clone(),
                    path: path.clone(),
                    detail,
                    location: json!({"uri": file_uri(&path), "range": range}),
                    kind: 3,
                    flat,
                });
            }
            for declaration in unit.types {
                let kind = match declaration.kind {
                    qi_frontend::ast::TypeDeclKind::Struct(_) => "struct",
                    qi_frontend::ast::TypeDeclKind::Enum(_) => "enum",
                };
                let range = json!({"start": position(&file.text, declaration.name_span.start() as usize), "end": position(&file.text, declaration.name_span.end() as usize)});
                self.symbols.push(Symbol {
                    detail: format!("{kind} {}", declaration.name),
                    name: declaration.name,
                    module: module.clone(),
                    path: path.clone(),
                    location: json!({"uri": file_uri(&path), "range": range}),
                    kind: 7,
                    flat,
                });
            }
        }
    }

    fn refresh(&mut self, writer: &mut impl Write) -> io::Result<()> {
        let mut diagnostics: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for document in self.documents.values() {
            diagnostics.entry(document.uri.clone()).or_default();
        }
        match project::load(&self.root) {
            Ok(package) => {
                let mut files = package.sources;
                let mut paths = package.physical_paths;
                for file in &mut files {
                    if let Some(document) = paths
                        .get(&file.name)
                        .and_then(|path| self.documents.get(&normalize_path(path)))
                    {
                        file.text = document.text.clone();
                    }
                }
                for (path, document) in &self.documents {
                    if paths.values().any(|loaded| normalize_path(loaded) == *path) {
                        continue;
                    }
                    let Ok(relative) = path.strip_prefix(normalize_path(&self.root)) else {
                        continue;
                    };
                    let name = relative.to_string_lossy().replace('\\', "/");
                    if name.starts_with("src/") && name.ends_with(".qi") {
                        paths.insert(name.clone(), path.clone());
                        files.push(QiSourceFile {
                            name,
                            text: document.text.clone(),
                        });
                    }
                }
                files.sort_by(|left, right| left.name.cmp(&right.name));
                self.index(&files, &paths);
                let mut map = SourceMap::new();
                let ids: Vec<_> = files
                    .iter()
                    .map(|file| map.add_source(&file.name, &file.text))
                    .collect();
                if let Err(errors) = analyze_with_source_function_count(&files, &ids) {
                    for error in errors {
                        let label = error
                            .labels()
                            .iter()
                            .find(|label| label.style() == LabelStyle::Primary)
                            .or_else(|| error.labels().first());
                        let Some(label) = label else {
                            continue;
                        };
                        let span = label.span();
                        let Some(source) = map.source(span.source_id()) else {
                            continue;
                        };
                        let Some(path) = paths.get(source.name()) else {
                            continue;
                        };
                        let normalized = normalize_path(path);
                        let uri = self
                            .documents
                            .get(&normalized)
                            .map(|document| document.uri.clone())
                            .unwrap_or_else(|| file_uri(path));
                        diagnostics.entry(uri).or_default().push(json!({
                            "range": {"start": position(source.text(), span.start() as usize), "end": position(source.text(), span.end() as usize)},
                            "severity": 1, "source": "qi", "code": error.code(), "message": error.message(),
                        }));
                    }
                }
            }
            Err(error) => {
                self.symbols.clear();
                self.contexts.clear();
                for values in diagnostics.values_mut() {
                    values.push(json!({"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}, "severity": 1, "source": "qi", "code": "QI0002", "message": error.render()}));
                }
            }
        }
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
        Some((stored, document, document.text.get(start..end)?.to_owned()))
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
                .filter(|symbol| symbol.module == module && symbol.name == name)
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
                .filter(|symbol| symbol.flat && symbol.name == word)
                .collect();
        }
        Vec::new()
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
                "completionProvider": {"triggerCharacters": ["."]}, "hoverProvider": true, "definitionProvider": true},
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
                let (path, _, word) = self
                    .selected(params)
                    .ok_or((-32602, "document or UTF-16 position is invalid"))?;
                let mut items: Vec<Value> = Vec::new();
                if let Some((alias, _)) = word.split_once('.') {
                    if let Some(context) = self.contexts.get(path) {
                        if let Some(module) = self.imported_module(context, alias) {
                            items.extend(self.symbols.iter().filter(|symbol| symbol.module == module).map(|symbol| json!({"label": symbol.name, "kind": symbol.kind, "detail": symbol.detail})));
                        }
                    }
                } else {
                    items.extend(
                        BUILTINS.iter().map(
                            |(name, detail)| json!({"label": name, "kind": 3, "detail": detail}),
                        ),
                    );
                    items.extend(self.symbols.iter().filter(|symbol| symbol.path == *path || symbol.flat).map(|symbol| json!({"label": symbol.name, "kind": symbol.kind, "detail": symbol.detail})));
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
                let details: Vec<_> = self
                    .candidates(path, &word)
                    .into_iter()
                    .map(|symbol| symbol.detail.as_str())
                    .collect();
                let detail = if details.is_empty() {
                    BUILTINS
                        .iter()
                        .find(|(name, _)| *name == word)
                        .map(|(_, detail)| (*detail).to_owned())
                } else {
                    Some(details.join("\n"))
                };
                Ok(detail
                    .map(|detail| json!({"contents": {"kind": "plaintext", "value": detail}}))
                    .unwrap_or(Value::Null))
            }
            "textDocument/definition" => {
                let (path, _, word) = self
                    .selected(params)
                    .ok_or((-32602, "document or UTF-16 position is invalid"))?;
                Ok(Value::Array(
                    self.candidates(path, &word)
                        .iter()
                        .map(|symbol| symbol.location.clone())
                        .collect(),
                ))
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
                        self.documents.insert(
                            path,
                            Document {
                                uri: uri.to_owned(),
                                text: text.to_owned(),
                                version,
                            },
                        );
                        self.refresh(writer)?;
                    }
                }
            }
            "textDocument/didChange" => {
                let path = params["textDocument"]["uri"].as_str().and_then(uri_path);
                let version = params["textDocument"]["version"].as_i64();
                if let (Some(path), Some(version), Some(changes)) =
                    (path, version, params["contentChanges"].as_array())
                {
                    if let Some(document) = self.documents.get_mut(&path) {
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
                        document.text = candidate;
                        document.version = version;
                        self.refresh(writer)?;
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
                    self.refresh(writer)?;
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
    ("List", "List<T>() creates an immutable empty list"),
    ("list_length", "list_length(values: List<T>) -> Int"),
    (
        "list_append",
        "list_append(values: List<T>, value: T) -> List<T>",
    ),
    ("list_get", "list_get(values: List<T>, index: Int) -> T"),
    ("int_to_string", "int_to_string(value: Int) -> String"),
    ("string_length", "string_length(value: String) -> Int"),
    (
        "read_line",
        "read_line() -> String, interactive scalar runtime only",
    ),
];

fn protocol_loop(reader: &mut impl BufRead, writer: &mut impl Write) -> io::Result<u8> {
    let mut server = Server::new()?;
    while let Some(body) = read_message(reader)? {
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
            let response = match server.request(method, params) {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err((code, detail)) => {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": detail}})
                }
            };
            send(writer, &response)?;
        } else if let Some(status) = server.notify(method, params, writer)? {
            return Ok(status);
        }
    }
    Ok(if server.shutdown { 0 } else { 1 })
}

pub(crate) fn serve() -> u8 {
    match protocol_loop(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("qi lsp: {error}");
            1
        }
    }
}
