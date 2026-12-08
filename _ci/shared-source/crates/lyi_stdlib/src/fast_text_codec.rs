#![forbid(unsafe_code)]

//! Deterministic, zero-unsafe, chunk-metered text and RFC 4648 Base64URL
//! primitives introduced in shared bytecode v15.
//!
//! Every operation performs work proportional to input length and invokes the
//! caller-supplied metering callback every [`FAST_OP_CHUNK_BYTES`] bytes so the
//! checked VM enforces work budgets, cancellation tokens, and deadlines
//! mid-operation without ever allocating unboundedly.

pub const STRING_SLICE_CHARS_NAME: &str = "string_slice_chars";
pub const STRING_INDEX_OF_NAME: &str = "string_index_of";
pub const CODEC_BASE64URL_ENCODE_NAME: &str = "codec_base64url_encode";
pub const CODEC_BASE64URL_DECODE_NAME: &str = "codec_base64url_decode";
pub const CODEC_HEX_TO_BASE64URL_NAME: &str = "codec_hex_to_base64url";
pub const STRING_TO_LOWER_ASCII_NAME: &str = "string_to_lower_ascii";
pub const STRING_TO_UPPER_ASCII_NAME: &str = "string_to_upper_ascii";
pub const STRING_TRIM_ASCII_NAME: &str = "string_trim_ascii";

/// Chunk granularity (bytes/chars) between cooperative work & deadline checks.
pub const FAST_OP_CHUNK_BYTES: usize = 64;
/// Deterministic work units charged per 64-byte/char chunk.
pub const FAST_OP_CHUNK_WORK: u64 = 8;

const B64URL_TABLE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Returns the character slice `value[start..end]` with clamping matching
/// `qi_std.text::slice_chars`: `start < 0` clamps to `0`, `end > len` clamps
/// to `len`, and `end <= start` yields `""`.
///
/// Cooperatively meters every 64-byte/64-char chunk without unmetered upfront
/// full-string ASCII scans, and uses saturating `usize::try_from` so 32-bit
/// targets (e.g. `wasm32`) never truncate large `i64` indices.
pub fn string_slice_chars_checked<E, F>(
    value: &str,
    start: i64,
    end: i64,
    mut on_chunk: F,
) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let first = if start <= 0 {
        0usize
    } else {
        usize::try_from(start).unwrap_or(usize::MAX)
    };
    if end <= 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(String::new());
    }
    let last = usize::try_from(end).unwrap_or(usize::MAX);
    if last <= first {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(String::new());
    }

    let raw = value.as_bytes();
    let byte_len = raw.len();
    let scan_limit = last.min(byte_len);

    // Cooperative ASCII prefix scan: verifies `< 0x80` in 64-byte metered chunks
    // up to `scan_limit` (never scanning past `end`). Falls back seamlessly to
    // UTF-8 `char_indices` at the exact offset if a non-ASCII byte is seen.
    let mut ascii_pos = 0usize;
    let mut non_ascii_at: Option<usize> = None;
    while ascii_pos < scan_limit {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        let chunk_end = (ascii_pos + FAST_OP_CHUNK_BYTES).min(scan_limit);
        let chunk = &raw[ascii_pos..chunk_end];
        if let Some(rel) = chunk.iter().position(|&b| b >= 0x80) {
            non_ascii_at = Some(ascii_pos + rel);
            break;
        }
        ascii_pos = chunk_end;
    }

    if non_ascii_at.is_none() {
        if scan_limit == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
            return Ok(String::new());
        }
        let s = first.min(scan_limit);
        if scan_limit <= s {
            return Ok(String::new());
        }
        return Ok(value[s..scan_limit].to_owned());
    }

    let resume_pos = non_ascii_at.unwrap();
    let mut byte_start: Option<usize> = if first <= resume_pos {
        Some(first)
    } else {
        None
    };
    let mut byte_end = byte_len;
    let mut char_idx = resume_pos;
    let mut chunk_chars = 0usize;
    for (rel_byte, _) in value[resume_pos..].char_indices() {
        if chunk_chars == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let abs_byte = resume_pos + rel_byte;
        if char_idx == first {
            byte_start = Some(abs_byte);
        }
        if char_idx == last {
            byte_end = abs_byte;
            break;
        }
        char_idx += 1;
        chunk_chars += 1;
        if chunk_chars >= FAST_OP_CHUNK_BYTES {
            chunk_chars = 0;
        }
    }
    let Some(s) = byte_start else {
        return Ok(String::new());
    };
    if byte_end <= s {
        return Ok(String::new());
    }
    Ok(value[s..byte_end].to_owned())
}

const INDEX_OF_WINDOW_BYTES: usize = 4096;

#[inline]
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if let (Ok(hs), Ok(ns)) = (std::str::from_utf8(haystack), std::str::from_utf8(needle)) {
        return hs.find(ns);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn find_subslice_cooperative<E, F>(
    tail: &str,
    needle: &str,
    on_chunk: &mut F,
) -> Result<Option<usize>, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let tbytes = tail.as_bytes();
    let nbytes = needle.as_bytes();
    let nlen = nbytes.len();
    if nlen == 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(Some(0));
    }
    if nlen > tbytes.len() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(None);
    }
    let step = INDEX_OF_WINDOW_BYTES.max(nlen);
    let mut pos = 0usize;
    while pos + nlen <= tbytes.len() {
        let win_end = (pos + step).min(tbytes.len());
        let win_len = win_end - pos;
        let chunks = win_len.div_ceil(FAST_OP_CHUNK_BYTES).max(1) as u64;
        on_chunk(chunks.saturating_mul(FAST_OP_CHUNK_WORK))?;
        if let Some(rel) = find_bytes(&tbytes[pos..win_end], nbytes) {
            return Ok(Some(pos + rel));
        }
        if win_end == tbytes.len() {
            break;
        }
        pos = win_end - (nlen - 1);
    }
    Ok(None)
}

fn count_chars_cooperative<E, F>(slice: &str, on_chunk: &mut F) -> Result<usize, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = slice.as_bytes();
    let mut pos = 0usize;
    let mut count = 0usize;
    while pos < raw.len() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        let end = (pos + FAST_OP_CHUNK_BYTES).min(raw.len());
        for &b in &raw[pos..end] {
            if (b & 0xC0) != 0x80 {
                count += 1;
            }
        }
        pos = end;
    }
    Ok(count)
}

/// Returns the zero-based character index of the first occurrence of `needle`
/// in `haystack` starting at character index `from` (clamped to `>= 0`), or
/// `-1` when not found. Matches `qi_std.text::index_of_from`.
pub fn string_index_of_checked<E, F>(
    haystack: &str,
    needle: &str,
    from: i64,
    mut on_chunk: F,
) -> Result<i64, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let start = if from <= 0 {
        0usize
    } else {
        usize::try_from(from).unwrap_or(usize::MAX)
    };
    let hraw = haystack.as_bytes();
    let hlen = hraw.len();

    let mut start_byte: Option<usize> = None;
    let mut ascii_pos = 0usize;
    let scan_to = start.min(hlen);
    let mut non_ascii_at: Option<usize> = None;
    while ascii_pos < scan_to {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        let chunk_end = (ascii_pos + FAST_OP_CHUNK_BYTES).min(scan_to);
        if let Some(rel) = hraw[ascii_pos..chunk_end].iter().position(|&b| b >= 0x80) {
            non_ascii_at = Some(ascii_pos + rel);
            break;
        }
        ascii_pos = chunk_end;
    }

    if let Some(resume) = non_ascii_at {
        let mut char_idx = resume;
        let mut chunk_chars = 0usize;
        for (rel_byte, _) in haystack[resume..].char_indices() {
            if chunk_chars == 0 {
                on_chunk(FAST_OP_CHUNK_WORK)?;
            }
            if char_idx == start {
                start_byte = Some(resume + rel_byte);
                break;
            }
            char_idx += 1;
            chunk_chars += 1;
            if chunk_chars >= FAST_OP_CHUNK_BYTES {
                chunk_chars = 0;
            }
        }
        if start_byte.is_none() {
            if start == char_idx && needle.is_empty() {
                on_chunk(FAST_OP_CHUNK_WORK)?;
                return Ok(start as i64);
            }
            on_chunk(FAST_OP_CHUNK_WORK)?;
            return Ok(-1);
        }
    } else if start < hlen {
        start_byte = Some(start);
    } else if start == hlen && needle.is_empty() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(start as i64);
    } else {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(-1);
    }

    let start_byte = start_byte.unwrap();
    if needle.is_empty() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(start as i64);
    }

    let tail = &haystack[start_byte..];
    match find_subslice_cooperative(tail, needle, &mut on_chunk)? {
        Some(rel_byte) => {
            let rel_chars = count_chars_cooperative(&tail[..rel_byte], &mut on_chunk)?;
            Ok((start + rel_chars) as i64)
        }
        None => Ok(-1),
    }
}

fn encode_base64url_raw<E, F>(bytes: &[u8], mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    // Meter BEFORE allocating output buffer so exhausted/cancelled callers never allocate.
    on_chunk(FAST_OP_CHUNK_WORK)?;
    let n = bytes.len();
    let out_len = (n / 3) * 4 + match n % 3 {
        0 => 0,
        1 => 2,
        _ => 3,
    };
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0usize;
    let mut chunk_bytes = 0usize;
    let mut first_chunk = true;
    while i + 3 <= n {
        if chunk_bytes == 0 {
            if first_chunk {
                first_chunk = false;
            } else {
                on_chunk(FAST_OP_CHUNK_WORK)?;
            }
        }
        let b0 = bytes[i] as usize;
        let b1 = bytes[i + 1] as usize;
        let b2 = bytes[i + 2] as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[((b0 & 0x03) << 4) | (b1 >> 4)]);
        out.push(B64URL_TABLE[((b1 & 0x0F) << 2) | (b2 >> 6)]);
        out.push(B64URL_TABLE[b2 & 0x3F]);
        i += 3;
        chunk_bytes += 3;
        if chunk_bytes >= FAST_OP_CHUNK_BYTES {
            chunk_bytes = 0;
        }
    }
    let rem = n - i;
    if rem == 1 {
        if chunk_bytes == 0 && !first_chunk {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let b0 = bytes[i] as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[(b0 & 0x03) << 4]);
    } else if rem == 2 {
        if chunk_bytes == 0 && !first_chunk {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let b0 = bytes[i] as usize;
        let b1 = bytes[i + 1] as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[((b0 & 0x03) << 4) | (b1 >> 4)]);
        out.push(B64URL_TABLE[(b1 & 0x0F) << 2]);
    }
    // B64URL_TABLE contains strictly ASCII bytes.
    Ok(String::from_utf8(out).expect("base64url alphabet is ASCII"))
}

/// Encodes UTF-8 `text` using unpadded RFC 4648 Base64URL (`-`, `_`).
pub fn codec_base64url_encode_checked<E, F>(text: &str, on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    encode_base64url_raw(text.as_bytes(), on_chunk)
}

#[inline]
fn b64url_val(b: u8) -> i8 {
    match b {
        b'A'..=b'Z' => (b - b'A') as i8,
        b'a'..=b'z' => (b - b'a' + 26) as i8,
        b'0'..=b'9' => (b - b'0' + 52) as i8,
        b'-' => 62,
        b'_' => 63,
        _ => -1,
    }
}

/// Decodes RFC 4648 Base64URL (padded or unpadded) into a validated UTF-8
/// string, returning `"+<decoded>"` on success or `"-<error>"` on malformed
/// input so the instruction stays total with zero VM schema coupling.
pub fn codec_base64url_decode_checked<E, F>(encoded: &str, mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = encoded.as_bytes();
    let n = raw.len();
    if n == 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok("+".to_owned());
    }
    let mut pad = 0usize;
    if raw[n - 1] == b'=' {
        pad += 1;
        if n >= 2 && raw[n - 2] == b'=' {
            pad += 1;
        }
    }
    if pad > 0 && n % 4 != 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok("-padded base64 input length must be a multiple of 4".to_owned());
    }
    let effective = n - pad;
    let tail = effective % 4;
    if tail == 1 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok("-invalid base64 length".to_owned());
    }
    if (pad == 1 && tail != 3) || (pad == 2 && tail != 2) {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok("-invalid base64 padding".to_owned());
    }

    // Meter BEFORE allocating decode buffer and write leading `+` tag in-place (zero double-buffering).
    on_chunk(FAST_OP_CHUNK_WORK)?;
    let mut out = Vec::with_capacity(1 + (effective / 4) * 3 + 2);
    out.push(b'+');
    let full = effective - tail;
    let mut i = 0usize;
    let mut chunk_bytes = 0usize;
    let mut first_chunk = true;
    while i < full {
        if chunk_bytes == 0 {
            if first_chunk {
                first_chunk = false;
            } else {
                on_chunk(FAST_OP_CHUNK_WORK)?;
            }
        }
        let c0 = b64url_val(raw[i]);
        let c1 = b64url_val(raw[i + 1]);
        let c2 = b64url_val(raw[i + 2]);
        let c3 = b64url_val(raw[i + 3]);
        if (c0 | c1 | c2 | c3) < 0 {
            return Ok("-invalid base64 character".to_owned());
        }
        let triple = ((c0 as u32) << 18)
            | ((c1 as u32) << 12)
            | ((c2 as u32) << 6)
            | (c3 as u32);
        out.push((triple >> 16) as u8);
        out.push(((triple >> 8) & 0xFF) as u8);
        out.push((triple & 0xFF) as u8);
        i += 4;
        chunk_bytes += 4;
        if chunk_bytes >= FAST_OP_CHUNK_BYTES {
            chunk_bytes = 0;
        }
    }
    if tail == 2 {
        if chunk_bytes == 0 && !first_chunk {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let c0 = b64url_val(raw[full]);
        let c1 = b64url_val(raw[full + 1]);
        if (c0 | c1) < 0 {
            return Ok("-invalid base64 character".to_owned());
        }
        if (c1 & 0x0F) != 0 {
            return Ok("-non-canonical trailing base64 bits".to_owned());
        }
        out.push((((c0 as u32) << 2) | ((c1 as u32) >> 4)) as u8);
    } else if tail == 3 {
        if chunk_bytes == 0 && !first_chunk {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let c0 = b64url_val(raw[full]);
        let c1 = b64url_val(raw[full + 1]);
        let c2 = b64url_val(raw[full + 2]);
        if (c0 | c1 | c2) < 0 {
            return Ok("-invalid base64 character".to_owned());
        }
        if (c2 & 0x03) != 0 {
            return Ok("-non-canonical trailing base64 bits".to_owned());
        }
        let pair = ((c0 as u32) << 10) | ((c1 as u32) << 4) | ((c2 as u32) >> 2);
        out.push((pair >> 8) as u8);
        out.push((pair & 0xFF) as u8);
    }

    match String::from_utf8(out) {
        Ok(tagged) => Ok(tagged),
        Err(_) => Ok("-invalid UTF-8 byte sequence".to_owned()),
    }
}

#[inline]
fn hex_nibble(b: u8) -> i8 {
    match b {
        b'0'..=b'9' => (b - b'0') as i8,
        b'a'..=b'f' => (b - b'a' + 10) as i8,
        b'A'..=b'F' => (b - b'A' + 10) as i8,
        _ => -1,
    }
}

/// Decodes even-length hex directly into unpadded RFC 4648 Base64URL in a
/// single pre-metered buffer (zero intermediate byte buffer), returning
/// `"+<b64url>"` or `"-<error>"`.
pub fn codec_hex_to_base64url_checked<E, F>(hex: &str, mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = hex.as_bytes();
    if raw.len() % 2 != 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok("-hex input length must be even".to_owned());
    }
    on_chunk(FAST_OP_CHUNK_WORK)?;
    let byte_len = raw.len() / 2;
    let b64_len = (byte_len / 3) * 4 + match byte_len % 3 {
        0 => 0,
        1 => 2,
        _ => 3,
    };
    let mut out = Vec::with_capacity(1 + b64_len);
    out.push(b'+');

    let mut i = 0usize;
    let mut chunk_bytes = 0usize;
    let mut first_chunk = true;
    while i + 6 <= raw.len() {
        if chunk_bytes == 0 {
            if first_chunk {
                first_chunk = false;
            } else {
                on_chunk(FAST_OP_CHUNK_WORK)?;
            }
        }
        let h0 = hex_nibble(raw[i]);
        let l0 = hex_nibble(raw[i + 1]);
        let h1 = hex_nibble(raw[i + 2]);
        let l1 = hex_nibble(raw[i + 3]);
        let h2 = hex_nibble(raw[i + 4]);
        let l2 = hex_nibble(raw[i + 5]);
        if (h0 | l0 | h1 | l1 | h2 | l2) < 0 {
            return Ok("-invalid hexadecimal character".to_owned());
        }
        let b0 = (((h0 as u8) << 4) | (l0 as u8)) as usize;
        let b1 = (((h1 as u8) << 4) | (l1 as u8)) as usize;
        let b2 = (((h2 as u8) << 4) | (l2 as u8)) as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[((b0 & 0x03) << 4) | (b1 >> 4)]);
        out.push(B64URL_TABLE[((b1 & 0x0F) << 2) | (b2 >> 6)]);
        out.push(B64URL_TABLE[b2 & 0x3F]);
        i += 6;
        chunk_bytes += 6;
        if chunk_bytes >= FAST_OP_CHUNK_BYTES {
            chunk_bytes = 0;
        }
    }
    let rem_hex = raw.len() - i;
    if rem_hex == 2 {
        if chunk_bytes == 0 && !first_chunk {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let h0 = hex_nibble(raw[i]);
        let l0 = hex_nibble(raw[i + 1]);
        if (h0 | l0) < 0 {
            return Ok("-invalid hexadecimal character".to_owned());
        }
        let b0 = (((h0 as u8) << 4) | (l0 as u8)) as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[(b0 & 0x03) << 4]);
    } else if rem_hex == 4 {
        if chunk_bytes == 0 && !first_chunk {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let h0 = hex_nibble(raw[i]);
        let l0 = hex_nibble(raw[i + 1]);
        let h1 = hex_nibble(raw[i + 2]);
        let l1 = hex_nibble(raw[i + 3]);
        if (h0 | l0 | h1 | l1) < 0 {
            return Ok("-invalid hexadecimal character".to_owned());
        }
        let b0 = (((h0 as u8) << 4) | (l0 as u8)) as usize;
        let b1 = (((h1 as u8) << 4) | (l1 as u8)) as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[((b0 & 0x03) << 4) | (b1 >> 4)]);
        out.push(B64URL_TABLE[(b1 & 0x0F) << 2]);
    }
    Ok(String::from_utf8(out).expect("base64url alphabet is ASCII"))
}

/// Cooperatively converts ASCII uppercase bytes (`A..=Z`) to lowercase (`a..=z`)
/// while preserving all non-ASCII UTF-8 bytes verbatim.
pub fn string_to_lower_ascii_checked<E, F>(value: &str, mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = value.as_bytes();
    if raw.is_empty() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(String::new());
    }
    let mut pos = 0usize;
    let mut first_upper: Option<usize> = None;
    while pos < raw.len() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        let end = (pos + FAST_OP_CHUNK_BYTES).min(raw.len());
        if let Some(rel) = raw[pos..end].iter().position(|b| b.is_ascii_uppercase()) {
            first_upper = Some(pos + rel);
            break;
        }
        pos = end;
    }
    let Some(start) = first_upper else {
        return Ok(value.to_owned());
    };
    let mut out = raw.to_vec();
    let mut idx = start;
    while idx < out.len() {
        if idx > start {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let end = (idx + FAST_OP_CHUNK_BYTES).min(out.len());
        for b in &mut out[idx..end] {
            if b.is_ascii_uppercase() {
                *b += 32;
            }
        }
        idx = end;
    }
    Ok(String::from_utf8(out).expect("ASCII case-folding preserves UTF-8"))
}

/// Cooperatively converts ASCII lowercase bytes (`a..=z`) to uppercase (`A..=Z`)
/// while preserving all non-ASCII UTF-8 bytes verbatim.
pub fn string_to_upper_ascii_checked<E, F>(value: &str, mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = value.as_bytes();
    if raw.is_empty() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(String::new());
    }
    let mut pos = 0usize;
    let mut first_lower: Option<usize> = None;
    while pos < raw.len() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        let end = (pos + FAST_OP_CHUNK_BYTES).min(raw.len());
        if let Some(rel) = raw[pos..end].iter().position(|b| b.is_ascii_lowercase()) {
            first_lower = Some(pos + rel);
            break;
        }
        pos = end;
    }
    let Some(start) = first_lower else {
        return Ok(value.to_owned());
    };
    let mut out = raw.to_vec();
    let mut idx = start;
    while idx < out.len() {
        if idx > start {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let end = (idx + FAST_OP_CHUNK_BYTES).min(out.len());
        for b in &mut out[idx..end] {
            if b.is_ascii_lowercase() {
                *b -= 32;
            }
        }
        idx = end;
    }
    Ok(String::from_utf8(out).expect("ASCII case-folding preserves UTF-8"))
}

/// Cooperatively trims leading and trailing ASCII whitespace (` `, `\t`, `\r`, `\n`).
pub fn string_trim_ascii_checked<E, F>(value: &str, mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = value.as_bytes();
    on_chunk(FAST_OP_CHUNK_WORK)?;
    let mut start = 0usize;
    let mut metered = 0usize;
    while start < raw.len() && matches!(raw[start], b' ' | b'\t' | b'\r' | b'\n') {
        start += 1;
        metered += 1;
        if metered >= FAST_OP_CHUNK_BYTES {
            metered = 0;
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
    }
    let mut end = raw.len();
    while end > start && matches!(raw[end - 1], b' ' | b'\t' | b'\r' | b'\n') {
        end -= 1;
        metered += 1;
        if metered >= FAST_OP_CHUNK_BYTES {
            metered = 0;
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
    }
    Ok(value[start..end].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noop(_: u64) -> Result<(), ()> {
        Ok(())
    }

    #[test]
    fn slice_and_index_of_handle_ascii_and_unicode() {
        assert_eq!(string_slice_chars_checked("abcdef", 1, 4, noop).unwrap(), "bcd");
        assert_eq!(string_slice_chars_checked("abcdef", -5, 100, noop).unwrap(), "abcdef");
        assert_eq!(string_slice_chars_checked("涟漪语言", 1, 3, noop).unwrap(), "漪语");
        assert_eq!(string_index_of_checked("a.b.c", ".", 0, noop).unwrap(), 1);
        assert_eq!(string_index_of_checked("a.b.c", ".", 2, noop).unwrap(), 3);
        assert_eq!(string_index_of_checked("a.b.c", ".", 4, noop).unwrap(), -1);
        assert_eq!(string_index_of_checked("涟漪语言", "语", 0, noop).unwrap(), 2);
        assert_eq!(string_index_of_checked("涟漪语言", "语", 3, noop).unwrap(), -1);
        assert_eq!(string_index_of_checked("abc", "", 2, noop).unwrap(), 2);
        assert_eq!(string_index_of_checked("abc", "", 4, noop).unwrap(), -1);
    }

    #[test]
    fn base64url_and_hex_to_base64url_roundtrip_and_reject_invalid() {
        let enc = codec_base64url_encode_checked("{\"alg\":\"HS256\",\"typ\":\"JWT\"}", noop).unwrap();
        assert_eq!(enc, "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9");
        assert_eq!(
            codec_base64url_decode_checked(&enc, noop).unwrap(),
            "+{\"alg\":\"HS256\",\"typ\":\"JWT\"}"
        );
        // Non-canonical trailing bits must be rejected identically to qi_std.codec.
        assert_eq!(
            codec_base64url_decode_checked("AB", noop).unwrap(),
            "-non-canonical trailing base64 bits"
        );
        // Hex to base64url (e.g. 32-byte HMAC-SHA256 digest)
        let b64 = codec_hex_to_base64url_checked("000102ff", noop).unwrap();
        assert_eq!(b64, "+AAEC_w");
        assert_eq!(
            codec_hex_to_base64url_checked("abc", noop).unwrap(),
            "-hex input length must be even"
        );
    }

    #[test]
    fn slice_and_index_of_saturate_large_i64_indices_and_cancel_cooperatively() {
        // Large i64 indices beyond u32::MAX must saturate safely (critical on wasm32).
        let huge = (1_i64 << 33) + 1;
        assert_eq!(string_slice_chars_checked("abcdef", 1, huge, noop).unwrap(), "bcdef");
        assert_eq!(string_slice_chars_checked("abcdef", huge, i64::MAX, noop).unwrap(), "");
        assert_eq!(string_index_of_checked("abcdef", "b", huge, noop).unwrap(), -1);
        assert_eq!(string_index_of_checked("abcdef", "", huge, noop).unwrap(), -1);

        // Cooperative cancellation triggers mid-scan on long ASCII strings.
        let haystack = format!("{}needle", "a".repeat(20_000));
        let mut ticks = 0u64;
        let err = string_index_of_checked(&haystack, "needle", 0, |w| {
            ticks += w;
            if ticks >= 32 {
                Err("cancelled")
            } else {
                Ok(())
            }
        });
        assert_eq!(err, Err("cancelled"));

        // Large non-matching Unicode slice also cancels cooperatively.
        let unicode = "中".repeat(10_000);
        let mut slice_ticks = 0u64;
        let slice_err = string_slice_chars_checked(&unicode, 0, 9_000, |w| {
            slice_ticks += w;
            if slice_ticks >= 32 {
                Err("cancelled")
            } else {
                Ok(())
            }
        });
        assert_eq!(slice_err, Err("cancelled"));
    }

    #[test]
    fn base64url_and_hex_premeter_before_allocating() {
        let reject_first = |_: u64| -> Result<(), &'static str> { Err("budget") };
        assert_eq!(codec_base64url_encode_checked("abcdef", reject_first), Err("budget"));
        assert_eq!(codec_base64url_decode_checked("YWJjZGVm", reject_first), Err("budget"));
        assert_eq!(codec_hex_to_base64url_checked("616263646566", reject_first), Err("budget"));
    }
}
