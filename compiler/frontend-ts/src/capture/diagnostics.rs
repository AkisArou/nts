//! Preserve native diagnostics and their source associations in the snapshot.

use nts_diagnostics::{Diagnostic, Digest, Label, Location, Severity, SourceFile, SourceId, Span};
use nts_frontend_tsrs::{self as native, Project, SyntaxPhase};
use nts_semantic_schema::{SemanticSnapshot, SnapshotError};

use super::{PathRole, arena_index, workspace_uri};

pub(crate) fn append(
    snapshot: &mut SemanticSnapshot,
    project_root: &camino::Utf8Path,
    project: Project<'_, SyntaxPhase>,
    mut reported: Vec<native::Diagnostic>,
) -> Result<(), SnapshotError> {
    // Ordinary diagnostics retain TypeScript's checkJs/directive filtering.
    // Only the separate plain-JS facts are narrowed by nts's measured policy.
    //
    // **An early error is an error whatever category TypeScript files it
    // under.** TS1450 (an `import()` with more than a specifier and options)
    // is a `Message` in TypeScript's table, so it reached the snapshot as a
    // note and a program that node refuses compiled. A plain-JS fact on the
    // list is an `Error`, and so is the reported diagnostic it repeats.
    for mut diagnostic in project.plain_js_unfiltered() {
        if !crate::early_errors::is_early_error(diagnostic.code) {
            continue;
        }
        let repeated = reported.iter_mut().find(|seen| {
            seen.code == diagnostic.code
                && seen.path == diagnostic.path
                && seen.span == diagnostic.span
        });
        if let Some(seen) = repeated {
            seen.category = native::DiagnosticCategory::Error;
        } else {
            diagnostic.category = native::DiagnosticCategory::Error;
            reported.push(diagnostic);
        }
    }
    reported.sort();
    let mut diagnostics = Diagnostics {
        snapshot,
        project_root,
    };
    diagnostics.diagnostics(project, reported)?;
    diagnostics.declaration_errors(project)
}

struct Diagnostics<'a> {
    snapshot: &'a mut SemanticSnapshot,
    project_root: &'a camino::Utf8Path,
}

impl Diagnostics<'_> {
    fn diagnostics(
        &mut self,
        project: Project<'_, SyntaxPhase>,
        reported: Vec<native::Diagnostic>,
    ) -> Result<(), SnapshotError> {
        for native in reported {
            let primary = self.diagnostic_location(project, &native, None)?;
            let mut diagnostic = Diagnostic {
                severity: match native.category {
                    native::DiagnosticCategory::Error => Severity::Error,
                    native::DiagnosticCategory::Warning => Severity::Warning,
                    native::DiagnosticCategory::Suggestion
                    | native::DiagnosticCategory::Message => Severity::Note,
                },
                code: format!("TS{}", native.code),
                message: native.message,
                primary,
                labels: Vec::new(),
            };
            let mut pending: Vec<_> = native
                .chain
                .into_iter()
                .chain(native.related)
                .rev()
                .map(|d| (d, primary))
                .collect();
            while let Some((nested, parent)) = pending.pop() {
                let location = self.diagnostic_location(project, &nested, Some(parent))?;
                diagnostic.labels.push(Label {
                    location,
                    message: nested.message,
                });
                pending.extend(
                    nested
                        .chain
                        .into_iter()
                        .chain(nested.related)
                        .rev()
                        .map(|d| (d, location)),
                );
            }
            self.snapshot.diagnostics.push(diagnostic);
        }
        Ok(())
    }

    /// ECMAScript's declared-name early errors of the plain-JS files, which
    /// TypeScript does not report for JavaScript: each is an error that stops
    /// the program, as a parse error does, and names both declarations.
    fn declaration_errors(
        &mut self,
        project: Project<'_, SyntaxPhase>,
    ) -> Result<(), SnapshotError> {
        for error in project.declaration_errors() {
            let primary = self.location(project, Some(&error.path), Some(error.span))?;
            let mut diagnostic = Diagnostic::error("NTS0006", error.message, primary);
            if let Some(first) = error.first {
                diagnostic.labels.push(Label {
                    location: self.location(project, Some(&error.path), Some(first))?,
                    message: "first declared here".to_owned(),
                });
            }
            self.snapshot.diagnostics.push(diagnostic);
        }
        Ok(())
    }

    fn diagnostic_location(
        &mut self,
        project: Project<'_, SyntaxPhase>,
        reported: &native::Diagnostic,
        inherited: Option<Location>,
    ) -> Result<Location, SnapshotError> {
        if reported.path.is_none()
            && let Some(location) = inherited
        {
            return Ok(location);
        }
        self.location(project, reported.path.as_deref(), reported.span)
    }

    fn location(
        &mut self,
        project: Project<'_, SyntaxPhase>,
        path: Option<&camino::Utf8Path>,
        span: Option<native::Utf16Span>,
    ) -> Result<Location, SnapshotError> {
        // A global/configuration diagnostic belongs to the actual config. It
        // must not acquire an arbitrary program source as its primary location.
        let path = path.unwrap_or_else(|| project.config_path());
        let file = if let Some(index) = self
            .snapshot
            .sources
            .iter()
            .position(|source| source.display_path == path)
        {
            SourceId(arena_index(index)?)
        } else {
            let digest = if let Some(file) = project.files().find(|file| file.path() == path) {
                file.content_digest()
            } else {
                let bytes = std::fs::read(path).map_err(|error| {
                    SnapshotError::Project(format!("cannot read diagnostic source {path}: {error}"))
                })?;
                xxhash_rust::xxh3::xxh3_128(&bytes)
            };
            let id = SourceId(arena_index(self.snapshot.sources.len())?);
            self.snapshot.sources.push(SourceFile {
                uri: workspace_uri(self.project_root, path, PathRole::File)?,
                digest: Digest(digest.to_le_bytes()),
                display_path: path.to_owned(),
                rewritten_by: None,
                rewritten_map: Vec::new(),
                root: false,
                bundled: None,
            });
            id
        };
        Ok(Location {
            file,
            span: span.map_or(Span::new(0, 0), |span| Span::new(span.start.0, span.end.0)),
        })
    }
}
