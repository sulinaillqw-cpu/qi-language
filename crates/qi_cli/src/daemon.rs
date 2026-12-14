//! Opt-in local workspace daemon (`qi daemon`) with Jin-grade `JQN1` binary IPC
//! (UDP 6G zero-copy datagram + persistent keep-alive binary stream + Unix
//! `AF_UNIX` where supported) and Wave-Particle in-memory hot-slot execution.
//!
//! Security & hygiene invariants:
//! - Disabled by default; never started unless the user runs `qi daemon start`
//!   or passes `--daemon` explicitly.
//! - Binds strictly to `127.0.0.1:0` (ephemeral loopback TCP + UDP ports, plus
//!   optional `AF_UNIX` socket on Unix) and requires a per-instance 256-bit
//!   random token verified in constant time.
//! - Every `JQN1` binary frame uses the exact 24-byte Jin `jqn_transport.lyi`
//!   wire header (`magic = 0x314E514A`) with full header+payload IEEE CRC-32.
//! - Auto-exits cleanly after `idle_secs` of inactivity (default: 300 seconds /
//!   5 minutes) with 0% idle CPU and removes its own state file on exit.
//! - Zero `unsafe` code (inherits crate-level `#![forbid(unsafe_code)]`).

use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{json, Value};

use crate::CliError;

const DEFAULT_IDLE_SECS: u64 = 300;
const MAX_JSON_REQUEST_BYTES: usize = 256 * 1024;
const MAX_STREAM_CLIENTS: usize = 64;
const MAX_UDP_WORKERS: usize = 32;
const MAX_RESULT_CACHE_ENTRIES: usize = 64;
const MAX_RESULT_CACHE_BYTES: usize = 16 * 1024 * 1024;
const RESULT_CACHE_TTL: Duration = Duration::from_secs(30);
const UDP_FAST_RECV_TIMEOUT: Duration = Duration::from_millis(1_500);

// ---- Jin `jqn_transport.lyi` 24-byte wire protocol constants ----
pub(crate) const JQN_MAGIC: u32 = 0x314E_514A; // "JQN1" (LE)
pub(crate) const JQN_HDR_BYTES: usize = 24;
const JQN_MODE_6G_ZEROCOPY: u16 = 2;
const JQN_PKT_DATA: u16 = 0;
const JQN_PKT_CTRL: u16 = 3;
const JQN_CHAN_UDP: u16 = 1;
const JQN_CHAN_STREAM: u16 = 2;
const JQN_UDP_MAX_PAYLOAD: usize = 60_000;
const JQN_STREAM_MAX_PAYLOAD: usize = 24 * 1024 * 1024;

// ---- Binary RPC opcodes & status codes ----
const OP_PING: u8 = 1;
const OP_STOP: u8 = 2;
const OP_DISPATCH: u8 = 3;
const OP_FETCH_RESULT: u8 = 4;
const OP_DISPATCH_V2: u8 = 5;

const STATUS_OK: u8 = 0;
const STATUS_ERR: u8 = 1;
const STATUS_TOO_LARGE: u8 = 2;
const STATUS_PING_OK: u8 = 3;
const STATUS_UNAUTHORIZED: u8 = 4;

static CLIENT_SEQ: AtomicU32 = AtomicU32::new(1);
static CLIENT_REQ_ID: AtomicU64 = AtomicU64::new(1);

fn next_request_id() -> u64 {
    let seq = CLIENT_REQ_ID.fetch_add(1, Ordering::Relaxed);
    ((std::process::id() as u64) << 32) ^ seq ^ 0x5149_4A49_4E33_3600
}

// ============================================================================
// Pure-Safe Slicing-by-8 IEEE 802.3 CRC-32 (100% compatible with Jin `crc32.lyi`)
// ============================================================================

const fn build_crc32_slice8_tables() -> [[u32; 256]; 8] {
    let mut tables = [[0u32; 256]; 8];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 {
            if (c & 1) != 0 {
                c = 0xEDB8_8320 ^ (c >> 1);
            } else {
                c >>= 1;
            }
            k += 1;
        }
        tables[0][i] = c;
        i += 1;
    }
    let mut t = 1usize;
    while t < 8 {
        let mut j = 0usize;
        while j < 256 {
            let prev = tables[t - 1][j];
            tables[t][j] = tables[0][(prev & 0xFF) as usize] ^ (prev >> 8);
            j += 1;
        }
        t += 1;
    }
    tables
}

const CRC32_SLICE8: [[u32; 256]; 8] = build_crc32_slice8_tables();

fn crc32_update(mut crc: u32, bytes: &[u8]) -> u32 {
    let mut chunks = bytes.chunks_exact(8);
    for c in &mut chunks {
        let lo = u32::from_le_bytes([c[0], c[1], c[2], c[3]]) ^ crc;
        let hi = u32::from_le_bytes([c[4], c[5], c[6], c[7]]);
        crc = CRC32_SLICE8[7][(lo & 0xFF) as usize]
            ^ CRC32_SLICE8[6][((lo >> 8) & 0xFF) as usize]
            ^ CRC32_SLICE8[5][((lo >> 16) & 0xFF) as usize]
            ^ CRC32_SLICE8[4][((lo >> 24) & 0xFF) as usize]
            ^ CRC32_SLICE8[3][(hi & 0xFF) as usize]
            ^ CRC32_SLICE8[2][((hi >> 8) & 0xFF) as usize]
            ^ CRC32_SLICE8[1][((hi >> 16) & 0xFF) as usize]
            ^ CRC32_SLICE8[0][((hi >> 24) & 0xFF) as usize];
    }
    for &b in chunks.remainder() {
        let idx = ((crc ^ (b as u32)) & 0xFF) as usize;
        crc = CRC32_SLICE8[0][idx] ^ (crc >> 8);
    }
    crc
}

pub(crate) fn crc32_ieee(bytes: &[u8]) -> u32 {
    !crc32_update(0xFFFF_FFFF, bytes)
}

fn jqn_pack_into(
    out: &mut Vec<u8>,
    pkt_type: u16,
    chan_id: u16,
    block_id: u32,
    payload: &[u8],
) {
    out.clear();
    out.reserve(JQN_HDR_BYTES + payload.len());
    let flags: u16 = (JQN_MODE_6G_ZEROCOPY & 3) | ((pkt_type & 3) << 2);
    let km_packed: u16 = 0x0100; // K=1, M=0 (6G zero-FEC overhead)
    out.extend_from_slice(&JQN_MAGIC.to_le_bytes()); // [0..4]
    out.extend_from_slice(&flags.to_le_bytes()); // [4..6]
    out.extend_from_slice(&chan_id.to_le_bytes()); // [6..8]
    out.extend_from_slice(&block_id.to_le_bytes()); // [8..12]
    out.extend_from_slice(&0u16.to_le_bytes()); // [12..14] shard_idx
    out.extend_from_slice(&km_packed.to_le_bytes()); // [14..16] km_packed
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes()); // [16..20]
    out.extend_from_slice(&0u32.to_le_bytes()); // [20..24] crc placeholder
    out.extend_from_slice(payload);
    let crc = crc32_ieee(out);
    out[20..24].copy_from_slice(&crc.to_le_bytes());
}

fn jqn_verify_packet(pkt: &[u8]) -> Result<(u32, &[u8]), &'static str> {
    if pkt.len() < JQN_HDR_BYTES {
        return Err("truncated JQN1 header");
    }
    let magic = u32::from_le_bytes([pkt[0], pkt[1], pkt[2], pkt[3]]);
    if magic != JQN_MAGIC {
        return Err("bad JQN1 magic");
    }
    let block_id = u32::from_le_bytes([pkt[8], pkt[9], pkt[10], pkt[11]]);
    let pay_len = u32::from_le_bytes([pkt[16], pkt[17], pkt[18], pkt[19]]) as usize;
    if JQN_HDR_BYTES.checked_add(pay_len) != Some(pkt.len()) {
        return Err("JQN1 payload length mismatch");
    }
    let wire_crc = u32::from_le_bytes([pkt[20], pkt[21], pkt[22], pkt[23]]);
    let mut crc = crc32_update(0xFFFF_FFFF, &pkt[..20]);
    crc = crc32_update(crc, &[0u8; 4]);
    crc = crc32_update(crc, &pkt[JQN_HDR_BYTES..]);
    if !crc != wire_crc {
        return Err("JQN1 CRC-32 verification failed");
    }
    Ok((block_id, &pkt[JQN_HDR_BYTES..]))
}

// ============================================================================
// Compact Binary Payload Codec + Constant-Time Token Auth
// ============================================================================

fn ct_eq_32(a: &[u8], b: &[u8; 32]) -> bool {
    if a.len() != 32 {
        return false;
    }
    let mut diff = 0u8;
    for i in 0..32 {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}

fn decode_hex_token_32(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16)? as u8;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16)? as u8;
        out[i] = (hi << 4) | lo;
    }
    Some(out)
}

fn encode_req_simple(token: &[u8; 32], op: u8) -> Vec<u8> {
    let mut buf = Vec::with_capacity(33);
    buf.extend_from_slice(token);
    buf.push(op);
    buf
}

fn encode_req_dispatch_v2(token: &[u8; 32], request_id: u64, cwd: &str, args: &[String]) -> Vec<u8> {
    let mut cap = 33 + 8 + 4 + cwd.len() + 2;
    for a in args {
        cap += 4 + a.len();
    }
    let mut buf = Vec::with_capacity(cap);
    buf.extend_from_slice(token);
    buf.push(OP_DISPATCH_V2);
    buf.extend_from_slice(&request_id.to_le_bytes());
    buf.extend_from_slice(&(cwd.len() as u32).to_le_bytes());
    buf.extend_from_slice(cwd.as_bytes());
    buf.extend_from_slice(&(args.len().min(u16::MAX as usize) as u16).to_le_bytes());
    for a in args.iter().take(u16::MAX as usize) {
        buf.extend_from_slice(&(a.len() as u32).to_le_bytes());
        buf.extend_from_slice(a.as_bytes());
    }
    buf
}

fn encode_req_fetch_result(token: &[u8; 32], request_id: u64) -> Vec<u8> {
    let mut buf = Vec::with_capacity(41);
    buf.extend_from_slice(token);
    buf.push(OP_FETCH_RESULT);
    buf.extend_from_slice(&request_id.to_le_bytes());
    buf
}

#[cfg(test)]
#[allow(dead_code)]
fn encode_req_dispatch(token: &[u8; 32], cwd: &str, args: &[String]) -> Vec<u8> {
    let mut cap = 33 + 4 + cwd.len() + 2;
    for a in args {
        cap += 4 + a.len();
    }
    let mut buf = Vec::with_capacity(cap);
    buf.extend_from_slice(token);
    buf.push(OP_DISPATCH);
    buf.extend_from_slice(&(cwd.len() as u32).to_le_bytes());
    buf.extend_from_slice(cwd.as_bytes());
    buf.extend_from_slice(&(args.len().min(u16::MAX as usize) as u16).to_le_bytes());
    for a in args.iter().take(u16::MAX as usize) {
        buf.extend_from_slice(&(a.len() as u32).to_le_bytes());
        buf.extend_from_slice(a.as_bytes());
    }
    buf
}

fn read_u16_cursor(src: &[u8], pos: &mut usize) -> Option<u16> {
    if *pos + 2 > src.len() {
        return None;
    }
    let v = u16::from_le_bytes([src[*pos], src[*pos + 1]]);
    *pos += 2;
    Some(v)
}

fn read_u32_cursor(src: &[u8], pos: &mut usize) -> Option<u32> {
    if *pos + 4 > src.len() {
        return None;
    }
    let v = u32::from_le_bytes([src[*pos], src[*pos + 1], src[*pos + 2], src[*pos + 3]]);
    *pos += 4;
    Some(v)
}

fn read_u64_cursor(src: &[u8], pos: &mut usize) -> Option<u64> {
    if *pos + 8 > src.len() {
        return None;
    }
    let v = u64::from_le_bytes([
        src[*pos],
        src[*pos + 1],
        src[*pos + 2],
        src[*pos + 3],
        src[*pos + 4],
        src[*pos + 5],
        src[*pos + 6],
        src[*pos + 7],
    ]);
    *pos += 8;
    Some(v)
}

fn read_str_u32_cursor<'a>(src: &'a [u8], pos: &mut usize) -> Option<&'a str> {
    let len = read_u32_cursor(src, pos)? as usize;
    if *pos + len > src.len() {
        return None;
    }
    let s = std::str::from_utf8(&src[*pos..*pos + len]).ok()?;
    *pos += len;
    Some(s)
}

fn encode_resp_ok(output: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + output.len());
    out.push(STATUS_OK);
    out.extend_from_slice(&(output.len() as u32).to_le_bytes());
    out.extend_from_slice(output.as_bytes());
    out
}

fn encode_resp_err(exit_code: u8, err: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(6 + err.len());
    out.push(STATUS_ERR);
    out.push(exit_code);
    out.extend_from_slice(&(err.len() as u32).to_le_bytes());
    out.extend_from_slice(err.as_bytes());
    out
}

fn encode_resp_unauthorized() -> Vec<u8> {
    let msg = b"unauthorized";
    let mut out = Vec::with_capacity(5 + msg.len());
    out.push(STATUS_UNAUTHORIZED);
    out.extend_from_slice(&(msg.len() as u32).to_le_bytes());
    out.extend_from_slice(msg);
    out
}

fn encode_resp_too_large(full_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(5);
    out.push(STATUS_TOO_LARGE);
    out.extend_from_slice(&(full_len as u32).to_le_bytes());
    out
}

#[derive(Debug, Clone)]
struct PingInfo {
    version: String,
    pid: u32,
    port: u16,
    udp_port: u16,
    idle_secs: u64,
    requests_served: u64,
    parse_cache_entries: u64,
    hot_cache_entries: u64,
    hot_cache_hits: u64,
    uptime_secs: u64,
    jqn_udp_requests: u64,
    jqn_stream_requests: u64,
    legacy_json_requests: u64,
}

fn encode_resp_ping(info: &PingInfo) -> Vec<u8> {
    let ver = info.version.as_bytes();
    let mut out = Vec::with_capacity(1 + 4 + 2 + 2 + 8 * 9 + 2 + ver.len());
    out.push(STATUS_PING_OK);
    out.extend_from_slice(&info.pid.to_le_bytes());
    out.extend_from_slice(&info.port.to_le_bytes());
    out.extend_from_slice(&info.udp_port.to_le_bytes());
    out.extend_from_slice(&info.idle_secs.to_le_bytes());
    out.extend_from_slice(&info.requests_served.to_le_bytes());
    out.extend_from_slice(&info.parse_cache_entries.to_le_bytes());
    out.extend_from_slice(&info.hot_cache_entries.to_le_bytes());
    out.extend_from_slice(&info.hot_cache_hits.to_le_bytes());
    out.extend_from_slice(&info.uptime_secs.to_le_bytes());
    out.extend_from_slice(&info.jqn_udp_requests.to_le_bytes());
    out.extend_from_slice(&info.jqn_stream_requests.to_le_bytes());
    out.extend_from_slice(&info.legacy_json_requests.to_le_bytes());
    out.extend_from_slice(&(ver.len().min(u16::MAX as usize) as u16).to_le_bytes());
    out.extend_from_slice(&ver[..ver.len().min(u16::MAX as usize)]);
    out
}

fn decode_resp_ping(payload: &[u8]) -> Option<PingInfo> {
    if payload.first().copied() != Some(STATUS_PING_OK) {
        return None;
    }
    let mut pos = 1usize;
    let pid = read_u32_cursor(payload, &mut pos)?;
    let port = read_u16_cursor(payload, &mut pos)?;
    let udp_port = read_u16_cursor(payload, &mut pos)?;
    let idle_secs = read_u64_cursor(payload, &mut pos)?;
    let requests_served = read_u64_cursor(payload, &mut pos)?;
    let parse_cache_entries = read_u64_cursor(payload, &mut pos)?;
    let hot_cache_entries = read_u64_cursor(payload, &mut pos)?;
    let hot_cache_hits = read_u64_cursor(payload, &mut pos)?;
    let uptime_secs = read_u64_cursor(payload, &mut pos)?;
    let jqn_udp_requests = read_u64_cursor(payload, &mut pos)?;
    let jqn_stream_requests = read_u64_cursor(payload, &mut pos)?;
    let legacy_json_requests = read_u64_cursor(payload, &mut pos)?;
    let ver_len = read_u16_cursor(payload, &mut pos)? as usize;
    if pos + ver_len > payload.len() {
        return None;
    }
    let version = std::str::from_utf8(&payload[pos..pos + ver_len])
        .ok()?
        .to_owned();
    Some(PingInfo {
        version,
        pid,
        port,
        udp_port,
        idle_secs,
        requests_served,
        parse_cache_entries,
        hot_cache_entries,
        hot_cache_hits,
        uptime_secs,
        jqn_udp_requests,
        jqn_stream_requests,
        legacy_json_requests,
    })
}

enum BinaryRpcReply {
    Ok(String),
    Err { exit_code: u8, message: String },
    TooLarge,
    Ping(PingInfo),
    Unauthorized,
}

fn decode_rpc_reply(payload: &[u8]) -> Result<BinaryRpcReply, String> {
    let status = *payload
        .first()
        .ok_or_else(|| "empty daemon response payload".to_owned())?;
    let mut pos = 1usize;
    match status {
        STATUS_OK => {
            let s = read_str_u32_cursor(payload, &mut pos)
                .ok_or_else(|| "malformed STATUS_OK payload".to_owned())?;
            Ok(BinaryRpcReply::Ok(s.to_owned()))
        }
        STATUS_ERR => {
            if pos >= payload.len() {
                return Err("truncated STATUS_ERR exit code".to_owned());
            }
            let exit_code = payload[pos];
            pos += 1;
            let s = read_str_u32_cursor(payload, &mut pos)
                .ok_or_else(|| "malformed STATUS_ERR message".to_owned())?;
            Ok(BinaryRpcReply::Err {
                exit_code,
                message: s.to_owned(),
            })
        }
        STATUS_TOO_LARGE => {
            let _full_len = read_u32_cursor(payload, &mut pos)
                .ok_or_else(|| "malformed STATUS_TOO_LARGE".to_owned())?;
            Ok(BinaryRpcReply::TooLarge)
        }
        STATUS_PING_OK => decode_resp_ping(payload)
            .map(BinaryRpcReply::Ping)
            .ok_or_else(|| "malformed STATUS_PING_OK".to_owned()),
        STATUS_UNAUTHORIZED => Ok(BinaryRpcReply::Unauthorized),
        other => Err(format!("unknown daemon reply status {other}")),
    }
}

// ============================================================================
// Daemon State File
// ============================================================================

#[derive(Debug, Clone)]
struct DaemonState {
    version: String,
    pid: u32,
    port: u16,
    udp_port: u16,
    uds_path: Option<String>,
    token: String,
    token_bytes: [u8; 32],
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

#[cfg(unix)]
fn uds_socket_path(pid: u32) -> PathBuf {
    let base = state_path();
    let parent = base.parent().unwrap_or_else(|| Path::new("/tmp"));
    parent.join(format!("qi-daemon-{pid}.sock"))
}

fn generate_token() -> Result<(String, [u8; 32]), CliError> {
    let rng = SystemRandom::new();
    let mut bytes = [0u8; 32];
    rng.fill(&mut bytes)
        .map_err(|_| CliError::InvalidProject("failed to generate daemon auth token".into()))?;
    let mut hex = String::with_capacity(64);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok((hex, bytes))
}

fn read_state() -> Option<DaemonState> {
    let text = fs::read_to_string(state_path()).ok()?;
    let val: Value = serde_json::from_str(&text).ok()?;
    let token = val["token"].as_str()?.to_owned();
    let token_bytes = decode_hex_token_32(&token)?;
    Some(DaemonState {
        version: val["version"].as_str()?.to_owned(),
        pid: val["pid"].as_u64()? as u32,
        port: val["port"].as_u64()? as u16,
        udp_port: val["udp_port"].as_u64().unwrap_or(0) as u16,
        uds_path: val["uds_path"].as_str().map(ToOwned::to_owned),
        token,
        token_bytes,
        idle_secs: val["idle_secs"].as_u64().unwrap_or(DEFAULT_IDLE_SECS),
    })
}

fn protocol_list(has_uds: bool) -> Vec<&'static str> {
    let mut list = vec!["jqn1-udp", "jqn1-stream", "tcp-json"];
    if has_uds {
        list.insert(0, "jqn1-uds");
    }
    list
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
        "udp_port": state.udp_port,
        "uds_path": state.uds_path,
        "protocols": protocol_list(state.uds_path.is_some()),
        "token": state.token,
        "idle_secs": state.idle_secs,
    })
    .to_string();
    let tmp = path.with_extension(format!("{}.tmp", state.pid));
    fs::write(&tmp, body)
        .map_err(|e| CliError::InvalidProject(format!("cannot write daemon state: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path)
        .map_err(|e| CliError::InvalidProject(format!("cannot commit daemon state: {e}")))?;
    Ok(())
}

fn cleanup_own_state(my_pid: u32, uds_path: Option<&Path>) {
    if let Some(uds) = uds_path {
        let _ = fs::remove_file(uds);
    }
    if let Some(current) = read_state() {
        if current.pid == my_pid {
            let _ = fs::remove_file(state_path());
        }
    }
}

// ============================================================================
// Client Transport Layer (JQN1 UDP Primary + JQN1 Stream Fallback)
// ============================================================================

fn send_jqn_udp(
    udp_port: u16,
    pkt_type: u16,
    payload: &[u8],
    timeout: Duration,
) -> Result<BinaryRpcReply, String> {
    if payload.len() > JQN_UDP_MAX_PAYLOAD {
        return Ok(BinaryRpcReply::TooLarge);
    }
    let seq = CLIENT_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut wire = Vec::with_capacity(JQN_HDR_BYTES + payload.len());
    jqn_pack_into(&mut wire, pkt_type, JQN_CHAN_UDP, seq, payload);

    let sock = UdpSocket::bind(("127.0.0.1", 0)).map_err(|e| format!("udp bind failed: {e}"))?;
    // Cap UDP wait strictly to <= 1.5s so a dropped datagram can NEVER cause a 120s silent hang.
    let bounded_timeout = timeout.min(UDP_FAST_RECV_TIMEOUT);
    let _ = sock.set_read_timeout(Some(bounded_timeout));
    let _ = sock.set_write_timeout(Some(Duration::from_secs(2)));
    let target = SocketAddr::from(([127, 0, 0, 1], udp_port));
    sock.send_to(&wire, target)
        .map_err(|e| format!("udp send failed: {e}"))?;

    let mut rbuf = vec![0u8; 65_535];
    let (n, _from) = sock
        .recv_from(&mut rbuf)
        .map_err(|e| format!("udp recv failed: {e}"))?;
    let (rseq, rpay) = jqn_verify_packet(&rbuf[..n]).map_err(|e| e.to_owned())?;
    if rseq != seq {
        return Err(format!("udp seq mismatch: expected {seq}, got {rseq}"));
    }
    decode_rpc_reply(rpay)
}

fn jqn_exchange_stream<S: Read + Write>(
    stream: &mut S,
    pkt_type: u16,
    payload: &[u8],
) -> Result<BinaryRpcReply, String> {
    let seq = CLIENT_SEQ.fetch_add(1, Ordering::Relaxed);
    let mut wire = Vec::with_capacity(JQN_HDR_BYTES + payload.len());
    jqn_pack_into(&mut wire, pkt_type, JQN_CHAN_STREAM, seq, payload);
    stream
        .write_all(&wire)
        .map_err(|e| format!("stream write failed: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("stream flush failed: {e}"))?;

    let mut hdr = [0u8; JQN_HDR_BYTES];
    stream
        .read_exact(&mut hdr)
        .map_err(|e| format!("stream read header failed: {e}"))?;
    let pay_len = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]) as usize;
    if pay_len > JQN_STREAM_MAX_PAYLOAD {
        return Err(format!("daemon reply too large ({pay_len} bytes)"));
    }
    let mut full = vec![0u8; JQN_HDR_BYTES + pay_len];
    full[..JQN_HDR_BYTES].copy_from_slice(&hdr);
    if pay_len > 0 {
        stream
            .read_exact(&mut full[JQN_HDR_BYTES..])
            .map_err(|e| format!("stream read payload failed: {e}"))?;
    }
    let (rseq, rpay) = jqn_verify_packet(&full).map_err(|e| e.to_owned())?;
    if rseq != seq {
        return Err(format!("stream seq mismatch: expected {seq}, got {rseq}"));
    }
    decode_rpc_reply(rpay)
}

fn send_jqn_stream(
    state: &DaemonState,
    pkt_type: u16,
    payload: &[u8],
    timeout: Duration,
) -> Result<BinaryRpcReply, String> {
    #[cfg(unix)]
    if let Some(ref uds) = state.uds_path {
        if let Ok(mut ustream) = std::os::unix::net::UnixStream::connect(uds) {
            let _ = ustream.set_read_timeout(Some(timeout));
            let _ = ustream.set_write_timeout(Some(Duration::from_secs(2)));
            return jqn_exchange_stream(&mut ustream, pkt_type, payload);
        }
    }
    let addr = SocketAddr::from(([127, 0, 0, 1], state.port));
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500))
        .map_err(|e| format!("connect failed: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    jqn_exchange_stream(&mut stream, pkt_type, payload)
}

fn send_jqn_rpc(
    state: &DaemonState,
    pkt_type: u16,
    payload: &[u8],
    timeout: Duration,
) -> Result<BinaryRpcReply, String> {
    // Primary reliable JQN1 stream transport (`AF_UNIX` on Unix, `TCP_NODELAY` on Windows):
    // eliminates loopback UDP silent hangs, 60 KiB MTU truncation, and AF_UNIX hijacking.
    // Opt-in UDP primary (for JQN1 UDP diagnostics) is only used if `QI_DAEMON_PREFER_UDP=1`.
    let prefer_udp = std::env::var("QI_DAEMON_PREFER_UDP")
        .is_ok_and(|v| v.trim() == "1");
    if prefer_udp && state.udp_port != 0 && payload.len() <= JQN_UDP_MAX_PAYLOAD {
        match send_jqn_udp(state.udp_port, pkt_type, payload, timeout) {
            Ok(BinaryRpcReply::TooLarge) => {
                // If this was an idempotent OP_DISPATCH_V2, fetch cached result over stream
                // without re-executing the command!
                if payload.len() >= 41 && payload[32] == OP_DISPATCH_V2 {
                    let req_id = u64::from_le_bytes([
                        payload[33], payload[34], payload[35], payload[36],
                        payload[37], payload[38], payload[39], payload[40],
                    ]);
                    let fetch = encode_req_fetch_result(&state.token_bytes, req_id);
                    return send_jqn_stream(state, JQN_PKT_DATA, &fetch, timeout);
                }
                return send_jqn_stream(state, pkt_type, payload, timeout);
            }
            Ok(reply) => return Ok(reply),
            Err(_) => {}
        }
    }
    send_jqn_stream(state, pkt_type, payload, timeout)
}

fn ping_live() -> Option<(DaemonState, PingInfo)> {
    let state = read_state()?;
    if state.version != env!("CARGO_PKG_VERSION") {
        return None;
    }
    let req = encode_req_simple(&state.token_bytes, OP_PING);
    match send_jqn_rpc(&state, JQN_PKT_CTRL, &req, Duration::from_millis(800)) {
        Ok(BinaryRpcReply::Ping(info)) => Some((state, info)),
        _ => None,
    }
}

// ============================================================================
// Public CLI Dispatch (`qi daemon ...` & `--daemon`)
// ============================================================================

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
                "udp_port": state.udp_port,
                "protocols": protocol_list(state.uds_path.is_some()),
                "idle_secs": state.idle_secs,
                "version": state.version,
                "requests_served": info.requests_served,
            })
            .to_string());
        }
        return Ok(format!(
            "qi daemon already running (pid {}, JQN1 UDP 127.0.0.1:{} + Stream 127.0.0.1:{}, idle auto-exit {}s)",
            state.pid, state.udp_port, state.port, state.idle_secs
        ));
    }
    let state = spawn_detached(idle_secs)?;
    if as_json {
        return Ok(json!({
            "running": true,
            "already_running": false,
            "pid": state.pid,
            "port": state.port,
            "udp_port": state.udp_port,
            "protocols": protocol_list(state.uds_path.is_some()),
            "idle_secs": state.idle_secs,
            "version": state.version,
        })
        .to_string());
    }
    Ok(format!(
        "qi daemon started (pid {}, JQN1 UDP 127.0.0.1:{} + Stream 127.0.0.1:{}, idle auto-exit {}s)",
        state.pid, state.udp_port, state.port, state.idle_secs
    ))
}

fn spawn_detached(idle_secs: u64) -> Result<DaemonState, CliError> {
    let exe = std::env::current_exe()
        .map_err(|e| CliError::InvalidProject(format!("cannot locate qi executable: {e}")))?;
    #[cfg(windows)]
    {
        use std::io::IsTerminal;
        use std::os::windows::process::CommandExt;
        // Native Win32 detached daemon spawn (zero unsafe!):
        // - When stdout/stderr are NOT captured pipes (normal interactive CLI use),
        //   launch directly via Win32 CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW
        //   in ~20ms (ZERO powershell.exe overhead!).
        // - When stdout/stderr ARE redirected pipes (e.g., CI / subprocess capture),
        //   Rust std::process::Command sets bInheritHandles=TRUE which leaks capture
        //   pipe handles into the daemon; use Start-Process (ShellExecuteExW,
        //   bInheritHandles=FALSE) so the parent's pipe closes immediately without hanging.
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let pipes_captured =
            !io::stdout().is_terminal() || !io::stderr().is_terminal();
        if !pipes_captured {
            let mut cmd = Command::new(&exe);
            cmd.arg("daemon")
                .arg("serve")
                .arg("--idle-secs")
                .arg(idle_secs.to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
            let _child = cmd.spawn().map_err(|e| {
                CliError::InvalidProject(format!("failed to start qi daemon: {e}"))
            })?;
        } else {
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
            if !matches!(launched, Ok(st) if st.success()) {
                let mut cmd = Command::new(&exe);
                cmd.arg("daemon")
                    .arg("serve")
                    .arg("--idle-secs")
                    .arg(idle_secs.to_string())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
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
                "udp_port": state.udp_port,
                "uds_path": state.uds_path,
                "protocols": protocol_list(state.uds_path.is_some()),
                "version": state.version,
                "idle_secs": state.idle_secs,
                "requests_served": info.requests_served,
                "jqn_udp_requests": info.jqn_udp_requests,
                "jqn_stream_requests": info.jqn_stream_requests,
                "legacy_json_requests": info.legacy_json_requests,
                "parse_cache_entries": info.parse_cache_entries,
                "hot_cache_entries": info.hot_cache_entries,
                "hot_cache_hits": info.hot_cache_hits,
                "uptime_secs": info.uptime_secs,
            })
            .to_string());
        }
        return Ok(format!(
            "qi daemon running (pid {}, JQN1 UDP :{} + Stream :{}, served {}, hot_slots {} / hits {}, ast_cache {}, idle_exit {}s)",
            state.pid,
            state.udp_port,
            state.port,
            info.requests_served,
            info.hot_cache_entries,
            info.hot_cache_hits,
            info.parse_cache_entries,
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
    let req = encode_req_simple(&state.token_bytes, OP_STOP);
    let _ = send_jqn_rpc(&state, JQN_PKT_CTRL, &req, Duration::from_secs(2));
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
/// `qi check --daemon ...`) to the local daemon in a SINGLE RTT over reliable
/// `JQN1` binary stream (`AF_UNIX` / `TCP_NODELAY`) with idempotent `request_id`
/// (zero redundant pre-ping RTT, zero double execution on retries), auto-starting
/// the daemon only when absent or unreachable.
pub(crate) fn forward_cli(args: &[String]) -> Result<String, CliError> {
    let cwd = std::env::current_dir()
        .map_err(|e| CliError::InvalidProject(format!("cannot read cwd: {e}")))?;
    let cwd_str = cwd.to_string_lossy();
    let req_id = next_request_id();

    let reply = if let Some(state) = read_state().filter(|s| s.version == env!("CARGO_PKG_VERSION")) {
        let payload = encode_req_dispatch_v2(&state.token_bytes, req_id, &cwd_str, args);
        match send_jqn_rpc(&state, JQN_PKT_DATA, &payload, Duration::from_secs(120)) {
            Ok(r) => Ok(r),
            Err(_) => {
                // Stale state file or daemon exited — respawn cleanly once.
                let fresh = spawn_detached(DEFAULT_IDLE_SECS)?;
                let fresh_payload = encode_req_dispatch_v2(&fresh.token_bytes, req_id, &cwd_str, args);
                send_jqn_rpc(&fresh, JQN_PKT_DATA, &fresh_payload, Duration::from_secs(120))
            }
        }
    } else {
        let fresh = spawn_detached(DEFAULT_IDLE_SECS)?;
        let fresh_payload = encode_req_dispatch_v2(&fresh.token_bytes, req_id, &cwd_str, args);
        send_jqn_rpc(&fresh, JQN_PKT_DATA, &fresh_payload, Duration::from_secs(120))
    };

    match reply {
        Ok(BinaryRpcReply::Ok(output)) => Ok(output),
        Ok(BinaryRpcReply::Err { exit_code, message }) => {
            if exit_code == 2 {
                Err(CliError::Usage(message))
            } else {
                Err(CliError::Diagnostics { rendered: message })
            }
        }
        Ok(BinaryRpcReply::Unauthorized) => Err(CliError::InvalidProject(
            "qi daemon rejected auth token".into(),
        )),
        Ok(BinaryRpcReply::Ping(_) | BinaryRpcReply::TooLarge) => Err(
            CliError::InvalidProject("unexpected reply from qi daemon".into()),
        ),
        Err(e) => Err(CliError::InvalidProject(format!(
            "qi daemon request failed: {e}"
        ))),
    }
}

// ============================================================================
// Daemon Server Core (Multi-Transport: JQN1 UDP + JQN1 Keep-Alive + Legacy JSON)
// ============================================================================

struct CachedReply {
    encoded: Arc<Vec<u8>>,
    created: Instant,
}

#[derive(Default)]
struct IdempotentResultCache {
    entries: HashMap<u64, CachedReply>,
    order: VecDeque<u64>,
    total_bytes: usize,
}

impl IdempotentResultCache {
    fn prune_expired(&mut self) {
        let now = Instant::now();
        while let Some(&front) = self.order.front() {
            let expired = self
                .entries
                .get(&front)
                .is_none_or(|e| now.duration_since(e.created) >= RESULT_CACHE_TTL);
            if expired {
                self.order.pop_front();
                if let Some(old) = self.entries.remove(&front) {
                    self.total_bytes = self.total_bytes.saturating_sub(old.encoded.len());
                }
            } else {
                break;
            }
        }
    }

    fn get(&mut self, req_id: u64) -> Option<Arc<Vec<u8>>> {
        self.prune_expired();
        self.entries.get(&req_id).map(|e| Arc::clone(&e.encoded))
    }

    fn put(&mut self, req_id: u64, encoded: Arc<Vec<u8>>) {
        self.prune_expired();
        if encoded.len() > MAX_RESULT_CACHE_BYTES {
            return;
        }
        if let Some(prev) = self.entries.remove(&req_id) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.encoded.len());
        }
        while self.entries.len() >= MAX_RESULT_CACHE_ENTRIES
            || self.total_bytes + encoded.len() > MAX_RESULT_CACHE_BYTES
        {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(old) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(old.encoded.len());
            }
        }
        self.total_bytes += encoded.len();
        self.entries.insert(
            req_id,
            CachedReply {
                encoded,
                created: Instant::now(),
            },
        );
        self.order.push_back(req_id);
    }
}

struct DaemonCore {
    token_hex: String,
    token_bytes: [u8; 32],
    pid: u32,
    tcp_port: u16,
    udp_port: u16,
    #[cfg(unix)]
    uds_path: Option<PathBuf>,
    idle_secs: u64,
    started: Instant,
    last_activity_ms: AtomicU64,
    in_flight: AtomicUsize,
    active_stream_clients: AtomicUsize,
    active_udp_workers: AtomicUsize,
    shutting_down: AtomicBool,
    requests_served: AtomicU64,
    jqn_udp_requests: AtomicU64,
    jqn_stream_requests: AtomicU64,
    legacy_json_requests: AtomicU64,
    cwd_lock: Mutex<()>,
    result_cache: Mutex<IdempotentResultCache>,
}

struct InFlightGuard<'a>(&'a DaemonCore);

impl<'a> InFlightGuard<'a> {
    fn enter(core: &'a DaemonCore) -> Self {
        core.in_flight.fetch_add(1, Ordering::SeqCst);
        core.touch();
        Self(core)
    }
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        self.0.touch();
        self.0.in_flight.fetch_sub(1, Ordering::SeqCst);
    }
}

struct StreamClientGuard<'a>(&'a DaemonCore);

impl Drop for StreamClientGuard<'_> {
    fn drop(&mut self) {
        self.0.active_stream_clients.fetch_sub(1, Ordering::SeqCst);
    }
}

impl DaemonCore {
    fn touch(&self) {
        self.last_activity_ms
            .store(self.started.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    fn ping_info(&self) -> PingInfo {
        let (hot_entries, hot_hits, _hot_misses) = crate::cache::hot_cache_stats();
        PingInfo {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: self.pid,
            port: self.tcp_port,
            udp_port: self.udp_port,
            idle_secs: self.idle_secs,
            requests_served: self.requests_served.load(Ordering::Relaxed),
            parse_cache_entries: qi_frontend::parse_cache_len() as u64,
            hot_cache_entries: hot_entries as u64,
            hot_cache_hits: hot_hits,
            uptime_secs: self.started.elapsed().as_secs(),
            jqn_udp_requests: self.jqn_udp_requests.load(Ordering::Relaxed),
            jqn_stream_requests: self.jqn_stream_requests.load(Ordering::Relaxed),
            legacy_json_requests: self.legacy_json_requests.load(Ordering::Relaxed),
        }
    }

    fn trigger_shutdown(&self) {
        if !self.shutting_down.swap(true, Ordering::SeqCst) {
            self.wake_listeners();
        }
    }

    fn wake_listeners(&self) {
        let _ = TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], self.tcp_port)),
            Duration::from_millis(150),
        );
        if let Ok(sock) = UdpSocket::bind(("127.0.0.1", 0)) {
            let _ = sock.send_to(&[0u8], SocketAddr::from(([127, 0, 0, 1], self.udp_port)));
        }
        #[cfg(unix)]
        if let Some(ref uds) = self.uds_path {
            let _ = std::os::unix::net::UnixStream::connect(uds);
        }
    }

    /// Executes a CLI request inside the daemon. Standalone single-file `run`
    /// and `check` resolve paths relative to `cwd` without mutating process CWD,
    /// enabling true lock-free multi-core concurrency across simultaneous clients.
    fn execute_command(&self, cwd: &str, raw_args: &[String]) -> Result<String, (u8, String)> {
        let mut args = Vec::with_capacity(raw_args.len());
        for s in raw_args {
            if s != "--daemon" {
                args.push(s.clone());
            }
        }
        if matches!(
            args.first().map(String::as_str),
            Some("daemon" | "lsp" | "dap" | "repl" | "mcp")
        ) {
            return Err((2, "nested interactive/daemon command not allowed".to_owned()));
        }

        // Lock-free CWD-independent fast paths for standalone `.qi` files:
        if let Some((file_arg, options)) = crate::parse_standalone_run_for_daemon(&args) {
            let resolved = resolve_against_cwd(cwd, &file_arg);
            let display = file_arg.replace('\\', "/");
            return crate::run_single_file_resolved(&resolved, &display, options)
                .map_err(|err| (err.exit_code(), err.render()));
        }
        if let Some((file_arg, as_json)) = parse_standalone_check_for_daemon(&args) {
            let resolved = resolve_against_cwd(cwd, &file_arg);
            let display = file_arg.replace('\\', "/");
            let outcome = if as_json {
                crate::commands::check_json_file_resolved(&resolved, &display)
            } else {
                crate::check_single_file_resolved(&resolved, &display)
            };
            return outcome.map_err(|err| (err.exit_code(), err.render()));
        }

        // Project-level commands (`qi run`, `qi test`, `qi replay`, `qi build`, `qi audit`)
        // synchronize process CWD cleanly so concurrent clients never race.
        let _guard = self
            .cwd_lock
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let prev_cwd = std::env::current_dir().ok();
        if let Err(e) = std::env::set_current_dir(cwd) {
            return Err((1, format!("cannot enter `{cwd}`: {e}")));
        }
        let outcome = crate::dispatch(&args);
        if let Some(prev) = prev_cwd {
            let _ = std::env::set_current_dir(prev);
        }
        outcome.map_err(|err| (err.exit_code(), err.render()))
    }

    /// Handles one verified JQN1 binary payload. Returns `(reply_payload, should_stop)`.
    fn handle_jqn_payload(&self, payload: &[u8], is_udp: bool) -> (Vec<u8>, bool) {
        if payload.len() < 33 || !ct_eq_32(&payload[..32], &self.token_bytes) {
            return (encode_resp_unauthorized(), false);
        }
        let _inflight = InFlightGuard::enter(self);
        let op = payload[32];
        match op {
            OP_PING => (encode_resp_ping(&self.ping_info()), false),
            OP_STOP => (encode_resp_ok("stopping"), true),
            OP_FETCH_RESULT => {
                let mut pos = 33usize;
                let Some(req_id) = read_u64_cursor(payload, &mut pos) else {
                    return (encode_resp_err(2, "malformed OP_FETCH_RESULT request_id"), false);
                };
                let cached = self
                    .result_cache
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(req_id);
                match cached {
                    Some(enc) => {
                        if is_udp && enc.len() > JQN_UDP_MAX_PAYLOAD {
                            (encode_resp_too_large(enc.len()), false)
                        } else {
                            ((*enc).clone(), false)
                        }
                    }
                    None => (encode_resp_err(1, "cached result expired or unknown"), false),
                }
            }
            OP_DISPATCH | OP_DISPATCH_V2 => {
                let mut pos = 33usize;
                let req_id_opt = if op == OP_DISPATCH_V2 {
                    let Some(id) = read_u64_cursor(payload, &mut pos) else {
                        return (encode_resp_err(2, "malformed binary dispatch request_id"), false);
                    };
                    Some(id)
                } else {
                    None
                };
                if let Some(req_id) = req_id_opt {
                    if let Some(cached) = self
                        .result_cache
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .get(req_id)
                    {
                        return if is_udp && cached.len() > JQN_UDP_MAX_PAYLOAD {
                            (encode_resp_too_large(cached.len()), false)
                        } else {
                            ((*cached).clone(), false)
                        };
                    }
                }
                let Some(cwd) = read_str_u32_cursor(payload, &mut pos) else {
                    return (encode_resp_err(2, "malformed binary dispatch cwd"), false);
                };
                let Some(argc) = read_u16_cursor(payload, &mut pos) else {
                    return (encode_resp_err(2, "malformed binary dispatch argc"), false);
                };
                let mut args = Vec::with_capacity(argc as usize);
                for _ in 0..argc {
                    let Some(arg) = read_str_u32_cursor(payload, &mut pos) else {
                        return (encode_resp_err(2, "malformed binary dispatch arg"), false);
                    };
                    args.push(arg.to_owned());
                }
                self.requests_served.fetch_add(1, Ordering::Relaxed);
                if is_udp {
                    self.jqn_udp_requests.fetch_add(1, Ordering::Relaxed);
                } else {
                    self.jqn_stream_requests.fetch_add(1, Ordering::Relaxed);
                }
                let encoded = match self.execute_command(cwd, &args) {
                    Ok(output) => encode_resp_ok(&output),
                    Err((code, msg)) => encode_resp_err(code, &msg),
                };
                if let Some(req_id) = req_id_opt {
                    self.result_cache
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .put(req_id, Arc::new(encoded.clone()));
                }
                if is_udp && encoded.len() > JQN_UDP_MAX_PAYLOAD {
                    (encode_resp_too_large(encoded.len()), false)
                } else {
                    (encoded, false)
                }
            }
            _ => (encode_resp_err(2, "unknown JQN1 opcode"), false),
        }
    }
}

fn resolve_against_cwd(cwd: &str, file_arg: &str) -> PathBuf {
    let p = Path::new(file_arg);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        Path::new(cwd).join(p)
    }
}

fn parse_standalone_check_for_daemon(args: &[String]) -> Option<(String, bool)> {
    match args {
        [cmd, file] if cmd == "check" && crate::is_qi_file_arg(file) => {
            Some((file.clone(), false))
        }
        [cmd, file, flag]
            if cmd == "check" && crate::is_qi_file_arg(file) && flag == "--json" =>
        {
            Some((file.clone(), true))
        }
        [cmd, flag, file]
            if cmd == "check" && flag == "--json" && crate::is_qi_file_arg(file) =>
        {
            Some((file.clone(), true))
        }
        _ => None,
    }
}

fn run_udp_loop(sock: UdpSocket, core: Arc<DaemonCore>) {
    let mut rbuf = vec![0u8; 65_535];
    let mut wbuf = Vec::with_capacity(4096);
    loop {
        if core.shutting_down.load(Ordering::SeqCst) {
            break;
        }
        match sock.recv_from(&mut rbuf) {
            Ok((n, peer)) => {
                if core.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                if n < JQN_HDR_BYTES {
                    continue;
                }
                match jqn_verify_packet(&rbuf[..n]) {
                    Ok((seq, pay)) => {
                        let is_heavy = pay.len() >= 33
                            && matches!(pay[32], OP_DISPATCH | OP_DISPATCH_V2);
                        if is_heavy {
                            // Offload heavy command execution to a bounded worker thread
                            // so slow requests NEVER block UDP pings or fast parallel queries!
                            if core.active_udp_workers.fetch_add(1, Ordering::SeqCst)
                                < MAX_UDP_WORKERS
                            {
                                if let Ok(reply_sock) = sock.try_clone() {
                                    let owned_pay = pay.to_vec();
                                    let c = Arc::clone(&core);
                                    std::thread::spawn(move || {
                                        let (rep, stop) = c.handle_jqn_payload(&owned_pay, true);
                                        let mut out = Vec::with_capacity(JQN_HDR_BYTES + rep.len());
                                        jqn_pack_into(&mut out, JQN_PKT_DATA, JQN_CHAN_UDP, seq, &rep);
                                        let _ = reply_sock.send_to(&out, peer);
                                        c.active_udp_workers.fetch_sub(1, Ordering::SeqCst);
                                        if stop {
                                            c.trigger_shutdown();
                                        }
                                    });
                                    continue;
                                }
                            }
                            core.active_udp_workers.fetch_sub(1, Ordering::SeqCst);
                        }
                        let (rep, stop) = core.handle_jqn_payload(pay, true);
                        jqn_pack_into(&mut wbuf, JQN_PKT_DATA, JQN_CHAN_UDP, seq, &rep);
                        let _ = sock.send_to(&wbuf, peer);
                        if stop {
                            core.trigger_shutdown();
                            break;
                        }
                    }
                    Err(msg) => {
                        let seq = u32::from_le_bytes([rbuf[8], rbuf[9], rbuf[10], rbuf[11]]);
                        let rep = encode_resp_err(2, msg);
                        jqn_pack_into(&mut wbuf, JQN_PKT_DATA, JQN_CHAN_UDP, seq, &rep);
                        let _ = sock.send_to(&wbuf, peer);
                    }
                }
            }
            Err(e) => {
                if core.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                match e.kind() {
                    // On Windows, closed client UDP sockets can trigger WSAECONNRESET (10054)
                    // on the server's next recv_from; safely ignore and keep serving.
                    io::ErrorKind::ConnectionReset
                    | io::ErrorKind::WouldBlock
                    | io::ErrorKind::TimedOut
                    | io::ErrorKind::Interrupted => continue,
                    _ => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        }
    }
}

fn serve_jqn_keepalive_stream<S: Read + Write>(
    stream: &mut S,
    initial: &[u8],
    core: &DaemonCore,
    set_read_timeout: impl Fn(&S, Option<Duration>),
) {
    // Set read timeout ONCE before entering the keep-alive loop:
    // 1 single `recv()` syscall reads the entire JQN1 header+payload for normal
    // frames (zero per-request `setsockopt`, zero split 1-byte reads).
    set_read_timeout(stream, Some(Duration::from_millis(500)));
    let mut rx_buf = vec![0u8; 65_536];
    let mut rx_len = initial.len();
    if rx_len > rx_buf.len() {
        rx_buf.resize(rx_len, 0);
    }
    rx_buf[..rx_len].copy_from_slice(initial);
    let mut wbuf = Vec::with_capacity(4096);
    let mut last_frame = Instant::now();
    let max_conn_idle = Duration::from_secs(core.idle_secs.max(10));

    loop {
        if core.shutting_down.load(Ordering::SeqCst) {
            break;
        }
        // Fill until we have at least the 24-byte JQN1 header.
        while rx_len < JQN_HDR_BYTES {
            if rx_buf.len() - rx_len < 4096 {
                let new_cap = (rx_buf.len() * 2).min(JQN_HDR_BYTES + JQN_STREAM_MAX_PAYLOAD);
                rx_buf.resize(new_cap, 0);
            }
            match stream.read(&mut rx_buf[rx_len..]) {
                Ok(0) => return, // clean client EOF
                Ok(n) => {
                    rx_len += n;
                    last_frame = Instant::now();
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    if core.shutting_down.load(Ordering::SeqCst) {
                        return;
                    }
                    if rx_len == 0 && last_frame.elapsed() >= max_conn_idle {
                        return;
                    }
                    if rx_len > 0 && last_frame.elapsed() >= Duration::from_secs(5) {
                        return;
                    }
                    continue;
                }
                Err(_) => return,
            }
        }

        let magic = u32::from_le_bytes([rx_buf[0], rx_buf[1], rx_buf[2], rx_buf[3]]);
        if magic != JQN_MAGIC {
            let reply = encode_resp_err(2, "bad JQN1 magic on stream");
            jqn_pack_into(&mut wbuf, JQN_PKT_DATA, JQN_CHAN_STREAM, 0, &reply);
            let _ = stream.write_all(&wbuf);
            let _ = stream.flush();
            return;
        }
        let pay_len = u32::from_le_bytes([rx_buf[16], rx_buf[17], rx_buf[18], rx_buf[19]]) as usize;
        if pay_len > JQN_STREAM_MAX_PAYLOAD {
            let reply = encode_resp_err(2, "JQN1 stream frame exceeds 16 MiB limit");
            jqn_pack_into(&mut wbuf, JQN_PKT_DATA, JQN_CHAN_STREAM, 0, &reply);
            let _ = stream.write_all(&wbuf);
            let _ = stream.flush();
            return;
        }
        let frame_len = JQN_HDR_BYTES + pay_len;
        if rx_buf.len() < frame_len {
            rx_buf.resize(frame_len, 0);
        }
        while rx_len < frame_len {
            match stream.read(&mut rx_buf[rx_len..]) {
                Ok(0) => return,
                Ok(n) => {
                    rx_len += n;
                    last_frame = Instant::now();
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    if core.shutting_down.load(Ordering::SeqCst)
                        || last_frame.elapsed() >= Duration::from_secs(5)
                    {
                        return;
                    }
                    continue;
                }
                Err(_) => return,
            }
        }

        let (seq, reply_payload, should_stop) = match jqn_verify_packet(&rx_buf[..frame_len]) {
            Ok((seq, pay)) => {
                let (rep, stop) = core.handle_jqn_payload(pay, false);
                (seq, rep, stop)
            }
            Err(msg) => {
                let seq = u32::from_le_bytes([rx_buf[8], rx_buf[9], rx_buf[10], rx_buf[11]]);
                (seq, encode_resp_err(2, msg), false)
            }
        };

        // Shift any pipelined bytes for the next frame to index 0.
        if rx_len > frame_len {
            rx_buf.copy_within(frame_len..rx_len, 0);
            rx_len -= frame_len;
        } else {
            rx_len = 0;
        }

        jqn_pack_into(&mut wbuf, JQN_PKT_DATA, JQN_CHAN_STREAM, seq, &reply_payload);
        if stream.write_all(&wbuf).is_err() || stream.flush().is_err() {
            return;
        }
        if should_stop {
            core.trigger_shutdown();
            return;
        }
    }
}

fn serve_legacy_json_stream(stream: TcpStream, prefix: &[u8], core: &DaemonCore) {
    let _inflight = InFlightGuard::enter(core);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut reader = BufReader::new(stream);
    let mut raw_bytes = prefix.to_vec();
    if !raw_bytes.contains(&b'\n') {
        let mut line = Vec::new();
        if let Ok(n) = reader.read_until(b'\n', &mut line) {
            if n == 0 || raw_bytes.len() + n > MAX_JSON_REQUEST_BYTES {
                return;
            }
            raw_bytes.extend_from_slice(&line);
        } else {
            return;
        }
    }
    let mut stream = reader.into_inner();
    let Ok(raw_str) = std::str::from_utf8(&raw_bytes) else {
        return;
    };
    let parsed: Result<Value, _> = serde_json::from_str(raw_str.trim());
    let (reply, should_stop) = match parsed {
        Err(e) => (json!({"ok": false, "error": format!("bad json: {e}")}), false),
        Ok(req) => {
            let tok_ok = req["token"]
                .as_str()
                .and_then(decode_hex_token_32)
                .is_some_and(|tb| ct_eq_32(&tb, &core.token_bytes))
                || req["token"].as_str() == Some(core.token_hex.as_str());
            if !tok_ok {
                (json!({"ok": false, "error": "unauthorized"}), false)
            } else {
                match req["cmd"].as_str() {
                    Some("ping") => {
                        let info = core.ping_info();
                        (
                            json!({
                                "ok": true,
                                "version": info.version,
                                "pid": info.pid,
                                "port": info.port,
                                "udp_port": info.udp_port,
                                "idle_secs": info.idle_secs,
                                "requests_served": info.requests_served,
                                "parse_cache_entries": info.parse_cache_entries,
                                "hot_cache_entries": info.hot_cache_entries,
                                "hot_cache_hits": info.hot_cache_hits,
                                "uptime_secs": info.uptime_secs,
                            }),
                            false,
                        )
                    }
                    Some("stop") => (json!({"ok": true, "message": "stopping"}), true),
                    Some("dispatch") => {
                        core.requests_served.fetch_add(1, Ordering::Relaxed);
                        core.legacy_json_requests.fetch_add(1, Ordering::Relaxed);
                        let reply = handle_legacy_json_dispatch(core, &req);
                        (reply, false)
                    }
                    _ => (
                        json!({"ok": false, "error": "unknown daemon command"}),
                        false,
                    ),
                }
            }
        }
    };
    let mut out = reply.to_string();
    out.push('\n');
    let _ = stream.write_all(out.as_bytes());
    let _ = stream.flush();
    if should_stop {
        core.trigger_shutdown();
    }
}

fn handle_legacy_json_dispatch(core: &DaemonCore, req: &Value) -> Value {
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
        args.push(s.to_owned());
    }
    match core.execute_command(cwd, &args) {
        Ok(output) => json!({"ok": true, "output": output}),
        Err((code, rendered)) => json!({
            "ok": false,
            "exit_code": code,
            "error": rendered,
        }),
    }
}

fn handle_tcp_connection(mut stream: TcpStream, core: Arc<DaemonCore>) {
    let _client_guard = StreamClientGuard(&core);
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));

    let mut init_buf = [0u8; 4096];
    let mut got = 0usize;
    while got < 4 {
        match stream.read(&mut init_buf[got..]) {
            Ok(0) => break,
            Ok(n) => {
                got += n;
                if init_buf[0] != b'J' && init_buf[..got].contains(&b'\n') {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    if got == 0 {
        return;
    }
    if got >= 4 && &init_buf[..4] == b"JQN1" {
        serve_jqn_keepalive_stream(&mut stream, &init_buf[..got], &core, |s, t| {
            let _ = s.set_read_timeout(t);
        });
    } else {
        serve_legacy_json_stream(stream, &init_buf[..got], &core);
    }
}

fn cmd_serve(args: &[String]) -> Result<String, CliError> {
    let (idle_secs, _) = parse_idle_secs(args)?;
    let tcp_listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| CliError::InvalidProject(format!("cannot bind loopback TCP port: {e}")))?;
    let tcp_port = tcp_listener
        .local_addr()
        .map_err(|e| CliError::InvalidProject(e.to_string()))?
        .port();

    let udp_socket = UdpSocket::bind(("127.0.0.1", 0))
        .map_err(|e| CliError::InvalidProject(format!("cannot bind loopback UDP port: {e}")))?;
    let udp_port = udp_socket
        .local_addr()
        .map_err(|e| CliError::InvalidProject(e.to_string()))?
        .port();

    let my_pid = std::process::id();
    let (token_hex, token_bytes) = generate_token()?;

    #[cfg(unix)]
    let (uds_listener, uds_path) = {
        let path = uds_socket_path(my_pid);
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(&path);
        match std::os::unix::net::UnixListener::bind(&path) {
            Ok(l) => {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
                (Some(l), Some(path))
            }
            Err(_) => (None, None),
        }
    };
    #[cfg(not(unix))]
    let uds_path: Option<PathBuf> = None;

    let state = DaemonState {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        pid: my_pid,
        port: tcp_port,
        udp_port,
        uds_path: uds_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
        token: token_hex.clone(),
        token_bytes,
        idle_secs,
    };
    write_state(&state)?;

    let core = Arc::new(DaemonCore {
        token_hex,
        token_bytes,
        pid: my_pid,
        tcp_port,
        udp_port,
        #[cfg(unix)]
        uds_path: uds_path.clone(),
        idle_secs,
        started: Instant::now(),
        last_activity_ms: AtomicU64::new(0),
        in_flight: AtomicUsize::new(0),
        active_stream_clients: AtomicUsize::new(0),
        active_udp_workers: AtomicUsize::new(0),
        shutting_down: AtomicBool::new(false),
        requests_served: AtomicU64::new(0),
        jqn_udp_requests: AtomicU64::new(0),
        jqn_stream_requests: AtomicU64::new(0),
        legacy_json_requests: AtomicU64::new(0),
        cwd_lock: Mutex::new(()),
        result_cache: Mutex::new(IdempotentResultCache::default()),
    });

    // 1. Background idle watchdog (0% idle CPU, never interrupts in-flight requests).
    let wd_core = Arc::clone(&core);
    let idle_limit_ms = idle_secs.saturating_mul(1000);
    let watchdog = std::thread::spawn(move || {
        while !wd_core.shutting_down.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(250));
            if wd_core.shutting_down.load(Ordering::Relaxed) {
                break;
            }
            if wd_core.in_flight.load(Ordering::SeqCst) > 0 {
                continue;
            }
            let now_ms = wd_core.started.elapsed().as_millis() as u64;
            let last_ms = wd_core.last_activity_ms.load(Ordering::Relaxed);
            if now_ms.saturating_sub(last_ms) >= idle_limit_ms {
                wd_core.trigger_shutdown();
                break;
            }
        }
    });

    // 2. Jin JQN1 6G Zero-Copy UDP datagram listener thread.
    let udp_core = Arc::clone(&core);
    let udp_thread = std::thread::spawn(move || run_udp_loop(udp_socket, udp_core));

    // 3. Unix AF_UNIX domain socket listener thread (zero-unsafe in Rust std).
    #[cfg(unix)]
    let uds_thread = uds_listener.map(|listener| {
        let u_core = Arc::clone(&core);
        std::thread::spawn(move || {
            loop {
                if u_core.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if u_core.shutting_down.load(Ordering::SeqCst) {
                            break;
                        }
                        if u_core.active_stream_clients.fetch_add(1, Ordering::SeqCst)
                            >= MAX_STREAM_CLIENTS
                        {
                            u_core.active_stream_clients.fetch_sub(1, Ordering::SeqCst);
                            continue;
                        }
                        let c = Arc::clone(&u_core);
                        std::thread::spawn(move || {
                            let _guard = StreamClientGuard(&c);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                            let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
                            let mut init_buf = [0u8; 4096];
                            if let Ok(got) = stream.read(&mut init_buf) {
                                if got >= 4 && &init_buf[..4] == b"JQN1" {
                                    serve_jqn_keepalive_stream(&mut stream, &init_buf[..got], &c, |s, t| {
                                        let _ = s.set_read_timeout(t);
                                    });
                                }
                            }
                        });
                    }
                    Err(_) => {
                        if u_core.shutting_down.load(Ordering::SeqCst) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
            }
        })
    });

    // 4. Main TCP accept loop (serves JQN1 persistent keep-alive streams + legacy JSON).
    loop {
        if core.shutting_down.load(Ordering::SeqCst) {
            break;
        }
        match tcp_listener.accept() {
            Ok((stream, _peer)) => {
                if core.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                if core.active_stream_clients.fetch_add(1, Ordering::SeqCst) >= MAX_STREAM_CLIENTS {
                    core.active_stream_clients.fetch_sub(1, Ordering::SeqCst);
                    continue;
                }
                let c = Arc::clone(&core);
                std::thread::spawn(move || handle_tcp_connection(stream, c));
            }
            Err(_) => {
                if core.shutting_down.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    core.trigger_shutdown();
    let _ = udp_thread.join();
    #[cfg(unix)]
    if let Some(t) = uds_thread {
        let _ = t.join();
    }
    let _ = watchdog.join();
    cleanup_own_state(my_pid, uds_path.as_deref());
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jqn1_header_and_ieee_crc32_match_jin_spec_and_reject_1bit_tamper() {
        // Known IEEE 802.3 CRC-32 test vector: crc32("123456789") == 0xCBF43926
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);

        let payload = b"qi-daemon-jqn1-payload";
        let mut wire = Vec::new();
        jqn_pack_into(&mut wire, JQN_PKT_DATA, JQN_CHAN_UDP, 42, payload);
        assert_eq!(wire.len(), JQN_HDR_BYTES + payload.len());
        assert_eq!(&wire[0..4], b"JQN1");
        let (seq, unpacked) = jqn_verify_packet(&wire).expect("valid JQN1 packet");
        assert_eq!(seq, 42);
        assert_eq!(unpacked, payload);

        // Flip 1 bit in payload -> CRC-32 must reject.
        let mut tampered_pay = wire.clone();
        *tampered_pay.last_mut().unwrap() ^= 0x01;
        assert!(jqn_verify_packet(&tampered_pay).is_err());

        // Flip 1 bit in header flags -> CRC-32 must reject.
        let mut tampered_hdr = wire.clone();
        tampered_hdr[4] ^= 0x04;
        assert!(jqn_verify_packet(&tampered_hdr).is_err());
    }

    #[test]
    fn binary_rpc_encode_decode_roundtrip_and_ct_token() {
        let tok = [0xABu8; 32];
        assert!(ct_eq_32(&tok, &tok));
        let mut wrong = tok;
        wrong[31] ^= 0x01;
        assert!(!ct_eq_32(&wrong, &tok));

        let req = encode_req_dispatch(
            &tok,
            "F:/qi",
            &["run".to_owned(), "demo.qi".to_owned()],
        );
        assert_eq!(req[32], OP_DISPATCH);
        let mut pos = 33;
        assert_eq!(read_str_u32_cursor(&req, &mut pos), Some("F:/qi"));
        assert_eq!(read_u16_cursor(&req, &mut pos), Some(2));
        assert_eq!(read_str_u32_cursor(&req, &mut pos), Some("run"));
        assert_eq!(read_str_u32_cursor(&req, &mut pos), Some("demo.qi"));

        let ping = PingInfo {
            version: "1.9.0".to_owned(),
            pid: 1234,
            port: 5000,
            udp_port: 5001,
            idle_secs: 300,
            requests_served: 99,
            parse_cache_entries: 12,
            hot_cache_entries: 4,
            hot_cache_hits: 95,
            uptime_secs: 17,
            jqn_udp_requests: 60,
            jqn_stream_requests: 38,
            legacy_json_requests: 1,
        };
        let encoded = encode_resp_ping(&ping);
        match decode_rpc_reply(&encoded).unwrap() {
            BinaryRpcReply::Ping(out) => {
                assert_eq!(out.version, "1.9.0");
                assert_eq!(out.pid, 1234);
                assert_eq!(out.udp_port, 5001);
                assert_eq!(out.hot_cache_hits, 95);
                assert_eq!(out.jqn_udp_requests, 60);
                assert_eq!(out.jqn_stream_requests, 38);
                assert_eq!(out.legacy_json_requests, 1);
            }
            _ => panic!("expected Ping reply"),
        }
    }

    #[test]
    fn slicing_by_8_crc32_and_idempotent_result_cache_prevent_double_exec() {
        // Verify Slicing-by-8 CRC-32 across aligned + unaligned lengths matches reference bit-for-bit.
        assert_eq!(crc32_ieee(b"123456789"), 0xCBF4_3926);
        let big = vec![0x5Au8; 131_077];
        let mut ref_crc = 0xFFFF_FFFFu32;
        for &b in &big {
            let idx = ((ref_crc ^ (b as u32)) & 0xFF) as usize;
            ref_crc = CRC32_SLICE8[0][idx] ^ (ref_crc >> 8);
        }
        assert_eq!(crc32_ieee(&big), !ref_crc);

        // Verify idempotent result cache stores large (>60 KiB) reply and serves fetch without re-exec.
        let mut cache = IdempotentResultCache::default();
        let big_reply = Arc::new(encode_resp_ok(&"X".repeat(120_000)));
        cache.put(42_001, Arc::clone(&big_reply));
        let fetched = cache.get(42_001).expect("cached large reply");
        assert_eq!(fetched.len(), big_reply.len());
        assert_eq!(cache.get(99_999), None);
    }
}
