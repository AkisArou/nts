//! One home per allocation site, the decision placement applies.
//!
//! The analysis answers per calling context, and one emitted operation serves
//! every context of its site, so a site's home is the join of its contexts'
//! homes: frame only if every context proves frame, otherwise the heap with
//! the reason of the first context that is not. A cohort is reserved for a
//! sealed region proof (stage 3), which joins the same way. The collector's
//! roots (`roots`) read the same join while the analysis runs, so the homes
//! this publishes are already closed under what the collector can reach.
//!
//! The decision is made for one build mode: `Report::mode`.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{Home, Reason, Report, SiteId};
use crate::hir::{Callee, OpKind, Program, ValueId, escape, undominated_names};

/// The physical storage the lifetime proof can authorize at a live producer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FrameStorage {
    Object,
    String { units: u32 },
}

/// Indexed by function and value in the immutable revision that was solved.
/// A missing entry grants no permission.
#[derive(Default)]
pub(in crate::hir) struct FramePlan(FxHashMap<(usize, ValueId), Option<FrameStorage>>);

impl FramePlan {
    pub(super) fn observe(
        &mut self,
        function: usize,
        value: ValueId,
        storage: Option<FrameStorage>,
    ) {
        self.0
            .entry((function, value))
            .and_modify(|previous| {
                if *previous != storage {
                    *previous = None;
                }
            })
            .or_insert(storage);
    }

    pub(in crate::hir) fn apply(self, program: &mut Program) -> usize {
        let mut placed = 0;
        for ((function, value), storage) in self.0 {
            let Some(storage) = storage else { continue };
            let op = &mut program.funcs[function].values[value.0 as usize];
            match (&mut op.kind, storage) {
                (OpKind::ObjectNew { frame }, FrameStorage::Object) => *frame = true,
                (OpKind::Call { frame, .. }, FrameStorage::String { units }) => {
                    *frame = Some(units);
                }
                _ => unreachable!("frame plan applied to a different producer"),
            }
            placed += 1;
        }
        placed
    }
}

/// RC must be able to name the header wherever it releases its fields.
/// These are placement obligations because a rejected site can become a
/// collector candidate and so invalidate other sites' frame proofs.
pub(super) fn release_obligations(program: &Program) -> Vec<FxHashSet<ValueId>> {
    let by_name: FxHashMap<_, _> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), escape::stores_into(func)))
        .collect();
    let stores = |callee: &Callee| match callee {
        Callee::Direct(name) => Some(by_name.get(name.as_str()).cloned().unwrap_or_default()),
        _ => None,
    };
    program
        .funcs
        .iter()
        .map(|func| {
            if func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .any(|&value| matches!(func.value(value).kind, OpKind::ObjectNew { .. }))
            {
                undominated_names(func, &program.layouts, &stores)
            } else {
                FxHashSet::default()
            }
        })
        .collect()
}

/// A site's placement and the context that decided it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub id: SiteId,
    pub home: Home,
    /// How many analysed contexts the site has.
    pub contexts: usize,
    /// The context whose home is the site's, when they differ.
    pub deciding: Option<String>,
}

/// The join of every context's home of one site. Contexts that agree give
/// their home; otherwise the first heap context's home, which is always
/// sound. A disagreement with no heap context has no single proof.
#[must_use]
pub(super) fn join<'h>(
    homes: impl IntoIterator<Item = (&'h Home, &'h str)>,
) -> (Home, Option<String>) {
    let mut first: Option<&Home> = None;
    let mut agree = true;
    let mut heap: Option<(&Home, &str)> = None;
    for (home, context) in homes {
        match first {
            None => first = Some(home),
            Some(first) if first != home => agree = false,
            Some(_) => {}
        }
        if heap.is_none() && matches!(home, Home::Heap(_)) {
            heap = Some((home, context));
        }
    }
    match (first, agree, heap) {
        (Some(home), true, _) => (home.clone(), None),
        (Some(_), false, Some((home, context))) => (home.clone(), Some(context.to_owned())),
        (None, _, _) | (Some(_), false, None) => (Home::Heap(Reason::ProducerUnproved), None),
    }
}

impl Report {
    /// Each site's one home, in site order.
    #[must_use]
    pub fn placement(&self) -> Vec<Decision> {
        let mut decisions: Vec<Decision> = Vec::new();
        let mut start = 0;
        while start < self.sites.len() {
            let id = &self.sites[start].id;
            let end = start
                + self.sites[start..]
                    .iter()
                    .take_while(|site| &site.id == id)
                    .count();
            let rows = &self.sites[start..end];
            let (home, deciding) =
                join(rows.iter().map(|site| (&site.home, site.context.as_str())));
            decisions.push(Decision {
                id: id.clone(),
                home,
                contexts: rows.len(),
                deciding,
            });
            start = end;
        }
        decisions
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_is_frame_only_when_every_context_is() {
        let heap = Home::Heap(Reason::RepeatedInstances);
        assert_eq!(
            join([(&Home::Frame, "a"), (&Home::Frame, "b")]),
            (Home::Frame, None)
        );
        assert_eq!(
            join([(&Home::Frame, "a"), (&heap, "b")]),
            (heap.clone(), Some("b".to_owned()))
        );
        assert_eq!(join([(&heap, "a"), (&heap, "b")]), (heap, None));
        assert_eq!(
            join([
                (&Home::Frame, "a"),
                (
                    &Home::Cohort {
                        owner: "c".to_owned()
                    },
                    "b"
                )
            ])
            .0,
            Home::Heap(Reason::ProducerUnproved)
        );
    }
}
