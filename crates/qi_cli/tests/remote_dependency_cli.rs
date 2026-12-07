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
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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

    fn publish(&self, bundle: &Path) {
        let mut files = self.files.lock().unwrap();
        files.clear();
        for (path, bytes) in tree(bundle) {
            files.insert(
                format!("/{path}"),
                Response {
                    announced: bytes.len(),
                    bytes,
                    status: 200,
                },
            );
        }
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

fn publisher(fixture: &Fixture, server: &Server) {
    success(fixture.qi(
        "",
        &[
            "deps",
            "publisher",
            "init",
            "--dir",
            "publisher",
            "--source",
            &server.url,
        ],
    ));
}

fn publish_bundle(fixture: &Fixture, server: &Server, name: &str) {
    success(fixture.qi(
        "sender",
        &[
            "deps",
            "bundle",
            "--publisher",
            "../publisher",
            "--out",
            &format!("../{name}"),
        ],
    ));
    server.publish(&fixture.root.join(name));
}

fn root_remote(fixture: &Fixture, server: &Server, action: &str, out: Option<&str>) -> Output {
    let mut args = vec![
        "deps",
        action,
        "--from",
        &server.url,
        "--trust-root",
        "../publisher/root.pub",
    ];
    if let Some(out) = out {
        args.extend(["--out", out]);
    }
    fixture.qi("receiver", &args)
}

fn publisher_state(fixture: &Fixture) -> Value {
    serde_json::from_slice(&fs::read(fixture.root.join("publisher/publisher.json")).unwrap())
        .unwrap()
}

fn installed_state(fixture: &Fixture) -> BTreeMap<String, Vec<u8>> {
    fixture
        .cache_state("receiver")
        .into_iter()
        .filter(|(name, _)| name == "qi.lock" || name.starts_with(".qi/packages/"))
        .collect()
}

fn trust_state(fixture: &Fixture) -> Value {
    let root = fixture.root.join("receiver/.qi/trust");
    let source = fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
    serde_json::from_slice(&fs::read(source.join("state.json")).unwrap()).unwrap()
}

fn export_keys(fixture: &Fixture, server: &Server, name: &str) {
    success(fixture.qi(
        "",
        &[
            "deps",
            "publisher",
            "export",
            "--dir",
            "publisher",
            "--out",
            name,
        ],
    ));
    let data = fs::read(fixture.root.join(name)).unwrap();
    server.restore(
        "/keys.json",
        Response {
            announced: data.len(),
            bytes: data,
            status: 200,
        },
    );
}

#[test]
fn publisher_bundle_automatically_rotates_aged_keys_and_receivers_follow_root() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    let first = publisher_state(&fixture);
    success(root_remote(
        &fixture,
        &server,
        "fetch",
        Some("../received-one"),
    ));
    fixture.receiver("offline");
    success(fixture.qi(
        "offline",
        &[
            "deps",
            "install",
            "--offline",
            "--from",
            "../received-one",
            "--trust-root",
            "../publisher/root.pub",
            "--source",
            &server.url,
        ],
    ));
    assert_eq!(success(fixture.qi("offline", &["run"])), "42\n\n");
    let mut aged = publisher_state(&fixture);
    aged["signer_created"] = Value::from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - aged["rotate_after"].as_u64().unwrap()
            - 1,
    );
    fs::write(
        fixture.root.join("publisher/publisher.json"),
        serde_json::to_vec(&aged).unwrap(),
    )
    .unwrap();
    publish_bundle(&fixture, &server, "release-two");
    let second = publisher_state(&fixture);
    assert_ne!(
        first["catalog"]["active_key"],
        second["catalog"]["active_key"]
    );
    let first_public = hex_decode(first["catalog"]["active_key"].as_str().unwrap());
    assert!(second["catalog"]["revoked"]
        .as_array()
        .unwrap()
        .contains(&Value::String(hex_digest(&first_public))));
    success(root_remote(&fixture, &server, "install", None));
    assert_eq!(success(fixture.qi("receiver", &["run"])), "42\n\n");
    let saved = installed_state(&fixture);
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "install",
                "--offline",
                "--from",
                "../received-one",
                "--trust-root",
                "../publisher/root.pub",
                "--source",
                &server.url,
            ],
        ),
        "version rollback",
    );
    assert_eq!(saved, installed_state(&fixture));
    assert_eq!(
        trust_state(&fixture)["catalog"]["version"],
        second["catalog"]["version"]
    );
    fixture.no_partial("receiver");
}

fn hex_decode(value: &str) -> Vec<u8> {
    (0..value.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&value[index..index + 2], 16).unwrap())
        .collect()
}

fn hex_digest(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn observed_revocation_survives_bundle_failure_and_blocks_old_metadata_replay() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    success(root_remote(&fixture, &server, "install", None));
    let original = publisher_state(&fixture);
    let id = hex_digest(&hex_decode(
        original["catalog"]["active_key"].as_str().unwrap(),
    ));
    let installed = installed_state(&fixture);
    success(fixture.qi(
        "",
        &[
            "deps",
            "publisher",
            "revoke",
            "--dir",
            "publisher",
            "--key-id",
            &id,
        ],
    ));
    export_keys(&fixture, &server, "revoked.json");
    failure(
        root_remote(&fixture, &server, "install", None),
        "all signing keys are revoked",
    );
    assert_eq!(installed, installed_state(&fixture));
    let revoked = trust_state(&fixture);
    assert!(revoked["catalog"]["active_key"].is_null());
    assert!(revoked["catalog"]["revoked"]
        .as_array()
        .unwrap()
        .contains(&Value::String(id)));
    server.publish(&fixture.root.join("release-one"));
    failure(
        root_remote(&fixture, &server, "install", None),
        "version rollback",
    );
    assert_eq!(installed, installed_state(&fixture));
    assert_eq!(revoked, trust_state(&fixture));
    publish_bundle(&fixture, &server, "release-recovered");
    success(root_remote(&fixture, &server, "install", None));
    assert_eq!(success(fixture.qi("receiver", &["run"])), "42\n\n");
}

#[test]
fn root_signature_tampering_and_source_mismatch_stop_before_bundle_requests() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    success(root_remote(&fixture, &server, "install", None));
    let before = fixture.cache_state("receiver");
    server.requests.lock().unwrap().clear();
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "install",
                "--from",
                &server.url,
                "--trust-root",
                "../trusted.pub",
            ],
        ),
        "root signature verification failed",
    );
    assert_eq!(server.requests.lock().unwrap().as_slice(), &["/keys.json"]);
    let original = server.files.lock().unwrap()["/keys.json"].clone();
    let mut value: Value = serde_json::from_slice(&original.bytes).unwrap();
    value["active_key"] = Value::String("00".repeat(32));
    let data = serde_json::to_vec(&value).unwrap();
    server.restore(
        "/keys.json",
        Response {
            announced: data.len(),
            bytes: data,
            status: 200,
        },
    );
    failure(
        root_remote(&fixture, &server, "install", None),
        "root signature verification failed",
    );
    assert_eq!(before, fixture.cache_state("receiver"));
    server.restore("/keys.json", original);
    fixture.receiver("other");
    success(root_remote(
        &fixture,
        &server,
        "fetch",
        Some("../received-one"),
    ));
    failure(
        fixture.qi(
            "other",
            &[
                "deps",
                "install",
                "--offline",
                "--from",
                "../received-one",
                "--trust-root",
                "../publisher/root.pub",
                "--source",
                &format!("{}/other", server.url),
            ],
        ),
        "source does not match",
    );
    assert!(!fixture.root.join("other/qi.lock").exists());
}

#[test]
fn same_version_different_root_signed_catalog_is_rejected() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    for (name, data) in tree(&fixture.root.join("publisher")) {
        fixture.write(&format!("fork/{name}"), data);
    }
    publish_bundle(&fixture, &server, "release-one");
    success(root_remote(&fixture, &server, "install", None));
    let before = fixture.cache_state("receiver");
    success(fixture.qi("", &["deps", "publisher", "rotate", "--dir", "fork"]));
    success(fixture.qi(
        "",
        &[
            "deps",
            "publisher",
            "export",
            "--dir",
            "fork",
            "--out",
            "fork-keys.json",
        ],
    ));
    let data = fs::read(fixture.root.join("fork-keys.json")).unwrap();
    server.restore(
        "/keys.json",
        Response {
            announced: data.len(),
            bytes: data,
            status: 200,
        },
    );
    failure(
        root_remote(&fixture, &server, "install", None),
        "changed without a version increase",
    );
    assert_eq!(before, fixture.cache_state("receiver"));
}

#[test]
fn interrupted_download_preserves_packages_and_persists_new_key_directory_then_retries() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    success(root_remote(&fixture, &server, "install", None));
    let before = fixture.cache_state("receiver");
    let keys = server.files.lock().unwrap()["/keys.json"].clone();
    server.restore(
        "/keys.json",
        Response {
            announced: keys.bytes.len() + 8,
            bytes: keys.bytes[..10].to_vec(),
            status: 200,
        },
    );
    failure(
        root_remote(&fixture, &server, "install", None),
        "HTTP download interrupted",
    );
    assert_eq!(before, fixture.cache_state("receiver"));
    success(fixture.qi("", &["deps", "publisher", "renew", "--dir", "publisher"]));
    export_keys(&fixture, &server, "renewed.json");
    let installed = installed_state(&fixture);
    let path = server.source_path();
    let source = server.files.lock().unwrap()[&path].clone();
    server.restore(
        &path,
        Response {
            announced: source.bytes.len(),
            bytes: source.bytes[..3].to_vec(),
            status: 200,
        },
    );
    failure(
        root_remote(&fixture, &server, "install", None),
        "HTTP download interrupted",
    );
    assert_eq!(installed, installed_state(&fixture));
    assert_eq!(
        trust_state(&fixture)["catalog"]["version"],
        publisher_state(&fixture)["catalog"]["version"]
    );
    fixture.no_partial("receiver");
    server.restore(&path, source);
    success(root_remote(&fixture, &server, "install", None));
    assert_eq!(success(fixture.qi("receiver", &["run"])), "42\n\n");
}

#[test]
fn publisher_and_client_os_locks_release_for_retry_and_existing_outputs_are_protected() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    let before = tree(&fixture.root.join("publisher"));
    failure(
        fixture.qi(
            "sender",
            &[
                "deps",
                "bundle",
                "--publisher",
                "../publisher",
                "--out",
                "../release-one",
            ],
        ),
        "destination already exists",
    );
    assert_eq!(before, tree(&fixture.root.join("publisher")));
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(fixture.root.join("publisher/operation.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    failure(
        fixture.qi("", &["deps", "publisher", "renew", "--dir", "publisher"]),
        "operation is busy",
    );
    drop(lock);
    // Windows excludes byte reads through other handles while this file is
    // locked. Compare every file after release, before any successful retry.
    assert_eq!(before, tree(&fixture.root.join("publisher")));
    success(fixture.qi("", &["deps", "publisher", "renew", "--dir", "publisher"]));
    export_keys(&fixture, &server, "renewed.json");
    success(root_remote(&fixture, &server, "install", None));
    let trust_dir = fs::read_dir(fixture.root.join("receiver/.qi/trust"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let installed = fixture.cache_state("receiver");
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(trust_dir.join("operation.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    failure(
        root_remote(&fixture, &server, "install", None),
        "operation is busy",
    );
    drop(lock);
    assert_eq!(installed, fixture.cache_state("receiver"));
    success(root_remote(&fixture, &server, "install", None));
    fixture.write("already/marker", "keep");
    let state = fixture.cache_state("receiver");
    failure(
        root_remote(&fixture, &server, "fetch", Some("../already")),
        "destination already exists",
    );
    assert_eq!(
        fs::read(fixture.root.join("already/marker")).unwrap(),
        b"keep"
    );
    assert_eq!(state, fixture.cache_state("receiver"));
}

#[test]
fn offline_root_mode_rechecks_signatures_and_has_no_network_fallback() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    success(root_remote(
        &fixture,
        &server,
        "fetch",
        Some("../received-one"),
    ));
    let source = server.url.clone();
    drop(server);
    success(fixture.qi(
        "receiver",
        &[
            "deps",
            "install",
            "--offline",
            "--from",
            "../received-one",
            "--trust-root",
            "../publisher/root.pub",
            "--source",
            &source,
        ],
    ));
    let installed = installed_state(&fixture);
    let metadata = fixture.root.join("received-one/bundle-signature.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&metadata).unwrap()).unwrap();
    value["signature"] = Value::String("00".repeat(64));
    fs::write(&metadata, serde_json::to_vec(&value).unwrap()).unwrap();
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "install",
                "--offline",
                "--from",
                "../received-one",
                "--trust-root",
                "../publisher/root.pub",
                "--source",
                &source,
            ],
        ),
        "signature verification failed",
    );
    assert_eq!(installed, installed_state(&fixture));
    failure(
        fixture.qi(
            "receiver",
            &[
                "deps",
                "install",
                "--from",
                &source,
                "--trust-root",
                "../publisher/root.pub",
            ],
        ),
        "HTTP download failed",
    );
    assert_eq!(installed, installed_state(&fixture));
}

#[test]
fn publisher_input_and_explicit_trust_modes_reject_invalid_or_conflicting_options() {
    let fixture = Fixture::new();
    fixture.prepare();
    failure(
        fixture.qi(
            "",
            &[
                "deps",
                "publisher",
                "init",
                "--dir",
                "bad",
                "--source",
                "https://example.test/release",
                "--valid-for",
                "18446744073709551615",
            ],
        ),
        "must be 1..",
    );
    assert!(!fixture.root.join("bad").exists());
    let output = fixture.qi(
        "receiver",
        &[
            "deps",
            "install",
            "--from",
            "https://example.test",
            "--trust-root",
            "../trusted.pub",
            "--trusted-key",
            "../trusted.pub",
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("choose exactly one"));
    let output = fixture.qi(
        "receiver",
        &[
            "deps",
            "install",
            "--offline",
            "--from",
            "../bundle",
            "--trust-root",
            "../trusted.pub",
        ],
    );
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("--source"));
}

fn signed_key_directory(fixture: &Fixture, value: &mut Value) -> Vec<u8> {
    let root =
        Ed25519KeyPair::from_pkcs8(&fs::read(fixture.root.join("publisher/root.pk8")).unwrap())
            .unwrap();
    let mut message = b"Qi package signing keyring\0v1\0Ed25519\0".to_vec();
    let source = value["source"].as_str().unwrap();
    message.extend_from_slice(&(source.len() as u32).to_le_bytes());
    message.extend_from_slice(source.as_bytes());
    for name in ["version", "issued", "expires"] {
        message.extend_from_slice(&value[name].as_u64().unwrap().to_le_bytes());
    }
    if let Some(key) = value["active_key"].as_str() {
        message.push(1);
        message.extend_from_slice(&hex_decode(key));
    } else {
        message.push(0);
    }
    let revoked = value["revoked"].as_array().unwrap();
    message.extend_from_slice(&(revoked.len() as u32).to_le_bytes());
    for key in revoked {
        message.extend_from_slice(key.as_str().unwrap().as_bytes());
    }
    value["signature"] = Value::String(
        root.sign(&message)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect(),
    );
    serde_json::to_vec(value).unwrap()
}

#[test]
fn root_signed_expired_future_and_revocation_rollback_metadata_are_rejected() {
    let fixture = Fixture::new();
    fixture.prepare();
    let server = Server::new(&fixture.root.join("bundle"));
    publisher(&fixture, &server);
    publish_bundle(&fixture, &server, "release-one");
    success(root_remote(&fixture, &server, "install", None));
    let original = publisher_state(&fixture)["catalog"].clone();
    let before = fixture.cache_state("receiver");
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    for (issued, expires) in [(time - 120, time - 1), (time + 3600, time + 7200)] {
        let mut value = original.clone();
        value["version"] = Value::from(original["version"].as_u64().unwrap() + 1);
        value["issued"] = Value::from(issued);
        value["expires"] = Value::from(expires);
        let data = signed_key_directory(&fixture, &mut value);
        server.restore(
            "/keys.json",
            Response {
                announced: data.len(),
                bytes: data,
                status: 200,
            },
        );
        server.requests.lock().unwrap().clear();
        failure(
            root_remote(&fixture, &server, "install", None),
            "not yet valid or has expired",
        );
        assert_eq!(server.requests.lock().unwrap().as_slice(), &["/keys.json"]);
        assert_eq!(before, fixture.cache_state("receiver"));
    }
    success(fixture.qi("", &["deps", "publisher", "rotate", "--dir", "publisher"]));
    export_keys(&fixture, &server, "rotated.json");
    failure(
        root_remote(&fixture, &server, "install", None),
        "signature verification failed",
    );
    let state = fixture.cache_state("receiver");
    let mut forget = publisher_state(&fixture)["catalog"].clone();
    forget["version"] = Value::from(forget["version"].as_u64().unwrap() + 1);
    forget["revoked"] = Value::Array(Vec::new());
    let data = signed_key_directory(&fixture, &mut forget);
    server.restore(
        "/keys.json",
        Response {
            announced: data.len(),
            bytes: data,
            status: 200,
        },
    );
    failure(
        root_remote(&fixture, &server, "install", None),
        "rolled back issuance or revocations",
    );
    assert_eq!(state, fixture.cache_state("receiver"));
}
