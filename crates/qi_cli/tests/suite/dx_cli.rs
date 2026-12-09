//! End-to-end DX tests: single-file CLI (`check`, `run`, `eval`, `fmt`)
//! and standalone-file LSP (`qi_std` completion + `textDocument/formatting`).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

static NEXT_TMP: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);
impl TempDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "qi-dx-{label}-{}-{}",
            std::process::id(),
            NEXT_TMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

fn file_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let text = text.strip_prefix("//?/").unwrap_or(&text);
    let mut encoded = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b':' | b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    format!(
        "file://{}{}",
        if encoded.starts_with('/') { "" } else { "/" },
        encoded
    )
}

fn send_lsp(stdin: &mut impl Write, msg: &Value) {
    let body = msg.to_string();
    write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    stdin.flush().unwrap();
}

fn read_lsp(reader: &mut impl BufRead) -> Value {
    let mut len: usize = 0;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "unexpected EOF from qi lsp");
        if line == "\r\n" {
            break;
        }
        if let Some(v) = line.strip_prefix("Content-Length:") {
            len = v.trim().parse().unwrap();
        }
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).unwrap();
    serde_json::from_slice(&buf).unwrap()
}

#[test]
fn single_file_check_run_eval_and_fmt_work_without_qi_toml() {
    let tmp = TempDir::new("single");
    let script = tmp.0.join("hello.qi");
    fs::write(
        &script,
        r#"import qi_std.text as text
import qi_std.net as net

fun main() {
let tags = ["sql", "ssrf"]
let counts = Map { "sql": 2, "ssrf": 3 }
let total = map_get(counts, tags[0], 0)
total += map_get(counts, tags[1], 0)
assert(net.is_blocked_egress_host("0x7f000001"))
println(text.to_upper_ascii(tags[0]) + "=" + int_to_string(total))
}
"#,
    )
    .unwrap();

    // 1. `qi check <file.qi>` and `--json`
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["check", "hello.qi"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(String::from_utf8_lossy(&out.stdout).contains("check ok"));

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["check", "hello.qi", "--json"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let chk_json: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(chk_json["ok"], true);

    // 2. `qi run <file.qi>`, `--bounded`, and `--bounded --metrics`
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "hello.qi", "--bounded"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "SQL=5");

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "hello.qi", "--bounded", "--metrics"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let metrics: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(metrics["outcome"], "ok");
    assert_eq!(metrics["stdout"].as_str().unwrap().trim(), "SQL=5");
    assert!(metrics["usage"]["instructions"].as_u64().unwrap() > 0);

    // 3. `qi fmt <file.qi> --check` fails before formatting, then passes after `qi fmt <file.qi>`
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["fmt", "hello.qi", "--check"])
        .output()
        .unwrap();
    assert!(!out.status.success());

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["fmt", "hello.qi"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["fmt", "hello.qi", "--check"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    // 4. `qi eval` expression and stdlib one-liners
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["eval", "10 + 32"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "42");

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["eval", "[10, 20, 30][2]"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "30");

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["eval", "import qi_std.text as t\nprintln(t.to_upper_ascii(\"qi\"))"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "QI");

    // 5. v0.5 syntax: for-in list, `%`, raw strings, f-strings, checked `% 0` & `i64::MIN % -1`, `qi fmt`
    let v05_file = tmp.0.join("v05.qi");
    fs::write(
        &v05_file,
        "fun main() {\nlet sum = 0\nfor x in [10, 20, 30] {\nif x % 20 == 0 { continue }\nsum += x\n}\nlet rx = r\"\\d+\"\nprintln(f\"sum={sum}, rx={rx}\")\n}\n",
    )
    .unwrap();
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["fmt", "v05.qi"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "v05.qi"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "sum=40, rx=\\d+");

    // Checked remainder runtime faults (division by zero & i64::MIN % -1 overflow)
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["eval", "7 % 0"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["eval", "(-9223372036854775807 - 1) % -1"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));

    // 6. Auto-attached qi_std.json + qi_std.list higher-order functions in standalone eval
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args([
            "eval",
            "import qi_std.json as j\nimport qi_std.list as l\nmatch j.parse(r#\"{\"xs\":[3,1,2]}\"#) { j.JsonParseResult::Ok(d) => { let s = l.sort_int([j.path_int_or(d, \"xs.0\", 0), j.path_int_or(d, \"xs.1\", 0), j.path_int_or(d, \"xs.2\", 0)])\nprintln(f\"{s[0]},{s[1]},{s[2]}\") } j.JsonParseResult::Err(e) => { println(e) } }",
        ])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1,2,3");
}

#[test]
fn lsp_supports_standalone_files_embedded_qi_std_completion_and_formatting() {
    let tmp = TempDir::new("lsp-standalone");
    let canonical_dir = fs::canonicalize(&tmp.0).unwrap();
    let doc_path = canonical_dir.join("policy.qi");
    let source = "import qi_std.net as net\n\nfun main() {\nlet ok = !net.is_blocked_egress_host(\"api.stripe.com\")\nassert(ok)\n}\n";
    fs::write(&doc_path, source).unwrap();
    let doc_uri = file_uri(&doc_path);

    let mut child = Command::new(qi_bin())
        .arg("lsp")
        .current_dir(&canonical_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());

    // 1. Initialize without any qi.toml in workspace
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": file_uri(&canonical_dir) }
        }),
    );
    let init_resp = read_lsp(&mut stdout);
    assert_eq!(
        init_resp["result"]["capabilities"]["documentFormattingProvider"],
        true
    );
    send_lsp(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
    );

    // 2. Open standalone `.qi` file importing `qi_std.net`
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "method": "textDocument/didOpen",
            "params": {
                "textDocument": {
                    "uri": doc_uri,
                    "languageId": "qi",
                    "version": 1,
                    "text": source
                }
            }
        }),
    );
    // Receive publishDiagnostics -> must be empty (0 errors)!
    let diag_msg = read_lsp(&mut stdout);
    assert_eq!(diag_msg["method"], "textDocument/publishDiagnostics");
    assert_eq!(
        diag_msg["params"]["diagnostics"].as_array().unwrap().len(),
        0,
        "unexpected diagnostics for standalone qi_std file: {diag_msg}"
    );

    // 3. Request completion on `net.` (line 3, col 14 right after `net.`)
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/completion",
            "params": {
                "textDocument": { "uri": doc_uri },
                "position": { "line": 3, "character": 14 }
            }
        }),
    );
    let comp_resp = read_lsp(&mut stdout);
    let labels: Vec<&str> = comp_resp["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|it| it["label"].as_str())
        .collect();
    assert!(
        labels.contains(&"parse_url") && labels.contains(&"is_blocked_egress_host"),
        "expected embedded qi_std.net symbols in completion, got: {labels:?}"
    );

    // 4. Request `textDocument/formatting`
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/formatting",
            "params": {
                "textDocument": { "uri": doc_uri },
                "options": { "tabSize": 4, "insertSpaces": true }
            }
        }),
    );
    let fmt_resp = read_lsp(&mut stdout);
    let edits = fmt_resp["result"].as_array().unwrap();
    assert_eq!(edits.len(), 1);
    let new_text = edits[0]["newText"].as_str().unwrap();
    assert!(
        new_text.contains("    let ok = !net.is_blocked_egress_host"),
        "expected indented body, got:\n{new_text}"
    );

    // Clean shutdown
    send_lsp(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 4, "method": "shutdown", "params": null}),
    );
    let _ = read_lsp(&mut stdout);
    send_lsp(&mut stdin, &json!({"jsonrpc": "2.0", "method": "exit"}));
    assert!(child.wait().unwrap().success());
}
