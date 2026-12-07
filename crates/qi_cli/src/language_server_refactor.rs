//! Immutable source snapshots and binding-preserving editor refactorings.

use super::*;
use qi_frontend::{SourceDefinition, SourceImportAlias, SourceNavigation};

pub(super) type QueryResult = Result<Value, (i64, &'static str)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Token {
    file: usize,
    start: u32,
    end: u32,
}

struct Source {
    path: PathBuf,
    uri: String,
    version: Option<i64>,
    editable: bool,
    lines: Vec<usize>,
}

pub(super) struct Snapshot {
    root: PathBuf,
    documents: BTreeMap<PathBuf, Arc<Document>>,
    manifests: Vec<(String, String)>,
    files: Vec<QiSourceFile>,
    ids: Vec<SourceId>,
    sources: Vec<Source>,
    by_path: BTreeMap<PathBuf, usize>,
    bindings: BTreeMap<Token, BTreeSet<Token>>,
    occurrences: Vec<Vec<Token>>,
    references: BTreeMap<Token, Vec<Token>>,
    implicit_aliases: BTreeMap<Token, u32>,
    member_declarations: BTreeSet<Token>,
    uncertain_member_names: BTreeSet<String>,
    valid: bool,
}

fn bindings(
    definitions: &[SourceDefinition],
    ids: &[SourceId],
    files: &[QiSourceFile],
    control: &dyn CompileControl,
) -> Option<BTreeMap<Token, BTreeSet<Token>>> {
    let ids: HashMap<_, _> = ids
        .iter()
        .copied()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let token = |span: lyi_diagnostics::Span| {
        let file = *ids.get(&span.source_id())?;
        let text = files[file]
            .text
            .get(span.start() as usize..span.end() as usize)?;
        if text.is_empty()
            || !text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return None;
        }
        Some(Token {
            file,
            start: span.start(),
            end: span.end(),
        })
    };
    let mut graph: BTreeMap<Token, BTreeSet<Token>> = BTreeMap::new();
    for definition in definitions {
        control.observe(1).ok()?;
        if let (Some(occurrence), Some(declaration)) =
            (token(definition.occurrence), token(definition.declaration))
        {
            graph.entry(occurrence).or_default().insert(declaration);
        }
    }
    Some(graph)
}

impl Snapshot {
    pub(super) fn new(
        root: &Path,
        files: Vec<QiSourceFile>,
        ids: Vec<SourceId>,
        paths: &BTreeMap<String, PathBuf>,
        documents: &BTreeMap<PathBuf, Arc<Document>>,
        manifests: &[(String, String)],
        navigation: SourceNavigation,
        valid: bool,
        control: &dyn CompileControl,
    ) -> Option<Self> {
        let graph = bindings(&navigation.definitions, &ids, &files, control)?;
        let valid = valid && navigation.complete;
        let source_ids: HashMap<_, _> = ids
            .iter()
            .copied()
            .enumerate()
            .map(|(file, id)| (id, file))
            .collect();
        let token = |span: lyi_diagnostics::Span| {
            Some(Token {
                file: *source_ids.get(&span.source_id())?,
                start: span.start(),
                end: span.end(),
            })
        };
        let member_declarations = navigation
            .member_declarations
            .iter()
            .copied()
            .filter_map(token)
            .collect();
        let mut uncertain_member_names = BTreeSet::new();
        for span in &navigation.members {
            control.observe(1).ok()?;
            if let Some(member) = token(*span) {
                if !graph.contains_key(&member) {
                    uncertain_member_names.insert(
                        files[member.file]
                            .text
                            .get(member.start as usize..member.end as usize)?
                            .to_owned(),
                    );
                }
            }
        }
        let root = normalize_path(root);
        let editable_root = root.join("src");
        let mut by_path = BTreeMap::new();
        let mut sources = Vec::new();
        for (index, file) in files.iter().enumerate() {
            control.observe(1).ok()?;
            let (path, uri, version, editable) = match paths.get(&file.name) {
                Some(p) => {
                    let normalized = normalize_path(p);
                    let document = documents.get(&normalized);
                    let uri = document
                        .map(|document| document.uri.clone())
                        .unwrap_or_else(|| file_uri(&normalized));
                    let version = document.map(|document| document.version);
                    let editable = !file.name.starts_with("deps/")
                        && (normalized.starts_with(&editable_root) || document.is_some());
                    (normalized, uri, version, editable)
                }
                None if file.name.starts_with("deps/qi_std/") => (
                    PathBuf::from(&file.name),
                    format!("qi-std:///{}", file.name),
                    None,
                    false,
                ),
                None => return None,
            };
            by_path.insert(path.clone(), index);
            sources.push(Source {
                uri,
                version,
                editable,
                path,
                lines: SourcePositions::new(&file.text).lines,
            });
        }
        let mut occurrences = vec![Vec::new(); files.len()];
        let mut references: BTreeMap<Token, Vec<Token>> = BTreeMap::new();
        for (occurrence, declarations) in &graph {
            control.observe(1).ok()?;
            occurrences[occurrence.file].push(*occurrence);
            for declaration in declarations {
                references
                    .entry(*declaration)
                    .or_default()
                    .push(*occurrence);
            }
        }
        let mut implicit_aliases = BTreeMap::new();
        for SourceImportAlias {
            declaration,
            module,
            implicit,
        } in navigation.imports
        {
            if implicit {
                if let Some(file) = ids.iter().position(|id| *id == declaration.source_id()) {
                    implicit_aliases.insert(
                        Token {
                            file,
                            start: declaration.start(),
                            end: declaration.end(),
                        },
                        module.end(),
                    );
                }
            }
        }
        Some(Self {
            root,
            documents: documents.clone(),
            manifests: manifests.to_vec(),
            files,
            ids,
            sources,
            by_path,
            bindings: graph,
            occurrences,
            references,
            implicit_aliases,
            member_declarations,
            uncertain_member_names,
            valid,
        })
    }

    fn selected(&self, path: &Path, at: usize) -> Option<(Token, Token)> {
        let file = *self.by_path.get(path)?;
        let occurrences = &self.occurrences[file];
        let end = occurrences.partition_point(|token| token.start as usize <= at);
        let occurrence = occurrences.get(end.checked_sub(1)?)?;
        if at > occurrence.end as usize {
            return None;
        }
        let declarations = self.bindings.get(occurrence)?;
        if declarations.len() != 1 {
            return None;
        }
        Some((*occurrence, *declarations.first()?))
    }

    fn range(&self, token: Token) -> Value {
        let source = &self.sources[token.file];
        let text = &self.files[token.file].text;
        json!({
            "start": SourcePositions::position_in(text, &source.lines, token.start as usize),
            "end": SourcePositions::position_in(text, &source.lines, token.end as usize),
        })
    }

    fn location(&self, token: Token) -> Value {
        json!({"uri": self.sources[token.file].uri, "range": self.range(token)})
    }

    fn writable(&self, declaration: Token) -> bool {
        !self.uncertain(declaration)
            && self.sources[declaration.file].editable
            && self.references.get(&declaration).is_some_and(|references| {
                references.iter().all(|occurrence| {
                    self.sources[occurrence.file].editable && self.bindings[occurrence].len() == 1
                })
            })
    }

    fn uncertain(&self, declaration: Token) -> bool {
        self.member_declarations.contains(&declaration)
            && self.uncertain_member_names.contains(
                &self.files[declaration.file].text
                    [declaration.start as usize..declaration.end as usize],
            )
    }

    fn validate_project_sources(
        &self,
        control: &dyn CompileControl,
    ) -> Result<(), (i64, &'static str)> {
        control
            .observe(0)
            .map_err(|_| (-32800, "request cancelled"))?;
        let current = load_project_sources(&self.root, &self.documents);
        control
            .observe(0)
            .map_err(|_| (-32800, "request cancelled"))?;
        let current =
            current.map_err(|_| (-32801, "the project source graph changed after analysis"))?;
        if current.manifests != self.manifests || current.sources.len() != self.files.len() {
            return Err((-32801, "the project source graph changed after analysis"));
        }
        for (index, (file, previous)) in current.sources.iter().zip(&self.files).enumerate() {
            control
                .observe(1)
                .map_err(|_| (-32800, "request cancelled"))?;
            if file.name != previous.name
                || file.text != previous.text
                || current
                    .physical_paths
                    .get(&file.name)
                    .map(|path| normalize_path(path))
                    .as_ref()
                    != Some(&self.sources[index].path)
            {
                return Err((-32801, "the project source graph changed after analysis"));
            }
        }
        Ok(())
    }

    pub(super) fn request(
        &self,
        method: &str,
        path: &Path,
        at: usize,
        params: &Value,
        control: &dyn CompileControl,
    ) -> QueryResult {
        self.validate_project_sources(control)?;
        if !self.valid {
            return Err((
                -32803,
                "references and rename require a complete checked source snapshot",
            ));
        }
        let selected = self.selected(path, at);
        let result = (|| match method {
            "textDocument/references" => {
                let Some((_, declaration)) = selected else {
                    return Ok(json!([]));
                };
                if self.uncertain(declaration) {
                    return Err((-32803, "member references require concrete checked bindings for uninstantiated templates"));
                }
                let include = params["context"]["includeDeclaration"]
                    .as_bool()
                    .unwrap_or(false);
                let mut locations = Vec::new();
                for occurrence in &self.references[&declaration] {
                    control
                        .observe(1)
                        .map_err(|_| (-32800, "request cancelled"))?;
                    if include || *occurrence != declaration {
                        locations.push(self.location(*occurrence));
                    }
                }
                Ok(Value::Array(locations))
            }
            "textDocument/prepareRename" => {
                let Some((occurrence, declaration)) = selected else {
                    return Ok(Value::Null);
                };
                if !self.writable(declaration) {
                    return Ok(Value::Null);
                }
                Ok(
                    json!({"range": self.range(occurrence), "placeholder": &self.files[occurrence.file].text[occurrence.start as usize..occurrence.end as usize]}),
                )
            }
            "textDocument/rename" => {
                let (_, declaration) = selected.ok_or((
                    -32803,
                    "the selected token has no unique checked source binding",
                ))?;
                self.rename(declaration, params, control)
            }
            _ => Err((-32601, "method is not supported")),
        })()?;
        self.validate_project_sources(control)?;
        if serde_json::to_vec(&result).map_or(true, |bytes| bytes.len() > MAX_BODY - 1024) {
            return Err((-32803, "editor result exceeds the response size limit"));
        }
        Ok(result)
    }

    fn rename(
        &self,
        declaration: Token,
        params: &Value,
        control: &dyn CompileControl,
    ) -> QueryResult {
        if self.uncertain(declaration) {
            return Err((
                -32803,
                "member rename requires concrete checked bindings for uninstantiated templates",
            ));
        }
        if !self.writable(declaration) {
            return Err((
                -32803,
                "rename would edit dependency sources or an ambiguous source binding",
            ));
        }
        let name = params["newName"]
            .as_str()
            .ok_or((-32602, "newName must be a Qi identifier"))?;
        let tokens = lexer::lex(SourceId::new(0), name)
            .map_err(|_| (-32602, "newName must be a Qi identifier"))?;
        if tokens.len() != 2
            || !matches!(&tokens[0].kind, lexer::TokenKind::Ident(value) if value == name)
            || tokens[0].span.start() != 0
            || tokens[0].span.end() as usize != name.len()
        {
            return Err((-32602, "newName must be a Qi identifier"));
        }
        let previous = &self.files[declaration.file].text
            [declaration.start as usize..declaration.end as usize];
        if name == previous {
            return Ok(json!({"documentChanges": []}));
        }
        let mut changes: Vec<Vec<Change>> = vec![Vec::new(); self.files.len()];
        let implicit = self.implicit_aliases.get(&declaration).copied();
        for occurrence in &self.references[&declaration] {
            control
                .observe(1)
                .map_err(|_| (-32800, "request cancelled"))?;
            let change = if *occurrence == declaration {
                implicit.map(|end| Change {
                    start: end,
                    end,
                    text: format!(" as {name}"),
                })
            } else {
                None
            };
            changes[occurrence.file].push(change.unwrap_or_else(|| Change {
                start: occurrence.start,
                end: occurrence.end,
                text: name.to_owned(),
            }));
        }
        for edits in &mut changes {
            edits.sort_by_key(|edit| edit.start);
            if edits.windows(2).any(|pair| pair[0].end > pair[1].start) {
                return Err((-32803, "rename contains overlapping source edits"));
            }
        }
        let mut candidate = self.files.clone();
        for (file, edits) in candidate.iter_mut().zip(&changes) {
            if edits.is_empty() {
                continue;
            }
            let mut text = String::with_capacity(file.text.len());
            let mut cursor = 0;
            for edit in edits {
                control
                    .observe(1)
                    .map_err(|_| (-32800, "request cancelled"))?;
                text.push_str(&file.text[cursor..edit.start as usize]);
                text.push_str(&edit.text);
                cursor = edit.end as usize;
            }
            text.push_str(&file.text[cursor..]);
            file.text = text;
        }
        let (analysis, navigation) =
            analyze_with_navigation_controlled(&candidate, &self.ids, control);
        match analysis {
            Err(ControlledCompileError::Abort(_)) => return Err((-32800, "request cancelled")),
            Err(ControlledCompileError::Diagnostics(_)) => {
                return Err((
                    -32803,
                    "rename would introduce a compiler error or a declaration conflict",
                ))
            }
            Ok(_) => {}
        }
        if !navigation.complete {
            return Err((-32803, "rename would leave unresolved source bindings"));
        }
        let new_bindings = bindings(&navigation.definitions, &self.ids, &candidate, control)
            .ok_or((-32800, "request cancelled"))?;
        let shifts: Vec<Vec<i64>> = changes
            .iter()
            .map(|edits| {
                let mut offsets = vec![0];
                for edit in edits {
                    offsets.push(offsets.last().unwrap() + edit.delta());
                }
                offsets
            })
            .collect();
        let remap = |token: Token| -> Option<Token> {
            let edits = &changes[token.file];
            if token == declaration {
                if let Some(end) = implicit {
                    let shift = shifts[token.file][edits.partition_point(|edit| edit.start < end)];
                    let start = u32::try_from(end as i64 + shift + 4).ok()?;
                    return Some(Token {
                        start,
                        end: start.checked_add(u32::try_from(name.len()).ok()?)?,
                        ..token
                    });
                }
            }
            let index = edits.partition_point(|edit| edit.end <= token.start);
            let shift = shifts[token.file][index];
            if let Some(edit) = edits.get(index) {
                if edit.start < token.end {
                    if edit.start != token.start || edit.end != token.end {
                        return None;
                    }
                    let start = u32::try_from(token.start as i64 + shift).ok()?;
                    return Some(Token {
                        start,
                        end: start.checked_add(u32::try_from(edit.text.len()).ok()?)?,
                        ..token
                    });
                }
            }
            Some(Token {
                start: u32::try_from(token.start as i64 + shift).ok()?,
                end: u32::try_from(token.end as i64 + shift).ok()?,
                ..token
            })
        };
        let mut expected: BTreeMap<Token, BTreeSet<Token>> = BTreeMap::new();
        for (occurrence, declarations) in &self.bindings {
            control
                .observe(1)
                .map_err(|_| (-32800, "request cancelled"))?;
            let occurrence = remap(*occurrence)
                .ok_or((-32803, "rename cannot preserve source binding positions"))?;
            for target in declarations {
                let target = remap(*target)
                    .ok_or((-32803, "rename cannot preserve declaration positions"))?;
                expected.entry(occurrence).or_default().insert(target);
            }
        }
        if expected != new_bindings {
            return Err((
                -32803,
                "rename would change the binding of an existing source occurrence",
            ));
        }
        let mut documents = Vec::new();
        for (file, edits) in changes
            .iter()
            .enumerate()
            .filter(|(_, edits)| !edits.is_empty())
        {
            control
                .observe(1)
                .map_err(|_| (-32800, "request cancelled"))?;
            let source = &self.sources[file];
            let text_edits: Vec<_> = edits.iter().map(|edit| json!({"range": self.range(Token { file, start: edit.start, end: edit.end }), "newText": edit.text})).collect();
            documents.push(json!({"textDocument": {"uri": source.uri, "version": source.version}, "edits": text_edits}));
        }
        Ok(json!({"documentChanges": documents}))
    }
}

#[derive(Clone)]
struct Change {
    start: u32,
    end: u32,
    text: String,
}

impl Change {
    fn delta(&self) -> i64 {
        self.text.len() as i64 - (self.end - self.start) as i64
    }
}
