//! Real checked-VM breakpoint, stepping and variable inspection via DAP stdio.

use std::collections::VecDeque;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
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
    fn new(source: &str) -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        let root = parent.join(format!(
            "qi-dap-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(
            root.join("qi.toml"),
            "[project]\nname = \"debug_fixture\"\n",
        )
        .unwrap();
        fs::write(root.join("src/main.qi"), source).unwrap();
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

struct Client {
    child: Child,
    stdin: ChildStdin,
    messages: Receiver<Value>,
    backlog: VecDeque<Value>,
    sequence: u64,
    received: u64,
}
impl Client {
    fn new(project: &Project) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_qi"))
            .arg("dap")
            .current_dir(&project.root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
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
                length = Some(
                    line.strip_prefix("Content-Length:")
                        .expect("DAP stdout contains only protocol frames")
                        .trim()
                        .parse::<usize>()
                        .unwrap(),
                );
            }
            let length = length.unwrap();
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
            backlog: VecDeque::new(),
            sequence: 0,
            received: 0,
        }
    }
    fn send(&mut self, command: &str, arguments: Value) -> u64 {
        self.sequence += 1;
        let body = serde_json::to_vec(&json!({"seq": self.sequence, "type": "request", "command": command, "arguments": arguments})).unwrap();
        write!(self.stdin, "Content-Length: {}\r\n\r\n", body.len()).unwrap();
        self.stdin.write_all(&body).unwrap();
        self.stdin.flush().unwrap();
        self.sequence
    }
    fn matching(&mut self, predicate: impl Fn(&Value) -> bool) -> Value {
        if let Some(index) = self.backlog.iter().position(&predicate) {
            return self.backlog.remove(index).unwrap();
        }
        loop {
            let message = self
                .messages
                .recv_timeout(Duration::from_secs(10))
                .expect("timely DAP message");
            let sequence = message["seq"].as_u64().expect("server DAP sequence");
            assert!(sequence > self.received);
            self.received = sequence;
            if predicate(&message) {
                return message;
            }
            self.backlog.push_back(message);
        }
    }
    fn response(&mut self, sequence: u64) -> Value {
        self.matching(|message| message["type"] == "response" && message["request_seq"] == sequence)
    }
    fn request(&mut self, command: &str, arguments: Value) -> Value {
        let sequence = self.send(command, arguments);
        let response = self.response(sequence);
        assert_eq!(response["success"], true, "{response:#}");
        response["body"].clone()
    }
    fn event(&mut self, event: &str) -> Value {
        self.matching(|message| message["type"] == "event" && message["event"] == event)["body"]
            .clone()
    }
    fn launch(&mut self, project: &Project, stop_on_entry: bool) {
        self.request("initialize", json!({"adapterID": "qi", "linesStartAt1": true, "columnsStartAt1": true, "pathFormat": "path"}));
        self.request(
            "launch",
            json!({"project": project.root, "stopOnEntry": stop_on_entry}),
        );
        self.event("initialized");
    }
    fn frames(&mut self) -> Vec<Value> {
        self.request("stackTrace", json!({"threadId": 1}))["stackFrames"]
            .as_array()
            .unwrap()
            .clone()
    }
    fn locals(&mut self, frame: &Value) -> (i64, Vec<Value>) {
        let scopes = self.request("scopes", json!({"frameId": frame["id"]}));
        let reference = scopes["scopes"][1]["variablesReference"].as_i64().unwrap();
        let variables = self.request("variables", json!({"variablesReference": reference}))
            ["variables"]
            .as_array()
            .unwrap()
            .clone();
        (reference, variables)
    }
    fn disconnect(&mut self) {
        self.request("disconnect", json!({"terminateDebuggee": true}));
        let started = Instant::now();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "DAP disconnect did not cancel and exit"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[test]
fn source_breakpoint_step_in_next_out_and_stale_variable_handles() {
    let project = Project::new("fun helper(value: Int) -> Int {\n    let doubled = value * 2\n    return doubled\n}\nfun main() {\n    let count = 3\n    let answer = helper(count)\n    println(answer)\n}\n");
    let mut client = Client::new(&project);
    client.launch(&project, false);
    let breakpoints = client.request("setBreakpoints", json!({"source": {"path": project.root.join("src/main.qi")}, "breakpoints": [{"line": 7}, {"line": 1000}]}));
    assert_eq!(breakpoints["breakpoints"][0]["verified"], true);
    assert_eq!(breakpoints["breakpoints"][1]["verified"], false);
    client.request("configurationDone", json!({}));
    assert_eq!(client.event("stopped")["reason"], "breakpoint");
    let frames = client.frames();
    assert_eq!(frames[0]["name"], "main");
    assert_eq!(frames[0]["line"], 7);
    let (old_reference, locals) = client.locals(&frames[0]);
    assert_eq!(locals[0]["name"], "local[0]");
    assert_eq!(locals[0]["value"], "3");
    client.request("stepIn", json!({"threadId": 1}));
    assert_eq!(client.event("stopped")["reason"], "step");
    let frames = client.frames();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0]["name"], "helper");
    let scopes = client.request("scopes", json!({"frameId": frames[0]["id"]}));
    let parameters = client.request(
        "variables",
        json!({"variablesReference": scopes["scopes"][0]["variablesReference"]}),
    );
    assert_eq!(parameters["variables"][0]["name"], "param[0]");
    assert_eq!(parameters["variables"][0]["value"], "3");
    let stale = client.send("variables", json!({"variablesReference": old_reference}));
    assert_eq!(client.response(stale)["success"], false);
    client.request("next", json!({"threadId": 1}));
    assert_eq!(client.event("stopped")["reason"], "step");
    let frames = client.frames();
    let (_, locals) = client.locals(&frames[0]);
    assert_eq!(locals[0]["value"], "6");
    client.request("stepOut", json!({"threadId": 1}));
    client.event("stopped");
    assert_eq!(client.frames()[0]["name"], "main");
    client.request("continue", json!({"threadId": 1}));
    assert_eq!(client.event("output")["output"], "6\n");
    assert_eq!(client.event("exited")["exitCode"], 0);
    client.event("terminated");
    client.disconnect();
}

#[test]
fn checked_aggregate_children_and_float_are_observed_without_execution_mutation() {
    let project = Project::new("struct Item { title: String }\nfun main() {\n    let rows = list_append(List<Item>(), Item(title: \"😀\"))\n    let fraction = 1.25\n    println(fraction)\n}\n");
    let original = fs::read(project.root.join("src/main.qi")).unwrap();
    let mut client = Client::new(&project);
    client.launch(&project, false);
    client.request(
        "setBreakpoints",
        json!({"source": {"path": project.root.join("src/main.qi")}, "breakpoints": [{"line": 5}]}),
    );
    client.request("configurationDone", json!({}));
    client.event("stopped");
    let frames = client.frames();
    let (_, locals) = client.locals(&frames[0]);
    assert_eq!(locals[1]["type"], "Float");
    assert_eq!(locals[1]["value"], "1.25");
    let rows = client.request(
        "variables",
        json!({"variablesReference": locals[0]["variablesReference"], "start": 0, "count": 1}),
    );
    let item = client.request(
        "variables",
        json!({"variablesReference": rows["variables"][0]["variablesReference"]}),
    );
    assert_eq!(item["variables"][0]["name"], "title");
    assert_eq!(item["variables"][0]["value"], "\"😀\"");
    client.request("continue", json!({"threadId": 1}));
    assert_eq!(client.event("output")["output"], "1.25\n");
    client.event("terminated");
    assert_eq!(
        fs::read(project.root.join("src/main.qi")).unwrap(),
        original
    );
    client.disconnect();
}

#[test]
fn returned_function_capture_is_inspectable_and_execution_can_resume() {
    let project = Project::new(
        "fun maker(base: Int) -> fun(Int)->Int {\n    return fun(value: Int) -> Int { return base + value }\n}\nfun main() {\n    let callback = maker(40)\n    let answer = callback(2)\n    println(answer)\n}\n",
    );
    let mut client = Client::new(&project);
    client.launch(&project, false);
    let breakpoints = client.request(
        "setBreakpoints",
        json!({"source": {"path": project.root.join("src/main.qi")}, "breakpoints": [{"line": 6}]}),
    );
    assert_eq!(breakpoints["breakpoints"][0]["verified"], true);
    client.request("configurationDone", json!({}));
    assert_eq!(client.event("stopped")["reason"], "breakpoint");
    let frames = client.frames();
    let (_, locals) = client.locals(&frames[0]);
    let callback = &locals[0];
    assert_eq!(callback["type"], "Function");
    assert!(callback["value"].as_str().unwrap().contains("1 captures"));
    let captures = client.request(
        "variables",
        json!({"variablesReference": callback["variablesReference"]}),
    );
    assert_eq!(captures["variables"][0]["name"], "capture[0]");
    assert_eq!(captures["variables"][0]["value"], "40");
    client.request("continue", json!({"threadId": 1}));
    assert_eq!(client.event("output")["output"], "42\n");
    assert_eq!(client.event("exited")["exitCode"], 0);
    client.event("terminated");
    client.disconnect();
}

#[test]
fn entry_pause_exceeds_one_second_and_manual_pause_disconnect_are_responsive() {
    let project = Project::new(
        "fun main() {\n    let count = 0\n    while true {\n        count = count + 1\n    }\n}\n",
    );
    let mut client = Client::new(&project);
    client.launch(&project, true);
    client.request("configurationDone", json!({}));
    assert_eq!(client.event("stopped")["reason"], "entry");
    thread::sleep(Duration::from_millis(1100));
    assert!(!client.frames().is_empty());
    let resume = client.send("continue", json!({"threadId": 1}));
    let pause = client.send("pause", json!({"threadId": 1}));
    assert_eq!(client.response(resume)["success"], true);
    assert_eq!(client.response(pause)["success"], true);
    assert_eq!(client.event("stopped")["reason"], "pause");
    client.disconnect();
}
