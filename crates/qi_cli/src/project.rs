//! Manifest parsing and deterministic local package source discovery.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use lyi_diagnostics::SourceMap;
use qi_frontend::QiSourceFile;

use crate::{dependencies, CliError, LoadedProject, LoadedSource};

pub(crate) struct Package {
    pub name: String,
    pub sources: Vec<QiSourceFile>,
    pub own_paths: Vec<PathBuf>,
    pub manifests: Vec<(String, String)>,
    pub physical_paths: BTreeMap<String, PathBuf>,
    pub has_explicit_qi_std: bool,
}

fn problem(message: impl Into<String>) -> CliError {
    CliError::InvalidProject(message.into())
}

fn manifest(root: &Path) -> Result<(toml::Table, String), CliError> {
    let path = root.join("qi.toml");
    let text = fs::read_to_string(&path)
        .map_err(|error| problem(format!("cannot read `{}`: {error}", path.display())))?;
    let table = text
        .parse::<toml::Table>()
        .map_err(|error| problem(format!("invalid manifest `{}`: {error}", path.display())))?;
    Ok((table, text))
}

fn alias_valid(alias: &str) -> bool {
    let mut chars = alias.chars();
    chars
        .next()
        .is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Recursive discovery refuses symlinks that escape the declared package root.
/// Explicit dependency paths themselves may point to neighbouring packages.
pub(crate) fn source_paths(root: &Path, directory: &Path) -> Result<Vec<PathBuf>, CliError> {
    fn visit(
        root: &Path,
        directory: &Path,
        seen: &mut BTreeSet<PathBuf>,
        paths: &mut Vec<PathBuf>,
        depth: usize,
    ) -> Result<(), CliError> {
        if depth > 64 || seen.len() >= 4096 {
            return Err(problem(
                "source discovery exceeds 64 levels or 4096 directories",
            ));
        }
        let resolved = fs::canonicalize(directory)
            .map_err(|error| problem(format!("cannot read `{}`: {error}", directory.display())))?;
        if !resolved.starts_with(root) {
            return Err(problem(format!(
                "source path `{}` leaves declared package `{}`",
                directory.display(),
                root.display()
            )));
        }
        if !seen.insert(resolved) {
            return Err(problem(format!(
                "source directory cycle at `{}`",
                directory.display()
            )));
        }
        let mut entries = Vec::new();
        for entry in fs::read_dir(directory)
            .map_err(|error| problem(format!("cannot list `{}`: {error}", directory.display())))?
        {
            if entries.len() >= 16384 {
                return Err(problem("source directory exceeds 16384 entries"));
            }
            entries.push(entry.map_err(|error| {
                problem(format!("cannot read source directory entry: {error}"))
            })?);
        }
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            let resolved = fs::canonicalize(&path).map_err(|error| {
                problem(format!("cannot resolve `{}`: {error}", path.display()))
            })?;
            if !resolved.starts_with(root) {
                return Err(problem(format!(
                    "source path `{}` leaves declared package `{}`",
                    path.display(),
                    root.display()
                )));
            }
            if resolved.is_dir() {
                visit(root, &path, seen, paths, depth + 1)?;
            } else if path.extension().is_some_and(|extension| extension == "qi") {
                if paths.len() >= 4096 {
                    return Err(problem("package exceeds 4096 source files"));
                }
                paths.push(path);
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    visit(root, directory, &mut BTreeSet::new(), &mut paths, 0)?;
    paths.sort();
    Ok(paths)
}

struct Resolver {
    locked_roots: Option<BTreeMap<String, PathBuf>>,
    locked_contents: BTreeMap<String, dependencies::Snapshot>,
    locked_root_manifest: Option<String>,
    active: Vec<PathBuf>,
    aliases: BTreeMap<String, PathBuf>,
    packages: BTreeSet<(PathBuf, String)>,
    sources: Vec<QiSourceFile>,
    manifests: Vec<(String, String)>,
    physical_paths: BTreeMap<String, PathBuf>,
}

impl Resolver {
    fn package(
        &mut self,
        root: PathBuf,
        alias: Option<&str>,
    ) -> Result<(String, Vec<PathBuf>), CliError> {
        if self.active.contains(&root) {
            let mut cycle = self
                .active
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>();
            cycle.push(root.display().to_string());
            return Err(problem(format!(
                "local dependency cycle: {}",
                cycle.join(" -> ")
            )));
        }
        if let Some(alias) = alias {
            if let Some(previous) = self.aliases.get(alias) {
                if previous != &root {
                    return Err(problem(format!(
                        "dependency alias `{alias}` names both `{}` and `{}`",
                        previous.display(),
                        root.display()
                    )));
                }
            }
            if !self.packages.insert((root.clone(), alias.to_owned())) {
                return Ok((alias.to_owned(), Vec::new()));
            }
            self.aliases.insert(alias.to_owned(), root.clone());
            if !root.join("src/lib.qi").is_file() {
                return Err(problem(format!(
                    "dependency `{alias}` needs `{}/src/lib.qi`",
                    root.display()
                )));
            }
        }
        let locked_text = match alias {
            Some(alias) => self
                .locked_contents
                .get(alias)
                .map(|contents| {
                    String::from_utf8(contents["qi.toml"].clone())
                        .map_err(|error| problem(error.to_string()))
                })
                .transpose()?,
            None => self.locked_root_manifest.clone(),
        };
        let (manifest, manifest_text) = match locked_text {
            Some(text) => (
                text.parse::<toml::Table>()
                    .map_err(|error| problem(error.to_string()))?,
                text,
            ),
            None => manifest(&root)?,
        };
        let manifest_name = alias
            .map(|alias| format!("deps/{alias}/qi.toml"))
            .unwrap_or_else(|| "qi.toml".to_owned());
        self.manifests.push((manifest_name, manifest_text));
        let project = manifest
            .get("project")
            .and_then(toml::Value::as_table)
            .ok_or_else(|| problem(format!("`{}/qi.toml` needs [project]", root.display())))?;
        let name = project
            .get("name")
            .and_then(toml::Value::as_str)
            .filter(|name| crate::is_valid_project_name(name))
            .ok_or_else(|| {
                problem(format!(
                    "`{}/qi.toml` needs a valid project.name",
                    root.display()
                ))
            })?
            .to_owned();
        self.active.push(root.clone());
        if let Some(dependencies) = manifest.get("dependencies") {
            let dependencies = dependencies
                .as_table()
                .ok_or_else(|| problem("[dependencies] must be a table"))?;
            for (dependency_alias, declaration) in dependencies {
                if !alias_valid(dependency_alias) {
                    return Err(problem(format!("invalid dependency alias `{dependency_alias}`; expected an ASCII identifier")));
                }
                let resolved = match &self.locked_roots {
                    Some(roots) => roots.get(dependency_alias).cloned().ok_or_else(|| {
                        problem(format!(
                            "qi.lock is missing dependency `{dependency_alias}`"
                        ))
                    })?,
                    None => dependencies::unlocked_path(&root, dependency_alias, declaration)?,
                };
                self.package(resolved, Some(dependency_alias))?;
            }
        }
        let locked_contents = alias.and_then(|alias| self.locked_contents.get(alias));
        let paths = match locked_contents {
            Some(contents) => contents
                .keys()
                .filter(|path| path.as_str() != "qi.toml")
                .map(|relative| root.join(relative))
                .collect(),
            None => source_paths(&root, &root.join("src"))?,
        };
        if paths.is_empty() {
            return Err(problem(format!(
                "`{}/src` contains no `.qi` files",
                root.display()
            )));
        }
        for path in &paths {
            let relative = path
                .strip_prefix(&root)
                .map_err(|error| problem(error.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            // Libraries have an explicit lib.qi entry. An accidental application
            // source receives a diagnostic instead of being silently discarded.
            if alias.is_some() && relative == "src/main.qi" {
                return Err(problem(format!(
                    "dependency `{}` contains src/main.qi; libraries use src/lib.qi",
                    alias.unwrap()
                )));
            }
            let source_name = match alias {
                Some(alias) => format!("deps/{alias}/{relative}"),
                None => relative.clone(),
            };
            let text = match locked_contents {
                Some(contents) => {
                    String::from_utf8(contents[&relative].clone()).map_err(|error| {
                        problem(format!("invalid UTF-8 in `{}`: {error}", path.display()))
                    })?
                }
                None => fs::read_to_string(path).map_err(|error| {
                    problem(format!("cannot read `{}`: {error}", path.display()))
                })?,
            };
            if text.len() > u32::MAX as usize {
                return Err(problem(format!(
                    "source `{source_name}` exceeds the source-span byte range"
                )));
            }
            self.physical_paths
                .insert(source_name.clone(), path.clone());
            self.sources.push(QiSourceFile {
                name: source_name,
                text,
            });
        }
        self.active.pop();
        Ok((name, paths))
    }
}

pub(crate) fn load(root: &Path) -> Result<Package, CliError> {
    let root = fs::canonicalize(root)
        .map_err(|error| problem(format!("cannot resolve project root: {error}")))?;
    let locked = dependencies::load_lock(&root)?;
    let lock_text = locked.as_ref().map(|graph| graph.text.clone());
    let locked_root_manifest = locked.as_ref().map(|graph| graph.root_manifest.clone());
    let locked_contents = locked
        .as_ref()
        .map(|graph| graph.contents.clone())
        .unwrap_or_default();
    let mut resolver = Resolver {
        locked_roots: locked.map(|graph| graph.roots),
        locked_contents,
        locked_root_manifest,
        active: Vec::new(),
        aliases: BTreeMap::new(),
        packages: BTreeSet::new(),
        sources: Vec::new(),
        manifests: Vec::new(),
        physical_paths: BTreeMap::new(),
    };
    let (name, own_paths) = resolver.package(root, None)?;
    if let Some(text) = lock_text {
        resolver.manifests.push(("qi.lock".to_owned(), text));
    }
    let has_explicit_qi_std = name == "qi_std"
        || resolver
            .sources
            .iter()
            .any(|file| file.name.starts_with("deps/qi_std/"));
    if !has_explicit_qi_std {
        resolver.sources = qi_host_sdk::stdlib::attach_qi_std(
            &resolver.sources,
            qi_host_sdk::StdAttachmentMode::Auto,
        );
    }
    resolver
        .sources
        .sort_by(|left, right| left.name.cmp(&right.name));
    resolver
        .manifests
        .sort_by(|left, right| left.0.cmp(&right.0));
    Ok(Package {
        name,
        sources: resolver.sources,
        own_paths,
        manifests: resolver.manifests,
        physical_paths: resolver.physical_paths,
        has_explicit_qi_std,
    })
}

pub(crate) fn register(files: Vec<QiSourceFile>) -> LoadedProject {
    let mut map = SourceMap::new();
    let sources = files
        .into_iter()
        .map(|file| {
            let source_id = map.add_source(file.name.clone(), file.text.clone());
            LoadedSource { file, source_id }
        })
        .collect();
    LoadedProject { sources, map }
}
