//! Deterministic, zero-unsafe, duplicate-key-rejecting RFC 8259 JSON validator
//! and dot-path / batch query engine for shared bytecode v16 (`json_query_native`).
//!
//! Security invariants (matching `qi_std.json` 100%):
//! - Hard limits: max 65,536 characters, `max_depth` clamped `1..=64`, `max_nodes` clamped `1..=65536`.
//! - Rejects duplicate object keys at every nesting level (anti-key-smuggling).
//! - Rejects trailing commas, trailing garbage, leading-zero numbers, unescaped
//!   control chars `< 0x20`, lone UTF-16 surrogates, out-of-range i64 integers,
//!   and non-finite floats (including huge-exponent overflows).
//! - Cooperatively calls `on_chunk` every 64 bytes scanned so VM work limits,
//!   cancellation tokens, and deadlines remain strictly enforced.

use std::collections::HashSet;

use crate::fast_text_codec::{FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK};

pub const JSON_QUERY_NATIVE_NAME: &str = "json_query_native";

const MAX_INPUT_CHARS: usize = 65_536;

enum JsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(Vec<(String, JsonVal)>),
}

struct Parser<'a, F> {
    bytes: &'a [u8],
    pos: usize,
    max_depth: usize,
    max_nodes: usize,
    nodes: usize,
    next_meter_pos: usize,
    on_chunk: F,
}

enum ParseFail<E> {
    Syntax(String),
    Abort(E),
}

impl<'a, F> Parser<'a, F> {
    fn new(src: &'a str, max_depth: usize, max_nodes: usize, on_chunk: F) -> Self {
        Self {
            bytes: src.as_bytes(),
            pos: 0,
            max_depth,
            max_nodes,
            nodes: 0,
            next_meter_pos: 0,
            on_chunk,
        }
    }

    #[inline]
    fn meter<E>(&mut self) -> Result<(), ParseFail<E>>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        if self.pos >= self.next_meter_pos {
            self.next_meter_pos = self.pos + FAST_OP_CHUNK_BYTES;
            if let Err(e) = (self.on_chunk)(FAST_OP_CHUNK_WORK) {
                return Err(ParseFail::Abort(e));
            }
        }
        Ok(())
    }

    fn count_node<E>(&mut self) -> Result<(), ParseFail<E>> {
        self.nodes += 1;
        if self.nodes > self.max_nodes {
            return Err(ParseFail::Syntax("JSON node count exceeds limit".to_string()));
        }
        Ok(())
    }

    fn skip_ws<E>(&mut self) -> Result<(), ParseFail<E>>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        while self.pos < self.bytes.len() {
            match self.bytes[self.pos] {
                b' ' | b'\t' | b'\r' | b'\n' => {
                    self.pos += 1;
                    self.meter()?;
                }
                _ => break,
            }
        }
        Ok(())
    }

    fn parse_hex4<E>(&mut self) -> Result<u16, ParseFail<E>> {
        if self.pos + 4 > self.bytes.len() {
            return Err(ParseFail::Syntax("truncated \\uXXXX escape".to_string()));
        }
        let mut val = 0u16;
        for _ in 0..4 {
            let b = self.bytes[self.pos];
            self.pos += 1;
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err(ParseFail::Syntax("invalid hex digit in \\uXXXX escape".to_string())),
            };
            val = (val << 4) | d;
        }
        Ok(val)
    }

    fn parse_string<E>(&mut self) -> Result<String, ParseFail<E>>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
            return Err(ParseFail::Syntax("expected '\"'".to_string()));
        }
        self.pos += 1;
        let start = self.pos;

        while self.pos < self.bytes.len() {
            self.meter()?;
            let b = self.bytes[self.pos];
            if b == b'"' {
                let slice = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| ParseFail::Syntax("invalid UTF-8 in JSON string".to_string()))?;
                self.pos += 1;
                return Ok(slice.to_owned());
            }
            if b < 0x20 {
                return Err(ParseFail::Syntax("unescaped control character in JSON string".to_string()));
            }
            if b == b'\\' {
                let prefix = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| ParseFail::Syntax("invalid UTF-8 in JSON string".to_string()))?;
                self.pos += 1;
                return self.parse_string_escaped(prefix.to_owned());
            }
            self.pos += 1;
        }
        Err(ParseFail::Syntax("unterminated JSON string".to_string()))
    }

    fn parse_string_escaped<E>(&mut self, mut buf: String) -> Result<String, ParseFail<E>>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        loop {
            if self.pos >= self.bytes.len() {
                return Err(ParseFail::Syntax("unterminated escape sequence".to_string()));
            }
            match self.bytes[self.pos] {
                b'"' => {
                    buf.push('"');
                    self.pos += 1;
                }
                b'\\' => {
                    buf.push('\\');
                    self.pos += 1;
                }
                b'/' => {
                    buf.push('/');
                    self.pos += 1;
                }
                b'b' => {
                    buf.push('\u{0008}');
                    self.pos += 1;
                }
                b'f' => {
                    buf.push('\u{000C}');
                    self.pos += 1;
                }
                b'n' => {
                    buf.push('\n');
                    self.pos += 1;
                }
                b'r' => {
                    buf.push('\r');
                    self.pos += 1;
                }
                b't' => {
                    buf.push('\t');
                    self.pos += 1;
                }
                b'u' => {
                    self.pos += 1;
                    let u1 = self.parse_hex4()?;
                    if (0xD800..=0xDBFF).contains(&u1) {
                        if self.pos + 2 > self.bytes.len()
                            || self.bytes[self.pos] != b'\\'
                            || self.bytes[self.pos + 1] != b'u'
                        {
                            return Err(ParseFail::Syntax("lone high UTF-16 surrogate".to_string()));
                        }
                        self.pos += 2;
                        let u2 = self.parse_hex4()?;
                        if !(0xDC00..=0xDFFF).contains(&u2) {
                            return Err(ParseFail::Syntax("invalid low UTF-16 surrogate".to_string()));
                        }
                        let cp = 0x10000 + (((u1 as u32 - 0xD800) << 10) | (u2 as u32 - 0xDC00));
                        let ch = char::from_u32(cp)
                            .ok_or_else(|| ParseFail::Syntax("invalid Unicode code point".to_string()))?;
                        buf.push(ch);
                    } else if (0xDC00..=0xDFFF).contains(&u1) {
                        return Err(ParseFail::Syntax("lone low UTF-16 surrogate".to_string()));
                    } else {
                        let ch = char::from_u32(u1 as u32)
                            .ok_or_else(|| ParseFail::Syntax("invalid Unicode code point".to_string()))?;
                        buf.push(ch);
                    }
                }
                _ => return Err(ParseFail::Syntax("invalid escape character in JSON string".to_string())),
            }

            let seg_start = self.pos;
            while self.pos < self.bytes.len() {
                self.meter()?;
                let b = self.bytes[self.pos];
                if b == b'"' {
                    let seg = std::str::from_utf8(&self.bytes[seg_start..self.pos])
                        .map_err(|_| ParseFail::Syntax("invalid UTF-8 in JSON string".to_string()))?;
                    buf.push_str(seg);
                    self.pos += 1;
                    return Ok(buf);
                }
                if b < 0x20 {
                    return Err(ParseFail::Syntax("unescaped control character in JSON string".to_string()));
                }
                if b == b'\\' {
                    let seg = std::str::from_utf8(&self.bytes[seg_start..self.pos])
                        .map_err(|_| ParseFail::Syntax("invalid UTF-8 in JSON string".to_string()))?;
                    buf.push_str(seg);
                    self.pos += 1;
                    break;
                }
                self.pos += 1;
            }
            if self.pos >= self.bytes.len() {
                return Err(ParseFail::Syntax("unterminated JSON string".to_string()));
            }
        }
    }

    fn parse_number<E>(&mut self) -> Result<JsonVal, ParseFail<E>>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        let start = self.pos;
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        if self.pos >= self.bytes.len() {
            return Err(ParseFail::Syntax("invalid JSON number".to_string()));
        }
        if self.bytes[self.pos] == b'0' {
            self.pos += 1;
            if self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                return Err(ParseFail::Syntax("leading zeros are not allowed in JSON numbers".to_string()));
            }
        } else if self.bytes[self.pos].is_ascii_digit() {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
                self.meter()?;
            }
        } else {
            return Err(ParseFail::Syntax("invalid JSON number".to_string()));
        }

        let mut is_float = false;
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'.' {
            is_float = true;
            self.pos += 1;
            let frac_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
                self.meter()?;
            }
            if self.pos == frac_start {
                return Err(ParseFail::Syntax("missing fractional digits in JSON number".to_string()));
            }
        }
        if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'e' | b'E') {
            is_float = true;
            self.pos += 1;
            if self.pos < self.bytes.len() && matches!(self.bytes[self.pos], b'+' | b'-') {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
                self.meter()?;
            }
            if self.pos == exp_start {
                return Err(ParseFail::Syntax("missing exponent digits in JSON number".to_string()));
            }
        }

        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| ParseFail::Syntax("invalid number bytes".to_string()))?;
        if !is_float {
            let v = raw
                .parse::<i64>()
                .map_err(|_| ParseFail::Syntax("JSON integer out of 64-bit signed range".to_string()))?;
            Ok(JsonVal::Int(v))
        } else {
            let v = raw
                .parse::<f64>()
                .map_err(|_| ParseFail::Syntax("invalid JSON float".to_string()))?;
            if !v.is_finite() {
                return Err(ParseFail::Syntax("JSON float overflow / non-finite".to_string()));
            }
            Ok(JsonVal::Float(v))
        }
    }

    fn parse_value<E>(&mut self, depth: usize) -> Result<JsonVal, ParseFail<E>>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        self.meter()?;
        self.skip_ws()?;
        if self.pos >= self.bytes.len() {
            return Err(ParseFail::Syntax("unexpected end of JSON input".to_string()));
        }
        self.count_node()?;
        match self.bytes[self.pos] {
            b'n' => {
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(JsonVal::Null)
                } else {
                    Err(ParseFail::Syntax("invalid literal".to_string()))
                }
            }
            b't' => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(JsonVal::Bool(true))
                } else {
                    Err(ParseFail::Syntax("invalid literal".to_string()))
                }
            }
            b'f' => {
                if self.bytes[self.pos..].starts_with(b"false") {
                    self.pos += 5;
                    Ok(JsonVal::Bool(false))
                } else {
                    Err(ParseFail::Syntax("invalid literal".to_string()))
                }
            }
            b'"' => Ok(JsonVal::Str(self.parse_string()?)),
            b'-' | b'0'..=b'9' => self.parse_number(),
            b'[' => {
                if depth >= self.max_depth {
                    return Err(ParseFail::Syntax("JSON nesting depth exceeds limit".to_string()));
                }
                self.pos += 1;
                self.skip_ws()?;
                let mut items = Vec::new();
                if self.pos < self.bytes.len() && self.bytes[self.pos] == b']' {
                    self.pos += 1;
                    return Ok(JsonVal::Arr(items));
                }
                loop {
                    let v = self.parse_value(depth + 1)?;
                    items.push(v);
                    self.skip_ws()?;
                    if self.pos >= self.bytes.len() {
                        return Err(ParseFail::Syntax("unterminated JSON array".to_string()));
                    }
                    match self.bytes[self.pos] {
                        b',' => {
                            self.pos += 1;
                        }
                        b']' => {
                            self.pos += 1;
                            return Ok(JsonVal::Arr(items));
                        }
                        _ => return Err(ParseFail::Syntax("expected ',' or ']' in JSON array".to_string())),
                    }
                }
            }
            b'{' => {
                if depth >= self.max_depth {
                    return Err(ParseFail::Syntax("JSON nesting depth exceeds limit".to_string()));
                }
                self.pos += 1;
                self.skip_ws()?;
                let mut pairs: Vec<(String, JsonVal)> = Vec::new();
                let mut seen: HashSet<String> = HashSet::new();
                if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
                    self.pos += 1;
                    return Ok(JsonVal::Obj(pairs));
                }
                loop {
                    self.skip_ws()?;
                    if self.pos >= self.bytes.len() || self.bytes[self.pos] != b'"' {
                        return Err(ParseFail::Syntax("expected string key in JSON object".to_string()));
                    }
                    let key = self.parse_string()?;
                    if !seen.insert(key.clone()) {
                        return Err(ParseFail::Syntax(format!(
                            "duplicate JSON object key `{key}` rejected"
                        )));
                    }
                    self.skip_ws()?;
                    if self.pos >= self.bytes.len() || self.bytes[self.pos] != b':' {
                        return Err(ParseFail::Syntax("expected ':' after JSON object key".to_string()));
                    }
                    self.pos += 1;
                    let val = self.parse_value(depth + 1)?;
                    pairs.push((key, val));
                    self.skip_ws()?;
                    if self.pos >= self.bytes.len() {
                        return Err(ParseFail::Syntax("unterminated JSON object".to_string()));
                    }
                    match self.bytes[self.pos] {
                        b',' => {
                            self.pos += 1;
                        }
                        b'}' => {
                            self.pos += 1;
                            return Ok(JsonVal::Obj(pairs));
                        }
                        _ => return Err(ParseFail::Syntax("expected ',' or '}' in JSON object".to_string())),
                    }
                }
            }
            _ => Err(ParseFail::Syntax("unexpected token in JSON".to_string())),
        }
    }
}

fn resolve_dot_path<'a>(root: &'a JsonVal, path: &str) -> Option<&'a JsonVal> {
    let mut cur = root;
    for seg in path.split('.') {
        match cur {
            JsonVal::Obj(pairs) => {
                cur = pairs.iter().find(|(k, _)| k == seg).map(|(_, v)| v)?;
            }
            JsonVal::Arr(items) => {
                let idx = seg.parse::<usize>().ok()?;
                cur = items.get(idx)?;
            }
            _ => return None,
        }
    }
    Some(cur)
}

fn encode_single_value(v: &JsonVal) -> String {
    match v {
        JsonVal::Null => "null".to_string(),
        JsonVal::Bool(b) => if *b { "bool:1" } else { "bool:0" }.to_string(),
        JsonVal::Int(i) => format!("int:{i}"),
        JsonVal::Float(f) => format!("float:{f}"),
        JsonVal::Str(s) => format!("str:{s}"),
        JsonVal::Arr(a) => format!("arr:{}", a.len()),
        JsonVal::Obj(o) => format!("obj:{}", o.len()),
    }
}

fn encode_batch_entry(v: Option<&JsonVal>, out: &mut String) {
    match v {
        None => out.push_str("M;"),
        Some(JsonVal::Null) => out.push_str("N;"),
        Some(JsonVal::Bool(true)) => out.push_str("T;"),
        Some(JsonVal::Bool(false)) => out.push_str("F;"),
        Some(JsonVal::Int(i)) => {
            out.push('I');
            out.push_str(&i.to_string());
            out.push(';');
        }
        Some(JsonVal::Float(f)) => {
            out.push('D');
            out.push_str(&f.to_string());
            out.push(';');
        }
        Some(JsonVal::Str(s)) => {
            out.push('S');
            let char_len = if s.is_ascii() { s.len() } else { s.chars().count() };
            out.push_str(&char_len.to_string());
            out.push(':');
            out.push_str(s);
            out.push(';');
        }
        Some(JsonVal::Arr(_)) => out.push_str("A;"),
        Some(JsonVal::Obj(_)) => out.push_str("O;"),
    }
}

/// Validates RFC 8259 JSON (strict duplicate-key rejection + explicit limits)
/// and resolves either:
/// - `path == ""`: validation only -> `"ok:obj"` / `"ok:arr"` / `"ok:prim"` / `"err:<msg>"`
/// - `path` starting with `\x1f`: multi-key batch query on root object (length-prefixed)
/// - any other `path`: single dot-path lookup -> `"missing"` / `"null"` / `"bool:..."` / `"int:..."` / `"float:..."` / `"str:..."` / `"arr:<n>"` / `"obj:<n>"` / `"err:<msg>"`
pub fn json_query_native_checked<E, F>(
    src: &str,
    path: &str,
    max_depth: i64,
    max_nodes: i64,
    mut on_chunk: F,
) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    on_chunk(FAST_OP_CHUNK_WORK)?;
    let char_count = if src.is_ascii() {
        src.len()
    } else {
        src.chars().count()
    };
    if char_count > MAX_INPUT_CHARS {
        return Ok("err:JSON input exceeds 65536 character limit".to_string());
    }
    let depth_lim = max_depth.clamp(1, 64) as usize;
    let nodes_lim = max_nodes.clamp(1, 65_536) as usize;

    let mut parser = Parser::new(src, depth_lim, nodes_lim, on_chunk);
    let root = match parser.parse_value(0) {
        Ok(v) => v,
        Err(ParseFail::Syntax(msg)) => return Ok(format!("err:{msg}")),
        Err(ParseFail::Abort(e)) => return Err(e),
    };
    match parser.skip_ws() {
        Ok(()) => {}
        Err(ParseFail::Syntax(msg)) => return Ok(format!("err:{msg}")),
        Err(ParseFail::Abort(e)) => return Err(e),
    }
    if parser.pos != parser.bytes.len() {
        return Ok("err:trailing characters after JSON root value".to_string());
    }

    if path.is_empty() {
        return Ok(match root {
            JsonVal::Obj(_) => "ok:obj".to_string(),
            JsonVal::Arr(_) => "ok:arr".to_string(),
            _ => "ok:prim".to_string(),
        });
    }

    if let Some(rest) = path.strip_prefix('\x1f') {
        if !matches!(root, JsonVal::Obj(_)) {
            return Ok("err:JSON root must be an object".to_string());
        }
        let mut out = String::from("ok\x1f");
        for key in rest.split('\x1f') {
            let found = resolve_dot_path(&root, key);
            encode_batch_entry(found, &mut out);
        }
        return Ok(out);
    }

    match resolve_dot_path(&root, path) {
        Some(v) => Ok(encode_single_value(v)),
        None => Ok("missing".to_string()),
    }
}
