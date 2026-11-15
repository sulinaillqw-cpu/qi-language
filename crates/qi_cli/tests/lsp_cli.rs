//! JSON-RPC acceptance using a real qi lsp subprocess and unsaved source text.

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
    stdin: ChildStdin,
    messages: Receiver<Value>,
    next_id: i64,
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
            stdin,
            messages,
            next_id: 0,
        }
    }
    fn raw(&mut self, body: &[u8]) {
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
        self.stdin.write_all(body).unwrap();
        self.stdin.flush().unwrap();
    }
    fn send(&mut self, value: Value) {
        self.raw(&serde_json::to_vec(&value).unwrap());
    }
    fn notification(&mut self, method: &str, params: Value) {
        self.send(json!({"jsonrpc": "2.0", "method": method, "params": params}));
    }
    fn next(&self) -> Value {
        self.messages
            .recv_timeout(Duration::from_secs(10))
            .expect("timely framed language server response")
    }
    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let response = self.next();
            if response["id"] == id {
                return response;
            }
        }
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
        loop {
            let message = self.next();
            if message["method"] == "textDocument/publishDiagnostics"
                && message["params"]["uri"] == expected_uri
                && message["params"]["version"] == version
            {
                return message["params"]["diagnostics"].clone();
            }
        }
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
        client.stdin.write_all(header.as_bytes()).unwrap();
        if header == "X-Header: " {
            client.stdin.write_all(&vec![b'x'; 8192]).unwrap();
        }
        client.stdin.flush().unwrap();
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
