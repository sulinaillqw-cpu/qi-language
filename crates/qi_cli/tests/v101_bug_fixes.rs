//! End-to-end regression suite covering all v1.0.1 compiler, formatter,
//! AI-native/fix, MCP, coverage/trace, fuzz, and LSP bug fixes.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::{json, Value};

static SEQ: AtomicUsize = AtomicUsize::new(0);

fn qi_bin() -> String {
    env!("CARGO_BIN_EXE_qi").to_owned()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "qi_v101_{}_{}_{}",
            tag,
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn run_qi_source(tag: &str, source: &str) -> (bool, String, String) {
    let dir = TempDir::new(tag);
    let file = dir.path.join("main.qi");
    fs::write(&file, source).unwrap();
    let out = Command::new(qi_bin())
        .args(["run", file.to_str().unwrap()])
        .output()
        .expect("run qi");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn check_qi_source(tag: &str, source: &str) -> (bool, String, String) {
    let dir = TempDir::new(tag);
    let file = dir.path.join("main.qi");
    fs::write(&file, source).unwrap();
    let out = Command::new(qi_bin())
        .args(["check", file.to_str().unwrap()])
        .output()
        .expect("check qi");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn v101_compiler_control_flow_value_blocks_and_guards() {
    // Value-returning if/match with early return, `?`, bare return, break, outer mutation,
    // sibling Option/Result inference, and trailing operators on `return if` / `return match`.
    let src = r#"
enum Token {
    Num(Int)
    Bad
}

fun early_ret_if(flag: Bool) -> Int {
    let x = if flag {
        return 10
    } else {
        5
    }
    return x + 1
}

fun early_ret_match(t: Token) -> Int {
    let v = match t {
        Token::Num(n) => n * 2
        Token::Bad => {
            return -1
        }
    }
    return v + 1
}

fun bare_return_in_if(flag: Bool) -> Int {
    let out = 0
    if flag {
        let _x = if flag {
            return 42
        } else {
            1
        }
        out = 99
    }
    return out
}

fun bare_unit_return_in_if(flag: Bool) {
    let _x = if flag {
        return
    } else {
        1
    }
    assert(false)
}

fun try_inside_if_and_and(s: String, flag: Bool) -> Result<Int, String> {
    let x = if flag {
        int_from_string(s)? + 1
    } else {
        0
    }
    if flag && (int_from_string(s)? > 10) {
        return Result::Ok(x + 100)
    }
    return Result::Ok(x)
}

fun try_result_int_and_short_circuit(s: String, flag: Bool) -> ResultInt {
    if flag && (int_from_string(s)? > 10) {
        return int_from_string("121")
    }
    return int_from_string("0")
}

fun break_and_outer_mut_in_if() -> Int {
    let sum = 0
    let i = 0
    while i < 5 {
        let step = if i == 3 {
            break
        } else {
            sum = sum + 10
            i + 1
        }
        i = step
    }
    return sum
}

fun return_if_and_match_with_trailing_op(flag: Bool, n: Int) -> Int {
    if flag {
        return if n > 0 { n } else { 0 } + 10
    }
    return match n {
        1 => 5
        _ => 2
    } * 3
}

fun guard_with_try_scalar(n: Int, s: String) -> Result<Int, String> {
    match n {
        1 if int_from_string(s)? > 5 => {
            return Result::Ok(100)
        }
        _ => {
            return Result::Ok(0)
        }
    }
}

fun guard_with_try_enum(t: Token, s: String) -> Result<Int, String> {
    match t {
        Token::Num(v) if int_from_string(s)? == v => {
            return Result::Ok(v)
        }
        _ => {
            return Result::Ok(-1)
        }
    }
}

fun eval_order_left() -> Int {
    println("LEFT")
    return 1
}

fun eval_order_right(raw: String) -> Result<Int, String> {
    println("RIGHT")
    return Result::Ok(int_from_string(raw)?)
}

fun eval_order_side_effect(s: String) -> Result<Int, String> {
    let total = eval_order_left() + eval_order_right(s)?
    return Result::Ok(total)
}

fun for_end_recomputed(s: String) -> Result<Int, String> {
    let count = 0
    for i in 0..int_from_string(s)? {
        count = count + i
    }
    return Result::Ok(count)
}

fun generic_result_try(flag: Bool) -> Result<Int, String> {
    let base = if flag {
        Result<Int, String>::Ok(10)
    } else {
        Result<Int, String>::Err("nope")
    }
    let v = if flag {
        base? + 5
    } else {
        base?
    }
    return Result::Ok(v)
}

fun main() {
    assert(early_ret_if(true) == 10)
    assert(early_ret_if(false) == 6)
    assert(early_ret_match(Token::Num(4)) == 9)
    assert(early_ret_match(Token::Bad) == -1)
    assert(bare_return_in_if(true) == 42)
    bare_unit_return_in_if(true)
    assert(break_and_outer_mut_in_if() == 30)
    assert(return_if_and_match_with_trailing_op(true, 7) == 17)
    assert(return_if_and_match_with_trailing_op(false, 1) == 15)

    match try_inside_if_and_and("20", true) {
        Result::Ok(v) => { assert(v == 121) }
        Result::Err(_) => { assert(false) }
    }
    match try_inside_if_and_and("bad", false) {
        Result::Ok(v) => { assert(v == 0) }
        Result::Err(_) => { assert(false) }
    }
    match try_inside_if_and_and("bad", true) {
        Result::Ok(_) => { assert(false) }
        Result::Err(_) => {}
    }

    let ri1 = try_result_int_and_short_circuit("20", true)
    assert(result_is_ok_int(ri1) && result_unwrap_or_int(ri1, -1) == 121)
    let ri2 = try_result_int_and_short_circuit("bad", false)
    assert(result_is_ok_int(ri2) && result_unwrap_or_int(ri2, -1) == 0)
    let ri3 = try_result_int_and_short_circuit("bad", true)
    assert(!result_is_ok_int(ri3))

    // Non-matching arms must NOT evaluate guard `?`!
    match guard_with_try_scalar(2, "bad") {
        Result::Ok(v) => { assert(v == 0) }
        Result::Err(_) => { assert(false) }
    }
    match guard_with_try_scalar(1, "10") {
        Result::Ok(v) => { assert(v == 100) }
        Result::Err(_) => { assert(false) }
    }
    match guard_with_try_enum(Token::Bad, "bad") {
        Result::Ok(v) => { assert(v == -1) }
        Result::Err(_) => { assert(false) }
    }
    match guard_with_try_enum(Token::Num(7), "7") {
        Result::Ok(v) => { assert(v == 7) }
        Result::Err(_) => { assert(false) }
    }

    match eval_order_side_effect("bad") {
        Result::Ok(_) => { assert(false) }
        Result::Err(_) => {}
    }
    match for_end_recomputed("4") {
        Result::Ok(v) => { assert(v == 6) }
        Result::Err(_) => { assert(false) }
    }

    match generic_result_try(true) {
        Result::Ok(v) => { assert(v == 15) }
        Result::Err(_) => { assert(false) }
    }
    match generic_result_try(false) {
        Result::Ok(_) => { assert(false) }
        Result::Err(msg) => { assert(msg == "nope") }
    }
    println("CONTROL_FLOW_OK")
}
"#;
    let (ok, stdout, stderr) = run_qi_source("control_flow", src);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    let left_idx = stdout.find("LEFT").expect("LEFT printed");
    let right_idx = stdout.find("RIGHT").expect("RIGHT printed");
    assert!(
        left_idx < right_idx,
        "left-to-right eval order violated:\n{stdout}"
    );
    assert!(stdout.contains("CONTROL_FLOW_OK"));
}

#[test]
fn v101_compiler_generics_parser_and_rejections() {
    // Positive: nested Option, local Option::Some(42) inside -> Option<String>,
    // call/struct/list/assign/generic expected-type propagation, ambiguous `<`/`>` parser fixes,
    // `if let _ = E::A {}`.
    let good = r#"
struct Cfg {
    port: Option<Int>
}

enum E {
    A
    B
}

fun take_opt(x: Option<Int>) -> Int {
    match x {
        Option::Some(v) => { return v }
        Option::None => { return -1 }
    }
}

fun unwrap_or<T>(x: Option<T>, fallback: T) -> T {
    match x {
        Option::Some(v) => { return v }
        Option::None => { return fallback }
    }
}

fun take_nested(x: Option<Option<Int>>) -> Int {
    match x {
        Option::Some(inner) => {
            match inner {
                Option::Some(v) => { return v }
                Option::None => { return 0 }
            }
        }
        Option::None => { return -1 }
    }
}

fun nested_and_local_option() -> Option<String> {
    let local_int = Option::Some(42)
    let _n = take_opt(local_int)
    assert(take_nested(Option::Some(Option::None)) == 0)
    return Option::Some("ok")
}

fun take_two(a: Bool, b: Bool) -> Bool {
    return a && b
}

fun list_with_try(s: String) -> Result<Int, String> {
    let xs = [int_from_string(s)?]
    return Result::Ok(list_length(xs) * 10 + list_get(xs, 0))
}

fun main() {
    assert(take_opt(Option::None) == -1)
    let cfg = Cfg(port: Option::None)
    assert(take_opt(cfg.port) == -1)
    let items = [Option::Some(1), Option::None]
    assert(list_length(items) == 2)
    let slot = Option::Some(5)
    slot = Option::None
    assert(take_opt(slot) == -1)
    assert(unwrap_or(Option::None, 77) == 77)
    let _ = nested_and_local_option()

    let a = 1
    let b = 2
    let c = 10
    let d = 4
    assert(take_two(a < b, c > (d)))
    assert(take_two(a < b, c >
        d))
    let shift = take_two(a < b, c < (d << 3))
    assert(shift)

    if let _ = E::A {
        println("IF_LET_WILDCARD_OK")
    }
    match list_with_try("9") {
        Result::Ok(v) => { assert(v == 19) }
        Result::Err(_) => { assert(false) }
    }
    println("GENERICS_PARSER_OK")
}
"#;
    let (ok, stdout, stderr) = run_qi_source("generics_good", good);
    assert!(ok, "stderr:\n{stderr}\nstdout:\n{stdout}");
    assert!(stdout.contains("IF_LET_WILDCARD_OK"));
    assert!(stdout.contains("GENERICS_PARSER_OK"));

    // Negative 1: `_<Bad>` wildcard with type args must be rejected.
    let (ok1, _, err1) = check_qi_source(
        "neg_wildcard_type_args",
        "fun main() {\n    match 1 {\n        _<Int> => {}\n    }\n}\n",
    );
    assert!(!ok1, "wildcard with type args must fail: {err1}");

    // Negative 2: `return noop()` where `noop()` returns Unit must be rejected on first return.
    let (ok2, _, err2) = check_qi_source(
        "neg_return_unit",
        "fun noop() {}\nfun bad() {\n    return noop()\n}\nfun main() { bad() }\n",
    );
    assert!(!ok2, "`return noop()` must fail: {err2}");

    // Negative 3: `for i in 0..limit(i)` must reject referencing loop var `i` in range end.
    let (ok3, _, err3) = check_qi_source(
        "neg_for_end_uses_var",
        "fun main() {\n    for i in 0..i {\n        println(i)\n    }\n}\n",
    );
    assert!(!ok3, "for range end referencing loop variable must fail: {err3}");

    // Negative 4: strict 2-variant `?` rejects 3-variant enum containing `None`.
    let (ok4, _, err4) = check_qi_source(
        "neg_three_variant_try",
        "enum Color { Red, Blue, None }\nfun f(c: Color) -> Color {\n    let _ = c?\n    return Color::None\n}\nfun main() {}\n",
    );
    assert!(!ok4, "3-variant enum with None must not accept `?`: {err4}");
}

#[test]
fn v101_formatter_and_ai_fix_hardening() {
    let dir = TempDir::new("fmt_fix");

    // 1. Formatter: 3+ blank lines, uppercase comparisons (`MAX < 10 && N > 0`), `x>(a+b)`, `pub(1)`.
    let fmt_file = dir.path.join("fmt_case.qi");
    fs::write(
        &fmt_file,
        r#"fun pub(x: Int) -> Int { return x }
fun main() {
    let MAX = 5
    let N = 2
    if MAX < 10 && N > 0 {
        println(pub(1))
    }



    let x = 9
    let a = 1
    let b = 2
    if x>(a + b) {
        println("ok")
    }
}
"#,
    )
    .unwrap();
    let fmt_out = Command::new(qi_bin())
        .args(["fmt", fmt_file.to_str().unwrap()])
        .output()
        .expect("run qi fmt");
    assert!(
        fmt_out.status.success(),
        "qi fmt failed:\n{}",
        String::from_utf8_lossy(&fmt_out.stderr)
    );
    let formatted = fs::read_to_string(&fmt_file).unwrap();
    assert!(formatted.contains("MAX < 10 && N > 0"), "got:\n{formatted}");
    assert!(formatted.contains("pub(1)"), "got:\n{formatted}");
    assert!(formatted.contains("x > (a + b)"), "got:\n{formatted}");

    // 2. `qi fix` with leading blank line + Chinese comment (must NOT panic on UTF-8 boundary!),
    // URL string with semicolon, and variable named `fn`.
    let fix_file = dir.path.join("fix_case.qi");
    fs::write(
        &fix_file,
        "\n// 中文注释：测试 UTF-8 边界插入\nfn main() {\n    let url = \"https://example.com/a;b\"; // 保留字符串内分号\n    let fn = 1;\n    fn = 2;\n    let d = hash.sha256(url);\n    println(d);\n}\n",
    )
    .unwrap();
    let fix_out = Command::new(qi_bin())
        .args(["fix", fix_file.to_str().unwrap(), "--json"])
        .output()
        .expect("run qi fix");
    assert!(
        fix_out.status.success(),
        "qi fix failed:\nstderr: {}\nstdout: {}",
        String::from_utf8_lossy(&fix_out.stderr),
        String::from_utf8_lossy(&fix_out.stdout)
    );
    let fixed_src = fs::read_to_string(&fix_file).unwrap();
    assert!(fixed_src.contains("import qi_std.hash as hash"), "fixed:\n{fixed_src}");
    assert!(fixed_src.contains("\"https://example.com/a;b\""), "fixed:\n{fixed_src}");
    assert!(fixed_src.contains("let fn = 1"), "fixed:\n{fixed_src}");
    assert!(fixed_src.contains("fn = 2"), "fixed:\n{fixed_src}");

    // Verify fixed file actually runs!
    let run_fixed = Command::new(qi_bin())
        .args(["run", fix_file.to_str().unwrap()])
        .output()
        .expect("run fixed");
    assert!(
        run_fixed.status.success(),
        "fixed file failed to run:\n{}",
        String::from_utf8_lossy(&run_fixed.stderr)
    );
}

#[test]
fn v101_coverage_trace_and_mcp_hardening() {
    let dir = TempDir::new("cov_trace_mcp");
    fs::create_dir_all(dir.path.join("src")).unwrap();
    fs::create_dir_all(dir.path.join("tests")).unwrap();
    fs::write(dir.path.join("qi.toml"), "[project]\nname = \"v101_cov\"\n").unwrap();
    // Same-line branches must be tracked independently (50% covered when only true-true hits).
    fs::write(
        dir.path.join("src/main.qi"),
        "fun pick(a: Bool, b: Bool) -> Int {\n    return (if a { 1 } else { 2 }) + (if b { 10 } else { 20 })\n}\nfun main() {\n    println(pick(true, true))\n}\n",
    )
    .unwrap();
    fs::write(
        dir.path.join("tests/same_line.qi"),
        "fun main() {\n    assert(pick(true, true) == 11)\n}\n",
    )
    .unwrap();

    let cov_out = Command::new(qi_bin())
        .current_dir(&dir.path)
        .args(["test", "--coverage", "--json"])
        .output()
        .expect("qi test --coverage");
    assert!(
        cov_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cov_out.stderr)
    );
    let cov_json: Value = serde_json::from_slice(&cov_out.stdout).unwrap();
    let cov = &cov_json["coverage"];
    assert_eq!(cov["total_branches"], 4, "expected 4 branch arms on same line: {cov}");
    assert_eq!(cov["covered_branches"], 2, "only true arms hit: {cov}");

    // `--trace` emits OTLP startTimeUnixNano / endTimeUnixNano and instruction attributes.
    let trace_out = Command::new(qi_bin())
        .current_dir(&dir.path)
        .args(["run", "src/main.qi", "--trace", "--json"])
        .output()
        .expect("qi run --trace --json");
    assert!(
        trace_out.status.success(),
        "trace stderr: {}",
        String::from_utf8_lossy(&trace_out.stderr)
    );
    let trace_val: Value = serde_json::from_slice(&trace_out.stdout).unwrap();
    let span0 = &trace_val["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
    assert!(span0["startTimeUnixNano"].is_string(), "span0: {span0}");
    assert!(span0["endTimeUnixNano"].is_string(), "span0: {span0}");
    let attrs = span0["attributes"].as_array().unwrap();
    assert!(
        attrs.iter().any(|a| a["key"] == "qi.start_instruction"),
        "missing qi.start_instruction attr: {span0}"
    );

    // MCP server: invalid JSON-RPC returns -32600, failing tool sets isError: true,
    // and qi_shadow_diff distinguishes distinct runtime errors.
    let mut child = Command::new(qi_bin())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn qi mcp");
    {
        let stdin = child.stdin.as_mut().unwrap();
        // 1. Invalid JSON-RPC (array / missing method)
        writeln!(stdin, "{}", json!({"jsonrpc": "2.0", "id": 1})).unwrap();
        // 2. Failing qi_run -> isError: true
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "qi_run",
                    "arguments": { "source": "fun main( { broken" }
                }
            })
        )
        .unwrap();
        // 3. qi_shadow_diff with distinct errors -> diverged: 1
        writeln!(
            stdin,
            "{}",
            json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "qi_shadow_diff",
                    "arguments": {
                        "baseline_source": "fun f(x: Int) -> Int { return 10 / x }",
                        "candidate_source": "fun f(x: Int) -> Int { assert(x != 0)\n return x }",
                        "function": "f",
                        "inputs": [[0]]
                    }
                }
            })
        )
        .unwrap();
    }
    let mcp_out = child.wait_with_output().expect("wait qi mcp");
    assert!(mcp_out.status.success());
    let lines: Vec<Value> = String::from_utf8(mcp_out.stdout)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(lines.len(), 3, "lines: {lines:?}");
    assert_eq!(lines[0]["error"]["code"], -32600, "resp0: {}", lines[0]);
    assert_eq!(lines[1]["result"]["isError"], true, "resp1: {}", lines[1]);
    let diff_text = lines[2]["result"]["content"][0]["text"].as_str().unwrap();
    let diff_val: Value = serde_json::from_str(diff_text).unwrap();
    assert_eq!(diff_val["diverged"], 1, "diff_val: {diff_val}");
    assert_eq!(diff_val["matched"], 0, "diff_val: {diff_val}");
}

fn send_lsp(stdin: &mut impl Write, msg: &Value) {
    let body = serde_json::to_string(msg).unwrap();
    write!(stdin, "Content-Length: {}\r\n\r\n{}", body.len(), body).unwrap();
    stdin.flush().unwrap();
}

fn read_lsp_msg(reader: &mut BufReader<impl Read>) -> Value {
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(n > 0, "unexpected EOF reading LSP headers");
        if line == "\r\n" || line == "\n" {
            break;
        }
        if let Some(rest) = line.strip_prefix("Content-Length:") {
            content_length = rest.trim().parse().unwrap();
        }
    }
    let mut buf = vec![0u8; content_length];
    reader.read_exact(&mut buf).unwrap();
    serde_json::from_slice(&buf).unwrap()
}

fn read_lsp_response_by_id(reader: &mut BufReader<impl Read>, target_id: i64) -> Value {
    loop {
        let msg = read_lsp_msg(reader);
        if msg.get("id").and_then(Value::as_i64) == Some(target_id) {
            return msg;
        }
    }
}

fn file_uri(path: &Path) -> String {
    let norm = path.to_string_lossy().replace('\\', "/");
    let norm = norm.strip_prefix("//?/").unwrap_or(&norm);
    format!("file://{}{}", if norm.starts_with('/') { "" } else { "/" }, norm)
}

#[test]
fn v101_lsp_semantic_tokens_non_overlapping_and_inlay_hint_no_error() {
    let dir = TempDir::new("lsp_v101");
    fs::create_dir_all(dir.path.join("src")).unwrap();
    fs::write(dir.path.join("qi.toml"), "[project]\nname = \"lsp_v101\"\n").unwrap();
    let main_path = dir.path.join("src/main.qi");
    // Raw strings with trailing backslash, r#"..."# containing `//`, and f-string with nested quotes + comment.
    let src = "fun main() {\n    let a = r\"a\\\"\n    let b = r#\"http://not-a-comment\"# // real comment\n    let x = 1\n    let c = f\"val={\"//inner\"}\"\n    println(a)\n    println(b)\n    println(c)\n    println(x)\n}\n";
    fs::write(&main_path, src).unwrap();

    let mut child = Command::new(qi_bin())
        .arg("lsp")
        .current_dir(&dir.path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn qi lsp");

    let mut stdin = child.stdin.take().unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap());
    let root_uri = file_uri(&dir.path);
    let doc_uri = file_uri(&main_path);

    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "rootUri": root_uri, "capabilities": {} }
        }),
    );
    let _init = read_lsp_response_by_id(&mut reader, 1);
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
                    "uri": doc_uri,
                    "languageId": "qi",
                    "version": 1,
                    "text": src
                }
            }
        }),
    );

    // Request inlayHint immediately (without "position" field) — must NOT fail with -32602!
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "textDocument/inlayHint",
            "params": {
                "textDocument": { "uri": doc_uri },
                "range": {
                    "start": { "line": 0, "character": 0 },
                    "end": { "line": 10, "character": 0 }
                }
            }
        }),
    );
    let inlay_resp = read_lsp_response_by_id(&mut reader, 2);
    assert!(
        inlay_resp.get("error").is_none(),
        "inlayHint returned error: {inlay_resp}"
    );

    // Request semanticTokens/full and assert strictly non-overlapping, monotonic tokens.
    send_lsp(
        &mut stdin,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "textDocument/semanticTokens/full",
            "params": { "textDocument": { "uri": doc_uri } }
        }),
    );
    let tok_resp = read_lsp_response_by_id(&mut reader, 3);
    assert!(tok_resp.get("error").is_none(), "semanticTokens error: {tok_resp}");
    let data = tok_resp["result"]["data"].as_array().unwrap();
    assert!(data.len() % 5 == 0 && !data.is_empty());

    let mut line = 0u64;
    let mut start = 0u64;
    let mut prev_end: Option<(u64, u64)> = None;
    for chunk in data.chunks_exact(5) {
        let dl = chunk[0].as_u64().unwrap();
        let ds = chunk[1].as_u64().unwrap();
        let len = chunk[2].as_u64().unwrap();
        assert!(len > 0, "zero-length semantic token in {data:?}");
        if dl == 0 {
            start += ds;
        } else {
            line += dl;
            start = ds;
        }
        if let Some((pl, pe)) = prev_end {
            if pl == line {
                assert!(
                    start >= pe,
                    "overlapping semantic tokens on line {line}: prev_end={pe}, start={start}"
                );
            }
        }
        prev_end = Some((line, start + len));
    }

    send_lsp(&mut stdin, &json!({ "jsonrpc": "2.0", "id": 4, "method": "shutdown" }));
    let _ = read_lsp_response_by_id(&mut reader, 4);
    send_lsp(&mut stdin, &json!({ "jsonrpc": "2.0", "method": "exit" }));
    drop(stdin);
    let _ = child.wait();
}
