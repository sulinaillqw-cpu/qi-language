use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("qi_v161_{tag}_{}_{nanos}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn qi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_qi")
}

#[test]
fn templates_work_out_of_box_with_check_run_build_and_replay() {
    let root = temp_dir("templates");
    for (template, expected_stdout) in [
        ("crm", "approved=true discount=0.20 total=47.98"),
        ("cmdb", "allow=true rule=CMDB-OK"),
        ("guardrail", "allow=false rule=SQL-001"),
    ] {
        let name = format!("demo_{template}");
        let created = Command::new(qi_bin())
            .current_dir(&root)
            .args(["new", &name, "--template", template])
            .output()
            .unwrap();
        assert!(
            created.status.success(),
            "qi new --template {template} failed: {}",
            String::from_utf8_lossy(&created.stderr)
        );
        let proj = root.join(&name);

        let check = Command::new(qi_bin())
            .current_dir(&proj)
            .args(["check"])
            .output()
            .unwrap();
        assert!(
            check.status.success(),
            "template `{template}` qi check failed: {}",
            String::from_utf8_lossy(&check.stderr)
        );

        let run = Command::new(qi_bin())
            .current_dir(&proj)
            .args(["run"])
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "template `{template}` qi run failed: {}",
            String::from_utf8_lossy(&run.stderr)
        );
        let out = String::from_utf8_lossy(&run.stdout);
        assert!(
            out.contains(expected_stdout),
            "template `{template}` expected `{expected_stdout}`, got `{out}`"
        );

        let build = Command::new(qi_bin())
            .current_dir(&proj)
            .args(["build"])
            .output()
            .unwrap();
        assert!(
            build.status.success(),
            "template `{template}` qi build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );

        let replay = Command::new(qi_bin())
            .current_dir(&proj)
            .args(["replay", "--dataset", "golden.jsonl"])
            .output()
            .unwrap();
        assert!(
            replay.status.success(),
            "template `{template}` qi replay failed: {}",
            String::from_utf8_lossy(&replay.stderr)
        );
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn no_100k_instruction_cliff_and_unified_run_limits() {
    let dir = temp_dir("limits");

    // 1. 200,000-iteration loop using v14 bitwise `&` MUST pass under default `qi run` (no 100k cliff)
    let bitwise_path = dir.join("bitwise_200k.qi");
    fs::write(
        &bitwise_path,
        r#"fun main() {
    let acc: Int = 0
    for i in 0..200000 {
        acc += (i & 7)
    }
    println(acc)
}
"#,
    )
    .unwrap();
    let ok = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["run", bitwise_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "200k bitwise loop hit unexpected limit: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ok.stdout).trim(), "700000");

    // 2. Under `--bounded` default 100k it trips LYI5021, and `--max-instructions` raises it cleanly
    let bounded_fail = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["run", bitwise_path.to_str().unwrap(), "--bounded"])
        .output()
        .unwrap();
    assert!(!bounded_fail.status.success());
    assert!(
        String::from_utf8_lossy(&bounded_fail.stderr).contains("LYI5021"),
        "{}",
        String::from_utf8_lossy(&bounded_fail.stderr)
    );

    let bounded_raised = Command::new(qi_bin())
        .current_dir(&dir)
        .args([
            "run",
            bitwise_path.to_str().unwrap(),
            "--bounded",
            "--max-instructions",
            "5000000",
            "--timeout-ms",
            "5000",
        ])
        .output()
        .unwrap();
    assert!(
        bounded_raised.status.success(),
        "raised --bounded --max-instructions failed: {}",
        String::from_utf8_lossy(&bounded_raised.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&bounded_raised.stdout).trim(),
        "700000"
    );

    // 3. Plain scalar `while true {}` under default `qi run` halts cleanly instead of hanging forever
    let inf_path = dir.join("inf.qi");
    fs::write(&inf_path, "fun main() {\n    while true {}\n}\n").unwrap();
    let started = Instant::now();
    let inf = Command::new(qi_bin())
        .current_dir(&dir)
        .args([
            "run",
            inf_path.to_str().unwrap(),
            "--max-instructions",
            "200000",
            "--timeout-ms",
            "2000",
        ])
        .output()
        .unwrap();
    assert!(!inf.status.success());
    assert!(
        started.elapsed().as_secs() < 5,
        "infinite loop took too long: {:?}",
        started.elapsed()
    );
    assert!(
        String::from_utf8_lossy(&inf.stderr).contains("LYI5021"),
        "{}",
        String::from_utf8_lossy(&inf.stderr)
    );

    // 4. Default `qi run` without flags on plain `while true {}` also halts automatically
    let started_default = Instant::now();
    let inf_default = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["run", inf_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!inf_default.status.success());
    assert!(
        started_default.elapsed().as_secs() < 8,
        "default qi run hung on infinite loop: {:?}",
        started_default.elapsed()
    );
    assert!(
        String::from_utf8_lossy(&inf_default.stderr).contains("LYI5021")
            || String::from_utf8_lossy(&inf_default.stderr).contains("LYI5022"),
        "{}",
        String::from_utf8_lossy(&inf_default.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn qi_build_supports_standalone_file_with_qi_std() {
    let dir = temp_dir("build_single");
    let src = dir.join("money.qi");
    let out = dir.join("money.lybc");
    fs::write(
        &src,
        r#"import qi_std.decimal as dec
fun main() {
    match dec.parse("0.1") {
        dec.DecimalResult::Ok(a) => {
            match dec.parse("0.2") {
                dec.DecimalResult::Ok(b) => {
                    match dec.add(a, b) {
                        dec.DecimalResult::Ok(s) => { println(dec.to_string(s)) }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}
"#,
    )
    .unwrap();
    let built = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["build", src.to_str().unwrap(), "--out", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        built.status.success(),
        "qi build FILE.qi failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let ran = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["run-artifact", out.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        ran.status.success(),
        "qi run-artifact failed: {}",
        String::from_utf8_lossy(&ran.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), "0.3");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn ergonomics_let_annotations_builtin_methods_and_for_in_map() {
    let dir = temp_dir("ergonomics");
    let ok_path = dir.join("ergo.qi");
    fs::write(
        &ok_path,
        r#"interface Scorer {
    fun score(self, x: Int) -> Int
}

struct Linear {
    mul: Int
}

impl Scorer for Linear {
    fun score(self, x: Int) -> Int {
        return x * self.mul
    }
}

struct User {
    name: String
}

fun main() {
    // 1. Optional `let x: Type = ...` annotations + interface auto-boxing
    let x: Int = 42
    let label: String = "  hello qi  "
    let xs: List<Int> = [1, 2, 3]
    let m: Map<String, Int> = Map { "alpha": 10, "beta": 20 }
    let scorer: Scorer = Linear(mul: 3)
    assert(x == 42)
    assert(scorer.score(5) == 15)

    // 2. String method sugar + chaining + struct field method calls
    assert("abc".upper() == "ABC")
    assert("ABC".lower() == "abc")
    assert(label.trim().upper() == "HELLO QI")
    assert("hello".len() == 5)
    assert("".is_empty())
    assert(!"a".is_empty())
    assert("hello".contains("ell"))
    assert("hello".starts_with("he"))
    assert(!"hello".starts_with("lo"))
    assert("hello".ends_with("lo"))
    assert(!"hi".ends_with("longer"))
    assert("hello".index_of("ll") == 2)
    assert("hello".slice(1, 4) == "ell")
    assert("abc".char_at(0) == 97)
    let u: User = User(name: "alice")
    assert(u.name.upper() == "ALICE")

    // 3. List method sugar + chaining
    assert(xs.len() == 3)
    assert(!xs.is_empty())
    let xs2: List<Int> = xs.push(4).set(0, 9)
    assert(xs2.len() == 4)
    assert(xs2.get(0) == 9)
    assert(xs2.get(3) == 4)
    assert(xs2.remove(0).len() == 3)

    // 4. Map method sugar + chaining + `for k in map` deterministic key iteration
    assert(m.len() == 2)
    assert(!m.is_empty())
    assert(m.contains("alpha"))
    assert(m.get("beta", -1) == 20)
    let m2: Map<String, Int> = m.put("gamma", 30)
    assert(m2.len() == 3)
    assert(m2.keys().len() == 3)
    assert(m2.values().len() == 3)
    assert(!m2.remove("alpha").contains("alpha"))

    let joined: String = ""
    let total: Int = 0
    for k in m2 {
        joined = joined + k.upper() + ":"
        total += m2.get(k, 0)
    }
    assert(joined == "ALPHA:BETA:GAMMA:")
    assert(total == 60)
    println("ERGO_ALL_OK")
}
"#,
    )
    .unwrap();

    let run = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["run", ok_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "ergonomics test failed: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout).trim(), "ERGO_ALL_OK");

    // Verify mismatched `let` type annotation fails cleanly with QI4102
    let bad_path = dir.join("bad_let.qi");
    fs::write(&bad_path, "fun main() {\n    let x: Int = \"oops\"\n}\n").unwrap();
    let bad = Command::new(qi_bin())
        .current_dir(&dir)
        .args(["check", bad_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr).contains("QI4102"),
        "{}",
        String::from_utf8_lossy(&bad.stderr)
    );

    let _ = fs::remove_dir_all(&dir);
}
