//! Registered frozen inputs must keep working without regenerating their writers.
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
// The human CLI prints the VM buffer with println!, adding one presentation LF.
// Remove exactly that LF: intentional blank lines in the VM output remain checked.
fn vm_stdout(bytes: Vec<u8>) -> String {
    let mut text = String::from_utf8(bytes).unwrap();
    assert!(text.ends_with('\n'));
    text.pop();
    text
}
fn fixture(version: u64) {
    let directory = root().join("verification/compatibility/fixtures");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("manifest.json")).unwrap()).unwrap();
    let record = manifest["fixtures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["version"] == version)
        .unwrap();
    let path = directory.join(record["path"].as_str().unwrap());
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        format!("{:x}", Sha256::digest(&bytes)),
        record["sha256"].as_str().unwrap()
    );
    assert_eq!(u16::from_le_bytes([bytes[6], bytes[7]]) as u64, version);
    let result = Command::new(env!("CARGO_BIN_EXE_qi"))
        .arg("run-artifact")
        .arg(&path)
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result);
    assert_eq!(
        vm_stdout(result.stdout),
        record["expected_stdout"].as_str().unwrap()
    );
    assert!(result.stderr.is_empty());
    assert_eq!(fs::read(path).unwrap(), bytes);
}
#[test]
fn frozen_v10_is_consumed() {
    fixture(10)
}
#[test]
fn frozen_v11_list_is_consumed() {
    fixture(11)
}
#[test]
fn frozen_v12_float_is_consumed() {
    fixture(12)
}
#[test]
fn frozen_v13_closure_is_consumed() {
    fixture(13)
}
#[test]
fn frozen_v14_crypto_bitwise_is_consumed() {
    fixture(14)
}
#[test]
fn frozen_v15_fast_text_codec_is_consumed() {
    fixture(15)
}
#[test]
fn frozen_v16_pattern_json_net_text_is_consumed() {
    fixture(16)
}
#[test]
fn frozen_v17_bytes_view_rodata_ac_is_consumed() {
    fixture(17)
}

#[test]
fn existing_six_v10_goldens_keep_their_exact_results() {
    let directory = root().join("verification/artifact-v10");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(directory.join("golden/manifest.json")).unwrap()).unwrap();
    let cases = manifest["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 6);
    for case in cases {
        let path = directory.join(case["artifact"].as_str().unwrap());
        let before = fs::read(&path).unwrap();
        assert_eq!(
            format!("{:X}", Sha256::digest(&before)),
            case["sha256"].as_str().unwrap()
        );
        let output = Command::new(env!("CARGO_BIN_EXE_qi"))
            .arg("run-artifact")
            .arg(&path)
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        assert_eq!(
            vm_stdout(output.stdout),
            case["expected_stdout"].as_str().unwrap()
        );
        assert!(output.stderr.is_empty());
        assert_eq!(fs::read(path).unwrap(), before);
    }
}

static NEXT: AtomicUsize = AtomicUsize::new(0);
#[test]
fn unknown_versions_and_truncation_fail_without_running() {
    let original = fs::read(root().join("verification/compatibility/fixtures/v13.lybc")).unwrap();
    let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
    let directory = loop {
        let directory = parent.join(format!(
            "qi-compat-rejections-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&directory) {
            Ok(()) => break directory,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    };
    for version in [0u16, 9, 18, u16::MAX] {
        let mut bytes = original.clone();
        bytes[6..8].copy_from_slice(&version.to_le_bytes());
        let file = directory.join(format!("unsupported-{version}.lybc"));
        fs::write(&file, &bytes).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_qi"))
            .arg("run-artifact")
            .arg(&file)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8(result.stderr)
            .unwrap()
            .contains("UnsupportedVersion"));
        assert_eq!(fs::read(file).unwrap(), bytes);
    }
    let file = directory.join("truncated.lybc");
    fs::write(&file, &original[..8]).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_qi"))
        .arg("run-artifact")
        .arg(&file)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(1));
    assert!(result.stdout.is_empty());
    assert_eq!(fs::read(file).unwrap(), original[..8]);
    let resolved = fs::canonicalize(&directory).unwrap();
    assert_eq!(resolved.parent(), Some(parent.as_path()));
    assert!(resolved
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("qi-compat-rejections-"));
    fs::remove_dir_all(resolved).unwrap();
}

#[test]
fn standard_library_and_registered_consumer_keep_working() {
    let library = root().join("libraries/qi_std");
    let tests = Command::new(env!("CARGO_BIN_EXE_qi"))
        .arg("test")
        .current_dir(&library)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(tests.status.success(), "{:?}", tests);
    assert!(String::from_utf8(tests.stdout).unwrap().contains("PASS"));
    let result = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["run", "--bounded"])
        .current_dir(library.join("examples/consumer"))
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(result.status.success(), "{:?}", result);
    assert_eq!(vm_stdout(result.stdout), "Qi / 中文\ncount=3\ntotal=16\n");
}

#[test]
fn v17_bytes_view_rodata_ac_builds_and_runs_and_v16_flag_preserves_v16() {
    let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
    let directory = loop {
        let directory = parent.join(format!(
            "qi-compat-v17-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::create_dir(&directory) {
            Ok(()) => break directory,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => panic!("{e}"),
        }
    };

    let src_v17 = directory.join("v17_ac.qi");
    fs::write(
        &src_v17,
        r#"
pub fun scan_view(v: BytesView) -> Bool {
    if v.is_empty() {
        return false
    }
    return v.contains("DROP TABLE") || v.contains("UNION SELECT") || v.contains("eval(") || v.contains("rm -rf")
}
fun main() {
    let s = "hello DROP TABLE world"
    let hit = s.contains("DROP TABLE") || s.contains("UNION SELECT") || s.contains("eval(") || s.contains("rm -rf")
    if hit {
        print("v17-ac-hit")
    } else {
        print("v17-ac-miss")
    }
}
"#,
    )
    .unwrap();
    let out_v17 = directory.join("v17_ac.lybc");
    let build_v17 = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["build", src_v17.to_str().unwrap(), "--out", out_v17.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(build_v17.status.success(), "{:?}", build_v17);
    let bytes_v17 = fs::read(&out_v17).unwrap();
    assert_eq!(u16::from_le_bytes([bytes_v17[6], bytes_v17[7]]), 17);
    assert_eq!(u32::from_le_bytes(bytes_v17[28..32].try_into().unwrap()), 5);

    let run_v17 = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["run-artifact", out_v17.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(run_v17.status.success(), "{:?}", run_v17);
    assert_eq!(vm_stdout(run_v17.stdout), "v17-ac-hit");

    // Verify `--artifact-version 16` emits a v16 artifact for non-v17 programs
    let src_v16 = directory.join("v16_pod.qi");
    fs::write(
        &src_v16,
        "pub fun add(a: Int, b: Int) -> Int { return a + b }\nfun main() { print(\"v16-ok\") }\n",
    )
    .unwrap();
    let out_v16 = directory.join("v16_pod.lybc");
    let build_v16 = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args([
            "build",
            src_v16.to_str().unwrap(),
            "--artifact-version",
            "16",
            "--out",
            out_v16.to_str().unwrap(),
        ])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(build_v16.status.success(), "{:?}", build_v16);
    let bytes_v16 = fs::read(&out_v16).unwrap();
    assert_eq!(u16::from_le_bytes([bytes_v16[6], bytes_v16[7]]), 16);
    assert_eq!(u32::from_le_bytes(bytes_v16[28..32].try_into().unwrap()), 4);

    let run_v16 = Command::new(env!("CARGO_BIN_EXE_qi"))
        .args(["run-artifact", out_v16.to_str().unwrap()])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(run_v16.status.success(), "{:?}", run_v16);
    assert_eq!(vm_stdout(run_v16.stdout), "v16-ok");

    fs::remove_dir_all(&directory).unwrap();
}
