//! Stack exhaustion is a language throw. Decide which bodies raise it before
//! asking which callees need to carry a raise.
//!
//! Preparation places the checks, on the cycles of the prepared program
//! (`hir::stack_checks`). What it needs from here is that a raise can leave
//! a body on a cycle: a named body on a cycle of this graph raises even when
//! nothing in it throws, so its callers test for one. A body that reaches a
//! callee this graph cannot resolve already raises, which is how a cycle
//! through a value or a builtin's callback is carried.

use rustc_hash::{FxHashMap, FxHashSet};

use super::raising_reachability::Reached;
use super::{
    FuncBuilder, SemanticSnapshot, declares_a_class, names_a_body, the_constructor_declared_by,
    the_function_of,
};

/// The synchronous symbols on a cycle of the program's calls that lower a
/// body: a function, method or accessor, or a class whose constructor is
/// written (a default one is emitted inline and raises nothing). `calls` are
/// the synchronous bodies' edges, `asynchronous` the `async` bodies'. Both
/// grow the stack, so the cycles are of their union; only a synchronous body
/// becomes a raiser, since an `async` one rejects.
pub(super) fn raisers(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder<'_>,
    calls: &FxHashMap<u32, Vec<Reached>>,
    asynchronous: &FxHashMap<u32, Vec<Reached>>,
) -> FxHashSet<u32> {
    let mut graph = calls.clone();
    for (&symbol, edges) in asynchronous {
        graph
            .entry(symbol)
            .or_default()
            .extend(edges.iter().copied());
    }
    let names: Vec<_> = graph.keys().copied().collect();
    let indices: FxHashMap<_, _> = names
        .iter()
        .enumerate()
        .map(|(index, &symbol)| (symbol, index))
        .collect();
    let edges: Vec<Vec<_>> = names
        .iter()
        .map(|symbol| {
            graph[symbol]
                .iter()
                .filter_map(|edge| indices.get(&edge.body()?).copied())
                .collect()
        })
        .collect();
    let components = super::super::strongly_connected(&edges);
    names
        .into_iter()
        .enumerate()
        .filter(|(from, symbol)| {
            calls.contains_key(symbol)
                && edges[*from]
                    .iter()
                    .any(|&to| components[*from] == components[to])
                && lowers_a_body(snapshot, probe, *symbol)
        })
        .map(|(_, symbol)| symbol)
        .collect()
}

fn lowers_a_body(snapshot: &SemanticSnapshot, probe: &FuncBuilder<'_>, symbol: u32) -> bool {
    snapshot.symbols.get(symbol as usize).is_some_and(|record| {
        record.declarations.iter().any(|&declaration| {
            let body = probe.implementation_of(the_function_of(probe, declaration));
            if probe.kind_of(body).is_some_and(declares_a_class) {
                the_constructor_declared_by(probe, body).is_some()
            } else {
                names_a_body(probe.kind_of(body))
            }
        })
    })
}
