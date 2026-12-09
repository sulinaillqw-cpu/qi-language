//! JSON-RPC acceptance using a real qi lsp subprocess and unsaved source text.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Project {
    root: PathBuf,
    parent: PathBuf,
}
impl Project {
    fn new() -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = parent.join(format!(
            "qi-lsp-中 文-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("qi.toml"), "[project]\nname = \"lsp_fixture\"\n").unwrap();
        fs::write(
            root.join("src/main.qi"),
            "fun main() {\n    println(\"disk\")\n}\n",
        )
        .unwrap();
        Self { root, parent }
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        if let Ok(resolved) = fs::canonicalize(&self.root) {
            if resolved == self.root && resolved.parent() == Some(self.parent.as_path()) {
                let _ = fs::remove_dir_all(resolved);
            }
        }
    }
}

fn uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!(
        "file://{}{}",
        if encoded.starts_with('/') { "" } else { "/" },
        encoded
    )
}

struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    messages: Receiver<Value>,
    next_id: i64,
    backlog: RefCell<VecDeque<Value>>,
    history: RefCell<Vec<Value>>,
    stage: &'static str,
    stage_started: Instant,
}
impl Client {
    fn new(project: &Project) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_qi"))
            .arg("lsp")
            .current_dir(&project.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let (sender, messages) = mpsc::channel();
        thread::spawn(move || loop {
            let mut length = None;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    return;
                }
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.strip_prefix("Content-Length:") {
                    length = Some(value.trim().parse::<usize>().unwrap());
                } else {
                    panic!("unexpected server stdout header {line:?}");
                }
            }
            let length = length.expect("framed server message");
            assert!(length <= 8 * 1_048_576);
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            if sender.send(serde_json::from_slice(&body).unwrap()).is_err() {
                return;
            }
        });
        Self {
            child,
            stdin: Some(stdin),
            messages,
            next_id: 0,
            backlog: RefCell::new(VecDeque::new()),
            history: RefCell::new(Vec::new()),
            stage: "client startup",
            stage_started: Instant::now(),
        }
    }
    fn stage(&mut self, stage: &'static str) {
        eprintln!(
            "{} completed in {:?}",
            self.stage,
            self.stage_started.elapsed()
        );
        self.stage = stage;
        self.stage_started = Instant::now();
        eprintln!("starting {stage}");
    }
    fn raw(&mut self, body: &[u8]) {
        let stdin = self.stdin.as_mut().unwrap();
        write!(stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
        stdin.write_all(body).unwrap();
        stdin.flush().unwrap();
    }
    fn send(&mut self, value: Value) {
        self.raw(&serde_json::to_vec(&value).unwrap());
    }
    fn notification(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }
    fn next(&self) -> Value {
        if let Some(message) = self.backlog.borrow_mut().pop_front() {
            return message;
        }
        self.receive(Duration::from_secs(10))
    }
    fn receive(&self, timeout: Duration) -> Value {
        let message = self.messages.recv_timeout(timeout).unwrap_or_else(|error| {
            panic!(
                "timely framed language server response during {} after {:?}: {error:?}",
                self.stage,
                self.stage_started.elapsed()
            )
        });
        self.history.borrow_mut().push(message.clone());
        message
    }
    fn matching(&self, predicate: impl Fn(&Value) -> bool) -> Value {
        let stored = self.backlog.borrow().iter().position(&predicate);
        if let Some(index) = stored {
            return self.backlog.borrow_mut().remove(index).unwrap();
        }
        let started = Instant::now();
        loop {
            let message = self.receive(Duration::from_secs(10).saturating_sub(started.elapsed()));
            if predicate(&message) {
                return message;
            }
            self.backlog.borrow_mut().push_back(message);
        }
    }
    fn begin_request(&mut self, method: &str, params: Value) -> i64 {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        id
    }
    fn response_for(&self, id: i64) -> Value {
        self.matching(|message| message["id"] == id)
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.begin_request(method, params);
        self.response_for(id)
    }
    fn initialize(&mut self, project: &Project) {
        let response = self.request(
            "initialize",
            json!({"rootUri": uri(&project.root), "capabilities": {}}),
        );
        assert_eq!(
            response["result"]["capabilities"]["positionEncoding"],
            "utf-16"
        );
        self.notification("initialized", json!({}));
    }
    fn diagnostics(&self, expected_uri: &str, version: i64) -> Value {
        self.matching(|message| {
            message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == expected_uri
                && message["params"]["version"] == version
        })["params"]["diagnostics"]
            .clone()
    }
    fn exit_code(&mut self) -> i32 {
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                return status.code().unwrap();
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "language server did not exit"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
    fn shutdown(&mut self) {
        let response = self.request("shutdown", Value::Null);
        assert!(response["result"].is_null());
        self.notification("exit", Value::Null);
        assert_eq!(self.exit_code(), 0);
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn unsaved_overlays_publish_utf16_diagnostics_and_provide_editor_queries() {
    let project = Project::new();
    let source_path = project.root.join("src/main.qi");
    let original = fs::read(&source_path).unwrap();
    let document_uri = uri(&source_path);
    let mut client = Client::new(&project);
    client.initialize(&project);
    let broken = "fun main() {\n    println(\"😀\" + missing)\n}\n";
    client.notification("textDocument/didOpen", json!({"textDocument": {"uri": document_uri, "languageId": "qi", "version": 1, "text": broken}}));
    let diagnostics = client.diagnostics(&document_uri, 1);
    assert_eq!(diagnostics[0]["code"], "QI4101");
    assert_eq!(
        diagnostics[0]["range"]["start"]["character"],
        "    println(\"😀\" + ".encode_utf16().count()
    );
    assert_eq!(fs::read(&source_path).unwrap(), original);
    let fixed = "fun helper(value: Int) -> Int {\n    return value + 1\n}\nfun main() {\n    println(helper(4))\n}\n";
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"text": fixed}]}));
    assert!(client
        .diagnostics(&document_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    let query =
        json!({"textDocument": {"uri": document_uri}, "position": {"line": 4, "character": 15}});
    let hover = client.request("textDocument/hover", query.clone());
    assert!(hover["result"]["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("fun helper(value: Int) -> Int"));
    let definition = client.request("textDocument/definition", query.clone());
    assert_eq!(definition["result"][0]["range"]["start"]["line"], 0);
    assert_eq!(definition["result"][0]["uri"], document_uri);
    let completion = client.request("textDocument/completion", query);
    assert!(completion["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["label"] == "helper"));
    client.notification(
        "textDocument/didClose",
        json!({"textDocument": {"uri": document_uri}}),
    );
    let closed = client.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": document_uri}, "position": {"line": 0, "character": 4}}),
    );
    assert_eq!(closed["error"]["code"], -32602);
    assert_eq!(fs::read(source_path).unwrap(), original);
    client.shutdown();
}

#[test]
fn incremental_utf16_edits_reject_split_surrogates_and_stale_versions() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let mut client = Client::new(&project);
    client.initialize(&project);
    let source = "fun main() {\n    println(\"😀\")\n}\n";
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert!(client
        .diagnostics(&document_uri, 1)
        .as_array()
        .unwrap()
        .is_empty());
    // The range splits the two UTF-16 units of the emoji and must leave the
    // accepted version/text intact, without publishing a new version.
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"range": {"start": {"line": 1, "character": 14}, "end": {"line": 1, "character": 14}}, "text": "x"}]}));
    let hover = client.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": document_uri}, "position": {"line": 1, "character": 5}}),
    );
    assert!(hover["result"]["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("println"));
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"range": {"start": {"line": 1, "character": 13}, "end": {"line": 1, "character": 15}}, "text": "OK"}]}));
    assert!(client
        .diagnostics(&document_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 1}, "contentChanges": [{"text": "invalid stale source"}]}));
    let hover = client.request(
        "textDocument/hover",
        json!({"textDocument": {"uri": document_uri}, "position": {"line": 1, "character": 5}}),
    );
    assert!(!hover["result"].is_null());
    client.shutdown();
}

#[test]
fn parse_error_recovers_and_lifecycle_enforces_initialize_and_shutdown() {
    let project = Project::new();
    let mut client = Client::new(&project);
    client.raw(b"{invalid json");
    assert_eq!(client.next()["error"]["code"], -32700);
    assert_eq!(
        client.request("textDocument/hover", json!({}))["error"]["code"],
        -32002
    );
    client.initialize(&project);
    assert_eq!(
        client.request("unknown/method", json!({}))["error"]["code"],
        -32601
    );
    let shutdown = client.request("shutdown", Value::Null);
    assert!(shutdown.get("result").is_some());
    assert_eq!(
        client.request("textDocument/hover", json!({}))["error"]["code"],
        -32600
    );
    client.notification("exit", Value::Null);
    assert_eq!(client.exit_code(), 0);
}

#[test]
fn dependency_definitions_use_physical_uris_and_completion_survives_incomplete_bodies() {
    let project = Project::new();
    fs::write(
        project.root.join("qi.toml"),
        "[project]\nname = \"lsp_fixture\"\n[dependencies]\nmath = { path = \"library\" }\n",
    )
    .unwrap();
    fs::create_dir_all(project.root.join("library/src")).unwrap();
    fs::write(
        project.root.join("library/qi.toml"),
        "[project]\nname = \"math_library\"\n",
    )
    .unwrap();
    let library_path = project.root.join("library/src/lib.qi");
    fs::write(
        &library_path,
        "module lib\nfun twice(value: Int) -> Int {\n    return value * 2\n}\n",
    )
    .unwrap();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let mut client = Client::new(&project);
    client.initialize(&project);
    let source = "import math.lib as math\nfun main() {\n    println(math.twice(2))\n}\n";
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert!(client
        .diagnostics(&document_uri, 1)
        .as_array()
        .unwrap()
        .is_empty());
    let definition = client.request(
        "textDocument/definition",
        json!({"textDocument": {"uri": document_uri}, "position": {"line": 2, "character": 19}}),
    );
    assert_eq!(definition["result"][0]["uri"], uri(&library_path));
    assert_eq!(definition["result"][0]["range"]["start"]["line"], 1);
    let incomplete = "import math.lib as math\nfun main() {\n    math.\n}\n";
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"text": incomplete}]}));
    assert!(!client
        .diagnostics(&document_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    let completion = client.request(
        "textDocument/completion",
        json!({"textDocument": {"uri": document_uri}, "position": {"line": 2, "character": 9}}),
    );
    assert!(completion["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["label"] == "twice"));
    client.shutdown();
}

#[test]
fn oversized_or_duplicate_length_frames_exit_without_waiting_for_bodies() {
    let project = Project::new();
    for header in [
        "Content-Length: 8388609\r\n\r\n",
        "Content-Length: 2\r\ncontent-length: 2\r\n\r\n",
        "X-Header: ",
    ] {
        let mut client = Client::new(&project);
        client
            .stdin
            .as_mut()
            .unwrap()
            .write_all(header.as_bytes())
            .unwrap();
        if header == "X-Header: " {
            client
                .stdin
                .as_mut()
                .unwrap()
                .write_all(&vec![b'x'; 8192])
                .unwrap();
        }
        client.stdin.as_mut().unwrap().flush().unwrap();
        assert_eq!(client.exit_code(), 1);
    }
}

#[test]
fn new_unsaved_source_files_participate_without_filesystem_snapshots() {
    let project = Project::new();
    let path = project.root.join("src/new_helper.qi");
    let document_uri = uri(&path);
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification("textDocument/didOpen", json!({"textDocument": {"uri": document_uri, "version": 1, "text": "fun helper() -> Int {\n    return missing\n}\n"}}));
    let diagnostics = client.diagnostics(&document_uri, 1);
    assert_eq!(diagnostics[0]["code"], "QI4101");
    assert!(!path.exists());
    client.shutdown();
}

fn token_position(text: &str, context: &str, token: &str, end: bool) -> Value {
    let byte = text.find(context).unwrap()
        + context.find(token).unwrap()
        + if end { token.len() } else { 0 };
    let prefix = &text[..byte];
    json!({
        "line": prefix.bytes().filter(|byte| *byte == b'\n').count(),
        "character": prefix.rsplit('\n').next().unwrap().encode_utf16().count(),
    })
}

fn definition_at(
    client: &mut Client,
    document_uri: &str,
    text: &str,
    context: &str,
    token: &str,
) -> Value {
    client.request(
        "textDocument/definition",
        json!({
            "textDocument": {"uri": document_uri},
            "position": token_position(text, context, token, false),
        }),
    )["result"]
        .clone()
}

fn expected_definition(document_uri: &str, text: &str, context: &str, token: &str) -> Value {
    json!([{"uri": document_uri, "range": {
        "start": token_position(text, context, token, false),
        "end": token_position(text, context, token, true),
    }}])
}

#[test]
fn local_parameter_match_and_field_queries_use_unsaved_semantics_and_utf16_positions() {
    let project = Project::new();
    let path = project.root.join("src/main.qi");
    let document_uri = uri(&path);
    let disk = fs::read(&path).unwrap();
    let source = r#"struct Left { value: Int }
struct Right { value: String }
enum Choice { Found(Int)
Empty }
fun inspect(parameter: Int) -> Int { return parameter }
fun main() {
    let left = Left(value: 3)
    let right = Right(value: "x")
    println("😀中文")
    println(left.value)
    println("😀" + right.value)
    if true { let local = 1
        println(local)
    } else { let local = 2
        println(local + 1)
    }
    for index in 0..2 { println(index) }
    match Choice::Found(2) {
        Choice::Found(payload) => { println(payload) }
        Choice::Empty => { println(0) }
    }
    println(inspect(4))
}
"#;
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": document_uri, "languageId": "qi", "version": 1, "text": source,
        }}),
    );
    assert!(client
        .diagnostics(&document_uri, 1)
        .as_array()
        .unwrap()
        .is_empty());
    for (occurrence, declaration, token) in [
        ("return parameter", "inspect(parameter:", "parameter"),
        ("left.value)", "Left { value:", "value"),
        ("right.value)", "Right { value:", "value"),
        ("println(local)", "let local = 1", "local"),
        ("println(local + 1)", "let local = 2", "local"),
        ("println(index)", "for index in", "index"),
        ("println(payload)", "Found(payload)", "payload"),
    ] {
        assert_eq!(
            definition_at(&mut client, &document_uri, &source, occurrence, token),
            expected_definition(&document_uri, &source, declaration, token),
            "{occurrence}"
        );
    }
    assert_eq!(fs::read(path).unwrap(), disk);
    client.shutdown();
}

#[test]
fn field_definition_uses_dependency_physical_uri_and_latest_unsaved_declaration() {
    let project = Project::new();
    fs::write(
        project.root.join("qi.toml"),
        "[project]\nname = \"lsp_fixture\"\n[dependencies]\nmodel = { path = \"library\" }\n",
    )
    .unwrap();
    fs::create_dir_all(project.root.join("library/src")).unwrap();
    fs::write(
        project.root.join("library/qi.toml"),
        "[project]\nname = \"models\"\n",
    )
    .unwrap();
    let dependency_path = project.root.join("library/src/lib.qi");
    let dependency =
        "module model\nstruct Item { value: Int }\nfun missing() -> Int { return 9 }\n";
    fs::write(&dependency_path, dependency).unwrap();
    let dependency_uri = uri(&dependency_path);
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = "import model as model\nfun main() {\nlet item = model.Item(value: 3)\nprintln(item.value)\n}\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": document_uri, "languageId": "qi", "version": 1, "text": source,
        }}),
    );
    let diagnostics = client.diagnostics(&document_uri, 1);
    assert!(diagnostics.as_array().unwrap().is_empty(), "{diagnostics}");
    assert_eq!(
        definition_at(&mut client, &document_uri, source, "item.value)", "value"),
        expected_definition(&dependency_uri, dependency, "Item { value:", "value")
    );
    let moved = "module model\n// 😀 unsaved declaration\n\nstruct Item { value: Int }\nfun missing() -> Int { return 9 }\n";
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": dependency_uri, "languageId": "qi", "version": 2, "text": moved,
        }}),
    );
    assert!(client
        .diagnostics(&dependency_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        definition_at(&mut client, &document_uri, source, "item.value)", "value"),
        expected_definition(&dependency_uri, moved, "Item { value:", "value")
    );
    assert_eq!(fs::read_to_string(dependency_path).unwrap(), dependency);
    let shadowed = "import model as model\nstruct Item { value: Int }\nfun missing() -> Int { return 5 }\nfun main() {\nlet model = Item(value: 1)\nprintln(model.missing)\nprintln(model . missing)\n}\n";
    client.notification(
        "textDocument/didChange",
        json!({"textDocument": {
        "uri": document_uri, "version": 2}, "contentChanges": [{"text": shadowed}]}),
    );
    assert_eq!(client.diagnostics(&document_uri, 2)[0]["code"], "QI4101");
    assert_eq!(
        definition_at(
            &mut client,
            &document_uri,
            shadowed,
            "model.missing)",
            "model"
        ),
        expected_definition(&document_uri, shadowed, "let model =", "model")
    );
    assert_eq!(
        definition_at(
            &mut client,
            &document_uri,
            shadowed,
            "model.missing)",
            "missing"
        ),
        json!([])
    );
    assert_eq!(
        definition_at(
            &mut client,
            &document_uri,
            shadowed,
            "model . missing)",
            "missing"
        ),
        json!([])
    );
    client.shutdown();
}

#[test]
fn changed_and_incomplete_documents_drop_previous_local_definition_ranges() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let original = "fun main() { let value = 1\nprintln(value)\n}\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": document_uri, "languageId": "qi", "version": 1, "text": original,
        }}),
    );
    assert!(client
        .diagnostics(&document_uri, 1)
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        definition_at(
            &mut client,
            &document_uri,
            original,
            "println(value)",
            "value"
        ),
        expected_definition(&document_uri, original, "let value =", "value")
    );
    let moved = "fun main() {\n// 😀\nlet value = 2\nprintln(value)\n}\n";
    client.notification(
        "textDocument/didChange",
        json!({"textDocument": {
        "uri": document_uri, "version": 2}, "contentChanges": [{"text": moved}]}),
    );
    assert!(client
        .diagnostics(&document_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        definition_at(&mut client, &document_uri, moved, "println(value)", "value"),
        expected_definition(&document_uri, moved, "let value =", "value")
    );
    let incomplete = "fun main() {\n// 😀\nlet value =\nprintln(value)\n}\n";
    client.notification(
        "textDocument/didChange",
        json!({"textDocument": {
        "uri": document_uri, "version": 3}, "contentChanges": [{"text": incomplete}]}),
    );
    assert!(!client
        .diagnostics(&document_uri, 3)
        .as_array()
        .unwrap()
        .is_empty());
    assert_eq!(
        definition_at(
            &mut client,
            &document_uri,
            incomplete,
            "println(value)",
            "value"
        ),
        json!([])
    );
    client.shutdown();
}

fn large_source(functions: usize) -> String {
    let mut source = String::new();
    for index in 0..functions {
        source.push_str(&format!(
            "fun helper_{index}(value: Int) -> Int {{ return value + {index} }}\n"
        ));
    }
    source.push_str("fun main() {\nlet current = 7\nprintln(current)\n}\n");
    source
}

fn analysis_active(client: &mut Client, generation: u64) -> (Value, Duration) {
    let deadline = Instant::now();
    let mut longest = Duration::ZERO;
    loop {
        let started = Instant::now();
        let status = client.request("qi/analysisStatus", json!({}))["result"].clone();
        longest = longest.max(started.elapsed());
        assert!(
            longest < Duration::from_secs(2),
            "protocol heartbeat stalled: {longest:?}"
        );
        if status["activeGeneration"] == generation {
            return (status, longest);
        }
        assert_ne!(
            status["analyzedGeneration"], generation,
            "large fixture completed before its active analysis could be observed"
        );
        assert!(
            deadline.elapsed() < Duration::from_secs(10),
            "analysis never became active: {status}"
        );
    }
}

fn write_async_evidence(name: &str, report: Value) {
    if let Some(directory) = std::env::var_os("QI_ASYNC_LSP_EVIDENCE_DIR") {
        let directory = PathBuf::from(directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(
            directory.join(format!("{name}.json")),
            serde_json::to_vec_pretty(&report).unwrap(),
        )
        .unwrap();
    }
}

fn refactoring_params(document_uri: &str, text: &str, context: &str, token: &str) -> Value {
    json!({"textDocument": {"uri": document_uri}, "position": token_position(text, context, token, false)})
}

fn references_at(client: &mut Client, params: Value, include_declaration: bool) -> Value {
    let mut params = params;
    params["context"] = json!({"includeDeclaration": include_declaration});
    let response = client.request("textDocument/references", params);
    assert!(response.get("error").is_none(), "{response}");
    response["result"].clone()
}

fn rename_at(client: &mut Client, params: Value, name: &str) -> Value {
    let mut params = params;
    params["newName"] = json!(name);
    client.request("textDocument/rename", params)
}

fn edit_byte(text: &str, position: &Value) -> usize {
    let line = position["line"].as_u64().unwrap() as usize;
    let character = position["character"].as_u64().unwrap() as usize;
    let start: usize = text.split_inclusive('\n').take(line).map(str::len).sum();
    let mut units = 0;
    for (byte, value) in text[start..].char_indices() {
        if units == character {
            return start + byte;
        }
        units += value.len_utf16();
    }
    assert_eq!(units, character);
    text.len()
}

fn apply_workspace_edit(
    result: &Value,
    sources: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut edited = sources.clone();
    for document in result["documentChanges"].as_array().unwrap() {
        let uri = document["textDocument"]["uri"].as_str().unwrap();
        let before = &sources[uri];
        let mut replacements: Vec<_> = document["edits"]
            .as_array()
            .unwrap()
            .iter()
            .map(|edit| {
                (
                    edit_byte(before, &edit["range"]["start"]),
                    edit_byte(before, &edit["range"]["end"]),
                    edit["newText"].as_str().unwrap(),
                )
            })
            .collect();
        replacements.sort_by_key(|edit| edit.0);
        for (start, end, text) in replacements.into_iter().rev() {
            edited.get_mut(uri).unwrap().replace_range(start..end, text);
        }
    }
    edited
}

#[test]
fn references_and_rename_use_all_unsaved_files_versions_and_exact_utf16_ranges() {
    let project = Project::new();
    let main_path = project.root.join("src/main.qi");
    let model_path = project.root.join("src/model.qi");
    let disk_model = "module model\nfun compute(value: Int) -> Int { return value }\n";
    fs::write(&model_path, disk_model).unwrap();
    let main_uri = uri(&main_path);
    let model_uri = uri(&model_path);
    let main = "module app\nimport model as lib\nfun main() {\nprintln(\"😀\" + int_to_string(lib.compute(3)))\nlet action = lib.compute\nprintln(action(4))\n}\n";
    let model = "module model\n\nfun compute(value: Int) -> Int { return value + 2 }\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    for (document_uri, source, version) in [(&main_uri, main, 3), (&model_uri, model, 7)] {
        client.notification(
            "textDocument/didOpen",
            json!({"textDocument": {"uri": document_uri, "version": version, "text": source}}),
        );
    }
    assert_eq!(client.diagnostics(&main_uri, 3), json!([]));
    let params = refactoring_params(&main_uri, main, "lib.compute(3)", "compute");
    let references = references_at(&mut client, params.clone(), true);
    assert_eq!(references.as_array().unwrap().len(), 3);
    let actual: BTreeSet<_> = references
        .as_array()
        .unwrap()
        .iter()
        .map(Value::to_string)
        .collect();
    let expected: BTreeSet<_> = [
        expected_definition(&main_uri, main, "lib.compute(3)", "compute")[0].to_string(),
        expected_definition(&main_uri, main, "let action = lib.compute", "compute")[0].to_string(),
        expected_definition(&model_uri, model, "fun compute", "compute")[0].to_string(),
    ]
    .into_iter()
    .collect();
    assert_eq!(actual, expected);
    assert_eq!(
        references_at(&mut client, params.clone(), false)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let prepare = client.request("textDocument/prepareRename", params.clone());
    assert_eq!(prepare["result"]["placeholder"], "compute");
    assert_eq!(
        prepare["result"]["range"],
        expected_definition(&main_uri, main, "lib.compute(3)", "compute")[0]["range"]
    );
    let renamed = rename_at(&mut client, params, "calculate");
    assert!(renamed.get("error").is_none(), "{renamed}");
    let changes = renamed["result"]["documentChanges"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    for change in changes {
        assert_eq!(
            change["textDocument"]["version"],
            if change["textDocument"]["uri"] == main_uri {
                json!(3)
            } else {
                json!(7)
            }
        );
    }
    let edited = apply_workspace_edit(
        &renamed["result"],
        &BTreeMap::from([
            (main_uri.clone(), main.into()),
            (model_uri.clone(), model.into()),
        ]),
    );
    for (document_uri, version) in [(&model_uri, 8), (&main_uri, 4)] {
        client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": version}, "contentChanges": [{"text": edited[document_uri]}]}));
    }
    assert_eq!(client.diagnostics(&main_uri, 4), json!([]));
    let latest = refactoring_params(
        &main_uri,
        &edited[&main_uri],
        "lib.calculate(3)",
        "calculate",
    );
    assert_eq!(
        references_at(&mut client, latest, true)
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert_eq!(fs::read_to_string(model_path).unwrap(), disk_model);
    assert!(fs::read_to_string(main_path).unwrap().contains("disk"));
    client.shutdown();
}

#[test]
fn rename_keeps_nominal_fields_lexical_scopes_closures_patterns_and_templates_distinct() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = "struct Left { value: Int }\nstruct Right { value: String }\nstruct Box<T> { value: T }\nenum Choice { Some(Int)\nNone }\nfun identity<U>(value: U) -> U { return value }\nfun capture(base: Int) -> fun(Int) -> Int {\nlet adjustment = base\nreturn fun(amount: Int) { return adjustment + base + amount }\n}\nfun main() {\nlet left = Left(value: 3)\nlet right = Right(value: \"x\")\nlet box = Box<Int>(value: identity<Int>(3))\nprintln(left.value)\nprintln(\"😀\" + right.value)\nprintln(box.value)\nlet callback = capture(2)\nprintln(callback(3))\nif true { let item = 1\nprintln(item)\n} else { let item = 2\nprintln(item + 1)\n}\nfor index in 0..2 { println(index) }\nmatch Choice::Some(1) {\nChoice::Some(payload) => { println(payload) }\nChoice::None => { println(0) }\n}\n}\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert_eq!(client.diagnostics(&document_uri, 1), json!([]));
    for (context, token, replacement, expected_edits) in [
        ("left.value)", "value", "count", 3),
        ("right.value)", "value", "text", 3),
        ("return adjustment + base", "base", "seed", 3),
        ("+ amount }", "amount", "delta", 2),
        ("println(item)", "item", "first", 2),
        ("println(index)", "index", "step", 2),
        ("println(payload)", "payload", "found", 2),
        ("Choice::Some(1)", "Some", "Found", 3),
        ("Box<Int>", "Box", "Container", 2),
        ("value: T", "T", "Element", 2),
        ("value: U", "U", "ResultType", 3),
    ] {
        let params = refactoring_params(&document_uri, source, context, token);
        let refs = references_at(&mut client, params.clone(), true);
        assert_eq!(refs.as_array().unwrap().len(), expected_edits, "{context}");
        let response = rename_at(&mut client, params, replacement);
        assert!(response.get("error").is_none(), "{context}: {response}");
        assert_eq!(
            response["result"]["documentChanges"][0]["edits"]
                .as_array()
                .unwrap()
                .len(),
            expected_edits,
            "{context}"
        );
        let edited = apply_workspace_edit(
            &response["result"],
            &BTreeMap::from([(document_uri.clone(), source.into())]),
        );
        if context == "left.value)" {
            assert!(edited[&document_uri].contains("Right { value: String }"));
            assert!(edited[&document_uri].contains("right.value"));
        }
        if context == "println(item)" {
            assert!(edited[&document_uri].contains("let item = 2"));
        }
    }
    client.shutdown();
}

#[test]
fn explicit_and_implicit_import_aliases_rename_without_changing_module_paths() {
    let project = Project::new();
    for module in ["model", "tools"] {
        fs::write(
            project.root.join(format!("src/{module}.qi")),
            format!("module {module}\nfun value(input: Int) -> Int {{ return input }}\n"),
        )
        .unwrap();
    }
    fs::write(
        project.root.join("src/math.qi"),
        "module pkg.math\nfun value(input: Int) -> Int { return input }\n",
    )
    .unwrap();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = "module app\nimport model as lib\nimport tools\nimport pkg.math as pkg\nfun main() {\nprintln(lib.value(1))\nprintln(tools.value(2))\nprintln(pkg.value(3))\nprintln(pkg.math.value(4))\n}\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert_eq!(client.diagnostics(&document_uri, 1), json!([]));
    let explicit = refactoring_params(&document_uri, source, "lib.value(1)", "lib");
    let result = rename_at(&mut client, explicit.clone(), "worker");
    assert!(result.get("error").is_none(), "{result}");
    let sources = BTreeMap::from([(document_uri.clone(), source.into())]);
    let edited = apply_workspace_edit(&result["result"], &sources);
    assert!(edited[&document_uri].contains("import model as worker\n"));
    assert!(edited[&document_uri].contains("worker.value(1)"));
    assert_eq!(
        references_at(&mut client, explicit, true)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let alias = refactoring_params(&document_uri, source, "pkg.value(3)", "pkg");
    assert_eq!(
        references_at(&mut client, alias.clone(), true)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let renamed_alias = rename_at(&mut client, alias, "calculation");
    assert!(renamed_alias.get("error").is_none(), "{renamed_alias}");
    let full_path = apply_workspace_edit(&renamed_alias["result"], &sources);
    assert!(full_path[&document_uri].contains("calculation.value(3)"));
    assert!(full_path[&document_uri].contains("pkg.math.value(4)"));
    let implicit = refactoring_params(&document_uri, source, "tools.value(2)", "tools");
    assert_eq!(
        rename_at(&mut client, implicit.clone(), "lib")["error"]["code"],
        -32803
    );
    let result = rename_at(&mut client, implicit, "math");
    assert!(result.get("error").is_none(), "{result}");
    let edited = apply_workspace_edit(&result["result"], &sources);
    assert!(edited[&document_uri].contains("import tools as math\n"));
    assert!(edited[&document_uri].contains("math.value(2)"));
    assert!(result["result"]["documentChanges"][0]["edits"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |edit| edit["newText"] == " as math" && edit["range"]["start"] == edit["range"]["end"]
        ));
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"text": edited[&document_uri]}]}));
    assert_eq!(client.diagnostics(&document_uri, 2), json!([]));
    let latest = refactoring_params(
        &document_uri,
        &edited[&document_uri],
        "math.value(2)",
        "math",
    );
    assert_eq!(
        references_at(&mut client, latest, true)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    client.shutdown();
}

#[test]
fn rename_rejects_compiler_conflicts_and_successfully_typed_name_capture() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = "struct Item { first: Int\nsecond: Int }\nfun chosen() -> Int { return 1 }\nfun main() {\nlet original = chosen\nprintln(original())\nprintln(chosen())\nlet item = Item(first: 1, second: 2)\nprintln(item.first)\n}\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert_eq!(client.diagnostics(&document_uri, 1), json!([]));
    let binding = refactoring_params(&document_uri, source, "let original", "original");
    let capture = rename_at(&mut client, binding.clone(), "chosen");
    assert_eq!(capture["error"]["code"], -32803);
    assert!(
        capture["error"]["message"]
            .as_str()
            .unwrap()
            .contains("binding"),
        "{capture}"
    );
    let field = refactoring_params(&document_uri, source, "item.first", "first");
    assert_eq!(
        rename_at(&mut client, field, "second")["error"]["code"],
        -32803
    );
    for invalid in ["fun", "two names", "x.y", "", "😀"] {
        assert_eq!(
            rename_at(&mut client, binding.clone(), invalid)["error"]["code"],
            -32602
        );
    }
    assert_eq!(
        rename_at(&mut client, binding, "println")["error"]["code"],
        -32803
    );
    let builtin = refactoring_params(&document_uri, source, "println(original())", "println");
    assert!(client.request("textDocument/prepareRename", builtin)["result"].is_null());
    let unused = "struct Item { value: Int }\nfun read<T>(item: T) -> Int { return item.value }\nfun main() { let item = Item(value: 1)\nprintln(item.value) }\n";
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"text": unused}]}));
    assert_eq!(client.diagnostics(&document_uri, 2), json!([]));
    let field = refactoring_params(&document_uri, unused, "println(item.value)", "value");
    assert!(client.request("textDocument/prepareRename", field.clone())["result"].is_null());
    let mut refs = field.clone();
    refs["context"] = json!({"includeDeclaration": true});
    assert_eq!(
        client.request("textDocument/references", refs)["error"]["code"],
        -32803
    );
    assert_eq!(
        rename_at(&mut client, field, "count")["error"]["code"],
        -32803
    );
    let instantiated = "struct Item { value: Int }\nfun read<T>(item: T) -> Int { return item.value }\nfun main() { let item = Item(value: 1)\nprintln(read<Item>(item)) }\n";
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 3}, "contentChanges": [{"text": instantiated}]}));
    assert_eq!(client.diagnostics(&document_uri, 3), json!([]));
    let field = refactoring_params(&document_uri, instantiated, "Item(value: 1)", "value");
    assert_eq!(
        references_at(&mut client, field.clone(), true)
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert!(rename_at(&mut client, field, "count")
        .get("error")
        .is_none());
    client.shutdown();
}

#[test]
fn cached_dependency_references_are_readable_and_rename_cannot_modify_consumed_sources() {
    let project = Project::new();
    fs::write(
        project.root.join("qi.toml"),
        "[project]\nname = \"lsp_fixture\"\n[dependencies]\nmath = { path = \"library\" }\n",
    )
    .unwrap();
    fs::create_dir_all(project.root.join("library/src")).unwrap();
    fs::write(
        project.root.join("library/qi.toml"),
        "[project]\nname = \"math_library\"\n",
    )
    .unwrap();
    fs::write(
        project.root.join("library/src/lib.qi"),
        "module lib\nfun twice(value: Int) -> Int { return value * 2 }\n",
    )
    .unwrap();
    let locked = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["deps", "lock"])
        .current_dir(&project.root)
        .output()
        .unwrap();
    assert!(
        locked.status.success(),
        "{}",
        String::from_utf8_lossy(&locked.stderr)
    );
    let cache = fs::read_dir(project.root.join(".qi/packages"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
        .join("src/lib.qi");
    let before = fs::read(&cache).unwrap();
    let lock = fs::read(project.root.join("qi.lock")).unwrap();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = "import math.lib as math\nfun main() { println(math.twice(2)) }\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert_eq!(client.diagnostics(&document_uri, 1), json!([]));
    let params = refactoring_params(&document_uri, source, "math.twice(2)", "twice");
    let refs = references_at(&mut client, params.clone(), true);
    assert_eq!(refs.as_array().unwrap().len(), 2);
    assert!(refs
        .as_array()
        .unwrap()
        .iter()
        .any(|location| location["uri"] == uri(&cache)));
    assert!(client.request("textDocument/prepareRename", params.clone())["result"].is_null());
    assert_eq!(
        rename_at(&mut client, params, "double")["error"]["code"],
        -32803
    );
    // The caller's alias belongs to its own source and remains editable.
    let alias = refactoring_params(&document_uri, source, "math.twice(2)", "math");
    assert!(rename_at(&mut client, alias, "arithmetic")
        .get("error")
        .is_none());
    assert_eq!(fs::read(cache).unwrap(), before);
    assert_eq!(fs::read(project.root.join("qi.lock")).unwrap(), lock);
    client.shutdown();
}

#[test]
fn rename_rejects_closed_file_changes_and_incomplete_current_projects() {
    let project = Project::new();
    let model_path = project.root.join("src/model.qi");
    let unrelated_path = project.root.join("src/unrelated.qi");
    fs::write(
        &model_path,
        "module model\nfun value() -> Int { return 1 }\n",
    )
    .unwrap();
    fs::write(
        &unrelated_path,
        "module unrelated\nfun other() -> Int { return 1 }\n",
    )
    .unwrap();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = "import model\nfun main() { println(model.value()) }\n";
    let mut client = Client::new(&project);
    client.initialize(&project);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert_eq!(client.diagnostics(&document_uri, 1), json!([]));
    fs::write(
        &unrelated_path,
        "module unrelated\n\nfun other() -> Int { return 2 }\n",
    )
    .unwrap();
    let alias = refactoring_params(&document_uri, source, "model.value()", "model");
    assert_eq!(
        rename_at(&mut client, alias.clone(), "data")["error"]["code"],
        -32801
    );
    assert_eq!(
        references_at(&mut client, alias, true)
            .as_array()
            .unwrap()
            .len(),
        2
    );
    fs::write(
        &model_path,
        "module model\n\nfun value() -> Int { return 2 }\n",
    )
    .unwrap();
    let params = refactoring_params(&document_uri, source, "model.value()", "value");
    assert_eq!(
        rename_at(&mut client, params.clone(), "current")["error"]["code"],
        -32801
    );
    let latest = references_at(&mut client, params.clone(), true);
    assert!(latest
        .as_array()
        .unwrap()
        .iter()
        .any(|location| location["uri"] == uri(&model_path)
            && location["range"]["start"]["line"] == 2));
    // A source created outside the editor has no didOpen/didChange event. The
    // old source census must expire before returning a partial WorkspaceEdit.
    let extra_path = project.root.join("src/extra.qi");
    let extra = "module extra\nimport model\nfun extra() -> Int { return model.value() }\n";
    fs::write(&extra_path, extra).unwrap();
    assert_eq!(
        rename_at(&mut client, params.clone(), "current")["error"]["code"],
        -32801
    );
    let latest = references_at(&mut client, params.clone(), true);
    assert_eq!(latest.as_array().unwrap().len(), 3, "{latest}");
    assert!(
        latest.as_array().unwrap().iter().any(|location| {
            location["uri"] == uri(&extra_path)
                && location["range"]["start"]
                    == token_position(extra, "model.value()", "value", false)
        }),
        "{latest}"
    );
    let renamed = rename_at(&mut client, params.clone(), "current");
    assert!(renamed.get("error").is_none(), "{renamed}");
    let changes = renamed["result"]["documentChanges"].as_array().unwrap();
    assert_eq!(changes.len(), 3, "{renamed}");
    for (changed_uri, version) in [
        (document_uri.clone(), json!(1)),
        (uri(&model_path), Value::Null),
        (uri(&extra_path), Value::Null),
    ] {
        assert!(
            changes
                .iter()
                .any(|change| change["textDocument"]["uri"] == changed_uri
                    && change["textDocument"]["version"] == version),
            "{renamed}"
        );
    }
    let originals = BTreeMap::from([
        (document_uri.clone(), source.to_owned()),
        (uri(&model_path), fs::read_to_string(&model_path).unwrap()),
        (uri(&extra_path), extra.to_owned()),
    ]);
    let edited = apply_workspace_edit(&renamed["result"], &originals);
    assert_eq!(
        edited[&document_uri],
        "import model\nfun main() { println(model.current()) }\n"
    );
    assert_eq!(
        edited[&uri(&model_path)],
        "module model\n\nfun current() -> Int { return 2 }\n"
    );
    assert_eq!(
        edited[&uri(&extra_path)],
        "module extra\nimport model\nfun extra() -> Int { return model.current() }\n"
    );
    assert_eq!(fs::read_to_string(&extra_path).unwrap(), extra);

    // Reuse the complete package loader: a manifest can introduce a dependency,
    // and a new source in that dependency must also invalidate the snapshot.
    fs::create_dir_all(project.root.join("support/src")).unwrap();
    fs::write(
        project.root.join("support/qi.toml"),
        "[project]\nname = \"support\"\n",
    )
    .unwrap();
    fs::write(
        project.root.join("support/src/lib.qi"),
        "module lib\nfun helper() -> Int { return 1 }\n",
    )
    .unwrap();
    fs::write(
        project.root.join("qi.toml"),
        "[project]\nname = \"lsp_fixture\"\n[dependencies]\nsupport = { path = \"support\" }\n",
    )
    .unwrap();
    assert_eq!(
        rename_at(&mut client, params.clone(), "current")["error"]["code"],
        -32801
    );
    assert_eq!(
        references_at(&mut client, params.clone(), true)
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let dependency_extra = project.root.join("support/src/extra.qi");
    fs::write(
        &dependency_extra,
        "module extra\nfun added() -> Int { return 3 }\n",
    )
    .unwrap();
    let mut references = params.clone();
    references["context"] = json!({"includeDeclaration": true});
    assert_eq!(
        client.request("textDocument/references", references)["error"]["code"],
        -32801
    );
    assert_eq!(
        references_at(&mut client, params.clone(), true)
            .as_array()
            .unwrap()
            .len(),
        3
    );
    assert!(rename_at(&mut client, params, "current")
        .get("error")
        .is_none());
    let broken = "fun main() { let value = 1\nprintln(value + missing) }\n";
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"text": broken}]}));
    assert!(!client
        .diagnostics(&document_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    let params = refactoring_params(&document_uri, broken, "let value", "value");
    assert_eq!(
        rename_at(&mut client, params, "current")["error"]["code"],
        -32803
    );
    client.shutdown();
}

fn refactoring_active(client: &mut Client) -> (Value, Duration) {
    let deadline = Instant::now();
    let mut longest = Duration::ZERO;
    loop {
        let started = Instant::now();
        let status = client.request("qi/analysisStatus", json!({}))["result"].clone();
        longest = longest.max(started.elapsed());
        assert!(
            longest < Duration::from_secs(2),
            "rename heartbeat stalled: {longest:?}"
        );
        if status["activeQuery"].as_u64().unwrap() != 0 {
            return (status, longest);
        }
        assert!(
            deadline.elapsed() < Duration::from_secs(10),
            "rename never became active: {status}"
        );
    }
}

#[test]
fn large_project_rename_is_background_cancellable_versioned_and_shutdown_safe() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = large_source(50_000);
    let mut client = Client::new(&project);
    client.stage("initialize large rename project");
    client.initialize(&project);
    client.stage("initial 50000-function analysis diagnostics");
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {"uri": document_uri, "version": 1, "text": source}}),
    );
    assert_eq!(client.diagnostics(&document_uri, 1), json!([]));
    client.stage("first rename active heartbeat");
    let mut params = refactoring_params(&document_uri, &source, "let current", "current");
    params["newName"] = json!("renamed");
    let cancelled = client.begin_request("textDocument/rename", params.clone());
    let (active, mut longest) = refactoring_active(&mut client);
    client.stage("cancel active rename response");
    client.notification("$/cancelRequest", json!({"id": cancelled}));
    assert_eq!(client.response_for(cancelled)["error"]["code"], -32800);
    client.stage("second rename active heartbeat");
    let stale = client.begin_request("textDocument/rename", params.clone());
    let (_, elapsed) = refactoring_active(&mut client);
    longest = longest.max(elapsed);
    client.stage("invalidate active rename response");
    client.notification("textDocument/didChange", json!({"textDocument": {"uri": document_uri, "version": 2}, "contentChanges": [{"text": source}]}));
    assert_eq!(client.response_for(stale)["error"]["code"], -32801);
    client.stage("version 2 50000-function analysis diagnostics");
    assert_eq!(client.diagnostics(&document_uri, 2), json!([]));
    client.stage("shutdown rename active heartbeat");
    let shutdown_query = client.begin_request("textDocument/rename", params);
    let (_, elapsed) = refactoring_active(&mut client);
    longest = longest.max(elapsed);
    client.stage("shutdown response and cancelled rename");
    let started = Instant::now();
    assert!(client.request("shutdown", Value::Null)["result"].is_null());
    assert_eq!(client.response_for(shutdown_query)["error"]["code"], -32800);
    client.stage("exit after active rename shutdown");
    client.notification("exit", Value::Null);
    assert_eq!(client.exit_code(), 0);
    write_async_evidence(
        "rename-431",
        json!({"functions": 50_000, "source_bytes": source.len(), "active_status": active, "max_heartbeat_ms": longest.as_secs_f64() * 1000.0, "shutdown_ms": started.elapsed().as_secs_f64() * 1000.0, "cancelled_code": -32800, "stale_code": -32801, "exit_code": 0}),
    );
}

#[test]
fn background_analysis_serves_heartbeats_and_only_latest_definitions_and_diagnostics() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let mut client = Client::new(&project);
    client.initialize(&project);
    let original = large_source(50_000);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": document_uri, "version": 1, "text": original,
        }}),
    );
    let (active, heartbeat) = analysis_active(&mut client, 1);
    let query = json!({"textDocument": {"uri": document_uri},
        "position": token_position(&original, "println(current)", "current", false)});
    let cancelled = client.begin_request("textDocument/definition", query.clone());
    assert_eq!(
        client.request("qi/analysisStatus", json!({}))["result"]["pendingQueries"],
        1
    );
    client.notification("$/cancelRequest", json!({"id": cancelled}));
    assert_eq!(client.response_for(cancelled)["error"]["code"], -32800);

    let superseded = client.begin_request("textDocument/definition", query);
    let latest = large_source(5_000);
    client.notification(
        "textDocument/didChange",
        json!({"textDocument": {
        "uri": document_uri, "version": 2}, "contentChanges": [{"text": latest}]}),
    );
    let barrier = client.request("qi/analysisStatus", json!({}));
    assert_eq!(barrier["result"]["generation"], 2);
    let after_barrier = client.history.borrow().len();
    assert_eq!(client.response_for(superseded)["error"]["code"], -32801);
    let latest_definition = definition_at(
        &mut client,
        &document_uri,
        &latest,
        "println(current)",
        "current",
    );
    assert_eq!(
        latest_definition,
        expected_definition(&document_uri, &latest, "let current =", "current")
    );
    assert!(client
        .diagnostics(&document_uri, 2)
        .as_array()
        .unwrap()
        .is_empty());
    assert!(client.history.borrow()[after_barrier..]
        .iter()
        .all(
            |message| message["method"] != "textDocument/publishDiagnostics"
                || message["params"]["version"] != 1
        ));
    // Stale didOpen and didChange messages cannot replace an accepted version.
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": document_uri, "version": 1, "text": "invalid stale text",
        }}),
    );
    client.notification(
        "textDocument/didChange",
        json!({"textDocument": {
        "uri": document_uri, "version": 1}, "contentChanges": [{"text": "invalid stale text"}]}),
    );
    let status = client.request("qi/analysisStatus", json!({}));
    assert_eq!(status["result"]["generation"], 2);
    assert_eq!(status["result"]["analyzedGeneration"], 2);
    assert_eq!(
        definition_at(
            &mut client,
            &document_uri,
            &latest,
            "println(current)",
            "current"
        ),
        latest_definition
    );
    client.shutdown();
    write_async_evidence(
        "latest-version",
        json!({"status": "passed", "original_functions": 50000,
        "original_bytes": original.len(), "latest_functions": 5000, "latest_bytes": latest.len(),
        "active_status": active, "heartbeat_max_ms": heartbeat.as_secs_f64() * 1000.0,
        "latest_status": status["result"], "latest_definition": latest_definition,
        "cancelled_request_code": -32800, "superseded_request_code": -32801,
        "stale_diagnostics_after_latest_generation": 0}),
    );
}

#[test]
fn background_query_queue_is_bounded_and_shutdown_exits_with_stdin_open() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let mut client = Client::new(&project);
    client.initialize(&project);
    let source = large_source(50_000);
    client.notification(
        "textDocument/didOpen",
        json!({"textDocument": {
            "uri": document_uri, "version": 1, "text": source,
        }}),
    );
    let (active, heartbeat) = analysis_active(&mut client, 1);
    let params = json!({"textDocument": {"uri": document_uri},
        "position": {"line": 0, "character": 5}});
    let waiting: Vec<_> = (0..64)
        .map(|_| client.begin_request("textDocument/definition", params.clone()))
        .collect();
    let overflow = client.begin_request("textDocument/definition", params.clone());
    let full = client.request("qi/analysisStatus", json!({}));
    assert_eq!(full["result"]["pendingQueries"], 64);
    assert_eq!(full["result"]["maxPendingQueries"], 64);
    assert_eq!(full["result"]["maxPendingQueryBytes"], 1_048_576);
    assert_eq!(client.response_for(overflow)["error"]["code"], -32803);
    client.notification("$/cancelRequest", json!({"id": waiting[0]}));
    assert_eq!(client.response_for(waiting[0])["error"]["code"], -32800);
    let mut oversized_params = params;
    oversized_params["padding"] = Value::String("x".repeat(1_048_576));
    assert_eq!(
        client.request("textDocument/definition", oversized_params)["error"]["code"],
        -32803
    );
    let before_shutdown = client.request("qi/analysisStatus", json!({}));
    assert_eq!(before_shutdown["result"]["pendingQueries"], 63);
    let started = Instant::now();
    client.shutdown();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "shutdown waited for analysis/stdin: {elapsed:?}"
    );
    for id in &waiting[1..] {
        assert_eq!(client.response_for(*id)["error"]["code"], -32800);
    }
    write_async_evidence(
        "queue-shutdown",
        json!({"status": "passed", "active_status": active,
        "heartbeat_max_ms": heartbeat.as_secs_f64() * 1000.0, "full_queue_status": full["result"],
        "count_limit_error": -32803, "byte_limit_error": -32803, "shutdown_cancelled_requests": 63,
        "shutdown_exit_code": 0, "shutdown_ms": elapsed.as_secs_f64() * 1000.0,
        "stdin_open_until_exit": true}),
    );
}

#[test]
fn eof_and_fatal_frames_exit_during_background_analysis() {
    let project = Project::new();
    let document_uri = uri(&project.root.join("src/main.qi"));
    let source = large_source(50_000);
    let mut reports = Vec::new();
    for fatal_header in [false, true] {
        let mut client = Client::new(&project);
        client.initialize(&project);
        client.notification(
            "textDocument/didOpen",
            json!({"textDocument": {
                "uri": document_uri, "version": 1, "text": source,
            }}),
        );
        let (active, _) = analysis_active(&mut client, 1);
        let started = Instant::now();
        if fatal_header {
            client
                .stdin
                .as_mut()
                .unwrap()
                .write_all(b"Content-Length: 1\r\nContent-Length: 1\r\n\r\n")
                .unwrap();
            client.stdin.as_mut().unwrap().flush().unwrap();
        } else {
            drop(client.stdin.take());
        }
        assert_eq!(client.exit_code(), 1);
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "exit waited for background analysis: {elapsed:?}"
        );
        reports.push(
            json!({"fatal_header": fatal_header, "active_status": active,
            "exit_code": 1, "elapsed_ms": elapsed.as_secs_f64() * 1000.0}),
        );
    }
    write_async_evidence("eof-fatal", json!({"status": "passed", "cases": reports}));
}
