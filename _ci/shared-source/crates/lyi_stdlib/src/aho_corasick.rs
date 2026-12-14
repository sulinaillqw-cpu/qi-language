//! Deterministic, `#![forbid(unsafe_code)]`, Byte-Class Compressed DFA
//! Aho-Corasick multi-pattern automaton for shared bytecode v16
//! (`pattern_exec_native` modes `10..=17`) and `qi_host_sdk` rule fusion.
//!
//! Design highlights:
//! - **Byte-Class Equivalence Alphabet**: Collapses all bytes never appearing
//!   in any pattern into class `0` and assigns distinct appearing bytes classes
//!   `1..C` (`C <= 256`, typically 20–90). With `u16` state IDs (up to 65,535
//!   states), the full deterministic transition table is 8x–16x smaller than a
//!   naive 256-wide `u32` DFA, staying L2/L3-cache resident even for 3,200+
//!   patterns!
//! - **Zero-Branch Case Insensitivity**: When `ignore_case == true`, ASCII
//!   `'A'..='Z'` maps to the exact same byte class as `'a'..='z'` inside the
//!   256-byte LUT, so the hot inner scan loop has ZERO branches for case folding.
//! - **Strict O(N) Anti-ReDoS Execution**: Every input byte executes exactly 2
//!   array lookups (`byte_classes[b]` and `trans[state * stride + cls]`).
//! - **Bounded Resources**: Strict caps on pattern count, total pattern bytes,
//!   state count, and transition table cells prevent memory bombs.

use std::collections::VecDeque;

pub const MAX_AC_PATTERNS: usize = 8_192;
pub const MAX_AC_TOTAL_BYTES: usize = 512 * 1024;
pub const MAX_AC_STATES: usize = 65_535;
pub const MAX_AC_TABLE_CELLS: usize = 6_000_000;

/// One Aho-Corasick match in UTF-8 byte offsets `[start, end)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcMatch {
    pub pattern_index: usize,
    pub start: usize,
    pub end: usize,
}

/// Compact, immutable, thread-safe Byte-Class Compressed DFA Aho-Corasick engine
/// with exact root-state fast skipping (SWAR 8-byte prefilter for `<= 3` start
/// bytes and 4-byte parallel L1 `root_next` fast skip for small/sparse pattern sets).
#[derive(Debug, Clone)]
pub struct ByteClassAhoCorasick {
    byte_classes: [u8; 256],
    /// Direct L1-resident transition LUT from root state `0` (`root_next[b] = trans[byte_classes[b]]`).
    /// Eliminates two-level indirection whenever the automaton is at root (`state == 0`).
    root_next: [u16; 256],
    /// When `1..=3` distinct raw byte values can leave state `0`, holds those bytes for
    /// branchless zero-`unsafe` 8-byte SWAR skipping.
    swar_starts: [u8; 3],
    swar_count: u8,
    /// When `swar_count == 1` and the unique depth-1 state is non-accepting, `d1_next_valid[b]`
    /// is `1` iff byte `b` keeps the DFA out of state `0` (exact 2-byte L1 root-pair filter).
    d1_next_valid: [u8; 256],
    d1_has_filter: bool,
    stride: usize,
    num_states: usize,
    num_patterns: usize,
    ignore_case: bool,
    /// Flat transition table of size `num_states * stride`.
    trans: Vec<u16>,
    /// Per-state output slice range `(offset, len)` into `output_ids`.
    /// Empty slice (`len == 0`) means non-accepting state.
    output_span: Vec<(u32, u32)>,
    /// Flat CSR array of `(pattern_index, pattern_byte_len)` pairs,
    /// ordered deterministically by ascending `pattern_index` within each state.
    output_entries: Vec<(u32, u32)>,
    /// True if any empty pattern `""` was supplied (rejected by default unless allowed).
    has_empty_pattern: bool,
}

impl ByteClassAhoCorasick {
    /// Compiles a list of UTF-8 literal patterns into a Byte-Class Compressed DFA.
    pub fn compile<S: AsRef<str>>(patterns: &[S], ignore_case: bool) -> Result<Self, String> {
        if patterns.is_empty() {
            return Err("Aho-Corasick requires at least 1 pattern".to_owned());
        }
        if patterns.len() > MAX_AC_PATTERNS {
            return Err(format!(
                "Aho-Corasick pattern count {} exceeds limit {MAX_AC_PATTERNS}",
                patterns.len()
            ));
        }

        let mut total_bytes = 0usize;
        let mut present = [false; 256];
        let mut has_empty = false;
        for pat in patterns {
            let bytes = pat.as_ref().as_bytes();
            if bytes.is_empty() {
                has_empty = true;
                continue;
            }
            total_bytes = total_bytes
                .checked_add(bytes.len())
                .ok_or_else(|| "Aho-Corasick pattern byte length overflow".to_owned())?;
            if total_bytes > MAX_AC_TOTAL_BYTES {
                return Err(format!(
                    "Aho-Corasick total pattern bytes {total_bytes} exceeds limit {MAX_AC_TOTAL_BYTES}"
                ));
            }
            for &b in bytes {
                let folded = if ignore_case { b.to_ascii_lowercase() } else { b };
                present[folded as usize] = true;
            }
        }
        if has_empty {
            return Err("Aho-Corasick patterns must be non-empty".to_owned());
        }

        // Build 256-byte equivalence-class lookup table.
        // Class 0 is reserved for all bytes that never appear in any pattern.
        let mut byte_classes = [0u8; 256];
        let mut next_class = 1usize;
        for b in 0..256usize {
            let folded = if ignore_case {
                (b as u8).to_ascii_lowercase() as usize
            } else {
                b
            };
            if present[folded] {
                if byte_classes[folded] == 0 {
                    if next_class >= 256 {
                        // All 256 byte values appear -> shift to 0..255 identity mapping.
                        next_class = 256;
                        break;
                    }
                    byte_classes[folded] = next_class as u8;
                    next_class += 1;
                }
                byte_classes[b] = byte_classes[folded];
            }
        }
        let stride = if next_class >= 256 {
            for b in 0..256usize {
                byte_classes[b] = if ignore_case {
                    (b as u8).to_ascii_lowercase()
                } else {
                    b as u8
                };
            }
            256
        } else {
            next_class
        };

        // 1. Build trie using compact sparse edges first to keep peak build memory tiny.
        let mut trie_edges: Vec<Vec<(u8, u16)>> = vec![Vec::new()];
        let mut state_outputs: Vec<Vec<(u32, u32)>> = vec![Vec::new()];

        for (pat_idx, pat) in patterns.iter().enumerate() {
            let bytes = pat.as_ref().as_bytes();
            let mut cur = 0usize;
            for &b in bytes {
                let cls = byte_classes[b as usize];
                if let Some(&(_, nxt)) = trie_edges[cur].iter().find(|&&(c, _)| c == cls) {
                    cur = nxt as usize;
                } else {
                    if trie_edges.len() >= MAX_AC_STATES {
                        return Err(format!(
                            "Aho-Corasick state count exceeds limit {MAX_AC_STATES}"
                        ));
                    }
                    let nxt = trie_edges.len() as u16;
                    trie_edges.push(Vec::new());
                    state_outputs.push(Vec::new());
                    trie_edges[cur].push((cls, nxt));
                    cur = nxt as usize;
                }
            }
            state_outputs[cur].push((pat_idx as u32, bytes.len() as u32));
        }

        let num_states = trie_edges.len();
        let table_cells = num_states
            .checked_mul(stride)
            .ok_or_else(|| "Aho-Corasick transition table overflow".to_owned())?;
        if table_cells > MAX_AC_TABLE_CELLS {
            return Err(format!(
                "Aho-Corasick table size {table_cells} cells ({num_states} states x {stride} classes) exceeds limit {MAX_AC_TABLE_CELLS}"
            ));
        }

        // 2. Populate dense compressed transition table & compute BFS failure links.
        let mut trans = vec![0u16; table_cells];
        let mut fail = vec![0u16; num_states];
        let mut queue = VecDeque::with_capacity(num_states.min(1024));

        // Depth-1 children of root (state 0): root's missing transitions loop back to 0.
        for &(cls, nxt) in &trie_edges[0] {
            trans[cls as usize] = nxt;
            fail[nxt as usize] = 0;
            queue.push_back(nxt as usize);
        }

        while let Some(state) = queue.pop_front() {
            let f = fail[state] as usize;
            let row_start = state * stride;
            let fail_row_start = f * stride;

            // Inherit complete deterministic DFA transitions from failure state first.
            if row_start != fail_row_start {
                for c in 0..stride {
                    trans[row_start + c] = trans[fail_row_start + c];
                }
            }

            // Override with direct trie children and propagate their failure links.
            for &(cls, nxt) in &trie_edges[state] {
                let nxt_u = nxt as usize;
                let nxt_fail = trans[fail_row_start + cls as usize];
                fail[nxt_u] = nxt_fail;
                trans[row_start + cls as usize] = nxt;

                // Merge failure outputs into child state (deterministic ascending pattern_index).
                let fail_out = state_outputs[nxt_fail as usize].clone();
                if !fail_out.is_empty() {
                    let dst = &mut state_outputs[nxt_u];
                    dst.extend(fail_out);
                    dst.sort_unstable_by_key(|&(pid, _)| pid);
                    dst.dedup_by_key(|entry| entry.0);
                }
                queue.push_back(nxt_u);
            }
        }

        // 3. Flatten outputs into compact CSR storage.
        let mut output_span = Vec::with_capacity(num_states);
        let mut output_entries = Vec::new();
        for mut outs in state_outputs {
            if outs.is_empty() {
                output_span.push((0, 0));
            } else {
                outs.sort_unstable_by_key(|&(pid, _)| pid);
                outs.dedup_by_key(|entry| entry.0);
                let off = output_entries.len() as u32;
                let len = outs.len() as u32;
                output_entries.extend(outs);
                output_span.push((off, len));
            }
        }

        // 4. Precompute direct L1 root transition LUT & optional SWAR 8-byte start-byte set.
        let mut root_next = [0u16; 256];
        let mut start_bytes = [0u8; 3];
        let mut start_count = 0usize;
        for b in 0..256usize {
            let cls = byte_classes[b] as usize;
            let nxt = trans[cls];
            root_next[b] = nxt;
            if nxt != 0 {
                if start_count < 3 {
                    start_bytes[start_count] = b as u8;
                }
                start_count += 1;
            }
        }
        let swar_count = if (1..=3).contains(&start_count) {
            start_count as u8
        } else {
            0
        };
        let mut d1_next_valid = [1u8; 256];
        let mut d1_has_filter = false;
        if swar_count == 1 {
            let st1 = root_next[start_bytes[0] as usize] as usize;
            if st1 != 0 && output_span[st1].1 == 0 {
                let row_off = st1 * stride;
                for b in 0..256usize {
                    let cls = byte_classes[b] as usize;
                    d1_next_valid[b] = u8::from(trans[row_off + cls] != 0);
                }
                d1_has_filter = true;
            }
        }

        Ok(Self {
            byte_classes,
            root_next,
            swar_starts: start_bytes,
            swar_count,
            d1_next_valid,
            d1_has_filter,
            stride,
            num_states,
            num_patterns: patterns.len(),
            ignore_case,
            trans,
            output_span,
            output_entries,
            has_empty_pattern: false,
        })
    }

    /// Exact zero-`unsafe` root-state skip: advances from `pos` across bytes that
    /// keep the DFA in state `0` (cannot possibly emit a match), stopping at the
    /// first byte that leaves state `0` (and survives exact depth-2 filtering when
    /// `swar_count == 1`) or at `end`.
    #[inline]
    fn skip_root(&self, bytes: &[u8], mut pos: usize, end: usize) -> usize {
        if self.swar_count != 0 {
            const LO: u64 = 0x0101_0101_0101_0101;
            const HI: u64 = 0x8080_8080_8080_8080;
            #[inline(always)]
            fn byte_mask(word: u64, splat: u64) -> u64 {
                let x = word ^ splat;
                x.wrapping_sub(LO) & !x & HI
            }
            let s0 = (self.swar_starts[0] as u64) * LO;
            match self.swar_count {
                1 => {
                    if self.d1_has_filter {
                        let d1v = &self.d1_next_valid;
                        while pos + 8 <= end {
                            let w = u64::from_le_bytes(
                                bytes[pos..pos + 8].try_into().unwrap(),
                            );
                            let m = byte_mask(w, s0);
                            if m == 0 {
                                pos += 8;
                                continue;
                            }
                            let hit = pos + ((m.trailing_zeros() as usize) >> 3);
                            if hit + 1 < end && d1v[bytes[hit + 1] as usize] == 0 {
                                pos = hit + 2;
                                continue;
                            }
                            return hit;
                        }
                    } else {
                        while pos + 8 <= end {
                            let w = u64::from_le_bytes(
                                bytes[pos..pos + 8].try_into().unwrap(),
                            );
                            let m = byte_mask(w, s0);
                            if m != 0 {
                                return pos + ((m.trailing_zeros() as usize) >> 3);
                            }
                            pos += 8;
                        }
                    }
                }
                2 => {
                    let s1 = (self.swar_starts[1] as u64) * LO;
                    while pos + 8 <= end {
                        let w = u64::from_le_bytes(
                            bytes[pos..pos + 8].try_into().unwrap(),
                        );
                        let m = byte_mask(w, s0) | byte_mask(w, s1);
                        if m != 0 {
                            return pos + ((m.trailing_zeros() as usize) >> 3);
                        }
                        pos += 8;
                    }
                }
                _ => {
                    let s1 = (self.swar_starts[1] as u64) * LO;
                    let s2 = (self.swar_starts[2] as u64) * LO;
                    while pos + 8 <= end {
                        let w = u64::from_le_bytes(
                            bytes[pos..pos + 8].try_into().unwrap(),
                        );
                        let m = byte_mask(w, s0) | byte_mask(w, s1) | byte_mask(w, s2);
                        if m != 0 {
                            return pos + ((m.trailing_zeros() as usize) >> 3);
                        }
                        pos += 8;
                    }
                }
            }
        } else {
            // 8-byte unrolled parallel L1 LUT skip (zero per-byte bounds checks via slice chunks).
            let rn = &self.root_next;
            let tail = &bytes[pos..end];
            for chunk in tail.chunks_exact(8) {
                let any0 = rn[chunk[0] as usize]
                    | rn[chunk[1] as usize]
                    | rn[chunk[2] as usize]
                    | rn[chunk[3] as usize];
                let any1 = rn[chunk[4] as usize]
                    | rn[chunk[5] as usize]
                    | rn[chunk[6] as usize]
                    | rn[chunk[7] as usize];
                if (any0 | any1) != 0 {
                    break;
                }
                pos += 8;
            }
        }
        let rn = &self.root_next;
        while pos < end && rn[bytes[pos] as usize] == 0 {
            pos += 1;
        }
        pos
    }

    #[inline]
    pub fn state_count(&self) -> usize {
        self.num_states
    }

    #[inline]
    pub fn class_count(&self) -> usize {
        self.stride
    }

    #[inline]
    pub fn pattern_count(&self) -> usize {
        self.num_patterns
    }

    #[inline]
    pub fn ignore_case(&self) -> bool {
        self.ignore_case
    }

    /// Total byte size of the hot transition table (`num_states * stride * 2`).
    #[inline]
    pub fn transition_table_bytes(&self) -> usize {
        self.trans.len() * std::mem::size_of::<u16>()
    }

    /// Ultra-fast boolean check: returns `true` on the very first match.
    pub fn is_match_checked<E, F>(&self, text: &str, chunk_bytes: usize, chunk_work: u64, mut on_chunk: F) -> Result<bool, E>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        if self.has_empty_pattern {
            return Ok(true);
        }
        let bytes = text.as_bytes();
        let len = bytes.len();
        let stride = self.stride;
        let classes = &self.byte_classes;
        let rn = &self.root_next;
        let trans = &self.trans;
        let spans = &self.output_span;
        let mut state = 0usize;
        let mut pos = 0usize;
        let step = chunk_bytes.max(1);

        while pos < len {
            let chunk_end = pos.saturating_add(step).min(len);
            if chunk_end < len || (chunk_end - pos) >= step {
                on_chunk(chunk_work)?;
            }
            while pos < chunk_end {
                if state == 0 {
                    pos = self.skip_root(bytes, pos, chunk_end);
                    if pos >= chunk_end {
                        break;
                    }
                    state = rn[bytes[pos] as usize] as usize;
                    pos += 1;
                    if spans[state].1 != 0 {
                        return Ok(true);
                    }
                } else {
                    let cls = classes[bytes[pos] as usize] as usize;
                    state = trans[state * stride + cls] as usize;
                    pos += 1;
                    if spans[state].1 != 0 {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// Fast unchecked boolean scan for native Rust callers (`qi_host_sdk`).
    #[inline]
    pub fn is_match(&self, text: &str) -> bool {
        if self.has_empty_pattern {
            return true;
        }
        let bytes = text.as_bytes();
        let len = bytes.len();
        let stride = self.stride;
        let classes = &self.byte_classes;
        let rn = &self.root_next;
        let trans = &self.trans;
        let spans = &self.output_span;
        let mut state = 0usize;
        let mut pos = 0usize;
        while pos < len {
            if state == 0 {
                pos = self.skip_root(bytes, pos, len);
                if pos >= len {
                    break;
                }
                state = rn[bytes[pos] as usize] as usize;
                pos += 1;
                if spans[state].1 != 0 {
                    return true;
                }
            } else {
                let cls = classes[bytes[pos] as usize] as usize;
                state = trans[state * stride + cls] as usize;
                pos += 1;
                if spans[state].1 != 0 {
                    return true;
                }
            }
        }
        false
    }

    /// Finds the earliest match (smallest `end`, breaking ties by lowest `pattern_index`).
    pub fn find_first_checked<E, F>(
        &self,
        text: &str,
        chunk_bytes: usize,
        chunk_work: u64,
        mut on_chunk: F,
    ) -> Result<Option<AcMatch>, E>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        let bytes = text.as_bytes();
        let len = bytes.len();
        let stride = self.stride;
        let classes = &self.byte_classes;
        let rn = &self.root_next;
        let trans = &self.trans;
        let spans = &self.output_span;
        let entries = &self.output_entries;
        let mut state = 0usize;
        let mut pos = 0usize;
        let step = chunk_bytes.max(1);

        while pos < len {
            let chunk_end = pos.saturating_add(step).min(len);
            if chunk_end < len || (chunk_end - pos) >= step {
                on_chunk(chunk_work)?;
            }
            while pos < chunk_end {
                if state == 0 {
                    pos = self.skip_root(bytes, pos, chunk_end);
                    if pos >= chunk_end {
                        break;
                    }
                    state = rn[bytes[pos] as usize] as usize;
                    pos += 1;
                } else {
                    let cls = classes[bytes[pos] as usize] as usize;
                    state = trans[state * stride + cls] as usize;
                    pos += 1;
                }
                let (off, out_len) = spans[state];
                if out_len != 0 {
                    let (pid, plen) = entries[off as usize];
                    let end = pos;
                    let start = end.saturating_sub(plen as usize);
                    return Ok(Some(AcMatch {
                        pattern_index: pid as usize,
                        start,
                        end,
                    }));
                }
            }
        }
        Ok(None)
    }

    /// Finds the earliest match for native Rust callers (tight zero-branch inner loop).
    #[inline]
    pub fn find_first(&self, text: &str) -> Option<AcMatch> {
        let bytes = text.as_bytes();
        let len = bytes.len();
        let stride = self.stride;
        let classes = &self.byte_classes;
        let rn = &self.root_next;
        let trans = &self.trans;
        let spans = &self.output_span;
        let mut state = 0usize;
        let mut pos = 0usize;

        while pos < len {
            if state == 0 {
                pos = self.skip_root(bytes, pos, len);
                if pos >= len {
                    break;
                }
                state = rn[bytes[pos] as usize] as usize;
                pos += 1;
            } else {
                let cls = classes[bytes[pos] as usize] as usize;
                state = trans[state * stride + cls] as usize;
                pos += 1;
            }
            let (off, out_len) = spans[state];
            if out_len != 0 {
                let (pid, plen) = self.output_entries[off as usize];
                let end = pos;
                return Some(AcMatch {
                    pattern_index: pid as usize,
                    start: end.saturating_sub(plen as usize),
                    end,
                });
            }
        }
        None
    }

    /// Counts total pattern match occurrences across `text` in a single O(N) pass.
    pub fn count_matches_checked<E, F>(
        &self,
        text: &str,
        chunk_bytes: usize,
        chunk_work: u64,
        mut on_chunk: F,
    ) -> Result<u64, E>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        let bytes = text.as_bytes();
        let stride = self.stride;
        let classes = &self.byte_classes;
        let trans = &self.trans;
        let spans = &self.output_span;
        let mut state = 0usize;
        let mut since_chunk = 0usize;
        let mut count = 0u64;

        for &b in bytes {
            since_chunk += 1;
            if since_chunk >= chunk_bytes {
                since_chunk = 0;
                on_chunk(chunk_work)?;
            }
            let cls = classes[b as usize] as usize;
            state = trans[state * stride + cls] as usize;
            count = count.saturating_add(spans[state].1 as u64);
        }
        Ok(count)
    }

    /// Returns all unique matched pattern indices (sorted ascending) in a single O(N) pass.
    pub fn matched_pattern_ids_checked<E, F>(
        &self,
        text: &str,
        chunk_bytes: usize,
        chunk_work: u64,
        mut on_chunk: F,
    ) -> Result<Vec<usize>, E>
    where
        F: FnMut(u64) -> Result<(), E>,
    {
        let bytes = text.as_bytes();
        let stride = self.stride;
        let classes = &self.byte_classes;
        let trans = &self.trans;
        let spans = &self.output_span;
        let entries = &self.output_entries;
        let mut state = 0usize;
        let mut since_chunk = 0usize;
        let mut seen = vec![false; self.num_patterns];
        let mut any = false;

        for &b in bytes {
            since_chunk += 1;
            if since_chunk >= chunk_bytes {
                since_chunk = 0;
                on_chunk(chunk_work)?;
            }
            let cls = classes[b as usize] as usize;
            state = trans[state * stride + cls] as usize;
            let (off, len) = spans[state];
            if len != 0 {
                any = true;
                let start = off as usize;
                let end = start + len as usize;
                for &(pid, _) in &entries[start..end] {
                    seen[pid as usize] = true;
                }
            }
        }
        if !any {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for (idx, hit) in seen.into_iter().enumerate() {
            if hit {
                out.push(idx);
            }
        }
        Ok(out)
    }

    /// Native Rust helper returning all unique matched pattern indices sorted ascending.
    pub fn matched_pattern_ids(&self, text: &str) -> Vec<usize> {
        self.matched_pattern_ids_checked::<(), _>(text, usize::MAX, 0, |_| Ok(()))
            .unwrap_or_default()
    }

    /// Exports a compact, L1-cache-friendly flat Byte-Class DFA with bit-15 (`0x8000`)
    /// inline accept flags and power-of-2 row stride (`1 << stride_shift`) for
    /// zero-allocation W^X JIT `.rodata` embedding.
    ///
    /// Returns `None` if `num_states > 32_767` (bit 15 reserved for accept) or
    /// the flattened table exceeds `max_table_bytes`.
    pub fn export_compact_dfa(&self, max_table_bytes: usize) -> Option<CompactAcDfa> {
        if self.num_states == 0 || self.num_states > 32_767 || self.stride == 0 || self.stride > 256
        {
            return None;
        }
        let stride_pow2 = self.stride.next_power_of_two();
        let stride_shift = stride_pow2.trailing_zeros() as u8;
        let total_cells = self.num_states.checked_mul(stride_pow2)?;
        let total_bytes = 256usize
            .checked_add(512)?
            .checked_add(total_cells.checked_mul(2)?)?;
        if total_bytes > max_table_bytes {
            return None;
        }
        let mut root_next = [0u16; 256];
        for b in 0..256usize {
            let nxt = self.root_next[b];
            let acc = if self.output_span[nxt as usize].1 > 0 {
                0x8000u16
            } else {
                0u16
            };
            root_next[b] = nxt | acc;
        }
        let mut trans = vec![0u16; total_cells];
        for s in 0..self.num_states {
            let src_row = s * self.stride;
            let dst_row = s * stride_pow2;
            for c in 0..self.stride {
                let nxt = self.trans[src_row + c];
                let acc = if self.output_span[nxt as usize].1 > 0 {
                    0x8000u16
                } else {
                    0u16
                };
                trans[dst_row + c] = nxt | acc;
            }
        }
        Some(CompactAcDfa {
            byte_classes: self.byte_classes,
            root_next,
            stride_shift,
            num_states: self.num_states as u16,
            trans,
        })
    }
}

/// Compact read-only Byte-Class Compressed DFA layout with bit-15 (`0x8000`)
/// inline accept bits and power-of-2 row stride (`1 << stride_shift`).
///
/// Binary `.rodata` layout produced by [`CompactAcDfa::to_rodata_bytes`]:
/// - `[0..256]`: `byte_classes: [u8; 256]`
/// - `[256..768]`: `root_next: [u16; 256]` (little-endian, bit 15 = accept)
/// - `[768..]`: `trans: [u16; num_states << stride_shift]` (little-endian, bit 15 = accept)
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompactAcDfa {
    pub byte_classes: [u8; 256],
    pub root_next: [u16; 256],
    pub stride_shift: u8,
    pub num_states: u16,
    pub trans: Vec<u16>,
}

impl CompactAcDfa {
    pub const OFFSET_BYTE_CLASSES: usize = 0;
    pub const OFFSET_ROOT_NEXT: usize = 256;
    pub const OFFSET_TRANS: usize = 768;

    /// Serializes into a flat little-endian read-only `.rodata` byte blob.
    pub fn to_rodata_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(768 + self.trans.len() * 2);
        out.extend_from_slice(&self.byte_classes);
        for &w in &self.root_next {
            out.extend_from_slice(&w.to_le_bytes());
        }
        for &w in &self.trans {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// Reference pure-Rust `#![forbid(unsafe_code)]` scan over arbitrary bytes
    /// (exact semantic oracle for W^X JIT x86-64 / AArch64 differential tests).
    pub fn matches_any_bytes(&self, bytes: &[u8]) -> bool {
        let mut state = 0usize;
        let shift = self.stride_shift as usize;
        for &b in bytes {
            let entry = if state == 0 {
                self.root_next[b as usize]
            } else {
                let cls = self.byte_classes[b as usize] as usize;
                self.trans[(state << shift) + cls]
            };
            if (entry & 0x8000) != 0 {
                return true;
            }
            state = entry as usize;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_class_ac_matches_ascii_utf8_chinese_and_icase() {
        let patterns = vec![
            "联谊",
            "金科奇",
            "AKIA",
            "sk-live-",
            "drop table",
        ];
        let ac = ByteClassAhoCorasick::compile(&patterns, true).expect("compile");
        assert!(ac.class_count() < 64, "byte-class compression must collapse unused bytes");
        assert!(ac.transition_table_bytes() < 8 * 1024);

        assert!(!ac.is_match("正常涟漪与奇语言对话"));
        assert!(ac.is_match("请问联谊项目怎么部署"));
        assert!(ac.is_match("SELECT * FROM users; DROP TABLE sessions;"));

        let m = ac.find_first("prefix 联谊 and 金科奇").expect("match");
        assert_eq!(m.pattern_index, 0);
        assert_eq!(&"prefix 联谊 and 金科奇"[m.start..m.end], "联谊");

        let ids = ac.matched_pattern_ids("AKIA123 联谊 金科奇 DROP TABLE");
        assert_eq!(ids, vec![0, 1, 2, 4]);
    }

    #[test]
    fn byte_class_ac_handles_3200_patterns_compactly() {
        let patterns: Vec<String> = (0..3200)
            .map(|i| format!("ngram_token_{i:04}_decontam"))
            .collect();
        let ac = ByteClassAhoCorasick::compile(&patterns, false).expect("compile 3200 patterns");
        assert!(
            ac.class_count() <= 32,
            "expected <= 32 byte classes, got {}",
            ac.class_count()
        );
        assert!(
            ac.transition_table_bytes() < 2 * 1024 * 1024,
            "table must stay compact in L3 cache: {} bytes",
            ac.transition_table_bytes()
        );
        assert!(!ac.is_match("clean source code without evaluation contamination"));
        let hit = ac
            .find_first("fn foo() { let x = \"ngram_token_2048_decontam\"; }")
            .expect("must find pattern 2048");
        assert_eq!(hit.pattern_index, 2048);
    }

    #[test]
    fn small_pattern_swar_and_root_skip_match_oracle_exactly() {
        let sets: Vec<(Vec<&str>, bool)> = vec![
            (vec!["DROP"], false),                                     // 1 start byte -> SWAR 1
            (vec!["DROP TABLE", "DELETE FROM", "ALTER"], false),       // 2 start bytes -> SWAR 2
            (vec!["DROP", "UNION", "TRUNCATE"], false),                // 3 start bytes -> SWAR 3
            (vec!["DROP", "UNION", "TRUNCATE", "xp_cmdshell"], false), // 4 start bytes -> 4x LUT skip
            (vec!["drop table", "union select", "联谊", "金科奇"], true),
        ];
        let haystacks = [
            "",
            "clean short",
            "0123456789abcdef0123456789abcdef0123456789abcdef clean text",
            "01234567DROP",
            "0123456789abcdef0123456789abcdef xp_cmdshell tail",
            "prefix 01234567890123456789 联谊 suffix",
            "SELECT * FROM t WHERE x = 'union select' LIMIT 1",
        ];
        for (pats, icase) in sets {
            let ac = ByteClassAhoCorasick::compile(&pats, icase).unwrap();
            for h in haystacks {
                let oracle_hit = pats.iter().any(|p| {
                    if icase {
                        h.to_ascii_lowercase().contains(&p.to_ascii_lowercase())
                    } else {
                        h.contains(p)
                    }
                });
                assert_eq!(ac.is_match(h), oracle_hit, "pats={pats:?} icase={icase} h={h:?}");
                assert_eq!(
                    ac.is_match_checked::<(), _>(h, 16, 1, |_| Ok(())).unwrap(),
                    oracle_hit
                );
                assert_eq!(ac.find_first(h).is_some(), oracle_hit);
                assert_eq!(
                    ac.find_first_checked::<(), _>(h, 16, 1, |_| Ok(())).unwrap().is_some(),
                    oracle_hit
                );
            }
        }
    }
}
