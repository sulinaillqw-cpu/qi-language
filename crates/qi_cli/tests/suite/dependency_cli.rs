//! Real CLI dependency resolution, lock integrity and offline transfer regressions.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture {
    root: PathBuf,
    parent: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
        loop {
            let root = parent.join(format!(
                "qi-deps-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&root) {
                Ok(()) => return Self { root, parent },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("fixture: {error}"),
            }
        }
    }
    fn write(&self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    fn app(&self, dependencies: &str) {
        self.write(
            "qi.toml",
            &format!("[project]\nname=\"consumer\"\n[dependencies]\n{dependencies}"),
        );
        self.write(
            "src/main.qi",
            "import math.lib as math\nfun main() {\n    println(math.value())\n}\n",
        );
    }
    fn library(&self, registry: &str, name: &str, version: &str, value: i64, dependencies: &str) {
        let prefix = format!("{registry}/{name}/{version}");
        self.write(
            &format!("{prefix}/qi.toml"),
            &format!(
                "[project]\nname=\"{name}\"\nversion=\"{version}\"\n[dependencies]\n{dependencies}"
            ),
        );
        self.write(
            &format!("{prefix}/src/lib.qi"),
            &format!("module lib\nfun value() -> Int {{\n    return {value}\n}}\n"),
        );
    }
    fn qi(&self, args: &[&str]) -> Output {
        qi(&self.root, args)
    }
    fn lock(&self) -> Value {
        serde_json::from_slice(&fs::read(self.root.join("qi.lock")).unwrap()).unwrap()
    }
    fn installed(&self, alias: &str) -> PathBuf {
        self.root
            .join(".qi/packages")
            .join(self.lock()["packages"][alias]["sha256"].as_str().unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if let Ok(resolved) = fs::canonicalize(&self.root) {
            if resolved == self.root && resolved.parent() == Some(self.parent.as_path()) {
                let _ = fs::remove_dir_all(resolved);
            }
        }
    }
}

fn qi(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn success(output: Output) -> String {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .replace("\r\n", "\n")
}

fn failure(output: Output, expected: &str) {
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(expected),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
}

#[test]
fn highest_matching_stable_version_is_pinned_until_explicit_update() {
    let fixture = Fixture::new();
    fixture.app("math={registry=\"catalog\",version=\"^1.0\"}\n");
    fixture.library("catalog", "math", "1.0.0", 10, "");
    fixture.library("catalog", "math", "1.4.0", 14, "");
    fixture.library("catalog", "math", "1.5.0-beta.1", 15, "");
    fixture.library("catalog", "math", "2.0.0", 20, "");
    failure(fixture.qi(&["check"]), "requires qi.lock");
    success(fixture.qi(&["deps", "lock"]));
    assert_eq!(fixture.lock()["packages"]["math"]["version"], "1.4.0");
    assert_eq!(success(fixture.qi(&["run"])), "14\n\n");
    let original = fs::read(fixture.root.join("qi.lock")).unwrap();
    fixture.library("catalog", "math", "1.9.0", 19, "");
    success(fixture.qi(&["deps", "lock"]));
    assert_eq!(fs::read(fixture.root.join("qi.lock")).unwrap(), original);
    success(fixture.qi(&["deps", "update"]));
    assert_eq!(fixture.lock()["packages"]["math"]["version"], "1.9.0");
    let updated = fs::read(fixture.root.join("qi.lock")).unwrap();
    success(fixture.qi(&["deps", "update"]));
    assert_eq!(fs::read(fixture.root.join("qi.lock")).unwrap(), updated);
}

#[test]
fn transitive_constraints_backtrack_to_one_compatible_global_alias() {
    let fixture = Fixture::new();
    fixture.app(
        "math={registry=\"catalog\",version=\"^1\"}\nz={registry=\"catalog\",version=\"1\"}\n",
    );
    fixture.library("catalog", "math", "1.2.0", 12, "");
    fixture.library("catalog", "math", "1.9.0", 19, "");
    fixture.library(
        "catalog",
        "z",
        "1.0.0",
        0,
        "math={registry=\"../..\",version=\"<1.5\"}\n",
    );
    success(fixture.qi(&["deps", "lock"]));
    assert_eq!(fixture.lock()["packages"]["math"]["version"], "1.2.0");
    assert_eq!(success(fixture.qi(&["run"])).trim(), "12");
}

#[test]
fn unsatisfiable_update_and_source_conflicts_preserve_existing_lock() {
    let fixture = Fixture::new();
    fixture
        .app("math={registry=\"catalog\",version=\"1\"}\nz={registry=\"catalog\",version=\"1\"}\n");
    fixture.library("catalog", "math", "1.0.0", 1, "");
    fixture.library(
        "catalog",
        "z",
        "1.0.0",
        0,
        "math={registry=\"../..\",version=\"1\"}\n",
    );
    success(fixture.qi(&["deps", "lock"]));
    let original = fs::read(fixture.root.join("qi.lock")).unwrap();
    fixture.write("catalog/z/1.0.0/qi.toml", "[project]\nname=\"z\"\nversion=\"1.0.0\"\n[dependencies]\nmath={registry=\"../..\",version=\"2\"}\n");
    failure(fixture.qi(&["deps", "update"]), "conflict");
    assert_eq!(fs::read(fixture.root.join("qi.lock")).unwrap(), original);
    assert_eq!(success(fixture.qi(&["run"])).trim(), "1");
    fixture.library("other", "math", "1.0.0", 9, "");
    fixture.write("catalog/z/1.0.0/qi.toml", "[project]\nname=\"z\"\nversion=\"1.0.0\"\n[dependencies]\nmath={registry=\"../../../other\",version=\"1\"}\n");
    failure(fixture.qi(&["deps", "update"]), "conflict");
    assert_eq!(fs::read(fixture.root.join("qi.lock")).unwrap(), original);
}

#[test]
fn offline_bundle_runs_after_original_catalog_is_unavailable_and_detects_tampering() {
    let fixture = Fixture::new();
    fixture.app("math={registry=\"catalog\",version=\"^1\"}\n");
    fixture.library("catalog", "math", "1.1.0", 42, "");
    success(fixture.qi(&["deps", "lock"]));
    success(fixture.qi(&["deps", "bundle", "--out", "offline"]));
    fs::rename(
        fixture.root.join("catalog"),
        fixture.root.join("catalog-unavailable"),
    )
    .unwrap();
    let receiver = Fixture::new();
    receiver.write(
        "qi.toml",
        &fs::read_to_string(fixture.root.join("qi.toml")).unwrap(),
    );
    receiver.write(
        "src/main.qi",
        &fs::read_to_string(fixture.root.join("src/main.qi")).unwrap(),
    );
    let bundle = fixture.root.join("offline");
    success(receiver.qi(&[
        "deps",
        "install",
        "--offline",
        "--from",
        bundle.to_str().unwrap(),
    ]));
    let installed_lock = fs::read(receiver.root.join("qi.lock")).unwrap();
    let installed_source = fs::read(receiver.installed("math").join("src/lib.qi")).unwrap();
    success(receiver.qi(&[
        "deps",
        "install",
        "--offline",
        "--from",
        bundle.to_str().unwrap(),
    ]));
    assert_eq!(
        fs::read(receiver.root.join("qi.lock")).unwrap(),
        installed_lock
    );
    assert_eq!(
        fs::read(receiver.installed("math").join("src/lib.qi")).unwrap(),
        installed_source
    );
    assert_eq!(success(receiver.qi(&["run"])).trim(), "42");
    success(receiver.qi(&["build"]));
    let cache_source = receiver.installed("math").join("src/lib.qi");
    fs::write(
        &cache_source,
        "module lib\nfun value() -> Int { return 99 }\n",
    )
    .unwrap();
    for command in ["check", "run", "build"] {
        failure(receiver.qi(&[command]), "checksum mismatch");
    }
    let empty = Fixture::new();
    empty.write(
        "qi.toml",
        &fs::read_to_string(fixture.root.join("qi.toml")).unwrap(),
    );
    let hash = fixture.lock()["packages"]["math"]["sha256"]
        .as_str()
        .unwrap()
        .to_owned();
    fs::write(
        bundle.join("packages").join(hash).join("src/lib.qi"),
        "corrupt",
    )
    .unwrap();
    failure(
        empty.qi(&[
            "deps",
            "install",
            "--offline",
            "--from",
            bundle.to_str().unwrap(),
        ]),
        "checksum mismatch",
    );
    assert!(!empty.root.join("qi.lock").exists());
}

#[test]
fn changed_manifests_malicious_lock_paths_and_locked_versions_are_refused() {
    let fixture = Fixture::new();
    fixture.app("math={registry=\"catalog\",version=\"1\"}\n");
    fixture.library("catalog", "math", "1.0.0", 1, "");
    success(fixture.qi(&["deps", "lock"]));
    let original = fs::read(fixture.root.join("qi.lock")).unwrap();
    let mut lock = fixture.lock();
    lock["packages"]["math"]["sha256"] = Value::String("../outside".to_owned());
    fs::write(
        fixture.root.join("qi.lock"),
        serde_json::to_vec(&lock).unwrap(),
    )
    .unwrap();
    failure(fixture.qi(&["check"]), "invalid package digest");
    fs::write(fixture.root.join("qi.lock"), &original).unwrap();
    let mut lock = fixture.lock();
    lock["packages"]["math"]["version"] = Value::String("1.2.0".to_owned());
    fs::write(
        fixture.root.join("qi.lock"),
        serde_json::to_vec(&lock).unwrap(),
    )
    .unwrap();
    failure(fixture.qi(&["check"]), "locked name/version");
    fs::write(fixture.root.join("qi.lock"), &original).unwrap();
    fixture.app("math={registry=\"catalog\",version=\"2\"}\n");
    failure(fixture.qi(&["check"]), "root manifest differs");
}

#[test]
fn historical_path_aliases_and_optional_constraints_remain_usable() {
    let fixture = Fixture::new();
    fixture.app("math={path=\"library\"}\n");
    fixture.write(
        "library/qi.toml",
        "[project]\nname=\"another_name\"\nversion=\"1.3.0\"\n",
    );
    fixture.write(
        "library/src/lib.qi",
        "module lib\nfun value() -> Int {\n    return 13\n}\n",
    );
    assert_eq!(success(fixture.qi(&["run"])).trim(), "13");
    fixture.app("math={path=\"library\",version=\"^1.2\"}\n");
    success(fixture.qi(&["check"]));
    success(fixture.qi(&["deps", "lock"]));
    success(fixture.qi(&["check"]));
    fixture.app("math={path=\"library\",version=\"2\"}\n");
    failure(fixture.qi(&["deps", "update"]), "mismatch");
}

#[test]
fn prerelease_opt_in_package_renames_and_catalog_identity_are_checked() {
    let fixture = Fixture::new();
    fixture.app("math={registry=\"catalog\",package=\"arithmetic\",version=\"=2.0.0-beta.1\"}\n");
    fixture.library("catalog", "arithmetic", "2.0.0-beta.1", 21, "");
    success(fixture.qi(&["deps", "lock"]));
    assert_eq!(success(fixture.qi(&["run"])).trim(), "21");
    fixture.write(
        "catalog/arithmetic/2.0.0-beta.1/qi.toml",
        "[project]\nname=\"wrong\"\nversion=\"2.0.0-beta.1\"\n",
    );
    failure(fixture.qi(&["deps", "update"]), "name/version mismatch");
    fixture.write(
        "catalog/arithmetic/2.0.0-beta.1/qi.toml",
        "[project]\nname=\"arithmetic\"\nversion=\"2.0.0-beta.2\"\n",
    );
    failure(fixture.qi(&["deps", "update"]), "name/version mismatch");
}

#[test]
fn dependency_cycles_and_oversize_manifests_fail_before_lock_publication() {
    let fixture = Fixture::new();
    fixture.app("math={registry=\"catalog\",version=\"1\"}\n");
    fixture.library(
        "catalog",
        "math",
        "1.0.0",
        1,
        "math={registry=\"../..\",version=\"1\"}\n",
    );
    failure(fixture.qi(&["deps", "lock"]), "cycle");
    assert!(!fixture.root.join("qi.lock").exists());
    fixture.write("catalog/math/1.0.0/qi.toml", &" ".repeat(1_048_577));
    failure(fixture.qi(&["deps", "lock"]), "exceeds 1048576 bytes");
    assert!(!fixture.root.join("qi.lock").exists());
    fixture.write("qi.toml", "[project]\nname=\"bad/name\"\n");
    failure(fixture.qi(&["deps", "lock"]), "valid project.name");
    assert!(!fixture.root.join("qi.lock").exists());
    fixture.write("qi.toml", "[project]\nname=\"valid\"\nversion=4\n");
    failure(
        fixture.qi(&["deps", "lock"]),
        "project.version must be a string",
    );
    assert!(!fixture.root.join("qi.lock").exists());
}

#[test]
fn interrupted_offline_install_preserves_old_lock_and_reuses_completed_cache_on_retry() {
    let declarations =
        "math={registry=\"catalog\",version=\"^1\"}\nz={registry=\"catalog\",version=\"^1\"}\n";
    let sender = Fixture::new();
    sender.app(declarations);
    sender.library("catalog", "math", "1.1.0", 11, "");
    sender.library("catalog", "z", "1.1.0", 11, "");
    success(sender.qi(&["deps", "lock"]));
    success(sender.qi(&["deps", "bundle", "--out", "bundle"]));

    let receiver = Fixture::new();
    receiver.app(declarations);
    receiver.library("catalog", "math", "1.0.0", 10, "");
    receiver.library("catalog", "z", "1.0.0", 10, "");
    success(receiver.qi(&["deps", "lock"]));
    let old_lock = fs::read(receiver.root.join("qi.lock")).unwrap();
    let sender_lock = sender.lock();
    let new_math_hash = sender_lock["packages"]["math"]["sha256"].as_str().unwrap();
    let new_z_hash = sender_lock["packages"]["z"]["sha256"].as_str().unwrap();
    let conflicting = format!(".qi/packages/{new_z_hash}");
    receiver.write(
        &format!("{conflicting}/qi.toml"),
        "[project]\nname=\"z\"\nversion=\"1.1.0\"\n",
    );
    receiver.write(
        &format!("{conflicting}/src/lib.qi"),
        "module lib\nfun value() -> Int { return 999 }\n",
    );
    let bundle = sender.root.join("bundle");
    failure(
        receiver.qi(&[
            "deps",
            "install",
            "--offline",
            "--from",
            bundle.to_str().unwrap(),
        ]),
        "immutable package cache differs",
    );
    assert_eq!(fs::read(receiver.root.join("qi.lock")).unwrap(), old_lock);
    assert!(receiver
        .root
        .join(".qi/packages")
        .join(new_math_hash)
        .join("src/lib.qi")
        .is_file());
    assert_eq!(success(receiver.qi(&["run"])).trim(), "10");
    fs::rename(
        receiver.root.join(&conflicting),
        receiver.root.join("held-conflicting-cache"),
    )
    .unwrap();
    success(receiver.qi(&[
        "deps",
        "install",
        "--offline",
        "--from",
        bundle.to_str().unwrap(),
    ]));
    assert_eq!(success(receiver.qi(&["run"])).trim(), "11");
    assert_eq!(receiver.lock(), sender_lock);
}
