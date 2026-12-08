//! Deterministic, zero-unsafe URL parser and SSRF egress host classifier for
//! shared bytecode v16 (`net_inspect_native`).
//!
//! Matches 100% of `qi_std.net` semantics including RFC 4291 IPv6 parsing,
//! IPv4-mapped/NAT64/ULA/link-local/multicast checks, and legacy `inet_aton`
//! obfuscated IPv4 forms (decimal uint32, hex, octal, short dotted forms).

use crate::fast_text_codec::{FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK};

pub const NET_INSPECT_NATIVE_NAME: &str = "net_inspect_native";

fn parse_uint_base(s: &str, base: u64, max_val: u64) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let mut acc = 0u64;
    for b in s.bytes() {
        let digit = match b {
            b'0'..=b'9' => (b - b'0') as u64,
            b'A'..=b'F' => (b - b'A' + 10) as u64,
            b'a'..=b'f' => (b - b'a' + 10) as u64,
            _ => return None,
        };
        if digit >= base {
            return None;
        }
        if acc > (max_val - digit) / base {
            return None;
        }
        acc = acc * base + digit;
    }
    Some(acc)
}

fn parse_strict_dec_octet(s: &str) -> Option<u8> {
    if s.is_empty() || s.len() > 3 {
        return None;
    }
    if s.len() > 1 && s.as_bytes()[0] == b'0' {
        return None;
    }
    parse_uint_base(s, 10, 255).map(|v| v as u8)
}

fn parse_ipv4_strict(s: &str) -> Option<[u8; 4]> {
    let mut parts = s.split('.');
    let a = parse_strict_dec_octet(parts.next()?)?;
    let b = parse_strict_dec_octet(parts.next()?)?;
    let c = parse_strict_dec_octet(parts.next()?)?;
    let d = parse_strict_dec_octet(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some([a, b, c, d])
}

fn parse_lenient_part(s: &str, max_val: u64) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0] == b'0' {
        if bytes[1] == b'x' || bytes[1] == b'X' {
            return parse_uint_base(&s[2..], 16, max_val);
        }
        return parse_uint_base(&s[1..], 8, max_val);
    }
    parse_uint_base(s, 10, max_val)
}

fn parse_ipv4_lenient(s: &str) -> Option<[u8; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    match parts.len() {
        1 => {
            let val = parse_lenient_part(parts[0], 0xFFFF_FFFF)? as u32;
            Some(val.to_be_bytes())
        }
        2 => {
            let a = parse_lenient_part(parts[0], 255)? as u32;
            let rest = parse_lenient_part(parts[1], 0x00FF_FFFF)? as u32;
            Some(((a << 24) | rest).to_be_bytes())
        }
        3 => {
            let a = parse_lenient_part(parts[0], 255)? as u32;
            let b = parse_lenient_part(parts[1], 255)? as u32;
            let rest = parse_lenient_part(parts[2], 0xFFFF)? as u32;
            Some(((a << 24) | (b << 16) | rest).to_be_bytes())
        }
        4 => {
            let a = parse_lenient_part(parts[0], 255)? as u8;
            let b = parse_lenient_part(parts[1], 255)? as u8;
            let c = parse_lenient_part(parts[2], 255)? as u8;
            let d = parse_lenient_part(parts[3], 255)? as u8;
            Some([a, b, c, d])
        }
        _ => None,
    }
}

#[inline]
fn is_private_or_loopback_ipv4(ip: [u8; 4]) -> bool {
    let [a, b, c, _] = ip;
    a == 0
        || a == 10
        || a == 127
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 192 && b == 0 && c == 0)
        || a >= 224
}

fn parse_ipv6_half(part: &str, allow_ipv4_tail: bool) -> Option<Vec<u16>> {
    if part.is_empty() {
        return Some(Vec::new());
    }
    let segs: Vec<&str> = part.split(':').collect();
    let count = segs.len();
    let mut out = Vec::with_capacity(8);
    for (i, &seg) in segs.iter().enumerate() {
        let is_last = i + 1 == count;
        if allow_ipv4_tail && is_last && seg.contains('.') {
            let [a, b, c, d] = parse_ipv4_strict(seg)?;
            out.push(((a as u16) << 8) | (b as u16));
            out.push(((c as u16) << 8) | (d as u16));
        } else {
            if seg.is_empty() || seg.len() > 4 {
                return None;
            }
            let val = parse_uint_base(seg, 16, 0xFFFF)? as u16;
            out.push(val);
        }
    }
    Some(out)
}

fn parse_ipv6_groups(raw: &str) -> Option<[u16; 8]> {
    let h = raw.to_ascii_lowercase();
    if h.len() < 2 || h.len() > 64 {
        return None;
    }
    if let Some(dcolon) = h.find("::") {
        let left_str = &h[..dcolon];
        let right_str = &h[dcolon + 2..];
        if right_str.contains("::") {
            return None;
        }
        let left = if left_str.is_empty() {
            Vec::new()
        } else {
            let v = parse_ipv6_half(left_str, false)?;
            if v.is_empty() {
                return None;
            }
            v
        };
        let right = if right_str.is_empty() {
            Vec::new()
        } else {
            let v = parse_ipv6_half(right_str, true)?;
            if v.is_empty() {
                return None;
            }
            v
        };
        let total = left.len() + right.len();
        if total >= 8 {
            return None;
        }
        let mut groups = [0u16; 8];
        let mut idx = 0usize;
        for g in left {
            groups[idx] = g;
            idx += 1;
        }
        idx += 8 - total;
        for g in right {
            groups[idx] = g;
            idx += 1;
        }
        Some(groups)
    } else {
        let v = parse_ipv6_half(&h, true)?;
        if v.len() != 8 {
            return None;
        }
        let mut groups = [0u16; 8];
        groups.copy_from_slice(&v);
        Some(groups)
    }
}

fn is_blocked_ipv6_literal(host: &str) -> bool {
    let mut h = host.to_ascii_lowercase();
    if let Some(pct) = h.find('%') {
        h.truncate(pct);
    }
    let Some(g) = parse_ipv6_groups(&h) else {
        // Fail-closed on malformed IPv6-like host containing `:`
        return true;
    };
    let zero_prefix_5 = g[0] == 0 && g[1] == 0 && g[2] == 0 && g[3] == 0 && g[4] == 0;
    if zero_prefix_5 && g[5] == 0 {
        return true;
    }
    if zero_prefix_5 && g[5] == 0xFFFF {
        let ip = [(g[6] >> 8) as u8, (g[6] & 0xFF) as u8, (g[7] >> 8) as u8, (g[7] & 0xFF) as u8];
        return is_private_or_loopback_ipv4(ip);
    }
    if g[0] == 0x0064 && g[1] == 0xFF9B && g[2] == 0 && g[3] == 0 && g[4] == 0 && g[5] == 0 {
        let ip = [(g[6] >> 8) as u8, (g[6] & 0xFF) as u8, (g[7] >> 8) as u8, (g[7] & 0xFF) as u8];
        return is_private_or_loopback_ipv4(ip);
    }
    if (0xFC00..=0xFDFF).contains(&g[0]) {
        return true;
    }
    if (0xFE80..=0xFEBF).contains(&g[0]) {
        return true;
    }
    if g[0] >= 0xFF00 {
        return true;
    }
    if g[0] == 0x0100 && g[1] == 0 && g[2] == 0 && g[3] == 0 {
        return true;
    }
    if g[0] == 0x2001 && g[1] == 0x0DB8 {
        return true;
    }
    false
}

fn is_blocked_egress_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    let h = lower.trim_end_matches('.');
    if h.is_empty() {
        return true;
    }
    if h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".internal")
    {
        return true;
    }
    if h.contains(':') {
        return is_blocked_ipv6_literal(h);
    }
    match parse_ipv4_lenient(h) {
        Some(ip) => is_private_or_loopback_ipv4(ip),
        None => false,
    }
}

fn parse_url_encoded(raw: &str) -> String {
    if raw.is_empty() {
        return "err:URL must not be empty".to_string();
    }
    for b in raw.bytes() {
        if b <= 32 || b == 92 || b == 127 {
            return "err:URL contains whitespace, control char, or backslash".to_string();
        }
    }
    let Some(sep) = raw.find("://") else {
        return "err:URL missing scheme://".to_string();
    };
    if sep == 0 {
        return "err:URL missing scheme://".to_string();
    }
    let scheme = raw[..sep].to_ascii_lowercase();
    let sbytes = scheme.as_bytes();
    if !sbytes[0].is_ascii_alphabetic() {
        return "err:URL scheme must start with ASCII letter".to_string();
    }
    for &b in &sbytes[1..] {
        if !b.is_ascii_alphanumeric() && b != b'+' && b != b'-' && b != b'.' {
            return "err:URL scheme contains invalid character".to_string();
        }
    }

    let rest = &raw[sep + 3..];
    let auth_end = rest
        .bytes()
        .position(|b| b == b'/' || b == b'?' || b == b'#')
        .unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    let path = &rest[auth_end..];
    if authority.is_empty() {
        return "err:URL missing authority/host".to_string();
    }

    let (has_userinfo, hostport) = match authority.rfind('@') {
        Some(at_idx) => (true, &authority[at_idx + 1..]),
        None => (false, authority),
    };
    if hostport.is_empty() {
        return "err:URL missing host".to_string();
    }
    let default_port: i64 = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => -1,
    };

    if hostport.as_bytes()[0] == b'[' {
        let Some(rb) = hostport.find(']') else {
            return "err:invalid bracketed IPv6 host".to_string();
        };
        if rb <= 1 {
            return "err:invalid bracketed IPv6 host".to_string();
        }
        let host = hostport[1..rb].to_ascii_lowercase();
        let host_for_parse = if let Some(pct_idx) = host.find("%25") {
            if pct_idx + 3 >= host.len() {
                return "err:invalid IPv6 zone identifier".to_string();
            }
            &host[..pct_idx]
        } else if host.contains('%') {
            return "err:invalid percent encoding in IPv6 host".to_string();
        } else {
            host.as_str()
        };
        if parse_ipv6_groups(host_for_parse).is_none() {
            return "err:invalid IPv6 literal in bracketed host".to_string();
        }
        let port = if rb + 1 < hostport.len() {
            if hostport.as_bytes()[rb + 1] != b':' {
                return "err:unexpected characters after IPv6 host".to_string();
            }
            let Some(p) = parse_uint_base(&hostport[rb + 2..], 10, 65535) else {
                return "err:invalid URL port".to_string();
            };
            if p == 0 {
                return "err:invalid URL port".to_string();
            }
            p as i64
        } else {
            default_port
        };
        return format!(
            "ok\x1f{scheme}\x1f{host}\x1f1\x1f{port}\x1f{path}\x1f{}",
            u8::from(has_userinfo)
        );
    }

    let (host_raw, port) = match hostport.find(':') {
        Some(colon) => {
            let p_str = &hostport[colon + 1..];
            if p_str.contains(':') {
                return "err:unbracketed IPv6 or multiple colons in authority".to_string();
            }
            let Some(p) = parse_uint_base(p_str, 10, 65535) else {
                return "err:invalid URL port".to_string();
            };
            if p == 0 {
                return "err:invalid URL port".to_string();
            }
            (&hostport[..colon], p as i64)
        }
        None => (hostport, default_port),
    };
    let host = host_raw.to_ascii_lowercase();
    if host.is_empty() {
        return "err:URL missing host".to_string();
    }
    format!(
        "ok\x1f{scheme}\x1f{host}\x1f0\x1f{port}\x1f{path}\x1f{}",
        u8::from(has_userinfo)
    )
}

/// Cooperatively metered URL parsing (`mode == 0`) & SSRF egress check (`mode == 1`).
pub fn net_inspect_native_checked<E, F>(
    input: &str,
    mode: i64,
    mut on_chunk: F,
) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let chunks = (input.len() / FAST_OP_CHUNK_BYTES).max(1);
    for _ in 0..chunks {
        on_chunk(FAST_OP_CHUNK_WORK)?;
    }
    match mode {
        0 => Ok(parse_url_encoded(input)),
        1 => Ok(if is_blocked_egress_host(input) {
            "1".to_string()
        } else {
            "0".to_string()
        }),
        _ => Ok("err:unsupported net_inspect_native mode".to_string()),
    }
}
