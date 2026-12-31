//! Source identity, spans, and diagnostics.
//!
//! This crate is the root of the dependency graph: everything else may depend
//! on it, and it depends on nothing of ours. It exists so that a source
//! location means one thing across the frontend, the IR, analysis, codegen,
//! and the debug map -- and, in [`place`], so that *rendering* one means one
//! thing too: `path:line:column`, resolved through a source transform's map,
//! for every tool that prints a diagnostic.
//!
//! A source file is identified by a normalized workspace URI and a content
//! digest rather than by an absolute machine path, so that builds are
//! reproducible and release artifacts never carry a developer's home directory.

pub mod place;

pub use place::{SourceLocations, diagnostic_line, where_it_is, where_it_spans};

use std::borrow::Cow;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

/// Interned identity of a source file within one compilation.
///
/// The `u32` is an index into the snapshot's source table, not a hash. Two
/// compilations may assign different ids to the same file; [`SourceFile::digest`]
/// is the stable identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SourceId(pub u32);

/// A content digest over a source file's bytes.
///
/// Participates in cache keys. Stored as bytes rather than a string so the
/// hash algorithm can change without reformatting every cached artifact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Digest(pub [u8; 16]);

/// A source file's stable identity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFile {
    /// Normalized, machine-independent URI: `nts-workspace:///src/App.tsx`.
    pub uri: String,
    /// Digest over the file's bytes.
    pub digest: Digest,
    /// Path as written, for diagnostics only. Never enters a release artifact.
    pub display_path: Utf8PathBuf,
    /// What rewrote the file before it was read -- a source transform's
    /// identity -- or `None` when it was read as the disk has it. Positions
    /// in a rewritten file are in the rewritten text, which no disk holds.
    #[serde(default)]
    pub rewritten_by: Option<String>,
    /// Where the rewritten text came from, so a position in it can be told
    /// in the file the user wrote: empty when the file was not rewritten, or
    /// the transform gave no map.
    #[serde(default)]
    pub rewritten_map: Vec<RewrittenSegment>,
    /// Whether the program names it as a root file: its tsconfig's `files`,
    /// or what `include` less `exclude` expands to. A file it reaches only by
    /// an import is none, and so is one outside a captured program.
    #[serde(default)]
    pub root: bool,
    /// The text nts supplied itself (the Node timer sources, say), or `None`
    /// when the text came from the disk, rewritten or not. No disk holds a
    /// bundled file: `display_path` names where the program sees it, not a
    /// file anyone may read or copy.
    #[serde(default)]
    pub bundled: Option<BundledText>,
}

impl SourceFile {
    /// The file as it was written, before any source transform: what nts
    /// bundles of it, or what the disk holds. The one place a reader of source
    /// text asks, so that none takes a bundled file's path for one to open.
    /// `None` where the disk has it no longer.
    #[must_use]
    pub fn written_text(&self) -> Option<Cow<'_, str>> {
        match &self.bundled {
            Some(bundled) => Some(Cow::Borrowed(&bundled.text)),
            None => std::fs::read_to_string(&self.display_path)
                .ok()
                .map(Cow::Owned),
        }
    }
}

/// A source file's text where nts carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundledText {
    /// The compiler provider that supplied it: `node-timers`.
    pub provider: String,
    /// The text as the program was checked with it.
    pub text: String,
}

/// A range of a rewritten file's text and where it came from, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RewrittenSegment {
    /// Its start in the rewritten text.
    pub rewritten: u32,
    /// Its start in the file as written.
    pub original: u32,
    /// Its length in the rewritten text.
    pub len: u32,
    /// Whether the transform wrote it: then only `original` means anything,
    /// the start of what it was written from. Otherwise it is a copy, and each
    /// byte maps to its own.
    pub generated: bool,
}

/// A half-open range within a source file, counted in **UTF-16 code units**.
///
/// Offsets rather than line/column, because an offset is what the snapshot
/// carries and turning one into a line and a column means reading the file --
/// a fine price once per diagnostic and an absurd one per node.
///
/// **Code units, not bytes.** This said bytes until 2026-09-27 and it was the
/// precondition two pre-switch location fixes had to refute: tsgo numbered a
/// position the way a JavaScript string index does (`api/proto.go` converts every diagnostic
/// with `UTF8ToUTF16` before answering, and the AST encoder wraps every `pos` in
/// the same call), and the React pipeline mixes these spans with the React
/// compiler's, which count the same way -- `nts-react`'s
/// `text_outside_ascii_keeps_every_span` is the arm that fails on anything else.
///
/// So **a reader that wants bytes converts**, and the two that do say so where
/// they do it: `tooling/cli`'s `where_it_is`, which slices the file's bytes to
/// count lines, and the frontend's `token_start`, which walks trivia. Treating a
/// unit offset as a byte offset lands early by the extra bytes of every
/// non-ASCII character above it -- eight, for the four em dashes above
/// `blockers/a-for-in-over-an-array`'s refused `for...in`, which printed the
/// wrong line until it converted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    #[must_use]
    pub const fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }

    #[must_use]
    pub const fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// A span paired with the file it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Location {
    pub file: SourceId,
    pub span: Span,
}

/// How severely a diagnostic affects the build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    /// The build cannot produce an artifact.
    Error,
    /// The build proceeds, but something is likely wrong.
    Warning,
    /// Explanatory context attached to another diagnostic.
    Note,
}

/// A compiler diagnostic.
///
/// Unsupported reachable behavior must be diagnosed *precisely*.
/// A diagnostic without a location is a bug, which is why [`Diagnostic::primary`]
/// is not optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: Severity,
    /// Stable, greppable identifier such as `NTS0042`.
    pub code: String,
    pub message: String,
    pub primary: Location,
    pub labels: Vec<Label>,
}

/// A secondary annotation on a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    pub location: Location,
    pub message: String,
}

impl Diagnostic {
    pub fn error(code: impl Into<String>, message: impl Into<String>, primary: Location) -> Self {
        Self {
            severity: Severity::Error,
            code: code.into(),
            message: message.into(),
            primary,
            labels: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_label(mut self, location: Location, message: impl Into<String>) -> Self {
        self.labels.push(Label {
            location,
            message: message.into(),
        });
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_span_has_no_length() {
        let span = Span::new(7, 7);
        assert!(span.is_empty());
        assert_eq!(span.len(), 0);
    }

    #[test]
    fn inverted_span_does_not_underflow() {
        // Defensive: a malformed span from the frontend must not panic in
        // release or wrap into a huge length.
        let span = Span::new(9, 4);
        assert_eq!(span.len(), 0);
        assert!(span.is_empty());
    }
}

#[cfg(test)]
#[path = "../../test-support/scratch.rs"]
mod scratch;
