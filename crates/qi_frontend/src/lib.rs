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

pub mod ast;
pub mod lexer;
pub mod parser;
pub mod sema;

use lyi_diagnostics::{Diagnostic, SourceId};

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
    let mut diagnostics = Vec::new();
    let mut units: Vec<SourceUnit> = Vec::with_capacity(files.len());

    // Frontend stage 1+2: lex and parse every file, collecting diagnostics.
    for (file, source_id) in files.iter().zip(source_ids.iter()) {
        let tokens = match lexer::lex(*source_id, &file.text) {
            Ok(tokens) => tokens,
            Err(error) => {
                diagnostics.push(lex_diagnostic(&error));
                continue;
            }
        };
        match parser::parse(*source_id, &file.name, &tokens) {
            Ok(unit) => units.push(unit),
            Err(error) => diagnostics.push(parse_diagnostic(&error)),
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }

    // Frontend stage 3: semantic analysis and typed-IR construction.
    sema::analyze_units(&units).map_err(|errors| {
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
