//! Versioned filesystem catalogs, immutable package snapshots and offline transfer.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use semver::{Version, VersionReq};
use serde_json::{json, Value};

use crate::{artifact::fingerprint, project, CliError};

mod remote;

const MAX_TEXT: usize = 1_048_576;
const MAX_PACKAGE_BYTES: usize = 16 * MAX_TEXT;
const MAX_GRAPH_BYTES: usize = 64 * MAX_TEXT;
const MAX_PACKAGES: usize = 128;
const MAX_CANDIDATES: usize = 128;
const MAX_SEARCH: usize = 4096;
static NEXT: AtomicU64 = AtomicU64::new(0);

fn problem(message: impl Into<String>) -> CliError {
    CliError::InvalidProject(message.into())
}

fn io_error(path: &Path, error: std::io::Error) -> CliError {
    problem(format!("cannot access `{}`: {error}", path.display()))
}

fn bytes(path: &Path, limit: usize) -> Result<Vec<u8>, CliError> {
    let file = fs::File::open(path).map_err(|error| io_error(path, error))?;
    if !file
        .metadata()
        .map_err(|error| io_error(path, error))?
        .is_file()
    {
        return Err(problem(format!(
            "`{}` must be a regular file",
            path.display()
        )));
    }
    let mut data = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut data)
        .map_err(|error| io_error(path, error))?;
    if data.len() > limit {
        return Err(problem(format!(
            "`{}` exceeds {limit} bytes",
            path.display()
        )));
    }
    Ok(data)
}

fn table(data: &[u8]) -> Result<toml::Table, CliError> {
    std::str::from_utf8(data)
        .map_err(|error| problem(error.to_string()))?
        .parse()
        .map_err(|error| problem(format!("invalid qi.toml: {error}")))
}

fn alias_valid(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[derive(Clone)]
struct Declaration {
    alias: String,
    name: String,
    requirement: Option<VersionReq>,
    path: String,
    catalog: bool,
    name_required: bool,
}

fn declarations(manifest: &toml::Table) -> Result<Vec<Declaration>, CliError> {
    let Some(dependencies) = manifest.get("dependencies") else {
        return Ok(Vec::new());
    };
    let dependencies = dependencies
        .as_table()
        .ok_or_else(|| problem("[dependencies] must be a table"))?;
    if dependencies.len() > MAX_PACKAGES {
        return Err(problem("dependency count exceeds 128"));
    }
    let mut result = Vec::new();
    for (alias, value) in dependencies {
        if !alias_valid(alias) {
            return Err(problem(format!(
                "invalid dependency alias `{alias}`; expected an ASCII identifier"
            )));
        }
        let fields = value
            .as_table()
            .ok_or_else(|| problem(format!("dependency `{alias}` needs a table")))?;
        if fields
            .keys()
            .any(|key| !matches!(key.as_str(), "path" | "registry" | "version" | "package"))
        {
            return Err(problem(format!(
                "dependency `{alias}` has an unknown field"
            )));
        }
        let catalog = fields.contains_key("registry");
        if catalog == fields.contains_key("path") {
            return Err(problem(format!(
                "dependency `{alias}` needs exactly one path or registry"
            )));
        }
        let text = |key: &str| -> Result<String, CliError> {
            fields
                .get(key)
                .and_then(toml::Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| problem(format!("dependency `{alias}` needs nonempty {key}")))
        };
        let requirement = fields
            .get("version")
            .map(|_| {
                VersionReq::parse(&text("version")?).map_err(|error| {
                    problem(format!("invalid version constraint for `{alias}`: {error}"))
                })
            })
            .transpose()?;
        if catalog && requirement.is_none() {
            return Err(problem(format!(
                "catalog dependency `{alias}` requires a version constraint"
            )));
        }
        let name = if fields.contains_key("package") {
            text("package")?
        } else {
            alias.clone()
        };
        if !crate::is_valid_project_name(&name) || name == "." || name == ".." {
            return Err(problem(format!("invalid package name `{name}`")));
        }
        result.push(Declaration {
            alias: alias.clone(),
            name,
            requirement,
            path: text(if catalog { "registry" } else { "path" })?,
            catalog,
            name_required: catalog || fields.contains_key("package"),
        });
    }
    Ok(result)
}

fn package_identity(manifest: &toml::Table) -> Result<(String, Option<Version>), CliError> {
    let project = manifest
        .get("project")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| problem("qi.toml needs [project]"))?;
    let name = project
        .get("name")
        .and_then(toml::Value::as_str)
        .filter(|name| crate::is_valid_project_name(name))
        .ok_or_else(|| problem("qi.toml needs a valid project.name"))?
        .to_owned();
    let version = project
        .get("version")
        .map(|value| {
            let text = value
                .as_str()
                .ok_or_else(|| problem("project.version must be a string"))?;
            Version::parse(text)
                .map_err(|error| problem(format!("invalid project.version: {error}")))
        })
        .transpose()?;
    Ok((name, version))
}

fn matches(declaration: &Declaration, name: &str, version: Option<&Version>) -> bool {
    // Historical unversioned path aliases are independent of project.name.
    (!declaration.name_required || declaration.name == name)
        && declaration
            .requirement
            .as_ref()
            .map_or(true, |requirement| {
                version.is_some_and(|version| requirement.matches(version))
            })
}

pub(crate) fn unlocked_path(
    root: &Path,
    alias: &str,
    value: &toml::Value,
) -> Result<PathBuf, CliError> {
    let manifest = toml::Table::from_iter([(
        "dependencies".to_owned(),
        toml::Value::Table(toml::Table::from_iter([(alias.to_owned(), value.clone())])),
    )]);
    let declaration = declarations(&manifest)?.remove(0);
    if declaration.catalog {
        return Err(problem(format!("dependency `{alias}` requires qi.lock; run `qi deps lock` or install an offline bundle")));
    }
    let requested = root.join(&declaration.path);
    let resolved = fs::canonicalize(&requested).map_err(|error| {
        problem(format!(
            "cannot resolve dependency `{alias}` at `{}`: {error}",
            requested.display()
        ))
    })?;
    if declaration.requirement.is_some() || declaration.name_required {
        let (name, version) =
            package_identity(&table(&bytes(&resolved.join("qi.toml"), MAX_TEXT)?)?)?;
        if !matches(&declaration, &name, version.as_ref()) {
            return Err(problem(format!(
                "dependency `{alias}` version does not match its constraint"
            )));
        }
    }
    Ok(resolved)
}

#[derive(Clone, PartialEq, Eq)]
struct Source {
    root: PathBuf,
    name: String,
    catalog: bool,
}

#[derive(Clone)]
struct Request {
    declaration: Declaration,
    source: Source,
}

fn requests(origin: &Path, manifest: &toml::Table) -> Result<Vec<Request>, CliError> {
    declarations(manifest)?
        .into_iter()
        .map(|declaration| {
            let path = origin.join(&declaration.path);
            let root = fs::canonicalize(&path).map_err(|error| {
                problem(format!(
                    "cannot resolve dependency `{}` at `{}`: {error}",
                    declaration.alias,
                    path.display()
                ))
            })?;
            let source = Source {
                root,
                name: if declaration.catalog {
                    declaration.name.clone()
                } else {
                    String::new()
                },
                catalog: declaration.catalog,
            };
            Ok(Request {
                declaration,
                source,
            })
        })
        .collect()
}

pub(crate) type Snapshot = BTreeMap<String, Vec<u8>>;

fn snapshot(root: &Path) -> Result<Snapshot, CliError> {
    let root = fs::canonicalize(root).map_err(|error| io_error(root, error))?;
    let mut result = BTreeMap::new();
    result.insert(
        "qi.toml".to_owned(),
        bytes(&root.join("qi.toml"), MAX_TEXT)?,
    );
    if !root.join("src/lib.qi").is_file() || root.join("src/main.qi").exists() {
        return Err(problem(format!(
            "dependency `{}` requires src/lib.qi and cannot contain src/main.qi",
            root.display()
        )));
    }
    let paths = project::source_paths(&root, &root.join("src"))?;
    if paths.len() > 4096 {
        return Err(problem("package exceeds 4096 source files"));
    }
    let mut total = result["qi.toml"].len();
    for path in paths {
        let relative = path
            .strip_prefix(&root)
            .map_err(|error| problem(error.to_string()))?
            .to_str()
            .ok_or_else(|| problem("package source path must be UTF-8"))?
            .replace('\\', "/");
        if relative.len() > 4096 {
            return Err(problem("package source path exceeds 4096 bytes"));
        }
        let data = bytes(&path, MAX_TEXT)?;
        total += data.len();
        if total > MAX_PACKAGE_BYTES {
            return Err(problem("package exceeds 16 MiB"));
        }
        result.insert(relative, data);
    }
    Ok(result)
}

fn checksum(snapshot: &Snapshot) -> String {
    let mut canonical = Vec::new();
    for (path, data) in snapshot {
        canonical.extend_from_slice(path.as_bytes());
        canonical.push(0);
        canonical.extend_from_slice(&(data.len() as u64).to_le_bytes());
        canonical.extend_from_slice(fingerprint(data).as_bytes());
    }
    fingerprint(&canonical)
}

struct Selected {
    root: PathBuf,
    name: String,
    version: Option<Version>,
    source: Source,
    snapshot: Snapshot,
    requests: Vec<Request>,
}

fn candidates(request: &Request) -> Result<Vec<(PathBuf, Option<Version>)>, CliError> {
    if !request.source.catalog {
        return Ok(vec![(request.source.root.clone(), None)]);
    }
    let directory = request.source.root.join(&request.source.name);
    let entries = fs::read_dir(&directory).map_err(|error| io_error(&directory, error))?;
    let mut versions = Vec::new();
    let mut scanned = 0;
    for entry in entries {
        scanned += 1;
        if scanned > MAX_CANDIDATES {
            return Err(problem("catalog exceeds 128 versions for one package"));
        }
        let entry = entry.map_err(|error| io_error(&directory, error))?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Ok(version) = Version::parse(name) else {
            continue;
        };
        if request
            .declaration
            .requirement
            .as_ref()
            .unwrap()
            .matches(&version)
        {
            let path =
                fs::canonicalize(entry.path()).map_err(|error| io_error(&entry.path(), error))?;
            if !path.starts_with(&request.source.root) {
                return Err(problem("catalog package path leaves its declared registry"));
            }
            versions.push((path, Some(version)));
        }
    }
    versions.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(&right.0)));
    Ok(versions)
}

type Selection = BTreeMap<String, Arc<Selected>>;

fn acyclic(selected: &Selection) -> Result<(), CliError> {
    fn visit(
        alias: &str,
        selected: &Selection,
        active: &mut BTreeSet<String>,
        done: &mut BTreeSet<String>,
    ) -> Result<(), CliError> {
        if done.contains(alias) {
            return Ok(());
        }
        if !active.insert(alias.to_owned()) {
            return Err(problem(format!("dependency cycle at `{alias}`")));
        }
        for request in &selected[alias].requests {
            visit(&request.declaration.alias, selected, active, done)?;
        }
        active.remove(alias);
        done.insert(alias.to_owned());
        Ok(())
    }
    let mut done = BTreeSet::new();
    for alias in selected.keys() {
        visit(alias, selected, &mut BTreeSet::new(), &mut done)?
    }
    Ok(())
}

fn solve(
    mut pending: Vec<Request>,
    selected: Selection,
    work: &mut usize,
) -> Result<Selection, CliError> {
    loop {
        let Some(request) = pending.pop() else {
            acyclic(&selected)?;
            return Ok(selected);
        };
        *work += 1;
        if *work > MAX_SEARCH {
            return Err(problem("dependency resolution exceeds 4096 search steps"));
        }
        let alias = &request.declaration.alias;
        if let Some(previous) = selected.get(alias) {
            if previous.source != request.source
                || !matches(
                    &request.declaration,
                    &previous.name,
                    previous.version.as_ref(),
                )
            {
                return Err(problem(format!(
                    "dependency version/source conflict for alias `{alias}`"
                )));
            }
            continue;
        }
        if selected.len() >= MAX_PACKAGES {
            return Err(problem("dependency graph exceeds 128 packages"));
        }
        let mut failure = format!("no version satisfies dependency `{alias}`");
        for (root, directory_version) in candidates(&request)? {
            *work += 1;
            if *work > MAX_SEARCH {
                return Err(problem("dependency resolution exceeds 4096 search steps"));
            }
            let attempt = (|| {
                let snapshot = snapshot(&root)?;
                let manifest = table(&snapshot["qi.toml"])?;
                let (name, version) = package_identity(&manifest)?;
                if !matches(&request.declaration, &name, version.as_ref())
                    || (request.source.catalog && directory_version != version)
                {
                    return Err(problem(format!(
                        "package name/version mismatch for `{alias}` at `{}`",
                        root.display()
                    )));
                }
                let dependencies = requests(&root, &manifest)?;
                let node = Arc::new(Selected {
                    root,
                    name,
                    version,
                    source: request.source.clone(),
                    snapshot,
                    requests: dependencies,
                });
                let mut next = selected.clone();
                let total: usize = next
                    .values()
                    .flat_map(|node| node.snapshot.values())
                    .map(Vec::len)
                    .sum::<usize>()
                    + node.snapshot.values().map(Vec::len).sum::<usize>();
                if total > MAX_GRAPH_BYTES {
                    return Err(problem("dependency graph exceeds 64 MiB"));
                }
                let mut pending = pending.clone();
                pending.extend(node.requests.iter().rev().cloned());
                next.insert(alias.clone(), node);
                solve(pending, next, work)
            })();
            match attempt {
                Ok(selection) => return Ok(selection),
                Err(error) => {
                    if *work > MAX_SEARCH {
                        return Err(error);
                    }
                    failure = error.render();
                }
            }
        }
        return Err(problem(format!("cannot resolve `{alias}`: {failure}")));
    }
}

pub(crate) struct LockedGraph {
    pub roots: BTreeMap<String, PathBuf>,
    pub text: String,
    pub contents: BTreeMap<String, Snapshot>,
    pub root_manifest: String,
}

fn hash_valid(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, CliError> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or_else(|| problem(format!("invalid qi.lock field `{name}`")))
}

fn validate_lock(root_manifest: &[u8], lock: &[u8], cache: &Path) -> Result<LockedGraph, CliError> {
    let root_table = table(root_manifest)?;
    package_identity(&root_table)?;
    let value: Value = serde_json::from_slice(lock)
        .map_err(|error| problem(format!("invalid qi.lock: {error}")))?;
    if value["schema"] != 1 || field(&value, "manifest_sha256")? != fingerprint(root_manifest) {
        return Err(problem(
            "qi.lock schema or root manifest differs; run `qi deps update`",
        ));
    }
    let packages = value
        .get("packages")
        .and_then(Value::as_object)
        .filter(|nodes| nodes.len() <= MAX_PACKAGES)
        .ok_or_else(|| problem("invalid qi.lock packages"))?;
    let mut roots = BTreeMap::new();
    let mut manifests = BTreeMap::new();
    let mut contents = BTreeMap::new();
    let mut total = 0;
    for (alias, node) in packages {
        if !alias_valid(alias) {
            return Err(problem("invalid alias in qi.lock"));
        }
        let hash = field(node, "sha256")?;
        if !hash_valid(hash) {
            return Err(problem("invalid package digest in qi.lock"));
        }
        let path = cache.join(hash);
        let canonical = fs::canonicalize(&path).map_err(|error| io_error(&path, error))?;
        let canonical_cache = fs::canonicalize(cache).map_err(|error| io_error(cache, error))?;
        if !canonical.starts_with(&canonical_cache) {
            return Err(problem("installed package leaves cache root"));
        }
        let snapshot = snapshot(&canonical)?;
        total += snapshot.values().map(Vec::len).sum::<usize>();
        if total > MAX_GRAPH_BYTES {
            return Err(problem("dependency graph exceeds 64 MiB"));
        }
        if checksum(&snapshot) != hash {
            return Err(problem(format!(
                "dependency `{alias}` source checksum mismatch"
            )));
        }
        let manifest = table(&snapshot["qi.toml"])?;
        let (name, version) = package_identity(&manifest)?;
        if field(node, "name")? != name
            || node["version"] != json!(version.map(|version| version.to_string()))
        {
            return Err(problem(format!(
                "dependency `{alias}` locked name/version differs from source"
            )));
        }
        roots.insert(alias.clone(), canonical);
        manifests.insert(alias.clone(), manifest);
        contents.insert(alias.clone(), snapshot);
    }
    fn visit(
        manifest: &toml::Table,
        manifests: &BTreeMap<String, toml::Table>,
        packages: &serde_json::Map<String, Value>,
        active: &mut BTreeSet<String>,
        seen: &mut BTreeSet<String>,
    ) -> Result<(), CliError> {
        for declaration in declarations(manifest)? {
            let alias = &declaration.alias;
            let target = manifests
                .get(alias)
                .ok_or_else(|| problem(format!("qi.lock is missing dependency `{alias}`")))?;
            let (name, version) = package_identity(target)?;
            if !matches(&declaration, &name, version.as_ref())
                || packages[alias]["catalog"] != declaration.catalog
            {
                return Err(problem(format!(
                    "dependency `{alias}` locked version/source violates its declaration"
                )));
            }
            if active.contains(alias) {
                return Err(problem(format!("dependency cycle at `{alias}`")));
            }
            if seen.insert(alias.clone()) {
                active.insert(alias.clone());
                visit(target, manifests, packages, active, seen)?;
                active.remove(alias);
            }
        }
        Ok(())
    }
    let mut seen = BTreeSet::new();
    visit(
        &root_table,
        &manifests,
        packages,
        &mut BTreeSet::new(),
        &mut seen,
    )?;
    if seen.len() != packages.len() {
        return Err(problem("qi.lock has unreachable packages"));
    }
    Ok(LockedGraph {
        roots,
        contents,
        root_manifest: String::from_utf8(root_manifest.to_vec())
            .map_err(|error| problem(error.to_string()))?,
        text: String::from_utf8(lock.to_vec()).map_err(|error| problem(error.to_string()))?,
    })
}

pub(crate) fn load_lock(root: &Path) -> Result<Option<LockedGraph>, CliError> {
    let path = root.join("qi.lock");
    match fs::symlink_metadata(&path) {
        Ok(_) => validate_lock(
            &bytes(&root.join("qi.toml"), MAX_TEXT)?,
            &bytes(&path, MAX_TEXT)?,
            &root.join(".qi/packages"),
        )
        .map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error(&path, error)),
    }
}

fn unique(parent: &Path, prefix: &str) -> PathBuf {
    let time = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    parent.join(format!(
        "{prefix}-{}-{time}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn cache_directory(root: &Path) -> Result<PathBuf, CliError> {
    let parent = root.join(".qi");
    if parent.exists()
        && !fs::canonicalize(&parent)
            .map_err(|error| io_error(&parent, error))?
            .starts_with(root)
    {
        return Err(problem("package cache parent leaves project root"));
    }
    let path = root.join(".qi/packages");
    fs::create_dir_all(&path).map_err(|error| io_error(&path, error))?;
    let canonical = fs::canonicalize(&path).map_err(|error| io_error(&path, error))?;
    if !canonical.starts_with(root) {
        return Err(problem("package cache leaves project root"));
    }
    Ok(canonical)
}

fn install_snapshot(cache: &Path, data: &Snapshot) -> Result<(), CliError> {
    let hash = checksum(data);
    let destination = cache.join(&hash);
    if destination.exists() {
        if !fs::canonicalize(&destination)
            .map_err(|error| io_error(&destination, error))?
            .starts_with(cache)
        {
            return Err(problem("installed package leaves cache root"));
        }
        if snapshot(&destination)? != *data {
            return Err(problem("existing immutable package cache differs"));
        }
        return Ok(());
    }
    let stage = unique(cache, ".incoming");
    fs::create_dir(&stage).map_err(|error| io_error(&stage, error))?;
    let result = (|| {
        for (relative, data) in data {
            let path = stage.join(relative);
            fs::create_dir_all(path.parent().unwrap()).map_err(|error| io_error(&path, error))?;
            fs::write(&path, data).map_err(|error| io_error(&path, error))?;
        }
        if checksum(&snapshot(&stage)?) != hash {
            return Err(problem("staged package checksum mismatch"));
        }
        if let Err(error) = fs::rename(&stage, &destination) {
            if !destination.exists() || snapshot(&destination)? != *data {
                return Err(io_error(&destination, error));
            }
        }
        Ok(())
    })();
    // This directory was created by this call and only contains our staged files.
    if stage.exists() && fs::canonicalize(&stage).is_ok_and(|path| path.parent() == Some(cache)) {
        let _ = fs::remove_dir_all(&stage);
    }
    result
}

fn commit_lock(root: &Path, original_manifest: &[u8], lock: &[u8]) -> Result<(), CliError> {
    if bytes(&root.join("qi.toml"), MAX_TEXT)? != original_manifest {
        return Err(problem("root manifest changed during dependency operation"));
    }
    let temporary = unique(root, ".qi-lock");
    let result = (|| {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| io_error(&temporary, error))?;
        file.write_all(lock)
            .and_then(|_| file.sync_all())
            .map_err(|error| io_error(&temporary, error))?;
        drop(file);
        fs::rename(&temporary, root.join("qi.lock")).map_err(|error| io_error(&temporary, error))
    })();
    if temporary.exists() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

pub(crate) fn lock(update: bool) -> Result<String, CliError> {
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    if !update {
        if let Some(graph) = load_lock(&root)? {
            return Ok(format!(
                "Verified {} locked dependencies",
                graph.roots.len()
            ));
        }
    }
    let original = bytes(&root.join("qi.toml"), MAX_TEXT)?;
    let manifest = table(&original)?;
    package_identity(&manifest)?;
    let mut pending = requests(&root, &manifest)?;
    pending.reverse();
    let selection = solve(pending, BTreeMap::new(), &mut 0)?;
    let packages = selection.iter().map(|(alias, node)| (alias.clone(), json!({
        "name": node.name, "version": node.version.as_ref().map(ToString::to_string),
        "sha256": checksum(&node.snapshot), "catalog": node.source.catalog,
        "origin": node.root.to_string_lossy(), "source": node.source.root.to_string_lossy(),
    }))).collect::<serde_json::Map<_, _>>();
    let text = serde_json::to_vec_pretty(
        &json!({"schema": 1, "manifest_sha256": fingerprint(&original), "packages": packages}),
    )
    .map_err(|error| problem(error.to_string()))?;
    if text.len() > MAX_TEXT {
        return Err(problem("qi.lock exceeds 1048576 bytes"));
    }
    let cache = cache_directory(&root)?;
    for node in selection.values() {
        install_snapshot(&cache, &node.snapshot)?
    }
    validate_lock(&original, &text, &cache)?;
    commit_lock(&root, &original, &text)?;
    Ok(format!(
        "Locked and installed {} dependencies",
        selection.len()
    ))
}

pub(crate) fn bundle(destination: &Path) -> Result<String, CliError> {
    bundle_with_signature(destination, None)
}

fn bundle_with_signature(
    destination: &Path,
    signing_key: Option<&Path>,
) -> Result<String, CliError> {
    bundle_with_metadata(destination, signing_key, None)
}

fn bundle_with_metadata(
    destination: &Path,
    signing_key: Option<&Path>,
    keyring: Option<&[u8]>,
) -> Result<String, CliError> {
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    let graph = load_lock(&root)?
        .ok_or_else(|| problem("run `qi deps lock` before bundling dependencies"))?;
    if fs::symlink_metadata(destination).is_ok() {
        return Err(problem("offline bundle destination already exists"));
    }
    let parent = destination
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent).map_err(|error| io_error(destination, error))?;
    let parent = fs::canonicalize(parent).map_err(|error| io_error(parent, error))?;
    let stage = unique(&parent, ".qi-bundle");
    fs::create_dir(&stage).map_err(|error| io_error(&stage, error))?;
    let result = (|| {
        let cache = stage.join("packages");
        fs::create_dir(&cache).map_err(|error| io_error(&cache, error))?;
        for data in graph.contents.values() {
            install_snapshot(&cache, data)?
        }
        fs::write(stage.join("qi.lock"), graph.text).map_err(|error| io_error(&stage, error))?;
        if let Some(key) = signing_key {
            remote::sign_bundle(&stage, key)?;
        }
        if let Some(metadata) = keyring {
            fs::write(stage.join(remote::keyring::KEYRING_FILE), metadata)
                .map_err(|error| io_error(&stage, error))?;
        }
        if fs::symlink_metadata(destination).is_ok() {
            return Err(problem("offline bundle destination already exists"));
        }
        fs::rename(&stage, destination).map_err(|error| io_error(destination, error))
    })();
    if stage.exists()
        && fs::canonicalize(&stage).is_ok_and(|path| path.parent() == Some(parent.as_path()))
    {
        let _ = fs::remove_dir_all(&stage);
    }
    result?;
    Ok(format!(
        "Created offline dependency bundle `{}`",
        destination.display()
    ))
}

pub(crate) fn install_offline(bundle: &Path) -> Result<String, CliError> {
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    let prepared = prepare_offline(&root, bundle)?;
    install_prepared(&root, prepared)
}

struct OfflineInstall {
    original_manifest: Vec<u8>,
    graph: LockedGraph,
}

fn prepare_offline(root: &Path, bundle: &Path) -> Result<OfflineInstall, CliError> {
    let original = bytes(&root.join("qi.toml"), MAX_TEXT)?;
    let lock = bytes(&bundle.join("qi.lock"), MAX_TEXT)?;
    let graph = validate_lock(&original, &lock, &bundle.join("packages"))?;
    Ok(OfflineInstall {
        original_manifest: original,
        graph,
    })
}

fn prepare_signed_offline(
    root: &Path,
    bundle: &Path,
    public: &Path,
) -> Result<OfflineInstall, CliError> {
    let prepared = prepare_offline(root, bundle)?;
    remote::verify_graph(bundle, public, &prepared.graph)?;
    Ok(prepared)
}

fn install_offline_signed(bundle: &Path, public: &Path) -> Result<String, CliError> {
    let root = fs::canonicalize(".").map_err(|error| io_error(Path::new("."), error))?;
    let prepared = prepare_signed_offline(&root, bundle, public)?;
    install_prepared(&root, prepared)
}

fn install_prepared(root: &Path, prepared: OfflineInstall) -> Result<String, CliError> {
    let OfflineInstall {
        original_manifest,
        graph,
    } = prepared;
    let lock = graph.text.as_bytes();
    let cache = cache_directory(root)?;
    for data in graph.contents.values() {
        install_snapshot(&cache, data)?
    }
    validate_lock(&original_manifest, lock, &cache)?;
    commit_lock(root, &original_manifest, lock)?;
    Ok(format!(
        "Installed {} dependencies offline",
        graph.roots.len()
    ))
}

/// Keep option validation together so equivalent flag orders share one path.
pub(crate) fn export_publisher_keys(publisher: &Path, out: &Path) -> Result<String, CliError> {
    remote::keyring::dispatch(&[
        "export".into(),
        "--dir".into(),
        publisher.to_string_lossy().into_owned(),
        "--out".into(),
        out.to_string_lossy().into_owned(),
    ])
}

pub(crate) fn dispatch(action: &str, args: &[String]) -> Result<String, CliError> {
    if action == "publisher" {
        return remote::keyring::dispatch(args);
    }
    let allowed: &[&str] = match action {
        "lock" | "update" => &[],
        "bundle" => &["--out", "--sign-key", "--publisher"],
        "publish" => &["--publisher", "--registry", "--channel"],
        "serve" => &["--dir", "--bind", "--max-requests"],
        "keygen" => &["--private", "--public"],
        "fetch" => &[
            "--from",
            "--trusted-key",
            "--trust-root",
            "--out",
            "--allow-http",
        ],
        "install" => &[
            "--from",
            "--trusted-key",
            "--trust-root",
            "--source",
            "--offline",
            "--allow-http",
        ],
        _ => {
            return Err(CliError::Usage(format!(
                "unknown dependency action `{action}`"
            )))
        }
    };
    let mut options = BTreeMap::new();
    let mut index = 0;
    while index < args.len() {
        let flag = args[index].as_str();
        if !allowed.contains(&flag) || options.contains_key(flag) {
            return Err(CliError::Usage(format!(
                "unknown or repeated deps option `{flag}`"
            )));
        }
        index += 1;
        let value = if matches!(flag, "--offline" | "--allow-http") {
            ""
        } else {
            let value = args
                .get(index)
                .filter(|value| !value.starts_with("--"))
                .ok_or_else(|| CliError::Usage(format!("`{flag}` requires a value")))?;
            index += 1;
            value.as_str()
        };
        options.insert(flag, value);
    }
    let required = |flag: &str| {
        options
            .get(flag)
            .copied()
            .ok_or_else(|| CliError::Usage(format!("`qi deps {action}` requires `{flag}`")))
    };
    if options.contains_key("--trusted-key") && options.contains_key("--trust-root") {
        return Err(CliError::Usage(
            "choose exactly one of --trusted-key and --trust-root".into(),
        ));
    }
    if options.contains_key("--source")
        && !(options.contains_key("--offline") && options.contains_key("--trust-root"))
    {
        return Err(CliError::Usage(
            "--source applies to offline --trust-root installation".into(),
        ));
    }
    let trust = || -> Result<&str, CliError> {
        options
            .get("--trust-root")
            .copied()
            .map(Ok)
            .unwrap_or_else(|| required("--trusted-key"))
    };
    match action {
        "lock" => lock(false),
        "update" => lock(true),
        "bundle" if options.contains_key("--publisher") => {
            if options.contains_key("--sign-key") {
                return Err(CliError::Usage("choose --publisher or --sign-key".into()));
            }
            remote::keyring::bundle(
                Path::new(required("--publisher")?),
                Path::new(required("--out")?),
            )
        }
        "bundle" => match options.get("--sign-key") {
            Some(key) => bundle_with_signature(Path::new(required("--out")?), Some(Path::new(key))),
            None => bundle(Path::new(required("--out")?)),
        },
        "publish" => remote::registry::publish(
            Path::new(required("--publisher")?),
            Path::new(required("--registry")?),
            options.get("--channel").copied().unwrap_or("default"),
        ),
        "serve" => {
            let max_requests = match options.get("--max-requests") {
                Some(raw) => Some(raw.parse::<usize>().map_err(|_| {
                    CliError::Usage("`--max-requests` must be a non-negative integer".into())
                })?),
                None => None,
            };
            remote::registry::serve(
                Path::new(required("--dir")?),
                options.get("--bind").copied().unwrap_or("127.0.0.1:7878"),
                max_requests,
            )
        }
        "keygen" => remote::keygen(
            Path::new(required("--private")?),
            Path::new(required("--public")?),
        ),
        "fetch" => remote::fetch(
            required("--from")?,
            Path::new(trust()?),
            Path::new(required("--out")?),
            options.contains_key("--allow-http"),
            options.contains_key("--trust-root"),
        ),
        "install" if options.contains_key("--offline") => {
            if options.contains_key("--allow-http") {
                return Err(CliError::Usage(
                    "`--allow-http` does not apply to offline installation".into(),
                ));
            }
            let bundle = Path::new(required("--from")?);
            if let Some(key) = options.get("--trust-root") {
                remote::install_root_offline(bundle, Path::new(key), required("--source")?)
            } else if let Some(key) = options.get("--trusted-key") {
                install_offline_signed(bundle, Path::new(key))
            } else {
                install_offline(bundle)
            }
        }
        "install" => remote::install(
            required("--from")?,
            Path::new(trust()?),
            options.contains_key("--allow-http"),
            options.contains_key("--trust-root"),
        ),
        _ => unreachable!(),
    }
}
