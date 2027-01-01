//! The provider's module constants that a program can leave unevaluated.

use nts_semantic_schema::{ModuleId, SemanticSnapshot, SymbolFlags, VariableKind, syntax, walk};
use rustc_hash::FxHashSet;

use super::super::{FuncBuilder, HirType, ManagedType, NodeId};

/// The source files of linked namespaces and compiler inspection entries,
/// including their bundled dependencies.
pub(in crate::hir::lower) fn files(
    snapshot: &SemanticSnapshot,
) -> FxHashSet<nts_diagnostics::SourceId> {
    let mut pending: Vec<ModuleId> = snapshot
        .source_builtin_modules
        .values()
        .map(|supplied| supplied.module)
        .collect();
    let mut files: FxHashSet<_> = super::super::inspection::files(snapshot).collect();
    while let Some(module) = pending.pop() {
        let module = &snapshot.modules[module.0 as usize];
        if snapshot.sources[module.file.0 as usize].bundled.is_some() && files.insert(module.file) {
            pending.extend(&module.imports);
        }
    }
    files
}

impl FuncBuilder<'_> {
    /// Whether `statement` declares constants of a linked provider that only
    /// their readers can observe: made of literals, other names and the
    /// typed arrays of them.
    pub(in crate::hir::lower) fn is_unobserved_constant(&self, statement: NodeId) -> bool {
        if !self
            .snapshot
            .linked_files
            .contains(&self.location(statement).file)
            || self.kind_of(statement) != Some(syntax::VARIABLE_STATEMENT)
        {
            return false;
        }
        let constant = self
            .children(statement)
            .into_iter()
            .find(|&child| self.kind_of(child) == Some(syntax::VARIABLE_DECLARATION_LIST))
            .is_some_and(|list| {
                VariableKind::from_flags(self.node(list).flags) == VariableKind::Const
            });
        constant
            && self
                .variable_declarations(statement)
                .into_iter()
                .all(|declaration| {
                    walk::child(self.snapshot, declaration, "name")
                        .is_some_and(|name| self.kind_of(name) == Some(syntax::IDENTIFIER))
                        && walk::child(self.snapshot, declaration, "initializer")
                            .is_some_and(|value| self.is_unobserved(value))
                })
    }

    fn is_unobserved(&self, value: NodeId) -> bool {
        let mut pending = vec![value];
        while let Some(value) = pending.pop() {
            match self.kind_of(value) {
                Some(
                    syntax::NUMERIC_LITERAL
                    | syntax::BIGINT_LITERAL
                    | syntax::STRING_LITERAL
                    | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
                    | syntax::TRUE_KEYWORD
                    | syntax::FALSE_KEYWORD
                    | syntax::NULL_KEYWORD
                    | syntax::IDENTIFIER,
                ) => {}
                Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::PARENTHESIZED_EXPRESSION) => {
                    pending.extend(self.children(value));
                }
                Some(syntax::NEW_EXPRESSION) if self.makes_a_library_view(value) => {
                    pending.extend(self.children(value).into_iter().skip(1));
                }
                _ => return false,
            }
        }
        true
    }

    fn makes_a_library_view(&self, construction: NodeId) -> bool {
        let library = self
            .children(construction)
            .first()
            .and_then(|&callee| self.node(callee).symbol)
            .is_some_and(|symbol| {
                let record = &self.snapshot.symbols[symbol.0 as usize];
                record.library.is_some() && record.flags.contains(SymbolFlags::GLOBAL_VALUE)
            });
        library
            && matches!(
                self.type_of(construction),
                Some(HirType::Managed(ManagedType::View(_)))
            )
    }
}
