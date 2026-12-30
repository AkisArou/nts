//! Intersect an allocation owner's call positions over the component graph.

use std::cell::OnceCell;
use std::iter::successors;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{BlockId, Boundary, OpKind, Site};

/// Stores preceding this position precede every call it represents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Cut {
    Before(BlockId, usize),
    Nowhere,
}

impl From<Site> for Cut {
    fn from(site: Site) -> Self {
        Self::Before(site.block, site.offset)
    }
}

impl Cut {
    pub(super) fn admits<'a>(
        self,
        store: Site,
        dominators: impl FnOnce() -> &'a [Option<BlockId>],
    ) -> bool {
        let Self::Before(block, offset) = self else {
            return false;
        };
        if store.block == block {
            return store.offset < offset;
        }
        let dominators = dominators();
        ancestors(block, dominators)
            .skip(1)
            .any(|parent| parent == store.block)
    }

    fn intersect<'a>(
        self,
        other: Self,
        dominators: impl FnOnce() -> &'a [Option<BlockId>],
    ) -> Self {
        let (Self::Before(left, left_offset), Self::Before(right, right_offset)) = (self, other)
        else {
            return Self::Nowhere;
        };
        if left == right {
            return Self::Before(left, left_offset.min(right_offset));
        }
        let dominators = dominators();
        let left_chain: FxHashSet<_> = ancestors(left, dominators).collect();
        let common = ancestors(right, dominators).find(|block| left_chain.contains(block));
        match common {
            Some(block) if block == left => self,
            Some(block) if block == right => other,
            // Every operation in a strict dominator precedes both positions.
            Some(block) => Self::Before(block, usize::MAX),
            None => Self::Nowhere,
        }
    }
}

fn ancestors(block: BlockId, dominators: &[Option<BlockId>]) -> impl Iterator<Item = BlockId> + '_ {
    successors(Some(block), |block| dominators[block.0 as usize])
}

/// The immutable route index for this effects analysis. A call position in
/// the owner contributes to every component reachable from its target. Within
/// a component all functions reach one another, including recursive returns
/// to the owner. Intersect positions at joins instead of chasing caller lists
/// again for every read of a field and retaining every path to that read.
pub(super) struct OwnerPositions {
    callees: OnceCell<Vec<Vec<usize>>>,
    by_owner: Vec<OnceCell<FxHashMap<usize, Cut>>>,
}

impl OwnerPositions {
    pub(super) fn new(functions: usize) -> Self {
        Self {
            callees: OnceCell::new(),
            by_owner: (0..functions).map(|_| OnceCell::new()).collect(),
        }
    }

    pub(super) fn cut(
        &self,
        boundary: &Boundary<'_>,
        owner: usize,
        function: usize,
    ) -> Option<Cut> {
        let cuts = self.by_owner[owner].get_or_init(|| self.index(boundary, owner));
        cuts.get(&boundary.graph.components[function]).copied()
    }

    fn index(&self, boundary: &Boundary<'_>, owner: usize) -> FxHashMap<usize, Cut> {
        let body = boundary.body(owner);
        let function = &boundary.funcs[owner];
        let components = &boundary.graph.components;
        let intersect = |left: Cut, right: Cut| left.intersect(right, || body.dominators(function));
        let mut cuts = FxHashMap::default();
        for &site in &body.calls {
            if let OpKind::Call { callee, .. } = &function.value(site.value).kind {
                for &target in boundary.targets(callee) {
                    merge(&mut cuts, components[target], site.into(), intersect);
                }
            }
        }
        if !cuts.is_empty() {
            let callees = self.callees.get_or_init(|| component_callees(boundary));
            propagate(&mut cuts, callees, intersect);
        }
        cuts
    }
}

fn merge(
    cuts: &mut FxHashMap<usize, Cut>,
    target: usize,
    supplied: Cut,
    intersect: impl Fn(Cut, Cut) -> Cut,
) {
    cuts.entry(target)
        .and_modify(|previous| *previous = intersect(*previous, supplied))
        .or_insert(supplied);
}

fn component_callees(boundary: &Boundary<'_>) -> Vec<Vec<usize>> {
    let graph = &boundary.graph;
    let mut callees = vec![Vec::new(); graph.members.len()];
    let mut edges = FxHashSet::default();
    for (target, callers) in graph.callers.iter().enumerate() {
        let target = graph.components[target];
        for &caller in callers {
            let caller = graph.components[caller];
            if caller != target && edges.insert((caller, target)) {
                callees[caller].push(target);
            }
        }
    }
    callees
}

/// Topologically order just the components reachable from this owner's calls.
fn downstream(callees: &[Vec<usize>], roots: impl Iterator<Item = usize>) -> Vec<usize> {
    let mut pending: Vec<_> = roots.map(|component| (component, false)).collect();
    let mut seen = FxHashSet::default();
    let mut postorder = Vec::new();
    while let Some((component, done)) = pending.pop() {
        if done {
            postorder.push(component);
        } else if seen.insert(component) {
            pending.push((component, true));
            pending.extend(callees[component].iter().map(|&target| (target, false)));
        }
    }
    postorder
}

#[cfg(test)]
thread_local! {
    static COMPONENT_VISITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn propagate(
    cuts: &mut FxHashMap<usize, Cut>,
    callees: &[Vec<usize>],
    intersect: impl Fn(Cut, Cut) -> Cut + Copy,
) {
    let order = downstream(callees, cuts.keys().copied());
    for caller in order.into_iter().rev() {
        #[cfg(test)]
        COMPONENT_VISITS.set(COMPONENT_VISITS.get() + 1);
        let supplied = cuts[&caller];
        for &target in &callees[caller] {
            merge(cuts, target, supplied, intersect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::ValueId;

    #[test]
    fn intersection_preserves_exact_precedence() {
        // A fork below 0, plus an unreachable block rooted at 4.
        let dominators = [
            None,
            Some(BlockId(0)),
            Some(BlockId(0)),
            Some(BlockId(1)),
            None,
        ];
        let positions: Vec<_> = (0..5)
            .flat_map(|block| {
                (0..3).map(move |offset| Site {
                    block: BlockId(block),
                    offset,
                    value: ValueId(0),
                })
            })
            .collect();
        for &left in &positions {
            for &right in &positions {
                let left = Cut::from(left);
                let right = Cut::from(right);
                let joined = left.intersect(right, || &dominators);
                for &store in &positions {
                    assert_eq!(
                        joined.admits(store, || &dominators),
                        left.admits(store, || &dominators) && right.admits(store, || &dominators),
                    );
                }
            }
        }
    }

    #[test]
    fn downstream_readers_share_one_owner_position_solve() {
        for n in [64_usize, 128, 256] {
            let mut callees = vec![Vec::new(); n];
            for (at, targets) in callees.iter_mut().enumerate().skip(1) {
                targets.push(at - 1);
            }
            let cut = Cut::Before(BlockId(0), 2);
            let mut cuts = FxHashMap::from_iter([(n - 1, cut)]);
            COMPONENT_VISITS.set(0);
            propagate(&mut cuts, &callees, |left, right| {
                left.intersect(right, || &[])
            });
            assert!((0..n).all(|component| cuts[&component] == cut));
            assert_eq!(COMPONENT_VISITS.get(), n);
        }
    }
}
