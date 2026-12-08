//! Qi v0.7 end-to-end DX tests:
//! 1. LSP struct field dot-completion (local ctor, param, chained field, fn return)
//! 2. LSP `textDocument/codeAction` Quick Fixes for `did you mean` diagnostics
//! 3. Standalone `qi_std.codec` / `qi_std.hash` auto-attachment + LSP hover docstrings
//! 4. End-to-end runtime execution of scalar `match`, `match` expressions, struct update,
//!    and `qi_std.hash` HMAC-SHA256 via `qi run` and `qi test --max-instructions`.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = fs::canonicalize(std::env::temp_dir()).unwrap();
        let path = base.join(format!(
            "qi-v07-{tag}-{}-{}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    format!(
        "file://{}{}",
        if text.starts_with('/') { "" } else { "/" },
        text
    )
}

fn send_lsp(stdin: &mut impl Write, message: &Value) {
    let body = serde_json::to_vec(message).unwrap();
    write!(stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
    stdin.write_all(&body).unwrap();
    stdin.flush().unwrap();
}

fn read_lsp(reader: &mut impl BufRead) -> Value {
    let mut length = None;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "unexpected EOF from qi lsp");
        if line == "\r\n" {
            break;
        }
        if let Some(rest) = line.strip_prefix("Content-Length:") {
            length = Some(rest.trim().parse::<usize>().unwrap());
        }
    }
    let len = length.expect("missing Content-Length");
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).unwrap();
    serde_json::from_slice(&buf).unwrap()
}

fn wait_response(reader: &mut impl BufRead, id: i64) -> (Value, Vec<Value>) {
    let mut notifications = Vec::new();
    loop {
        let msg = read_lsp(reader);
        if msg.get("id").and_then(Value::as_i64) == Some(id) {
            return (msg, notifications);
        }
        notifications.push(msg);
    }
}

fn wait_diagnostics(reader: &mut impl BufRead, target_uri: &str) -> Vec<Value> {
    loop {
        let msg = read_lsp(reader);
        if msg.get("method").and_then(Value::as_str) == Some("textDocument/publishDiagnostics")
            && msg["params"]["uri"].as_str() == Some(target_uri)
        {
            return msg["params"]["diagnostics"]
                .as_array()
                .cloned()
                .unwrap_or_default();
        }
    }
}

#[test]
fn lsp_struct_field_completion_code_action_quickfix_and_crypto_docs() {
    let dir = TempDir::new("lsp");
    let file_path = dir.path.join("policy.qi");
    let uri = file_uri(&file_path);

    let initial_src = concat!(
        "import qi_std.hash as hash\n",
        "import qi_std.codec as codec\n",
        "\n",
        "struct User {\n",
        "    email: String\n",
        "    role: String\n",
        "}\n",
        "\n",
        "struct Request {\n",
        "    user: User\n",
        "    path: String\n",
        "}\n",
        "\n",
        "fun make_req() -> Request {\n",
        "    let u = User(email: \"a@b.c\", role: \"admin\")\n",
        "    return Request(user: u, path: \"/v1\")\n",
        "}\n",
        "\n",
        "fun check(req: Request) -> String {\n",
        "    let sig = hash.hmac_sha256(\"k\", req.user.email)\n",
        "    return codec.base64url_encode(sig)\n",
        "}\n",
        "\n",
        "fun main() {\n",
        "    let r = make_req()\n",
        "    println(check(r))\n",
        "}\n",
    );
    fs::write(&file_path, initial_src).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_qi"))
        .arg("lsp")
        .current_dir(&dir.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    // 1. Initialize & check `codeActionProvider` capability
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": file_uri(&dir.path), "capabilities": {} }
        }),
    );
    let (init_resp, _) = wait_response(&mut reader, 1);
    assert_eq!(init_resp["result"]["capabilities"]["codeActionProvider"], true);
    send_lsp(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    );

    // 2. Open valid document, wait for clean diagnostics
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "qi",
                    "version": 1,
                    "text": initial_src,
                }
            }
        }),
    );
    let diags = wait_diagnostics(&mut reader, &uri);
    assert!(diags.is_empty(), "expected clean diagnostics, got {diags:?}");

    // 3. Hover on `hash.hmac_sha256` -> markdown docstring from embedded `qi_std.hash`
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 19, "character": 20 }
            }
        }),
    );
    let (hover_resp, _) = wait_response(&mut reader, 2);
    let hover_val = hover_resp["result"]["contents"]["value"].as_str().unwrap_or("");
    assert!(
        hover_val.contains("HMAC-SHA256"),
        "expected qi_std.hash docstring in hover, got: {hover_val}"
    );

    // 4. Struct field completion on `req.user.` (chained param -> field) and `r.` (fn return)
    let dot_src = initial_src
        .replace(
            "    let sig = hash.hmac_sha256(\"k\", req.user.email)\n",
            "    let sig = req.user.\n",
        )
        .replace("    println(check(r))\n", "    let p = r.\n");
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{ "text": dot_src }]
            }
        }),
    );
    let _ = wait_diagnostics(&mut reader, &uri);

    // Chained `req.user.` on line 19, col 23
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 19, "character": 23 }
            }
        }),
    );
    let (comp_user, _) = wait_response(&mut reader, 3);
    let user_labels: Vec<&str> = comp_user["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        user_labels.contains(&"email") && user_labels.contains(&"role"),
        "expected User fields [email, role], got {user_labels:?}"
    );

    // Function return `let r = make_req()` -> `r.` on line 25, col 14
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 25, "character": 14 }
            }
        }),
    );
    let (comp_req, _) = wait_response(&mut reader, 4);
    let req_labels: Vec<&str> = comp_req["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        req_labels.contains(&"user") && req_labels.contains(&"path"),
        "expected Request fields [user, path], got {req_labels:?}"
    );

    // 5. Typo `req.user.emial` -> diagnostic with `did you mean \`email\`?` -> Quick Fix codeAction
    let typo_src = initial_src.replace("req.user.email", "req.user.emial");
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 3 },
                "contentChanges": [{ "text": typo_src }]
            }
        }),
    );
    let typo_diags = wait_diagnostics(&mut reader, &uri);
    assert!(
        typo_diags
            .iter()
            .any(|d| d["message"].as_str().unwrap_or("").contains("did you mean `email`?")),
        "expected did-you-mean diagnostic, got {typo_diags:?}"
    );

    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": uri },
                "range": typo_diags[0]["range"],
                "context": { "diagnostics": typo_diags }
            }
        }),
    );
    let (action_resp, _) = wait_response(&mut reader, 5);
    let actions = action_resp["result"].as_array().unwrap();
    assert_eq!(actions.len(), 1, "expected 1 quickfix action, got {actions:?}");
    assert_eq!(actions[0]["title"], "Replace with `email`");
    assert_eq!(actions[0]["kind"], "quickfix");
    assert_eq!(actions[0]["isPreferred"], true);
    let edits = actions[0]["edit"]["changes"][&uri].as_array().unwrap();
    assert_eq!(edits[0]["newText"], "email");

    // Clean shutdown
    send_lsp(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null }),
    );
    let _ = wait_response(&mut reader, 6);
    send_lsp(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    );
    assert!(child.wait().unwrap().success());
}

#[test]
fn standalone_qi_run_with_embedded_codec_hash_json_builder_and_v07_syntax() {
    let dir = TempDir::new("standalone");
    let script = dir.path.join("webhook.qi");
    fs::write(
        &script,
        r#"
import qi_std.codec as codec
import qi_std.hash as hash
import qi_std.json as json

struct Verdict {
    status: String
    reason: String
    score: Int
}

fun main() {
    let base = Verdict(status: "pending", reason: "init", score: 0)
    let mac = hash.hmac_sha256("Jefe", "what do ya want for nothing?")
    let ok = hash.constant_time_eq(
        mac,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    )
    let status = match ok {
        true => "verified"
        false => "rejected"
    }
    let final_v = Verdict(status: status, score: match status { "verified" => 100, _ => 0 }, ..base)
    let out = json.json_object([
        json.field("status", json.json_string(final_v.status)),
        json.field("score", json.json_int(final_v.score)),
        json.field("b64", json.json_string(codec.base64url_encode("Qi鳍")))
    ])
    println(out)
}
"#,
    )
    .unwrap();

    let output = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["run", script.to_str().unwrap(), "--profile", "--max-instructions", "1000000"])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "expected standalone qi run to succeed:\nstdout={stdout}\nstderr={stderr}"
    );
    assert!(
        stdout.contains(r#"{"status":"verified","score":100,"b64":"UWnps40"}"#),
        "unexpected JSON output:\n{stdout}"
    );
}

#[test]
fn lsp_semantic_foreach_match_completion_priv_hiding_inlay_hints_and_auto_import() {
    let dir = TempDir::new("lsp-sem");
    let file_path = dir.path.join("app.qi");
    let uri = file_uri(&file_path);

    let src = concat!(
        "import qi_std.hash as hash\n",
        "import qi_std.jwt as jwt\n",
        "\n",
        "struct Member {\n",
        "    email: String\n",
        "    tier: Int\n",
        "}\n",
        "\n",
        "fun inspect(members: List<Member>, raw_jwt: String) -> String {\n",
        "    let digest = hash.sha256(raw_jwt)\n",
        "    for m in members {\n",
        "        println(m.email)\n",
        "    }\n",
        "    match jwt.decode_unverified(raw_jwt) {\n",
        "        jwt.JwtResult::Ok(tok) => {\n",
        "            return tok.sub + digest\n",
        "        }\n",
        "        jwt.JwtResult::Err(err) => {\n",
        "            return err\n",
        "        }\n",
        "    }\n",
        "}\n",
        "\n",
        "fun main() {\n",
        "    println(inspect([Member(email: \"a@b.c\", tier: 1)], \"a.b.c\"))\n",
        "}\n",
    );
    fs::write(&file_path, src).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_qi"))
        .arg("lsp")
        .current_dir(&dir.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());

    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": file_uri(&dir.path), "capabilities": {} }
        }),
    );
    let (init_resp, _) = wait_response(&mut reader, 1);
    assert_eq!(init_resp["result"]["capabilities"]["inlayHintProvider"], true);
    send_lsp(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
    );

    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": uri,
                    "languageId": "qi",
                    "version": 1,
                    "text": src,
                }
            }
        }),
    );
    let diags = wait_diagnostics(&mut reader, &uri);
    assert!(diags.is_empty(), "expected clean diagnostics, got {diags:?}");

    // 1. Inlay hints on `let digest`, `for m in members`, and `jwt.JwtResult::Ok(tok)`
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": { "uri": uri },
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 25, "character": 0 }
                }
            }
        }),
    );
    let (hint_resp, _) = wait_response(&mut reader, 2);
    let hint_labels: Vec<&str> = hint_resp["result"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h["label"].as_str())
        .collect();
    assert!(
        hint_labels.contains(&": String")
            && hint_labels.contains(&": Member")
            && hint_labels.contains(&": JwtToken"),
        "expected semantic inlay hints [: String, : Member, : JwtToken], got {hint_labels:?}"
    );

    // 2. Now type incomplete dots: `hash.`, `m.` (foreach var), `tok.` (match payload on imported struct)
    let dot_src = src
        .replace("    let digest = hash.sha256(raw_jwt)\n", "    let digest = hash.\n")
        .replace("        println(m.email)\n", "        println(m.)\n")
        .replace("            return tok.sub + digest\n", "            return tok.\n");
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 2 },
                "contentChanges": [{ "text": dot_src }]
            }
        }),
    );
    let _ = wait_diagnostics(&mut reader, &uri);

    // 2a. `hash.` must expose public APIs and HIDE `priv fun` helpers (`xor4_table`, `sha256_k`, etc.)
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 9, "character": 22 }
            }
        }),
    );
    let (hash_comp, _) = wait_response(&mut reader, 3);
    let hash_labels: Vec<&str> = hash_comp["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        hash_labels.contains(&"sha256") && hash_labels.contains(&"hmac_sha256"),
        "expected public hash functions, got {hash_labels:?}"
    );
    assert!(
        !hash_labels.contains(&"xor4_table")
            && !hash_labels.contains(&"sha256_k")
            && !hash_labels.contains(&"ch32"),
        "private helpers must be hidden from hash. completion, got {hash_labels:?}"
    );

    // 2b. `for m in members { println(m.) }` -> semantic Member fields [email, tier]
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 11, "character": 18 }
            }
        }),
    );
    let (foreach_comp, _) = wait_response(&mut reader, 4);
    let foreach_labels: Vec<&str> = foreach_comp["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        foreach_labels.contains(&"email") && foreach_labels.contains(&"tier"),
        "expected Member fields for `for m in members`, got {foreach_labels:?}"
    );

    // 2c. `jwt.JwtResult::Ok(tok) => { return tok. }` -> semantic imported JwtToken fields
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": uri },
                "position": { "line": 15, "character": 23 }
            }
        }),
    );
    let (tok_comp, _) = wait_response(&mut reader, 5);
    let tok_labels: Vec<&str> = tok_comp["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|item| item["label"].as_str())
        .collect();
    assert!(
        tok_labels.contains(&"alg")
            && tok_labels.contains(&"sub")
            && tok_labels.contains(&"exp")
            && tok_labels.contains(&"payload_json"),
        "expected JwtToken fields for match payload `tok.`, got {tok_labels:?}"
    );

    // 3. Auto-import Quick Fix when `hash.sha256` is used without `import qi_std.hash`
    let missing_import_src = "fun main() {\n    println(hash.sha256(\"hi\"))\n}\n";
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didChange",
            "params": {
                "textDocument": { "uri": uri, "version": 3 },
                "contentChanges": [{ "text": missing_import_src }]
            }
        }),
    );
    let missing_diags = wait_diagnostics(&mut reader, &uri);
    assert!(!missing_diags.is_empty(), "expected missing import diagnostic");

    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "textDocument/codeAction",
            "params": {
                "textDocument": { "uri": uri },
                "range": missing_diags[0]["range"],
                "context": { "diagnostics": missing_diags }
            }
        }),
    );
    let (auto_imp, _) = wait_response(&mut reader, 6);
    let actions = auto_imp["result"].as_array().unwrap();
    assert!(
        actions
            .iter()
            .any(|a| a["title"] == "Add `import qi_std.hash as hash`"),
        "expected auto-import Quick Fix, got {actions:?}"
    );

    send_lsp(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "id": 7, "method": "shutdown", "params": null }),
    );
    let _ = wait_response(&mut reader, 7);
    send_lsp(
        &mut stdin,
        &json!({ "jsonrpc": "2.0", "method": "exit", "params": null }),
    );
    assert!(child.wait().unwrap().success());
}
