//! The overload sibling relation, indexed once for one immutable snapshot.

use std::ops::Deref;
use std::sync::OnceLock;

use nts_semantic_schema::{NodeId, NodeKind, SemanticSnapshot, SymbolId, TypeKind, syntax};
use rustc_hash::{FxHashMap, FxHashSet};

/// Analysis probes and body builders borrow the same snapshot and index.
/// Constructed after generic materialisation, so neither can name an earlier
/// AST while answering questions about the materialised one.
pub(super) struct LoweringSnapshot<'a> {
    semantic: &'a SemanticSnapshot,
    probe_context: std::cell::OnceCell<super::ProbeContext>,
    pub(super) scopes: super::scopes::Index,
    pub(super) rebound_static_calls: FxHashSet<NodeId>,
    /// The types of the program's copies of errors (`error_copies`).
    pub(super) error_copies: FxHashSet<super::TypeId>,
    implementations: ImplementationIndex,
    module_roots: OnceLock<super::module_exports::ModuleRoots>,
    /// Which modules wait while they are evaluated, where any does.
    async_modules: std::cell::OnceCell<Option<super::async_modules::Graph>>,
    /// Every node carrying a symbol, in snapshot order. Shared by probes and
    /// body builders so evolving declarations read only their own mentions.
    mentions: OnceLock<FxHashMap<SymbolId, Vec<NodeId>>>,
    /// Binding writes and possible static field installations, indexed once.
    written: OnceLock<super::module_bindings::WriteIndex>,
    /// JavaScript bindings that need a tag to hold every write in the snapshot.
    pub(super) javascript_bindings:
        std::cell::OnceCell<FxHashMap<SymbolId, super::javascript_bindings::WriteJoin>>,
    pub(super) has_javascript: bool,
    /// Per symbol, the member names of the object types carrying it: what a
    /// generic dictionary's opaque nominal answers for its members
    /// (`dictionary_member_names`). Built in one pass over the types on the
    /// first question; reading them per question rescanned every type.
    dictionary_members: OnceLock<FxHashMap<SymbolId, Vec<String>>>,
    /// Bindings a selected dictionary predicate can narrow.
    pub(super) dictionary_predicate_inputs: OnceLock<FxHashSet<SymbolId>>,
    /// What each body with an unwritten generic result returns, read once
    /// however many calls ask (`generic_results`).
    pub(super) returned: std::cell::RefCell<FxHashMap<NodeId, super::generic_results::Returned>>,
    /// Every `x && y` whose `x` is typed by a type parameter, and every
    /// expression one of them reaches (`kept_falsy`).
    pub(super) generic_ands: std::cell::OnceCell<FxHashSet<NodeId>>,
    pub(super) unresolved_falsy: std::cell::OnceCell<FxHashSet<NodeId>>,
    /// The record entries each name may hold, read once (`missing_entries`).
    missing_entries: OnceLock<super::missing_entries::Sources>,
    /// The fields that can be read before they are written.
    pub(super) unset_fields: std::cell::OnceCell<super::unset_fields::UnsetFields>,
    /// The longest string the program may build (`Options::string_limit`).
    pub(super) string_limit: crate::hir::string_limit::StringLimit,
    /// The files the project names as its product, by `SourceFile::uri`; none
    /// where it names none.
    pub(super) entry_files: Vec<String>,
    /// The declarations whose code nothing reaches (`unreached`).
    pub(super) unreached: FxHashSet<NodeId>,
    /// The files of the providers the program links (`library_classes`).
    pub(super) linked_files: FxHashSet<nts_diagnostics::SourceId>,
    /// How many arguments an application may give each provider body.
    pub(super) linked_arities: super::library_classes::Arities,
    /// What static members run with a class other than their own
    /// (`static_receivers`).
    pub(super) static_receivers: super::static_receivers::StaticReceivers,
    /// JSON array writers whose storage class was settled to tagged slots.
    pub(super) json_array_writers: super::json::ArrayWriters,
    /// What the program reads of the objects its tables keep, asked only where
    /// one of another layout is stored (`table_reads`).
    pub(super) table_reads: std::cell::OnceCell<super::table_reads::TableReads>,
    /// The tuple types assertions give arrays of any length, asked only where an
    /// array is spread as a tuple (`tuple_claims`).
    pub(super) tuple_claims: std::cell::OnceCell<super::tuple_claims::TupleClaims>,
    pub(super) inspect_entries: OnceLock<super::inspection::Entries>,
}

impl<'a> LoweringSnapshot<'a> {
    pub(super) fn probe_context(&self) -> &super::ProbeContext {
        self.probe_context.get_or_init(super::ProbeContext::default)
    }

    pub(super) fn new(semantic: &'a SemanticSnapshot) -> Self {
        Self {
            semantic,
            probe_context: std::cell::OnceCell::new(),
            inspect_entries: OnceLock::new(),
            scopes: super::scopes::Index::new(semantic),
            rebound_static_calls: FxHashSet::default(),
            error_copies: FxHashSet::default(),
            implementations: ImplementationIndex::build(semantic),
            module_roots: OnceLock::new(),
            async_modules: std::cell::OnceCell::new(),
            mentions: OnceLock::new(),
            written: OnceLock::new(),
            javascript_bindings: std::cell::OnceCell::new(),
            has_javascript: semantic
                .sources
                .iter()
                .any(|source| super::parameters::javascript_path(&source.uri)),
            dictionary_members: OnceLock::new(),
            dictionary_predicate_inputs: OnceLock::new(),
            returned: std::cell::RefCell::default(),
            generic_ands: std::cell::OnceCell::new(),
            unresolved_falsy: std::cell::OnceCell::new(),
            missing_entries: OnceLock::new(),
            unset_fields: std::cell::OnceCell::new(),
            string_limit: crate::hir::string_limit::StringLimit::default(),
            linked_files: FxHashSet::default(),
            linked_arities: super::library_classes::Arities::default(),
            entry_files: Vec::new(),
            unreached: FxHashSet::default(),
            static_receivers: super::static_receivers::StaticReceivers::default(),
            json_array_writers: super::json::ArrayWriters::default(),
            table_reads: std::cell::OnceCell::new(),
            tuple_claims: std::cell::OnceCell::new(),
        }
    }

    pub(super) fn module_roots(&self) -> &super::module_exports::ModuleRoots {
        self.module_roots
            .get_or_init(|| super::module_exports::ModuleRoots::new(self.semantic))
    }

    pub(super) fn async_modules(&self) -> Option<&super::async_modules::Graph> {
        self.async_modules
            .get_or_init(|| super::async_modules::Graph::new(self))
            .as_ref()
    }

    pub(super) fn implementation_of(&self, declaration: NodeId) -> NodeId {
        self.implementations.0[declaration.0 as usize]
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

    /// The record entries each name may hold, read once by `read`.
    pub(super) fn missing_entries(
        &self,
        read: impl FnOnce() -> super::missing_entries::Sources,
    ) -> &super::missing_entries::Sources {
        self.missing_entries.get_or_init(read)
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

/// The declaration whose body a call to `declaration` runs: itself where it has
/// a body, else the first sibling with one under the same name -- the overload
/// signature's implementation. One question of [`ImplementationIndex`], for a
/// pass that runs before any [`LoweringSnapshot`] exists
/// (`generics::function_instantiations`), answered by the same predicates.
pub(in crate::hir) fn implementation_in(
    snapshot: &SemanticSnapshot,
    declaration: NodeId,
) -> NodeId {
    if has_a_body(snapshot, declaration) {
        return declaration;
    }
    let Some(name) = named(snapshot, declaration) else {
        return declaration;
    };
    let mut parent = snapshot.nodes[declaration.0 as usize].parent;
    while let Some(at) = parent
        && snapshot.nodes[at.0 as usize].kind == NodeKind::List
    {
        parent = snapshot.nodes[at.0 as usize].parent;
    }
    let Some(parent) = parent else {
        return declaration;
    };
    children(snapshot, parent)
        .find(|child| has_a_body(snapshot, *child) && named(snapshot, *child) == Some(name))
        .unwrap_or(declaration)
}

fn has_a_body(snapshot: &SemanticSnapshot, id: NodeId) -> bool {
    children(snapshot, id)
        .any(|child| snapshot.nodes[child.0 as usize].kind == NodeKind::Syntax(syntax::BLOCK))
}

/// An answer per node, including identity for native declarations with no body.
struct ImplementationIndex(Vec<NodeId>);

impl ImplementationIndex {
    fn build(snapshot: &SemanticSnapshot) -> Self {
        let ids: Vec<_> = (0..snapshot.nodes.len())
            .map(|at| NodeId(u32::try_from(at).unwrap_or(u32::MAX)))
            .collect();
        let has_body: Vec<_> = ids.iter().map(|id| has_a_body(snapshot, *id)).collect();
        let parents = syntactic_parents(snapshot);
        let mut first = FxHashMap::default();
        for parent in &ids {
            for child in children(snapshot, *parent) {
                if has_body[child.0 as usize]
                    && let Some(name) = named(snapshot, child)
                {
                    // The old scan's `find`: source order, and the first body
                    // with this key wins even if a later body has the same name.
                    first.entry((*parent, name)).or_insert(child);
                }
            }
        }
        Self(
            ids.into_iter()
                .map(|id| {
                    if has_body[id.0 as usize] {
                        return id;
                    }
                    let (Some(parent), Some(name)) = (parents[id.0 as usize], named(snapshot, id))
                    else {
                        return id;
                    };
                    first.get(&(parent, name)).copied().unwrap_or(id)
                })
                .collect(),
        )
    }
}

/// Exactly one level of List flattening, as `FuncBuilder::children` does.
fn children(snapshot: &SemanticSnapshot, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    snapshot.nodes[id.0 as usize]
        .children
        .iter()
        .flat_map(|child| {
            let node = &snapshot.nodes[child.0 as usize];
            if node.kind == NodeKind::List {
                node.children.as_slice()
            } else {
                std::slice::from_ref(child)
            }
        })
        .copied()
}

fn named(snapshot: &SemanticSnapshot, id: NodeId) -> Option<&str> {
    if snapshot.nodes[id.0 as usize].kind == NodeKind::Syntax(syntax::CONSTRUCTOR) {
        return Some(super::CONSTRUCTOR_KEY);
    }
    children(snapshot, id)
        .find(|child| snapshot.nodes[child.0 as usize].kind == NodeKind::Syntax(syntax::IDENTIFIER))
        .and_then(|child| {
            snapshot.nodes[child.0 as usize]
                .text
                .as_ref()
                .and_then(|text| text.as_utf8())
        })
}

/// Memoise List ancestry too: a nested List chain must not become another
/// depth-times-node-count walk while constructing the index.
fn syntactic_parents(snapshot: &SemanticSnapshot) -> Vec<Option<NodeId>> {
    let mut parents = vec![None; snapshot.nodes.len()];
    let mut path = Vec::new();
    for start in 0..snapshot.nodes.len() {
        let mut at = start;
        let answer = loop {
            if let Some(answer) = parents[at] {
                break answer;
            }
            path.push(at);
            let parent = snapshot.nodes[at].parent;
            if let Some(parent) = parent
                && snapshot.nodes[parent.0 as usize].kind == NodeKind::List
            {
                at = parent.0 as usize;
            } else {
                break parent;
            }
        };
        for at in path.drain(..) {
            parents[at] = Some(answer);
        }
    }
    parents.into_iter().map(Option::flatten).collect()
}
