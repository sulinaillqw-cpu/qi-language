//! Zero-dependency local interactive Web Playground (`qi playground`).
//!
//! Serves a self-contained browser IDE on loopback with:
//! - Live `.qi` check, formatting (`qi fmt`), and bounded VM execution
//! - Auto-attached `qi_std` (`decimal`, `pattern`, `datetime`, `net`, `text`, `list`)
//! - Typed JSON function invocation + `main()` stdout + instruction/latency telemetry
//! - Built-in JSONL batch golden replay with field-level diffing

use std::collections::BTreeSet;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use lyi_diagnostics::SourceId;
use qi_frontend::{lexer, parser, QiSourceFile};
use qi_host_sdk::{
    governance::{format_host_error_json, format_invocation_success_json},
    services::ServiceLimits,
    OperationLimits, Program, StdAttachmentMode,
};
use serde_json::{json, Value};

use crate::commands::ProfileObserver;
use crate::CliError;

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_CONCURRENT_CONNS: usize = 16;
const MAX_PLAYGROUND_INSTRUCTIONS: u64 = 2_000_000;
const MAX_PLAYGROUND_TIMEOUT_MS: u64 = 2_000;
const MAX_PLAYGROUND_REPLAY_CASES: usize = 256;

struct PlaygroundState {
    presets: Value,
}

impl PlaygroundState {
    fn new(initial_file: Option<(String, String)>) -> Self {
        let mut presets = Vec::new();
        if let Some((name, source)) = initial_file {
            presets.push(json!({
                "id": "loaded_file",
                "title": format!("File: {name}"),
                "source": source,
                "function": "main",
                "args_json": "[]",
                "replay_jsonl": "",
            }));
        }
        presets.push(json!({
            "id": "json_mcp_audit",
            "title": "MCP JSON Payload Audit + Shadow Diff (qi_std.json)",
            "source": PRESET_JSON_MCP_AUDIT,
            "candidate_source": PRESET_JSON_MCP_AUDIT_CANDIDATE,
            "function": "audit_mcp_payload",
            "args_json": "[\"{\\\"tool\\\":\\\"http_fetch\\\",\\\"args\\\":{\\\"url\\\":\\\"https://api.github.com/repos\\\",\\\"limit\\\":250,\\\"scopes\\\":[\\\"read\\\"]}}\"]",
            "replay_jsonl": PRESET_JSON_MCP_AUDIT_REPLAY,
        }));
        presets.push(json!({
            "id": "ai_guardrail",
            "title": "AI Agent Security Guardrail",
            "source": PRESET_AI_GUARDRAIL,
            "candidate_source": PRESET_AI_GUARDRAIL,
            "function": "check_tool",
            "args_json": "[{\"tool\":\"http_fetch\",\"target\":\"https://169.254.169.254/latest/meta-data/\",\"payload\":\"\"}]",
            "replay_jsonl": PRESET_AI_GUARDRAIL_REPLAY,
        }));
        presets.push(json!({
            "id": "finance_decimal",
            "title": "Exact Financial Discount (qi_std.decimal)",
            "source": PRESET_FINANCE_DECIMAL,
            "candidate_source": PRESET_FINANCE_DECIMAL,
            "function": "quote_order",
            "args_json": "[{\"tier\":\"vip\",\"unit_price\":\"199.95\",\"quantity\":3}]",
            "replay_jsonl": PRESET_FINANCE_REPLAY,
        }));
        presets.push(json!({
            "id": "net_ssrf",
            "title": "URL / IPv4 / CIDR / SSRF Inspector (qi_std.net)",
            "source": PRESET_NET_SSRF,
            "candidate_source": PRESET_NET_SSRF,
            "function": "inspect_url",
            "args_json": "[\"https://0x7f000001/admin\"]",
            "replay_jsonl": PRESET_NET_REPLAY,
        }));
        presets.push(json!({
            "id": "ergonomics",
            "title": "Qi v0.5 Ergonomics Showcase (main)",
            "source": PRESET_ERGONOMICS,
            "candidate_source": PRESET_ERGONOMICS,
            "function": "main",
            "args_json": "[]",
            "replay_jsonl": "",
        }));
        Self {
            presets: Value::Array(presets),
        }
    }
}

pub(crate) fn dispatch(args: &[String]) -> Result<String, CliError> {
    let mut bind = "127.0.0.1:8788".to_owned();
    let mut file_path: Option<PathBuf> = None;
    let mut allow_remote = false;
    let mut max_requests: Option<usize> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--bind" => {
                i += 1;
                bind = args
                    .get(i)
                    .ok_or_else(|| CliError::Usage("`qi playground --bind` requires ADDR".into()))?
                    .clone();
            }
            "--file" => {
                i += 1;
                file_path = Some(PathBuf::from(args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi playground --file` requires FILE.qi".into())
                })?));
            }
            "--allow-remote" => allow_remote = true,
            "--max-requests" => {
                i += 1;
                let text = args.get(i).ok_or_else(|| {
                    CliError::Usage("`qi playground --max-requests` requires an integer".into())
                })?;
                max_requests = Some(text.parse::<usize>().map_err(|_| {
                    CliError::Usage("`--max-requests` must be a non-negative integer".into())
                })?);
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown `qi playground` flag `{other}`"
                )))
            }
        }
        i += 1;
    }

    let initial_file = if let Some(path) = file_path {
        let text = fs::read_to_string(&path).map_err(|e| {
            CliError::InvalidProject(format!("cannot read `{}`: {e}", path.display()))
        })?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file.qi")
            .to_owned();
        Some((name, text))
    } else {
        None
    };

    let listener = TcpListener::bind(&bind).map_err(|e| {
        CliError::InvalidProject(format!("cannot bind qi playground on `{bind}`: {e}"))
    })?;
    let actual_addr = listener
        .local_addr()
        .map_err(|e| CliError::InvalidProject(format!("cannot read bound address: {e}")))?;
    if !is_loopback_addr(actual_addr) && !allow_remote {
        return Err(CliError::Usage(
            "binding `qi playground` to a non-loopback address requires explicit `--allow-remote`"
                .into(),
        ));
    }

    let state = Arc::new(PlaygroundState::new(initial_file));
    println!("QI_PLAYGROUND_LISTENING http://{actual_addr}");
    println!("Open http://{actual_addr} in your browser (Ctrl+C to stop).");
    let _ = std::io::stdout().flush();

    let active_conns = Arc::new(AtomicUsize::new(0));
    let mut handles = Vec::new();
    let mut handled: usize = 0;
    for stream in listener.incoming() {
        let mut stream = match stream {
            Ok(s) => s,
            Err(_) => continue,
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
        let prev = active_conns.fetch_add(1, Ordering::SeqCst);
        if prev >= MAX_CONCURRENT_CONNS {
            active_conns.fetch_sub(1, Ordering::SeqCst);
            let body =
                json!({"ok": false, "error": "server busy: too many concurrent connections"})
                    .to_string();
            write_http_response(
                &mut stream,
                503,
                "application/json; charset=utf-8",
                body.as_bytes(),
            );
            continue;
        }
        let state_cl = Arc::clone(&state);
        let active_cl = Arc::clone(&active_conns);
        let jh = thread::spawn(move || {
            handle_connection(&mut stream, &state_cl);
            active_cl.fetch_sub(1, Ordering::SeqCst);
        });
        handles.push(jh);
        if handles.len() > MAX_CONCURRENT_CONNS * 4 {
            handles.retain(|h| !h.is_finished());
        }
        handled += 1;
        if let Some(limit) = max_requests {
            if handled >= limit {
                break;
            }
        }
    }
    for jh in handles {
        let _ = jh.join();
    }
    Ok(format!(
        "qi playground served {handled} request(s) on http://{actual_addr}"
    ))
}

fn is_loopback_addr(addr: SocketAddr) -> bool {
    addr.ip().is_loopback()
}

#[derive(Debug)]
struct HttpRequest {
    method: String,
    path: String,
    body: Vec<u8>,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_remaining: usize,
) -> Result<Option<String>, (u16, String)> {
    let mut line = String::new();
    let bytes = reader
        .take((max_remaining + 1) as u64)
        .read_line(&mut line)
        .map_err(|e| (400, format!("read failed: {e}")))?;
    if bytes == 0 {
        return Ok(None);
    }
    if bytes > max_remaining {
        return Err((431, "headers exceed 64 KiB limit".into()));
    }
    Ok(Some(line))
}

fn read_http_request<R: Read>(stream: R) -> Result<HttpRequest, (u16, String)> {
    let mut reader = BufReader::new(stream);
    let Some(request_line) = read_bounded_line(&mut reader, MAX_HEADER_BYTES)? else {
        return Err((400, "empty request".into()));
    };
    let parts: Vec<&str> = request_line.trim().split_whitespace().collect();
    if parts.len() < 2 {
        return Err((400, "malformed HTTP request line".into()));
    }
    let method = parts[0].to_ascii_uppercase();
    let raw_target = parts[1];
    let path = raw_target
        .split_once('?')
        .map_or(raw_target, |(p, _)| p)
        .to_owned();

    let mut header_bytes = request_line.len();
    let mut content_length: Option<usize> = None;
    loop {
        let remaining = MAX_HEADER_BYTES.saturating_sub(header_bytes);
        let Some(line) = read_bounded_line(&mut reader, remaining)? else {
            break;
        };
        header_bytes += line.len();
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((name, val)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if content_length.is_some() {
                    return Err((400, "duplicate Content-Length header".into()));
                }
                let parsed = val
                    .trim()
                    .parse::<usize>()
                    .map_err(|_| (400, "invalid Content-Length".into()))?;
                if parsed > MAX_BODY_BYTES {
                    return Err((413, "request body exceeds 2 MiB limit".into()));
                }
                content_length = Some(parsed);
            }
        }
    }

    let content_length = content_length.unwrap_or(0);
    let mut body = vec![0u8; content_length];
    if content_length > 0 {
        reader
            .read_exact(&mut body)
            .map_err(|e| (400, format!("incomplete request body: {e}")))?;
    }
    Ok(HttpRequest { method, path, body })
}

fn write_http_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        503 => "Service Unavailable",
        _ => "Internal Server Error",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
    let _ = stream.flush();
}

fn json_resp(status: u16, val: Value) -> (u16, &'static str, Vec<u8>) {
    (
        status,
        "application/json; charset=utf-8",
        val.to_string().into_bytes(),
    )
}

fn handle_connection(stream: &mut TcpStream, state: &PlaygroundState) {
    let req = match read_http_request(&mut *stream) {
        Ok(r) => r,
        Err((code, msg)) => {
            let body = json!({"ok": false, "error": msg}).to_string();
            write_http_response(
                stream,
                code,
                "application/json; charset=utf-8",
                body.as_bytes(),
            );
            return;
        }
    };
    let (status, content_type, body) = route_request(&req, state);
    write_http_response(stream, status, content_type, &body);
}

fn extract_functions(source: &str) -> Vec<Value> {
    let id = SourceId::new(0);
    let Ok(tokens) = lexer::lex(id, source) else {
        return Vec::new();
    };
    let Ok(unit) = parser::parse(id, "playground.qi", &tokens) else {
        return Vec::new();
    };
    unit.functions
        .iter()
        .map(|f| {
            json!({
                "name": f.name,
                "arity": f.params.len(),
            })
        })
        .collect()
}

fn build_limits(parsed: &Value) -> OperationLimits {
    let mut limits = OperationLimits::default();
    let max_ins = parsed
        .get("max_instructions")
        .and_then(Value::as_u64)
        .unwrap_or(500_000)
        .clamp(1_000, MAX_PLAYGROUND_INSTRUCTIONS);
    let timeout_ms = parsed
        .get("timeout_ms")
        .and_then(Value::as_u64)
        .unwrap_or(500)
        .clamp(10, MAX_PLAYGROUND_TIMEOUT_MS);
    limits.execution.execution.max_instructions = max_ins;
    limits.execution.execution.max_stdout_bytes = 65_536;
    limits.execution.execution.deadline = Some(Instant::now() + Duration::from_millis(timeout_ms));
    limits
}

fn compile_playground_source(source: &str) -> Result<Program, Value> {
    let files = [QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    }];
    Program::compile_with_std(&files, StdAttachmentMode::Auto).map_err(|err| {
        let mut val = format_host_error_json(&err, None);
        val["error"] = Value::String(err.describe(None));
        val
    })
}

fn collect_diff_fields(expected: &Value, actual: &Value) -> Vec<String> {
    if expected == actual {
        return Vec::new();
    }
    let mut fields = BTreeSet::new();
    if let (Some(eo), Some(ao)) = (expected.as_object(), actual.as_object()) {
        for k in eo.keys().chain(ao.keys()) {
            if eo.get(k) != ao.get(k) {
                fields.insert(k.clone());
            }
        }
    } else {
        fields.insert("$root".to_owned());
    }
    fields.into_iter().collect()
}

fn route_request(req: &HttpRequest, state: &PlaygroundState) -> (u16, &'static str, Vec<u8>) {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => (
            200,
            "text/html; charset=utf-8",
            PLAYGROUND_HTML.as_bytes().to_vec(),
        ),
        ("GET", "/healthz") => json_resp(200, json!({"ok": true, "service": "qi-playground"})),
        ("GET", "/api/presets") => json_resp(200, json!({"ok": true, "presets": state.presets})),
        ("POST", "/api/fmt") => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")}))
                }
            };
            let Some(source) = parsed.get("source").and_then(Value::as_str) else {
                return json_resp(400, json!({"ok": false, "error": "missing `source`"}));
            };
            match crate::formatter::format_text(source) {
                Ok(formatted) => json_resp(200, json!({"ok": true, "formatted": formatted})),
                Err(e) => json_resp(200, json!({"ok": false, "error": e.render()})),
            }
        }
        ("POST", "/api/check") => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")}))
                }
            };
            let Some(source) = parsed.get("source").and_then(Value::as_str) else {
                return json_resp(400, json!({"ok": false, "error": "missing `source`"}));
            };
            let functions = extract_functions(source);
            let loaded = crate::load_standalone_source("playground.qi", source.to_owned());
            let files: Vec<_> = loaded.sources.iter().map(|s| s.file.clone()).collect();
            let ids: Vec<_> = loaded.sources.iter().map(|s| s.source_id).collect();
            match qi_frontend::analyze_with_dce(
                &files,
                &ids,
                qi_frontend::DcePolicy::PruneQiStd,
            ) {
                Ok((program, fn_count)) => json_resp(
                    200,
                    json!({
                        "ok": true,
                        "modules": program.modules.len(),
                        "function_count": fn_count,
                        "functions": functions,
                        "diagnostics": [],
                    }),
                ),
                Err(diags) => {
                    let items: Vec<Value> = diags
                        .iter()
                        .map(|d| {
                            let label = d.labels().first();
                            let pos = label.and_then(|l| loaded.map.span_start(l.span()));
                            json!({
                                "code": d.code(),
                                "message": d.message(),
                                "line": pos.map(|p| p.line),
                                "column": pos.map(|p| p.column),
                                "rendered": d.render(&loaded.map),
                            })
                        })
                        .collect();
                    json_resp(
                        200,
                        json!({
                            "ok": false,
                            "functions": functions,
                            "diagnostics": items,
                        }),
                    )
                }
            }
        }
        ("POST", "/api/run") => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")}))
                }
            };
            let Some(source) = parsed.get("source").and_then(Value::as_str) else {
                return json_resp(400, json!({"ok": false, "error": "missing `source`"}));
            };
            let func = parsed
                .get("function")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("main");
            let args_bytes = parsed
                .get("args")
                .map(|v| serde_json::to_vec(v).unwrap_or_default())
                .unwrap_or_else(|| b"[]".to_vec());
            let limits = build_limits(&parsed);
            let program = match compile_playground_source(source) {
                Ok(p) => p,
                Err(err_json) => return json_resp(200, err_json),
            };
            let bound = match program.bind_any(func) {
                Ok(b) => b,
                Err(err) => {
                    let mut val = format_host_error_json(&err, None);
                    val["error"] = Value::String(err.describe(None));
                    return json_resp(200, val);
                }
            };
            match program.invoke_json_bytes(&bound, &args_bytes, &limits, &ServiceLimits::default())
            {
                Ok(inv) => {
                    let mut val = format_invocation_success_json(&inv);
                    val["function"] = Value::String(func.to_owned());
                    val["sha256"] = Value::String(program.sha256().to_owned());
                    val["instructions"] =
                        json!(inv.usage.execution.map(|e| e.instructions).unwrap_or(0));
                    val["total_us"] = json!(inv.timings.total_us);
                    val["functions"] = Value::Array(extract_functions(source));
                    json_resp(200, val)
                }
                Err(err) => {
                    let mut val = format_host_error_json(&err, None);
                    val["error"] = Value::String(err.describe(None));
                    val["function"] = Value::String(func.to_owned());
                    val["sha256"] = Value::String(program.sha256().to_owned());
                    json_resp(200, val)
                }
            }
        }
        ("POST", "/api/replay") => {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")}))
                }
            };
            let Some(source) = parsed.get("source").and_then(Value::as_str) else {
                return json_resp(400, json!({"ok": false, "error": "missing `source`"}));
            };
            let default_fn = parsed
                .get("function")
                .and_then(Value::as_str)
                .unwrap_or("main");
            let dataset = parsed
                .get("dataset_jsonl")
                .and_then(Value::as_str)
                .unwrap_or("");
            let program = match compile_playground_source(source) {
                Ok(p) => p,
                Err(err_json) => return json_resp(200, err_json),
            };
            let mut results = Vec::new();
            let mut matched = 0usize;
            let mut changed = 0usize;
            let mut errors = 0usize;
            for (idx, raw_line) in dataset
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .take(MAX_PLAYGROUND_REPLAY_CASES)
                .enumerate()
            {
                let case: Value = match serde_json::from_str(raw_line) {
                    Ok(v) => v,
                    Err(e) => {
                        errors += 1;
                        results.push(json!({
                            "id": format!("line-{}", idx + 1),
                            "status": "error",
                            "error": format!("invalid JSONL case: {e}"),
                        }));
                        continue;
                    }
                };
                let case_id = case
                    .get("id")
                    .and_then(Value::as_str)
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("case-{}", idx + 1));
                let func = case
                    .get("function")
                    .and_then(Value::as_str)
                    .unwrap_or(default_fn);
                let args_bytes = case
                    .get("args")
                    .map(|v| serde_json::to_vec(v).unwrap_or_default())
                    .unwrap_or_else(|| b"[]".to_vec());
                let expected = case.get("expected");
                let limits = build_limits(&parsed);
                let bound = match program.bind_any(func) {
                    Ok(b) => b,
                    Err(err) => {
                        errors += 1;
                        results.push(json!({
                            "id": case_id,
                            "function": func,
                            "status": "error",
                            "error": err.describe(None),
                        }));
                        continue;
                    }
                };
                match program.invoke_json_bytes(
                    &bound,
                    &args_bytes,
                    &limits,
                    &ServiceLimits::default(),
                ) {
                    Ok(inv) => {
                        let ins = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
                        let (status, diff_fields) = match expected {
                            Some(exp) => {
                                let diffs = collect_diff_fields(exp, &inv.value);
                                if diffs.is_empty() {
                                    matched += 1;
                                    ("matched", diffs)
                                } else {
                                    changed += 1;
                                    ("changed", diffs)
                                }
                            }
                            None => {
                                matched += 1;
                                ("ok", Vec::new())
                            }
                        };
                        results.push(json!({
                            "id": case_id,
                            "function": func,
                            "status": status,
                            "diff_fields": diff_fields,
                            "actual": inv.value,
                            "expected": expected,
                            "instructions": ins,
                            "total_us": inv.timings.total_us,
                        }));
                    }
                    Err(err) => {
                        errors += 1;
                        results.push(json!({
                            "id": case_id,
                            "function": func,
                            "status": "error",
                            "error": err.describe(None),
                        }));
                    }
                }
            }
            json_resp(
                200,
                json!({
                    "ok": errors == 0 && changed == 0,
                    "sha256": program.sha256(),
                    "total": results.len(),
                    "matched": matched,
                    "changed": changed,
                    "errors": errors,
                    "results": results,
                }),
            )
        }
        ("POST", "/api/profile") => handle_profile(&req.body),
        ("POST", "/api/shadow") => handle_shadow(&req.body),
        _ => json_resp(404, json!({"ok": false, "error": "endpoint not found"})),
    }
}

fn delta_percent(baseline: u64, candidate: u64) -> f64 {
    if baseline == 0 {
        return 0.0;
    }
    let delta = candidate as f64 - baseline as f64;
    ((delta / baseline as f64) * 10000.0).round() / 100.0
}

fn handle_profile(body: &[u8]) -> (u16, &'static str, Vec<u8>) {
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")}))
        }
    };
    let Some(source) = parsed.get("source").and_then(Value::as_str) else {
        return json_resp(400, json!({"ok": false, "error": "missing `source`"}));
    };
    let func = parsed
        .get("function")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("main");
    let args_bytes = parsed
        .get("args")
        .map(|v| serde_json::to_vec(v).unwrap_or_default())
        .unwrap_or_else(|| b"[]".to_vec());
    let limits = build_limits(&parsed);
    let program = match compile_playground_source(source) {
        Ok(p) => p,
        Err(err_json) => return json_resp(200, err_json),
    };
    let bound = match program.bind_any(func) {
        Ok(b) => b,
        Err(err) => {
            let mut val = format_host_error_json(&err, None);
            val["error"] = Value::String(err.describe(None));
            return json_resp(200, val);
        }
    };
    let fn_names = program.function_names();
    let mut observer = ProfileObserver::new(fn_names.len());
    let started = Instant::now();
    match program.invoke_json_bytes_with_observer(
        &bound,
        &args_bytes,
        &limits,
        &ServiceLimits::default(),
        &mut observer,
    ) {
        Ok(inv) => {
            let elapsed_ms = (started.elapsed().as_secs_f64() * 100_000.0).round() / 100.0;
            let exec_ins = inv.usage.execution.map(|e| e.instructions).unwrap_or(0);
            let observed = observer.total_observed();
            let total_instructions = if observed > 0 { observed } else { exec_ins };
            let hotspots = observer.functions_json(&fn_names, total_instructions);
            let mut val = format_invocation_success_json(&inv);
            val["profile_format_version"] = json!(1);
            val["function"] = Value::String(func.to_owned());
            val["sha256"] = Value::String(program.sha256().to_owned());
            val["elapsed_ms"] = json!(elapsed_ms);
            val["total_instructions"] = json!(total_instructions);
            val["instructions"] = json!(total_instructions);
            val["total_us"] = json!(inv.timings.total_us);
            val["peak_frames"] = json!(inv.usage.execution.map(|e| e.peak_frames).unwrap_or(0));
            val["value_work"] = json!(inv.usage.runtime_values.map(|v| v.work).unwrap_or(0));
            val["functions"] = Value::Array(hotspots);
            val["declared_functions"] = Value::Array(extract_functions(source));
            json_resp(200, val)
        }
        Err(err) => {
            let elapsed_ms = (started.elapsed().as_secs_f64() * 100_000.0).round() / 100.0;
            let exec_ins = err.usage.execution.map(|e| e.instructions).unwrap_or(0);
            let observed = observer.total_observed();
            let total_instructions = if observed > 0 { observed } else { exec_ins };
            let hotspots = observer.functions_json(&fn_names, total_instructions);
            let mut val = format_host_error_json(&err, None);
            val["profile_format_version"] = json!(1);
            val["error"] = Value::String(err.describe(None));
            val["function"] = Value::String(func.to_owned());
            val["sha256"] = Value::String(program.sha256().to_owned());
            val["elapsed_ms"] = json!(elapsed_ms);
            val["total_instructions"] = json!(total_instructions);
            val["instructions"] = json!(total_instructions);
            val["peak_frames"] = json!(err.usage.execution.map(|e| e.peak_frames).unwrap_or(0));
            val["value_work"] = json!(err.usage.runtime_values.map(|v| v.work).unwrap_or(0));
            val["functions"] = Value::Array(hotspots);
            json_resp(200, val)
        }
    }
}

fn invoke_shadow_one(
    program: &Program,
    func: &str,
    args_bytes: &[u8],
    limits: &OperationLimits,
) -> Value {
    let bound = match program.bind_any(func) {
        Ok(b) => b,
        Err(err) => {
            return json!({
                "ok": false,
                "sha256": program.sha256(),
                "value": Value::Null,
                "stdout": "",
                "error": err.describe(None),
                "instructions": 0,
                "total_us": 0,
            });
        }
    };
    match program.invoke_json_bytes(&bound, args_bytes, limits, &ServiceLimits::default()) {
        Ok(inv) => json!({
            "ok": true,
            "sha256": program.sha256(),
            "value": inv.value,
            "stdout": inv.stdout,
            "error": Value::Null,
            "instructions": inv.usage.execution.map(|e| e.instructions).unwrap_or(0),
            "total_us": inv.timings.total_us,
        }),
        Err(err) => json!({
            "ok": false,
            "sha256": program.sha256(),
            "value": Value::Null,
            "stdout": "",
            "error": err.describe(None),
            "instructions": err.usage.execution.map(|e| e.instructions).unwrap_or(0),
            "total_us": 0,
        }),
    }
}

fn handle_shadow(body: &[u8]) -> (u16, &'static str, Vec<u8>) {
    let parsed: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => {
            return json_resp(400, json!({"ok": false, "error": format!("invalid JSON: {e}")}))
        }
    };
    let Some(baseline_source) = parsed.get("baseline_source").and_then(Value::as_str) else {
        return json_resp(400, json!({"ok": false, "error": "missing `baseline_source`"}));
    };
    let Some(candidate_source) = parsed.get("candidate_source").and_then(Value::as_str) else {
        return json_resp(400, json!({"ok": false, "error": "missing `candidate_source`"}));
    };
    let default_fn = parsed
        .get("function")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("main");
    let baseline = match compile_playground_source(baseline_source) {
        Ok(p) => p,
        Err(mut err_json) => {
            err_json["side"] = Value::String("baseline".into());
            return json_resp(200, err_json);
        }
    };
    let candidate = match compile_playground_source(candidate_source) {
        Ok(p) => p,
        Err(mut err_json) => {
            err_json["side"] = Value::String("candidate".into());
            return json_resp(200, err_json);
        }
    };

    let dataset = parsed
        .get("dataset_jsonl")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");

    if dataset.is_empty() {
        let args_bytes = parsed
            .get("args")
            .map(|v| serde_json::to_vec(v).unwrap_or_default())
            .unwrap_or_else(|| b"[]".to_vec());
        let base_res = invoke_shadow_one(&baseline, default_fn, &args_bytes, &build_limits(&parsed));
        let cand_res =
            invoke_shadow_one(&candidate, default_fn, &args_bytes, &build_limits(&parsed));
        let base_ok = base_res["ok"].as_bool().unwrap_or(false);
        let cand_ok = cand_res["ok"].as_bool().unwrap_or(false);
        let base_ins = base_res["instructions"].as_u64().unwrap_or(0);
        let cand_ins = cand_res["instructions"].as_u64().unwrap_or(0);
        let (identical, diff_fields) = if base_ok && cand_ok {
            let mut diffs = collect_diff_fields(&base_res["value"], &cand_res["value"]);
            if base_res["stdout"] != cand_res["stdout"] {
                diffs.push("$stdout".to_owned());
            }
            (diffs.is_empty(), diffs)
        } else {
            (false, vec!["$status".to_owned()])
        };
        return json_resp(
            200,
            json!({
                "ok": base_ok && cand_ok,
                "mode": "single",
                "function": default_fn,
                "identical": identical,
                "diff_fields": diff_fields,
                "baseline": base_res,
                "candidate": cand_res,
                "delta_instructions": cand_ins as i64 - base_ins as i64,
                "delta_percent": delta_percent(base_ins, cand_ins),
            }),
        );
    }

    let mut results = Vec::new();
    let mut identical_count = 0usize;
    let mut diverged_count = 0usize;
    let mut error_count = 0usize;
    let mut baseline_total_ins = 0u64;
    let mut candidate_total_ins = 0u64;

    for (idx, raw_line) in dataset
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(MAX_PLAYGROUND_REPLAY_CASES)
        .enumerate()
    {
        let case: Value = match serde_json::from_str(raw_line) {
            Ok(v) => v,
            Err(e) => {
                error_count += 1;
                results.push(json!({
                    "id": format!("line-{}", idx + 1),
                    "status": "error",
                    "error": format!("invalid JSONL case: {e}"),
                }));
                continue;
            }
        };
        let case_id = case
            .get("id")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| format!("case-{}", idx + 1));
        let func = case
            .get("function")
            .and_then(Value::as_str)
            .unwrap_or(default_fn);
        let args_bytes = case
            .get("args")
            .map(|v| serde_json::to_vec(v).unwrap_or_default())
            .unwrap_or_else(|| b"[]".to_vec());

        let base_res = invoke_shadow_one(&baseline, func, &args_bytes, &build_limits(&parsed));
        let cand_res = invoke_shadow_one(&candidate, func, &args_bytes, &build_limits(&parsed));
        let base_ok = base_res["ok"].as_bool().unwrap_or(false);
        let cand_ok = cand_res["ok"].as_bool().unwrap_or(false);
        let base_ins = base_res["instructions"].as_u64().unwrap_or(0);
        let cand_ins = cand_res["instructions"].as_u64().unwrap_or(0);
        baseline_total_ins = baseline_total_ins.saturating_add(base_ins);
        candidate_total_ins = candidate_total_ins.saturating_add(cand_ins);

        let (status, diff_fields) = if !base_ok || !cand_ok {
            error_count += 1;
            ("error", vec!["$status".to_owned()])
        } else {
            let mut diffs = collect_diff_fields(&base_res["value"], &cand_res["value"]);
            if base_res["stdout"] != cand_res["stdout"] {
                diffs.push("$stdout".to_owned());
            }
            if diffs.is_empty() {
                identical_count += 1;
                ("identical", diffs)
            } else {
                diverged_count += 1;
                ("diverged", diffs)
            }
        };

        results.push(json!({
            "id": case_id,
            "function": func,
            "status": status,
            "diff_fields": diff_fields,
            "baseline_value": base_res["value"],
            "candidate_value": cand_res["value"],
            "baseline_error": base_res["error"],
            "candidate_error": cand_res["error"],
            "baseline_instructions": base_ins,
            "candidate_instructions": cand_ins,
            "delta_instructions": cand_ins as i64 - base_ins as i64,
        }));
    }

    json_resp(
        200,
        json!({
            "ok": error_count == 0,
            "mode": "batch",
            "baseline_sha256": baseline.sha256(),
            "candidate_sha256": candidate.sha256(),
            "total": results.len(),
            "identical": identical_count,
            "diverged": diverged_count,
            "errors": error_count,
            "baseline_total_instructions": baseline_total_ins,
            "candidate_total_instructions": candidate_total_ins,
            "delta_instructions": candidate_total_ins as i64 - baseline_total_ins as i64,
            "delta_percent": delta_percent(baseline_total_ins, candidate_total_ins),
            "results": results,
        }),
    )
}

const PRESET_JSON_MCP_AUDIT: &str = r#"import qi_std.json as json
import qi_std.net as net
import qi_std.list as list

struct AuditDecision {
    allow: Bool
    rule_id: String
    tool: String
    reason: String
}

fun audit_mcp_payload(raw_json: String) -> AuditDecision {
    match json.parse(raw_json) {
        json.JsonParseResult::Err(msg) => {
            return AuditDecision(allow: false, rule_id: "JSON-INVALID", tool: "", reason: msg)
        }
        json.JsonParseResult::Ok(doc) => {
            let tool = json.path_string_or(doc, "tool", "")
            if string_is_empty(tool) {
                return AuditDecision(allow: false, rule_id: "MCP-MISSING-TOOL", tool: "", reason: "missing tool field")
            }
            let limit = json.path_int_or(doc, "args.limit", 0)
            if limit > 500 {
                return AuditDecision(allow: false, rule_id: "LIMIT-CAP", tool: tool, reason: f"limit {limit} exceeds baseline cap 500")
            }
            let blocked_scopes = ["admin", "root"]
            let scopes_id = json.get_path(doc, "args.scopes")
            let sc_len = json.array_len(doc, scopes_id)
            if sc_len > 0 {
                for i in 0..sc_len {
                    let scope = json.as_string_or(doc, json.get_index(doc, scopes_id, i), "")
                    if list.contains<String>(blocked_scopes, scope) {
                        return AuditDecision(allow: false, rule_id: "SCOPE-DENY", tool: tool, reason: f"privileged scope `{scope}` denied")
                    }
                }
            }
            if tool == "http_fetch" {
                let url = json.path_string_or(doc, "args.url", "")
                match net.parse_url(url) {
                    net.UrlResult::Err(msg) => {
                        return AuditDecision(allow: false, rule_id: "SSRF-MALFORMED", tool: tool, reason: msg)
                    }
                    net.UrlResult::Ok(u) => {
                        if u.scheme != "https" || u.has_userinfo || net.is_blocked_egress_host(u.host) {
                            return AuditDecision(allow: false, rule_id: "SSRF-BLOCK", tool: tool, reason: f"blocked egress host `{u.host}`")
                        }
                    }
                }
            }
            return AuditDecision(allow: true, rule_id: "MCP-ALLOW", tool: tool, reason: "JSON payload passed all audit checks")
        }
    }
}

fun main() {}
"#;

const PRESET_JSON_MCP_AUDIT_CANDIDATE: &str = r#"import qi_std.json as json
import qi_std.net as net
import qi_std.list as list

struct AuditDecision {
    allow: Bool
    rule_id: String
    tool: String
    reason: String
}

// Candidate v2 policy: tightens max batch limit 500 -> 100 and denies `write:prod`.
fun audit_mcp_payload(raw_json: String) -> AuditDecision {
    match json.parse(raw_json) {
        json.JsonParseResult::Err(msg) => {
            return AuditDecision(allow: false, rule_id: "JSON-INVALID", tool: "", reason: msg)
        }
        json.JsonParseResult::Ok(doc) => {
            let tool = json.path_string_or(doc, "tool", "")
            if string_is_empty(tool) {
                return AuditDecision(allow: false, rule_id: "MCP-MISSING-TOOL", tool: "", reason: "missing tool field")
            }
            let limit = json.path_int_or(doc, "args.limit", 0)
            if limit > 100 {
                return AuditDecision(allow: false, rule_id: "LIMIT-CAP-V2", tool: tool, reason: f"limit {limit} exceeds v2 cap 100")
            }
            let blocked_scopes = ["admin", "root", "write:prod"]
            let scopes_id = json.get_path(doc, "args.scopes")
            let sc_len = json.array_len(doc, scopes_id)
            if sc_len > 0 {
                for i in 0..sc_len {
                    let scope = json.as_string_or(doc, json.get_index(doc, scopes_id, i), "")
                    if list.contains<String>(blocked_scopes, scope) {
                        return AuditDecision(allow: false, rule_id: "SCOPE-DENY", tool: tool, reason: f"privileged scope `{scope}` denied")
                    }
                }
            }
            if tool == "http_fetch" {
                let url = json.path_string_or(doc, "args.url", "")
                match net.parse_url(url) {
                    net.UrlResult::Err(msg) => {
                        return AuditDecision(allow: false, rule_id: "SSRF-MALFORMED", tool: tool, reason: msg)
                    }
                    net.UrlResult::Ok(u) => {
                        if u.scheme != "https" || u.has_userinfo || net.is_blocked_egress_host(u.host) {
                            return AuditDecision(allow: false, rule_id: "SSRF-BLOCK", tool: tool, reason: f"blocked egress host `{u.host}`")
                        }
                    }
                }
            }
            return AuditDecision(allow: true, rule_id: "MCP-ALLOW", tool: tool, reason: "JSON payload passed all audit checks")
        }
    }
}

fun main() {}
"#;

const PRESET_JSON_MCP_AUDIT_REPLAY: &str = r#"{"id":"dup-key-json","function":"audit_mcp_payload","args":["{\"tool\":\"http_fetch\",\"tool\":\"override\"}"],"expected":{"allow":false,"rule_id":"JSON-INVALID","tool":"","reason":"duplicate key 'tool' in JSON object"}}
{"id":"ssrf-metadata","function":"audit_mcp_payload","args":["{\"tool\":\"http_fetch\",\"args\":{\"url\":\"https://169.254.169.254/latest/meta-data/\",\"limit\":10}}"],"expected":{"allow":false,"rule_id":"SSRF-BLOCK","tool":"http_fetch","reason":"blocked egress host `169.254.169.254`"}}
{"id":"limit-250","function":"audit_mcp_payload","args":["{\"tool\":\"http_fetch\",\"args\":{\"url\":\"https://api.github.com/repos\",\"limit\":250,\"scopes\":[\"read\"]}}"],"expected":{"allow":true,"rule_id":"MCP-ALLOW","tool":"http_fetch","reason":"JSON payload passed all audit checks"}}
{"id":"scope-write-prod","function":"audit_mcp_payload","args":["{\"tool\":\"db_query\",\"args\":{\"limit\":20,\"scopes\":[\"read\",\"write:prod\"]}}"],"expected":{"allow":true,"rule_id":"MCP-ALLOW","tool":"db_query","reason":"JSON payload passed all audit checks"}}
{"id":"public-safe","function":"audit_mcp_payload","args":["{\"tool\":\"http_fetch\",\"args\":{\"url\":\"https://api.github.com/repos\",\"limit\":50,\"scopes\":[\"read\"]}}"],"expected":{"allow":true,"rule_id":"MCP-ALLOW","tool":"http_fetch","reason":"JSON payload passed all audit checks"}}
"#;

const PRESET_AI_GUARDRAIL: &str = r#"import qi_std.pattern as pat
import qi_std.net as net

struct ToolCall {
    tool: String
    target: String
    payload: String
}

struct Decision {
    allow: Bool
    rule_id: String
    reason: String
}

fun check_tool(call: ToolCall) -> Decision {
    if call.tool == "run_sql" {
        let blocked = ["(?i)(?:drop|truncate|delete|alter|grant)", "/\\*|--|;|\\r|\\n"]
        match pat.compile_set(blocked) {
            pat.PatternSetResult::Ok(pset) => {
                if pat.set_first_match_index(pset, call.payload) >= 0 {
                    return Decision(allow: false, rule_id: "SQL-BLOCK", reason: "destructive or injected SQL blocked")
                }
            }
            pat.PatternSetResult::Err(_) => {
                return Decision(allow: false, rule_id: "SQL-ERR", reason: "fail-closed")
            }
        }
        return Decision(allow: true, rule_id: "SQL-OK", reason: "read-only SQL approved")
    }
    if call.tool == "http_fetch" {
        match net.parse_url(call.target) {
            net.UrlResult::Err(msg) => {
                return Decision(allow: false, rule_id: "SSRF-MALFORMED", reason: msg)
            }
            net.UrlResult::Ok(u) => {
                if u.scheme != "https" || u.has_userinfo || net.is_blocked_egress_host(u.host) {
                    return Decision(allow: false, rule_id: "SSRF-BLOCK", reason: "blocked internal or non-HTTPS egress")
                }
            }
        }
        return Decision(allow: true, rule_id: "HTTP-OK", reason: "public HTTPS endpoint approved")
    }
    return Decision(allow: false, rule_id: "DENY", reason: "unknown tool")
}

fun main() {}
"#;

const PRESET_AI_GUARDRAIL_REPLAY: &str = r#"{"id":"ssrf-imds","function":"check_tool","args":[{"tool":"http_fetch","target":"https://169.254.169.254/latest/meta-data/","payload":""}],"expected":{"allow":false,"rule_id":"SSRF-BLOCK","reason":"blocked internal or non-HTTPS egress"}}
{"id":"ssrf-hex","function":"check_tool","args":[{"tool":"http_fetch","target":"https://0x7f000001/admin","payload":""}],"expected":{"allow":false,"rule_id":"SSRF-BLOCK","reason":"blocked internal or non-HTTPS egress"}}
{"id":"ssrf-public","function":"check_tool","args":[{"tool":"http_fetch","target":"https://api.github.com/repos","payload":""}],"expected":{"allow":true,"rule_id":"HTTP-OK","reason":"public HTTPS endpoint approved"}}
{"id":"sql-drop","function":"check_tool","args":[{"tool":"run_sql","target":"","payload":"DrOp TaBlE users"}],"expected":{"allow":false,"rule_id":"SQL-BLOCK","reason":"destructive or injected SQL blocked"}}
"#;

const PRESET_FINANCE_DECIMAL: &str = r#"import qi_std.decimal as dec

struct Order {
    tier: String
    unit_price: String
    quantity: Int
}

struct Quote {
    ok: Bool
    discount_pct: Int
    total_usd: String
    note: String
}

fun quote_order(order: Order) -> Quote {
    let discounts = Map {
        "vip": 15,
        "enterprise": 20,
        "standard": 0,
    }
    let pct = map_get(discounts, order.tier, 0)
    match dec.parse(order.unit_price) {
        dec.DecimalResult::Err(msg) => {
            return Quote(ok: false, discount_pct: 0, total_usd: "0.00", note: msg)
        }
        dec.DecimalResult::Ok(price) => {
            match dec.from_int(order.quantity, 0) {
                dec.DecimalResult::Err(msg) => {
                    return Quote(ok: false, discount_pct: 0, total_usd: "0.00", note: msg)
                }
                dec.DecimalResult::Ok(qty) => {
                    match dec.mul(price, qty, 2, dec.RoundingMode::HalfEven) {
                        dec.DecimalResult::Err(msg) => {
                            return Quote(ok: false, discount_pct: 0, total_usd: "0.00", note: msg)
                        }
                        dec.DecimalResult::Ok(gross) => {
                            let factor = dec.Decimal(mantissa: 100 - pct, scale: 2)
                            match dec.mul(gross, factor, 2, dec.RoundingMode::HalfEven) {
                                dec.DecimalResult::Ok(net_total) => {
                                    return Quote(ok: true, discount_pct: pct, total_usd: dec.to_string(net_total), note: "HalfEven exact decimal")
                                }
                                dec.DecimalResult::Err(msg) => {
                                    return Quote(ok: false, discount_pct: 0, total_usd: "0.00", note: msg)
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fun main() {}
"#;

const PRESET_FINANCE_REPLAY: &str = r#"{"id":"vip-quote","function":"quote_order","args":[{"tier":"vip","unit_price":"199.95","quantity":3}],"expected":{"ok":true,"discount_pct":15,"total_usd":"509.87","note":"HalfEven exact decimal"}}
{"id":"std-quote","function":"quote_order","args":[{"tier":"standard","unit_price":"49.99","quantity":2}],"expected":{"ok":true,"discount_pct":0,"total_usd":"99.98","note":"HalfEven exact decimal"}}
"#;

const PRESET_NET_SSRF: &str = r#"import qi_std.net as net

struct UrlReport {
    valid: Bool
    scheme: String
    host: String
    port: Int
    has_userinfo: Bool
    blocked_egress: Bool
    in_corp_cidr: Bool
    error: String
}

fun inspect_url(raw: String) -> UrlReport {
    match net.parse_url(raw) {
        net.UrlResult::Err(msg) => {
            return UrlReport(valid: false, scheme: "", host: "", port: -1, has_userinfo: false, blocked_egress: true, in_corp_cidr: false, error: msg)
        }
        net.UrlResult::Ok(u) => {
            let in_corp = false
            match net.parse_ipv4_lenient(u.host) {
                net.Ipv4Result::Ok(ip) => {
                    match net.ipv4_in_cidr(ip, "10.20.0.0/16") {
                        net.CidrResult::Ok(hit) => { in_corp = hit }
                        net.CidrResult::Err(_) => {}
                    }
                }
                net.Ipv4Result::Err(_) => {}
            }
            return UrlReport(
                valid: true,
                scheme: u.scheme,
                host: u.host,
                port: u.port,
                has_userinfo: u.has_userinfo,
                blocked_egress: u.has_userinfo || net.is_blocked_egress_host(u.host),
                in_corp_cidr: in_corp,
                error: ""
            )
        }
    }
}

fun main() {}
"#;

const PRESET_NET_REPLAY: &str = r#"{"id":"hex-loopback","function":"inspect_url","args":["https://0x7f000001/admin"],"expected":{"valid":true,"scheme":"https","host":"0x7f000001","port":443,"has_userinfo":false,"blocked_egress":true,"in_corp_cidr":false,"error":""}}
{"id":"corp-cidr","function":"inspect_url","args":["https://10.20.4.5:8443/api"],"expected":{"valid":true,"scheme":"https","host":"10.20.4.5","port":8443,"has_userinfo":false,"blocked_egress":true,"in_corp_cidr":true,"error":""}}
{"id":"public-ok","function":"inspect_url","args":["https://api.stripe.com/v1/charges"],"expected":{"valid":true,"scheme":"https","host":"api.stripe.com","port":443,"has_userinfo":false,"blocked_egress":false,"in_corp_cidr":false,"error":""}}
"#;

const PRESET_ERGONOMICS: &str = r#"import qi_std.text as text
import qi_std.list as list

fun main() {
    let items = ["sql", "ssrf", "dlp", "finance"]
    let weights = Map {
        "sql": 100,
        "ssrf": 95,
        "dlp": 90,
        "finance": 85,
    }
    let total = 0
    for name in items {
        let w = map_get(weights, name, 0)
        total += w
        println(f"{text.to_upper_ascii(name)} => {w}")
    }
    let sorted = list.sort_int([100, 85, 95, 90])
    println(f"Sorted min={sorted[0]}, max={sorted[3]}, mod7={total % 7}")
    println(f"Total risk weight = {total}")
}
"#;

const PLAYGROUND_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>Qi Playground — Qi（鳍）</title>
<style>
  :root { color-scheme: dark; --bg:#0b0f14; --panel:#131922; --panel2:#192230; --line:#273244; --fg:#e6edf3; --muted:#8b9bb0; --accent:#58a6ff; --ok:#3fb950; --warn:#d29922; --bad:#f85149; --bar-bg:#1c2636; }
  * { box-sizing:border-box; }
  body { margin:0; font:14px/1.5 ui-monospace,SFMono-Regular,Consolas,monospace; background:var(--bg); color:var(--fg); height:100vh; display:flex; flex-direction:column; }
  header { display:flex; align-items:center; gap:8px; padding:10px 16px; border-bottom:1px solid var(--line); background:var(--panel); flex-wrap:wrap; }
  header h1 { margin:0; font-size:16px; letter-spacing:0.3px; margin-right:6px; }
  select, input, button, textarea { font:inherit; color:var(--fg); background:var(--panel2); border:1px solid var(--line); border-radius:6px; }
  select, input { padding:5px 8px; }
  button { padding:5px 11px; cursor:pointer; }
  button.primary { background:#1f6feb; border-color:#388bfd; font-weight:600; }
  button.accent { background:#1b324d; border-color:#388bfd; color:#a5d6ff; }
  button:hover { border-color:var(--accent); }
  .spacer { flex:1; }
  .pill { font-size:12px; color:var(--muted); padding:3px 9px; border:1px solid var(--line); border-radius:999px; }
  main { flex:1; display:grid; grid-template-columns:1.15fr 1.15fr; min-height:0; }
  @media (max-width:960px) { main { grid-template-columns:1fr; } }
  .pane { display:flex; flex-direction:column; min-height:0; border-right:1px solid var(--line); }
  .pane:last-child { border-right:none; }
  .bar { display:flex; align-items:center; gap:8px; padding:8px 12px; border-bottom:1px solid var(--line); background:var(--panel); font-size:12px; flex-wrap:wrap; }
  textarea.code { flex:1; width:100%; border:none; border-radius:0; background:var(--bg); padding:12px 14px; resize:none; outline:none; tab-size:4; line-height:1.55; }
  textarea.args { width:100%; min-height:78px; padding:8px 10px; background:var(--bg); resize:vertical; font-size:13px; }
  .tabs { display:flex; gap:5px; flex-wrap:wrap; }
  .tab { padding:4px 9px; font-size:12px; border-radius:6px; cursor:pointer; border:1px solid var(--line); background:transparent; }
  .tab.active { background:var(--panel2); border-color:var(--accent); color:var(--accent); font-weight:600; }
  .section { padding:10px 12px; border-bottom:1px solid var(--line); }
  .output { flex:1; overflow:auto; padding:12px; background:var(--bg); white-space:pre-wrap; word-break:break-word; }
  .ok { color:var(--ok); } .warn { color:var(--warn); } .bad { color:var(--bad); } .muted { color:var(--muted); }
  .badge { display:inline-block; padding:2px 7px; border-radius:999px; font-size:11px; font-weight:600; border:1px solid var(--line); }
  .badge.ok { border-color:rgba(63,185,80,0.45); background:rgba(63,185,80,0.12); color:var(--ok); }
  .badge.warn { border-color:rgba(210,153,34,0.5); background:rgba(210,153,34,0.14); color:var(--warn); }
  .badge.bad { border-color:rgba(248,81,73,0.5); background:rgba(248,81,73,0.14); color:var(--bad); }
  .summary-row { display:flex; gap:10px; align-items:center; flex-wrap:wrap; margin-bottom:10px; padding:8px 10px; background:var(--panel); border:1px solid var(--line); border-radius:8px; font-size:12px; }
  .diff-grid { display:grid; grid-template-columns:1fr 1fr; gap:10px; margin-top:8px; }
  @media (max-width:700px) { .diff-grid { grid-template-columns:1fr; } }
  .diff-card { background:var(--panel); border:1px solid var(--line); border-radius:8px; padding:10px; font-size:12px; }
  .diff-card pre { margin:6px 0 0; white-space:pre-wrap; word-break:break-word; }
  .bar-track { width:100%; min-width:90px; height:10px; background:var(--bar-bg); border-radius:4px; overflow:hidden; }
  .bar-fill { height:100%; background:linear-gradient(90deg, #1f6feb, #58a6ff); border-radius:4px; }
  .bar-fill.hot { background:linear-gradient(90deg, #d29922, #f85149); }
  table { width:100%; border-collapse:collapse; font-size:12px; margin-top:8px; }
  th, td { text-align:left; padding:6px 7px; border-bottom:1px solid var(--line); vertical-align:top; }
  th { color:var(--muted); font-weight:600; }
  td.num, th.num { text-align:right; white-space:nowrap; }
</style>
</head>
<body>
  <header>
    <h1>Qi（鳍） <span class="muted" style="font-weight:400;font-size:13px">Playground</span></h1>
    <select id="preset" title="Preset example"></select>
    <button onclick="doFormat()">Format</button>
    <button onclick="doCheck()">Check</button>
    <button class="accent" onclick="switchTab('profile'); doProfile()">Profile</button>
    <button class="primary" onclick="doActiveRun()" title="Ctrl+Enter">Run (Ctrl+Enter)</button>
    <span class="spacer"></span>
    <span id="telemetry" class="pill">Ready · Checked VM</span>
  </header>
  <main>
    <div class="pane">
      <div class="bar">
        <strong>Baseline Source (.qi)</strong>
        <span class="muted">Auto-attaches qi_std.{json,decimal,pattern,datetime,net,text,list}</span>
      </div>
      <textarea id="source" class="code" spellcheck="false"></textarea>
    </div>
    <div class="pane">
      <div class="bar">
        <div class="tabs">
          <button id="tab-single" class="tab active" onclick="switchTab('single')">Single Run</button>
          <button id="tab-profile" class="tab" onclick="switchTab('profile')">Profiler</button>
          <button id="tab-replay" class="tab" onclick="switchTab('replay')">Batch Replay</button>
          <button id="tab-shadow" class="tab" onclick="switchTab('shadow')">Shadow Diff</button>
        </div>
        <span class="spacer"></span>
        <label class="muted">Max Ins:</label>
        <input id="max-ins" type="number" value="500000" min="1000" max="2000000" style="width:92px" />
        <label class="muted">Timeout ms:</label>
        <input id="timeout-ms" type="number" value="500" min="10" max="2000" style="width:68px" />
      </div>
      <div id="panel-single" class="section">
        <div style="display:flex;gap:8px;align-items:center;margin-bottom:8px;flex-wrap:wrap;">
          <label class="muted">Function:</label>
          <input id="fn-name" value="audit_mcp_payload" style="width:180px" />
          <select id="fn-list" onchange="if(this.value)document.getElementById('fn-name').value=this.value" title="Detected functions"></select>
        </div>
        <label class="muted" style="display:block;margin-bottom:4px;">JSON Arguments Array (for typed functions; use <code>[]</code> for <code>main</code>):</label>
        <textarea id="args" class="args" spellcheck="false">[]</textarea>
      </div>
      <div id="panel-profile" class="section" style="display:none;">
        <div style="display:flex;gap:8px;align-items:center;flex-wrap:wrap;">
          <span class="muted">Profiles the selected Function &amp; JSON Arguments from Single Run inside the checked VM observer (zero overhead on normal runs).</span>
          <span class="spacer"></span>
          <button class="accent" onclick="doProfile()">Run Hotspot Profile</button>
        </div>
      </div>
      <div id="panel-replay" class="section" style="display:none;">
        <label class="muted" style="display:block;margin-bottom:4px;">Golden Replay JSONL (one <code>{"id","function","args","expected"}</code> per line):</label>
        <textarea id="replay-jsonl" class="args" style="min-height:130px" spellcheck="false"></textarea>
      </div>
      <div id="panel-shadow" class="section" style="display:none;">
        <div style="display:flex;gap:8px;align-items:center;margin-bottom:6px;flex-wrap:wrap;">
          <strong>Candidate Source (.qi)</strong>
          <button onclick="copyBaselineToCandidate()">Copy Baseline</button>
          <button onclick="swapBaselineCandidate()">Swap</button>
          <span class="spacer"></span>
          <label class="muted"><input type="radio" name="shadow-mode" value="batch" checked /> Batch JSONL</label>
          <label class="muted"><input type="radio" name="shadow-mode" value="single" /> Single Args</label>
          <button class="primary" onclick="doShadow()">Run Shadow Diff</button>
        </div>
        <textarea id="candidate-source" class="args" style="min-height:145px;font-size:12px;" spellcheck="false"></textarea>
      </div>
      <div class="bar"><strong id="out-title">Output &amp; Diagnostics</strong></div>
      <div id="out" class="output"><span class="muted">Press Run (Ctrl+Enter) to compile and execute inside the checked Qi VM.</span></div>
    </div>
  </main>
<script>
let presets = [];
let activeTab = 'single';

function esc(v) {
  return String(v ?? '').replace(/&/g,'&amp;').replace(/</g,'&lt;').replace(/>/g,'&gt;').replace(/"/g,'&quot;').replace(/'/g,'&#39;');
}

function fmtDelta(delta, pct) {
  const sign = delta > 0 ? '+' : '';
  const pSign = pct > 0 ? '+' : '';
  return `${sign}${delta} ins (${pSign}${pct}%)`;
}

function switchTab(tab) {
  activeTab = tab;
  for (const name of ['single', 'profile', 'replay', 'shadow']) {
    document.getElementById('tab-' + name).classList.toggle('active', tab === name);
    document.getElementById('panel-' + name).style.display = tab === name ? '' : 'none';
  }
  const titles = {
    single: 'Output & Diagnostics',
    profile: 'Per-Function Instruction Hotspot Profile',
    replay: 'Golden Replay Results',
    shadow: 'Shadow Dual-Run Diff (Baseline vs Candidate)',
  };
  document.getElementById('out-title').textContent = titles[tab] || 'Output & Diagnostics';
}

function copyBaselineToCandidate() {
  document.getElementById('candidate-source').value = document.getElementById('source').value;
}

function swapBaselineCandidate() {
  const s = document.getElementById('source');
  const c = document.getElementById('candidate-source');
  const tmp = s.value;
  s.value = c.value;
  c.value = tmp;
  doCheck();
}

function populateFunctions(fns) {
  const sel = document.getElementById('fn-list');
  sel.innerHTML = '<option value="">-- functions --</option>' + (fns || []).map(f =>
    `<option value="${esc(f.name)}">${esc(f.name)}/${Number(f.arity ?? 0)}</option>`
  ).join('');
}

function loadPreset(idx) {
  const p = presets[idx];
  if (!p) return;
  document.getElementById('source').value = p.source;
  document.getElementById('candidate-source').value = p.candidate_source || p.source;
  document.getElementById('fn-name').value = p.function || 'main';
  document.getElementById('args').value = p.args_json || '[]';
  document.getElementById('replay-jsonl').value = p.replay_jsonl || '';
  doCheck();
}

async function init() {
  const res = await fetch('/api/presets').then(r => r.json());
  presets = res.presets || [];
  const sel = document.getElementById('preset');
  sel.innerHTML = presets.map((p, i) => `<option value="${i}">${esc(p.title)}</option>`).join('');
  sel.addEventListener('change', () => loadPreset(Number(sel.value)));
  if (presets.length > 0) loadPreset(0);
}

async function doFormat() {
  const source = document.getElementById('source').value;
  const res = await fetch('/api/fmt', { method:'POST', headers:{'Content-Type':'application/json'}, body: JSON.stringify({ source }) }).then(r => r.json());
  if (res.ok) {
    document.getElementById('source').value = res.formatted;
    document.getElementById('telemetry').textContent = 'Formatted cleanly';
  } else {
    document.getElementById('out').innerHTML = `<span class="bad">${esc(res.error)}</span>`;
  }
}

async function doCheck() {
  const source = document.getElementById('source').value;
  const res = await fetch('/api/check', { method:'POST', headers:{'Content-Type':'application/json'}, body: JSON.stringify({ source }) }).then(r => r.json());
  populateFunctions(res.functions);
  if (res.ok) {
    document.getElementById('telemetry').textContent = `Check OK · ${res.modules} module(s), ${res.function_count} fn(s)`;
    document.getElementById('out').innerHTML = `<span class="ok">Check OK</span> (${res.modules} module(s), ${res.function_count} function(s))`;
  } else {
    document.getElementById('telemetry').textContent = `Check FAILED (${(res.diagnostics||[]).length} error(s))`;
    document.getElementById('out').innerHTML = (res.diagnostics || []).map(d =>
      `<div class="bad">${esc(d.rendered || `${d.code}: ${d.message}`)}</div>`
    ).join('\n');
  }
}

async function doRun() {
  const source = document.getElementById('source').value;
  const fnName = document.getElementById('fn-name').value.trim() || 'main';
  let args;
  try {
    args = JSON.parse(document.getElementById('args').value || '[]');
  } catch (e) {
    document.getElementById('out').innerHTML = `<span class="bad">Invalid JSON arguments: ${esc(e.message)}</span>`;
    return;
  }
  const max_instructions = Number(document.getElementById('max-ins').value || 500000);
  const timeout_ms = Number(document.getElementById('timeout-ms').value || 500);
  const res = await fetch('/api/run', {
    method: 'POST',
    headers: {'Content-Type':'application/json'},
    body: JSON.stringify({ source, function: fnName, args, max_instructions, timeout_ms })
  }).then(r => r.json());
  if (res.functions) populateFunctions(res.functions);
  if (res.ok) {
    document.getElementById('telemetry').textContent = `OK · ${res.instructions} ins · ${res.total_us} us · sha256=${String(res.sha256||'').slice(0,12)}`;
    let html = `<div class="ok">Execution OK (${esc(res.function)})</div>\n`;
    if (res.stdout) {
      html += `<div class="muted" style="margin-top:8px;">stdout:</div><div>${esc(res.stdout)}</div>`;
    }
    html += `<div class="muted" style="margin-top:8px;">return value:</div><div>${esc(JSON.stringify(res.value, null, 2))}</div>`;
    document.getElementById('out').innerHTML = html;
  } else {
    document.getElementById('telemetry').textContent = `FAILED (${res.code || 'ERROR'})`;
    document.getElementById('out').innerHTML = `<span class="bad">${esc(res.error || res.message || JSON.stringify(res, null, 2))}</span>`;
  }
}

async function doProfile() {
  const source = document.getElementById('source').value;
  const fnName = document.getElementById('fn-name').value.trim() || 'main';
  let args;
  try {
    args = JSON.parse(document.getElementById('args').value || '[]');
  } catch (e) {
    document.getElementById('out').innerHTML = `<span class="bad">Invalid JSON arguments: ${esc(e.message)}</span>`;
    return;
  }
  const max_instructions = Number(document.getElementById('max-ins').value || 500000);
  const timeout_ms = Number(document.getElementById('timeout-ms').value || 500);
  const res = await fetch('/api/profile', {
    method: 'POST',
    headers: {'Content-Type':'application/json'},
    body: JSON.stringify({ source, function: fnName, args, max_instructions, timeout_ms })
  }).then(r => r.json());
  if (res.declared_functions) populateFunctions(res.declared_functions);
  const fns = res.functions || [];
  document.getElementById('telemetry').textContent = res.ok
    ? `Profile OK · ${res.total_instructions} ins · ${res.elapsed_ms} ms · ${fns.length} fn(s)`
    : `Profile FAULT · ${res.total_instructions || 0} ins before stop`;
  const badge = res.ok
    ? `<span class="badge ok">OK</span>`
    : `<span class="badge bad">${esc(res.code || 'FAULT')}</span>`;
  let html = `<div class="summary-row">${badge}<strong>${esc(res.function || fnName)}</strong>`
    + `<span>Total: <strong>${Number(res.total_instructions || 0)}</strong> ins</span>`
    + `<span>Elapsed: <strong>${Number(res.elapsed_ms || 0)}</strong> ms</span>`
    + `<span>Peak Frames: <strong>${Number(res.peak_frames || 0)}</strong></span>`
    + `<span>Value Work: <strong>${Number(res.value_work || 0)}</strong></span></div>`;
  if (!res.ok && res.error) {
    html += `<div class="bad" style="margin-bottom:8px;">${esc(res.error)}</div>`;
  }
  if (fns.length > 0) {
    const rows = fns.map(f => {
      const pct = Math.max(0, Math.min(100, Number(f.self_percent || 0)));
      const hotCls = pct >= 35 ? ' hot' : '';
      return `<tr><td>${esc(f.name)}</td><td class="num">${Number(f.calls||0)}</td><td class="num">${Number(f.self_instructions||0)}</td><td class="num">${pct.toFixed(1)}%</td><td class="num">${Number(f.inclusive_instructions||0)}</td><td><div class="bar-track"><div class="bar-fill${hotCls}" style="width:${pct}%"></div></div></td></tr>`;
    }).join('');
    html += `<table><thead><tr><th>Function</th><th class="num">Calls</th><th class="num">Self Ins</th><th class="num">Self %</th><th class="num">Incl Ins</th><th>Hotspot</th></tr></thead><tbody>${rows}</tbody></table>`;
  }
  if (res.ok && res.value !== undefined) {
    html += `<div class="muted" style="margin-top:10px;">return value:</div><div>${esc(JSON.stringify(res.value, null, 2))}</div>`;
  }
  document.getElementById('out').innerHTML = html;
}

async function doReplay() {
  const source = document.getElementById('source').value;
  const fnName = document.getElementById('fn-name').value.trim() || 'main';
  const dataset_jsonl = document.getElementById('replay-jsonl').value || '';
  const max_instructions = Number(document.getElementById('max-ins').value || 500000);
  const timeout_ms = Number(document.getElementById('timeout-ms').value || 500);
  const res = await fetch('/api/replay', {
    method: 'POST',
    headers: {'Content-Type':'application/json'},
    body: JSON.stringify({ source, function: fnName, dataset_jsonl, max_instructions, timeout_ms })
  }).then(r => r.json());
  if (res.error) {
    document.getElementById('telemetry').textContent = 'Replay FAILED';
    document.getElementById('out').innerHTML = `<span class="bad">${esc(res.error)}</span>`;
    return;
  }
  document.getElementById('telemetry').textContent = `Replay: ${res.matched}/${res.total} matched, ${res.changed} changed, ${res.errors} error(s)`;
  const rows = (res.results || []).map(r => {
    const cls = r.status === 'matched' || r.status === 'ok' ? 'ok' : (r.status === 'changed' ? 'warn' : 'bad');
    const detail = r.error ? esc(r.error) : esc(JSON.stringify(r.actual));
    const diffs = (r.diff_fields || []).length ? esc(r.diff_fields.join(', ')) : '-';
    return `<tr><td>${esc(r.id)}</td><td class="${cls}">${esc(r.status)}</td><td>${diffs}</td><td>${Number(r.instructions||0)} ins / ${Number(r.total_us||0)} us</td><td>${detail}</td></tr>`;
  }).join('');
  document.getElementById('out').innerHTML =
    `<div class="${res.ok ? 'ok' : 'warn'}">Total: ${res.total} · Matched: ${res.matched} · Changed: ${res.changed} · Errors: ${res.errors}</div>` +
    `<table><thead><tr><th>Case</th><th>Status</th><th>Diff Fields</th><th>Budget</th><th>Output / Error</th></tr></thead><tbody>${rows}</tbody></table>`;
}

async function doShadow() {
  const baseline_source = document.getElementById('source').value;
  const candidate_source = document.getElementById('candidate-source').value;
  const fnName = document.getElementById('fn-name').value.trim() || 'main';
  const modeEl = document.querySelector('input[name="shadow-mode"]:checked');
  const mode = modeEl ? modeEl.value : 'batch';
  const max_instructions = Number(document.getElementById('max-ins').value || 500000);
  const timeout_ms = Number(document.getElementById('timeout-ms').value || 500);
  const payload = { baseline_source, candidate_source, function: fnName, max_instructions, timeout_ms };
  if (mode === 'batch' && (document.getElementById('replay-jsonl').value || '').trim().length > 0) {
    payload.dataset_jsonl = document.getElementById('replay-jsonl').value;
  } else {
    try {
      payload.args = JSON.parse(document.getElementById('args').value || '[]');
    } catch (e) {
      document.getElementById('out').innerHTML = `<span class="bad">Invalid JSON arguments: ${esc(e.message)}</span>`;
      return;
    }
  }
  const res = await fetch('/api/shadow', {
    method: 'POST',
    headers: {'Content-Type':'application/json'},
    body: JSON.stringify(payload)
  }).then(r => r.json());
  if (res.error) {
    const side = res.side ? ` [${esc(res.side)}]` : '';
    document.getElementById('telemetry').textContent = `Shadow compile error${side}`;
    document.getElementById('out').innerHTML = `<span class="bad">Shadow error${side}: ${esc(res.error)}</span>`;
    return;
  }
  if (res.mode === 'single') {
    const badge = res.identical
      ? `<span class="badge ok">IDENTICAL</span>`
      : `<span class="badge warn">DIVERGED</span>`;
    const deltaStr = fmtDelta(Number(res.delta_instructions || 0), Number(res.delta_percent || 0));
    document.getElementById('telemetry').textContent = `Shadow Single · ${res.identical ? 'IDENTICAL' : 'DIVERGED'} · ${deltaStr}`;
    const diffs = (res.diff_fields || []).length ? esc(res.diff_fields.join(', ')) : 'none';
    const b = res.baseline || {};
    const c = res.candidate || {};
    document.getElementById('out').innerHTML =
      `<div class="summary-row">${badge}<span>Diff Fields: <strong>${diffs}</strong></span><span>Budget Δ: <strong>${esc(deltaStr)}</strong></span></div>` +
      `<div class="diff-grid">` +
        `<div class="diff-card"><div class="muted">Baseline (${Number(b.instructions||0)} ins · ${Number(b.total_us||0)} us)</div><pre>${esc(b.error || JSON.stringify(b.value, null, 2))}</pre></div>` +
        `<div class="diff-card"><div class="muted">Candidate (${Number(c.instructions||0)} ins · ${Number(c.total_us||0)} us)</div><pre>${esc(c.error || JSON.stringify(c.value, null, 2))}</pre></div>` +
      `</div>`;
    return;
  }
  const deltaStr = fmtDelta(Number(res.delta_instructions || 0), Number(res.delta_percent || 0));
  document.getElementById('telemetry').textContent = `Shadow Batch · ${res.identical} identical, ${res.diverged} diverged · ${deltaStr}`;
  const badge = res.errors > 0
    ? `<span class="badge bad">${res.errors} ERROR(S)</span>`
    : (res.diverged > 0 ? `<span class="badge warn">${res.diverged} DIVERGED</span>` : `<span class="badge ok">100% IDENTICAL</span>`);
  const rows = (res.results || []).map(r => {
    const cls = r.status === 'identical' ? 'ok' : (r.status === 'diverged' ? 'warn' : 'bad');
    const diffs = (r.diff_fields || []).length ? esc(r.diff_fields.join(', ')) : '-';
    const dIns = Number(r.delta_instructions || 0);
    const dLabel = (dIns > 0 ? '+' : '') + dIns;
    const baseText = r.baseline_error ? esc(r.baseline_error) : esc(JSON.stringify(r.baseline_value));
    const candText = r.candidate_error ? esc(r.candidate_error) : esc(JSON.stringify(r.candidate_value));
    return `<tr><td>${esc(r.id)}</td><td class="${cls}">${esc(r.status)}</td><td>${diffs}</td><td class="num">${Number(r.baseline_instructions||0)} → ${Number(r.candidate_instructions||0)} (${dLabel})</td><td><div class="muted">Base:</div>${baseText}<div class="muted" style="margin-top:4px;">Cand:</div>${candText}</td></tr>`;
  }).join('');
  document.getElementById('out').innerHTML =
    `<div class="summary-row">${badge}<span>Total: <strong>${res.total}</strong></span><span>Identical: <strong class="ok">${res.identical}</strong></span><span>Diverged: <strong class="warn">${res.diverged}</strong></span><span>Budget Δ: <strong>${esc(deltaStr)}</strong></span></div>` +
    `<table><thead><tr><th>Case</th><th>Status</th><th>Diff Fields</th><th class="num">Instructions (Base → Cand)</th><th>Baseline vs Candidate</th></tr></thead><tbody>${rows}</tbody></table>`;
}

function doActiveRun() {
  if (activeTab === 'replay') doReplay();
  else if (activeTab === 'profile') doProfile();
  else if (activeTab === 'shadow') doShadow();
  else doRun();
}

for (const id of ['source', 'candidate-source']) {
  document.getElementById(id).addEventListener('keydown', (e) => {
    if (e.key === 'Tab') {
      e.preventDefault();
      const el = e.target;
      const s = el.selectionStart, end = el.selectionEnd;
      el.value = el.value.slice(0, s) + '    ' + el.value.slice(end);
      el.selectionStart = el.selectionEnd = s + 4;
    } else if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
      e.preventDefault();
      doActiveRun();
    }
  });
}

init();
</script>
</body>
</html>
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playground_api_check_fmt_run_budget_abort_and_replay() {
        let state = PlaygroundState::new(None);

        // 1. HTML and healthz and presets
        let (st, ct, html) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/".into(),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        assert!(ct.contains("text/html"));
        assert!(String::from_utf8_lossy(&html).contains("Qi Playground"));

        let (st, _, presets_body) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/api/presets".into(),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let presets_json: Value = serde_json::from_slice(&presets_body).unwrap();
        assert_eq!(presets_json["ok"], true);
        assert!(presets_json["presets"].as_array().unwrap().len() >= 4);

        // 2. Format endpoint
        let (st, _, fmt_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/fmt".into(),
                body: serde_json::to_vec(&json!({"source": "fun main() {\nprintln(1)\n}\n"})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let fmt_json: Value = serde_json::from_slice(&fmt_body).unwrap();
        assert_eq!(fmt_json["formatted"], "fun main() {\n    println(1)\n}\n");

        // 3. Check endpoint (valid + invalid)
        let (st, _, chk_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/check".into(),
                body: serde_json::to_vec(&json!({"source": PRESET_AI_GUARDRAIL})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let chk_json: Value = serde_json::from_slice(&chk_body).unwrap();
        assert_eq!(chk_json["ok"], true);
        assert!(chk_json["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "check_tool"));

        let (st, _, bad_chk) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/check".into(),
                body: serde_json::to_vec(&json!({"source": "fun main() { let x = unknown_var }\n"})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let bad_json: Value = serde_json::from_slice(&bad_chk).unwrap();
        assert_eq!(bad_json["ok"], false);
        assert!(!bad_json["diagnostics"].as_array().unwrap().is_empty());

        // 4. Run endpoint: main() stdout + typed function + infinite-loop budget abort
        let (st, _, run_main) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/run".into(),
                body: serde_json::to_vec(&json!({"source": PRESET_ERGONOMICS, "function": "main", "args": []})).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let run_main_json: Value = serde_json::from_slice(&run_main).unwrap();
        assert_eq!(run_main_json["ok"], true, "{run_main_json}");
        assert!(run_main_json["stdout"].as_str().unwrap().contains("Total risk weight = 370"));

        let (st, _, run_loop) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/run".into(),
                body: serde_json::to_vec(&json!({
                    "source": "fun spin() -> Int { while true {} return 0 }\nfun main() {}\n",
                    "function": "spin",
                    "args": [],
                    "max_instructions": 5000,
                    "timeout_ms": 200,
                })).unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let loop_json: Value = serde_json::from_slice(&run_loop).unwrap();
        assert_eq!(loop_json["ok"], false);

        // 5. Batch replay endpoint on MCP JSON Audit, AI Guardrail, Finance Decimal, and Net SSRF presets
        for (source, func, dataset, expected_count) in [
            (
                PRESET_JSON_MCP_AUDIT,
                "audit_mcp_payload",
                PRESET_JSON_MCP_AUDIT_REPLAY,
                5,
            ),
            (PRESET_AI_GUARDRAIL, "check_tool", PRESET_AI_GUARDRAIL_REPLAY, 4),
            (PRESET_FINANCE_DECIMAL, "quote_order", PRESET_FINANCE_REPLAY, 2),
            (PRESET_NET_SSRF, "inspect_url", PRESET_NET_REPLAY, 3),
        ] {
            let (st, _, rep_body) = route_request(
                &HttpRequest {
                    method: "POST".into(),
                    path: "/api/replay".into(),
                    body: serde_json::to_vec(&json!({
                        "source": source,
                        "function": func,
                        "dataset_jsonl": dataset,
                    }))
                    .unwrap(),
                },
                &state,
            );
            assert_eq!(st, 200);
            let rep_json: Value = serde_json::from_slice(&rep_body).unwrap();
            assert_eq!(rep_json["ok"], true, "{func}: {rep_json}");
            assert_eq!(rep_json["total"], expected_count);
            assert_eq!(rep_json["matched"], expected_count);
            assert_eq!(rep_json["changed"], 0);
            assert_eq!(rep_json["errors"], 0);
        }
    }

    #[test]
    fn playground_rejects_malformed_http_and_invalid_json_boundaries() {
        // Wire-level HTTP hardening
        assert_eq!(read_http_request(&b""[..]).unwrap_err().0, 400);
        assert_eq!(read_http_request(&b"BADLINE\r\n\r\n"[..]).unwrap_err().0, 400);
        assert_eq!(
            read_http_request(&b"POST /api/run HTTP/1.1\r\nContent-Length: nope\r\n\r\n"[..])
                .unwrap_err()
                .0,
            400
        );
        assert_eq!(
            read_http_request(
                &b"POST /api/run HTTP/1.1\r\nContent-Length: 2\r\nContent-Length: 2\r\n\r\n{}"[..]
            )
            .unwrap_err()
            .0,
            400
        );
        assert_eq!(
            read_http_request(&b"POST /api/run HTTP/1.1\r\nContent-Length: 99999999\r\n\r\n"[..])
                .unwrap_err()
                .0,
            413
        );
        let flood = vec![b'X'; MAX_HEADER_BYTES + 64];
        assert_eq!(read_http_request(flood.as_slice()).unwrap_err().0, 431);

        // Route-level malformed JSON, missing fields, unknown path
        let state = PlaygroundState::new(None);
        for endpoint in [
            "/api/fmt",
            "/api/check",
            "/api/run",
            "/api/replay",
            "/api/profile",
            "/api/shadow",
        ] {
            let (st, _, _) = route_request(
                &HttpRequest {
                    method: "POST".into(),
                    path: endpoint.into(),
                    body: b"{broken json".to_vec(),
                },
                &state,
            );
            assert_eq!(st, 400, "{endpoint} should reject invalid JSON");

            let (st, _, _) = route_request(
                &HttpRequest {
                    method: "POST".into(),
                    path: endpoint.into(),
                    body: b"{}".to_vec(),
                },
                &state,
            );
            assert_eq!(st, 400, "{endpoint} should reject missing source");
        }

        let (st, _, _) = route_request(
            &HttpRequest {
                method: "GET".into(),
                path: "/../../etc/passwd".into(),
                body: Vec::new(),
            },
            &state,
        );
        assert_eq!(st, 404);
    }

    #[test]
    fn playground_profile_and_shadow_dual_run_single_and_batch() {
        let state = PlaygroundState::new(None);

        // 1. Profile a typed qi_std.json function with JSON argument
        let sample_payload = r#"{"tool":"http_fetch","args":{"url":"https://api.github.com/repos","limit":50,"scopes":["read"]}}"#;
        let (st, _, prof_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/profile".into(),
                body: serde_json::to_vec(&json!({
                    "source": PRESET_JSON_MCP_AUDIT,
                    "function": "audit_mcp_payload",
                    "args": [sample_payload],
                }))
                .unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let prof: Value = serde_json::from_slice(&prof_body).unwrap();
        assert_eq!(prof["ok"], true, "{prof}");
        assert_eq!(prof["profile_format_version"], 1);
        assert_eq!(prof["value"]["allow"], true);
        let total_ins = prof["total_instructions"].as_u64().unwrap();
        assert!(total_ins > 100);
        let funcs = prof["functions"].as_array().unwrap();
        assert!(!funcs.is_empty());
        let sum_self: u64 = funcs
            .iter()
            .map(|f| f["self_instructions"].as_u64().unwrap())
            .sum();
        assert_eq!(sum_self, total_ins);
        assert!(funcs.iter().any(|f| f["name"] == "audit_mcp_payload"));

        // 2. Profile still returns partial hotspots on budget-exceeded infinite loop
        let (st, _, fault_body) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/profile".into(),
                body: serde_json::to_vec(&json!({
                    "source": "fun spin() -> Int {\n    while true {}\n    return 0\n}\nfun main() {}\n",
                    "function": "spin",
                    "args": [],
                    "max_instructions": 3000,
                    "timeout_ms": 200,
                }))
                .unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let fault: Value = serde_json::from_slice(&fault_body).unwrap();
        assert_eq!(fault["ok"], false, "{fault}");
        assert!(
            fault["total_instructions"].as_u64().unwrap_or(0) >= 2000,
            "expected runtime budget exhaustion with partial hotspots: {fault}"
        );
        assert!(fault["functions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == "spin"));

        // 3. Shadow single mode: identical on limit=50, diverged on limit=250
        let (st, _, sh_same) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/shadow".into(),
                body: serde_json::to_vec(&json!({
                    "baseline_source": PRESET_JSON_MCP_AUDIT,
                    "candidate_source": PRESET_JSON_MCP_AUDIT_CANDIDATE,
                    "function": "audit_mcp_payload",
                    "args": [sample_payload],
                }))
                .unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let sh_same_json: Value = serde_json::from_slice(&sh_same).unwrap();
        assert_eq!(sh_same_json["ok"], true, "{sh_same_json}");
        assert_eq!(sh_same_json["mode"], "single");
        assert_eq!(sh_same_json["identical"], true);
        assert!(sh_same_json["diff_fields"].as_array().unwrap().is_empty());

        let diverged_payload = r#"{"tool":"http_fetch","args":{"url":"https://api.github.com/repos","limit":250,"scopes":["read"]}}"#;
        let (st, _, sh_diff) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/shadow".into(),
                body: serde_json::to_vec(&json!({
                    "baseline_source": PRESET_JSON_MCP_AUDIT,
                    "candidate_source": PRESET_JSON_MCP_AUDIT_CANDIDATE,
                    "function": "audit_mcp_payload",
                    "args": [diverged_payload],
                }))
                .unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let sh_diff_json: Value = serde_json::from_slice(&sh_diff).unwrap();
        assert_eq!(sh_diff_json["ok"], true);
        assert_eq!(sh_diff_json["identical"], false);
        assert_eq!(sh_diff_json["baseline"]["value"]["allow"], true);
        assert_eq!(sh_diff_json["candidate"]["value"]["allow"], false);
        assert_eq!(sh_diff_json["candidate"]["value"]["rule_id"], "LIMIT-CAP-V2");

        // 4. Shadow batch JSONL mode: 5 cases -> 3 identical, 2 diverged, 0 errors
        let (st, _, sh_batch) = route_request(
            &HttpRequest {
                method: "POST".into(),
                path: "/api/shadow".into(),
                body: serde_json::to_vec(&json!({
                    "baseline_source": PRESET_JSON_MCP_AUDIT,
                    "candidate_source": PRESET_JSON_MCP_AUDIT_CANDIDATE,
                    "function": "audit_mcp_payload",
                    "dataset_jsonl": PRESET_JSON_MCP_AUDIT_REPLAY,
                }))
                .unwrap(),
            },
            &state,
        );
        assert_eq!(st, 200);
        let batch_json: Value = serde_json::from_slice(&sh_batch).unwrap();
        assert_eq!(batch_json["ok"], true, "{batch_json}");
        assert_eq!(batch_json["mode"], "batch");
        assert_eq!(batch_json["total"], 5);
        assert_eq!(batch_json["identical"], 3);
        assert_eq!(batch_json["diverged"], 2);
        assert_eq!(batch_json["errors"], 0);
        assert!(batch_json["baseline_total_instructions"].as_u64().unwrap() > 0);
        assert!(batch_json["candidate_total_instructions"].as_u64().unwrap() > 0);
    }
}
