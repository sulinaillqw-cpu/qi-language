#![cfg(windows)]
//! Real Windows failure acceptance for the shipped CLI. No production failpoints.
use std::{
    ffi::c_void,
    fs::{self, File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const RULES: &str = "rules 1\nunknown error\napp_name | String | required | 1 | 40\nenabled | Bool | required | - | -\nretries | Int | required | 0 | 10\n";
const GOOD: &str = "app_name = acceptance\nenabled = true\nretries = 3\n";

#[repr(C)]
#[derive(Default)]
struct FileInformation {
    attributes: u32,
    creation: [u32; 2],
    access: [u32; 2],
    write: [u32; 2],
    volume: u32,
    size_high: u32,
    size_low: u32,
    links: u32,
    index_high: u32,
    index_low: u32,
}
#[link(name = "kernel32")]
extern "system" {
    fn GetFileInformationByHandle(file: *mut c_void, info: *mut FileInformation) -> i32;
    fn CreatePipe(
        read: *mut *mut c_void,
        write: *mut *mut c_void,
        security: *const c_void,
        size: u32,
    ) -> i32;
}

fn quote(text: &str) -> String {
    let mut value = String::from("\"");
    for character in text.chars() {
        match character {
            '\\' => value.push_str("\\\\"),
            '"' => value.push_str("\\\""),
            '\n' => value.push_str("\\n"),
            '\r' => value.push_str("\\r"),
            '\t' => value.push_str("\\t"),
            c if c < ' ' => value.push_str(&format!("\\u{:04x}", c as u32)),
            c => value.push(c),
        }
    }
    value.push('"');
    value
}

fn published_terminal_code(stderr: &str) -> Option<i32> {
    let (_, rest) = stderr.split_once("Terminal { publication: Published, code: Some(")?;
    let (code, _) = rest.split_once(") }")?;
    code.parse().ok()
}

#[derive(Debug, PartialEq, Eq)]
struct Original {
    name: String,
    volume: u32,
    index: u64,
    bytes: Vec<u8>,
}
impl Original {
    fn capture(base: &Path, name: &str) -> Self {
        let path = base.join(name);
        let file = OpenOptions::new()
            .read(true)
            .access_mode(0x80) // FILE_READ_ATTRIBUTES, separately from content observation.
            .share_mode(7)
            .open(&path)
            .unwrap();
        let mut info = FileInformation::default();
        assert_ne!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) },
            0
        );
        Self {
            name: name.into(),
            volume: info.volume,
            index: (u64::from(info.index_high) << 32) | u64::from(info.index_low),
            bytes: fs::read(path).unwrap(),
        }
    }
    fn json(&self) -> String {
        // This small noncryptographic digest is labeled explicitly. Equality is
        // asserted against the complete bytes; root may add SHA-256 to its audit.
        let digest = self.bytes.iter().fold(0xcbf29ce484222325u64, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(0x100000001b3)
        });
        format!(
            "{{\"path\":{},\"volume\":{},\"file_index\":{},\"bytes\":{},\"fnv1a64\":\"{digest:016x}\"}}",
            quote(&self.name), self.volume, self.index, self.bytes.len()
        )
    }
}

struct Evidence {
    path: PathBuf,
    originals: Vec<Original>,
}
impl Evidence {
    fn new(label: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/verification");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let path = root.join(format!(
            "continuation-pt15-27-failure-{label}-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        assert_eq!(path.canonicalize().unwrap().parent(), Some(root.as_path()));
        fs::write(path.join("rules.qrules"), RULES).unwrap();
        fs::write(path.join("good.qcfg"), GOOD).unwrap();
        fs::write(path.join("denied.qcfg"), GOOD).unwrap();
        fs::create_dir(path.join("reports")).unwrap();
        let originals = ["rules.qrules", "good.qcfg", "denied.qcfg"]
            .iter()
            .map(|name| Original::capture(&path, name))
            .collect();
        Self { path, originals }
    }
    fn base(&self) -> &str {
        self.path.to_str().unwrap().strip_prefix(r"\\?\").unwrap()
    }
    fn command(&self, report: &str, inputs: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qi-config-check"));
        command.creation_flags(CREATE_NO_WINDOW);
        command.stdin(Stdio::null());
        command.arg("--app-base").arg(self.base());
        command.arg("--allow-read-file").arg("rules.qrules");
        for input in inputs {
            command.arg("--allow-read-file").arg(input);
        }
        command
            .arg("--allow-new-utf8")
            .arg(report)
            .arg("--")
            .arg("--rules")
            .arg("rules.qrules")
            .arg("--report-new")
            .arg(report)
            .args(inputs);
        command
    }
    fn record(&self, case: &str, output: &Output, facts: &str) {
        fs::write(self.path.join("stdout.txt"), &output.stdout).unwrap();
        fs::write(self.path.join("stderr.txt"), &output.stderr).unwrap();
        let after: Vec<_> = self
            .originals
            .iter()
            .map(|before| Original::capture(&self.path, &before.name))
            .collect();
        let unchanged = self.originals == after;
        let before_json = self
            .originals
            .iter()
            .map(Original::json)
            .collect::<Vec<_>>()
            .join(",");
        let after_json = after
            .iter()
            .map(Original::json)
            .collect::<Vec<_>>()
            .join(",");
        let temporary_names: Vec<_> = fs::read_dir(self.path.join("reports"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".qi-report-"))
            .collect();
        let temporary_json = temporary_names
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(",");
        let report = fs::read(self.path.join("reports/report.jsonl")).ok();
        let matches_baseline = fs::read(self.path.join("reports/baseline.jsonl"))
            .ok()
            .map(|baseline| (report.as_ref() == Some(&baseline)).to_string())
            .unwrap_or("null".into());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let terminal_published = stderr.contains("Terminal { publication: Published,");
        let terminal_code = published_terminal_code(&stderr)
            .map(|code| code.to_string())
            .unwrap_or("null".into());
        let acl_restoration = fs::read_to_string(self.path.join("acl-restoration.jsonl"))
            .ok()
            .and_then(|records| records.lines().last().map(str::to_owned))
            .unwrap_or("null".into());
        fs::write(self.path.join("evidence.json"), format!(
            "{{\"schema\":\"qi-pt15-27-failure-1\",\"case\":{},\"method\":\"production_cli_real_windows_io\",\"exit_code\":{},\"originals_unchanged\":{},\"originals_before\":[{}],\"originals_after\":[{}],\"report_exists\":{},\"temporary_count\":{},\"temporary_names\":[{}],\"report_matches_successful_cli_baseline\":{},\"terminal_published_reported\":{},\"terminal_os_code\":{},\"acl_restoration\":{},{facts}}}\n",
            quote(case), output.status.code().map(|value| value.to_string()).unwrap_or("null".into()),
            unchanged, before_json, after_json, report.is_some(), temporary_names.len(), temporary_json,
            matches_baseline, terminal_published, terminal_code, acl_restoration
        )).unwrap();
        println!("PT15/27 failure evidence: {}", self.path.display());
        assert!(
            unchanged,
            "original input/rules identity or complete contents changed"
        );
    }
    fn assert_no_temporaries(&self) {
        assert!(fs::read_dir(self.path.join("reports"))
            .unwrap()
            .all(|entry| {
                !entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".qi-report-")
            }));
    }
}

const ACL_DENY: &str = r#"
$ErrorActionPreference = 'Stop'
$target = $env:QI_364_ACL_TARGET
$section = [System.Security.AccessControl.AccessControlSections]::Access
$isDirectory = [System.IO.Directory]::Exists($target)
$acl = if ($isDirectory) { [System.IO.Directory]::GetAccessControl($target, $section) } else { [System.IO.File]::GetAccessControl($target, $section) }
[System.IO.File]::WriteAllText($env:QI_364_ACL_BACKUP, $acl.GetSecurityDescriptorSddlForm($section))
$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User
$rights = [System.Security.AccessControl.FileSystemRights][int]$env:QI_364_ACL_RIGHTS
$rule = [System.Security.AccessControl.FileSystemAccessRule]::new($sid, $rights, [System.Security.AccessControl.AccessControlType]::Deny)
$acl.AddAccessRule($rule)
if ($isDirectory) { [System.IO.Directory]::SetAccessControl($target, $acl) } else { [System.IO.File]::SetAccessControl($target, $acl) }
"#;
const ACL_RESTORE: &str = r#"
$ErrorActionPreference = 'Stop'
$target = $env:QI_364_ACL_TARGET
$section = [System.Security.AccessControl.AccessControlSections]::Access
$isDirectory = [System.IO.Directory]::Exists($target)
$saved = [System.IO.File]::ReadAllText($env:QI_364_ACL_BACKUP)
$acl = if ($isDirectory) { [System.Security.AccessControl.DirectorySecurity]::new() } else { [System.Security.AccessControl.FileSecurity]::new() }
$acl.SetSecurityDescriptorSddlForm($saved, $section)
if ($isDirectory) { [System.IO.Directory]::SetAccessControl($target, $acl) } else { [System.IO.File]::SetAccessControl($target, $acl) }
$verified = if ($isDirectory) { [System.IO.Directory]::GetAccessControl($target, $section) } else { [System.IO.File]::GetAccessControl($target, $section) }
$actual = $verified.GetSecurityDescriptorSddlForm($section)
$savedRaw = [System.Security.AccessControl.RawSecurityDescriptor]::new($saved)
$actualRaw = [System.Security.AccessControl.RawSecurityDescriptor]::new($actual)
$savedBytes = [byte[]]::new($savedRaw.DiscretionaryAcl.BinaryLength)
$actualBytes = [byte[]]::new($actualRaw.DiscretionaryAcl.BinaryLength)
$savedRaw.DiscretionaryAcl.GetBinaryForm($savedBytes, 0)
$actualRaw.DiscretionaryAcl.GetBinaryForm($actualBytes, 0)
$bytesEqual = [System.Convert]::ToBase64String($savedBytes) -ceq [System.Convert]::ToBase64String($actualBytes)
$difference = [int]$savedRaw.ControlFlags -bxor [int]$actualRaw.ControlFlags
$flagsEqual = ($difference -band (-bnot [int][System.Security.AccessControl.ControlFlags]::DiscretionaryAclAutoInherited)) -eq 0
$restored = $bytesEqual -and $flagsEqual
$record = '{"acl_permissions_restored":' + $restored.ToString().ToLowerInvariant() + ',"raw_dacl_bytes_equal":' + $bytesEqual.ToString().ToLowerInvariant() + ',"control_flags_equal_except_auto_inherited":' + $flagsEqual.ToString().ToLowerInvariant() + ',"sddl_exact":' + ($saved -ceq $actual).ToString().ToLowerInvariant() + ',"auto_inherited_metadata_recomputed":' + ($difference -ne 0).ToString().ToLowerInvariant() + ',"control_flags_xor":' + $difference + ',"original_control_flags":' + [int]$savedRaw.ControlFlags + ',"restored_control_flags":' + [int]$actualRaw.ControlFlags + ',"raw_dacl_bytes":' + $savedBytes.Length + ',"original_ace_count":' + $savedRaw.DiscretionaryAcl.Count + ',"restored_ace_count":' + $actualRaw.DiscretionaryAcl.Count + '}'
[System.IO.File]::AppendAllText($env:QI_364_ACL_RESULT, $record + [System.Environment]::NewLine)
if (-not $restored) { throw 'Original DACL bytes or non-auto-inherited control flags differ' }
"#;
struct AclGuard {
    target: PathBuf,
    backup: PathBuf,
    armed: bool,
}
impl AclGuard {
    fn deny(evidence: &Evidence, relative: &str, rights: u32) -> Self {
        let target = evidence.path.join(relative).canonicalize().unwrap();
        assert!(target.starts_with(&evidence.path));
        let mut guard = Self {
            target,
            backup: evidence.path.join("original-dacl.sddl"),
            armed: true,
        };
        let result = guard.powershell(ACL_DENY, rights);
        if !result.status.success() {
            // Restoration is attempted even if the ACL setter reports an error after
            // changing the descriptor. A missing backup means no mutation ran.
            if !guard.backup.exists() {
                guard.armed = false;
            }
            panic!(
                "test-owned ACL installation failed: {}",
                String::from_utf8_lossy(&result.stderr)
            );
        }
        guard
    }
    fn powershell(&self, script: &str, rights: u32) -> Output {
        // Explicit Windows PowerShell 5.1 provides the .NET Framework ACL APIs.
        // No PowerShell modules are imported: an inherited PS7 PSModulePath
        // cannot select an incompatible Microsoft.PowerShell.Security module.
        let executable =
            PathBuf::from(std::env::var_os("SystemRoot").expect("Windows system root"))
                .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let target = self.target.to_str().unwrap();
        let backup = self.backup.to_str().unwrap();
        let result = self.backup.with_file_name("acl-restoration.jsonl");
        let result = result.to_str().unwrap();
        Command::new(executable)
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env(
                "QI_364_ACL_TARGET",
                target.strip_prefix(r"\\?\").unwrap_or(target),
            )
            .env(
                "QI_364_ACL_BACKUP",
                backup.strip_prefix(r"\\?\").unwrap_or(backup),
            )
            .env(
                "QI_364_ACL_RESULT",
                result.strip_prefix(r"\\?\").unwrap_or(result),
            )
            .env("QI_364_ACL_RIGHTS", rights.to_string())
            .stdin(Stdio::null())
            .output()
            .expect("Windows PowerShell ACL helper")
    }
    fn restore(&mut self) {
        if !self.armed {
            return;
        }
        let restored = self.powershell(ACL_RESTORE, 0);
        if restored.status.success() {
            self.armed = false;
            fs::write(
                self.backup.with_file_name("acl-restored.txt"),
                b"original raw DACL bytes and all control flags except OS-recomputed SE_DACL_AUTO_INHERITED restored and compared; see acl-restoration.jsonl\n",
            )
            .unwrap();
        } else if std::thread::panicking() {
            eprintln!(
                "test-owned DACL restoration failed: {}",
                self.target.display()
            );
        } else {
            panic!(
                "test-owned DACL restoration failed: {}",
                String::from_utf8_lossy(&restored.stderr)
            );
        }
    }
}
impl Drop for AclGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

#[test]
fn continuation_364_acl_read_data_denial_is_partial_and_preserves_originals() {
    let evidence = Evidence::new("acl-read");
    let mut acl = AclGuard::deny(&evidence, "denied.qcfg", 1); // ReadData only.
    let denial = fs::read(evidence.path.join("denied.qcfg")).unwrap_err();
    assert_eq!(
        denial.raw_os_error(),
        Some(5),
        "actual OS ACL denial required"
    );
    let output = evidence
        .command("reports/report.jsonl", &["denied.qcfg", "good.qcfg"])
        .output()
        .unwrap();
    acl.restore();
    evidence.record(
        "acl_read_data",
        &output,
        "\"os_probe_code\":5,\"acl_right\":\"ReadData\"",
    );
    let report = fs::read_to_string(evidence.path.join("reports/report.jsonl")).unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stderr.is_empty());
    assert!(report.contains("\"code\":\"KV_IO_DENIED\""));
    assert!(report.contains("\"file\":\"denied.qcfg\",\"status\":\"unreadable\""));
    assert!(report.contains("\"file\":\"good.qcfg\",\"status\":\"passed\""));
    assert!(report.contains(
        "\"files_processed\":1,\"files_passed\":1,\"files_failed\":0,\"files_unreadable\":1"
    ));
    assert!(report.ends_with("\"diagnostics\":1}\n"));
    evidence.assert_no_temporaries();
}

#[test]
fn output_creation_acl_denial_exits_two() {
    let evidence = Evidence::new("acl-create");
    let mut acl = AclGuard::deny(&evidence, "reports", 2); // CreateFiles only.
    let probe = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(evidence.path.join("reports/acl-probe"));
    let denial = match probe {
        Err(error) => error,
        Ok(file) => {
            drop(file);
            panic!("CreateFiles deny did not take effect");
        }
    };
    assert_eq!(denial.raw_os_error(), Some(5));
    let output = evidence
        .command("reports/report.jsonl", &["good.qcfg"])
        .output()
        .unwrap();
    acl.restore();
    evidence.record(
        "acl_create_files",
        &output,
        "\"os_probe_code\":5,\"acl_right\":\"CreateFiles\",\"policy\":\"structured output failure exits 2\"",
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("Output(Denied("), "{stderr}");
    assert!(
        stderr.contains(".qi-report-"),
        "failure must occur at actual temporary creation: {stderr}"
    );
    assert!(!evidence.path.join("reports/report.jsonl").exists());
    evidence.assert_no_temporaries();
}

fn pipe_without_readers() -> File {
    let mut read = std::ptr::null_mut();
    let mut write = std::ptr::null_mut();
    let result = unsafe { CreatePipe(&mut read, &mut write, std::ptr::null(), 0) };
    assert_ne!(result, 0, "CreatePipe: {}", io::Error::last_os_error());
    let reader = unsafe { File::from_raw_handle(read) };
    let writer = unsafe { File::from_raw_handle(write) };
    drop(reader); // Before spawn, so the child cannot win a pipe-close race.
    writer
}

#[test]
fn broken_stderr_while_reporting_output_failure_retains_terminal_exit_70() {
    let evidence = Evidence::new("broken-stderr-output-error");
    let missing = PathBuf::from(evidence.base()).join("missing-base");
    let make_command = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_qi-config-check"));
        command
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .args(["--app-base", missing.to_str().unwrap(), "--"]);
        command
    };
    let baseline = make_command().output().unwrap();
    fs::write(evidence.path.join("baseline-stderr.txt"), &baseline.stderr).unwrap();
    assert_eq!(baseline.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&baseline.stderr).contains("Output(ParentNotFound("));
    let output = make_command()
        .stderr(Stdio::from(pipe_without_readers()))
        .output()
        .unwrap();
    evidence.record(
        "broken_stderr_during_output_error",
        &output,
        "\"failure_source\":\"anonymous_stderr_pipe_with_no_readers\",\"output_error_control_exit\":2",
    );
    assert_eq!(output.status.code(), Some(70));
    assert!(output.stdout.is_empty());
    assert!(output.stderr.is_empty());
    assert!(!missing.exists());
    assert!(!evidence.path.join("reports/report.jsonl").exists());
    evidence.assert_no_temporaries();
}

#[test]
fn continuation_364_real_broken_stdout_preserves_complete_published_report() {
    let evidence = Evidence::new("broken-stdout");
    let baseline = evidence
        .command("reports/baseline.jsonl", &["good.qcfg"])
        .output()
        .unwrap();
    fs::write(evidence.path.join("baseline-stdout.txt"), &baseline.stdout).unwrap();
    fs::write(evidence.path.join("baseline-stderr.txt"), &baseline.stderr).unwrap();
    assert_eq!(baseline.status.code(), Some(0));
    let expected = fs::read(evidence.path.join("reports/baseline.jsonl")).unwrap();
    let output = evidence
        .command("reports/report.jsonl", &["good.qcfg"])
        .stdout(Stdio::from(pipe_without_readers()))
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    evidence.record(
        "broken_stdout",
        &output,
        "\"failure_source\":\"anonymous_pipe_with_no_readers\"",
    );
    assert_eq!(output.status.code(), Some(70));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        // Actual Windows pipe writers may report ERROR_BROKEN_PIPE (109) or
        // ERROR_NO_DATA (232). Preserve the observed code in the evidence.
        matches!(published_terminal_code(&stderr), Some(109 | 232)),
        "{stderr}"
    );
    assert_eq!(
        fs::read(evidence.path.join("reports/report.jsonl")).unwrap(),
        expected
    );
    evidence.assert_no_temporaries();
}
