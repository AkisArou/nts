//! The overload sibling relation, indexed once for one immutable snapshot.

use rustc_hash::FxHashMap;

use crate::{NodeId, NodeKind, SemanticSnapshot, syntax};

/// The declaration whose body a call to `declaration` runs: itself where it has
/// a body, else the first sibling with one under the same name -- the overload
/// signature's implementation. This answers a single query without an index
/// and uses the same predicates as [`ImplementationIndex`].
#[must_use]
pub fn implementation_in(snapshot: &SemanticSnapshot, declaration: NodeId) -> NodeId {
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
#[derive(Debug)]
pub struct ImplementationIndex(Vec<NodeId>);

impl ImplementationIndex {
    /// Resolve a checked declaration to the sibling that supplies its body.
    #[must_use]
    pub fn implementation_of(&self, declaration: NodeId) -> NodeId {
        self.0[declaration.0 as usize]
    }

    /// Index the overload sibling relation for one immutable snapshot.
    #[must_use]
    pub fn build(snapshot: &SemanticSnapshot) -> Self {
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
        return Some("constructor");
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
