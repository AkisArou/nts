//! Lowering queries over one immutable semantic snapshot.

use std::ops::Deref;
use std::sync::OnceLock;

use nts_semantic_schema::implementations::ImplementationIndex;
use nts_semantic_schema::{NodeId, SemanticSnapshot, SymbolId, TypeKind};

pub(in crate::hir) use nts_semantic_schema::implementations::implementation_in;
use rustc_hash::{FxHashMap, FxHashSet};

/// Analysis probes and body builders borrow the same snapshot and index.
/// Constructed after generic materialisation, so neither can name an earlier
/// AST while answering questions about the materialised one.
pub(super) struct LoweringSnapshot<'a> {
    semantic: &'a SemanticSnapshot,
    probe_context: std::cell::OnceCell<super::ProbeContext>,
    pub(super) scopes: super::scopes::Index,
    pub(super) rebound_static_calls: FxHashSet<NodeId>,
    implementations: ImplementationIndex,
    /// Every node carrying a symbol, in snapshot order. Shared by probes and
    /// body builders so evolving declarations read only their own mentions.
    mentions: OnceLock<FxHashMap<SymbolId, Vec<NodeId>>>,
    /// Binding writes and possible static field installations, indexed once.
    written: OnceLock<super::module_bindings::WriteIndex>,
    /// Per symbol, the member names of the object types carrying it: what a
    /// generic dictionary's opaque nominal answers for its members
    /// (`dictionary_member_names`). Built in one pass over the types on the
    /// first question; reading them per question rescanned every type.
    dictionary_members: OnceLock<FxHashMap<SymbolId, Vec<String>>>,
    /// The longest string the program may build (`Options::string_limit`).
    pub(super) string_limit: crate::hir::string_limit::StringLimit,
}

impl<'a> LoweringSnapshot<'a> {
    pub(super) fn probe_context(&self) -> &super::ProbeContext {
        self.probe_context.get_or_init(super::ProbeContext::default)
    }

    pub(super) fn new(semantic: &'a SemanticSnapshot) -> Self {
        Self {
            semantic,
            probe_context: std::cell::OnceCell::new(),
            scopes: super::scopes::Index::new(semantic),
            rebound_static_calls: FxHashSet::default(),
            implementations: ImplementationIndex::build(semantic),
            mentions: OnceLock::new(),
            written: OnceLock::new(),
            dictionary_members: OnceLock::new(),
            string_limit: crate::hir::string_limit::StringLimit::default(),
        }
    }

    pub(super) fn implementation_of(&self, declaration: NodeId) -> NodeId {
        self.implementations.implementation_of(declaration)
    }

    pub(super) fn mentions_of(&self, symbol: SymbolId) -> &[NodeId] {
        self.mentions
            .get_or_init(|| {
                let mut by_symbol: FxHashMap<SymbolId, Vec<NodeId>> = FxHashMap::default();
                for (at, node) in (0..=u32::MAX).zip(&self.semantic.nodes) {
                    if let Some(symbol) = node.symbol {
                        by_symbol.entry(symbol).or_default().push(NodeId(at));
                    }
                }
                by_symbol
            })
            .get(&symbol)
            .map_or(&[], Vec::as_slice)
    }

    /// The program's write sites, built once by `index`.
    pub(super) fn written_references(
        &self,
        index: impl FnOnce() -> super::module_bindings::WriteIndex,
    ) -> &super::module_bindings::WriteIndex {
        self.written.get_or_init(index)
    }

    /// The members of the dictionary `symbol` declares, from the object
    /// types carrying it (its declaration and instantiations, whose members
    /// only the properties' types distinguish). `None` where no object type
    /// carries the symbol: no members in reach.
    pub(super) fn dictionary_members(&self, symbol: SymbolId) -> Option<&[String]> {
        self.dictionary_members
            .get_or_init(|| {
                let mut by_symbol: FxHashMap<SymbolId, Vec<String>> = FxHashMap::default();
                for record in &self.semantic.types {
                    let (Some(symbol), TypeKind::Object { properties }) =
                        (record.symbol, &record.kind)
                    else {
                        continue;
                    };
                    by_symbol.entry(symbol).or_default().extend(
                        properties
                            .iter()
                            .filter_map(|p| p.name.public_name())
                            .map(str::to_owned),
                    );
                }
                // Each instantiation repeats the declaration's names; the
                // index answers membership, so one copy of each is enough
                // and keeps those checks short.
                for names in by_symbol.values_mut() {
                    names.sort();
                    names.dedup();
                }
                by_symbol
            })
            .get(&symbol)
            .map(Vec::as_slice)
    }
}

impl Deref for LoweringSnapshot<'_> {
    type Target = SemanticSnapshot;

    fn deref(&self) -> &Self::Target {
        self.semantic
    }
}
