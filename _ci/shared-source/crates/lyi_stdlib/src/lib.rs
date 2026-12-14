#![forbid(unsafe_code)]

//! Host-independent implementations for the Lianyi standard-library prelude
//! functions.
//!
//! This crate intentionally has no I/O or platform-path dependency. Its path
//! classification is a documented lexical contract, so compiling on Windows or
//! Linux produces the same answer for the same UTF-8 string. The single
//! host-input operation (`read_line`) is deliberately NOT here: it lives at
//! the VM instruction boundary as a documented effect.

mod aho_corasick;
mod crypto;
mod fast_json;
mod fast_net;
mod fast_pattern;
mod fast_text_codec;
mod float;
pub use aho_corasick::{
    AcMatch, ByteClassAhoCorasick, CompactAcDfa, MAX_AC_PATTERNS, MAX_AC_STATES,
    MAX_AC_TABLE_CELLS, MAX_AC_TOTAL_BYTES,
};
pub use crypto::{
    constant_time_eq_checked, crypto_constant_time_eq, crypto_hmac_sha256, crypto_sha256,
    digest_to_hex, hmac_sha256_bytes_checked, sha256_bytes_checked, Sha256State,
    SHA256_BLOCK_BYTES, SHA256_BLOCK_WORK,
};
pub use fast_json::{json_query_native_checked, JSON_QUERY_NATIVE_NAME};
pub use fast_net::{net_inspect_native_checked, NET_INSPECT_NATIVE_NAME};
pub use fast_pattern::{pattern_exec_native_checked, PATTERN_EXEC_NATIVE_NAME};
pub use fast_text_codec::{
    codec_base64url_decode_checked, codec_base64url_encode_checked, codec_hex_to_base64url_checked,
    string_index_of_checked, string_slice_chars_checked, string_to_lower_ascii_checked,
    string_to_upper_ascii_checked, string_trim_ascii_checked, CODEC_BASE64URL_DECODE_NAME,
    CODEC_BASE64URL_ENCODE_NAME, CODEC_HEX_TO_BASE64URL_NAME, FAST_OP_CHUNK_BYTES,
    FAST_OP_CHUNK_WORK, STRING_INDEX_OF_NAME, STRING_SLICE_CHARS_NAME, STRING_TO_LOWER_ASCII_NAME,
    STRING_TO_UPPER_ASCII_NAME, STRING_TRIM_ASCII_NAME,
};
pub use float::{
    float_from_string, float_to_int, float_to_string, int_to_float, FiniteFloat, FloatError,
};
pub const CRYPTO_SHA256_NAME: &str = "crypto_sha256";
pub const CRYPTO_HMAC_SHA256_NAME: &str = "crypto_hmac_sha256";
pub const CRYPTO_CONSTANT_TIME_EQ_NAME: &str = "crypto_constant_time_eq";
pub const FLOAT_FROM_STRING_NAME: &str = "float_from_string";
pub const FLOAT_TO_STRING_NAME: &str = "float_to_string";
pub const INT_TO_FLOAT_NAME: &str = "int_to_float";
pub const FLOAT_TO_INT_NAME: &str = "float_to_int";

/// Stable pre-imported source name for [`string_is_empty`].
pub const STRING_IS_EMPTY_NAME: &str = "string_is_empty";
/// Stable pre-imported source name for [`path_is_absolute`].
pub const PATH_IS_ABSOLUTE_NAME: &str = "path_is_absolute";
/// Stable pre-imported source name for [`string_concat`].
pub const STRING_CONCAT_NAME: &str = "string_concat";
/// Stable pre-imported source name for [`string_contains`].
pub const STRING_CONTAINS_NAME: &str = "string_contains";
/// Stable pre-imported source name for [`string_length`].
pub const STRING_LENGTH_NAME: &str = "string_length";
/// Stable pre-imported source name for [`string_char_at`].
pub const STRING_CHAR_AT_NAME: &str = "string_char_at";
/// Stable pre-imported source name for [`string_from_char`].
pub const STRING_FROM_CHAR_NAME: &str = "string_from_char";
/// Stable pre-imported source name for [`string_with_char_at`].
pub const STRING_WITH_CHAR_AT_NAME: &str = "string_with_char_at";
/// Stable pre-imported source name for [`int_from_string`].
pub const INT_FROM_STRING_NAME: &str = "int_from_string";
/// Stable pre-imported source name for [`string_equals`].
pub const STRING_EQUALS_NAME: &str = "string_equals";
/// Stable pre-imported source name for [`int_to_string`].
pub const INT_TO_STRING_NAME: &str = "int_to_string";

/// Returns exactly whether the supplied Rust UTF-8 string has no bytes.
///
/// No whitespace trimming, normalization, allocation, or host interaction is
/// performed; this is deliberately equivalent to [`str::is_empty`].
pub fn string_is_empty(value: &str) -> bool {
    value.is_empty()
}

/// Concatenates two UTF-8 strings without normalization or host interaction.
///
/// The result preserves the exact byte sequence of `left` followed by the
/// exact byte sequence of `right`. This is a pure value operation: it does
/// not inspect locale, filesystem state, environment variables, or platform
/// text APIs.
pub fn string_concat(left: &str, right: &str) -> String {
    let mut result = String::with_capacity(left.len().saturating_add(right.len()));
    result.push_str(left);
    result.push_str(right);
    result
}

/// Returns whether `needle` occurs in `value` as an exact UTF-8 substring.
///
/// This follows [`str::contains`], including the stable rule that every string
/// contains the empty string. It performs no normalization, locale-sensitive
/// matching, allocation, or host interaction.
pub fn string_contains(value: &str, needle: &str) -> bool {
    value.contains(needle)
}

/// Classifies a string as fully anchored by the cross-platform lexical path
/// contract.
///
/// A value is absolute exactly when it begins with `/`, begins with two
/// backslashes (the UNC namespace prefix), or starts with an ASCII drive letter
/// followed by `:/` or `:\`. A drive-relative `C:child`, a single-leading-
/// backslash path, and every other relative form are false. The predicate does
/// not validate a UNC server/share, inspect a filesystem, resolve dot segments,
/// or call platform-native path APIs.
pub fn path_is_absolute(value: &str) -> bool {
    let bytes = value.as_bytes();
    let drive_rooted = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');

    value.starts_with('/') || value.starts_with("\\\\") || drive_rooted
}

/// Returns the number of Unicode scalar values (characters) in `value`.
///
/// This is a character count, not a byte count: `"涟漪"` is 2. No
/// normalization or host interaction is performed.
pub fn string_length(value: &str) -> usize {
    if value.is_ascii() {
        return value.len();
    }
    value.chars().count()
}

/// Returns the Unicode scalar value at zero-based character `index`.
///
/// Returns `None` when `index` is at or past [`string_length`]. Indexing is by
/// character position, not byte offset, so multi-byte characters stay
/// addressable. No normalization or host interaction is performed.
pub fn string_char_at(value: &str, index: usize) -> Option<u32> {
    let bytes = value.as_bytes();
    if index >= bytes.len() {
        return None;
    }
    if bytes[..=index].is_ascii() {
        return Some(bytes[index] as u32);
    }
    value.chars().nth(index).map(|character| character as u32)
}

/// Builds a one-character string from a Unicode scalar value.
///
/// Returns `None` for surrogates (U+D800..=U+DFFF) and values above U+10FFFF,
/// which have no Unicode character meaning.
pub fn string_from_char(code: u32) -> Option<String> {
    char::from_u32(code).map(|character| character.to_string())
}

/// Replaces the character at zero-based character `index` with `code`.
///
/// Returns `None` when `index` is out of range or `code` is not a valid
/// Unicode scalar value. All other characters are preserved byte-for-byte.
pub fn string_with_char_at(value: &str, index: usize, code: u32) -> Option<String> {
    let replacement = char::from_u32(code)?;
    let mut result = String::with_capacity(value.len() + replacement.len_utf8());
    let mut replaced = false;
    for (position, existing) in value.chars().enumerate() {
        if position == index {
            result.push(replacement);
            replaced = true;
        } else {
            result.push(existing);
        }
    }
    if replaced {
        Some(result)
    } else {
        None
    }
}

/// Parses `value` as a signed 64-bit decimal integer.
///
/// Accepts an optional leading `+` or `-` followed by ASCII digits only, with
/// no whitespace, separators, or other text. Returns `None` for any other
/// input, including empty strings and out-of-range magnitudes.
pub fn int_from_string(value: &str) -> Option<i64> {
    value.parse::<i64>().ok()
}

/// Returns whether two strings are exactly equal, byte for byte.
///
/// This is [`str::eq`]: no case folding, no Unicode normalization, no
/// trimming, and no host interaction. Differing lengths are never equal.
pub fn string_equals(left: &str, right: &str) -> bool {
    left == right
}

/// Renders a signed 64-bit integer as its plain decimal text form.
///
/// The result uses an ASCII `-` for negatives and no separators, sign for
/// positives, or padding. `int_from_string` parses this form back exactly.
pub fn int_to_string(value: i64) -> String {
    value.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_emptiness_matches_rust_without_normalization() {
        assert!(string_is_empty(""));
        assert!(!string_is_empty(" "));
        assert!(!string_is_empty("涟漪"));
    }

    #[test]
    fn string_composition_preserves_utf8_and_empty_input_contracts() {
        assert_eq!(string_concat("", ""), "");
        assert_eq!(string_concat("涟", "漪"), "涟漪");
        assert_eq!(string_concat("left", ""), "left");

        assert!(string_contains("涟漪语言", "漪语"));
        assert!(string_contains("text", ""));
        assert!(!string_contains("涟漪", "语言"));
    }

    #[test]
    fn lexical_absolute_paths_are_platform_independent() {
        for path in [
            "/",
            "/workspace/main.lyi",
            "//network-like-posix-prefix",
            "C:/workspace/main.lyi",
            "z:\\workspace\\main.lyi",
            "D:/",
            "\\\\server\\share",
            "\\\\",
        ] {
            assert!(path_is_absolute(path), "expected absolute: {path:?}");
        }

        for path in [
            "",
            "relative/file.lyi",
            "./relative",
            "../relative",
            "C:relative",
            "C:",
            "1:/not-a-drive",
            "\\relative",
            "\\",
        ] {
            assert!(!path_is_absolute(path), "expected relative: {path:?}");
        }
    }

    #[test]
    fn character_access_is_by_char_position_with_checked_bounds() {
        assert_eq!(string_length(""), 0);
        assert_eq!(string_length("board"), 5);
        assert_eq!(string_length("涟漪"), 2);

        assert_eq!(string_char_at("board", 0), Some(b'b' as u32));
        assert_eq!(string_char_at("涟漪", 1), Some('漪' as u32));
        assert_eq!(string_char_at("board", 5), None);

        assert_eq!(string_from_char(b'X' as u32), Some("X".to_string()));
        assert_eq!(string_from_char(0xD800), None, "surrogates are invalid");
        assert_eq!(string_from_char(0x110000), None);

        assert_eq!(
            string_with_char_at("board", 2, b'X' as u32),
            Some("boXrd".to_string())
        );
        assert_eq!(string_with_char_at("board", 5, b'X' as u32), None);
        assert_eq!(string_with_char_at("board", 0, 0xD800), None);
    }

    #[test]
    fn integer_parsing_is_strict_decimal_with_optional_sign() {
        assert_eq!(int_from_string("0"), Some(0));
        assert_eq!(int_from_string("-7"), Some(-7));
        assert_eq!(int_from_string("+42"), Some(42));
        assert_eq!(
            int_from_string("-9223372036854775808"),
            Some(i64::MIN),
            "the minimum magnitude must round-trip"
        );
        assert_eq!(int_from_string("9223372036854775808"), None);
        assert_eq!(int_from_string(""), None);
        assert_eq!(int_from_string(" 7"), None, "no whitespace is accepted");
        assert_eq!(int_from_string("7x"), None);
        assert_eq!(int_from_string("3.5"), None);
    }

    #[test]
    fn string_equality_is_exact_and_int_rendering_round_trips() {
        assert!(string_equals("", ""));
        assert!(string_equals("board", "board"));
        assert!(string_equals("涟漪", "涟漪"));
        assert!(!string_equals("board", "boards"));
        assert!(!string_equals("Board", "board"), "no case folding");

        assert_eq!(int_to_string(0), "0");
        assert_eq!(int_to_string(-7), "-7");
        assert_eq!(int_to_string(i64::MIN), "-9223372036854775808");
        for value in [-5, 0, 7, 12345, i64::MAX, i64::MIN] {
            assert_eq!(
                int_from_string(&int_to_string(value)),
                Some(value),
                "render then parse must round-trip {value}"
            );
        }
    }
}
