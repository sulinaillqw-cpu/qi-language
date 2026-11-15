//! Manifest parsing and deterministic local package source discovery.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use lyi_diagnostics::SourceMap;
use qi_frontend::QiSourceFile;

use crate::{CliError, LoadedProject, LoadedSource};

pub(crate) struct Package {
    pub name: String,
    pub sources: Vec<QiSourceFile>,
    pub own_paths: Vec<PathBuf>,
    pub manifests: Vec<(String, String)>,
    pub physical_paths: BTreeMap<String, PathBuf>,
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
    ) -> Result<(), CliError> {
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
        let mut entries = fs::read_dir(directory)
            .map_err(|error| problem(format!("cannot list `{}`: {error}", directory.display())))?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| problem(format!("cannot read source directory entry: {error}")))?;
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
                visit(root, &path, seen, paths)?;
            } else if path.extension().is_some_and(|extension| extension == "qi") {
                paths.push(path);
            }
        }
        Ok(())
    }
    let mut paths = Vec::new();
    visit(root, directory, &mut BTreeSet::new(), &mut paths)?;
    paths.sort();
    Ok(paths)
}

struct Resolver {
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
        let (manifest, manifest_text) = manifest(&root)?;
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
                let declaration = declaration.as_table().ok_or_else(|| {
                    problem(format!(
                        "dependency `{dependency_alias}` needs {{ path = \"...\" }}"
                    ))
                })?;
                if declaration.len() != 1 || !declaration.contains_key("path") {
                    return Err(problem(format!(
                        "dependency `{dependency_alias}` supports exactly one local `path` field"
                    )));
                }
                let path = declaration["path"]
                    .as_str()
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| {
                        problem(format!(
                            "dependency `{dependency_alias}` path must be nonempty text"
                        ))
                    })?;
                let path = root.join(path);
                let resolved = fs::canonicalize(&path).map_err(|error| {
                    problem(format!(
                        "cannot resolve dependency `{dependency_alias}` at `{}`: {error}",
                        path.display()
                    ))
                })?;
                self.package(resolved, Some(dependency_alias))?;
            }
        }
        let paths = source_paths(&root, &root.join("src"))?;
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
                None => relative,
            };
            let text = fs::read_to_string(path)
                .map_err(|error| problem(format!("cannot read `{}`: {error}", path.display())))?;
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
    let mut resolver = Resolver {
        active: Vec::new(),
        aliases: BTreeMap::new(),
        packages: BTreeSet::new(),
        sources: Vec::new(),
        manifests: Vec::new(),
        physical_paths: BTreeMap::new(),
    };
    let (name, own_paths) = resolver.package(root, None)?;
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
