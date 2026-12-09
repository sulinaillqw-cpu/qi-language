use lyi_diagnostics::SourceId;
use qi_frontend::{analyze, QiSourceFile};

fn check(src: &str) -> Result<(), Vec<String>> {
    let files = [QiSourceFile {
        name: "src/main.qi".to_owned(),
        text: src.to_owned(),
    }];
    analyze(&files, &[SourceId::new(0)])
        .map(|_| ())
        .map_err(|diags| {
            diags
                .into_iter()
                .map(|d| format!("{}: {}", d.code(), d.message()))
                .collect()
        })
}

fn check_multi(files: &[(&str, &str)]) -> Result<(), Vec<String>> {
    let srcs: Vec<QiSourceFile> = files
        .iter()
        .map(|(name, text)| QiSourceFile {
            name: (*name).to_owned(),
            text: (*text).to_owned(),
        })
        .collect();
    let ids: Vec<SourceId> = (0..files.len()).map(|i| SourceId::new(i as u32)).collect();
    analyze(&srcs, &ids).map(|_| ()).map_err(|diags| {
        diags
            .into_iter()
            .map(|d| format!("{}: {}", d.code(), d.message()))
            .collect()
    })
}

#[test]
fn inherent_methods_static_constructors_and_interfaces_typecheck() {
    let src = r#"
interface Rule {
    fun name(self) -> String
    fun allows(self, prompt: String) -> Bool
}

struct PrefixRule {
    tag: String
    blocked: String
}

impl PrefixRule {
    fun new(tag: String, blocked: String) -> PrefixRule {
        return PrefixRule(tag: tag, blocked: blocked)
    }

    fun label(self) -> String {
        return "prefix:" + self.tag
    }
}

impl Rule for PrefixRule {
    fun name(self) -> String {
        return self.label()
    }

    fun allows(self, prompt: String) -> Bool {
        return !string_contains(prompt, self.blocked)
    }
}

struct MaxLenRule {
    limit: Int
}

impl Rule for MaxLenRule {
    fun name(self) -> String {
        return "max_len"
    }

    fun allows(self, prompt: String) -> Bool {
        return string_length(prompt) <= self.limit
    }
}

fun eval_all(rules: List<Rule>, prompt: String) -> Bool {
    for r in rules {
        if !r.allows(prompt) {
            return false
        }
    }
    return true
}

fun make_default_rule() -> Rule {
    return MaxLenRule(limit: 128)
}

fun main() {
    let r1 = PrefixRule::new("sqli", "DROP")
    let r2 = MaxLenRule(limit: 100)
    let rules = List<Rule>()
    rules = list_append(rules, r1)
    rules = list_append(rules, r2)
    let ok = eval_all(rules, "SELECT 1")
    let boxed = [Rule::from(r1), Rule::from(r2), make_default_rule()]
    let _first = boxed[0].name()
    let _direct = r1.allows("ok")
    assert(ok)
}
"#;
    assert_eq!(check(src), Ok(()));
}

#[test]
fn interface_conformance_errors_report_exact_qi470x_codes() {
    // Missing method -> QI4701
    let missing_method = r#"
interface Scorer {
    fun score(self, x: Int) -> Int
    fun tag(self) -> String
}
struct Basic { base: Int }
impl Scorer for Basic {
    fun score(self, x: Int) -> Int { return self.base + x }
}
fun main() {}
"#;
    let err = check(missing_method).unwrap_err();
    assert!(err.iter().any(|e| e.starts_with("QI4701:")), "got {err:?}");

    // Signature mismatch -> QI4702
    let bad_sig = r#"
interface Scorer {
    fun score(self, x: Int) -> Int
}
struct Basic { base: Int }
impl Scorer for Basic {
    fun score(self, x: String) -> Int { return self.base }
}
fun main() {}
"#;
    let err = check(bad_sig).unwrap_err();
    assert!(err.iter().any(|e| e.starts_with("QI4702:")), "got {err:?}");

    // Unknown interface -> QI4703
    let unknown_iface = r#"
struct Basic { base: Int }
impl Ghost for Basic {
    fun score(self) -> Int { return self.base }
}
fun main() {}
"#;
    let err = check(unknown_iface).unwrap_err();
    assert!(err.iter().any(|e| e.starts_with("QI4703:")), "got {err:?}");

    // Non-implementing type passed to Interface::from -> QI4704
    let not_impl = r#"
interface Scorer {
    fun score(self) -> Int
}
struct Unrelated { x: Int }
fun main() {
    let _s = Scorer::from(Unrelated(x: 1))
}
"#;
    let err = check(not_impl).unwrap_err();
    assert!(err.iter().any(|e| e.starts_with("QI4704:")), "got {err:?}");

    // Ambiguous concrete call across 2 interfaces -> QI4705
    let ambiguous = r#"
interface A { fun ping(self) -> Int }
interface B { fun ping(self) -> Int }
struct Both { x: Int }
impl A for Both { fun ping(self) -> Int { return 1 } }
impl B for Both { fun ping(self) -> Int { return 2 } }
fun main() {
    let b = Both(x: 0)
    let _v = b.ping()
}
"#;
    let err = check(ambiguous).unwrap_err();
    assert!(err.iter().any(|e| e.starts_with("QI4705:")), "got {err:?}");
}

#[test]
fn interfaces_and_impls_work_across_module_boundaries() {
    let policy_mod = r#"
module policy

pub interface Guard {
    fun check(self, text: String) -> Bool
}

pub struct DenyWord {
    word: String
}

impl DenyWord {
    fun new(word: String) -> DenyWord {
        return DenyWord(word: word)
    }
}

impl Guard for DenyWord {
    fun check(self, text: String) -> Bool {
        return !string_contains(text, self.word)
    }
}
"#;
    let main_mod = r#"
import policy

fun run_guard(g: policy.Guard, s: String) -> Bool {
    return g.check(s)
}

fun main() {
    let g = policy.DenyWord::new("DROP")
    assert(run_guard(g, "SELECT 1"))
    assert(!policy.Guard::from(g).check("DROP TABLE"))
}
"#;
    assert_eq!(
        check_multi(&[("src/policy.qi", policy_mod), ("src/main.qi", main_mod)]),
        Ok(())
    );
}
