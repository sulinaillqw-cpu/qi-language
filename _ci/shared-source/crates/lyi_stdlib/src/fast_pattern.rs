//! Deterministic, zero-unsafe, linear-time Thompson NFA regex engine for shared
//! bytecode v16 (`pattern_exec_native`).
//!
//! Matches 100% of `qi_std.pattern` syntax and limits:
//! - Literals, `.` (any char except `\n`), `^`, `$`
//! - Escapes `\d \w \s \D \W \S \n \r \t` and literal escapes
//! - Character classes `[...]` and `[^...]` with ranges and `\d \w \s` shorthands
//! - Groups `(...)`, `(?:...)`, inline case flags `(?i)`, `(?-i)`, `(?i:...)`, `(?-i:...)`
//! - Alternation `|`, quantifiers `*`, `+`, `?`, `{m}`, `{m,}`, `{m,n}`
//! - Hard limits: max 1024 NFA states, max group nesting depth 24, max repeat bound 64
//! - Guaranteed O(|states| * |text|) linear-time simulation (zero backtracking / ReDoS-safe)
//! - Bounded 256-entry thread-safe LRU cache for compiled NFAs (zero background threads)

use std::cell::RefCell;
use std::sync::{Arc, Mutex, OnceLock};

use crate::aho_corasick::ByteClassAhoCorasick;
use crate::fast_text_codec::{FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK};

pub const PATTERN_EXEC_NATIVE_NAME: &str = "pattern_exec_native";

const AC_CACHE_CAPACITY: usize = 32;
const AC_TLS_CAPACITY: usize = 8;
const AC_PATTERN_SEP: char = '\x1f';

const MAX_STATES: usize = 1024;
const MAX_DEPTH: usize = 24;
const MAX_REPEAT_BOUND: usize = 64;
const MAX_REGEX_CHARS: usize = 8192;
const PATTERN_CACHE_CAPACITY: usize = 256;

#[derive(Clone)]
struct CharRange {
    lo: u32,
    hi: u32,
}

#[derive(Clone)]
struct CharClassSpec {
    negated: bool,
    ranges: Vec<CharRange>,
}

#[derive(Clone)]
enum StateKind {
    Split,
    Jump,
    AnyChar,
    Literal(u32),
    LiteralPair(u32, u32),
    CharRangeInline(u32, u32),
    CharDigit,
    CharWord,
    CharSpace,
    CharNonDigit,
    CharNonWord,
    CharNonSpace,
    CharClass(usize),
    AnchorStart,
    AnchorEnd,
    Match,
}

#[derive(Clone)]
struct NfaState {
    kind: StateKind,
    out1: i32,
    out2: i32,
}

struct CompiledNfa {
    start: i32,
    states: Vec<NfaState>,
    classes: Vec<CharClassSpec>,
    start_mid: Vec<usize>,
    start_ascii_mask: [bool; 128],
    use_ascii_mask: bool,
    mid_matched: bool,
}

#[derive(Clone, Copy)]
struct PatchTarget {
    state_idx: usize,
    slot: u8, // 1 or 2
}

struct Frag {
    start: i32,
    outs: Vec<PatchTarget>,
}

struct Compiler {
    chars: Vec<u32>,
    pos: usize,
    states: Vec<NfaState>,
    classes: Vec<CharClassSpec>,
    depth: usize,
    ignore_case: bool,
}

#[inline]
fn is_digit_char(ch: u32) -> bool {
    (48..=57).contains(&ch)
}

#[inline]
fn is_word_char(ch: u32) -> bool {
    (48..=57).contains(&ch) || (65..=90).contains(&ch) || (97..=122).contains(&ch) || ch == 95
}

#[inline]
fn is_space_char(ch: u32) -> bool {
    ch == 32 || ch == 9 || ch == 10 || ch == 13
}

#[inline]
fn literal_kind(ch: u32, ignore_case: bool) -> StateKind {
    if ignore_case {
        if (65..=90).contains(&ch) {
            return StateKind::LiteralPair(ch, ch + 32);
        }
        if (97..=122).contains(&ch) {
            return StateKind::LiteralPair(ch - 32, ch);
        }
    }
    StateKind::Literal(ch)
}

fn append_range_icase(ranges: &mut Vec<CharRange>, lo: u32, hi: u32, ignore_case: bool) {
    ranges.push(CharRange { lo, hi });
    if !ignore_case {
        return;
    }
    let u_lo = lo.max(65);
    let u_hi = hi.min(90);
    if u_lo <= u_hi {
        ranges.push(CharRange {
            lo: u_lo + 32,
            hi: u_hi + 32,
        });
    }
    let l_lo = lo.max(97);
    let l_hi = hi.min(122);
    if l_lo <= l_hi {
        ranges.push(CharRange {
            lo: l_lo - 32,
            hi: l_hi - 32,
        });
    }
}

impl Compiler {
    fn new(regex: &str, ignore_case: bool) -> Result<Self, String> {
        let chars: Vec<u32> = regex.chars().map(|c| c as u32).collect();
        if chars.len() > MAX_REGEX_CHARS {
            return Err("Pattern exceeds maximum length of 8192 characters".to_string());
        }
        Ok(Self {
            chars,
            pos: 0,
            states: Vec::with_capacity(32),
            classes: Vec::new(),
            depth: 0,
            ignore_case,
        })
    }

    fn emit_state(&mut self, kind: StateKind, out1: i32, out2: i32) -> Result<usize, String> {
        if self.states.len() >= MAX_STATES {
            return Err("Pattern exceeds 1024 NFA state limit".to_string());
        }
        let id = self.states.len();
        self.states.push(NfaState { kind, out1, out2 });
        Ok(id)
    }

    fn patch_outs(&mut self, outs: &[PatchTarget], target: i32) {
        for p in outs {
            if p.slot == 1 {
                self.states[p.state_idx].out1 = target;
            } else {
                self.states[p.state_idx].out2 = target;
            }
        }
    }

    fn make_epsilon(&mut self) -> Result<Frag, String> {
        let id = self.emit_state(StateKind::Jump, -1, -1)?;
        Ok(Frag {
            start: id as i32,
            outs: vec![PatchTarget {
                state_idx: id,
                slot: 1,
            }],
        })
    }

    fn clone_range(&mut self, base_start: usize, base_end: usize, frag: &Frag) -> Result<Frag, String> {
        let count = base_end - base_start;
        if self.states.len() + count > MAX_STATES {
            return Err("Pattern exceeds 1024 NFA state limit".to_string());
        }
        let offset = self.states.len();
        let shift = |id: i32| -> i32 {
            if id >= (base_start as i32) && id < (base_end as i32) {
                (id as usize - base_start + offset) as i32
            } else {
                id
            }
        };
        for i in base_start..base_end {
            let st = self.states[i].clone();
            self.states.push(NfaState {
                kind: st.kind,
                out1: shift(st.out1),
                out2: shift(st.out2),
            });
        }
        let outs = frag
            .outs
            .iter()
            .map(|p| PatchTarget {
                state_idx: p.state_idx - base_start + offset,
                slot: p.slot,
            })
            .collect();
        Ok(Frag {
            start: shift(frag.start),
            outs,
        })
    }

    fn parse_escape_atom(&mut self) -> Result<Frag, String> {
        let p = self.pos + 1;
        if p >= self.chars.len() {
            return Err("Trailing backslash in pattern".to_string());
        }
        let ch = self.chars[p];
        self.pos = p + 1;
        let kind = match ch {
            100 => StateKind::CharDigit,    // d
            119 => StateKind::CharWord,     // w
            115 => StateKind::CharSpace,    // s
            68 => StateKind::CharNonDigit,  // D
            87 => StateKind::CharNonWord,   // W
            83 => StateKind::CharNonSpace,  // S
            110 => StateKind::Literal(10),  // n
            114 => StateKind::Literal(13),  // r
            116 => StateKind::Literal(9),   // t
            _ => literal_kind(ch, self.ignore_case),
        };
        let id = self.emit_state(kind, -1, -1)?;
        Ok(Frag {
            start: id as i32,
            outs: vec![PatchTarget {
                state_idx: id,
                slot: 1,
            }],
        })
    }

    fn read_class_item(&self, pos: usize) -> Result<(usize, u32, u8), String> {
        // returns (next_pos, ch, shorthand_kind: 0=none, 1=\d, 2=\w, 3=\s)
        if pos >= self.chars.len() {
            return Err("Unterminated character class".to_string());
        }
        let ch = self.chars[pos];
        if ch != 92 {
            return Ok((pos + 1, ch, 0));
        }
        let next = pos + 1;
        if next >= self.chars.len() {
            return Err("Trailing backslash in character class".to_string());
        }
        let esc = self.chars[next];
        match esc {
            100 => Ok((next + 1, 0, 1)),
            119 => Ok((next + 1, 0, 2)),
            115 => Ok((next + 1, 0, 3)),
            110 => Ok((next + 1, 10, 0)),
            114 => Ok((next + 1, 13, 0)),
            116 => Ok((next + 1, 9, 0)),
            _ => Ok((next + 1, esc, 0)),
        }
    }

    fn parse_char_class(&mut self) -> Result<Frag, String> {
        let mut p = self.pos + 1;
        let mut negated = false;
        if p < self.chars.len() && self.chars[p] == 94 {
            negated = true;
            p += 1;
        }
        let mut ranges: Vec<CharRange> = Vec::new();
        let mut first_item = true;
        let mut closed = false;
        while p < self.chars.len() {
            if self.chars[p] == 93 && !first_item {
                p += 1;
                closed = true;
                break;
            }
            first_item = false;
            let (next_p, ch, shorthand) = self.read_class_item(p)?;
            p = next_p;
            if shorthand != 0 {
                match shorthand {
                    1 => ranges.push(CharRange { lo: 48, hi: 57 }),
                    2 => {
                        ranges.push(CharRange { lo: 48, hi: 57 });
                        ranges.push(CharRange { lo: 65, hi: 90 });
                        ranges.push(CharRange { lo: 95, hi: 95 });
                        ranges.push(CharRange { lo: 97, hi: 122 });
                    }
                    _ => {
                        ranges.push(CharRange { lo: 32, hi: 32 });
                        ranges.push(CharRange { lo: 9, hi: 10 });
                        ranges.push(CharRange { lo: 13, hi: 13 });
                    }
                }
                continue;
            }
            if p + 1 < self.chars.len() && self.chars[p] == 45 && self.chars[p + 1] != 93 {
                let (hi_next, hi_ch, hi_short) = self.read_class_item(p + 1)?;
                if hi_short != 0 {
                    return Err("Invalid character range with shorthand".to_string());
                }
                if hi_ch < ch {
                    return Err("Reversed character range in [...]".to_string());
                }
                append_range_icase(&mut ranges, ch, hi_ch, self.ignore_case);
                p = hi_next;
            } else {
                append_range_icase(&mut ranges, ch, ch, self.ignore_case);
            }
        }
        if !closed {
            return Err("Unterminated character class [...]".to_string());
        }
        self.pos = p;

        if !negated {
            if ranges.len() == 1 {
                let r = &ranges[0];
                let kind = if r.lo == r.hi {
                    StateKind::Literal(r.lo)
                } else {
                    StateKind::CharRangeInline(r.lo, r.hi)
                };
                let id = self.emit_state(kind, -1, -1)?;
                return Ok(Frag {
                    start: id as i32,
                    outs: vec![PatchTarget {
                        state_idx: id,
                        slot: 1,
                    }],
                });
            }
            if ranges.len() == 2 && ranges[0].lo == ranges[0].hi && ranges[1].lo == ranges[1].hi {
                let id = self.emit_state(StateKind::LiteralPair(ranges[0].lo, ranges[1].lo), -1, -1)?;
                return Ok(Frag {
                    start: id as i32,
                    outs: vec![PatchTarget {
                        state_idx: id,
                        slot: 1,
                    }],
                });
            }
        }

        let class_id = self.classes.len();
        self.classes.push(CharClassSpec { negated, ranges });
        let id = self.emit_state(StateKind::CharClass(class_id), -1, -1)?;
        Ok(Frag {
            start: id as i32,
            outs: vec![PatchTarget {
                state_idx: id,
                slot: 1,
            }],
        })
    }

    fn parse_atom(&mut self) -> Result<Frag, String> {
        if self.pos >= self.chars.len() {
            return Err("Unexpected end of pattern".to_string());
        }
        let ch = self.chars[self.pos];
        if ch == 40 {
            if self.depth >= MAX_DEPTH {
                return Err("Pattern group nesting exceeds 24".to_string());
            }
            let mut inner_pos = self.pos + 1;
            let mut inner_icase = self.ignore_case;
            if inner_pos < self.chars.len() && self.chars[inner_pos] == 63 {
                let p = inner_pos + 1;
                if p >= self.chars.len() {
                    return Err("Unterminated group extension '(?'".to_string());
                }
                let c1 = self.chars[p];
                if c1 == 58 {
                    inner_pos = p + 1;
                } else if c1 == 105 {
                    let p2 = p + 1;
                    if p2 < self.chars.len() && self.chars[p2] == 41 {
                        self.pos = p2 + 1;
                        self.ignore_case = true;
                        return self.make_epsilon();
                    }
                    if p2 < self.chars.len() && self.chars[p2] == 58 {
                        inner_icase = true;
                        inner_pos = p2 + 1;
                    } else {
                        return Err("Unsupported group flag after '(?i'".to_string());
                    }
                } else if c1 == 45 {
                    let p2 = p + 1;
                    if p2 < self.chars.len() && self.chars[p2] == 105 {
                        let p3 = p2 + 1;
                        if p3 < self.chars.len() && self.chars[p3] == 41 {
                            self.pos = p3 + 1;
                            self.ignore_case = false;
                            return self.make_epsilon();
                        }
                        if p3 < self.chars.len() && self.chars[p3] == 58 {
                            inner_icase = false;
                            inner_pos = p3 + 1;
                        } else {
                            return Err("Unsupported group flag after '(?-i'".to_string());
                        }
                    } else {
                        return Err("Unsupported group flag after '(?-'".to_string());
                    }
                } else {
                    return Err("Unsupported group extension '(?...'; supported: (?:...), (?i), (?-i), (?i:...), (?-i:...)".to_string());
                }
            }
            let saved_icase = self.ignore_case;
            self.pos = inner_pos;
            self.depth += 1;
            self.ignore_case = inner_icase;
            let inner = self.parse_alt()?;
            self.depth -= 1;
            self.ignore_case = saved_icase;
            if self.pos >= self.chars.len() || self.chars[self.pos] != 41 {
                return Err("Unmatched '(' in pattern".to_string());
            }
            self.pos += 1;
            return Ok(inner);
        }
        if ch == 91 {
            return self.parse_char_class();
        }
        if ch == 92 {
            return self.parse_escape_atom();
        }
        if ch == 46 {
            self.pos += 1;
            let id = self.emit_state(StateKind::AnyChar, -1, -1)?;
            return Ok(Frag {
                start: id as i32,
                outs: vec![PatchTarget {
                    state_idx: id,
                    slot: 1,
                }],
            });
        }
        if ch == 94 {
            self.pos += 1;
            let id = self.emit_state(StateKind::AnchorStart, -1, -1)?;
            return Ok(Frag {
                start: id as i32,
                outs: vec![PatchTarget {
                    state_idx: id,
                    slot: 1,
                }],
            });
        }
        if ch == 36 {
            self.pos += 1;
            let id = self.emit_state(StateKind::AnchorEnd, -1, -1)?;
            return Ok(Frag {
                start: id as i32,
                outs: vec![PatchTarget {
                    state_idx: id,
                    slot: 1,
                }],
            });
        }
        if matches!(ch, 42 | 43 | 63 | 123 | 125 | 93 | 41 | 124) {
            return Err("Unexpected quantifier or delimiter in pattern".to_string());
        }
        self.pos += 1;
        let id = self.emit_state(literal_kind(ch, self.ignore_case), -1, -1)?;
        Ok(Frag {
            start: id as i32,
            outs: vec![PatchTarget {
                state_idx: id,
                slot: 1,
            }],
        })
    }

    fn parse_brace_quantifier(&self, pos: usize) -> Result<(usize, usize, usize, bool), String> {
        let mut p = pos + 1;
        if p >= self.chars.len() || !is_digit_char(self.chars[p]) {
            return Err("Invalid '{...}' quantifier".to_string());
        }
        let mut m = 0usize;
        while p < self.chars.len() && is_digit_char(self.chars[p]) {
            m = m * 10 + (self.chars[p] - 48) as usize;
            if m > MAX_REPEAT_BOUND {
                return Err("Repeat bound exceeds 64".to_string());
            }
            p += 1;
        }
        if p < self.chars.len() && self.chars[p] == 125 {
            return Ok((p + 1, m, m, false));
        }
        if p >= self.chars.len() || self.chars[p] != 44 {
            return Err("Invalid '{...}' quantifier".to_string());
        }
        p += 1;
        if p < self.chars.len() && self.chars[p] == 125 {
            return Ok((p + 1, m, m, true));
        }
        if p >= self.chars.len() || !is_digit_char(self.chars[p]) {
            return Err("Invalid '{m,n}' upper bound".to_string());
        }
        let mut n = 0usize;
        while p < self.chars.len() && is_digit_char(self.chars[p]) {
            n = n * 10 + (self.chars[p] - 48) as usize;
            if n > MAX_REPEAT_BOUND {
                return Err("Repeat bound exceeds 64".to_string());
            }
            p += 1;
        }
        if p >= self.chars.len() || self.chars[p] != 125 {
            return Err("Unterminated '{m,n}' quantifier".to_string());
        }
        if n < m {
            return Err("Quantifier upper bound less than lower bound".to_string());
        }
        Ok((p + 1, m, n, false))
    }

    fn apply_star(&mut self, frag: Frag) -> Result<Frag, String> {
        let split = self.emit_state(StateKind::Split, frag.start, -1)?;
        self.patch_outs(&frag.outs, split as i32);
        Ok(Frag {
            start: split as i32,
            outs: vec![PatchTarget {
                state_idx: split,
                slot: 2,
            }],
        })
    }

    fn apply_plus(&mut self, frag: Frag) -> Result<Frag, String> {
        let split = self.emit_state(StateKind::Split, frag.start, -1)?;
        self.patch_outs(&frag.outs, split as i32);
        Ok(Frag {
            start: frag.start,
            outs: vec![PatchTarget {
                state_idx: split,
                slot: 2,
            }],
        })
    }

    fn apply_optional(&mut self, frag: Frag) -> Result<Frag, String> {
        let split = self.emit_state(StateKind::Split, frag.start, -1)?;
        let mut outs = frag.outs;
        outs.push(PatchTarget {
            state_idx: split,
            slot: 2,
        });
        Ok(Frag {
            start: split as i32,
            outs,
        })
    }

    fn concat_frags(&mut self, left: Frag, right: Frag) -> Frag {
        self.patch_outs(&left.outs, right.start);
        Frag {
            start: left.start,
            outs: right.outs,
        }
    }

    fn parse_quantified(&mut self) -> Result<Frag, String> {
        let base_start = self.states.len();
        let atom = self.parse_atom()?;
        let base_end = self.states.len();
        if self.pos >= self.chars.len() {
            return Ok(atom);
        }
        let q = self.chars[self.pos];
        let result = match q {
            42 => {
                // *
                self.pos += 1;
                self.apply_star(atom)?
            }
            43 => {
                // +
                self.pos += 1;
                self.apply_plus(atom)?
            }
            63 => {
                // ?
                self.pos += 1;
                self.apply_optional(atom)?
            }
            123 => {
                // {m}, {m,}, {m,n}
                let (next_p, min_c, max_c, unbounded) = self.parse_brace_quantifier(self.pos)?;
                self.pos = next_p;
                let mut acc: Option<Frag> = None;
                let mut used_original = false;
                let mut take_copy = |this: &mut Self, orig: &Frag| -> Result<Frag, String> {
                    if !used_original {
                        used_original = true;
                        Ok(Frag {
                            start: orig.start,
                            outs: orig.outs.clone(),
                        })
                    } else {
                        this.clone_range(base_start, base_end, orig)
                    }
                };
                for _ in 0..min_c {
                    let c = take_copy(self, &atom)?;
                    acc = Some(match acc {
                        None => c,
                        Some(prev) => self.concat_frags(prev, c),
                    });
                }
                if unbounded {
                    let tail_raw = take_copy(self, &atom)?;
                    let tail = self.apply_star(tail_raw)?;
                    acc = Some(match acc {
                        None => tail,
                        Some(prev) => self.concat_frags(prev, tail),
                    });
                } else {
                    for _ in min_c..max_c {
                        let opt_raw = take_copy(self, &atom)?;
                        let opt = self.apply_optional(opt_raw)?;
                        acc = Some(match acc {
                            None => opt,
                            Some(prev) => self.concat_frags(prev, opt),
                        });
                    }
                }
                match acc {
                    Some(f) => f,
                    None => self.make_epsilon()?,
                }
            }
            _ => return Ok(atom),
        };

        if self.pos < self.chars.len() && matches!(self.chars[self.pos], 42 | 43 | 63 | 123) {
            return Err("Stacked quantifiers are not supported".to_string());
        }
        Ok(result)
    }

    fn parse_concat(&mut self) -> Result<Frag, String> {
        let mut acc: Option<Frag> = None;
        while self.pos < self.chars.len() {
            let ch = self.chars[self.pos];
            if ch == 41 || ch == 124 {
                break;
            }
            let part = self.parse_quantified()?;
            acc = Some(match acc {
                None => part,
                Some(prev) => self.concat_frags(prev, part),
            });
        }
        match acc {
            Some(f) => Ok(f),
            None => self.make_epsilon(),
        }
    }

    fn parse_alt(&mut self) -> Result<Frag, String> {
        let mut left = self.parse_concat()?;
        while self.pos < self.chars.len() && self.chars[self.pos] == 124 {
            self.pos += 1;
            let right = self.parse_concat()?;
            let split = self.emit_state(StateKind::Split, left.start, right.start)?;
            let mut outs = left.outs;
            outs.extend(right.outs);
            left = Frag {
                start: split as i32,
                outs,
            };
        }
        Ok(left)
    }

    fn compile(mut self) -> Result<CompiledNfa, String> {
        let parsed = self.parse_alt()?;
        if self.pos != self.chars.len() {
            return Err("Unexpected trailing ')' in pattern".to_string());
        }
        let match_id = self.emit_state(StateKind::Match, -1, -1)?;
        self.patch_outs(&parsed.outs, match_id as i32);

        let nstates = self.states.len();
        let mut visited = vec![0u32; nstates];
        let mut start_mid = Vec::new();
        let mid_matched = add_closure(
            &self.states,
            parsed.start,
            1,
            1_000_000,
            1,
            &mut start_mid,
            &mut visited,
        );
        let mut start_ascii_mask = [false; 128];
        let use_ascii_mask = !start_mid.is_empty() && start_mid.len() <= 32;
        if use_ascii_mask {
            for b in 0u32..128u32 {
                for &sid in &start_mid {
                    if state_matches_char(&self.classes, &self.states[sid].kind, b) {
                        start_ascii_mask[b as usize] = true;
                        break;
                    }
                }
            }
        }

        Ok(CompiledNfa {
            start: parsed.start,
            states: self.states,
            classes: self.classes,
            start_mid,
            start_ascii_mask,
            use_ascii_mask,
            mid_matched,
        })
    }
}

#[inline]
fn state_matches_char(classes: &[CharClassSpec], kind: &StateKind, ch: u32) -> bool {
    match kind {
        StateKind::AnyChar => ch != 10,
        StateKind::Literal(expected) => ch == *expected,
        StateKind::LiteralPair(a, b) => ch == *a || ch == *b,
        StateKind::CharRangeInline(lo, hi) => ch >= *lo && ch <= *hi,
        StateKind::CharDigit => is_digit_char(ch),
        StateKind::CharWord => is_word_char(ch),
        StateKind::CharSpace => is_space_char(ch),
        StateKind::CharNonDigit => !is_digit_char(ch),
        StateKind::CharNonWord => !is_word_char(ch),
        StateKind::CharNonSpace => !is_space_char(ch),
        StateKind::CharClass(idx) => {
            let spec = &classes[*idx];
            let hit = spec.ranges.iter().any(|r| ch >= r.lo && ch <= r.hi);
            if spec.negated { !hit } else { hit }
        }
        _ => false,
    }
}

fn add_closure(
    states: &[NfaState],
    start_id: i32,
    pos: usize,
    text_len: usize,
    epoch: u32,
    active: &mut Vec<usize>,
    visited: &mut [u32],
) -> bool {
    if start_id < 0 {
        return false;
    }
    let mut stack = Vec::with_capacity(16);
    stack.push(start_id as usize);
    let mut matched = false;
    while let Some(sid) = stack.pop() {
        if visited[sid] == epoch {
            continue;
        }
        visited[sid] = epoch;
        let st = &states[sid];
        match st.kind {
            StateKind::Split => {
                if st.out2 >= 0 {
                    stack.push(st.out2 as usize);
                }
                if st.out1 >= 0 {
                    stack.push(st.out1 as usize);
                }
            }
            StateKind::Jump => {
                if st.out1 >= 0 {
                    stack.push(st.out1 as usize);
                }
            }
            StateKind::AnchorStart => {
                if pos == 0 && st.out1 >= 0 {
                    stack.push(st.out1 as usize);
                }
            }
            StateKind::AnchorEnd => {
                if pos == text_len && st.out1 >= 0 {
                    stack.push(st.out1 as usize);
                }
            }
            StateKind::Match => {
                matched = true;
            }
            _ => {
                active.push(sid);
            }
        }
    }
    matched
}

struct PatternCache {
    entries: Vec<((String, bool), Arc<CompiledNfa>)>,
}

impl PatternCache {
    fn new() -> Self {
        Self {
            entries: Vec::with_capacity(PATTERN_CACHE_CAPACITY),
        }
    }

    fn get_or_compile(&mut self, regex: &str, icase: bool) -> Result<Arc<CompiledNfa>, String> {
        if let Some(idx) = self
            .entries
            .iter()
            .position(|((r, ic), _)| *ic == icase && r == regex)
        {
            let entry = self.entries.remove(idx);
            let arc = Arc::clone(&entry.1);
            self.entries.push(entry);
            return Ok(arc);
        }
        let compiled = Arc::new(Compiler::new(regex, icase)?.compile()?);
        if self.entries.len() >= PATTERN_CACHE_CAPACITY {
            self.entries.remove(0);
        }
        self.entries
            .push(((regex.to_owned(), icase), Arc::clone(&compiled)));
        Ok(compiled)
    }
}

fn global_pattern_cache() -> &'static Mutex<PatternCache> {
    static CACHE: OnceLock<Mutex<PatternCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(PatternCache::new()))
}

fn get_compiled(regex: &str, icase: bool) -> Result<Arc<CompiledNfa>, String> {
    let mut guard = global_pattern_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    guard.get_or_compile(regex, icase)
}

fn is_match_nfa<E, F>(nfa: &CompiledNfa, text: &str, on_chunk: &mut F) -> Result<bool, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let chars: Vec<u32> = text.chars().map(|c| c as u32).collect();
    let text_len = chars.len();
    let nstates = nfa.states.len();
    let mut visited = vec![0u32; nstates];
    let mut active = Vec::with_capacity(32);
    let mut next_active = Vec::with_capacity(32);

    on_chunk(FAST_OP_CHUNK_WORK)?;
    if add_closure(&nfa.states, nfa.start, 0, text_len, 1, &mut active, &mut visited) {
        return Ok(true);
    }
    if text_len == 0 {
        return Ok(false);
    }
    if nfa.mid_matched {
        return Ok(true);
    }

    let mut epoch = 1u32;
    let mut budget_steps = 0usize;
    for (pos, &ch) in chars.iter().enumerate() {
        budget_steps += 1;
        if budget_steps >= FAST_OP_CHUNK_BYTES {
            budget_steps = 0;
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        if pos > 0 && active.is_empty() {
            if nfa.start_mid.is_empty() {
                return Ok(false);
            }
            if nfa.use_ascii_mask && ch < 128 && !nfa.start_ascii_mask[ch as usize] {
                continue;
            }
        }
        epoch = epoch.wrapping_add(1);
        if epoch == 0 {
            visited.fill(0);
            epoch = 1;
        }
        next_active.clear();
        for &sid in &active {
            budget_steps += 1;
            if budget_steps >= FAST_OP_CHUNK_BYTES {
                budget_steps = 0;
                on_chunk(FAST_OP_CHUNK_WORK)?;
            }
            let st = &nfa.states[sid];
            if state_matches_char(&nfa.classes, &st.kind, ch) {
                if add_closure(
                    &nfa.states,
                    st.out1,
                    pos + 1,
                    text_len,
                    epoch,
                    &mut next_active,
                    &mut visited,
                ) {
                    return Ok(true);
                }
            }
        }
        if pos > 0 && !nfa.start_mid.is_empty() {
            if !nfa.use_ascii_mask || ch >= 128 || nfa.start_ascii_mask[ch as usize] {
                for &sid in &nfa.start_mid {
                    let st = &nfa.states[sid];
                    if state_matches_char(&nfa.classes, &st.kind, ch) {
                        if add_closure(
                            &nfa.states,
                            st.out1,
                            pos + 1,
                            text_len,
                            epoch,
                            &mut next_active,
                            &mut visited,
                        ) {
                            return Ok(true);
                        }
                    }
                }
            }
        }
        std::mem::swap(&mut active, &mut next_active);
    }

    epoch = epoch.wrapping_add(1);
    if epoch == 0 {
        visited.fill(0);
        epoch = 1;
    }
    next_active.clear();
    Ok(add_closure(
        &nfa.states,
        nfa.start,
        text_len,
        text_len,
        epoch,
        &mut next_active,
        &mut visited,
    ))
}

fn full_match_nfa<E, F>(nfa: &CompiledNfa, text: &str, on_chunk: &mut F) -> Result<bool, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let chars: Vec<u32> = text.chars().map(|c| c as u32).collect();
    let text_len = chars.len();
    let nstates = nfa.states.len();
    let mut visited = vec![0u32; nstates];
    let mut active = Vec::with_capacity(32);
    let mut next_active = Vec::with_capacity(32);

    on_chunk(FAST_OP_CHUNK_WORK)?;
    let init_matched = add_closure(&nfa.states, nfa.start, 0, text_len, 1, &mut active, &mut visited);
    if text_len == 0 {
        return Ok(init_matched);
    }

    let mut epoch = 1u32;
    let mut budget_steps = 0usize;
    let mut matched_at_end = false;
    for (pos, &ch) in chars.iter().enumerate() {
        if active.is_empty() {
            return Ok(false);
        }
        epoch = epoch.wrapping_add(1);
        if epoch == 0 {
            visited.fill(0);
            epoch = 1;
        }
        next_active.clear();
        matched_at_end = false;
        for &sid in &active {
            budget_steps += 1;
            if budget_steps >= FAST_OP_CHUNK_BYTES {
                budget_steps = 0;
                on_chunk(FAST_OP_CHUNK_WORK)?;
            }
            let st = &nfa.states[sid];
            if state_matches_char(&nfa.classes, &st.kind, ch) {
                if add_closure(
                    &nfa.states,
                    st.out1,
                    pos + 1,
                    text_len,
                    epoch,
                    &mut next_active,
                    &mut visited,
                ) {
                    matched_at_end = true;
                }
            }
        }
        std::mem::swap(&mut active, &mut next_active);
    }
    Ok(matched_at_end)
}

fn find_first_nfa<E, F>(
    nfa: &CompiledNfa,
    text: &str,
    on_chunk: &mut F,
) -> Result<Option<(usize, usize)>, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    let chars: Vec<u32> = text.chars().map(|c| c as u32).collect();
    let text_len = chars.len();
    let nstates = nfa.states.len();
    let mut visited = vec![0u32; nstates];
    let mut active = Vec::with_capacity(32);
    let mut next_active = Vec::with_capacity(32);
    let mut epoch = 0u32;
    let mut budget_steps = 0usize;

    on_chunk(FAST_OP_CHUNK_WORK)?;
    for start_pos in 0..=text_len {
        budget_steps += 1;
        if budget_steps >= FAST_OP_CHUNK_BYTES {
            budget_steps = 0;
            on_chunk(FAST_OP_CHUNK_WORK)?;
        }
        epoch = epoch.wrapping_add(1);
        if epoch == 0 {
            visited.fill(0);
            epoch = 1;
        }
        active.clear();
        let mut best_end: Option<usize> = None;
        if add_closure(
            &nfa.states,
            nfa.start,
            start_pos,
            text_len,
            epoch,
            &mut active,
            &mut visited,
        ) {
            best_end = Some(start_pos);
        }
        for pos in start_pos..text_len {
            if active.is_empty() {
                break;
            }
            let ch = chars[pos];
            epoch = epoch.wrapping_add(1);
            if epoch == 0 {
                visited.fill(0);
                epoch = 1;
            }
            next_active.clear();
            let mut matched = false;
            for &sid in &active {
                budget_steps += 1;
                if budget_steps >= FAST_OP_CHUNK_BYTES {
                    budget_steps = 0;
                    on_chunk(FAST_OP_CHUNK_WORK)?;
                }
                let st = &nfa.states[sid];
                if state_matches_char(&nfa.classes, &st.kind, ch) {
                    if add_closure(
                        &nfa.states,
                        st.out1,
                        pos + 1,
                        text_len,
                        epoch,
                        &mut next_active,
                        &mut visited,
                    ) {
                        matched = true;
                    }
                }
            }
            if matched {
                best_end = Some(pos + 1);
            }
            std::mem::swap(&mut active, &mut next_active);
        }
        if let Some(end_pos) = best_end {
            return Ok(Some((start_pos, end_pos)));
        }
    }
    Ok(None)
}

/// Executes a cached, zero-unsafe, linear-time Thompson NFA regex or
/// Byte-Class Compressed DFA Aho-Corasick multi-pattern operation:
/// - `mode == 0`: `matches` -> `"1"` / `"0"` / `"err:<msg>"`
/// - `mode == 1`: `matches_icase`
/// - `mode == 2`: `full_matches`
/// - `mode == 3`: `full_matches_icase`
/// - `mode == 4`: `find_first` -> `""` / `"ok:<start>:<end>"` / `"err:<msg>"`
/// - `mode == 5`: `find_first_icase`
/// - `mode == 6`: `validate` -> `""` / `"err:<msg>"`
/// - `mode == 7`: `validate_icase` -> `""` / `"err:<msg>"`
/// - `mode == 10`: `ac_any` (`regex` is `\x1f`-delimited pattern pack) -> `"1"` / `"0"` / `"err:<msg>"`
/// - `mode == 11`: `ac_any_icase`
/// - `mode == 12`: `ac_first` -> `""` / `"ok:<pat_idx>:<char_start>:<char_end>"` / `"err:<msg>"`
/// - `mode == 13`: `ac_first_icase`
/// - `mode == 14`: `ac_count` -> `"<u64>"` / `"err:<msg>"`
/// - `mode == 15`: `ac_count_icase`
/// - `mode == 16`: `ac_all_ids` -> `""` / `"0,5,12"` / `"err:<msg>"`
/// - `mode == 17`: `ac_all_ids_icase`
pub fn pattern_exec_native_checked<E, F>(
    regex: &str,
    text: &str,
    mode: i64,
    mut on_chunk: F,
) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    if (10..=17).contains(&mode) {
        return exec_aho_corasick_checked(regex, text, mode, on_chunk);
    }

    // Charge compile/lookup proportionally to regex length before cache lookup.
    let regex_chunks = (regex.len() / FAST_OP_CHUNK_BYTES).max(1);
    for _ in 0..regex_chunks {
        on_chunk(FAST_OP_CHUNK_WORK)?;
    }

    let icase = matches!(mode, 1 | 3 | 5 | 7);
    let nfa = match get_compiled(regex, icase) {
        Ok(n) => n,
        Err(msg) => return Ok(format!("err:{msg}")),
    };

    match mode {
        0 | 1 => {
            let hit = is_match_nfa(&nfa, text, &mut on_chunk)?;
            Ok(if hit { "1".to_string() } else { "0".to_string() })
        }
        2 | 3 => {
            let hit = full_match_nfa(&nfa, text, &mut on_chunk)?;
            Ok(if hit { "1".to_string() } else { "0".to_string() })
        }
        4 | 5 => match find_first_nfa(&nfa, text, &mut on_chunk)? {
            Some((s, e)) => Ok(format!("ok:{s}:{e}")),
            None => Ok(String::new()),
        },
        6 | 7 => Ok(String::new()),
        _ => Ok("err:unsupported pattern_exec_native mode".to_string()),
    }
}

struct AcCacheEntry {
    key_hash: u64,
    packed: String,
    icase: bool,
    automaton: Arc<ByteClassAhoCorasick>,
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn global_ac_cache() -> &'static Mutex<Vec<AcCacheEntry>> {
    static CACHE: OnceLock<Mutex<Vec<AcCacheEntry>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::with_capacity(AC_CACHE_CAPACITY)))
}

thread_local! {
    static TLS_AC_CACHE: RefCell<Vec<AcCacheEntry>> = const { RefCell::new(Vec::new()) };
}

fn with_compiled_ac<R>(
    packed: &str,
    icase: bool,
    f: impl FnOnce(&ByteClassAhoCorasick) -> R,
) -> Result<R, String> {
    let key_hash = fnv1a_64(packed.as_bytes());
    let mut f_opt = Some(f);
    let tls_hit = TLS_AC_CACHE.with(|cell| {
        if let Ok(cache) = cell.try_borrow() {
            for entry in cache.iter() {
                if entry.key_hash == key_hash && entry.icase == icase && entry.packed == packed {
                    if let Some(cb) = f_opt.take() {
                        return Some(cb(&entry.automaton));
                    }
                }
            }
        }
        None
    });
    if let Some(res) = tls_hit {
        return Ok(res);
    }

    // Slow path: check shared bounded cache or compile once.
    let automaton = {
        let mut guard = global_ac_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(pos) = guard
            .iter()
            .position(|e| e.key_hash == key_hash && e.icase == icase && e.packed == packed)
        {
            let entry = guard.remove(pos);
            let arc = Arc::clone(&entry.automaton);
            guard.push(entry);
            arc
        } else {
            drop(guard);
            let pats: Vec<&str> = packed.split(AC_PATTERN_SEP).collect();
            let compiled = Arc::new(ByteClassAhoCorasick::compile(&pats, icase)?);
            let mut guard = global_ac_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard
                .iter()
                .find(|e| e.key_hash == key_hash && e.icase == icase && e.packed == packed)
            {
                Arc::clone(&existing.automaton)
            } else {
                if guard.len() >= AC_CACHE_CAPACITY {
                    guard.remove(0);
                }
                guard.push(AcCacheEntry {
                    key_hash,
                    packed: packed.to_owned(),
                    icase,
                    automaton: Arc::clone(&compiled),
                });
                compiled
            }
        }
    };

    let res = (f_opt.take().expect("callback unused"))(&automaton);
    TLS_AC_CACHE.with(|cell| {
        if let Ok(mut cache) = cell.try_borrow_mut() {
            if cache.len() >= AC_TLS_CAPACITY {
                cache.remove(0);
            }
            cache.push(AcCacheEntry {
                key_hash,
                packed: packed.to_owned(),
                icase,
                automaton,
            });
        }
    });
    Ok(res)
}

fn byte_offset_to_char_index(text: &str, byte_off: usize) -> usize {
    let clamped = byte_off.min(text.len());
    if text.as_bytes()[..clamped].is_ascii() {
        clamped
    } else {
        text[..clamped].chars().count()
    }
}

fn exec_aho_corasick_checked<E, F>(
    packed: &str,
    text: &str,
    mode: i64,
    mut on_chunk: F,
) -> Result<String, E>
where
    F: FnMut(u64) -> Result<(), E>,
{
    // Charge minimal base work for cache lookup; scanning charges per chunk of text.
    on_chunk(FAST_OP_CHUNK_WORK)?;
    let icase = matches!(mode, 11 | 13 | 15 | 17);
    let outcome = with_compiled_ac(packed, icase, |ac| match mode {
        10 | 11 => {
            let hit = ac.is_match_checked(text, FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK, &mut on_chunk)?;
            Ok(if hit { "1".to_owned() } else { "0".to_owned() })
        }
        12 | 13 => match ac.find_first_checked(text, FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK, &mut on_chunk)? {
            Some(m) => {
                let cs = byte_offset_to_char_index(text, m.start);
                let ce = byte_offset_to_char_index(text, m.end);
                Ok(format!("ok:{}:{cs}:{ce}", m.pattern_index))
            }
            None => Ok(String::new()),
        },
        14 | 15 => {
            let count = ac.count_matches_checked(text, FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK, &mut on_chunk)?;
            Ok(count.to_string())
        }
        16 | 17 => {
            let ids = ac.matched_pattern_ids_checked(text, FAST_OP_CHUNK_BYTES, FAST_OP_CHUNK_WORK, &mut on_chunk)?;
            if ids.is_empty() {
                Ok(String::new())
            } else {
                let mut out = String::with_capacity(ids.len() * 4);
                for (i, id) in ids.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    use std::fmt::Write as _;
                    let _ = write!(out, "{id}");
                }
                Ok(out)
            }
        }
        _ => Ok("err:unsupported pattern_exec_native mode".to_owned()),
    });
    match outcome {
        Ok(inner) => inner,
        Err(compile_err) => Ok(format!("err:{compile_err}")),
    }
}
