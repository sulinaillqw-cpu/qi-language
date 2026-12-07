//! Root-authorized signing keys and source-scoped rollback protection.

use super::*;

pub(crate) const KEYRING_FILE: &str = "keys.json";
const KEYRING_DOMAIN: &[u8] = b"Qi package signing keyring\0v1\0Ed25519\0";
const MAX_KEYRING: usize = 512 * 1024;
const MAX_REVOKED: usize = 4096;
const MAX_VALIDITY: u64 = 30 * 24 * 60 * 60;
const DEFAULT_AGE: u64 = 7 * 24 * 60 * 60;

#[derive(Clone)]
struct Catalog {
    source: String,
    version: u64,
    issued: u64,
    expires: u64,
    active: Option<Vec<u8>>,
    revoked: BTreeSet<String>,
}

fn error(message: impl Into<String>) -> CliError {
    signature_error(format!("key lifecycle: {}", message.into()))
}

fn now() -> Result<u64, CliError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| error("system clock precedes Unix epoch"))
}

fn source_url(url: &str, allow_http: bool) -> Result<String, CliError> {
    let base = base_url(url, allow_http)?;
    let uri: ureq::http::Uri = base.parse().map_err(|_| error("invalid source URL"))?;
    let scheme = uri.scheme_str().unwrap();
    let host = uri.host().unwrap().to_ascii_lowercase();
    let port = uri.port_u16();
    if uri.port().is_some() && port.is_none() {
        return Err(error("invalid source port"));
    }
    let authority = match port {
        Some(80) if scheme == "http" => host,
        Some(443) if scheme == "https" => host,
        Some(port) => format!("{host}:{port}"),
        None => host,
    };
    let mut path = String::new();
    let raw = uri.path().as_bytes();
    let mut index = 0;
    while index < raw.len() {
        let byte = raw[index];
        if byte == b'%' {
            let encoded = raw
                .get(index + 1..index + 3)
                .ok_or_else(|| error("invalid source URL escape"))?;
            let text =
                std::str::from_utf8(encoded).map_err(|_| error("invalid source URL escape"))?;
            let decoded =
                u8::from_str_radix(text, 16).map_err(|_| error("invalid source URL escape"))?;
            if matches!(decoded, b'/' | b'\\') || decoded.is_ascii_control() {
                return Err(error("source URL contains an encoded path separator"));
            }
            if decoded.is_ascii_alphanumeric() || b"-._~".contains(&decoded) {
                path.push(decoded as char);
            } else {
                path.push_str(&format!("%{decoded:02X}"));
            }
            index += 3;
        } else {
            if byte == b'\\' || byte.is_ascii_control() || !byte.is_ascii() {
                return Err(error("invalid source URL path"));
            }
            path.push(byte as char);
            index += 1;
        }
    }
    if path.split('/').any(|part| matches!(part, "." | "..")) || path.contains("//") {
        return Err(error("source URL must have an unambiguous directory path"));
    }
    Ok(format!(
        "{scheme}://{authority}{}",
        path.trim_end_matches('/')
    ))
}

impl Catalog {
    fn canonical(&self) -> Vec<u8> {
        let mut data = KEYRING_DOMAIN.to_vec();
        data.extend_from_slice(&(self.source.len() as u32).to_le_bytes());
        data.extend_from_slice(self.source.as_bytes());
        for value in [self.version, self.issued, self.expires] {
            data.extend_from_slice(&value.to_le_bytes());
        }
        data.push(u8::from(self.active.is_some()));
        if let Some(key) = &self.active {
            data.extend_from_slice(key);
        }
        data.extend_from_slice(&(self.revoked.len() as u32).to_le_bytes());
        for id in &self.revoked {
            data.extend_from_slice(id.as_bytes());
        }
        data
    }

    fn signed(&self, root: &signature::Ed25519KeyPair) -> Result<Vec<u8>, CliError> {
        serde_json::to_vec_pretty(
            &json!({"schema":1,"algorithm":"Ed25519","source":self.source,
            "version":self.version,"issued":self.issued,"expires":self.expires,
            "active_key":self.active.as_ref().map(|key| hex(key)),"revoked":self.revoked,
            "signature":hex(root.sign(&self.canonical()).as_ref())}),
        )
        .map_err(|failure| error(failure.to_string()))
    }

    fn timely(&self, time: u64) -> Result<(), CliError> {
        if self.issued > time || self.expires <= time {
            return Err(error("key directory is not yet valid or has expired"));
        }
        Ok(())
    }

    fn active_key(&self) -> Result<&[u8], CliError> {
        self.active
            .as_deref()
            .ok_or_else(|| error("all signing keys are revoked"))
    }
}

fn parse(data: &[u8], root: &[u8], source: Option<&str>) -> Result<Catalog, CliError> {
    if data.len() > MAX_KEYRING || root.len() != 32 {
        return Err(error("invalid root public key or oversized key directory"));
    }
    let value: Value =
        serde_json::from_slice(data).map_err(|_| error("invalid key directory JSON"))?;
    if value.as_object().map(|object| object.len()) != Some(9)
        || value["schema"] != 1
        || value["algorithm"] != "Ed25519"
        || value.get("active_key").is_none()
    {
        return Err(error("unsupported key directory schema"));
    }
    let source_value = value["source"]
        .as_str()
        .ok_or_else(|| error("invalid source binding"))?;
    if source_url(source_value, true)? != source_value
        || source.is_some_and(|expected| expected != source_value)
    {
        return Err(error(
            "key directory source does not match requested source",
        ));
    }
    let number = |name: &str| {
        value[name]
            .as_u64()
            .ok_or_else(|| error(format!("invalid {name}")))
    };
    let version = number("version")?;
    let issued = number("issued")?;
    let expires = number("expires")?;
    if version == 0 || expires <= issued || expires - issued > MAX_VALIDITY {
        return Err(error("invalid version or key directory validity interval"));
    }
    let active = match &value["active_key"] {
        Value::Null => None,
        Value::String(key) => Some(decode_hex(key, 32)?),
        _ => return Err(error("invalid active signing key")),
    };
    let ids = value["revoked"]
        .as_array()
        .filter(|ids| ids.len() <= MAX_REVOKED)
        .ok_or_else(|| error("invalid revoked key count"))?;
    let mut revoked = BTreeSet::new();
    let mut previous = "";
    for id in ids {
        let id = id
            .as_str()
            .filter(|id| hash_valid(id) && *id > previous)
            .ok_or_else(|| error("revoked key IDs must be sorted unique SHA256 values"))?;
        revoked.insert(id.to_owned());
        previous = id;
    }
    if active
        .as_ref()
        .is_some_and(|key| revoked.contains(&fingerprint(key)))
    {
        return Err(error("active signing key is revoked"));
    }
    let catalog = Catalog {
        source: source_value.to_owned(),
        version,
        issued,
        expires,
        active,
        revoked,
    };
    let sig = value["signature"]
        .as_str()
        .ok_or_else(|| error("missing root signature"))?;
    signature::UnparsedPublicKey::new(&signature::ED25519, root)
        .verify(&catalog.canonical(), &decode_hex(sig, 64)?)
        .map_err(|_| error("key directory root signature verification failed"))?;
    Ok(catalog)
}

fn private_key(path: &Path) -> Result<signature::Ed25519KeyPair, CliError> {
    signature::Ed25519KeyPair::from_pkcs8(&key_bytes(path)?)
        .map_err(|_| error("private key must be Ed25519 PKCS8 v2 DER"))
}

fn write_new(path: &Path, data: &[u8], private: bool) -> Result<(), CliError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(if private { 0o600 } else { 0o644 });
    }
    let _ = private;
    let mut file = options
        .open(path)
        .map_err(|failure| io_error(path, failure))?;
    let result = file.write_all(data).and_then(|_| file.sync_all());
    drop(file);
    if let Err(failure) = result {
        let _ = fs::remove_file(path);
        return Err(io_error(path, failure));
    }
    Ok(())
}

fn replace(path: &Path, data: &[u8]) -> Result<(), CliError> {
    let temporary = unique(path.parent().unwrap(), ".qi-trust");
    write_new(&temporary, data, true)?;
    let result = fs::rename(&temporary, path).map_err(|failure| io_error(path, failure));
    let _ = fs::remove_file(&temporary);
    result
}

fn guard(directory: &Path) -> Result<fs::File, CliError> {
    let path = directory.join("operation.lock");
    if fs::symlink_metadata(&path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
        return Err(error("operation lock must not be a symlink"));
    }
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|failure| io_error(&path, failure))?;
    file.try_lock().map_err(|failure| {
        error(format!(
            "key lifecycle operation is busy or cannot be locked: {failure}"
        ))
    })?;
    Ok(file)
}

pub(crate) struct Session {
    pub(crate) source: String,
    pub(crate) metadata: Vec<u8>,
    catalog: Catalog,
    _guard: fs::File,
}

impl Session {
    pub(crate) fn online(
        project: &Path,
        url: &str,
        public: &Path,
        allow_http: bool,
        deadline: Instant,
    ) -> Result<Self, CliError> {
        let source = source_url(url, allow_http)?;
        let metadata = get(&source, KEYRING_FILE, MAX_KEYRING, deadline)?;
        Self::accept(project, source, public, metadata)
    }

    pub(crate) fn offline(
        project: &Path,
        url: &str,
        public: &Path,
        bundle: &Path,
    ) -> Result<Self, CliError> {
        Self::accept(
            project,
            source_url(url, true)?,
            public,
            bytes(&bundle.join(KEYRING_FILE), MAX_KEYRING)?,
        )
    }

    fn accept(
        project: &Path,
        source: String,
        public: &Path,
        metadata: Vec<u8>,
    ) -> Result<Self, CliError> {
        let time = now()?;
        let root_key = key_bytes(public)?;
        let catalog = parse(&metadata, &root_key, Some(&source))?;
        catalog.timely(time)?;
        let parent = project.join(".qi/trust");
        if project.join(".qi").exists()
            && !fs::canonicalize(project.join(".qi"))
                .map_err(|failure| io_error(&parent, failure))?
                .starts_with(project)
        {
            return Err(error("trust state leaves project root"));
        }
        fs::create_dir_all(&parent).map_err(|failure| io_error(&parent, failure))?;
        let parent = fs::canonicalize(&parent).map_err(|failure| io_error(&parent, failure))?;
        if !parent.starts_with(project) {
            return Err(error("trust state leaves project root"));
        }
        let directory = parent.join(fingerprint(source.as_bytes()));
        fs::create_dir_all(&directory).map_err(|failure| io_error(&directory, failure))?;
        let directory =
            fs::canonicalize(&directory).map_err(|failure| io_error(&directory, failure))?;
        if directory.parent() != Some(parent.as_path()) {
            return Err(error("trust source directory leaves state parent"));
        }
        let guard = guard(&directory)?;
        let state_path = directory.join("state.json");
        if fs::symlink_metadata(&state_path)
            .is_ok_and(|metadata| !metadata.is_file() || metadata.file_type().is_symlink())
        {
            return Err(error("local trust state must be a regular file"));
        }
        match bytes(&state_path, MAX_KEYRING + 4096) {
            Ok(state) => {
                let state: Value = serde_json::from_slice(&state)
                    .map_err(|_| error("invalid local trust state"))?;
                if state["schema"] != 1
                    || state["root_id"] != fingerprint(&root_key)
                    || state.as_object().map(|object| object.len()) != Some(4)
                {
                    return Err(error("local trust state root binding is invalid"));
                }
                let checked = state["last_checked"]
                    .as_u64()
                    .ok_or_else(|| error("invalid trust state time"))?;
                if time < checked {
                    return Err(error("system clock moved behind last trusted update"));
                }
                let previous = parse(
                    &serde_json::to_vec(&state["catalog"])
                        .map_err(|failure| error(failure.to_string()))?,
                    &root_key,
                    Some(&source),
                )?;
                validate_successor(&previous, &catalog)?;
            }
            Err(_)
                if !state_path
                    .try_exists()
                    .map_err(|failure| io_error(&state_path, failure))? => {}
            Err(failure) => return Err(failure),
        }
        let value: Value =
            serde_json::from_slice(&metadata).map_err(|_| error("invalid key directory"))?;
        let state = serde_json::to_vec_pretty(&json!({"schema":1,"root_id":fingerprint(&root_key),
            "last_checked":time,"catalog":value}))
        .map_err(|failure| error(failure.to_string()))?;
        // Persist verified revocations before any bundle work. A later package
        // failure must never make a previously observed revoked key trusted again.
        replace(&state_path, &state)?;
        Ok(Self {
            source,
            metadata,
            catalog,
            _guard: guard,
        })
    }

    pub(crate) fn active_key(&self) -> Result<&[u8], CliError> {
        self.catalog.active_key()
    }
}

fn validate_successor(previous: &Catalog, incoming: &Catalog) -> Result<(), CliError> {
    if incoming.version < previous.version {
        return Err(error("key directory version rollback"));
    }
    if incoming.version == previous.version && incoming.canonical() != previous.canonical() {
        return Err(error("key directory changed without a version increase"));
    }
    if incoming.issued < previous.issued || !previous.revoked.is_subset(&incoming.revoked) {
        return Err(error("key directory rolled back issuance or revocations"));
    }
    if let Some(key) = &previous.active {
        if incoming.active.as_ref() != Some(key) && !incoming.revoked.contains(&fingerprint(key)) {
            return Err(error("removed signing key must remain revoked"));
        }
    }
    Ok(())
}

struct Publisher {
    directory: PathBuf,
    root: signature::Ed25519KeyPair,
    catalog: Catalog,
    signer_created: u64,
    rotate_after: u64,
    valid_for: u64,
    _guard: fs::File,
}

impl Publisher {
    fn load(directory: &Path) -> Result<Self, CliError> {
        let directory =
            fs::canonicalize(directory).map_err(|failure| io_error(directory, failure))?;
        let guard = guard(&directory)?;
        let root = private_key(&directory.join("root.pk8"))?;
        if key_bytes(&directory.join("root.pub"))? != root.public_key().as_ref() {
            return Err(error("publisher root public/private keys differ"));
        }
        let state: Value = serde_json::from_slice(&bytes(
            &directory.join("publisher.json"),
            MAX_KEYRING + 4096,
        )?)
        .map_err(|_| error("invalid publisher state"))?;
        let catalog = parse(
            &serde_json::to_vec(&state["catalog"]).map_err(|failure| error(failure.to_string()))?,
            root.public_key().as_ref(),
            None,
        )?;
        let signer_created = state["signer_created"]
            .as_u64()
            .ok_or_else(|| error("invalid signer creation time"))?;
        let rotate_after = positive_duration(&state["rotate_after"], "rotate_after")?;
        let valid_for = positive_duration(&state["valid_for"], "valid_for")?;
        if state["schema"] != 1
            || state.as_object().map(|object| object.len()) != Some(5)
            || signer_created > now()?
            || signer_created > catalog.issued
        {
            return Err(error("invalid publisher state schema/time"));
        }
        Ok(Self {
            directory,
            root,
            catalog,
            signer_created,
            rotate_after,
            valid_for,
            _guard: guard,
        })
    }

    fn save(&self) -> Result<(), CliError> {
        let catalog: Value = serde_json::from_slice(&self.catalog.signed(&self.root)?)
            .map_err(|failure| error(failure.to_string()))?;
        let state =
            serde_json::to_vec_pretty(&json!({"schema":1,"signer_created":self.signer_created,
            "rotate_after":self.rotate_after,"valid_for":self.valid_for,"catalog":catalog}))
            .map_err(|failure| error(failure.to_string()))?;
        replace(&self.directory.join("publisher.json"), &state)
    }

    fn advance(&mut self, rotate: bool, revoke: Option<&str>) -> Result<(), CliError> {
        let time = now()?;
        if time < self.catalog.issued {
            return Err(error("publisher clock moved backwards"));
        }
        self.catalog.version = self
            .catalog
            .version
            .checked_add(1)
            .ok_or_else(|| error("key directory version exhausted"))?;
        self.catalog.issued = time;
        self.catalog.expires = time
            .checked_add(self.valid_for)
            .ok_or_else(|| error("expiry overflow"))?;
        if let Some(id) = revoke {
            if !hash_valid(id) {
                return Err(error("key ID must be lowercase SHA256"));
            }
            self.catalog.revoked.insert(id.to_owned());
            if self
                .catalog
                .active
                .as_ref()
                .is_some_and(|key| fingerprint(key) == id)
            {
                self.catalog.active = None;
            }
        }
        let mut created_key = None;
        if rotate {
            if let Some(key) = self.catalog.active.take() {
                self.catalog.revoked.insert(fingerprint(&key));
            }
            let pkcs8 = signature::Ed25519KeyPair::generate_pkcs8(&SystemRandom::new())
                .map_err(|_| error("could not generate signer"))?;
            let key = signature::Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
                .map_err(|_| error("could not read generated signer"))?;
            let id = fingerprint(key.public_key().as_ref());
            let path = self.directory.join(format!("signer-{id}.pk8"));
            write_new(&path, pkcs8.as_ref(), true)?;
            created_key = Some(path);
            self.catalog.active = Some(key.public_key().as_ref().to_vec());
            self.signer_created = time;
        }
        let result = (|| {
            let metadata = self.catalog.signed(&self.root)?;
            parse(&metadata, self.root.public_key().as_ref(), None)?;
            self.save()
        })();
        if result.is_err() {
            if let Some(path) = created_key {
                let _ = fs::remove_file(path);
            }
        }
        result
    }
}

fn positive_duration(value: &Value, name: &str) -> Result<u64, CliError> {
    value
        .as_u64()
        .filter(|number| *number > 0 && *number <= MAX_VALIDITY)
        .ok_or_else(|| error(format!("{name} must be 1..={MAX_VALIDITY} seconds")))
}

fn initialize(
    directory: &Path,
    source: &str,
    rotate_after: u64,
    valid_for: u64,
) -> Result<String, CliError> {
    let source = source_url(source, true)?;
    if fs::symlink_metadata(directory).is_ok() {
        return Err(error("publisher directory already exists"));
    }
    let parent = directory
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|failure| io_error(parent, failure))?;
    let parent = fs::canonicalize(parent).map_err(|failure| io_error(parent, failure))?;
    let stage = unique(&parent, ".qi-publisher");
    fs::create_dir(&stage).map_err(|failure| io_error(&stage, failure))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&stage, fs::Permissions::from_mode(0o700))
            .map_err(|failure| io_error(&stage, failure))?;
    }
    let result = (|| {
        keygen(&stage.join("root.pk8"), &stage.join("root.pub"))?;
        let root = private_key(&stage.join("root.pk8"))?;
        let time = now()?;
        let catalog = Catalog {
            source,
            version: 1,
            issued: time,
            expires: time + valid_for,
            active: None,
            revoked: BTreeSet::new(),
        };
        let mut publisher = Publisher {
            directory: stage.clone(),
            root,
            catalog,
            signer_created: time,
            rotate_after,
            valid_for,
            _guard: guard(&stage)?,
        };
        // Initial generation uses the same atomic state path as future rotations.
        publisher.catalog.version = 0;
        publisher.advance(true, None)?;
        drop(publisher);
        if fs::symlink_metadata(directory).is_ok() {
            return Err(error("publisher directory already exists"));
        }
        fs::rename(&stage, directory).map_err(|failure| io_error(directory, failure))?;
        Ok(format!(
            "Created publisher; distribute `{}` as the trusted root public key",
            directory.join("root.pub").display()
        ))
    })();
    cleanup(&stage, &parent);
    result
}

pub(crate) fn dispatch(args: &[String]) -> Result<String, CliError> {
    let action = args.first().map(String::as_str).ok_or_else(|| {
        CliError::Usage("publisher requires init, rotate, revoke, renew or export".into())
    })?;
    let allowed: &[&str] = match action {
        "init" => &["--dir", "--source", "--rotate-after", "--valid-for"],
        "rotate" | "renew" => &["--dir"],
        "revoke" => &["--dir", "--key-id"],
        "export" => &["--dir", "--out"],
        _ => return Err(CliError::Usage("unknown publisher action".into())),
    };
    let mut options = BTreeMap::new();
    let mut args = args[1..].iter();
    while let Some(flag) = args.next() {
        if !allowed.contains(&flag.as_str()) || options.contains_key(flag.as_str()) {
            return Err(CliError::Usage(
                "unknown or repeated publisher option".into(),
            ));
        }
        let value = args
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| CliError::Usage(format!("{flag} requires a value")))?;
        options.insert(flag.as_str(), value.as_str());
    }
    let required = |flag: &str| {
        options
            .get(flag)
            .copied()
            .ok_or_else(|| CliError::Usage(format!("publisher requires {flag}")))
    };
    let directory = Path::new(required("--dir")?);
    if action == "init" {
        let duration = |name: &str| -> Result<u64, CliError> {
            match options.get(name) {
                Some(value) => positive_duration(
                    &Value::from(
                        value
                            .parse::<u64>()
                            .map_err(|_| error("invalid duration"))?,
                    ),
                    name,
                ),
                None => Ok(DEFAULT_AGE),
            }
        };
        return initialize(
            directory,
            required("--source")?,
            duration("--rotate-after")?,
            duration("--valid-for")?,
        );
    }
    let mut publisher = Publisher::load(directory)?;
    if action == "export" {
        write_new(
            Path::new(required("--out")?),
            &publisher.catalog.signed(&publisher.root)?,
            false,
        )?;
    } else {
        publisher.advance(
            action == "rotate",
            if action == "revoke" {
                Some(required("--key-id")?)
            } else {
                None
            },
        )?;
    }
    Ok(format!(
        "Publisher key directory version {}",
        publisher.catalog.version
    ))
}

pub(crate) fn bundle(directory: &Path, destination: &Path) -> Result<String, CliError> {
    if fs::symlink_metadata(destination).is_ok() {
        return Err(error("offline bundle destination already exists"));
    }
    let project = fs::canonicalize(".").map_err(|failure| io_error(Path::new("."), failure))?;
    load_lock(&project)?.ok_or_else(|| error("run qi deps lock before publishing"))?;
    let mut publisher = Publisher::load(directory)?;
    let time = now()?;
    let rotate = publisher.catalog.active.is_none()
        || time.saturating_sub(publisher.signer_created) >= publisher.rotate_after;
    publisher.advance(rotate, None)?;
    let public = publisher.catalog.active_key()?;
    let private = publisher
        .directory
        .join(format!("signer-{}.pk8", fingerprint(public)));
    if private_key(&private)?.public_key().as_ref() != public {
        return Err(error("publisher signer does not match active key"));
    }
    let metadata = publisher.catalog.signed(&publisher.root)?;
    bundle_with_metadata(destination, Some(&private), Some(&metadata))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checked<T>(result: Result<T, CliError>) -> T {
        result.unwrap_or_else(|failure| panic!("{}", failure.render()))
    }

    fn catalog() -> Catalog {
        Catalog {
            source: "https://example.test/release".into(),
            version: 1,
            issued: 10,
            expires: 20,
            active: Some(vec![1; 32]),
            revoked: BTreeSet::new(),
        }
    }

    #[test]
    fn key_directory_time_version_and_size_boundaries_are_enforced() {
        let mut value = catalog();
        assert!(value.timely(9).is_err());
        assert!(value.timely(10).is_ok());
        assert!(value.timely(19).is_ok());
        assert!(value.timely(20).is_err());
        let encoded = signature::Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let root = signature::Ed25519KeyPair::from_pkcs8(encoded.as_ref()).unwrap();
        let public = root.public_key().as_ref();
        assert!(parse(&checked(value.signed(&root)), public, Some(&value.source)).is_ok());
        value.expires = u64::MAX;
        assert!(parse(&checked(value.signed(&root)), public, None).is_err());
        value.expires = 20;
        value.version = 0;
        assert!(parse(&checked(value.signed(&root)), public, None).is_err());
        assert!(parse(&vec![b' '; MAX_KEYRING + 1], public, None).is_err());
        assert!(positive_duration(&json!(0), "duration").is_err());
        assert!(positive_duration(&json!(u64::MAX), "duration").is_err());
    }

    #[test]
    fn key_directory_successors_preserve_revocations_and_reject_equivocation() {
        let previous = catalog();
        let mut next = previous.clone();
        assert!(validate_successor(&previous, &next).is_ok());
        next.expires += 1;
        assert!(validate_successor(&previous, &next).is_err());
        next.version += 1;
        next.active = Some(vec![2; 32]);
        assert!(validate_successor(&previous, &next).is_err());
        next.revoked
            .insert(fingerprint(previous.active.as_ref().unwrap()));
        assert!(validate_successor(&previous, &next).is_ok());
        assert!(validate_successor(&next, &previous).is_err());
        let mut forgot = next.clone();
        forgot.version += 1;
        forgot.revoked.clear();
        assert!(validate_successor(&next, &forgot).is_err());
        forgot.revoked = next.revoked.clone();
        forgot.issued = 9;
        assert!(validate_successor(&next, &forgot).is_err());
    }

    #[test]
    fn source_scope_normalizes_authority_and_rejects_ambiguous_paths() {
        assert_eq!(
            checked(source_url("https://EXAMPLE.test:443/release/%61/", false)),
            "https://example.test/release/a"
        );
        assert_eq!(
            checked(source_url("http://[::1]:1234/", false)),
            "http://[::1]:1234"
        );
        for source in [
            "https://example.test/a/../b",
            "https://example.test/a/%2e/b",
            "https://example.test/a%2fb",
            "https://example.test/a//b",
        ] {
            assert!(source_url(source, false).is_err(), "{source}");
        }
        assert!(source_url("http://example.test/release", false).is_err());
        assert!(source_url("http://example.test/release", true).is_ok());
    }
}
