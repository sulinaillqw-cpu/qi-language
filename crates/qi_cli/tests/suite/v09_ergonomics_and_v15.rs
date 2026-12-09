use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn qi_bin() -> String {
    env!("CARGO_BIN_EXE_qi").to_owned()
}

#[test]
fn generic_option_result_try_operator_and_bare_unit_return_work_end_to_end() {
    let dir = std::env::temp_dir().join(format!("qi_v09_ergonomics_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("ergonomics.qi");

    let src = r#"import qi_std.jwt as jwt
import qi_std.json as json

fun parse_and_double(s: String) -> Result<Int, String> {
    let n = int_from_string(s)?
    if n < 0 {
        return Result::Err("negative")
    }
    return Result::Ok(n * 2)
}

fun find_positive(x: Int) -> Option<Int> {
    if x <= 0 {
        return Option::None
    }
    return Option::Some(x)
}

fun add_positive(a: Int, b: Int) -> Option<Int> {
    let x = find_positive(a)?
    let y = find_positive(b)?
    return Option::Some(x + y)
}

fun verify_role(token: String, secret: String, now: Int) -> Result<String, String> {
    // Cross-enum `?`: JwtResult -> JsonParseResult -> Result<String, String>
    let tok = jwt.verify_hs256(token, secret, now, 30)?
    let doc = json.parse(tok.payload_json)?
    return Result::Ok(json.path_string_or(doc, "role", "guest"))
}

fun early_unit(stop: Bool) {
    if stop {
        println("stopped-early")
        return
    }
    println("not-stopped")
}

fun main() {
    early_unit(true)
    early_unit(false)

    match parse_and_double("21") {
        Result::Ok(v) => { assert(v == 42) }
        Result::Err(_) => { assert(false) }
    }
    match parse_and_double("bad") {
        Result::Ok(_) => { assert(false) }
        Result::Err(msg) => { assert(!string_is_empty(msg)) }
    }
    match parse_and_double("-5") {
        Result::Ok(_) => { assert(false) }
        Result::Err(msg) => { assert(msg == "negative") }
    }
    match add_positive(10, 32) {
        Option::Some(v) => { assert(v == 42) }
        Option::None => { assert(false) }
    }
    match add_positive(10, 0) {
        Option::Some(_) => { assert(false) }
        Option::None => { assert(true) }
    }

    let tok = jwt.sign_hs256("{\"sub\":\"u1\",\"role\":\"admin\",\"exp\":2000000000}", "sec")
    match verify_role(tok, "sec", 1900000000) {
        Result::Ok(role) => { assert(role == "admin") }
        Result::Err(err) => {
            println(err)
            assert(false)
        }
    }
    match verify_role("bad.token.here", "sec", 1900000000) {
        Result::Ok(_) => { assert(false) }
        Result::Err(err) => { assert(!string_is_empty(err)) }
    }
    println("V09_ERGONOMICS_AND_V15_OK")
}
"#;
    fs::write(&path, src).unwrap();

    let out = Command::new(qi_bin())
        .args(["run", path.to_str().unwrap(), "--bounded"])
        .output()
        .expect("run v09 ergonomics");
    assert!(
        out.status.success(),
        "run failed!\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("stopped-early"));
    assert!(stdout.contains("not-stopped"));
    assert!(stdout.contains("V09_ERGONOMICS_AND_V15_OK"));

    // Verify upgraded formatter normalizes spacing cleanly and is idempotent!
    let messy = dir.join("messy.qi");
    fs::write(
        &messy,
        "fun add(a:Int,b:Int)->Int{\nlet x=a+b*2\nreturn x+-1\n}\nfun main(){\nlet xs=List<Int>()\nprintln(add(1,2))\n}\n",
    )
    .unwrap();
    let fmt_out = Command::new(qi_bin())
        .args(["fmt", messy.to_str().unwrap()])
        .output()
        .expect("run qi fmt");
    assert!(
        fmt_out.status.success(),
        "fmt failed: {}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );
    let formatted = fs::read_to_string(&messy).unwrap();
    assert!(formatted.contains("fun add(a: Int, b: Int) -> Int {"), "got:\n{formatted}");
    assert!(formatted.contains("    let x = a + b * 2"), "got:\n{formatted}");
    assert!(formatted.contains("    return x + -1"), "got:\n{formatted}");
    assert!(formatted.contains("    let xs = List<Int>()"), "got:\n{formatted}");
    let fmt_check = Command::new(qi_bin())
        .args(["fmt", messy.to_str().unwrap(), "--check"])
        .output()
        .expect("run qi fmt --check");
    assert!(fmt_check.status.success());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lsp_semantic_tokens_full_returns_valid_encoded_tokens() {
    let dir = std::env::temp_dir().join(format!("qi_v09_lsp_semtok_{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let file_path = dir.join("demo.qi");
    let text = "// comment\nfun add(a: Int, b: Int) -> Int {\n    return a + b\n}\nfun main() {\n    println(add(1, 2))\n}\n";
    fs::write(&file_path, text).unwrap();
    let uri = format!(
        "file:///{}",
        file_path.to_string_lossy().replace('\\', "/")
    );

    let mut child = Command::new(qi_bin())
        .arg("lsp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn qi lsp");

    let send_msg = |stdin: &mut std::process::ChildStdin, val: &Value| {
        let body = val.to_string();
        write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
        stdin.flush().unwrap();
    };

    {
        let stdin = child.stdin.as_mut().unwrap();
        send_msg(
            stdin,
            &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"rootUri":null,"capabilities":{}}}),
        );
        send_msg(
            stdin,
            &json!({"jsonrpc":"2.0","method":"initialized","params":{}}),
        );
        send_msg(
            stdin,
            &json!({"jsonrpc":"2.0","method":"textDocument/didOpen","params":{"textDocument":{"uri":uri,"languageId":"qi","version":1,"text":text}}}),
        );
        send_msg(
            stdin,
            &json!({"jsonrpc":"2.0","id":2,"method":"textDocument/semanticTokens/full","params":{"textDocument":{"uri":uri}}}),
        );
        send_msg(
            stdin,
            &json!({"jsonrpc":"2.0","id":3,"method":"shutdown","params":null}),
        );
        send_msg(
            stdin,
            &json!({"jsonrpc":"2.0","method":"exit","params":null}),
        );
    }

    let out = child.wait_with_output().expect("wait lsp");
    let raw = String::from_utf8_lossy(&out.stdout);
    assert!(
        raw.contains("semanticTokensProvider"),
        "missing semanticTokensProvider capability: {raw}"
    );
    // Find response with `"id":2`
    let has_data = raw.contains("\"id\":2") && raw.contains("\"data\":[");
    assert!(has_data, "expected semanticTokens/full data array, got: {raw}");

    let _ = fs::remove_dir_all(&dir);
}
