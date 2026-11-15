#![forbid(unsafe_code)]

//! Source spans and deterministic diagnostics for the Lianyi toolchain.
//!
//! This crate deliberately owns only source-shaped data: byte-offset spans,
//! in-memory source text, and rustc-style rendering. Compiler phases register
//! their sources once and exchange spans as plain copyable values.

use std::fmt;

pub mod catalog;
pub use catalog::{
    lookup, lookup_diagnostic_reference, diagnostic_references, DiagnosticCategory,
    DiagnosticReference,
};

/// Stable identity of one source file inside a [`SourceMap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SourceId(u32);

impl SourceId {
    /// Creates an ID at the map-registration boundary.
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    /// Returns the numeric identity for serialization.
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// A half-open byte range `[start, end)` inside one registered source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    source_id: SourceId,
    start: u32,
    end: u32,
}

impl Span {
    /// Creates a span. `start` and `end` are UTF-8 byte offsets and must be ordered.
    pub fn new(source_id: SourceId, start: u32, end: u32) -> Self {
        assert!(start <= end, "span start must not exceed span end");
        Self {
            source_id,
            start,
            end,
        }
    }

    /// Creates an empty span at one byte offset.
    pub fn empty(source_id: SourceId, offset: u32) -> Self {
        Self::new(source_id, offset, offset)
    }

    /// The file this span points into.
    pub const fn source_id(&self) -> SourceId {
        self.source_id
    }

    /// Inclusive start byte offset.
    pub const fn start(&self) -> u32 {
        self.start
    }

    /// Exclusive end byte offset.
    pub const fn end(&self) -> u32 {
        self.end
    }

    /// Smallest span covering both inputs when they share one file.
    pub fn cover(self, other: Self) -> Option<Self> {
        if self.source_id != other.source_id {
            return None;
        }
        Some(Self {
            source_id: self.source_id,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        })
    }
}

/// One registered source file with its original text.
#[derive(Debug, Clone)]
pub struct SourceFile {
    id: SourceId,
    name: String,
    text: String,
}

impl SourceFile {
    fn new(id: SourceId, name: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            text: text.into(),
        }
    }

    /// The registered file identity.
    pub const fn id(&self) -> SourceId {
        self.id
    }

    /// Display name (usually the project-relative path).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The complete source text.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Text length in bytes.
    pub fn len_bytes(&self) -> usize {
        self.text.len()
    }

    /// Converts one byte offset into a one-based line/column pair.
    pub fn line_column(&self, offset: u32) -> Option<LineColumn> {
        let offset = usize::try_from(offset).ok()?;
        if offset > self.text.len() {
            return None;
        }
        let mut line = 1usize;
        let mut line_start = 0usize;
        for (index, byte) in self.text.bytes().enumerate() {
            if index >= offset {
                break;
            }
            if byte == b'\n' {
                line += 1;
                line_start = index + 1;
            }
        }
        // Count Unicode scalar values from line start for the column so
        // multi-byte characters stay one column wide.
        let column = self.text[line_start..offset].chars().count() + 1;
        Some(LineColumn { line, column })
    }
}

/// One-based Unicode-scalar line and column position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineColumn {
    /// One-based line number.
    pub line: usize,
    /// One-based Unicode-scalar column number.
    pub column: usize,
}

/// In-memory source registration and lookup for compiler phases.
#[derive(Debug, Default)]
pub struct SourceMap {
    sources: Vec<SourceFile>,
}

impl SourceMap {
    /// Creates an empty source map.
    pub const fn new() -> Self {
        Self {
            sources: Vec::new(),
        }
    }

    /// Registers caller-provided source text and returns its stable map-local ID.
    pub fn add_source(&mut self, name: impl Into<String>, text: impl Into<String>) -> SourceId {
        let raw_id = u32::try_from(self.sources.len())
            .expect("source map cannot contain more than u32::MAX sources");
        let id = SourceId::new(raw_id);
        self.sources
            .push(SourceFile::new(id, name.into(), text.into()));
        id
    }

    /// Looks up a source file by ID without reading from the filesystem.
    pub fn source(&self, id: SourceId) -> Option<&SourceFile> {
        self.sources.get(usize::try_from(id.raw()).ok()?)
    }

    /// Number of registered source files.
    pub fn len(&self) -> usize {
        self.sources.len()
    }

    /// Whether no source files have been registered.
    pub fn is_empty(&self) -> bool {
        self.sources.is_empty()
    }

    /// Exact source text covered by a span.
    pub fn span_text(&self, span: Span) -> Option<&str> {
        let file = self.source(span.source_id)?;
        let start = usize::try_from(span.start).ok()?;
        let end = usize::try_from(span.end).ok()?;
        Some(&file.text[start..end])
    }

    /// Start position of a span for diagnostics.
    pub fn span_start(&self, span: Span) -> Option<LineColumn> {
        self.source(span.source_id)?.line_column(span.start)
    }
}

/// Whether a label marks the main or a supporting location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelStyle {
    /// The one location primarily responsible for the diagnostic.
    Primary,
    /// A supporting location rendered after the primary one.
    Secondary,
}

/// One highlighted source range inside a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Label {
    style: LabelStyle,
    span: Span,
    message: Option<String>,
}

impl Label {
    /// Creates a primary label over a span.
    pub const fn primary(span: Span) -> Self {
        Self {
            style: LabelStyle::Primary,
            span,
            message: None,
        }
    }

    /// Creates a secondary label over a span.
    pub const fn secondary(span: Span) -> Self {
        Self {
            style: LabelStyle::Secondary,
            span,
            message: None,
        }
    }

    /// Attaches an explanation to this label.
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// Label style.
    pub const fn style(&self) -> LabelStyle {
        self.style
    }

    /// Highlighted range.
    pub const fn span(&self) -> Span {
        self.span
    }

    /// Attached explanation, when present.
    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }
}

/// Diagnostic severity, rendered into the prefix of [`Diagnostic::render`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    /// Compilation or execution failed.
    Error,
    /// Suspicious but allowed.
    Warning,
    /// Informational.
    Note,
}

impl Severity {
    /// Stable lower-case prefix spelling.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Note => "note",
        }
    }
}

/// One toolchain diagnostic with optional labels and notes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    severity: Severity,
    code: String,
    message: String,
    labels: Vec<Label>,
    notes: Vec<String>,
}

impl Diagnostic {
    /// Creates a diagnostic with an explicit severity.
    pub fn new(severity: Severity, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            severity,
            code: code.into(),
            message: message.into(),
            labels: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Creates an error diagnostic.
    pub fn error(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Error, code, message)
    }

    /// Creates a warning diagnostic.
    pub fn warning(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Warning, code, message)
    }

    /// Creates a note diagnostic.
    pub fn note(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Note, code, message)
    }

    /// Creates a help diagnostic.
    pub fn help(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self::new(Severity::Note, code, message)
    }

    /// Attaches one source label.
    pub fn with_label(mut self, label: Label) -> Self {
        self.labels.push(label);
        self
    }

    /// Attaches a plain-text note.
    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    /// Diagnostic severity.
    pub const fn severity(&self) -> Severity {
        self.severity
    }

    /// Stable code (`QI####` / `LYI####`).
    pub fn code(&self) -> &str {
        &self.code
    }

    /// Main message.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Attached labels.
    pub fn labels(&self) -> &[Label] {
        &self.labels
    }

    /// Attached notes.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// Renders the diagnostic in a deterministic rustc-style layout:
    ///
    /// ```text
    /// error[QI4103]: `if` condition must be Bool, found String
    ///  --> src/main.qi:3:8
    ///   |
    /// 3 |     if x {
    ///   |        ^
    /// ```
    pub fn render(&self, sources: &SourceMap) -> String {
        let mut out = format!("{}[{}]: {}\n", self.severity.as_str(), self.code, self.message);
        for label in &self.labels {
            let Some(position) = sources.span_start(label.span) else {
                continue;
            };
            let file = sources
                .source(label.span.source_id())
                .map(SourceFile::name)
                .unwrap_or("<unknown>");
            out.push_str(&format!(" --> {file}:{}:{}\n", position.line, position.column));

            let Some(line_text) = file_line(sources, label.span, position.line) else {
                continue;
            };
            let gutter = position.line.to_string();
            let pad = " ".repeat(gutter.len());
            out.push_str(&format!("{pad} |\n"));
            out.push_str(&format!("{gutter} | {line_text}\n"));
            out.push_str(&format!("{pad} | "));

            // Carets start at the label column and cover the span's characters
            // on this first line only; multi-line spans quote one line.
            let column = position.column.saturating_sub(1);
            out.push_str(&" ".repeat(column));
            let span_text = sources.span_text(label.span).unwrap_or("");
            let width = span_text
                .split('\n')
                .next()
                .unwrap_or("")
                .chars()
                .count()
                .max(1);
            for _ in 0..width {
                out.push('^');
            }
            if let Some(message) = label.message() {
                out.push_str(&format!(" {message}"));
            }
            out.push('\n');
        }
        for note in &self.notes {
            out.push_str(&format!("note: {note}\n"));
        }
        out
    }
}

/// Extracts one full source line (one-based) for diagnostic quoting.
fn file_line(sources: &SourceMap, span: Span, line: usize) -> Option<String> {
    let file = sources.source(span.source_id)?;
    let mut current = 1usize;
    for raw in file.text().split('\n') {
        if current == line {
            return Some(raw.trim_end_matches('\r').to_string());
        }
        current += 1;
    }
    None
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}[{}]: {}", self.severity.as_str(), self.code, self.message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_map() -> SourceMap {
        let mut map = SourceMap::new();
        map.add_source("src/main.qi", "fun main() {\n    let x = \"t\"\n    if x {\n    }\n}\n");
        map
    }

    #[test]
    fn spans_cover_within_one_source_only() {
        let mut map = sample_map();
        let first = map.add_source("a", "abc");
        let second = map.add_source("b", "abc");
        let left = Span::new(first, 0, 2);
        let right = Span::new(first, 1, 3);
        assert_eq!(left.cover(right), Some(Span::new(first, 0, 3)));
        assert_eq!(left.cover(Span::new(second, 0, 3)), None);
        assert_eq!(map.len(), 3);
    }

    #[test]
    fn line_columns_are_one_based_unicode_scalar_columns() {
        let mut map = SourceMap::new();
        map.add_source("cjk", "涟漪\n语言");
        let id = SourceId::new(0);
        // Byte offset 3 is the second character of line 1.
        let position = map.source(id).unwrap().line_column(3).unwrap();
        assert_eq!((position.line, position.column), (1, 2));
        let position = map.source(id).unwrap().line_column(7).unwrap();
        assert_eq!((position.line, position.column), (2, 1));
    }

    #[test]
    fn rendering_quotes_the_exact_source_line() {
        let map = sample_map();
        let id = SourceId::new(0);
        // The condition `x` sits on line 3, column 8 of the sample source.
        let diagnostic = Diagnostic::error("QI4103", "`if` condition must be Bool, found String")
            .with_label(Label::primary(Span::new(id, 36, 37)));
        let rendered = diagnostic.render(&map);
        assert!(rendered.starts_with("error[QI4103]: `if` condition must be Bool, found String\n"));
        assert!(rendered.contains("--> src/main.qi:3:8"), "{rendered}");
        assert!(rendered.contains("3 |     if x {"), "{rendered}");
        assert!(rendered.contains("  |        ^"), "{rendered}");
    }

    #[test]
    fn notes_and_labels_round_trip() {
        let map = SourceMap::new();
        let diagnostic = Diagnostic::warning("LYI0001", "unused value")
            .with_label(Label::secondary(Span::empty(SourceId::new(0), 0)).with_message("here"))
            .with_note("prefix an underscore to silence");
        assert_eq!(diagnostic.labels().len(), 1);
        assert_eq!(diagnostic.notes().len(), 1);
        assert_eq!(
            diagnostic.to_string(),
            "warning[LYI0001]: unused value"
        );
        let _ = &map;
    }
}
