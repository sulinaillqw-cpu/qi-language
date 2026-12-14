#![forbid(unsafe_code)]

//! qi_frontend: the complete Qi Language syntax frontend.
//!
//! Responsibility split (shared-VM architecture):
//! - this crate owns everything source-shaped: lexing, parsing, semantic
//!   checks, qi diagnostics (`QI####`);
//! - the lyi workspace owns everything value-shaped: typed IR, bytecode,
//!   execution (`lyi_hir`, `lyi_bytecode`, `lyi_vm`).
//!
//! Entry point: [`analyze`] turns checked source files into a
//! `lyi_hir::TypedProgram` that `lyi_bytecode::lower_typed_program` consumes
//! unchanged. qi never emits bytecode itself.
//!
//! Sources may declare `module geometry.model` and `import geometry.model as
//! model`. The caller supplies all project/dependency sources. Namespace-owned
//! nominal declarations use [`schema_type_name`] to fit the shared schema's
//! identifier contract. Direct legacy files retain their flat declaration names.

pub mod ast;
pub mod dce;
pub mod lexer;
pub mod parser;
pub mod sema;

use lyi_diagnostics::{Diagnostic, SourceId};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

use ast::SourceUnit;
pub use dce::{prune_to_entry, DcePolicy};
use lexer::LexError;
use parser::ParseError;
use sema::SemanticError;
pub use sema::{SourceBindingType, SourceDefinition, SourceImportAlias, SourceNavigation};

const PARSE_CACHE_MIN_BYTES: usize = 256;
const PARSE_CACHE_MAX_ENTRIES: usize = 256;

#[derive(Clone)]
struct CachedParsedUnit {
    source_id: SourceId,
    name: String,
    text: String,
    unit: Arc<SourceUnit>,
}

fn parse_cache() -> &'static RwLock<HashMap<(u32, u64, u64), CachedParsedUnit>> {
    static CACHE: OnceLock<RwLock<HashMap<(u32, u64, u64), CachedParsedUnit>>> = OnceLock::new();
    CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Returns the current number of entries in the process-wide parsed AST cache.
pub fn parse_cache_len() -> usize {
    parse_cache()
        .read()
        .map(|guard| guard.len())
        .unwrap_or(0)
}

/// Clears the process-wide parsed AST cache.
pub fn clear_parse_cache() {
    if let Ok(mut guard) = parse_cache().write() {
        guard.clear();
    }
}

/// Pre-parses a slice of source files into the process-wide AST cache so
/// subsequent parallel compilations (such as `qi test` workers) reuse the
/// immutable parsed units without redundant lexing/parsing.
pub fn prewarm_parse_cache(files: &[QiSourceFile], source_ids: &[SourceId]) {
    let entries: Vec<((u32, u64, u64), CachedParsedUnit)> = files
        .iter()
        .zip(source_ids.iter())
        .filter(|(file, _)| file.text.len() >= PARSE_CACHE_MIN_BYTES)
        .filter_map(|(file, source_id)| {
            let key = (
                source_id.raw(),
                fnv1a_64(file.name.as_bytes()),
                fnv1a_64(file.text.as_bytes()),
            );
            if let Ok(guard) = parse_cache().read() {
                if let Some(existing) = guard.get(&key) {
                    if existing.source_id == *source_id
                        && existing.name == file.name
                        && existing.text == file.text
                    {
                        return None;
                    }
                }
            }
            let tokens = lexer::lex_observed(*source_id, &file.text, None).ok()?;
            let unit = parser::parse_observed(*source_id, &file.name, &tokens, None).ok()?;
            Some((
                key,
                CachedParsedUnit {
                    source_id: *source_id,
                    name: file.name.clone(),
                    text: file.text.clone(),
                    unit: Arc::new(unit),
                },
            ))
        })
        .collect();
    if entries.is_empty() {
        return;
    }
    if let Ok(mut guard) = parse_cache().write() {
        if guard.len().saturating_add(entries.len()) >= PARSE_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        for (key, cached) in entries {
            guard.insert(key, cached);
        }
    }
}

/// One input source file, in project-relative path form (`src/main.qi`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QiSourceFile {
    /// Project-relative path; also the shared-IR module path.
    pub name: String,
    /// Full file text.
    pub text: String,
}

/// Stable schema declaration key for a logical source type.
///
/// Pass `Some("geometry.model")` for a namespace-owned `Point`, or `None` for
/// a flat legacy `Point`. Import aliases resolve to the declaring namespace
/// before this conversion. Module and type components must already be valid
/// Qi identifiers. This function encodes names and does not resolve imports.
///
/// The length-prefixed ASCII encoding is visible in serialized schema metadata.
/// Existing artifacts keep their recorded names, including flat legacy names.
/// Loading an artifact never remangles those names, and the encoding requires
/// no additional shared bytecode instruction or format version.
pub fn schema_type_name(namespace: Option<&str>, name: &str) -> String {
    let Some(namespace) = namespace.filter(|namespace| !namespace.is_empty()) else {
        return name.to_owned();
    };
    let mut canonical = String::from("_qi_module");
    for component in namespace.split('.').chain(std::iter::once(name)) {
        canonical.push_str(&format!("_{}_{}", component.len(), component));
    }
    canonical
}

/// Maximum length of a `@repr(c)` fixed-size scalar array `[T; N]`.
pub const MAX_FIXED_ARRAY_LEN: usize = 64;

/// Canonical schema struct name for a fixed-size scalar array `[T; N]`
/// (where `elem` is `"Int"`, `"Float"`, or `"Bool"` and `1 <= len <= 64`).
pub fn fixed_array_struct_name(elem: &str, len: usize) -> String {
    format!("_qi_arr_{elem}_{len}")
}

/// Decodes a canonical fixed-size array struct name (`_qi_arr_<Elem>_<N>`)
/// back into `Some((elem, len))`, or `None` for ordinary user structs.
pub fn decode_fixed_array_struct_name(raw: &str) -> Option<(&'static str, usize)> {
    let rest = raw.strip_prefix("_qi_arr_")?;
    let (elem, len_str) = rest.split_once('_')?;
    let elem_static = match elem {
        "Int" => "Int",
        "Float" => "Float",
        "Bool" => "Bool",
        _ => return None,
    };
    let len = len_str.parse::<usize>().ok()?;
    if (1..=MAX_FIXED_ARRAY_LEN).contains(&len) {
        Some((elem_static, len))
    } else {
        None
    }
}

/// Decodes a [`schema_type_name`] key back into `(Some(module), type_name)`.
/// Returns `(None, raw)` for flat or non-module-encoded names.
pub fn decode_schema_type_name(raw: &str) -> (Option<String>, String) {
    let Some(mut rest) = raw.strip_prefix("_qi_module_") else {
        return (None, raw.to_owned());
    };
    let mut parts: Vec<&str> = Vec::new();
    while !rest.is_empty() {
        let Some((len_str, after_len)) = rest.split_once('_') else {
            return (None, raw.to_owned());
        };
        let Ok(len) = len_str.parse::<usize>() else {
            return (None, raw.to_owned());
        };
        if after_len.len() < len {
            return (None, raw.to_owned());
        }
        parts.push(&after_len[..len]);
        rest = &after_len[len..];
        if !rest.is_empty() {
            let Some(next) = rest.strip_prefix('_') else {
                return (None, raw.to_owned());
            };
            rest = next;
        }
    }
    if parts.len() < 2 {
        return (None, raw.to_owned());
    }
    let type_name = parts.pop().unwrap().to_owned();
    (Some(parts.join(".")), type_name)
}

/// The first host control failure observed during cooperative compilation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompileAbort {
    Cancelled,
    DeadlineExceeded,
    WorkExceeded,
    ArithmeticOverflow,
}

/// Charges one visit or scanned byte to the host's compilation budget.
pub trait CompileControl {
    fn observe(&self, work: u64) -> Result<(), CompileAbort>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlledCompileError {
    Diagnostics(Vec<Diagnostic>),
    Abort(CompileAbort),
}

/// Analyzes a whole project (all `src/*.qi` files) into shared typed IR.
///
/// The CLI builds the `SourceMap` and hands in the aligned `SourceId`s so
/// later diagnostic rendering can quote exact source lines. All lexical and
/// syntax diagnostics across files are collected before semantic analysis
/// runs; semantic analysis reports its first error.
pub fn analyze(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
) -> Result<lyi_hir::TypedProgram, Vec<Diagnostic>> {
    analyze_with_source_function_count(files, source_ids).map(|(program, _)| program)
}

/// Analyzes once and also returns the number of source declarations.
///
/// The shared typed program can contain additional internal comparison
/// functions. Hosts reporting project statistics should use this count
/// instead of exposing compiler-generated functions as user declarations.
pub fn analyze_with_source_function_count(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    analyze_profile_indexed(files, source_ids, false, None, None, DcePolicy::PruneQiStd)
}

/// Analyzes a project with an explicit [`DcePolicy`] (`None`, `PruneQiStd`, or `EntryOnly`),
/// returning the typed program and the original source declaration count.
pub fn analyze_with_dce(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    dce: DcePolicy,
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    analyze_profile_indexed_compat(files, source_ids, false, None, None, dce, true)
}

/// Analyzes a project with explicit [`DcePolicy`] and v16/v17 `.rodata_tbl` Auto-AC toggle.
/// Pass `emit_rodata_ac = false` when targeting `.lybc v16` (`--artifact-version 16`).
pub fn analyze_with_dce_and_compat(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    dce: DcePolicy,
    emit_rodata_ac: bool,
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    analyze_profile_indexed_compat(files, source_ids, false, None, None, dce, emit_rodata_ac)
}

/// Performs ordinary analysis and records exact source binding resolutions.
/// Resolutions observed before a semantic error remain available to editors.
pub fn analyze_with_definitions(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
) -> (
    Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>>,
    Vec<SourceDefinition>,
) {
    let definitions = sema::DefinitionIndex::default();
    let result = analyze_profile_indexed(
        files,
        source_ids,
        false,
        None,
        Some(&definitions),
        DcePolicy::None,
    );
    (result, definitions.into_definitions())
}

/// Source syntax retained for editor indexing even when a body is incomplete.
pub struct SourceSyntax {
    pub tokens: Vec<lexer::Token>,
    pub unit: Result<SourceUnit, parser::ParseError>,
}

/// Lexes and parses one source under the caller's cooperative control.
pub fn syntax_controlled(
    source: SourceId,
    path: &str,
    text: &str,
    control: &dyn CompileControl,
) -> Result<SourceSyntax, ControlledCompileError> {
    with_compile_control(control, |observe| {
        let tokens = lexer::lex_observed(source, text, Some(observe))
            .map_err(|error| vec![lex_diagnostic(&error)])?;
        let unit = parser::parse_observed(source, path, &tokens, Some(observe));
        Ok(SourceSyntax { tokens, unit })
    })
}

fn with_compile_control<T>(
    control: &dyn CompileControl,
    run: impl FnOnce(&dyn Fn(u64) -> bool) -> Result<T, Vec<Diagnostic>>,
) -> Result<T, ControlledCompileError> {
    let first_abort = Cell::new(None);
    let observe = |work| {
        if first_abort.get().is_some() {
            return false;
        }
        match control.observe(work) {
            Ok(()) => true,
            Err(abort) => {
                first_abort.set(Some(abort));
                false
            }
        }
    };
    let result = run(&observe);
    if let Some(abort) = first_abort.get() {
        return Err(ControlledCompileError::Abort(abort));
    }
    result.map_err(ControlledCompileError::Diagnostics)
}

/// Editor analysis sharing the host's cancellation control. Controlled parsing
/// and semantic traversal use the existing 128-level recursion boundary.
pub fn analyze_with_definitions_controlled(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    control: &dyn CompileControl,
) -> (
    Result<(lyi_hir::TypedProgram, usize), ControlledCompileError>,
    Vec<SourceDefinition>,
) {
    let (result, navigation) = analyze_with_navigation_controlled(files, source_ids, control);
    (result, navigation.definitions)
}

/// Checked source bindings and import-alias metadata for editor refactorings.
pub fn analyze_with_navigation_controlled(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    control: &dyn CompileControl,
) -> (
    Result<(lyi_hir::TypedProgram, usize), ControlledCompileError>,
    SourceNavigation,
) {
    let definitions = sema::DefinitionIndex::default();
    let result = with_compile_control(control, |observe| {
        analyze_profile_indexed(
            files,
            source_ids,
            false,
            Some(observe),
            Some(&definitions),
            DcePolicy::None,
        )
    });
    if matches!(result, Err(ControlledCompileError::Abort(_))) {
        return (result, SourceNavigation::default());
    }
    (result, definitions.into_navigation())
}

/// Explicit application profile: same-schema system prelude and app_main entry.
/// Ordinary analyze continues to require the zero-parameter Unit main.
pub fn analyze_application(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
) -> Result<lyi_hir::TypedProgram, Vec<Diagnostic>> {
    analyze_profile(files, source_ids, true, None).map(|(program, _)| program)
}

/// Application compilation sharing the host's cancellation and work budget.
///
/// Lexical scanning and parser/semantic visits observe control cooperatively.
/// Controlled parser and semantic recursion is limited to 128 active visits;
/// expression trees and left-associative chains are also bounded at 128.
/// Schema validation has its own finite limits and observations on both sides.
/// Allocation, cloning, destruction and that schema call are not hard real-time
/// preemption points. The original entry points retain their existing policy.
pub fn analyze_application_controlled(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    control: &dyn CompileControl,
) -> Result<lyi_hir::TypedProgram, ControlledCompileError> {
    with_compile_control(control, |observe| {
        analyze_profile(files, source_ids, true, Some(observe))
    })
    .map(|(program, _)| program)
}

fn analyze_profile(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    application: bool,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    analyze_profile_indexed(
        files,
        source_ids,
        application,
        observe,
        None,
        DcePolicy::PruneQiStd,
    )
}

fn analyze_profile_indexed(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    application: bool,
    observe: Option<&dyn Fn(u64) -> bool>,
    definitions: Option<&sema::DefinitionIndex>,
    dce: DcePolicy,
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    analyze_profile_indexed_compat(files, source_ids, application, observe, definitions, dce, true)
}

fn analyze_profile_indexed_compat(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    application: bool,
    observe: Option<&dyn Fn(u64) -> bool>,
    definitions: Option<&sema::DefinitionIndex>,
    dce: DcePolicy,
    emit_rodata_ac: bool,
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    if observe.is_some_and(|observe| !observe(1)) {
        return Err(Vec::new());
    }
    let mut diagnostics = Vec::new();
    let mut units: Vec<SourceUnit> = Vec::with_capacity(files.len());
    let allow_parse_cache = observe.is_none() && definitions.is_none();

    // Frontend stage 1+2: lex and parse every file, collecting diagnostics.
    for (file, source_id) in files.iter().zip(source_ids.iter()) {
        if observe.is_some_and(|observe| !observe(1)) {
            return Err(diagnostics);
        }
        let cache_key = if allow_parse_cache && file.text.len() >= PARSE_CACHE_MIN_BYTES {
            let key = (
                source_id.raw(),
                fnv1a_64(file.name.as_bytes()),
                fnv1a_64(file.text.as_bytes()),
            );
            if let Ok(guard) = parse_cache().read() {
                if let Some(entry) = guard.get(&key) {
                    if entry.source_id == *source_id
                        && entry.name == file.name
                        && entry.text == file.text
                    {
                        units.push((*entry.unit).clone());
                        continue;
                    }
                }
            }
            Some(key)
        } else {
            None
        };

        let tokens = match lexer::lex_observed(*source_id, &file.text, observe) {
            Ok(tokens) => tokens,
            Err(error) => {
                diagnostics.push(lex_diagnostic(&error));
                if observe.is_some() {
                    return Err(diagnostics);
                }
                continue;
            }
        };
        if let Some(definitions) = definitions {
            definitions.record_tokens(*source_id, &tokens);
        }
        match parser::parse_observed(*source_id, &file.name, &tokens, observe) {
            Ok(unit) => {
                if let Some(key) = cache_key {
                    let cached = CachedParsedUnit {
                        source_id: *source_id,
                        name: file.name.clone(),
                        text: file.text.clone(),
                        unit: Arc::new(unit.clone()),
                    };
                    if let Ok(mut guard) = parse_cache().write() {
                        if guard.len() >= PARSE_CACHE_MAX_ENTRIES {
                            guard.clear();
                        }
                        guard.insert(key, cached);
                    }
                }
                units.push(unit);
            }
            Err(error) => diagnostics.push(parse_diagnostic(&error)),
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let source_function_count = units
        .iter()
        .map(|unit| {
            unit.functions.len()
                + unit.policy_tables.len()
                + unit
                    .impls
                    .iter()
                    .map(|imp| imp.methods.len())
                    .sum::<usize>()
        })
        .sum();
    // Frontend stage 3: semantic analysis and typed-IR construction.
    let result = if application {
        sema::analyze_application_units_observed(&units, observe, dce)
    } else {
        sema::analyze_units_indexed_compat(&units, observe, definitions, dce, emit_rodata_ac)
    };
    result
        .map(|program| (program, source_function_count))
        .map_err(|errors| {
            errors
                .iter()
                .map(|error| semantic_diagnostic(error))
                .collect()
        })
}

/// Renders one lexical failure.
pub fn lex_diagnostic(error: &LexError) -> Diagnostic {
    Diagnostic::error(error.code, error.message.clone())
        .with_label(lyi_diagnostics::Label::primary(error.span))
}

/// Renders one syntax failure.
pub fn parse_diagnostic(error: &ParseError) -> Diagnostic {
    Diagnostic::error(error.code, error.message.clone())
        .with_label(lyi_diagnostics::Label::primary(error.span))
}

/// Renders one semantic failure.
pub fn semantic_diagnostic(error: &SemanticError) -> Diagnostic {
    Diagnostic::error(error.code, error.message.clone())
        .with_label(lyi_diagnostics::Label::primary(error.span))
}
