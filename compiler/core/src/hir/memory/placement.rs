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

use super::{Home, Reason, Report, SiteId};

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
        (None, _, _) => (Home::Heap(Reason::ProducerUnproved), None),
        (Some(home), true, _) => (home.clone(), None),
        (Some(_), false, Some((home, context))) => (home.clone(), Some(context.to_owned())),
        (Some(_), false, None) => (Home::Heap(Reason::ProducerUnproved), None),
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
