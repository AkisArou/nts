//! What a provider's own `instanceof` tests leave of a linked union.
//!
//! The provider was checked against the library's interfaces, and an interface
//! is not the class: after `if (item instanceof PlainTime) return`, the checker
//! still counts the library's `Temporal.PlainTime` among what `item` can be.
//! Once the link makes that arm the class itself, the test has excluded it, as
//! the checker would have said of the class. [`narrow`] says it here, for a
//! name nothing assigns, along the paths whose tests decide it.
//!
//! The arm a test keeps is the class too. For a generic class the checker
//! answers `ZonedDateTime<any>`, as it must of an interface it cannot relate to
//! the class; the name was declared to hold the linked instance, and holds it.

use nts_semantic_schema::{NodeData, SemanticSnapshot, SymbolId, TypeId, TypeKind, syntax, walk};
use rustc_hash::{FxHashMap, FxHashSet};

use super::NodeId;

/// Drop each arm of `classes` that an earlier test excludes from the provider's
/// reads of a name, and read the arm a test keeps as its linked instance.
pub(super) fn narrow(snapshot: &mut SemanticSnapshot, classes: &FxHashMap<SymbolId, TypeId>) {
    let instances = kept_instances(snapshot, classes);
    snapshot.node_types.extend(instances);
    let mut unions: FxHashMap<Vec<TypeId>, TypeId> = FxHashMap::default();
    for (at, record) in snapshot.types.iter().enumerate() {
        if let (TypeKind::Union(parts), Ok(at)) = (&record.kind, u32::try_from(at)) {
            unions.entry(parts.clone()).or_insert(TypeId(at));
        }
    }
    let assigned = assigned(snapshot);
    let mut reads = Vec::new();
    for at in 0..snapshot.nodes.len() {
        let Ok(at) = u32::try_from(at) else { break };
        let read = NodeId(at);
        if !provided(snapshot, read) || walk::kind_of(snapshot, read) != Some(syntax::IDENTIFIER) {
            continue;
        }
        let Some(name) = snapshot.nodes[read.0 as usize].symbol else {
            continue;
        };
        let Some(TypeKind::Union(parts)) = snapshot
            .node_types
            .get(&read)
            .map(|ty| &snapshot.types[ty.0 as usize].kind)
        else {
            continue;
        };
        let class_of = |part: &TypeId| {
            snapshot.types[part.0 as usize]
                .symbol
                .filter(|symbol| classes.contains_key(symbol))
        };
        if assigned.contains(&name) || !parts.iter().any(|part| class_of(part).is_some()) {
            continue;
        }
        let excluded = excluded(snapshot, read, name);
        let left: Vec<TypeId> = parts
            .iter()
            .copied()
            .filter(|part| class_of(part).is_none_or(|class| !excluded.contains(&class)))
            .collect();
        if left.len() < parts.len() && !left.is_empty() {
            reads.push((read, left));
        }
    }
    for (read, left) in reads {
        let ty = match left.as_slice() {
            [only] => *only,
            _ => *unions.entry(left.clone()).or_insert_with(|| {
                let ty = TypeId(u32::try_from(snapshot.types.len()).unwrap_or(u32::MAX));
                snapshot.types.push(nts_semantic_schema::TypeRecord {
                    kind: TypeKind::Union(left),
                    symbol: None,
                });
                ty
            }),
        };
        snapshot.node_types.insert(read, ty);
    }
}

/// Each provider read of a name as a linked class with unknown arguments, where
/// the name's declaration admits the class's linked instance.
fn kept_instances(
    snapshot: &SemanticSnapshot,
    classes: &FxHashMap<SymbolId, TypeId>,
) -> Vec<(NodeId, TypeId)> {
    let open = |ty: TypeId| {
        let instance = *classes.get(&snapshot.types[ty.0 as usize].symbol?)?;
        let arguments = snapshot.type_arguments.get(&ty)?;
        let unknown =
            |argument: &TypeId| matches!(snapshot.types[argument.0 as usize].kind, TypeKind::Any);
        (!arguments.is_empty() && arguments.iter().all(unknown)).then_some(instance)
    };
    let admits = |name: SymbolId, instance: TypeId| {
        snapshot.symbols[name.0 as usize]
            .declarations
            .iter()
            .filter_map(|declaration| snapshot.node_types.get(declaration))
            .any(
                |&declared| match &snapshot.types[declared.0 as usize].kind {
                    TypeKind::Union(parts) => parts.contains(&instance),
                    _ => declared == instance,
                },
            )
    };
    snapshot
        .node_types
        .iter()
        .filter(|(read, _)| {
            walk::kind_of(snapshot, **read) == Some(syntax::IDENTIFIER)
                && provided(snapshot, **read)
        })
        .filter_map(|(read, ty)| {
            let instance = open(*ty)?;
            let name = snapshot.nodes[read.0 as usize].symbol?;
            admits(name, instance).then_some((*read, instance))
        })
        .collect()
}

fn provided(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    let source = snapshot.nodes[node.0 as usize].origin.location.file;
    snapshot
        .sources
        .get(source.0 as usize)
        .is_some_and(|source| source.bundled.is_some())
}

/// The names a provider assigns after declaring them.
fn assigned(snapshot: &SemanticSnapshot) -> FxHashSet<SymbolId> {
    let mut names = FxHashSet::default();
    for at in 0..snapshot.nodes.len() {
        let Ok(at) = u32::try_from(at) else { break };
        let node = NodeId(at);
        let target = match walk::kind_of(snapshot, node) {
            Some(syntax::BINARY_EXPRESSION) => match binary(snapshot, node) {
                Some((left, operator, _))
                    if (syntax::EQUALS_TOKEN..=syntax::CARET_EQUALS_TOKEN).contains(&operator) =>
                {
                    Some(left)
                }
                _ => None,
            },
            Some(syntax::PREFIX_UNARY_EXPRESSION | syntax::POSTFIX_UNARY_EXPRESSION) => {
                walk::child(snapshot, node, "operand")
            }
            Some(syntax::FOR_OF_STATEMENT | syntax::FOR_IN_STATEMENT) => {
                walk::child(snapshot, node, "initializer")
            }
            _ => None,
        };
        let mut pending: Vec<NodeId> = target.into_iter().collect();
        while let Some(target) = pending.pop() {
            match walk::kind_of(snapshot, target) {
                Some(syntax::IDENTIFIER) => names.extend(snapshot.nodes[target.0 as usize].symbol),
                // A member written through a name does not assign the name.
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {}
                _ => pending.extend(walk::children(snapshot, target)),
            }
        }
    }
    names
}

/// The classes `read` cannot hold an instance of, by the tests on the way to it
/// from its function's entry.
fn excluded(snapshot: &SemanticSnapshot, read: NodeId, name: SymbolId) -> FxHashSet<SymbolId> {
    let mut classes = FxHashSet::default();
    let mut at = read;
    while let Some(parent) = walk::parent(snapshot, at) {
        let on = |slot| walk::child(snapshot, parent, slot) == Some(at);
        let mut decided = |condition: Option<NodeId>, truth| {
            if let Some(condition) = condition {
                decide(snapshot, condition, truth, name, &mut classes);
            }
        };
        match walk::kind_of(snapshot, parent) {
            Some(syntax::BLOCK | syntax::SOURCE_FILE) => {
                for before in walk::children(snapshot, parent)
                    .into_iter()
                    .take_while(|&statement| statement != at)
                    .filter(|&statement| {
                        walk::kind_of(snapshot, statement) == Some(syntax::IF_STATEMENT)
                            && walk::child(snapshot, statement, "thenStatement")
                                .is_some_and(|then| leaves(snapshot, then))
                    })
                {
                    decided(walk::child(snapshot, before, "expression"), false);
                }
            }
            Some(syntax::IF_STATEMENT) => {
                let test = walk::child(snapshot, parent, "expression");
                if on("elseStatement") {
                    decided(test, false);
                } else if on("thenStatement") {
                    decided(test, true);
                }
            }
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                let test = walk::child(snapshot, parent, "condition");
                if on("whenFalse") {
                    decided(test, false);
                } else if on("whenTrue") {
                    decided(test, true);
                }
            }
            Some(syntax::BINARY_EXPRESSION) => match binary(snapshot, parent) {
                Some((left, syntax::BAR_BAR_TOKEN, right)) if right == at => {
                    decided(Some(left), false);
                }
                Some((left, syntax::AMPERSAND_AMPERSAND_TOKEN, right)) if right == at => {
                    decided(Some(left), true);
                }
                _ => {}
            },
            _ => {}
        }
        at = parent;
    }
    classes
}

/// Add the classes `condition` rules out for `name` when it comes out `truth`.
fn decide(
    snapshot: &SemanticSnapshot,
    condition: NodeId,
    truth: bool,
    name: SymbolId,
    classes: &mut FxHashSet<SymbolId>,
) {
    let mut pending = vec![(condition, truth)];
    while let Some((condition, truth)) = pending.pop() {
        let Some(condition) = walk::through_value_wrappers(snapshot, condition) else {
            continue;
        };
        let node = &snapshot.nodes[condition.0 as usize];
        match (walk::kind_of(snapshot, condition), &node.data) {
            (Some(syntax::PREFIX_UNARY_EXPRESSION), NodeData::Children { small, .. })
                if small & syntax::prefix_operator::MASK
                    == syntax::prefix_operator::EXCLAMATION =>
            {
                pending.extend(node.children.first().map(|operand| (*operand, !truth)));
            }
            (Some(syntax::BINARY_EXPRESSION), _) => match binary(snapshot, condition) {
                Some((left, syntax::BAR_BAR_TOKEN, right)) if !truth => {
                    pending.extend([(left, false), (right, false)]);
                }
                Some((left, syntax::AMPERSAND_AMPERSAND_TOKEN, right)) if truth => {
                    pending.extend([(left, true), (right, true)]);
                }
                Some((left, syntax::INSTANCEOF_KEYWORD, right))
                    if !truth && snapshot.nodes[left.0 as usize].symbol == Some(name) =>
                {
                    classes.extend(
                        snapshot.nodes[right.0 as usize]
                            .symbol
                            .map(|class| walk::denoted(snapshot, class)),
                    );
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// Whether control never passes the end of `statement`.
fn leaves(snapshot: &SemanticSnapshot, statement: NodeId) -> bool {
    let mut at = statement;
    loop {
        match walk::kind_of(snapshot, at) {
            Some(syntax::RETURN_STATEMENT | syntax::THROW_STATEMENT) => return true,
            Some(syntax::BLOCK) => match walk::children(snapshot, at).last() {
                Some(last) => at = *last,
                None => return false,
            },
            _ => return false,
        }
    }
}

fn binary(snapshot: &SemanticSnapshot, node: NodeId) -> Option<(NodeId, u16, NodeId)> {
    let parts = walk::children(snapshot, node);
    let [left, operator, right] = parts.as_slice() else {
        return None;
    };
    Some((*left, walk::kind_of(snapshot, *operator)?, *right))
}
