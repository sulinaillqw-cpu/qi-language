//! Pure, deterministic, `#![forbid(unsafe_code)]`, zero-dependency cryptographic
//! primitives for the shared Lianyi / Qi standard library.
//!
//! Standards compliance:
//! - SHA-256: NIST FIPS 180-4
//! - HMAC-SHA256: RFC 2104 / RFC 4231
//! - Constant-time equality: fixed-iteration XOR accumulator over raw UTF-8 bytes
//!
//! Streaming helpers allow the checked VM to charge exact per-block work and
//! observe cancellation/deadline boundaries on large inputs without allocating
//! full padded copies.

/// Number of bytes processed per SHA-256 compression block.
pub const SHA256_BLOCK_BYTES: usize = 64;

/// Deterministic work units charged by the checked VM per 64-byte SHA-256
/// compression block.
pub const SHA256_BLOCK_WORK: u64 = 64;

const K: [u32; 64] = [
    0x428a_2f98, 0x7137_4491, 0xb5c0_fbcf, 0xe9b5_dba5, 0x3956_c25b, 0x59f1_11f1, 0x923f_82a4,
    0xab1c_5ed5, 0xd807_aa98, 0x1283_5b01, 0x2431_85be, 0x550c_7dc3, 0x72be_5d74, 0x80de_b1fe,
    0x9bdc_06a7, 0xc19b_f174, 0xe49b_69c1, 0xefbe_4786, 0x0fc1_9dc6, 0x240c_a1cc, 0x2de9_2c6f,
    0x4a74_84aa, 0x5cb0_a9dc, 0x76f9_88da, 0x983e_5152, 0xa831_c66d, 0xb003_27c8, 0xbf59_7fc7,
    0xc6e0_0bf3, 0xd5a7_9147, 0x06ca_6351, 0x1429_2967, 0x27b7_0a85, 0x2e1b_2138, 0x4d2c_6dfc,
    0x5338_0d13, 0x650a_7354, 0x766a_0abb, 0x81c2_c92e, 0x9272_2c85, 0xa2bf_e8a1, 0xa81a_664b,
    0xc24b_8b70, 0xc76c_51a3, 0xd192_e819, 0xd699_0624, 0xf40e_3585, 0x106a_a070, 0x19a4_c116,
    0x1e37_6c08, 0x2748_774c, 0x34b0_bcb5, 0x391c_0cb3, 0x4ed8_aa4a, 0x5b9c_ca4f, 0x682e_6ff3,
    0x748f_82ee, 0x78a5_636f, 0x84c8_7814, 0x8cc7_0208, 0x90be_fffa, 0xa450_6ceb, 0xbef9_a3f7,
    0xc671_78f2,
];

const IV: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

/// Incremental FIPS 180-4 SHA-256 compression state with zero heap allocation.
#[derive(Debug, Clone)]
pub struct Sha256State {
    h: [u32; 8],
    buf: [u8; SHA256_BLOCK_BYTES],
    buf_len: usize,
    total_bytes: u64,
}

impl Default for Sha256State {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256State {
    /// Creates a fresh SHA-256 state initialized with the FIPS 180-4 IV.
    pub const fn new() -> Self {
        Self {
            h: IV,
            buf: [0u8; SHA256_BLOCK_BYTES],
            buf_len: 0,
            total_bytes: 0,
        }
    }

    /// Compresses one exact 64-byte block into the running state.
    pub fn compress_block(&mut self, block: &[u8; SHA256_BLOCK_BYTES]) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let off = i * 4;
            w[i] = u32::from_be_bytes([block[off], block[off + 1], block[off + 2], block[off + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = self.h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.h[0] = self.h[0].wrapping_add(a);
        self.h[1] = self.h[1].wrapping_add(b);
        self.h[2] = self.h[2].wrapping_add(c);
        self.h[3] = self.h[3].wrapping_add(d);
        self.h[4] = self.h[4].wrapping_add(e);
        self.h[5] = self.h[5].wrapping_add(f);
        self.h[6] = self.h[6].wrapping_add(g);
        self.h[7] = self.h[7].wrapping_add(hh);
    }

    /// Feeds `data` into the state, invoking `on_block` right before every
    /// 64-byte compression so callers can enforce cooperative work budgets and
    /// cancellation/deadline checkpoints.
    pub fn update_checked<E>(
        &mut self,
        mut data: &[u8],
        mut on_block: impl FnMut() -> Result<(), E>,
    ) -> Result<(), E> {
        self.total_bytes = self.total_bytes.wrapping_add(data.len() as u64);

        if self.buf_len > 0 {
            let needed = SHA256_BLOCK_BYTES - self.buf_len;
            if data.len() < needed {
                self.buf[self.buf_len..self.buf_len + data.len()].copy_from_slice(data);
                self.buf_len += data.len();
                return Ok(());
            }
            self.buf[self.buf_len..SHA256_BLOCK_BYTES].copy_from_slice(&data[..needed]);
            on_block()?;
            let block = self.buf;
            self.compress_block(&block);
            self.buf_len = 0;
            data = &data[needed..];
        }

        while data.len() >= SHA256_BLOCK_BYTES {
            on_block()?;
            let block: [u8; SHA256_BLOCK_BYTES] = data[..SHA256_BLOCK_BYTES]
                .try_into()
                .expect("slice length checked to 64");
            self.compress_block(&block);
            data = &data[SHA256_BLOCK_BYTES..];
        }

        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
        Ok(())
    }

    /// Finalizes FIPS 180-4 padding and returns the 32-byte digest, calling
    /// `on_block` before each final padding block (1 block when tail < 56
    /// bytes, 2 blocks otherwise).
    pub fn finalize_checked<E>(
        mut self,
        mut on_block: impl FnMut() -> Result<(), E>,
    ) -> Result<[u8; 32], E> {
        let bit_len = self.total_bytes.wrapping_mul(8);
        let mut block = [0u8; SHA256_BLOCK_BYTES];
        block[..self.buf_len].copy_from_slice(&self.buf[..self.buf_len]);
        block[self.buf_len] = 0x80;

        if self.buf_len >= 56 {
            on_block()?;
            self.compress_block(&block);
            block = [0u8; SHA256_BLOCK_BYTES];
        }

        block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        on_block()?;
        self.compress_block(&block);

        let mut digest = [0u8; 32];
        for (i, word) in self.h.iter().enumerate() {
            digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        Ok(digest)
    }
}

/// Formats a 32-byte digest as a 64-character lowercase hexadecimal string.
pub fn digest_to_hex(digest: &[u8; 32]) -> String {
    let mut out = String::with_capacity(64);
    for &byte in digest {
        out.push(HEX_LOWER[(byte >> 4) as usize] as char);
        out.push(HEX_LOWER[(byte & 0x0f) as usize] as char);
    }
    out
}

/// Computes SHA-256 over `data`, invoking `on_block` before every 64-byte
/// compression block.
pub fn sha256_bytes_checked<E>(
    data: &[u8],
    mut on_block: impl FnMut() -> Result<(), E>,
) -> Result<[u8; 32], E> {
    let mut state = Sha256State::new();
    state.update_checked(data, &mut on_block)?;
    state.finalize_checked(&mut on_block)
}

/// Computes HMAC-SHA256 (RFC 2104) over `(key, message)`, invoking `on_block`
/// before every 64-byte SHA-256 compression block.
pub fn hmac_sha256_bytes_checked<E>(
    key: &[u8],
    message: &[u8],
    mut on_block: impl FnMut() -> Result<(), E>,
) -> Result<[u8; 32], E> {
    let mut key_block = [0u8; SHA256_BLOCK_BYTES];
    if key.len() > SHA256_BLOCK_BYTES {
        let hashed = sha256_bytes_checked(key, &mut on_block)?;
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut ipad = [0x36u8; SHA256_BLOCK_BYTES];
    let mut opad = [0x5cu8; SHA256_BLOCK_BYTES];
    for i in 0..SHA256_BLOCK_BYTES {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }

    let mut inner = Sha256State::new();
    inner.update_checked(&ipad, &mut on_block)?;
    inner.update_checked(message, &mut on_block)?;
    let inner_digest = inner.finalize_checked(&mut on_block)?;

    let mut outer = Sha256State::new();
    outer.update_checked(&opad, &mut on_block)?;
    outer.update_checked(&inner_digest, &mut on_block)?;
    outer.finalize_checked(&mut on_block)
}

/// Pure lowercase hexadecimal FIPS 180-4 SHA-256 digest of a UTF-8 string.
pub fn crypto_sha256(text: &str) -> String {
    let Ok(digest) = sha256_bytes_checked::<std::convert::Infallible>(text.as_bytes(), || Ok(()));
    digest_to_hex(&digest)
}

/// Pure lowercase hexadecimal RFC 2104 HMAC-SHA256 tag of `message` under `key`.
pub fn crypto_hmac_sha256(key: &str, message: &str) -> String {
    let Ok(digest) = hmac_sha256_bytes_checked::<std::convert::Infallible>(
        key.as_bytes(),
        message.as_bytes(),
        || Ok(()),
    );
    digest_to_hex(&digest)
}

/// Constant-time equality over raw UTF-8 bytes with chunked cooperative
/// metering callback `on_chunk(chunk_len)`.
pub fn constant_time_eq_checked<E>(
    left: &str,
    right: &str,
    mut on_chunk: impl FnMut(usize) -> Result<(), E>,
) -> Result<bool, E> {
    let a = left.as_bytes();
    let b = right.as_bytes();
    let max_len = a.len().max(b.len());
    let mut diff: usize = a.len() ^ b.len();

    if max_len == 0 {
        on_chunk(1)?;
        return Ok(true);
    }

    let mut offset = 0usize;
    while offset < max_len {
        let end = (offset + SHA256_BLOCK_BYTES).min(max_len);
        on_chunk(end - offset)?;
        for i in offset..end {
            let ba = if i < a.len() { a[i] } else { 0 };
            let bb = if i < b.len() { b[i] } else { 0 };
            diff |= (ba ^ bb) as usize;
        }
        offset = end;
    }
    Ok(diff == 0)
}

/// Fixed-iteration constant-time UTF-8 string comparison without early exit.
pub fn crypto_constant_time_eq(left: &str, right: &str) -> bool {
    let Ok(equal) = constant_time_eq_checked::<std::convert::Infallible>(left, right, |_| Ok(()));
    equal
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fips_180_4_sha256_vectors() {
        assert_eq!(
            crypto_sha256(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            crypto_sha256("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            crypto_sha256("abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        // Exact 55-byte (1 block) vs 56-byte (2 blocks) padding boundary
        let s55 = "a".repeat(55);
        let s56 = "a".repeat(56);
        let mut blocks55 = 0usize;
        let d55 = sha256_bytes_checked::<()>(s55.as_bytes(), || {
            blocks55 += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(blocks55, 1);
        assert_eq!(
            digest_to_hex(&d55),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        let mut blocks56 = 0usize;
        let d56 = sha256_bytes_checked::<()>(s56.as_bytes(), || {
            blocks56 += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(blocks56, 2);
        assert_eq!(
            digest_to_hex(&d56),
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"
        );
    }

    #[test]
    fn rfc_4231_hmac_sha256_vectors() {
        // RFC 4231 Test Case 2: key = "Jefe", data = "what do ya want for nothing?"
        assert_eq!(
            crypto_hmac_sha256("Jefe", "what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Key longer than 64 bytes (exercises key pre-hash path, verified against Python hashlib)
        let long_key = "k".repeat(131);
        assert_eq!(
            crypto_hmac_sha256(&long_key, "Test Using Larger Than Block-Size Key"),
            "46ac33ede86549300c0bf2805f311de06f51067bcac093c959fafa72295111ae"
        );
        // RFC 7519 HS256 signing input check (verified against Python hmac+hashlib)
        assert_eq!(
            crypto_hmac_sha256(
                "secret-key",
                "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0"
            ),
            "345882784dd4e0f11379e0994d6a19aa86f77760242cace4025712ed3615676e"
        );
    }

    #[test]
    fn constant_time_eq_and_cooperative_abort() {
        assert!(crypto_constant_time_eq("", ""));
        assert!(crypto_constant_time_eq("abc123", "abc123"));
        assert!(!crypto_constant_time_eq("abc123", "abc124"));
        assert!(!crypto_constant_time_eq("abc", "abcd"));

        let big = "x".repeat(64 * 10);
        let mut seen = 0usize;
        let err = sha256_bytes_checked(big.as_bytes(), || {
            seen += 1;
            if seen == 3 {
                Err("stopped")
            } else {
                Ok(())
            }
        });
        assert_eq!(err, Err("stopped"));
        assert_eq!(seen, 3);
    }
}
