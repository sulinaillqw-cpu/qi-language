use lyi_diagnostics::SourceId;
use qi_frontend::{
    analyze, analyze_with_definitions_controlled, lexer, parser, CompileAbort, CompileControl,
    ControlledCompileError, QiSourceFile,
};
use std::cell::Cell;

struct XorShift64(u64);

impl XorShift64 {
    fn new(seed: u64) -> Self {
        Self(if seed == 0 { 0x9e37_79b9_7f4a_7c15 } else { seed })
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }
}

struct CountingBudget {
    remaining: Cell<u64>,
    cancel: bool,
}

impl CompileControl for CountingBudget {
    fn observe(&self, work: u64) -> Result<(), CompileAbort> {
        if self.cancel {
            return Err(CompileAbort::Cancelled);
        }
        let rem = self.remaining.get();
        if work > rem {
            self.remaining.set(0);
            return Err(CompileAbort::WorkExceeded);
        }
        self.remaining.set(rem - work);
        Ok(())
    }
}

fn run_full_pipeline_no_panic(source: &str) {
    let id = SourceId::new(0);
    if let Ok(tokens) = lexer::lex(id, source) {
        let _ = parser::parse(id, "fuzz.qi", &tokens);
    }
    let files = [QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    }];
    let _ = analyze(&files, &[id]);
}

#[test]
fn curated_adversarial_and_boundary_inputs_never_panic() {
    let samples: Vec<String> = vec![
        String::new(),
        "   \r\n\t  ".into(),
        "// comment without newline".into(),
        "/* unclosed block comment".into(),
        "\"unclosed string".into(),
        "\"bad escape \\q \\u12 \\u{} \\u{110000} \\uD800\"".into(),
        "\"surrogate pair \\uD83D\\uDE00 and lone \\uDC00\"".into(),
        "fun main() { let x = 99999999999999999999999999999 }".into(),
        "fun main() { let x = 1e999; let y = 1.2.3 }".into(),
        "fun main() { let xs = []; let m = Map {} }".into(),
        "fun main() { let xs = [1, 2, ]; let y = xs[] }".into(),
        "fun main() { let xs = [1, 2]; xs[0] += 1 }".into(),
        "fun main() { let a = 1; a += ; }".into(),
        "fun main() { 1 += 2 }".into(),
        "fun main() { let a = 1; let b = 2; a += b += 3 }".into(),
        "fun main() { let m = Map { \"k\": }; }".into(),
        "fun main() { let m = Map { : 1 }; }".into(),
        "fun main() { let x = 1[0]; let y = [1][0][0] }".into(),
        "fun main() { let f = fun(a: Int, b: ) -> { return a } }".into(),
        "struct A { a: A } fun main() {}".into(),
        "struct Rec<T> { x: Rec<List<T>> } fun main() { let r = Rec<Int>(x: r) }".into(),
        "fun grow<T>(n: Int) -> Int { if n == 0 { return 0 } return grow<List<T>>(n - 1) } fun main() { grow<Int>(1) }".into(),
        "enum E { A, A } fun main() {}".into(),
        "module ..bad.. import . as fun main() {}".into(),
        "fun main() { match 1 { _ => {} } }".into(),
        "fun main() { for i in 0.. { break } }".into(),
        "fun main() { for x in [1, 2] { continue } }".into(),
        "fun main() { let s = r\"unclosed; let t = f\"bad { 1 + }\" }".into(),
        "fun main() { let t = f\"{{}} {f\\\"nested {1 % 2}\\\"}\" }".into(),
        "fun main() { let x = 1; x %= ; }".into(),
        "fun main() { while { continue } }".into(),
        // Moderately deep nesting of expressions, lists, blocks, and maps
        format!("fun main() {{ let x = {}0{} }}", "(".repeat(48), ")".repeat(48)),
        format!("fun main() {{ let x = {}1{} }}", "[".repeat(32), "]".repeat(32)),
        format!("fun main() {{ {}let x = 1{} }}", "{ ".repeat(48), " }".repeat(48)),
        format!("fun main() {{ let s = \"{}\"; }}", "中😀\\n".repeat(256)),
        format!("fun main() {{ let x = 1{}; }}", " + 1".repeat(200)),
        format!("fun main() {{ let m = Map {{ {} }}; }}", "\"a\": 1, ".repeat(64)),
    ];

    for sample in &samples {
        run_full_pipeline_no_panic(sample);
    }
}

#[test]
fn recursive_generic_growth_aborts_cleanly_with_diagnostic() {
    let source = r#"
fun grow<T>(n: Int) -> Int {
    if n == 0 { return 0 }
    return grow<List<T>>(n - 1)
}
fun main() {
    let _ = grow<Int>(1)
}
"#;
    let id = SourceId::new(0);
    let files = [QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    }];
    let err = analyze(&files, &[id]).expect_err("unbounded generic recursion must fail cleanly");
    assert!(
        err.iter().any(|d| d.code() == "QI4403"),
        "expected QI4403 expansion limit diagnostic, got: {err:?}"
    );
}

#[test]
fn compile_control_enforces_work_budget_and_cancellation() {
    let source = r#"
fun main() {
    let xs = [1, 2, 3, 4, 5]
    let total = 0
    for i in 0..list_length(xs) {
        total += xs[i]
    }
    assert(total == 15)
}
"#;
    let id = SourceId::new(0);
    let files = [QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: source.to_owned(),
    }];

    let cancelled = CountingBudget {
        remaining: Cell::new(100_000),
        cancel: true,
    };
    assert_eq!(
        analyze_with_definitions_controlled(&files, &[id], &cancelled).0,
        Err(ControlledCompileError::Abort(CompileAbort::Cancelled))
    );

    let tiny = CountingBudget {
        remaining: Cell::new(5),
        cancel: false,
    };
    assert_eq!(
        analyze_with_definitions_controlled(&files, &[id], &tiny).0,
        Err(ControlledCompileError::Abort(CompileAbort::WorkExceeded))
    );
}

#[test]
fn deterministic_seeded_fuzz_mutations_never_panic() {
    let seeds = [
        "fun main() { let xs = [1, 2, 3]; let m = Map { \"a\": xs[1] }; let s = 0; s += 4; }",
        "module demo\nstruct Pair<T> { first: T, second: T }\nfun id<T>(x: T) -> T { return x }\nfun main() { let p = Pair<Int>(first: id(1), second: 2); }",
        "enum State { Empty, Full(Int) }\nfun main() { let f = fun(x: Int) -> Int { return x * 2 }; match State::Full(f(3)) { State::Empty => {} State::Full(v) => { assert(v == 6) } } }",
    ];
    let fragments = [
        "fun ", "let ", "struct ", "enum ", "match ", "module ", "import ", "as ",
        "if ", "else ", "while ", "for ", "in ", "return ", "Map ", "List<Int>",
        "(", ")", "{", "}", "[", "]", "<", ">", ":", "::", ",", ".", "..",
        "+=", "-=", "*=", "/=", "%=", "%", "==", "!=", "&&", "||", "=>", "->",
        "0", "-1", "3.14", "1e9", "true", "false", "\"hi\"", "\"\\u{1F600}\"",
        "r\"\\d+\"", "r#\"a\"b\"#", "f\"v={x}\"", "f\"{{}}\"",
        "x", "y", "_", "\n", " ", "/*", "*/", "//", "中文", "😀",
    ];

    let mut rng = XorShift64::new(0x0004_0000_2026_1207);

    // 1. 300 token-soup generated programs
    for _ in 0..300 {
        let len = 1 + rng.range(40);
        let mut buf = String::new();
        for _ in 0..len {
            buf.push_str(fragments[rng.range(fragments.len())]);
        }
        run_full_pipeline_no_panic(&buf);
    }

    // 2. 300 character-level mutations of valid Qi programs
    for i in 0..300 {
        let base = seeds[i % seeds.len()];
        let mut chars: Vec<char> = base.chars().collect();
        let edits = 1 + rng.range(8);
        for _ in 0..edits {
            match rng.range(4) {
                0 if !chars.is_empty() => {
                    // delete a char
                    let idx = rng.range(chars.len());
                    chars.remove(idx);
                }
                1 if !chars.is_empty() => {
                    // truncate at random point
                    let idx = rng.range(chars.len());
                    chars.truncate(idx);
                }
                2 => {
                    // insert random fragment
                    let idx = rng.range(chars.len() + 1);
                    let frag = fragments[rng.range(fragments.len())];
                    for (offset, ch) in frag.chars().enumerate() {
                        chars.insert(idx + offset, ch);
                    }
                }
                _ => {
                    // replace a char with punctuation / control / Unicode
                    if !chars.is_empty() {
                        let idx = rng.range(chars.len());
                        let pool = ['{', '}', '[', ']', '(', ')', '"', '\\', ';', ':', '=', '+', '-', '*', '/', '\0', '\r', '\t', '奇', '🚀'];
                        chars[idx] = pool[rng.range(pool.len())];
                    }
                }
            }
        }
        let mutated: String = chars.into_iter().collect();
        run_full_pipeline_no_panic(&mutated);
    }
}
