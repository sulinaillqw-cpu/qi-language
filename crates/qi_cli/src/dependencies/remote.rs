//! Authenticated directory bundles over HTTP(S), staged before publication.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use ring::{
    rand::SystemRandom,
    signature::{self, KeyPair},
};

use super::*;

pub(super) mod keyring;
pub(super) mod registry;

const SIGNATURE_FILE: &str = "bundle-signature.json";
const DOMAIN: &[u8] = b"Qi signed dependency bundle\0v1\0Ed25519\0";
const MAX_METADATA: usize = 4 * MAX_TEXT;
const MAX_FILES: usize = 16_384;
const MAX_TRANSFER: usize = MAX_GRAPH_BYTES + MAX_TEXT;
const DOWNLOAD_DEADLINE: Duration = Duration::from_secs(120);

struct Entry {
    path: String,
    bytes: usize,
    sha256: String,
}

fn signature_error(message: impl Into<String>) -> CliError {
    problem(format!("signed dependency bundle: {}", message.into()))
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn decode_hex(text: &str, size: usize) -> Result<Vec<u8>, CliError> {
    if text.len() != size * 2
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(signature_error("invalid signature encoding"));
    }
    (0..text.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&text[index..index + 2], 16)
                .map_err(|_| signature_error("invalid signature encoding"))
        })
        .collect()
}

fn portable_component(value: &str) -> bool {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.ends_with(['.', ' '])
        || value
            .chars()
            .any(|c| c.is_control() || "<>:\\|?*".contains(c))
    {
        return false;
    }
    let stem = value
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    !matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
}

fn safe_path(path: &str) -> bool {
    if path == "qi.lock" {
        return true;
    }
    if path.len() > 4096 {
        return false;
    }
    let parts: Vec<_> = path.split('/').collect();
    parts.len() >= 3
        && parts.len() <= 68
        && parts[0] == "packages"
        && hash_valid(parts[1])
        && parts.iter().all(|part| portable_component(part))
        && ((parts.len() == 3 && parts[2] == "qi.toml")
            || (parts.len() >= 4 && parts[2] == "src" && path.ends_with(".qi")))
}

fn canonical(entries: &[Entry]) -> Vec<u8> {
    let mut message = DOMAIN.to_vec();
    message.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    for entry in entries {
        message.extend_from_slice(&(entry.path.len() as u32).to_le_bytes());
        message.extend_from_slice(entry.path.as_bytes());
        message.extend_from_slice(&(entry.bytes as u64).to_le_bytes());
        message.extend_from_slice(entry.sha256.as_bytes());
    }
    message
}

fn parse_manifest(data: &[u8], key: &[u8]) -> Result<Vec<Entry>, CliError> {
    if key.len() != 32 {
        return Err(signature_error(
            "trusted Ed25519 public key must contain exactly 32 raw bytes",
        ));
    }
    let manifest: Value = serde_json::from_slice(data)
        .map_err(|_| signature_error("invalid signature manifest JSON"))?;
    if manifest["schema"] != 1
        || manifest["algorithm"] != "Ed25519"
        || manifest.as_object().map(|v| v.len()) != Some(4)
    {
        return Err(signature_error(
            "unsupported signature manifest schema/algorithm",
        ));
    }
    let files = manifest["files"]
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= MAX_FILES)
        .ok_or_else(|| signature_error("invalid signed file count"))?;
    let mut entries = Vec::new();
    let mut total = 0usize;
    let mut paths = BTreeSet::new();
    let mut previous = "";
    for file in files {
        let path = file["path"]
            .as_str()
            .ok_or_else(|| signature_error("invalid signed path"))?;
        if !safe_path(path)
            || path <= previous
            || !paths.insert(path.to_lowercase())
            || file.as_object().map(|v| v.len()) != Some(3)
        {
            return Err(signature_error("unsafe, duplicate or unsorted signed path"));
        }
        previous = path;
        let size = file["bytes"]
            .as_u64()
            .filter(|size| *size <= MAX_TEXT as u64)
            .ok_or_else(|| {
                signature_error("signed file exceeds 1048576 bytes or has invalid size")
            })? as usize;
        total = total
            .checked_add(size)
            .filter(|total| *total <= MAX_TRANSFER)
            .ok_or_else(|| signature_error("signed bundle exceeds transfer byte limit"))?;
        let digest = file["sha256"]
            .as_str()
            .filter(|digest| hash_valid(digest))
            .ok_or_else(|| signature_error("invalid signed SHA256"))?;
        entries.push(Entry {
            path: path.to_owned(),
            bytes: size,
            sha256: digest.to_owned(),
        });
    }
    if !entries.iter().any(|entry| entry.path == "qi.lock") {
        return Err(signature_error("signature manifest is missing qi.lock"));
    }
    let sig = manifest["signature"]
        .as_str()
        .ok_or_else(|| signature_error("missing Ed25519 signature"))?;
    signature::UnparsedPublicKey::new(&signature::ED25519, key)
        .verify(&canonical(&entries), &decode_hex(sig, 64)?)
        .map_err(|_| signature_error("Ed25519 signature verification failed for trusted key"))?;
    Ok(entries)
}

fn key_bytes(path: &Path) -> Result<Vec<u8>, CliError> {
    bytes(path, 4096)
}

pub(super) fn keygen(private: &Path, public: &Path) -> Result<String, CliError> {
    // Each output uses create_new and failed calls remove only files they created.
    let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
        .map_err(|_| signature_error("could not generate Ed25519 key"))?;
    let key = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
        .map_err(|_| signature_error("could not read generated Ed25519 key"))?;
    let mut created = Vec::new();
    let result: Result<(), CliError> = (|| {
        for (path, data) in [
            (private, pkcs8.as_ref()),
            (public, key.public_key().as_ref()),
        ] {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path).map_err(|error| io_error(path, error))?;
            created.push(path.to_path_buf());
            file.write_all(data)
                .and_then(|_| file.sync_all())
                .map_err(|error| io_error(path, error))?;
        }
        Ok(())
    })();
    if result.is_err() {
        for path in created {
            let _ = fs::remove_file(path);
        }
    }
    result?;
    Ok(format!(
        "Created Ed25519 key pair; public key SHA256 {}",
        fingerprint(key.public_key().as_ref())
    ))
}

pub(super) fn sign_bundle(bundle: &Path, private: &Path) -> Result<(), CliError> {
    let key = signature::Ed25519KeyPair::from_pkcs8(&key_bytes(private)?).map_err(|_| {
        signature_error("signing key must be Ed25519 PKCS8 v2 DER (use qi deps keygen)")
    })?;
    let lock = bytes(&bundle.join("qi.lock"), MAX_TEXT)?;
    let value: Value =
        serde_json::from_slice(&lock).map_err(|_| signature_error("invalid qi.lock"))?;
    let packages = value["packages"]
        .as_object()
        .ok_or_else(|| signature_error("invalid qi.lock packages"))?;
    let mut data = BTreeMap::from([("qi.lock".to_owned(), lock)]);
    for node in packages.values() {
        let digest = field(node, "sha256")?;
        if !hash_valid(digest) {
            return Err(signature_error("invalid package digest"));
        }
        for (path, bytes) in snapshot(&bundle.join("packages").join(digest))? {
            data.insert(format!("packages/{digest}/{path}"), bytes);
        }
    }
    let entries: Vec<_> = data
        .iter()
        .map(|(path, data)| Entry {
            path: path.clone(),
            bytes: data.len(),
            sha256: fingerprint(data),
        })
        .collect();
    let message = canonical(&entries);
    let files: Vec<_> = entries
        .iter()
        .map(|entry| json!({"path":entry.path,"bytes":entry.bytes,"sha256":entry.sha256}))
        .collect();
    let metadata =
        serde_json::to_vec_pretty(&json!({"schema":1,"algorithm":"Ed25519","files":files,
        "signature":hex(key.sign(&message).as_ref())}))
        .map_err(|error| signature_error(error.to_string()))?;
    if metadata.len() > MAX_METADATA {
        return Err(signature_error("signature manifest exceeds 4 MiB"));
    }
    parse_manifest(&metadata, key.public_key().as_ref())?;
    fs::write(bundle.join(SIGNATURE_FILE), metadata).map_err(|error| io_error(bundle, error))
}

pub(super) fn verify_graph(
    bundle: &Path,
    public: &Path,
    graph: &LockedGraph,
) -> Result<(), CliError> {
    verify_graph_data(
        &bytes(&bundle.join(SIGNATURE_FILE), MAX_METADATA)?,
        &key_bytes(public)?,
        graph,
    )
}

fn verify_graph_data(metadata: &[u8], public: &[u8], graph: &LockedGraph) -> Result<(), CliError> {
    let entries = parse_manifest(metadata, public)?;
    // These are the exact bytes consumed by install_prepared, not fresh reads of
    // an untrusted directory that may have changed after signature verification.
    let mut consumed = BTreeMap::from([("qi.lock".to_owned(), graph.text.as_bytes())]);
    for snapshot in graph.contents.values() {
        let digest = checksum(snapshot);
        for (path, data) in snapshot {
            consumed.insert(format!("packages/{digest}/{path}"), data.as_slice());
        }
    }
    if consumed.len() != entries.len() {
        return Err(signature_error(
            "signed files do not exactly cover the consumed dependency graph",
        ));
    }
    for entry in entries {
        let data = consumed.get(&entry.path).ok_or_else(|| {
            signature_error("signed files do not exactly cover the consumed dependency graph")
        })?;
        if data.len() != entry.bytes || fingerprint(data) != entry.sha256 {
            return Err(signature_error(format!(
                "downloaded size/SHA256 mismatch for `{}`",
                entry.path
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};

    struct HttpFixture {
        stop: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
    }

    impl HttpFixture {
        fn serve(listener: TcpListener, files: BTreeMap<String, Vec<u8>>) -> Self {
            listener.set_nonblocking(true).unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let worker_stop = Arc::clone(&stop);
            let worker = thread::spawn(move || {
                while !worker_stop.load(Ordering::Relaxed) {
                    let (mut stream, _) = match listener.accept() {
                        Ok(connection) => connection,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(5));
                            continue;
                        }
                        Err(error) => panic!("HTTP fixture accept: {error}"),
                    };
                    stream.set_nonblocking(false).unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(5)))
                        .unwrap();
                    let mut request = Vec::new();
                    while !request.windows(4).any(|bytes| bytes == b"\r\n\r\n") {
                        let mut block = [0; 1024];
                        let count = stream.read(&mut block).unwrap();
                        assert!(count > 0 && request.len() + count <= 16_384);
                        request.extend_from_slice(&block[..count]);
                    }
                    let request = std::str::from_utf8(&request).unwrap();
                    let path = request
                        .split_whitespace()
                        .nth(1)
                        .unwrap()
                        .trim_start_matches('/');
                    let data = files
                        .get(path)
                        .unwrap_or_else(|| panic!("unexpected request {path}"));
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    )
                    .unwrap();
                    stream.write_all(data).unwrap();
                }
            });
            Self {
                stop,
                worker: Some(worker),
            }
        }
    }

    impl Drop for HttpFixture {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            self.worker.take().unwrap().join().unwrap();
        }
    }

    struct Fixture {
        root: PathBuf,
        parent: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let parent = fs::canonicalize(std::env::temp_dir()).unwrap();
            let root = unique(&parent, "qi-signed-snapshot");
            fs::create_dir(&root).unwrap();
            Self { root, parent }
        }

        fn bundle(&self, name: &str, value: i64, manifest: &[u8]) -> Vec<u8> {
            let data = Snapshot::from([
                (
                    "qi.toml".into(),
                    b"[project]\nname=\"math\"\nversion=\"1.0.0\"\n".to_vec(),
                ),
                (
                    "src/lib.qi".into(),
                    format!("module lib\nfun value() -> Int {{\n    return {value}\n}}\n")
                        .into_bytes(),
                ),
            ]);
            let digest = checksum(&data);
            let bundle = self.root.join(name);
            for (path, bytes) in data {
                let path = bundle.join("packages").join(&digest).join(path);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, bytes).unwrap();
            }
            let lock = serde_json::to_vec_pretty(&json!({
                "schema": 1, "manifest_sha256": fingerprint(manifest),
                "packages": {"math": {"name": "math", "version": "1.0.0",
                    "catalog": true, "sha256": digest}}
            }))
            .unwrap();
            fs::write(bundle.join("qi.lock"), &lock).unwrap();
            lock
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

    #[test]
    fn signed_offline_install_consumes_verified_snapshot_after_bundle_replacement() {
        let fixture = Fixture::new();
        let manifest = b"[project]\nname=\"consumer\"\n[dependencies]\nmath={registry=\"catalog\",version=\"^1\"}\n";
        fs::write(fixture.root.join("qi.toml"), manifest).unwrap();
        let old_lock = fixture.bundle("bundle", 42, manifest);
        let unsigned_lock = fixture.bundle("replacement", 99, manifest);
        let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let pair = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
        let private = fixture.root.join("private.pk8");
        let public = fixture.root.join("trusted.pub");
        fs::write(&private, pkcs8.as_ref()).unwrap();
        fs::write(&public, pair.public_key().as_ref()).unwrap();
        let bundle = fixture.root.join("bundle");
        sign_bundle(&bundle, &private).unwrap_or_else(|error| panic!("{}", error.render()));
        let prepared = prepare_signed_offline(&fixture.root, &bundle, &public)
            .unwrap_or_else(|error| panic!("{}", error.render()));

        // Controlled interleaving at the same boundary used by the real CLI.
        // The replacement is valid for this root but has no trusted signature.
        fs::rename(&bundle, fixture.root.join("old-bundle")).unwrap();
        fs::rename(fixture.root.join("replacement"), &bundle).unwrap();
        assert!(validate_lock(manifest, &unsigned_lock, &bundle.join("packages")).is_ok());
        assert!(!bundle.join(SIGNATURE_FILE).exists());
        install_prepared(&fixture.root, prepared)
            .unwrap_or_else(|error| panic!("{}", error.render()));
        assert_eq!(fs::read(fixture.root.join("qi.lock")).unwrap(), old_lock);
        assert_ne!(old_lock, unsigned_lock);
        let installed = load_lock(&fixture.root)
            .unwrap_or_else(|error| panic!("{}", error.render()))
            .unwrap();
        let source = &installed.contents["math"]["src/lib.qi"];
        assert!(std::str::from_utf8(source).unwrap().contains("return 42"));
        assert!(!std::str::from_utf8(source).unwrap().contains("return 99"));
    }

    fn online_install_retains_authenticated_snapshot(root_trust: bool) {
        let fixture = Fixture::new();
        let manifest = b"[project]\nname=\"consumer\"\n[dependencies]\nmath={registry=\"catalog\",version=\"^1\"}\n";
        fs::write(fixture.root.join("qi.toml"), manifest).unwrap();
        let signed_lock = fixture.bundle("bundle", 42, manifest);
        let unsigned_lock = fixture.bundle("replacement", 99, manifest);
        let bundle = fixture.root.join("bundle");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (private, public) = if root_trust {
            let publisher = fixture.root.join("publisher");
            keyring::dispatch(&[
                "init".into(),
                "--dir".into(),
                publisher.to_string_lossy().into_owned(),
                "--source".into(),
                url.clone(),
            ])
            .unwrap_or_else(|error| panic!("{}", error.render()));
            keyring::dispatch(&[
                "export".into(),
                "--dir".into(),
                publisher.to_string_lossy().into_owned(),
                "--out".into(),
                bundle
                    .join(keyring::KEYRING_FILE)
                    .to_string_lossy()
                    .into_owned(),
            ])
            .unwrap_or_else(|error| panic!("{}", error.render()));
            let metadata: Value =
                serde_json::from_slice(&fs::read(bundle.join(keyring::KEYRING_FILE)).unwrap())
                    .unwrap();
            let active = decode_hex(metadata["active_key"].as_str().unwrap(), 32)
                .unwrap_or_else(|error| panic!("{}", error.render()));
            (
                publisher.join(format!("signer-{}.pk8", fingerprint(&active))),
                publisher.join("root.pub"),
            )
        } else {
            let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
            let pair = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap();
            let private = fixture.root.join("private.pk8");
            let public = fixture.root.join("trusted.pub");
            fs::write(&private, pkcs8.as_ref()).unwrap();
            fs::write(&public, pair.public_key().as_ref()).unwrap();
            (private, public)
        };
        sign_bundle(&bundle, &private).unwrap_or_else(|error| panic!("{}", error.render()));
        let metadata = fs::read(bundle.join(SIGNATURE_FILE)).unwrap();
        let signing_key =
            signature::Ed25519KeyPair::from_pkcs8(&fs::read(&private).unwrap()).unwrap();
        let entries = parse_manifest(&metadata, signing_key.public_key().as_ref())
            .unwrap_or_else(|error| panic!("{}", error.render()));
        let mut files: BTreeMap<String, Vec<u8>> = entries
            .into_iter()
            .map(|entry| {
                let data = fs::read(bundle.join(&entry.path)).unwrap();
                (entry.path, data)
            })
            .collect();
        files.insert(SIGNATURE_FILE.into(), metadata);
        if root_trust {
            files.insert(
                keyring::KEYRING_FILE.into(),
                fs::read(bundle.join(keyring::KEYRING_FILE)).unwrap(),
            );
        }
        let _server = HttpFixture::serve(listener, files);
        let deadline = Instant::now() + DOWNLOAD_DEADLINE;
        let authentication =
            Authentication::online(&fixture.root, &url, &public, false, root_trust, deadline)
                .unwrap_or_else(|error| panic!("{}", error.render()));
        let downloaded = download(&authentication, &fixture.root, manifest, deadline)
            .unwrap_or_else(|error| panic!("{}", error.render()));
        let stage = downloaded.stage.clone();

        // Replace all downloaded lock/package bytes after the real online
        // authentication boundary, keeping a valid but unsigned alternative.
        fs::rename(&stage, fixture.root.join("old-download")).unwrap();
        fs::rename(fixture.root.join("replacement"), &stage).unwrap();
        assert!(validate_lock(manifest, &unsigned_lock, &stage.join("packages")).is_ok());
        assert!(!stage.join(SIGNATURE_FILE).exists());
        if root_trust {
            let competing = keyring::Session::offline(&fixture.root, &url, &public, &bundle);
            assert!(competing.err().unwrap().render().contains("busy"));
        }
        install_downloaded(&fixture.root, downloaded)
            .unwrap_or_else(|error| panic!("{}", error.render()));
        assert!(!stage.exists());
        assert_eq!(fs::read(fixture.root.join("qi.lock")).unwrap(), signed_lock);
        assert_ne!(signed_lock, unsigned_lock);
        let installed = load_lock(&fixture.root)
            .unwrap_or_else(|error| panic!("{}", error.render()))
            .unwrap();
        let source = std::str::from_utf8(&installed.contents["math"]["src/lib.qi"]).unwrap();
        assert!(source.contains("return 42"));
        assert!(!source.contains("return 99"));
        if root_trust {
            let competing = keyring::Session::offline(&fixture.root, &url, &public, &bundle);
            assert!(competing.err().unwrap().render().contains("busy"));
        }
        drop(authentication);
        if root_trust {
            keyring::Session::offline(&fixture.root, &url, &public, &bundle)
                .unwrap_or_else(|error| panic!("{}", error.render()));
        }
    }

    #[test]
    fn signed_online_install_consumes_verified_snapshot_after_download_replacement() {
        online_install_retains_authenticated_snapshot(false);
    }

    #[test]
    fn root_trusted_online_install_consumes_verified_snapshot_and_holds_session() {
        online_install_retains_authenticated_snapshot(true);
    }
}

fn base_url(url: &str, allow_http: bool) -> Result<String, CliError> {
    if url.len() > 8192 {
        return Err(signature_error("URL exceeds 8192 bytes"));
    }
    let uri: ureq::http::Uri = url
        .parse()
        .map_err(|_| signature_error("invalid HTTP(S) base URL"))?;
    let scheme = uri.scheme_str().unwrap_or_default();
    let authority = uri
        .authority()
        .ok_or_else(|| signature_error("URL needs a host"))?;
    let host = uri.host().unwrap_or_default().trim_matches(['[', ']']);
    let loopback = host.eq_ignore_ascii_case("localhost")
        || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if !matches!(scheme, "https" | "http")
        || authority.as_str().contains('@')
        || uri.query().is_some()
        || url.contains('#')
        || host.is_empty()
    {
        return Err(signature_error(
            "URL must be HTTP(S) without credentials, query or fragment",
        ));
    }
    if scheme == "http" && !loopback && !allow_http {
        return Err(signature_error(
            "HTTP requires explicit --allow-http (except loopback); use HTTPS",
        ));
    }
    Ok(url.trim_end_matches('/').to_owned())
}

fn encoded_path(path: &str) -> String {
    let mut encoded = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn get(base: &str, path: &str, limit: usize, deadline: Instant) -> Result<Vec<u8>, CliError> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        return Err(signature_error("download deadline exceeded"));
    }
    let config = ureq::Agent::config_builder()
        .proxy(None)
        .http_status_as_error(false)
        .max_redirects(0)
        .max_response_header_size(16 * 1024)
        .timeout_global(Some(remaining.min(Duration::from_secs(30))))
        .timeout_connect(Some(remaining.min(Duration::from_secs(5))))
        .timeout_per_read(Some(remaining.min(Duration::from_secs(5))))
        .build();
    let agent = ureq::Agent::new_with_config(config);
    let mut response = agent
        .get(format!("{base}/{}", encoded_path(path)))
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|error| signature_error(format!("HTTP download failed: {error}")))?;
    if response.status().as_u16() != 200 {
        return Err(signature_error(format!(
            "HTTP status {} for `{path}`",
            response.status()
        )));
    }
    if response
        .headers()
        .get("content-encoding")
        .is_some_and(|value| value.as_bytes() != b"identity")
    {
        return Err(signature_error("HTTP content encoding must be identity"));
    }
    let announced = match response.headers().get("content-length") {
        Some(value) => Some(
            value
                .to_str()
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| signature_error("invalid HTTP content length"))?,
        ),
        None => None,
    };
    if announced.is_some_and(|size| size > limit as u64) {
        return Err(signature_error("HTTP body exceeds signed byte limit"));
    }
    let mut data = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| signature_error(format!("HTTP download interrupted: {error}")))?;
    if data.len() > limit || announced.is_some_and(|size| size != data.len() as u64) {
        return Err(signature_error(
            "HTTP body size differs or exceeds signed byte limit",
        ));
    }
    if Instant::now() > deadline {
        return Err(signature_error("download deadline exceeded"));
    }
    Ok(data)
}

fn cleanup(stage: &Path, parent: &Path) {
    // Only this call's newly created direct child is eligible for deletion.
    if fs::canonicalize(stage).is_ok_and(|path| path.parent() == Some(parent)) {
        let _ = fs::remove_dir_all(stage);
    }
}

struct DownloadedBundle {
    stage: PathBuf,
    prepared: OfflineInstall,
}

fn download(
    authentication: &Authentication,
    parent: &Path,
    original: &[u8],
    deadline: Instant,
) -> Result<DownloadedBundle, CliError> {
    let base = &authentication.base;
    let metadata = get(base, SIGNATURE_FILE, MAX_METADATA, deadline)?;
    // An untrusted server cannot choose files until its manifest authenticates.
    let entries = parse_manifest(&metadata, &authentication.public)?;
    let stage = unique(parent, ".qi-download");
    fs::create_dir(&stage).map_err(|error| io_error(&stage, error))?;
    let result: Result<OfflineInstall, CliError> = (|| {
        for entry in &entries {
            let data = get(base, &entry.path, entry.bytes, deadline)?;
            if data.len() != entry.bytes || fingerprint(&data) != entry.sha256 {
                return Err(signature_error(format!(
                    "downloaded size/SHA256 mismatch for `{}`",
                    entry.path
                )));
            }
            let path = stage.join(&entry.path);
            fs::create_dir_all(path.parent().unwrap()).map_err(|error| io_error(&path, error))?;
            fs::write(&path, data).map_err(|error| io_error(&path, error))?;
        }
        let lock = bytes(&stage.join("qi.lock"), MAX_TEXT)?;
        let graph = validate_lock(original, &lock, &stage.join("packages"))?;
        // Bind the actual installation snapshot to the authenticated metadata
        // retained from the response. Neither metadata nor package files are
        // read from this mutable directory again when installing.
        verify_graph_data(&metadata, &authentication.public, &graph)?;
        fs::write(stage.join(SIGNATURE_FILE), &metadata)
            .map_err(|error| io_error(&stage, error))?;
        if let Some(session) = &authentication.session {
            fs::write(stage.join(keyring::KEYRING_FILE), &session.metadata)
                .map_err(|error| io_error(&stage, error))?;
        }
        Ok(OfflineInstall {
            original_manifest: original.to_vec(),
            graph,
        })
    })();
    match result {
        Ok(prepared) => Ok(DownloadedBundle { stage, prepared }),
        Err(error) => {
            cleanup(&stage, parent);
            Err(error)
        }
    }
}

struct Authentication {
    base: String,
    public: Vec<u8>,
    session: Option<keyring::Session>,
}

impl Authentication {
    fn online(
        root: &Path,
        url: &str,
        public: &Path,
        allow_http: bool,
        root_trust: bool,
        deadline: Instant,
    ) -> Result<Self, CliError> {
        if root_trust {
            let session = keyring::Session::online(root, url, public, allow_http, deadline)?;
            Ok(Self {
                base: session.source.clone(),
                public: session.active_key()?.to_vec(),
                session: Some(session),
            })
        } else {
            Ok(Self {
                base: base_url(url, allow_http)?,
                public: key_bytes(public)?,
                session: None,
            })
        }
    }
}

pub(super) fn fetch(
    url: &str,
    public: &Path,
    destination: &Path,
    allow_http: bool,
    root_trust: bool,
) -> Result<String, CliError> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(signature_error("fetch destination already exists"));
    }
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    let original = bytes(&root.join("qi.toml"), MAX_TEXT)?;
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| io_error(parent, error))?;
    let parent = fs::canonicalize(parent).map_err(|error| io_error(parent, error))?;
    let deadline = Instant::now() + DOWNLOAD_DEADLINE;
    let authentication =
        Authentication::online(&root, url, public, allow_http, root_trust, deadline)?;
    let DownloadedBundle { stage, .. } = download(&authentication, &parent, &original, deadline)?;
    let result: Result<(), CliError> = (|| {
        if bytes(&root.join("qi.toml"), MAX_TEXT)? != original {
            return Err(signature_error("root manifest changed during download"));
        }
        if fs::symlink_metadata(destination).is_ok() {
            return Err(signature_error("fetch destination already exists"));
        }
        fs::rename(&stage, destination).map_err(|error| io_error(destination, error))
    })();
    cleanup(&stage, &parent);
    result?;
    Ok(format!(
        "Downloaded and verified signed dependency bundle `{}`",
        destination.display()
    ))
}

pub(super) fn install(
    url: &str,
    public: &Path,
    allow_http: bool,
    root_trust: bool,
) -> Result<String, CliError> {
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    let original = bytes(&root.join("qi.toml"), MAX_TEXT)?;
    // Downloads stage beside the project, before any formal cache/lock writes.
    let deadline = Instant::now() + DOWNLOAD_DEADLINE;
    let authentication =
        Authentication::online(&root, url, public, allow_http, root_trust, deadline)?;
    let downloaded = download(&authentication, &root, &original, deadline)?;
    let result = install_downloaded(&root, downloaded);
    // Keep the per-source Session lock through cache/lock publication and
    // cleanup, so another operation cannot supersede its trust decision.
    drop(authentication);
    result
}

fn install_downloaded(root: &Path, downloaded: DownloadedBundle) -> Result<String, CliError> {
    let DownloadedBundle { stage, prepared } = downloaded;
    let result = (|| {
        if bytes(&root.join("qi.toml"), MAX_TEXT)? != prepared.original_manifest {
            return Err(signature_error("root manifest changed during download"));
        }
        install_prepared(root, prepared)
    })();
    cleanup(&stage, root);
    result.map(|_| "Downloaded, verified and installed signed dependencies".into())
}

pub(super) fn install_root_offline(
    bundle: &Path,
    public: &Path,
    source: &str,
) -> Result<String, CliError> {
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    let session = keyring::Session::offline(&root, source, public, bundle)?;
    let prepared = prepare_offline(&root, bundle)?;
    let metadata = bytes(&bundle.join(SIGNATURE_FILE), MAX_METADATA)?;
    verify_graph_data(&metadata, session.active_key()?, &prepared.graph)?;
    install_prepared(&root, prepared)
}
