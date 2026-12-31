//! Shared evidence for private functions with every caller known.
use super::{FuncBuilder, NodeId, SymbolId, syntax};
use nts_semantic_schema::walk;
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Debug, Default)]
pub(super) struct Functions {
    references: FxHashMap<SymbolId, Vec<NodeId>>,
    calls: FxHashMap<NodeId, Vec<NodeId>>,
    closed: FxHashSet<NodeId>,
    published: FxHashSet<SymbolId>,
    namespace_exports: FxHashSet<SymbolId>,
}

/// The bindings a module's namespace object has, among all the `published`
/// ones: its holder can read any of them, by a name no source spells.
pub(super) fn namespace_exports(
    probe: &FuncBuilder,
    published: &FxHashSet<SymbolId>,
) -> FxHashSet<SymbolId> {
    let snapshot = probe.snapshot;
    let mut namespace_importers = FxHashSet::default();
    let mut namespaces = FxHashSet::default();
    for (at, node) in snapshot.nodes.iter().enumerate() {
        let at = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        if node.kind == nts_semantic_schema::NodeKind::Syntax(syntax::NAMESPACE_IMPORT) {
            let target = probe
                .name_node(at)
                .and_then(|name| snapshot.node_types.get(&name))
                .and_then(|&ty| super::module_namespaces::module_of_namespace(snapshot, ty));
            if let Some(target) = target {
                namespaces.insert(target);
            } else {
                namespace_importers.insert(node.origin.location.file);
            }
        } else if super::imports_dynamically(snapshot, at) {
            let Some((module, _)) = super::dynamic_import_target(snapshot, at) else {
                return published.clone();
            };
            namespaces.insert(module);
        }
    }
    // A namespace import publishes its resolved module, even when the
    // same file also imports individual bindings from other modules.
    // Keep all of the importer's dependencies for unresolved namespaces.
    for module in &snapshot.modules {
        if namespace_importers.contains(&module.file) {
            namespaces.extend(module.imports.iter().map(|import| import.0 as usize));
        }
    }
    // A re-export of a namespace makes the same module's bindings
    // available even if no source file writes a namespace import for it.
    for (index, module) in snapshot.modules.iter().enumerate() {
        if probe
            .node(module.root)
            .symbol
            .is_some_and(|symbol| published.contains(&symbol))
        {
            namespaces.insert(index);
        }
    }
    namespaces
        .into_iter()
        .filter_map(|index| snapshot.modules.get(index))
        .flat_map(|module| &module.exports)
        .map(|(_, symbol)| walk::denoted(snapshot, *symbol))
        .collect()
}

/// Every binding a module exports.
pub(super) fn published(snapshot: &nts_semantic_schema::SemanticSnapshot) -> FxHashSet<SymbolId> {
    snapshot
        .modules
        .iter()
        .flat_map(|module| &module.exports)
        .map(|(_, symbol)| walk::denoted(snapshot, *symbol))
        .collect()
}

impl Functions {
    pub(super) fn collect(probe: &FuncBuilder) -> Self {
        let snapshot = probe.snapshot;
        let mut out = Self::default();
        for (at, node) in snapshot.nodes.iter().enumerate() {
            let at = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
            if node.kind == nts_semantic_schema::NodeKind::Syntax(syntax::IDENTIFIER)
                && let Some(symbol) = node.symbol
            {
                out.references
                    .entry(walk::denoted(snapshot, symbol))
                    .or_default()
                    .push(at);
            }
        }
        for (call, target) in &snapshot.call_targets {
            if let Some(callee) = target.callee {
                out.calls.entry(callee).or_default().push(*call);
            }
        }
        out.published = published(snapshot);
        out.namespace_exports = namespace_exports(probe, &out.published);
        for declaration in out.calls.keys().copied() {
            if function_is_closed(probe, declaration, &out.references, &out.published) {
                out.closed.insert(declaration);
            }
        }
        for calls in out.calls.values_mut() {
            calls.sort_unstable_by_key(|call| call.0);
        }
        out
    }

    pub(super) fn is_closed(&self, declaration: NodeId) -> bool {
        self.closed.contains(&declaration)
    }

    /// Whether every mention of the function `declaration` calls it, or names
    /// it for a module to import. A generic function has no copy but the ones
    /// its calls ask for, so exporting it hands out no other way in.
    pub(super) fn is_only_called(&self, probe: &FuncBuilder, declaration: NodeId) -> bool {
        if self.is_closed(declaration) {
            return true;
        }
        probe.kind_of(declaration) == Some(syntax::FUNCTION_DECLARATION)
            && super::is_generic_function(probe.snapshot, declaration)
            && probe.name_node(declaration).is_some_and(|name| {
                probe.node(name).symbol.is_some_and(|symbol| {
                    let symbol = walk::denoted(probe.snapshot, symbol);
                    !self.namespace_exports.contains(&symbol)
                        && has_one_plain_declaration(probe, declaration, symbol)
                        && self
                            .references
                            .get(&symbol)
                            .into_iter()
                            .flatten()
                            .all(|&reference| {
                                reference == name
                                    || names_a_module_binding(probe, reference)
                                    || calls_directly(probe, declaration, reference)
                            })
                })
            })
    }

    pub(super) fn references(&self) -> &FxHashMap<SymbolId, Vec<NodeId>> {
        &self.references
    }

    /// A named function that the source never reads as a value or calls.
    /// Exporting it makes it available to callers after module evaluation.
    pub(super) fn only_published(&self, probe: &FuncBuilder, declaration: NodeId) -> bool {
        if probe.kind_of(declaration) != Some(syntax::FUNCTION_DECLARATION) {
            return false;
        }
        let Some(name) = probe.name_node(declaration) else {
            return false;
        };
        let Some(symbol) = probe.node(name).symbol else {
            return false;
        };
        let symbol = walk::denoted(probe.snapshot, symbol);
        self.published.contains(&symbol)
            && !self.namespace_exports.contains(&symbol)
            && probe.snapshot.symbols[symbol.0 as usize]
                .declarations
                .as_slice()
                == [declaration]
            && self.references.get(&symbol).is_some_and(|references| {
                references.iter().all(|&reference| {
                    reference == name
                        || probe.syntactic_parent(reference).is_some_and(|parent| {
                            matches!(
                                probe.kind_of(parent),
                                Some(syntax::EXPORT_SPECIFIER | syntax::IMPORT_SPECIFIER)
                            )
                        })
                })
            })
    }

    /// A plain, unwritten parameter of a closed helper. Defaults, rest and
    /// optional parameters need an additional supply and are not proved here.
    pub(super) fn parameter(
        &self,
        probe: &FuncBuilder,
        declaration: NodeId,
        position: u32,
    ) -> Option<(NodeId, SymbolId)> {
        if !self.is_closed(declaration) {
            return None;
        }
        let parameter = *super::parameters_of(probe, declaration).get(position as usize)?;
        if probe.default_of(parameter).is_some()
            || probe.children(parameter).into_iter().any(|child| {
                matches!(
                    probe.kind_of(child),
                    Some(syntax::DOT_DOT_DOT_TOKEN | syntax::QUESTION_TOKEN)
                )
            })
        {
            return None;
        }
        let name = probe.name_node(parameter)?;
        if probe.kind_of(name) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = walk::denoted(probe.snapshot, probe.node(name).symbol?);
        if probe
            .snapshot
            .symbols
            .get(symbol.0 as usize)?
            .declarations
            .as_slice()
            != [parameter]
            || self
                .references
                .get(&symbol)
                .into_iter()
                .flatten()
                .any(|reference| *reference != name && probe.stands_on_the_target_side(*reference))
        {
            return None;
        }
        Some((name, symbol))
    }

    /// Every actual value entering the parameter denoted by this identifier.
    /// An escaping/exported helper or even one unresolved call gives no proof.
    pub(super) fn inputs(&self, probe: &FuncBuilder, source: NodeId) -> Option<Vec<NodeId>> {
        let symbol = walk::denoted(probe.snapshot, probe.node(source).symbol?);
        let [parameter] = probe
            .snapshot
            .symbols
            .get(symbol.0 as usize)?
            .declarations
            .as_slice()
        else {
            return None;
        };
        if probe.kind_of(*parameter) != Some(syntax::PARAMETER) {
            return None;
        }
        let declaration = walk::parent(probe.snapshot, *parameter)?;
        let position = u32::try_from(
            super::parameters_of(probe, declaration)
                .iter()
                .position(|at| at == parameter)?,
        )
        .ok()?;
        self.parameter(probe, declaration, position)?;
        let calls = self.calls.get(&declaration)?;
        if calls.is_empty() {
            return None;
        }
        calls
            .iter()
            .map(|call| {
                let arguments = probe.call_site(*call)?.arguments(probe);
                if arguments
                    .iter()
                    .any(|at| probe.kind_of(*at) == Some(syntax::SPREAD_ELEMENT))
                {
                    return None;
                }
                arguments.get(position as usize).copied()
            })
            .collect()
    }
}

fn function_is_closed(
    probe: &FuncBuilder,
    declaration: NodeId,
    references: &FxHashMap<SymbolId, Vec<NodeId>>,
    exported: &FxHashSet<SymbolId>,
) -> bool {
    if probe.kind_of(declaration) != Some(syntax::FUNCTION_DECLARATION) {
        return false;
    }
    let Some(name) = probe.name_node(declaration) else {
        return false;
    };
    let Some(symbol) = probe.node(name).symbol else {
        return false;
    };
    let symbol = walk::denoted(probe.snapshot, symbol);
    if exported.contains(&symbol)
        || probe
            .node(declaration)
            .modifiers
            .contains(nts_semantic_schema::DeclarationModifiers::EXPORT)
        || !has_one_plain_declaration(probe, declaration, symbol)
    {
        return false;
    }
    references
        .get(&symbol)
        .into_iter()
        .flatten()
        .all(|&reference| reference == name || calls_directly(probe, declaration, reference))
}

/// Whether `declaration` is all `symbol` names, and takes no `this`.
fn has_one_plain_declaration(probe: &FuncBuilder, declaration: NodeId, symbol: SymbolId) -> bool {
    super::super::generics::declared_signature(probe.snapshot, declaration)
        .is_some_and(|signature| signature.this_type.is_none())
        && probe
            .snapshot
            .symbols
            .get(symbol.0 as usize)
            .is_some_and(|record| record.declarations.as_slice() == [declaration])
}

/// Whether `reference` is the callee of a call that runs `declaration`.
fn calls_directly(probe: &FuncBuilder, declaration: NodeId, reference: NodeId) -> bool {
    walk::parent(probe.snapshot, reference).is_some_and(|call| {
        probe
            .call_site(call)
            .is_some_and(|site| site.callee == reference)
            && probe
                .snapshot
                .call_targets
                .get(&call)
                .and_then(|target| target.callee)
                == Some(declaration)
    })
}

/// Whether `reference` is a name an import or an export clause lists.
fn names_a_module_binding(probe: &FuncBuilder, reference: NodeId) -> bool {
    probe.syntactic_parent(reference).is_some_and(|parent| {
        matches!(
            probe.kind_of(parent),
            Some(syntax::IMPORT_CLAUSE | syntax::IMPORT_SPECIFIER | syntax::EXPORT_SPECIFIER)
        )
    })
}

pub(super) fn enclosing_function(probe: &FuncBuilder, node: NodeId) -> Option<NodeId> {
    let mut at = walk::parent(probe.snapshot, node);
    while let Some(node) = at {
        if matches!(
            probe.kind_of(node),
            Some(
                syntax::FUNCTION_DECLARATION
                    | syntax::FUNCTION_EXPRESSION
                    | syntax::ARROW_FUNCTION
                    | syntax::METHOD_DECLARATION
                    | syntax::CONSTRUCTOR
                    | syntax::GET_ACCESSOR
                    | syntax::SET_ACCESSOR
            )
        ) {
            return Some(node);
        }
        at = walk::parent(probe.snapshot, node);
    }
    None
}
