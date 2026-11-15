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
pub mod lexer;
pub mod parser;
pub mod sema;

use lyi_diagnostics::{Diagnostic, SourceId};
use std::cell::Cell;

use ast::SourceUnit;
use lexer::LexError;
use parser::ParseError;
use sema::SemanticError;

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
    analyze_profile(files, source_ids, false, None)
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
    let result = analyze_profile(files, source_ids, true, Some(&observe));
    if let Some(abort) = first_abort.get() {
        return Err(ControlledCompileError::Abort(abort));
    }
    result
        .map(|(program, _)| program)
        .map_err(ControlledCompileError::Diagnostics)
}

fn analyze_profile(
    files: &[QiSourceFile],
    source_ids: &[SourceId],
    application: bool,
    observe: Option<&dyn Fn(u64) -> bool>,
) -> Result<(lyi_hir::TypedProgram, usize), Vec<Diagnostic>> {
    if observe.is_some_and(|observe| !observe(1)) {
        return Err(Vec::new());
    }
    let mut diagnostics = Vec::new();
    let mut units: Vec<SourceUnit> = Vec::with_capacity(files.len());

    // Frontend stage 1+2: lex and parse every file, collecting diagnostics.
    for (file, source_id) in files.iter().zip(source_ids.iter()) {
        if observe.is_some_and(|observe| !observe(1)) {
            return Err(diagnostics);
        }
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
        match parser::parse_observed(*source_id, &file.name, &tokens, observe) {
            Ok(unit) => units.push(unit),
            Err(error) => diagnostics.push(parse_diagnostic(&error)),
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    let source_function_count = units.iter().map(|unit| unit.functions.len()).sum();
    // Frontend stage 3: semantic analysis and typed-IR construction.
    let result = if application {
        sema::analyze_application_units_observed(&units, observe)
    } else {
        sema::analyze_units(&units)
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
