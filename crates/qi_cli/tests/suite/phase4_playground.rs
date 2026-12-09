//! Live TCP integration test for `qi playground` v0.5 Phase 4 endpoints:
//! `GET /`, `POST /api/profile`, and `POST /api/shadow` over real loopback sockets.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

use serde_json::{json, Value};

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

fn http_request(addr: &str, method: &str, path: &str, body: &[u8]) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).expect("connect to qi playground");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    if !body.is_empty() {
        stream.write_all(body).unwrap();
    }
    stream.flush().unwrap();

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).unwrap();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP response header separator");
    let header_str = String::from_utf8_lossy(&raw[..split]);
    let status = header_str
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse::<u16>()
        .unwrap();
    (status, raw[split + 4..].to_vec())
}

#[test]
fn live_playground_tcp_serves_html_profile_and_shadow_diff() {
    let mut child = Command::new(qi_bin())
        .args(["playground", "--bind", "127.0.0.1:0", "--max-requests", "3"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();

    let mut stdout_reader = BufReader::new(child.stdout.take().unwrap());
    let mut first_line = String::new();
    stdout_reader.read_line(&mut first_line).unwrap();
    let addr = first_line
        .trim()
        .strip_prefix("QI_PLAYGROUND_LISTENING http://")
        .unwrap_or_else(|| panic!("unexpected banner line: {first_line:?}"))
        .to_owned();

    // 1. GET / serves upgraded HTML with Profiler + Shadow Diff tabs
    let (status, html_bytes) = http_request(&addr, "GET", "/", b"");
    assert_eq!(status, 200);
    let html = String::from_utf8_lossy(&html_bytes);
    assert!(html.contains("Qi Playground"));
    assert!(html.contains("tab-profile"));
    assert!(html.contains("tab-shadow"));

    // 2. POST /api/profile over live TCP
    let prof_req = serde_json::to_vec(&json!({
        "source": "fun score(n: Int) -> Int { let s = 0\n for i in 0..n { s += i % 5 }\n return s }\nfun main() {}\n",
        "function": "score",
        "args": [30],
    }))
    .unwrap();
    let (status, prof_bytes) = http_request(&addr, "POST", "/api/profile", &prof_req);
    assert_eq!(status, 200);
    let prof: Value = serde_json::from_slice(&prof_bytes).unwrap();
    assert_eq!(prof["ok"], true, "{prof}");
    assert!(prof["total_instructions"].as_u64().unwrap() > 100);
    assert!(prof["functions"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["name"] == "score"));

    // 3. POST /api/shadow over live TCP
    let shadow_req = serde_json::to_vec(&json!({
        "baseline_source": "fun allow_limit(n: Int) -> Bool { return n <= 500 }\nfun main() {}\n",
        "candidate_source": "fun allow_limit(n: Int) -> Bool { return n <= 100 }\nfun main() {}\n",
        "function": "allow_limit",
        "args": [250],
    }))
    .unwrap();
    let (status, shadow_bytes) = http_request(&addr, "POST", "/api/shadow", &shadow_req);
    assert_eq!(status, 200);
    let shadow: Value = serde_json::from_slice(&shadow_bytes).unwrap();
    assert_eq!(shadow["ok"], true, "{shadow}");
    assert_eq!(shadow["identical"], false);
    assert_eq!(shadow["baseline"]["value"], true);
    assert_eq!(shadow["candidate"]["value"], false);

    let exit = child.wait().unwrap();
    assert!(exit.success());
}
