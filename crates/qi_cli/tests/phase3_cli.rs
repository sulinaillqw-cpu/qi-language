//! End-to-end Phase 3 DX tests:
//! 1. Per-function instruction hotspot profiler (`qi run [FILE.qi] --profile [--json] [--max-instructions N]`)
//! 2. Enhanced test runner (`qi test [--filter <substr>] [--metrics] [--json]`)
//! 3. Interactive terminal REPL (`qi repl`: persistent state, multi-line, `qi_std`, `:load`, `:show`, `:reset`, bounded loop recovery)
//! 4. `///` doc-comment extraction in LSP Hover & Completion (user symbols + embedded `qi_std`)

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
            "qi-p3-{label}-{}-{}",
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

fn read_lsp_response(reader: &mut impl BufRead, id: i64) -> Value {
    loop {
        let msg = read_lsp(reader);
        if msg.get("id").and_then(Value::as_i64) == Some(id) {
            return msg;
        }
    }
}

#[test]
fn profiler_reports_hotspots_in_text_and_json_and_on_budget_fault() {
    let tmp = TempDir::new("profile");
    let script = tmp.0.join("hot.qi");
    fs::write(
        &script,
        r#"fun heavy_loop(n: Int) -> Int {
    let acc = 0
    for i in 0..n {
        acc += (i * 3) % 7
    }
    return acc
}

fun helper(x: Int) -> Int {
    return x + 1
}

fun main() {
    let a = heavy_loop(80)
    let b = helper(a)
    println(f"res={b}")
}
"#,
    )
    .unwrap();

    // 1. Human-readable profile table
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "hot.qi", "--profile"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("res="), "stdout missing program output: {stdout}");
    assert!(stdout.contains("=== Qi Instruction Profile ==="), "{stdout}");
    assert!(stdout.contains("heavy_loop"), "{stdout}");
    assert!(stdout.contains("main"), "{stdout}");

    // 2. JSON profile with exact call counts & sorted hotspots
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "hot.qi", "--profile", "--json"])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prof: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(prof["profile_format_version"], 1);
    assert_eq!(prof["outcome"], "ok");
    let total = prof["total_instructions"].as_u64().unwrap();
    assert!(total > 500);
    let funcs = prof["functions"].as_array().unwrap();
    assert!(funcs.len() >= 3);
    // `heavy_loop` (or its internal remainder helper) must be hotter than `helper`.
    let heavy_self = funcs
        .iter()
        .find(|f| f["name"] == "heavy_loop")
        .unwrap()["self_instructions"]
        .as_u64()
        .unwrap();
    let helper_self = funcs
        .iter()
        .find(|f| f["name"] == "helper")
        .unwrap()["self_instructions"]
        .as_u64()
        .unwrap();
    assert!(heavy_self > helper_self, "heavy={heavy_self}, helper={helper_self}");
    let sum_self: u64 = funcs
        .iter()
        .map(|f| f["self_instructions"].as_u64().unwrap())
        .sum();
    assert_eq!(sum_self, total);
    // `main` inclusive instructions must equal total instructions.
    let main_incl = funcs
        .iter()
        .find(|f| f["name"] == "main")
        .unwrap()["inclusive_instructions"]
        .as_u64()
        .unwrap();
    assert_eq!(main_incl, total);

    // 3. Budget fault still emits partial JSON hotspot profile with exit code 1
    let out = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "hot.qi", "--profile", "--json", "--max-instructions", "200"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let fault_prof: Value = serde_json::from_slice(&out.stderr).unwrap();
    assert_eq!(fault_prof["outcome"], "runtime_error");
    assert!(fault_prof["error"].as_str().unwrap().contains("LYI5021"));
    assert!(!fault_prof["functions"].as_array().unwrap().is_empty());

    // 4. Invalid flag combinations exit 2 with QI0001
    let bad = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["run", "hot.qi", "--json"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&bad.stderr).contains("QI0001"));
}

#[test]
fn test_runner_supports_filter_metrics_and_json_while_preserving_default_output() {
    let tmp = TempDir::new("testrunner");
    fs::create_dir_all(tmp.0.join("src")).unwrap();
    fs::create_dir_all(tmp.0.join("tests")).unwrap();
    fs::write(tmp.0.join("qi.toml"), "[project]\nname = \"runner_demo\"\n").unwrap();
    fs::write(
        tmp.0.join("src/main.qi"),
        "fun add(a: Int, b: Int) -> Int { return a + b }\nfun main() {}\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("tests/alpha.qi"),
        "fun main() { assert(add(2, 3) == 5) }\n",
    )
    .unwrap();
    fs::write(
        tmp.0.join("tests/beta.qi"),
        "fun main() { assert(add(10, 20) == 30) }\n",
    )
    .unwrap();

    // 1. Default `qi test` output unchanged
    let def = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .arg("test")
        .output()
        .unwrap();
    assert!(def.status.success());
    let def_out = String::from_utf8_lossy(&def.stdout);
    assert!(def_out.contains("PASS tests/alpha.qi"));
    assert!(def_out.contains("PASS tests/beta.qi"));
    assert!(def_out.contains("Qi tests: 2 passed, 0 failed"));

    // 2. `--filter alpha --metrics`
    let filt = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["test", "--filter", "alpha", "--metrics"])
        .output()
        .unwrap();
    assert!(filt.status.success());
    let filt_out = String::from_utf8_lossy(&filt.stdout);
    assert!(filt_out.contains("PASS tests/alpha.qi ("));
    assert!(filt_out.contains("instr"));
    assert!(!filt_out.contains("tests/beta.qi"));
    assert!(filt_out.contains("Qi tests: 1 passed, 0 failed"));

    // 3. `--filter=beta --json`
    let js = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["test", "--filter=beta", "--json"])
        .output()
        .unwrap();
    assert!(js.status.success());
    let parsed: Value = serde_json::from_slice(&js.stdout).unwrap();
    assert_eq!(parsed["test_format_version"], 1);
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["filter"], "beta");
    assert_eq!(parsed["passed"], 1);
    assert_eq!(parsed["failed"], 0);
    assert!(parsed["total_instructions"].as_u64().unwrap() > 0);
    assert_eq!(parsed["tests"].as_array().unwrap().len(), 1);
    assert_eq!(parsed["tests"][0]["path"], "tests/beta.qi");

    // 4. Unknown option exits 2
    let bad = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .args(["test", "--nope"])
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn repl_persists_state_handles_multiline_qi_std_load_and_recovers_from_infinite_loop() {
    let tmp = TempDir::new("repl");
    let lib_file = tmp.0.join("helpers.qi");
    fs::write(
        &lib_file,
        "fun triple(n: Int) -> Int {\n    return n * 3\n}\n",
    )
    .unwrap();

    let mut child = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .arg("repl")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    {
        let stdin = child.stdin.as_mut().unwrap();
        let script = format!(
            concat!(
                "import qi_std.json as json\n",
                "import qi_std.list as list\n",
                "struct Pair {{\n",
                "    x: Int\n",
                "    y: Int\n",
                "}}\n",
                "fun double(n: Int) -> Int {{\n",
                "    return n * 2\n",
                "}}\n",
                "let a = 10\n",
                "a += 5\n",
                "double(a)\n",
                "Pair(x: 1, y: a)\n",
                "list.sort_int([5, 1, 4, 2])\n",
                "let raw = r#\"{{\"n\":42}}\"#\n",
                "let parsed = json.parse(raw)\n",
                "match parsed {{\n",
                "    json.JsonParseResult::Ok(d) => {{\n",
                "        let v = json.path_int_or(d, \"n\", 0)\n",
                "        println(f\"json={{v}}\")\n",
                "    }}\n",
                "    json.JsonParseResult::Err(e) => {{ println(e) }}\n",
                "}}\n",
                ":limit 5000\n",
                "while true {{}}\n",
                "a + 1\n",
                ":load {}\n",
                "triple(7)\n",
                ":show\n",
                ":reset\n",
                "1 + 2\n",
                ":quit\n",
            ),
            lib_file.display()
        );
        stdin.write_all(script.as_bytes()).unwrap();
    }

    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(out.contains("=> 30"), "expected double(15) => 30:\n{out}");
    assert!(
        out.contains("=> Pair { x: 1, y: 15 }"),
        "expected structured Pair output:\n{out}"
    );
    assert!(
        out.contains("=> [1, 2, 4, 5]"),
        "expected sorted list output:\n{out}"
    );
    assert!(
        out.contains("json=42"),
        "expected qi_std.json output:\n{out}"
    );
    assert!(
        out.contains("LYI5021"),
        "expected bounded infinite loop diagnostic:\n{out}"
    );
    assert!(
        out.contains("=> 16"),
        "expected session state `a` to survive infinite loop fault:\n{out}"
    );
    assert!(
        out.contains("=> 21"),
        "expected :load helper `triple(7)` => 21:\n{out}"
    );
    assert!(
        out.contains("=== Qi REPL Session"),
        "expected :show header:\n{out}"
    );
    assert!(
        out.contains("session cleared"),
        "expected :reset confirmation:\n{out}"
    );
    assert!(
        out.contains("=> 3"),
        "expected post-reset expression evaluation:\n{out}"
    );
}

#[test]
fn lsp_hover_and_completion_surface_doc_comments_for_user_and_qi_std_symbols() {
    let tmp = TempDir::new("lspdocs");
    let script_path = tmp.0.join("doc_demo.qi");
    let source = concat!(
        "import qi_std.json as json\n",
        "import qi_std.list as list\n",
        "\n",
        "/// Computes a risk score for a tenant.\n",
        "/// Returns an integer between 0 and 100.\n",
        "fun risk_score(base: Int) -> Int {\n",
        "    return base * 2\n",
        "}\n",
        "\n",
        "fun plain_helper(x: Int) -> Int {\n",
        "    return x + 1\n",
        "}\n",
        "\n",
        "fun main() {\n",
        "    let r = risk_score(10)\n",
        "    let p = plain_helper(r)\n",
        "    let j = json.parse(\"{}\")\n",
        "    let s = list.sort_int([3, 1, 2])\n",
        "    println(p)\n",
        "}\n",
    );
    fs::write(&script_path, source).unwrap();
    let doc_uri = file_uri(&script_path);

    let mut child = Command::new(qi_bin())
        .current_dir(&tmp.0)
        .arg("lsp")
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
            "params": {"rootUri": file_uri(&tmp.0), "capabilities": {}}
        }),
    );
    let _ = read_lsp_response(&mut reader, 1);
    send_lsp(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "initialized", "params": {}}),
    );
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

    // 1. Hover on documented user function `risk_score` (line 14: `    let r = risk_score(10)`)
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": doc_uri}, "position": {"line": 14, "character": 15}}
        }),
    );
    let hover_user = read_lsp_response(&mut reader, 2);
    assert_eq!(hover_user["result"]["contents"]["kind"], "markdown");
    let hover_val = hover_user["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover_val.contains("```qi\nfun risk_score(base: Int) -> Int\n```"), "{hover_val}");
    assert!(hover_val.contains("Computes a risk score for a tenant."), "{hover_val}");
    assert!(hover_val.contains("Returns an integer between 0 and 100."), "{hover_val}");

    // 2. Hover on undocumented user function `plain_helper` keeps backward-compatible plaintext
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": doc_uri}, "position": {"line": 15, "character": 15}}
        }),
    );
    let hover_plain = read_lsp_response(&mut reader, 3);
    assert_eq!(hover_plain["result"]["contents"]["kind"], "plaintext");
    assert!(hover_plain["result"]["contents"]["value"]
        .as_str()
        .unwrap()
        .contains("fun plain_helper(x: Int) -> Int"));

    // 3. Hover on embedded `qi_std.json.parse` (line 16: `    let j = json.parse("{}")`)
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "textDocument/hover",
            "params": {"textDocument": {"uri": doc_uri}, "position": {"line": 16, "character": 18}}
        }),
    );
    let hover_json = read_lsp_response(&mut reader, 4);
    assert_eq!(hover_json["result"]["contents"]["kind"], "markdown");
    let hover_json_val = hover_json["result"]["contents"]["value"].as_str().unwrap();
    assert!(hover_json_val.contains("RFC 8259"), "{hover_json_val}");

    // 4. Completion on `list.` exposes `sort_int` with markdown documentation
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "textDocument/completion",
            "params": {"textDocument": {"uri": doc_uri}, "position": {"line": 17, "character": 18}}
        }),
    );
    let comp = read_lsp_response(&mut reader, 5);
    let sort_item = comp["result"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == "sort_int")
        .expect("expected sort_int completion item");
    assert!(
        sort_item["documentation"]["value"]
            .as_str()
            .unwrap()
            .contains("bottom-up merge sort"),
        "unexpected sort_int completion item: {sort_item}"
    );

    send_lsp(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "id": 6, "method": "shutdown", "params": null}),
    );
    let _ = read_lsp_response(&mut reader, 6);
    send_lsp(
        &mut stdin,
        &json!({"jsonrpc": "2.0", "method": "exit", "params": null}),
    );
    assert!(child.wait().unwrap().success());
}
