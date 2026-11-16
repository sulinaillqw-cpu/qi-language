//! Actual HTTP and Ed25519 CLI transfer, rejection and recovery regressions.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ring::signature::Ed25519KeyPair;
use serde_json::Value;
use sha2::{Digest, Sha256};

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
                "qi-remote-deps-{}-{}",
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
    fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }
    fn prepare(&self) {
        self.write("sender/qi.toml", "[project]\nname=\"remote_consumer\"\n[dependencies]\nmath={registry=\"catalog\",version=\"^1\"}\n");
        self.write(
            "sender/src/main.qi",
            "import math.lib as math\nfun main() {\n    println(math.value())\n}\n",
        );
        self.write(
            "sender/catalog/math/1.0.0/qi.toml",
            "[project]\nname=\"math\"\nversion=\"1.0.0\"\n",
        );
        self.write(
            "sender/catalog/math/1.0.0/src/lib.qi",
            "module lib\nfun value() -> Int {\n    return 42\n}\n",
        );
        success(self.qi("sender", &["deps", "lock"]));
        success(self.qi(
            "",
            &[
                "deps",
                "keygen",
                "--private",
                "private.pk8",
                "--public",
                "trusted.pub",
            ],
        ));
        success(self.qi(
            "sender",
            &[
                "deps",
                "bundle",
                "--out",
                "../bundle",
                "--sign-key",
                "../private.pk8",
            ],
        ));
        self.receiver("receiver");
    }
    fn receiver(&self, name: &str) {
        self.write(
            &format!("{name}/qi.toml"),
            fs::read(self.root.join("sender/qi.toml")).unwrap(),
        );
        self.write(
            &format!("{name}/src/main.qi"),
            fs::read(self.root.join("sender/src/main.qi")).unwrap(),
        );
    }
    fn qi(&self, directory: &str, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_qi"))
            .args(args)
            .current_dir(self.root.join(directory))
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
    fn remote(
        &self,
        directory: &str,
        action: &str,
        server: &Server,
        output: Option<&str>,
    ) -> Output {
        let mut args = vec![
            "deps",
            action,
            "--from",
            server.url.as_str(),
            "--trusted-key",
            "../trusted.pub",
        ];
        if let Some(path) = output {
            args.extend(["--out", path]);
        }
        self.qi(directory, &args)
    }
    fn cache_state(&self, directory: &str) -> BTreeMap<String, Vec<u8>> {
        tree(&self.root.join(directory))
            .into_iter()
            .filter(|(name, _)| name == "qi.lock" || name.starts_with(".qi/"))
            .collect()
    }
    fn no_partial(&self, directory: &str) {
        assert!(fs::read_dir(self.root.join(directory))
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".qi-download")));
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        if fs::canonicalize(&self.root)
            .is_ok_and(|path| path == self.root && path.parent() == Some(self.parent.as_path()))
        {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, current: &Path, result: &mut BTreeMap<String, Vec<u8>>) {
        if !current.exists() {
            return;
        }
        for entry in fs::read_dir(current).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, result);
            } else {
                result.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut result = BTreeMap::new();
    walk(root, root, &mut result);
    result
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

fn failure(output: Output, fragment: &str) {
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(fragment),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
}

#[derive(Clone)]
struct Response {
    bytes: Vec<u8>,
    status: u16,
    announced: usize,
}

struct Server {
    url: String,
    files: Arc<Mutex<BTreeMap<String, Response>>>,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Server {
    fn new(bundle: &Path) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let files = Arc::new(Mutex::new(
            tree(bundle)
                .into_iter()
                .map(|(path, bytes)| {
                    (
                        format!("/{path}"),
                        Response {
                            announced: bytes.len(),
                            bytes,
                            status: 200,
                        },
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        ));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let copied_files = files.clone();
        let copied_requests = requests.clone();
        let copied_stop = stop.clone();
        let worker =
            thread::spawn(move || {
                while !copied_stop.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            // Windows accepted sockets inherit the listener's
                            // nonblocking mode. Read the full request in blocking
                            // mode instead of replying to an incomplete prefix.
                            stream.set_nonblocking(false).unwrap();
                            stream
                                .set_read_timeout(Some(Duration::from_secs(2)))
                                .unwrap();
                            let mut request = Vec::new();
                            loop {
                                let mut byte = [0];
                                if stream.read(&mut byte).unwrap_or_default() == 0 {
                                    break;
                                }
                                request.push(byte[0]);
                                if request.ends_with(b"\r\n\r\n") || request.len() >= 8192 {
                                    break;
                                }
                            }
                            if !request.ends_with(b"\r\n\r\n") {
                                continue;
                            }
                            let path = String::from_utf8_lossy(&request)
                                .split_whitespace()
                                .nth(1)
                                .unwrap_or("/")
                                .to_owned();
                            copied_requests.lock().unwrap().push(path.clone());
                            let response =
                                copied_files.lock().unwrap().get(&path).cloned().unwrap_or(
                                    Response {
                                        bytes: Vec::new(),
                                        status: 404,
                                        announced: 0,
                                    },
                                );
                            let header = format!(
                            "HTTP/1.1 {} Result\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            response.status, response.announced
                        );
                            let _ = stream
                                .write_all(header.as_bytes())
                                .and_then(|_| stream.write_all(&response.bytes));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2))
                        }
                        Err(error) => panic!("HTTP fixture: {error}"),
                    }
                }
            });
        Self {
            url,
            files,
            requests,
            stop,
            worker: Some(worker),
        }
    }
    fn source_path(&self) -> String {
        self.files
            .lock()
            .unwrap()
            .keys()
            .find(|path| path.ends_with("/src/lib.qi"))
            .unwrap()
            .clone()
    }
    fn restore(&self, path: &str, value: Response) {
        self.files.lock().unwrap().insert(path.to_owned(), value);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
        self.worker.take().unwrap().join().unwrap();
    }
}

#[test]
fn signed_http_fetch_offline_install_and_direct_install_consume_exact_bytes() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    success(fixture.remote("receiver", "fetch", &server, Some("downloaded")));
    assert_eq!(
        tree(&fixture.root.join("bundle")),
        tree(&fixture.root.join("receiver/downloaded"))
    );
    assert!(fixture.cache_state("receiver").is_empty());
    // Producers and transport are unavailable during the signed offline install.
    drop(server);
    fs::rename(
        fixture.root.join("sender"),
        fixture.root.join("unavailable-sender"),
    )
    .unwrap();
    success(fixture.qi(
        "receiver",
        &[
            "deps",
            "install",
            "--offline",
            "--from",
            "downloaded",
            "--trusted-key",
            "../trusted.pub",
        ],
    ));
    assert_eq!(success(fixture.qi("receiver", &["run"])), "42\n\n");
    let state = fixture.cache_state("receiver");
    // Old 417 syntax still accepts an ordinary trusted local bundle.
    success(fixture.qi(
        "receiver",
        &["deps", "install", "--offline", "--from", "downloaded"],
    ));
    assert_eq!(fixture.cache_state("receiver"), state);
    let server = Server::new(&fixture.root.join("bundle"));
    success(fixture.remote("receiver", "install", &server, None));
    assert_eq!(fixture.cache_state("receiver"), state);
    fixture.no_partial("receiver");
}

#[test]
fn wrong_signature_and_wrong_trusted_key_stop_before_package_downloads() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    success(fixture.remote("receiver", "install", &server, None));
    let state = fixture.cache_state("receiver");
    let original = server.files.lock().unwrap()["/bundle-signature.json"].clone();
    let mut metadata: Value = serde_json::from_slice(&original.bytes).unwrap();
    metadata["signature"] = Value::String("00".repeat(64));
    let bytes = serde_json::to_vec(&metadata).unwrap();
    server.restore(
        "/bundle-signature.json",
        Response {
            announced: bytes.len(),
            bytes,
            status: 200,
        },
    );
    server.requests.lock().unwrap().clear();
    failure(
        fixture.remote("receiver", "install", &server, None),
        "signature verification failed",
    );
    assert_eq!(
        server.requests.lock().unwrap().as_slice(),
        ["/bundle-signature.json"]
    );
    failure(
        fixture.remote("receiver", "fetch", &server, Some("failed")),
        "signature verification failed",
    );
    assert!(!fixture.root.join("receiver/failed").exists());
    assert_eq!(fixture.cache_state("receiver"), state);
    server.restore("/bundle-signature.json", original);
    success(fixture.qi(
        "",
        &[
            "deps",
            "keygen",
            "--private",
            "other.pk8",
            "--public",
            "other.pub",
        ],
    ));
    let key = fs::read(fixture.root.join("trusted.pub")).unwrap();
    fixture.write(
        "trusted.pub",
        fs::read(fixture.root.join("other.pub")).unwrap(),
    );
    failure(
        fixture.remote("receiver", "install", &server, None),
        "signature verification failed",
    );
    assert_eq!(fixture.cache_state("receiver"), state);
    fixture.write("trusted.pub", key);
    success(fixture.remote("receiver", "install", &server, None));
    assert_eq!(fixture.cache_state("receiver"), state);
    fixture.no_partial("receiver");
}

#[test]
fn tampered_content_and_truncated_http_preserve_lock_cache_then_retry() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    success(fixture.remote("receiver", "install", &server, None));
    let state = fixture.cache_state("receiver");
    let path = server.source_path();
    let original = server.files.lock().unwrap()[&path].clone();
    let mut tampered = original.clone();
    tampered.bytes[0] ^= 1;
    server.restore(&path, tampered);
    failure(
        fixture.remote("receiver", "install", &server, None),
        "SHA256 mismatch",
    );
    failure(
        fixture.remote("receiver", "fetch", &server, Some("failed")),
        "SHA256 mismatch",
    );
    assert_eq!(fixture.cache_state("receiver"), state);
    assert!(!fixture.root.join("receiver/failed").exists());
    fixture.no_partial("receiver");
    let mut truncated = original.clone();
    truncated.bytes.truncate(truncated.bytes.len() / 2);
    server.restore(&path, truncated);
    failure(
        fixture.remote("receiver", "install", &server, None),
        "HTTP download interrupted",
    );
    failure(
        fixture.remote("receiver", "fetch", &server, Some("failed")),
        "HTTP download interrupted",
    );
    assert_eq!(fixture.cache_state("receiver"), state);
    assert!(!fixture.root.join("receiver/failed").exists());
    fixture.no_partial("receiver");
    server.restore(&path, original);
    success(fixture.remote("receiver", "fetch", &server, Some("recovered")));
    success(fixture.remote("receiver", "install", &server, None));
    assert_eq!(fixture.cache_state("receiver"), state);
    fixture.no_partial("receiver");
}

#[test]
fn existing_destination_and_key_outputs_are_never_overwritten() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    fixture.write("receiver/existing/keep.txt", "keep");
    failure(
        fixture.remote("receiver", "fetch", &server, Some("existing")),
        "destination already exists",
    );
    assert_eq!(
        fs::read(fixture.root.join("receiver/existing/keep.txt")).unwrap(),
        b"keep"
    );
    assert!(server.requests.lock().unwrap().is_empty());
    let old = fs::read(fixture.root.join("trusted.pub")).unwrap();
    failure(
        fixture.qi(
            "",
            &[
                "deps",
                "keygen",
                "--private",
                "fresh.pk8",
                "--public",
                "trusted.pub",
            ],
        ),
        "cannot access",
    );
    assert!(!fixture.root.join("fresh.pk8").exists());
    assert_eq!(fs::read(fixture.root.join("trusted.pub")).unwrap(), old);
    failure(
        fixture.qi(
            "sender",
            &[
                "deps",
                "bundle",
                "--out",
                "../bundle",
                "--sign-key",
                "../private.pk8",
            ],
        ),
        "destination already exists",
    );
}

fn resign(fixture: &Fixture, value: &mut Value) {
    let key =
        Ed25519KeyPair::from_pkcs8(&fs::read(fixture.root.join("private.pk8")).unwrap()).unwrap();
    let mut message = b"Qi signed dependency bundle\0v1\0Ed25519\0".to_vec();
    let files = value["files"].as_array().unwrap();
    message.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for file in files {
        let path = file["path"].as_str().unwrap();
        message.extend_from_slice(&(path.len() as u32).to_le_bytes());
        message.extend_from_slice(path.as_bytes());
        message.extend_from_slice(&file["bytes"].as_u64().unwrap().to_le_bytes());
        message.extend_from_slice(file["sha256"].as_str().unwrap().as_bytes());
    }
    value["signature"] = Value::String(
        key.sign(&message)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    );
}

#[test]
fn signed_unsafe_paths_huge_sizes_and_duplicate_paths_are_rejected_before_downloads() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    let original: Value =
        serde_json::from_slice(&server.files.lock().unwrap()["/bundle-signature.json"].bytes)
            .unwrap();
    for kind in ["traversal", "huge", "duplicate"] {
        let mut value = original.clone();
        match kind {
            "traversal" => value["files"][0]["path"] = Value::String("../escaped.qi".into()),
            "huge" => value["files"][0]["bytes"] = Value::from(u64::MAX),
            "duplicate" => {
                let first = value["files"][0].clone();
                value["files"].as_array_mut().unwrap().push(first);
            }
            _ => unreachable!(),
        }
        resign(&fixture, &mut value);
        let bytes = serde_json::to_vec(&value).unwrap();
        server.restore(
            "/bundle-signature.json",
            Response {
                announced: bytes.len(),
                bytes,
                status: 200,
            },
        );
        server.requests.lock().unwrap().clear();
        let output = fixture.remote("receiver", "install", &server, None);
        assert_eq!(output.status.code(), Some(1));
        assert_eq!(
            server.requests.lock().unwrap().as_slice(),
            ["/bundle-signature.json"]
        );
        assert!(fixture.cache_state("receiver").is_empty());
        fixture.no_partial("receiver");
    }
    assert!(!fixture.root.join("receiver/escaped.qi").exists());
}

#[test]
fn trusted_metadata_cannot_bypass_root_manifest_and_package_digest_validation() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    let path = server.source_path();
    let mut response = server.files.lock().unwrap()[&path].clone();
    response.bytes[0] ^= 1;
    let mut metadata: Value =
        serde_json::from_slice(&server.files.lock().unwrap()["/bundle-signature.json"].bytes)
            .unwrap();
    for entry in metadata["files"].as_array_mut().unwrap() {
        if entry["path"].as_str().unwrap() == path.trim_start_matches('/') {
            entry["sha256"] = Value::String(format!("{:x}", Sha256::digest(&response.bytes)));
        }
    }
    resign(&fixture, &mut metadata);
    let bytes = serde_json::to_vec(&metadata).unwrap();
    server.restore(
        "/bundle-signature.json",
        Response {
            announced: bytes.len(),
            bytes,
            status: 200,
        },
    );
    server.restore(&path, response);
    failure(
        fixture.remote("receiver", "install", &server, None),
        "source checksum mismatch",
    );
    assert!(fixture.cache_state("receiver").is_empty());
    fixture.no_partial("receiver");
    let server = Server::new(&fixture.root.join("bundle"));
    fixture.write("receiver/qi.toml", "[project]\nname=\"different_root\"\n");
    failure(
        fixture.remote("receiver", "install", &server, None),
        "root manifest differs",
    );
    assert!(fixture.cache_state("receiver").is_empty());
    fixture.no_partial("receiver");
}

#[test]
fn offline_signature_recheck_rejects_tampering_and_wrong_key() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    success(fixture.remote("receiver", "fetch", &server, Some("downloaded")));
    success(fixture.qi(
        "receiver",
        &[
            "deps",
            "install",
            "--from",
            "downloaded",
            "--offline",
            "--trusted-key",
            "../trusted.pub",
        ],
    ));
    let state = fixture.cache_state("receiver");
    let source = tree(&fixture.root.join("receiver/downloaded"))
        .keys()
        .find(|path| path.ends_with("src/lib.qi"))
        .unwrap()
        .clone();
    let path = fixture.root.join("receiver/downloaded").join(source);
    let original = fs::read(&path).unwrap();
    let mut changed = original.clone();
    changed[0] ^= 1;
    fs::write(&path, changed).unwrap();
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "install",
                "--offline",
                "--from",
                "downloaded",
                "--trusted-key",
                "../trusted.pub",
            ],
        ),
        "source checksum mismatch",
    );
    assert_eq!(fixture.cache_state("receiver"), state);
    fs::write(path, original).unwrap();
    success(fixture.qi(
        "",
        &[
            "deps",
            "keygen",
            "--private",
            "other.pk8",
            "--public",
            "other.pub",
        ],
    ));
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "install",
                "--offline",
                "--from",
                "downloaded",
                "--trusted-key",
                "../other.pub",
            ],
        ),
        "signature verification failed",
    );
    assert_eq!(fixture.cache_state("receiver"), state);
}

#[test]
fn transport_policy_rejects_redirects_and_http_without_explicit_opt_in() {
    let fixture = Fixture::new();
    fixture.prepare();
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "fetch",
                "--from",
                "http://example.invalid/packages",
                "--trusted-key",
                "../trusted.pub",
                "--out",
                "download",
            ],
        ),
        "HTTP requires explicit --allow-http",
    );
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "fetch",
                "--from",
                "https://user:pass@example.invalid/packages",
                "--trusted-key",
                "../trusted.pub",
                "--out",
                "download",
            ],
        ),
        "without credentials",
    );
    let server = Server::new(&fixture.root.join("bundle"));
    server.restore(
        "/bundle-signature.json",
        Response {
            bytes: Vec::new(),
            status: 302,
            announced: 0,
        },
    );
    failure(
        fixture.remote("receiver", "fetch", &server, Some("download")),
        "HTTP status 302",
    );
    assert_eq!(server.requests.lock().unwrap().len(), 1);
    assert!(fixture.cache_state("receiver").is_empty());
    assert!(!fixture.root.join("receiver/download").exists());
    fixture.no_partial("receiver");
}
