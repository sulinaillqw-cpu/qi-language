//! Opt-in local workspace daemon (`qi daemon`) for sub-5ms repeated IDE / AI
//! Agent / CLI runs while keeping normal `qi` invocations 100% background-free.
//!
//! Security & hygiene invariants:
//! - Disabled by default; never started unless the user runs `qi daemon start`
//!   or passes `--daemon` explicitly.
//! - Binds strictly to `127.0.0.1:0` (ephemeral loopback port) and requires a
//!   per-instance 256-bit random token stored in the local state file.
//! - Auto-exits cleanly after `idle_secs` of inactivity (default: 300 seconds /
//!   5 minutes) and removes its own state file on exit.
//! - Zero `unsafe` code (inherits crate-level `#![forbid(unsafe_code)]`).

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};

use crate::CliError;

const DEFAULT_IDLE_SECS: u64 = 300;
const MAX_REQUEST_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone)]
struct DaemonState {
    version: String,
    pid: u32,
    port: u16,
    token: String,
    idle_secs: u64,
}

fn state_path() -> PathBuf {
    if let Ok(explicit) = std::env::var("QI_DAEMON_STATE") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    if let Some(cache) = crate::cache::cache_root() {
        return cache.join("daemon.json");
    }
    std::env::temp_dir().join("qi-daemon.json")
}

fn generate_token() -> Result<String, CliError> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 32];
    rng.fill(&mut bytes)
        .map_err(|_| CliError::InvalidProject("failed to generate daemon auth token".into()))?;
    let mut hex = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

fn read_state() -> Option<DaemonState> {
    let text = fs::read_to_string(state_path()).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    Some(DaemonState {
        version: val["version"].as_str()?.to_owned(),
        pid: val["pid"].as_u64()? as u32,
        port: val["port"].as_u64()? as u16,
        token: val["token"].as_str()?.to_owned(),
        idle_secs: val["idle_secs"].as_u64().unwrap_or(DEFAULT_IDLE_SECS),
    })
}

fn write_state(state: &DaemonState) -> Result<(), CliError> {
    let path = state_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| CliError::InvalidProject(format!("cannot create daemon dir: {e}")))?;
    }
    let body = json!({
        "version": state.version,
        "pid": state.pid,
        "port": state.port,
        "token": state.token,
        "idle_secs": state.idle_secs,
    })
    .to_string();
    let tmp = path.with_extension(format!("{}.tmp", state.pid));
    fs::write(&tmp, body)
        .map_err(|e| CliError::InvalidProject(format!("cannot write daemon state: {e}")))?;
    fs::rename(&tmp, &path)
        .map_err(|e| CliError::InvalidProject(format!("cannot commit daemon state: {e}")))?;
    Ok(())
}

fn cleanup_own_state(my_pid: u32) {
    if let Some(current) = read_state() {
        if current.pid == my_pid {
            let _ = fs::remove_file(state_path());
        }
    }
}

fn send_request(state: &DaemonState, req: &Value, timeout: Duration) -> Result<Value, String> {
    let addr = SocketAddr::from(([127, 0, 0, 1], state.port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|e| format!("connect failed: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let mut line = req.to_string();
    line.push('\n');
    stream
        .write_all(line.as_bytes())
        .map_err(|e| format!("write failed: {e}"))?;
    stream.flush().map_err(|e| format!("flush failed: {e}"))?;
    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    reader
        .read_line(&mut resp)
        .map_err(|e| format!("read failed: {e}"))?;
    serde_json::from_str::<Value>(resp.trim()).map_err(|e| format!("invalid daemon response: {e}"))
}

fn ping_live() -> Option<(DaemonState, Value)> {
    let state = read_state()?;
    if state.version != env!("CARGO_PKG_VERSION") {
        return None;
    }
    let req = json!({
        "token": state.token,
        "cmd": "ping",
    });
    let resp = send_request(&state, &req, Duration::from_millis(800)).ok()?;
    if resp["ok"].as_bool() == Some(true) {
        Some((state, resp))
    } else {
        None
    }
}

pub(crate) fn dispatch(args: &[String]) -> Result<String, CliError> {
    match args {
        [action, rest @ ..] if action == "start" => cmd_start(rest),
        [action, rest @ ..] if action == "status" => cmd_status(rest),
        [action] if action == "stop" => cmd_stop(),
        [action, rest @ ..] if action == "serve" => cmd_serve(rest),
        _ => Err(CliError::Usage(
            "usage: qi daemon start [--idle-secs N] | status [--json] | stop".into(),
        )),
    }
}

fn parse_idle_secs(args: &[String]) -> Result<(u64, bool), CliError> {
    let mut idle_secs = DEFAULT_IDLE_SECS;
    let mut as_json = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--idle-secs" => {
                let raw = args.get(i + 1).ok_or_else(|| {
                    CliError::Usage("`--idle-secs` requires a positive integer".into())
                })?;
                let parsed = raw.parse::<u64>().map_err(|_| {
                    CliError::Usage(format!("invalid `--idle-secs` value `{raw}`"))
                })?;
                if parsed == 0 || parsed > 86_400 {
                    return Err(CliError::Usage(
                        "`--idle-secs` must be between 1 and 86400".into(),
                    ));
                }
                idle_secs = parsed;
                i += 2;
            }
            "--json" => {
                as_json = true;
                i += 1;
            }
            other => {
                return Err(CliError::Usage(format!(
                    "unknown argument `{other}` for `qi daemon`"
                )));
            }
        }
    }
    Ok((idle_secs, as_json))
}

fn cmd_start(args: &[String]) -> Result<String, CliError> {
    let (idle_secs, as_json) = parse_idle_secs(args)?;
    if let Some((state, info)) = ping_live() {
        if as_json {
            return Ok(json!({
                "running": true,
                "already_running": true,
                "pid": state.pid,
                "port": state.port,
                "idle_secs": state.idle_secs,
                "version": state.version,
                "requests_served": info["requests_served"],
            })
            .to_string());
        }
        return Ok(format!(
            "qi daemon already running (pid {}, 127.0.0.1:{}, idle auto-exit {}s)",
            state.pid, state.port, state.idle_secs
        ));
    }
    let state = spawn_detached(idle_secs)?;
    if as_json {
        return Ok(json!({
            "running": true,
            "already_running": false,
            "pid": state.pid,
            "port": state.port,
            "idle_secs": state.idle_secs,
            "version": state.version,
        })
        .to_string());
    }
    Ok(format!(
        "qi daemon started (pid {}, 127.0.0.1:{}, idle auto-exit {}s)",
        state.pid, state.port, state.idle_secs
    ))
}

fn spawn_detached(idle_secs: u64) -> Result<DaemonState, CliError> {
    let exe = std::env::current_exe()
        .map_err(|e| CliError::InvalidProject(format!("cannot locate qi executable: {e}")))?;
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        // On Windows, `std::process::Command::spawn()` passes `bInheritHandles=TRUE`,
        // which leaks parent stdout/stderr pipes into long-lived background daemons
        // and stalls `Command::output()` / `subprocess.run(capture_output=True)` until
        // the daemon exits. `Start-Process` spawns with `bInheritHandles=FALSE` while
        // preserving environment variables (including `QI_DAEMON_STATE` / `QI_CACHE_DIR`)
        // and avoiding shell interpolation by reading the exe path from `QI_DAEMON_EXE`.
        let script = format!(
            "Start-Process -WindowStyle Hidden -FilePath $env:QI_DAEMON_EXE -ArgumentList @('daemon','serve','--idle-secs','{idle_secs}')"
        );
        let launched = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                &script,
            ])
            .env("QI_DAEMON_EXE", &exe)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .status();
        match launched {
            Ok(st) if st.success() => {}
            _ => {
                // Fallback if powershell.exe is unavailable on a minimal Windows image.
                let mut cmd = Command::new(&exe);
                cmd.arg("daemon")
                    .arg("serve")
                    .arg("--idle-secs")
                    .arg(idle_secs.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW);
                let _child = cmd.spawn().map_err(|e| {
                    CliError::InvalidProject(format!("failed to start qi daemon: {e}"))
                })?;
            }
        }
    }
    #[cfg(not(windows))]
    {
        let mut cmd = Command::new(&exe);
        cmd.arg("daemon")
            .arg("serve")
            .arg("--idle-secs")
            .arg(idle_secs.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _child = cmd
            .spawn()
            .map_err(|e| CliError::InvalidProject(format!("failed to start qi daemon: {e}")))?;
    }

    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        if let Some((state, _)) = ping_live() {
            return Ok(state);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err(CliError::InvalidProject(
        "qi daemon did not become ready within 6 seconds".into(),
    ))
}

fn cmd_status(args: &[String]) -> Result<String, CliError> {
    let as_json = match args {
        [] => false,
        [flag] if flag == "--json" => true,
        _ => return Err(CliError::Usage("usage: qi daemon status [--json]".into())),
    };
    if let Some((state, info)) = ping_live() {
        if as_json {
            return Ok(json!({
                "running": true,
                "pid": state.pid,
                "port": state.port,
                "version": state.version,
                "idle_secs": state.idle_secs,
                "requests_served": info["requests_served"],
                "parse_cache_entries": info["parse_cache_entries"],
                "uptime_secs": info["uptime_secs"],
            })
            .to_string());
        }
        return Ok(format!(
            "qi daemon running (pid {}, 127.0.0.1:{}, served {}, ast_cache {}, idle_exit {}s)",
            state.pid,
            state.port,
            info["requests_served"].as_u64().unwrap_or(0),
            info["parse_cache_entries"].as_u64().unwrap_or(0),
            state.idle_secs
        ));
    }
    if as_json {
        return Ok(json!({"running": false}).to_string());
    }
    Ok("qi daemon is not running".to_owned())
}

fn cmd_stop() -> Result<String, CliError> {
    let Some((state, _)) = ping_live() else {
        let _ = fs::remove_file(state_path());
        return Ok("qi daemon is not running".to_owned());
    };
    let req = json!({
        "token": state.token,
        "cmd": "stop",
    });
    let _ = send_request(&state, &req, Duration::from_secs(2));
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if ping_live().is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = fs::remove_file(state_path());
    Ok(format!("qi daemon stopped (pid {})", state.pid))
}

/// Forwards an explicit `--daemon` CLI invocation (`qi run --daemon ...` or
/// `qi check --daemon ...`) to the local daemon, auto-starting it on demand
/// if not yet running.
pub(crate) fn forward_cli(args: &[String]) -> Result<String, CliError> {
    let state = match ping_live() {
        Some((s, _)) => s,
        None => spawn_detached(DEFAULT_IDLE_SECS)?,
    };
    let cwd = std::env::current_dir()
        .map_err(|e| CliError::InvalidProject(format!("cannot read cwd: {e}")))?;
    let req = json!({
        "token": state.token,
        "cmd": "dispatch",
        "cwd": cwd.to_string_lossy(),
        "args": args,
    });
    let resp = send_request(&state, &req, Duration::from_secs(120))
        .map_err(|e| CliError::InvalidProject(format!("qi daemon request failed: {e}")))?;
    if resp["ok"].as_bool() == Some(true) {
        return Ok(resp["output"].as_str().unwrap_or("").to_owned());
    }
    let rendered = resp["error"]
        .as_str()
        .unwrap_or("qi daemon returned an error")
        .to_owned();
    let code = resp["exit_code"].as_u64().unwrap_or(1);
    if code == 2 {
        Err(CliError::Usage(rendered))
    } else {
        Err(CliError::Diagnostics { rendered })
    }
}

fn cmd_serve(args: &[String]) -> Result<String, CliError> {
    let (idle_secs, _) = parse_idle_secs(args)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| CliError::InvalidProject(format!("cannot bind loopback port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| CliError::InvalidProject(e.to_string()))?
        .port();

    let token = generate_token()?;
    let my_pid = std::process::id();
    let state = DaemonState {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        pid: my_pid,
        port,
        token: token.clone(),
        idle_secs,
    };
    write_state(&state)?;

    let started = Instant::now();
    let idle_limit_ms = idle_secs.saturating_mul(1000);
    let last_activity_ms = Arc::new(AtomicU64::new(0));
    let in_flight = Arc::new(AtomicBool::new(false));
    let shutting_down = Arc::new(AtomicBool::new(false));
    let mut requests_served: u64 = 0;

    // Background idle watchdog wakes the blocking accept() loop cleanly when
    // idle_secs expires while no request is in flight, giving 0% idle CPU and
    // sub-millisecond request wakeup without ever cutting off active commands.
    let wd_activity = Arc::clone(&last_activity_ms);
    let wd_in_flight = Arc::clone(&in_flight);
    let wd_stop = Arc::clone(&shutting_down);
    let watchdog = std::thread::spawn(move || {
        while !wd_stop.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            if wd_stop.load(Ordering::Relaxed) {
                break;
            }
            if wd_in_flight.load(Ordering::SeqCst) {
                continue;
            }
            let now_ms = started.elapsed().as_millis() as u64;
            let last_ms = wd_activity.load(Ordering::Relaxed);
            if now_ms.saturating_sub(last_ms) >= idle_limit_ms {
                wd_stop.store(true, Ordering::SeqCst);
                let _ = TcpStream::connect_timeout(
                    &SocketAddr::from(([127, 0, 0, 1], port)),
                    Duration::from_millis(200),
                );
                break;
            }
        }
    });

    loop {
        if shutting_down.load(Ordering::SeqCst) {
            break;
        }
        match listener.accept() {
            Ok((stream, _peer)) => {
                if shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                in_flight.store(true, Ordering::SeqCst);
                let _ = stream.set_nodelay(true);
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                let mut reader = BufReader::new(stream);
                let mut raw = String::new();
                let mut ok_read = false;
                if let Ok(n) = reader.read_line(&mut raw) {
                    if n > 0 && n <= MAX_REQUEST_BYTES {
                        ok_read = true;
                    }
                }
                let mut stream = reader.into_inner();
                if !ok_read {
                    in_flight.store(false, Ordering::SeqCst);
                    continue;
                }
                let parsed: Result<Value, _> = serde_json::from_str(raw.trim());
                let (reply, should_stop) = match parsed {
                    Err(e) => (json!({"ok": false, "error": format!("bad json: {e}")}), false),
                    Ok(req) => {
                        if req["token"].as_str() != Some(token.as_str()) {
                            (json!({"ok": false, "error": "unauthorized"}), false)
                        } else {
                            last_activity_ms
                                .store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                            match req["cmd"].as_str() {
                                Some("ping") => (
                                    json!({
                                        "ok": true,
                                        "version": env!("CARGO_PKG_VERSION"),
                                        "pid": my_pid,
                                        "port": port,
                                        "idle_secs": idle_secs,
                                        "requests_served": requests_served,
                                        "parse_cache_entries": qi_frontend::parse_cache_len(),
                                        "uptime_secs": started.elapsed().as_secs(),
                                    }),
                                    false,
                                ),
                                Some("stop") => (json!({"ok": true, "message": "stopping"}), true),
                                Some("dispatch") => {
                                    requests_served = requests_served.saturating_add(1);
                                    let reply = handle_dispatch_request(&req);
                                    (reply, false)
                                }
                                _ => (json!({"ok": false, "error": "unknown daemon command"}), false),
                            }
                        }
                    }
                };
                let mut out = reply.to_string();
                out.push('\n');
                let _ = stream.write_all(out.as_bytes());
                let _ = stream.flush();
                last_activity_ms.store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                in_flight.store(false, Ordering::SeqCst);
                if should_stop {
                    shutting_down.store(true, Ordering::SeqCst);
                    break;
                }
            }
            Err(_) => {
                if shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    shutting_down.store(true, Ordering::SeqCst);
    let _ = watchdog.join();
    cleanup_own_state(my_pid);
    Ok(String::new())
}

fn handle_dispatch_request(req: &Value) -> Value {
    let Some(cwd) = req["cwd"].as_str() else {
        return json!({"ok": false, "exit_code": 2, "error": "missing cwd"});
    };
    let Some(args_arr) = req["args"].as_array() else {
        return json!({"ok": false, "exit_code": 2, "error": "missing args"});
    };
    let mut args = Vec::with_capacity(args_arr.len());
    for item in args_arr {
        let Some(s) = item.as_str() else {
            return json!({"ok": false, "exit_code": 2, "error": "non-string arg"});
        };
        if s == "--daemon" {
            continue;
        }
        args.push(s.to_owned());
    }
    if matches!(
        args.first().map(String::as_str),
        Some("daemon" | "lsp" | "dap" | "repl" | "mcp")
    ) {
        return json!({"ok": false, "exit_code": 2, "error": "nested interactive/daemon command not allowed"});
    }
    let prev_cwd = std::env::current_dir().ok();
    if let Err(e) = std::env::set_current_dir(cwd) {
        return json!({"ok": false, "exit_code": 1, "error": format!("cannot enter `{cwd}`: {e}")});
    }
    let outcome = crate::dispatch(&args);
    if let Some(prev) = prev_cwd {
        let _ = std::env::set_current_dir(prev);
    }
    match outcome {
        Ok(output) => json!({"ok": true, "output": output}),
        Err(err) => json!({
            "ok": false,
            "exit_code": err.exit_code(),
            "error": err.render(),
        }),
    }
}
