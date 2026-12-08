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

/// Chunk granularity (bytes/chars) between cooperative work & deadline checks.
pub const FAST_OP_CHUNK_BYTES: usize = 64;
/// Deterministic work units charged per 64-byte/char chunk.
pub const FAST_OP_CHUNK_WORK: u64 = 8;

const B64URL_TABLE: &[u8; 64] =
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

fn charge_chunks<E, F>(units: usize, mut on_chunk: F) -> Result<(), E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let chunks = units.div_ceil(FAST_OP_CHUNK_BYTES).max(1);
    for _ in 0..chunks {
        on_chunk(FAST_OP_CHUNK_WORK)?;
    }
    Ok(())
}

/// Returns the character slice `value[start..end]` with clamping matching
/// `qi_std.text::slice_chars`: `start < 0` clamps to `0`, `end > len` clamps
/// to `len`, and `end <= start` yields `""`.
pub fn string_slice_chars_checked<E, F>(
    value: &str,
    start: i64,
    end: i64,
    mut on_chunk: F,
) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let first = if start < 0 { 0usize } else { start as usize };
    if end <= 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(String::new());
    }
    let last = end as usize;
    if last <= first {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(String::new());
    }

    if value.is_ascii() {
        let len = value.len();
        let s = first.min(len);
        let e = last.min(len);
        if e <= s {
            on_chunk(FAST_OP_CHUNK_WORK)?;
            return Ok(String::new());
        }
        charge_chunks(e - s, on_chunk)?;
        return Ok(value[s..e].to_owned());
    }

    let mut byte_start: Option<usize> = None;
    let mut byte_end = value.len();
    let mut seen_chars = 0usize;
    for (idx, (byte_idx, _)) in value.char_indices().enumerate() {
        if idx % FAST_OP_CHUNK_BYTES == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        if idx == first {
            byte_start = Some(byte_idx);
        }
        if idx == last {
            byte_end = byte_idx;
            break;
        }
        seen_chars = idx + 1;
    }
    let Some(s) = byte_start else {
        if seen_chars == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        return Ok(String::new());
    };
    if byte_end <= s {
        return Ok(String::new());
    }
    Ok(value[s..byte_end].to_owned())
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
    let start = if from < 0 { 0usize } else { from as usize };
    if haystack.is_ascii() && needle.is_ascii() {
        let hlen = haystack.len();
        let nlen = needle.len();
        if nlen == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
            return Ok(if start <= hlen { start as i64 } else { -1 });
        }
        if nlen > hlen || start > hlen - nlen {
            on_chunk(FAST_OP_CHUNK_WORK)?;
            return Ok(-1);
        }
        let search_slice = &haystack[start..];
        let found = search_slice.find(needle);
        let scanned = found.map(|pos| pos + nlen).unwrap_or(search_slice.len());
        charge_chunks(scanned, on_chunk)?;
        return Ok(found.map(|pos| (start + pos) as i64).unwrap_or(-1));
    }

    // General UTF-8 path: find starting byte offset at `start` chars.
    let mut start_byte = None;
    let mut char_count = 0usize;
    for (idx, (byte_idx, _)) in haystack.char_indices().enumerate() {
        if idx % FAST_OP_CHUNK_BYTES == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        if idx == start {
            start_byte = Some(byte_idx);
            break;
        }
        char_count = idx + 1;
    }
    let start_byte = match start_byte {
        Some(b) => b,
        None => {
            if start == char_count && needle.is_empty() {
                on_chunk(FAST_OP_CHUNK_WORK)?;
                return Ok(start as i64);
            }
            on_chunk(FAST_OP_CHUNK_WORK)?;
            return Ok(-1);
        }
    };
    if needle.is_empty() {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok(start as i64);
    }
    let tail = &haystack[start_byte..];
    match tail.find(needle) {
        Some(rel_byte) => {
            charge_chunks(rel_byte + needle.len(), on_chunk)?;
            let rel_chars = tail[..rel_byte].chars().count();
            Ok((start + rel_chars) as i64)
        }
        None => {
            charge_chunks(tail.len(), on_chunk)?;
            Ok(-1)
        }
    }
}

fn encode_base64url_raw<E, F>(bytes: &[u8], mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let n = bytes.len();
    let out_len = (n / 3) * 4 + match n % 3 {
        0 => 0,
        1 => 2,
        _ => 3,
    };
    let mut out = Vec::with_capacity(out_len);
    let mut i = 0usize;
    let mut chunk_bytes = 0usize;
    while i + 3 <= n {
        if chunk_bytes == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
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
        if chunk_bytes == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let b0 = bytes[i] as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[(b0 & 0x03) << 4]);
    } else if rem == 2 {
        if chunk_bytes == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let b0 = bytes[i] as usize;
        let b1 = bytes[i + 1] as usize;
        out.push(B64URL_TABLE[b0 >> 2]);
        out.push(B64URL_TABLE[((b0 & 0x03) << 4) | (b1 >> 4)]);
        out.push(B64URL_TABLE[(b1 & 0x0F) << 2]);
    } else if n == 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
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

    let mut out = Vec::with_capacity((effective / 4) * 3 + 2);
    let full = effective - tail;
    let mut i = 0usize;
    let mut chunk_bytes = 0usize;
    while i < full {
        if chunk_bytes == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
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
        if chunk_bytes == 0 {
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
        if chunk_bytes == 0 {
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
        Ok(decoded) => {
            let mut tagged = String::with_capacity(decoded.len() + 1);
            tagged.push('+');
            tagged.push_str(&decoded);
            Ok(tagged)
        }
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

/// Decodes even-length hex into raw bytes and encodes directly as unpadded
/// RFC 4648 Base64URL, returning `"+<b64url>"` or `"-<error>"`.
pub fn codec_hex_to_base64url_checked<E, F>(hex: &str, mut on_chunk: F) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let raw = hex.as_bytes();
    if raw.len() % 2 != 0 {
        on_chunk(FAST_OP_CHUNK_WORK)?;
        return Ok("-hex input length must be even".to_owned());
    }
    let mut bytes = Vec::with_capacity(raw.len() / 2);
    let mut i = 0usize;
    let mut chunk_bytes = 0usize;
    while i < raw.len() {
        if chunk_bytes == 0 {
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        let hi = hex_nibble(raw[i]);
        let lo = hex_nibble(raw[i + 1]);
        if (hi | lo) < 0 {
            return Ok("-invalid hexadecimal character".to_owned());
        }
        bytes.push(((hi as u8) << 4) | (lo as u8));
        i += 2;
        chunk_bytes += 2;
        if chunk_bytes >= FAST_OP_CHUNK_BYTES {
            chunk_bytes = 0;
        }
    }
    let b64 = encode_base64url_raw(&bytes, on_chunk)?;
    let mut tagged = String::with_capacity(b64.len() + 1);
    tagged.push('+');
    tagged.push_str(&b64);
    Ok(tagged)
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
}
