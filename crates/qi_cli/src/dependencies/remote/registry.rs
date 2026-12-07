//! Signed HTTP package registry publishing and lightweight local/self-hosted
//! HTTP/1.1 serving (`qi deps publish` & `qi deps serve`).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use super::*;

const MAX_HTTP_HEADER_BYTES: usize = 16 * 1024;
const MAX_SERVED_FILE_BYTES: u64 = 64 * 1024 * 1024;

fn registry_error(message: impl Into<String>) -> CliError {
    problem(format!("registry: {}", message.into()))
}

fn valid_channel(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        && !matches!(name, "." | "..")
}

/// Publishes the locked current project as a signed bundle into a registry
/// directory using the publisher's root-authorized key lifecycle, and updates
/// the registry's `index.json` catalog.
pub(crate) fn publish(
    publisher_dir: &Path,
    registry_dir: &Path,
    channel: &str,
) -> Result<String, CliError> {
    if !valid_channel(channel) {
        return Err(registry_error(format!(
            "invalid channel `{channel}`; use ASCII alphanumerics, `-`, `_` or `.`"
        )));
    }
    fs::create_dir_all(registry_dir).map_err(|e| io_error(registry_dir, e))?;
    let registry_dir = fs::canonicalize(registry_dir).map_err(|e| io_error(registry_dir, e))?;

    let project = fs::canonicalize(".").map_err(|e| io_error(Path::new("."), e))?;
    let manifest_bytes = bytes(&project.join("qi.toml"), MAX_TEXT)?;
    let manifest = table(&manifest_bytes)?;
    let pkg = manifest
        .get("project")
        .or_else(|| manifest.get("package"))
        .and_then(|v| v.as_table())
        .ok_or_else(|| registry_error("missing [project] table in qi.toml"))?;
    let pkg_name = pkg
        .get("name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| registry_error("missing project.name in qi.toml"))?;
    let pkg_version = pkg
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("0.1.0");

    let target = registry_dir.join(channel);
    let stage = unique(&registry_dir, ".qi-publish-stage");
    let bundle_result = keyring::bundle(publisher_dir, &stage);
    if let Err(err) = bundle_result {
        cleanup(&stage, &registry_dir);
        return Err(err);
    }

    let sig_bytes = bytes(&stage.join(SIGNATURE_FILE), MAX_METADATA)?;
    let sig_sha = fingerprint(&sig_bytes);
    let keys_bytes = bytes(&stage.join(keyring::KEYRING_FILE), MAX_METADATA)?;
    let keys_sha = fingerprint(&keys_bytes);

    // Replace existing channel directory atomically via backup swap.
    let backup = unique(&registry_dir, ".qi-publish-old");
    let had_old = fs::symlink_metadata(&target).is_ok();
    if had_old {
        if let Err(err) = fs::rename(&target, &backup) {
            cleanup(&stage, &registry_dir);
            return Err(io_error(&target, err));
        }
    }
    if let Err(err) = fs::rename(&stage, &target) {
        if had_old {
            let _ = fs::rename(&backup, &target);
        }
        cleanup(&stage, &registry_dir);
        return Err(io_error(&target, err));
    }
    if had_old {
        cleanup(&backup, &registry_dir);
    }

    // Mirror latest root-signed keys.json at registry root and update index.json.
    fs::write(registry_dir.join(keyring::KEYRING_FILE), &keys_bytes)
        .map_err(|e| io_error(&registry_dir, e))?;

    let index_path = registry_dir.join("index.json");
    let mut channels: BTreeMap<String, Value> = if index_path.is_file() {
        let existing = bytes(&index_path, MAX_METADATA)?;
        let parsed: Value = serde_json::from_slice(&existing)
            .map_err(|_| registry_error("existing index.json is corrupt"))?;
        parsed["channels"]
            .as_object()
            .map(|obj| obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };

    let published_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    channels.insert(
        channel.to_owned(),
        json!({
            "package": pkg_name,
            "version": pkg_version,
            "published_at": published_at,
            "bundle_signature_sha256": sig_sha,
            "keys_sha256": keys_sha,
        }),
    );
    let index_data = serde_json::to_vec_pretty(&json!({
        "schema": 1,
        "updated_at": published_at,
        "channels": channels,
    }))
    .map_err(|e| registry_error(e.to_string()))?;

    let tmp_index = unique(&registry_dir, ".qi-index");
    fs::write(&tmp_index, &index_data).map_err(|e| io_error(&tmp_index, e))?;
    let rename_res = fs::rename(&tmp_index, &index_path).map_err(|e| io_error(&index_path, e));
    let _ = fs::remove_file(&tmp_index);
    rename_res?;

    Ok(format!(
        "Published `{pkg_name}` {pkg_version} to channel `{channel}` in `{}` (signature sha256: {sig_sha})",
        registry_dir.display()
    ))
}

/// Validates and maps an HTTP request target to a safe path inside `root`.
fn resolve_served_path(root: &Path, raw_target: &str) -> Result<PathBuf, u16> {
    let path_only = raw_target.split('?').next().unwrap_or(raw_target);
    if !path_only.starts_with('/') || path_only.contains('\\') || path_only.contains('\0') {
        return Err(400);
    }
    let trimmed = path_only.trim_start_matches('/');
    if trimmed.is_empty() {
        return Ok(root.join("index.json"));
    }
    let mut candidate = root.to_path_buf();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(403);
        }
        if segment.contains('%') || segment.chars().any(|c| c.is_control()) {
            return Err(400);
        }
        candidate.push(segment);
        match fs::symlink_metadata(&candidate) {
            Ok(meta) if meta.file_type().is_symlink() => return Err(403),
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Err(404),
            Err(_) => return Err(403),
        }
    }
    let meta = fs::symlink_metadata(&candidate).map_err(|_| 404_u16)?;
    if !meta.is_file() {
        return Err(403);
    }
    if meta.len() > MAX_SERVED_FILE_BYTES {
        return Err(413);
    }
    Ok(candidate)
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("json") => "application/json; charset=utf-8",
        Some("toml") | Some("lock") | Some("qi") | Some("txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn write_http_response(
    stream: &mut std::net::TcpStream,
    status: u16,
    reason: &str,
    ctype: &str,
    body: &[u8],
    head_only: bool,
) {
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {ctype}\r\n\
         Content-Length: {}\r\n\
         X-Content-Type-Options: nosniff\r\n\
         Cache-Control: no-store\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    if !head_only {
        let _ = stream.write_all(body);
    }
    let _ = stream.flush();
}

fn handle_connection(root: &Path, mut stream: std::net::TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut reader = BufReader::new(stream.try_clone().unwrap_or_else(|_| unreachable!()));
    let mut request_line = String::new();
    let Ok(read) = reader
        .by_ref()
        .take(MAX_HTTP_HEADER_BYTES as u64)
        .read_line(&mut request_line)
    else {
        write_http_response(&mut stream, 400, "Bad Request", "text/plain", b"bad request", false);
        return;
    };
    if read == 0 {
        return;
    }
    // Drain remaining headers up to limit.
    let mut header_bytes = read;
    loop {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => break,
            Ok(n) => {
                header_bytes += n;
                if header_bytes > MAX_HTTP_HEADER_BYTES {
                    write_http_response(
                        &mut stream,
                        431,
                        "Request Header Fields Too Large",
                        "text/plain",
                        b"headers too large",
                        false,
                    );
                    return;
                }
                if line == "\r\n" || line == "\n" {
                    break;
                }
            }
            Err(_) => return,
        }
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    let head_only = match method {
        "GET" => false,
        "HEAD" => true,
        _ => {
            write_http_response(
                &mut stream,
                405,
                "Method Not Allowed",
                "text/plain",
                b"only GET and HEAD are supported",
                false,
            );
            return;
        }
    };
    match resolve_served_path(root, target) {
        Ok(file_path) => match fs::read(&file_path) {
            Ok(data) => write_http_response(
                &mut stream,
                200,
                "OK",
                content_type(&file_path),
                &data,
                head_only,
            ),
            Err(_) => write_http_response(
                &mut stream,
                500,
                "Internal Server Error",
                "text/plain",
                b"read failed",
                head_only,
            ),
        },
        Err(400) => write_http_response(&mut stream, 400, "Bad Request", "text/plain", b"bad path", head_only),
        Err(403) => write_http_response(&mut stream, 403, "Forbidden", "text/plain", b"forbidden", head_only),
        Err(413) => write_http_response(&mut stream, 413, "Payload Too Large", "text/plain", b"too large", head_only),
        Err(_) => write_http_response(&mut stream, 404, "Not Found", "text/plain", b"not found", head_only),
    }
}

/// Runs a lightweight HTTP/1.1 package registry server backed by `root`.
/// When `max_requests` is `Some(n)`, stops cleanly after serving `n` requests.
pub(crate) fn serve(
    root: &Path,
    bind: &str,
    max_requests: Option<usize>,
) -> Result<String, CliError> {
    let root = fs::canonicalize(root).map_err(|e| io_error(root, e))?;
    if !root.is_dir() {
        return Err(registry_error("registry root must be a directory"));
    }
    let listener = TcpListener::bind(bind)
        .map_err(|e| registry_error(format!("failed to bind `{bind}`: {e}")))?;
    let local_addr = listener
        .local_addr()
        .map_err(|e| registry_error(e.to_string()))?;
    eprintln!(
        "Qi signed package registry listening on http://{local_addr} serving {}",
        root.display()
    );
    let mut served = 0usize;
    for incoming in listener.incoming() {
        match incoming {
            Ok(stream) => {
                handle_connection(&root, stream);
                served += 1;
                if max_requests.is_some_and(|limit| served >= limit) {
                    break;
                }
            }
            Err(err) => {
                return Err(registry_error(format!("accept failed: {err}")));
            }
        }
    }
    Ok(format!(
        "Served {served} registry requests on http://{local_addr}"
    ))
}
