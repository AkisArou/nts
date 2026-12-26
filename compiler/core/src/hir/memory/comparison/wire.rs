//! Versioned projection of the placement comparison: every calling context
//! whose site's stage-2 placement differs from today's, with the facts that
//! decided it. A context is judged by its site's one placement (the join of
//! every context, `memory::placement`), since that is what emission applies;
//! its own home and witness stay beside it. A pure reading of the report,
//! like the census, whose wire kinds it shares; a change of field meaning
//! bumps `VERSION`.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use super::super::census::{
    CensusHomeKind, CensusId, CensusMultiplicity, CensusOrigin, CensusReason, home_wire, wire_kinds,
};
use super::super::report::{Edge, Hold, Holder, LegacyAgreement, Report, Root, Site};
use super::super::{Decision, SiteId};

const VERSION: u32 = 4;

wire_kinds! { AgreementKind {
    Conservative => "conservative",
    Proved => "proved",
    Unmapped => "unmapped",
}}

wire_kinds! { EdgeKind {
    Scope => "scope",
    Exposure => "exposure",
    Stored => "stored",
    Joined => "joined",
}}

wire_kinds! { RootKind {
    Scope => "scope",
    Returned => "returned",
    Outside => "outside",
    Unknown => "unknown",
    Joined => "joined",
}}

#[derive(Debug, Serialize)]
pub struct Comparison {
    pub schema: u32,
    /// The analysis's own failure: every home is then that heap reason.
    pub failure: Option<CensusReason>,
    pub comparison_failure: Option<String>,
    pub complete_inputs: bool,
    /// Site contexts compared, and how many of them agree.
    pub contexts: usize,
    pub agreeing: usize,
    pub differences: Vec<Difference>,
    /// Storage witnesses for all call-result strings with a frame capacity.
    pub string_storage: Vec<StringStorage>,
    /// Every lifetime proof a difference names, with the proofs it rests on.
    pub proofs: Vec<WireProof>,
}

#[derive(Debug, Serialize)]
pub struct StringStorage {
    pub id: CensusId,
    pub context_id: usize,
    pub context: String,
    pub units: u32,
}

#[derive(Debug, Serialize)]
pub struct Difference {
    pub id: CensusId,
    pub origin: CensusOrigin,
    pub context_id: usize,
    pub context: String,
    /// The site's placement against today's homes.
    pub agreement: AgreementKind,
    /// This context's own home.
    pub home: CensusHomeKind,
    pub owner: Option<String>,
    pub reason: Option<CensusReason>,
    /// The site's one home, joined over its contexts.
    pub placement: WirePlacement,
    /// The emitted variants this context reaches, with today's home in each.
    pub today: Vec<TodayVariant>,
    /// Why a variant this context reaches could not be observed.
    pub today_unknown: Option<String>,
    pub witness: Witness,
}

/// A site's placement: frame only if every context proves frame, otherwise
/// the deciding context's heap reason.
#[derive(Debug, Serialize)]
pub struct WirePlacement {
    pub home: CensusHomeKind,
    pub owner: Option<String>,
    pub reason: Option<CensusReason>,
    /// How many analysed contexts the site has.
    pub contexts: usize,
    /// The context whose home is the site's, when the contexts disagree.
    pub deciding: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TodayVariant {
    pub function: String,
    pub home: String,
}

#[derive(Debug, Serialize)]
pub struct Witness {
    pub obligations: Vec<CensusReason>,
    pub multiplicity: CensusMultiplicity,
    pub retention_frontier: String,
    pub edge: WireEdge,
    pub root: WireRoot,
    pub holders: Vec<WireHold>,
    pub proofs: Vec<usize>,
}

/// The last edge that raised the bound.
#[derive(Debug, Serialize)]
pub struct WireEdge {
    pub kind: EdgeKind,
    pub hold: Option<WireHold>,
}

/// Where the chain of proofs behind the bound starts.
#[derive(Debug, Serialize)]
pub struct WireRoot {
    pub kind: RootKind,
    pub holder: Option<String>,
    pub detail: Option<String>,
    pub reason: Option<CensusReason>,
}

#[derive(Debug, Serialize)]
pub struct WireHold {
    pub slot: String,
    pub holder: String,
}

#[derive(Debug, Serialize)]
pub struct WireProof {
    pub id: usize,
    pub object: String,
    pub bound: String,
    pub causes: Vec<usize>,
    pub edge: String,
}

impl Report {
    /// Pure projection of the comparison `compare_legacy` published, each
    /// context judged by its site's placement; it reruns nothing.
    #[must_use]
    pub fn comparison(&self) -> Comparison {
        let mut agreeing = 0;
        let mut named = BTreeSet::new();
        let mut differences = Vec::new();
        let placement: BTreeMap<SiteId, Decision> = self
            .placement()
            .into_iter()
            .map(|decision| (decision.id.clone(), decision))
            .collect();
        for site in &self.sites {
            let decision = &placement[&site.id];
            let agreement = match site.legacy_agreement_at(&decision.home) {
                LegacyAgreement::Agrees => {
                    agreeing += 1;
                    continue;
                }
                LegacyAgreement::Conservative(_) => AgreementKind::Conservative,
                LegacyAgreement::Proved => AgreementKind::Proved,
                LegacyAgreement::Unmapped(_) => AgreementKind::Unmapped,
            };
            named.extend(site.proofs.iter().copied());
            differences.push(self.difference(site, agreement, decision));
        }
        differences.sort_by(|left, right| {
            (
                &left.id.function,
                left.id.value,
                left.id.storage.as_str(),
                left.context_id,
            )
                .cmp(&(
                    &right.id.function,
                    right.id.value,
                    right.id.storage.as_str(),
                    right.context_id,
                ))
        });
        Comparison {
            schema: VERSION,
            failure: self.failure.as_ref().map(Into::into),
            comparison_failure: self.comparison_failure.clone(),
            complete_inputs: self.comparison_inputs.complete,
            contexts: self.sites.len(),
            agreeing,
            differences,
            string_storage: self
                .sites
                .iter()
                .filter_map(|site| {
                    Some(StringStorage {
                        id: (&site.id).into(),
                        context_id: site.context_id.0,
                        context: site.context.clone(),
                        units: site.string_frame_units?,
                    })
                })
                .collect(),
            proofs: self.proof_closure(named),
        }
    }

    fn difference(&self, site: &Site, agreement: AgreementKind, decision: &Decision) -> Difference {
        let (home, owner, reason) = home_wire(&site.home);
        let placement = {
            let (home, owner, reason) = home_wire(&decision.home);
            WirePlacement {
                home,
                owner,
                reason,
                contexts: decision.contexts,
                deciding: decision.deciding.clone(),
            }
        };
        let (edge, hold) = match &site.reached.edge {
            Edge::Scope => (EdgeKind::Scope, None),
            Edge::Exposure => (EdgeKind::Exposure, None),
            Edge::Stored(hold) => (EdgeKind::Stored, Some(self.hold(hold))),
            Edge::Joined => (EdgeKind::Joined, None),
        };
        let mut root = WireRoot {
            kind: RootKind::Scope,
            holder: None,
            detail: None,
            reason: None,
        };
        match &site.reached.root {
            Root::Scope(holder) => root.holder = Some(self.holder(holder)),
            Root::Returned { context } => {
                root.kind = RootKind::Returned;
                root.detail = Some(context.clone());
            }
            Root::Outside(detail) => {
                root.kind = RootKind::Outside;
                root.detail = Some(detail.clone());
            }
            Root::Unknown(reason) => {
                root.kind = RootKind::Unknown;
                root.reason = Some(reason.into());
            }
            Root::Joined(holder) => {
                root.kind = RootKind::Joined;
                root.holder = Some(self.holder(holder));
            }
        }
        Difference {
            id: (&site.id).into(),
            origin: (&site.origin).into(),
            context_id: site.context_id.0,
            context: site.context.clone(),
            agreement,
            home,
            owner,
            reason,
            placement,
            today: site
                .legacy_variants
                .iter()
                .map(|variant| TodayVariant {
                    function: variant.function.clone(),
                    home: variant.home.clone(),
                })
                .collect(),
            today_unknown: site.legacy_unknown.clone(),
            witness: Witness {
                obligations: site.obligations.iter().map(Into::into).collect(),
                multiplicity: (&site.multiplicity).into(),
                retention_frontier: site.retention_frontier.clone(),
                edge: WireEdge { kind: edge, hold },
                root,
                holders: site.holders.iter().map(|hold| self.hold(hold)).collect(),
                proofs: site.proofs.clone(),
            },
        }
    }

    fn hold(&self, hold: &Hold) -> WireHold {
        WireHold {
            slot: hold.slot.clone(),
            holder: self.holder(&hold.holder),
        }
    }

    /// A holder by the same identities the report publishes: a site and the
    /// key of its context, a weak class by name, or outside storage.
    fn holder(&self, holder: &Holder) -> String {
        match holder {
            Holder::Site { id, context } => format!(
                "site {}:%{}:{} in {}",
                id.function,
                id.value,
                super::super::census::CensusStorageKind::from(id.storage).as_str(),
                self.context(*context).map_or_else(
                    || format!("context {}", context.0),
                    |view| view.key.to_owned()
                )
            ),
            Holder::Class(name) => format!("class {name}"),
            Holder::External(name) => format!("external {name}"),
        }
    }

    /// The named proofs and every proof they rest on, once each, by id.
    /// Shared premises are published once, so the size stays linear.
    fn proof_closure(&self, named: BTreeSet<usize>) -> Vec<WireProof> {
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = named.into_iter().collect();
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            if let Some(proof) = self.proofs.get(id) {
                pending.extend(proof.causes.iter().copied());
            }
        }
        seen.into_iter()
            .filter_map(|id| self.proofs.get(id))
            .map(|proof| WireProof {
                id: proof.id,
                object: proof.object.clone(),
                bound: proof.bound.clone(),
                causes: proof.causes.clone(),
                edge: proof.edge.clone(),
            })
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::super::report::{Proof, Reached};
    use super::super::super::{
        ContextId, Home, LegacyVariant, Multiplicity, Reason, RetainedBytes, SiteId, Storage,
    };
    use super::*;
    use nts_diagnostics::{Location, SourceId, Span};

    fn site(value: u32, home: Home, today: &[&str]) -> Site {
        Site {
            id: SiteId {
                function: "fixture".to_owned(),
                value,
                storage: Storage::Object,
            },
            origin: nts_semantic_schema::Origin::source(Location {
                file: SourceId(0),
                span: Span::new(value, value + 1),
            }),
            context: "root".to_owned(),
            context_id: ContextId(0),
            multiplicity: Multiplicity::One {
                witness: "single activation".to_owned(),
            },
            retention_frontier: "frame root".to_owned(),
            bytes_held_to_frontier: RetainedBytes::Unknown {
                witness: "footprint unsealed".to_owned(),
            },
            home,
            string_frame_units: None,
            obligations: Vec::new(),
            candidate_owner: None,
            cohort: None,
            proofs: Vec::new(),
            legacy: today.iter().map(|home| (*home).to_owned()).collect(),
            legacy_variants: today
                .iter()
                .map(|home| LegacyVariant {
                    function: "fixture".to_owned(),
                    home: (*home).to_owned(),
                })
                .collect(),
            legacy_unknown: None,
            reached: Reached {
                edge: Edge::Scope,
                root: Root::Scope(Holder::Site {
                    id: SiteId {
                        function: "fixture".to_owned(),
                        value,
                        storage: Storage::Object,
                    },
                    context: ContextId(0),
                }),
            },
            holders: Vec::new(),
            collector_root: None,
        }
    }

    fn proof(id: usize, causes: Vec<usize>) -> Proof {
        Proof {
            id,
            object: format!("object {id}"),
            bound: "frame root".to_owned(),
            causes,
            edge: "scope".to_owned(),
        }
    }

    /// One row of each agreement kind, every edge and root kind, and a proof
    /// chain; the agreeing context is counted and not listed.
    fn report() -> Report {
        let mut agrees = site(0, Home::Frame, &["frame"]);
        agrees.id.storage = Storage::CallResult;
        agrees.string_frame_units = Some(128);
        let mut conservative = site(1, Home::Heap(Reason::RepeatedInstances), &["frame"]);
        conservative.obligations = vec![Reason::RepeatedInstances, Reason::StorageBoundUnproved];
        conservative.multiplicity = Multiplicity::Unbounded {
            witness: "root:%1: producing block bb1 is cyclic".to_owned(),
        };
        conservative.reached = Reached {
            edge: Edge::Stored(Hold {
                slot: "field next".to_owned(),
                holder: Holder::Class("class 0".to_owned()),
            }),
            root: Root::Unknown(Reason::Outside("detail".to_owned())),
        };
        conservative.holders = vec![Hold {
            slot: "element".to_owned(),
            holder: Holder::External("module slot".to_owned()),
        }];
        let mut proved = site(2, Home::Frame, &["heap"]);
        proved.proofs = vec![2];
        proved.reached.edge = Edge::Exposure;
        proved.reached.root = Root::Returned {
            context: "root".to_owned(),
        };
        let mut unmapped = site(3, Home::Heap(Reason::ContextBudget), &["call-region"]);
        unmapped.legacy_unknown = Some("no actual compiled call at fixture:%9".to_owned());
        unmapped.reached.edge = Edge::Joined;
        unmapped.reached.root = Root::Outside("storage outside the program".to_owned());
        let mut immortal = site(4, Home::Immortal, &["heap"]);
        immortal.reached.root = Root::Joined(Holder::Class("class 1".to_owned()));
        let mut region = site(
            5,
            Home::Cohort {
                owner: "root:%7".to_owned(),
            },
            &["heap", "host"],
        );
        region.context = "root/caller:%7".to_owned();
        region.context_id = ContextId(0);
        // One site, two contexts: the frame context is emitted on the heap
        // because the other is, so it is compared as heap; the heap context
        // agrees and is not listed.
        let joined = site(6, Home::Frame, &["frame"]);
        let mut deciding = site(6, Home::Heap(Reason::RepeatedInstances), &["heap"]);
        deciding.context = "root/caller:%8".to_owned();
        deciding.context_id = ContextId(1);
        Report {
            sites: vec![
                agrees,
                conservative,
                proved,
                unmapped,
                immortal,
                region,
                joined,
                deciding,
            ],
            proofs: vec![
                proof(0, vec![]),
                proof(1, vec![0]),
                proof(2, vec![1, 0]),
                proof(3, vec![]),
            ],
            comparison_work: 12,
            ..Report::default()
        }
    }

    #[test]
    fn every_difference_carries_its_witness_and_agreements_are_counted() {
        let comparison = report().comparison();
        assert_eq!((comparison.contexts, comparison.agreeing), (8, 2));
        let kinds: Vec<_> = comparison
            .differences
            .iter()
            .map(|row| (row.id.value, row.agreement.as_str()))
            .collect();
        assert_eq!(
            kinds,
            [
                (1, "conservative"),
                (2, "proved"),
                (3, "unmapped"),
                (4, "proved"),
                (5, "proved"),
                (6, "conservative")
            ]
        );
        let joined = &comparison.differences[5];
        assert_eq!(joined.home, CensusHomeKind::Frame);
        assert_eq!(joined.placement.home, CensusHomeKind::Heap);
        assert_eq!(
            (
                joined.placement.contexts,
                joined.placement.deciding.as_deref()
            ),
            (2, Some("root/caller:%8"))
        );
        // The proved row's proof and the premises it rests on, once each;
        // a proof no difference names is not published.
        let ids: Vec<_> = comparison.proofs.iter().map(|proof| proof.id).collect();
        assert_eq!(ids, [0, 1, 2]);
    }

    #[test]
    fn a_context_with_an_unobserved_variant_is_unmapped_not_compared() {
        let mut partial = site(0, Home::Frame, &["frame"]);
        partial.legacy_unknown = Some("actual call target unavailable".to_owned());
        assert_eq!(
            partial.legacy_agreement(),
            LegacyAgreement::Unmapped("actual call target unavailable".to_owned())
        );
        let report = Report {
            sites: vec![partial],
            ..Report::default()
        };
        let comparison = report.comparison();
        assert_eq!(comparison.agreeing, 0);
        assert_eq!(comparison.differences[0].agreement, AgreementKind::Unmapped);
    }

    #[test]
    fn every_wire_variant_matches_the_shared_typescript_contract() {
        // Every kind this projection can spell appears in the fixture.
        let rendered = serde_json::to_value(report().comparison()).unwrap();
        let text = rendered.to_string();
        for kind in AgreementKind::ALL {
            assert!(text.contains(&format!("\"{}\"", kind.as_str())), "{kind:?}");
        }
        for kind in EdgeKind::ALL {
            assert!(text.contains(&format!("\"{}\"", kind.as_str())), "{kind:?}");
        }
        for kind in RootKind::ALL {
            assert!(text.contains(&format!("\"{}\"", kind.as_str())), "{kind:?}");
        }
        let actual = serde_json::json!({
            "preparation": "preparation: backend=c provider=ReferenceCounting",
            "sources": [{"id": 0, "uri": "nts-workspace:///contract.ts", "digest": vec![0_u8; 16]}],
            "uncompiled_functions": 0,
            "comparison": rendered,
        });
        let expected: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../tests/memory_comparison_contract.json"
        ))
        .unwrap();
        assert_eq!(
            actual,
            expected,
            "update the shared wire fixture and its TypeScript validator together:\n{}",
            serde_json::to_string_pretty(&actual).unwrap()
        );
    }
}
