use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Claim, Coverage, DecisionObservation, Demand, Digest, FeatureId, ImplementationModule,
    ProviderKey, ProviderKind, Record, RecordInputs, RecordRejection, Requirements, Selector,
    Target, Use,
};

#[cfg(test)]
#[path = "resolve_tests.rs"]
mod tests;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmbientTypes {
    pub lib: BTreeSet<String>,
    pub types: BTreeSet<String>,
    pub overlay: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub preferences: Vec<Selector>,
    pub pins: BTreeMap<FeatureId, Selector>,
    pub denied: BTreeMap<String, String>,
    pub ambient_types: AmbientTypes,
    pub backends: Option<BTreeSet<String>>,
    pub hosts: Option<BTreeSet<String>>,
}

impl Profile {
    /// External profiles reject duplicate keys before decoding policy maps.
    pub fn parse(json: &str) -> Result<Self, String> {
        serde_json::from_value(super::manifest::strict_value(json)?)
            .map_err(|error| error.to_string())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Evidence {
    pub origin: String,
    pub record: Record,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub key: ProviderKey,
    pub claim: Claim,
    pub records: Vec<Evidence>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PackageInstance {
    pub name: String,
    pub instance: Digest,
    pub manifest: Digest,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CurrentInputs {
    pub provider: ProviderKey,
    /// Full proof identity whose recorded observation closure was revalidated.
    pub record: Digest,
    pub inputs: RecordInputs,
}

/// Fresh observations are supplied by the adapter. Selection performs no IO.
#[derive(Debug)]
pub struct Request<'a> {
    pub target: &'a Target,
    pub profile: &'a Profile,
    pub overrides: &'a BTreeMap<FeatureId, Selector>,
    pub uses: &'a Requirements,
    pub candidates: &'a [Candidate],
    pub current: &'a [CurrentInputs],
    pub packages: &'a BTreeSet<PackageInstance>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ChoiceReason {
    Override,
    Pin,
    Preference { rank: usize },
}

/// How far a selected provider is proven (`docs/foundations/builtins.md`,
/// "Testing"): a profile resolves to a recorded provider, and any other is
/// experimental and says so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Standing {
    /// A complete conformance record, revalidated against fresh inputs.
    Recorded {
        record: Digest,
        compiler_inputs: Digest,
        suite: Digest,
    },
    /// The candidate has no record at all. Its manifest claim is the whole of
    /// its coverage and its `requires` the whole of its closure. A candidate
    /// that has records is held to them and never falls back to this.
    Experimental,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Selected {
    pub provider: ProviderKey,
    #[serde(flatten)]
    pub implementation: ProviderKind,
    pub reason: ChoiceReason,
    pub options: BTreeMap<String, Value>,
    pub standing: Standing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub selected: BTreeMap<FeatureId, Selected>,
    pub requirements: Requirements,
    pub modules: BTreeSet<ImplementationModule>,
    pub bindings: BTreeMap<FeatureId, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum RejectionReason {
    Target,
    NotPreferred,
    MissingCurrentInputs,
    ConflictingCurrentInputs,
    Record {
        reason: RecordRejection,
    },
    MissingRecord,
    ConflictingRecords,
    Coverage,
    /// The part of the demand the provider's claim does not list.
    ManifestRestriction {
        outside: Demand,
    },
    IncompleteClosure {
        missing: BTreeSet<FeatureId>,
    },
    UnknownModule {
        module: ImplementationModule,
    },
    InvalidModule {
        module: ImplementationModule,
    },
    DifferentSelection {
        provider: ProviderKey,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rejection {
    pub provider: ProviderKey,
    pub reason: RejectionReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unavailable {
    pub demand: Demand,
    pub denied: Option<(String, String)>,
    pub rejected: Vec<Rejection>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ResolutionError {
    InvalidInput {
        detail: String,
    },
    UnsupportedTarget {
        profile: String,
        backend: String,
        host: String,
    },
    NoSolution {
        features: BTreeMap<FeatureId, Unavailable>,
        cycles: Vec<Vec<FeatureId>>,
    },
    Ambiguous {
        alternatives: Vec<BTreeMap<FeatureId, Selected>>,
    },
}

#[derive(Clone)]
struct Choice<'a> {
    identity: Digest,
    candidate: &'a Candidate,
    /// The record that proves this choice; `None` for an unrecorded
    /// candidate, which is experimental (`Standing::Experimental`).
    evidence: Option<&'a Evidence>,
    reason: ChoiceReason,
    rank: usize,
    options: &'a BTreeMap<String, Value>,
}

impl<'a> Choice<'a> {
    /// The recorded closure, or an unrecorded claim's declared `requires`.
    fn requirements(&self) -> Cow<'a, Requirements> {
        match self.evidence {
            Some(evidence) => Cow::Borrowed(&evidence.record.requirements),
            None => Cow::Owned(
                self.candidate
                    .claim
                    .requires
                    .iter()
                    .map(|feature| (feature.clone(), Demand::default()))
                    .collect(),
            ),
        }
    }

    /// The recorded coverage. An unrecorded claim has none beyond its own
    /// `members` and `uses` restrictions.
    fn coverage(&self) -> Option<&'a Coverage> {
        self.evidence.map(|evidence| &evidence.record.coverage)
    }

    fn modules(&self) -> impl Iterator<Item = &'a ImplementationModule> {
        self.evidence
            .into_iter()
            .flat_map(|evidence| &evidence.record.modules)
    }

    fn decisions(&self) -> &'a [DecisionObservation] {
        self.evidence
            .map_or(&[], |evidence| &evidence.record.inputs.decisions)
    }

    /// The rejection for a demand this choice does not cover.
    fn uncovered(&self, demand: &Demand) -> RejectionReason {
        if self.coverage().is_none_or(|proof| proof.covers(demand)) {
            RejectionReason::ManifestRestriction {
                outside: outside_claim(&self.candidate.claim, self.coverage(), demand),
            }
        } else {
            RejectionReason::Coverage
        }
    }
}

type Choices<'a> = BTreeMap<FeatureId, Choice<'a>>;

struct Search<'a, 'r> {
    request: &'r Request<'a>,
    index: &'r ResolutionIndex,
    allowed: Option<&'r BTreeSet<Digest>>,
    best: Vec<Choices<'a>>,
    unavailable: BTreeMap<FeatureId, Unavailable>,
    cycles: Vec<Vec<FeatureId>>,
    minimum: BTreeMap<FeatureId, usize>,
    #[cfg(test)]
    visited: usize,
    #[cfg(test)]
    skip_pruning: bool,
}

fn admitted(restriction: Option<&BTreeSet<String>>, value: &str) -> bool {
    restriction.is_none_or(|allowed| allowed.contains(value))
}

fn package(key: &ProviderKey) -> PackageInstance {
    PackageInstance {
        name: key.package.clone(),
        instance: key.instance.clone(),
        manifest: key.manifest.clone(),
    }
}

fn requirements(request: &Request<'_>, chosen: &Choices<'_>) -> Requirements {
    let mut needed = request.uses.clone();
    for choice in chosen.values() {
        for (feature, demand) in choice.requirements().iter() {
            needed.entry(feature.clone()).or_default().join(demand);
        }
    }
    needed
}

fn covers(choice: &Choice<'_>, demand: &Demand) -> bool {
    let claim = &choice.candidate.claim;
    let proof = choice.coverage();
    proof.is_none_or(|proof| proof.covers(demand))
        && claim.uses.as_ref().is_none_or(|uses| {
            demand.uses.is_subset(uses) && (!demand.open_surface || uses.contains(&Use::Value))
        })
        && claim.members.as_ref().is_none_or(|members| {
            // A claimed member covers its calls and reads; a method taken as
            // a value only where the claim says so.
            demand.members.is_subset(members)
                && demand.extracted_members.is_subset(&claim.extracted)
                // An open surface needs a recorded complete surface; a claim's
                // member list alone never proves nothing else is reached.
                && (!demand.open_surface || proof.is_some_and(|proof| members == &proof.members))
        })
}

/// What of `demand` a claim leaves out, by [`covers`]'s own terms.
fn outside_claim(claim: &Claim, proof: Option<&Coverage>, demand: &Demand) -> Demand {
    let mut outside = Demand::default();
    if let Some(uses) = &claim.uses {
        outside.uses = demand.uses.difference(uses).copied().collect();
        outside.open_surface = demand.open_surface && !uses.contains(&Use::Value);
    }
    if let Some(members) = &claim.members {
        outside.members = demand.members.difference(members).cloned().collect();
        outside.extracted_members = demand
            .extracted_members
            .difference(&claim.extracted)
            .cloned()
            .collect();
        outside.open_surface |=
            demand.open_surface && proof.is_none_or(|proof| members != &proof.members);
    }
    outside
}

fn unique_choices(choices: Vec<Choice<'_>>) -> Vec<Choice<'_>> {
    let mut unique = vec![];
    for choice in choices {
        if !unique.iter().any(|old| same_choice(old, &choice)) {
            unique.push(choice);
        }
    }
    unique
}

fn same_choice(left: &Choice<'_>, right: &Choice<'_>) -> bool {
    left.candidate.key == right.candidate.key
        && left.options == right.options
        && left.identity == right.identity
}

fn same_parent(left: &Choice<'_>, right: &Choice<'_>) -> bool {
    left.candidate.key == right.candidate.key
        && left.options == right.options
        && left.requirements() == right.requirements()
}

/// Compare the reached feature choices first. Only identical choices introduce
/// identical dependency frontiers to compare next. Otherwise an optional
/// dependency could overrule its parent's first eligible preference, and
/// comparing only common dependencies is not transitive.
fn dominates(left: &Choices<'_>, right: &Choices<'_>, roots: &Requirements) -> bool {
    let mut frontier: BTreeSet<_> = roots.keys().cloned().collect();
    let mut seen = BTreeSet::new();
    while !frontier.is_empty() {
        let mut strict = false;
        let mut identical = true;
        for feature in &frontier {
            let (Some(a), Some(b)) = (left.get(feature), right.get(feature)) else {
                return false;
            };
            if a.rank > b.rank {
                return false;
            }
            strict |= a.rank < b.rank;
            identical &= same_parent(a, b);
        }
        if strict {
            return true;
        }
        if !identical {
            return false;
        }
        seen.extend(frontier.iter().cloned());
        frontier = frontier
            .iter()
            .filter_map(|feature| left.get(feature))
            .flat_map(|choice| choice.requirements().into_owned().into_keys())
            .filter(|feature| !seen.contains(feature))
            .collect();
    }
    false
}

impl<'a> Search<'a, '_> {
    fn denied(&self, feature: &FeatureId) -> Option<(String, String)> {
        let policy = &self.request.profile.denied;
        let wildcard = feature
            .as_str()
            .split_once(':')
            .map(|(family, _)| format!("{family}:*"));
        policy
            .get_key_value(feature.as_str())
            .into_iter()
            .chain(
                wildcard
                    .as_ref()
                    .and_then(|pattern| policy.get_key_value(pattern)),
            )
            .min_by(|left, right| left.0.cmp(right.0))
            .map(|(pattern, reason)| (pattern.clone(), reason.clone()))
    }

    fn selectors(&self, feature: &FeatureId) -> Vec<(&'a Selector, ChoiceReason, usize)> {
        if let Some(selector) = self.request.overrides.get(feature) {
            return vec![(selector, ChoiceReason::Override, 0)];
        }
        if let Some(selector) = self.request.profile.pins.get(feature) {
            return vec![(selector, ChoiceReason::Pin, 0)];
        }
        self.request
            .profile
            .preferences
            .iter()
            .enumerate()
            .map(|(rank, selector)| (selector, ChoiceReason::Preference { rank }, rank))
            .collect()
    }

    fn reject(&mut self, feature: &FeatureId, provider: &ProviderKey, reason: RejectionReason) {
        let rejected = &mut self
            .unavailable
            .entry(feature.clone())
            .or_insert_with(|| Unavailable {
                demand: Demand::default(),
                denied: None,
                rejected: vec![],
            })
            .rejected;
        let row = Rejection {
            provider: provider.clone(),
            reason,
        };
        if !rejected.contains(&row) {
            rejected.push(row);
        }
    }

    fn choices(&mut self, feature: &FeatureId, demand: &Demand) -> Vec<Choice<'a>> {
        self.unavailable
            .entry(feature.clone())
            .or_insert_with(|| Unavailable {
                demand: Demand::default(),
                denied: None,
                rejected: vec![],
            })
            .demand
            .join(demand);
        if let Some(denied) = self.denied(feature) {
            if let Some(row) = self.unavailable.get_mut(feature) {
                row.denied = Some(denied);
            }
            return vec![];
        }
        let mut choices = vec![];
        for candidate_id in self
            .index
            .candidates
            .get(feature)
            .cloned()
            .unwrap_or_default()
        {
            self.index.count(|work| work.candidate_visits += 1);
            let candidate = &self.request.candidates[candidate_id];
            let selectors: Vec<_> = self
                .selectors(feature)
                .into_iter()
                .filter(|(selector, _, _)| selector.selects(&candidate.key))
                .collect();
            if selectors.is_empty() {
                self.reject(feature, &candidate.key, RejectionReason::NotPreferred);
                continue;
            }
            if !self.target_admitted(candidate) {
                self.reject(feature, &candidate.key, RejectionReason::Target);
                continue;
            }
            for (selector, reason, rank) in selectors {
                if candidate.records.is_empty() {
                    match self.unrecorded(candidate_id, selector, &reason, rank) {
                        Ok(choice) => match self.admissible(&choice, demand) {
                            Ok(()) => choices.push(choice),
                            Err(reason) => self.reject(feature, &candidate.key, reason),
                        },
                        Err(reason) => self.reject(feature, &candidate.key, reason),
                    }
                    continue;
                }
                let mut records: Vec<_> = candidate.records.iter().enumerate().collect();
                records.sort_by(|left, right| left.1.origin.cmp(&right.1.origin));
                let mut fresh = vec![];
                for (evidence_id, _) in records {
                    match self.verified(candidate_id, evidence_id, selector, &reason, rank) {
                        Ok(choice) => fresh.push(choice),
                        Err(reason) => self.reject(feature, &candidate.key, reason),
                    }
                }
                for choice in &fresh {
                    // Compare canonical input facts before filtering coverage.
                    // A requested subset cannot hide contradictory evidence.
                    if fresh.iter().any(|other| {
                        choice.identity != other.identity
                            && choice
                                .evidence
                                .zip(other.evidence)
                                .is_some_and(|(mine, other)| {
                                    mine.record
                                        .validate(&candidate.key, &other.record.inputs)
                                        .is_ok()
                                })
                    }) {
                        self.reject(feature, &candidate.key, RejectionReason::ConflictingRecords);
                        continue;
                    }
                    // Contradictions above are established over every freshly
                    // validated proof, before a guard mask can hide evidence.
                    // Current-input contradictions likewise always use all
                    // indexed rows. Adding an allowed proof cannot invalidate
                    // a formerly admitted choice through either negative check.
                    if self
                        .allowed
                        .is_some_and(|allowed| !allowed.contains(&choice.identity))
                    {
                        self.reject(
                            feature,
                            &candidate.key,
                            RejectionReason::MissingCurrentInputs,
                        );
                        continue;
                    }
                    match self.admissible(choice, demand) {
                        Ok(()) => choices.push(choice.clone()),
                        Err(reason) => self.reject(feature, &candidate.key, reason),
                    }
                }
            }
        }
        choices.sort_by(|left, right| {
            left.rank
                .cmp(&right.rank)
                .then_with(|| left.candidate.key.cmp(&right.candidate.key))
                .then_with(|| left.identity.cmp(&right.identity))
        });
        unique_choices(choices)
    }

    fn target_admitted(&self, candidate: &Candidate) -> bool {
        !(!admitted(
            candidate.claim.backends.as_ref(),
            &self.request.target.backend,
        ) || !admitted(candidate.claim.hosts.as_ref(), &self.request.target.host)
            || candidate.claim.targets.as_ref().is_some_and(|targets| {
                !targets.iter().any(|claim| {
                    crate::config::claim_covers(
                        claim,
                        &self.request.target.id,
                        self.request.target.minimum_version.as_deref(),
                    )
                })
            }))
    }

    fn verified(
        &self,
        candidate_id: usize,
        evidence_id: usize,
        selector: &'a Selector,
        reason: &ChoiceReason,
        rank: usize,
    ) -> Result<Choice<'a>, RejectionReason> {
        let candidate = &self.request.candidates[candidate_id];
        let evidence = &candidate.records[evidence_id];
        let identity = self.index.records[&(candidate_id, evidence_id)]
            .clone()
            .map_err(|reason| RejectionReason::Record { reason })?;
        let mut matching = self
            .index
            .current
            .get(&(candidate.key.clone(), identity.clone()))
            .into_iter()
            .flatten()
            .map(|index| {
                self.index.count(|work| work.current_visits += 1);
                &self.request.current[*index]
            });
        let current = matching
            .next()
            .ok_or(RejectionReason::MissingCurrentInputs)?;
        if matching.any(|other| other.inputs != current.inputs) {
            return Err(RejectionReason::ConflictingCurrentInputs);
        }
        if &current.inputs.target != self.request.target {
            return Err(RejectionReason::Record {
                reason: RecordRejection::DifferentTarget,
            });
        }
        if current.inputs.profile != self.request.profile.id {
            return Err(RejectionReason::Record {
                reason: RecordRejection::DifferentProfile,
            });
        }
        if current.inputs.options != selector.options {
            return Err(RejectionReason::Record {
                reason: RecordRejection::DifferentOptions,
            });
        }
        self.index.count(|work| work.record_validations += 1);
        evidence
            .record
            .validate(&candidate.key, &current.inputs)
            .map_err(|reason| RejectionReason::Record { reason })?;
        Ok(Choice {
            identity,
            candidate,
            evidence: Some(evidence),
            reason: reason.clone(),
            rank,
            options: &selector.options,
        })
    }

    /// A candidate with no record at all: experimental. Decision 6 admits a
    /// product's override only with a conformance record, so an override
    /// never selects one. The guard mask, when there is one, still applies.
    fn unrecorded(
        &self,
        candidate_id: usize,
        selector: &'a Selector,
        reason: &ChoiceReason,
        rank: usize,
    ) -> Result<Choice<'a>, RejectionReason> {
        if *reason == ChoiceReason::Override {
            return Err(RejectionReason::MissingRecord);
        }
        let identity = self.index.unrecorded[&candidate_id].clone();
        if self
            .allowed
            .is_some_and(|allowed| !allowed.contains(&identity))
        {
            return Err(RejectionReason::MissingCurrentInputs);
        }
        Ok(Choice {
            identity,
            candidate: &self.request.candidates[candidate_id],
            evidence: None,
            reason: reason.clone(),
            rank,
            options: &selector.options,
        })
    }

    fn admissible(&self, choice: &Choice<'_>, demand: &Demand) -> Result<(), RejectionReason> {
        let candidate = choice.candidate;
        let requirements = choice.requirements();
        let missing: BTreeSet<_> = candidate
            .claim
            .requires
            .iter()
            .filter(|feature| !requirements.contains_key(*feature))
            .cloned()
            .collect();
        if !missing.is_empty() {
            return Err(RejectionReason::IncompleteClosure { missing });
        }
        if !covers(choice, demand) {
            return Err(choice.uncovered(demand));
        }
        if let Some(module) = choice.modules().find(|module| !module.valid()) {
            return Err(RejectionReason::InvalidModule {
                module: module.clone(),
            });
        }
        if let Some(module) = choice.modules().find(|module| {
            !self.request.packages.contains(&PackageInstance {
                name: module.package.clone(),
                instance: module.instance.clone(),
                manifest: module.manifest.clone(),
            })
        }) {
            return Err(RejectionReason::UnknownModule {
                module: module.clone(),
            });
        }
        Ok(())
    }

    /// A completed plan can prune a partial branch only when even that branch's
    /// optimistic remaining ranks cannot beat it. This avoids enumerating all
    /// dominated combinations, without making feature traversal a policy.
    fn pruned(&self, chosen: &Choices<'_>) -> bool {
        #[cfg(test)]
        if self.skip_pruning {
            return false;
        }
        self.best.iter().any(|best| {
            let mut frontier: BTreeSet<_> = self.request.uses.keys().cloned().collect();
            let mut seen = BTreeSet::new();
            while !frontier.is_empty() {
                let mut strict = false;
                let mut identical = true;
                for feature in &frontier {
                    let Some(old) = best.get(feature) else {
                        return false;
                    };
                    let current = chosen.get(feature);
                    let rank = current
                        .map(|choice| choice.rank)
                        .or_else(|| self.minimum.get(feature).copied());
                    let Some(rank) = rank else {
                        return false;
                    };
                    if old.rank > rank {
                        return false;
                    }
                    strict |= old.rank < rank;
                    identical &= current.is_some_and(|new| same_parent(old, new));
                }
                if strict {
                    return true;
                }
                if !identical {
                    return false;
                }
                seen.extend(frontier.iter().cloned());
                frontier = frontier
                    .iter()
                    .filter_map(|feature| best.get(feature))
                    .flat_map(|choice| choice.requirements().into_owned().into_keys())
                    .filter(|feature| !seen.contains(feature))
                    .collect();
            }
            false
        })
    }

    fn visit(&mut self, chosen: Choices<'a>) {
        #[cfg(test)]
        {
            self.visited += 1;
        }
        if self.pruned(&chosen) {
            return;
        }
        let needed = requirements(self.request, &chosen);
        for (feature, choice) in &chosen {
            if let Some(demand) = needed.get(feature)
                && !covers(choice, demand)
            {
                self.unavailable
                    .entry(feature.clone())
                    .or_insert_with(|| Unavailable {
                        demand: Demand::default(),
                        denied: None,
                        rejected: vec![],
                    })
                    .demand
                    .join(demand);
                self.reject(feature, &choice.candidate.key, choice.uncovered(demand));
                return;
            }
        }
        let next = needed
            .iter()
            .find(|(feature, _)| !chosen.contains_key(*feature));
        if let Some((feature, demand)) = next {
            for choice in self.choices(feature, demand) {
                let mut branch = chosen.clone();
                branch.insert(feature.clone(), choice);
                self.visit(branch);
            }
            return;
        }
        if !self.decisions_hold(&chosen) {
            return;
        }
        if let Some(cycle) = cycle(&chosen) {
            if !self.cycles.contains(&cycle) {
                self.cycles.push(cycle);
            }
            return;
        }
        if self
            .best
            .iter()
            .any(|old| dominates(old, &chosen, self.request.uses))
        {
            return;
        }
        self.best
            .retain(|old| !dominates(&chosen, old, self.request.uses));
        let same = self.best.iter().any(|old| {
            old.len() == chosen.len()
                && old.iter().all(|(feature, old)| {
                    chosen.get(feature).is_some_and(|new| same_choice(old, new))
                })
        });
        if !same {
            let uncached: Vec<_> = chosen
                .keys()
                .filter(|feature| !self.minimum.contains_key(*feature))
                .cloned()
                .collect();
            for feature in uncached {
                if let Some(rank) = self
                    .choices(&feature, &Demand::default())
                    .iter()
                    .map(|choice| choice.rank)
                    .min()
                {
                    self.minimum.insert(feature, rank);
                }
            }
            self.best.push(chosen);
        }
    }

    fn decisions_hold(&mut self, chosen: &Choices<'_>) -> bool {
        for (feature, choice) in chosen {
            for decision in choice.decisions() {
                if let DecisionObservation::Selection { provider, options } = decision
                    && !chosen.get(&provider.feature).is_some_and(|selected| {
                        &selected.candidate.key == provider && selected.options == options
                    })
                {
                    self.reject(
                        feature,
                        &choice.candidate.key,
                        RejectionReason::DifferentSelection {
                            provider: provider.clone(),
                        },
                    );
                    return false;
                }
            }
        }
        true
    }
}

fn cycle(chosen: &Choices<'_>) -> Option<Vec<FeatureId>> {
    fn walk(
        feature: &FeatureId,
        chosen: &Choices<'_>,
        active: &mut Vec<FeatureId>,
        done: &mut BTreeSet<FeatureId>,
    ) -> Option<Vec<FeatureId>> {
        if let Some(at) = active.iter().position(|item| item == feature) {
            let mut path = active[at..].to_vec();
            path.push(feature.clone());
            return Some(path);
        }
        if done.contains(feature) {
            return None;
        }
        active.push(feature.clone());
        if let Some(choice) = chosen.get(feature) {
            for dependency in choice.requirements().keys() {
                if let Some(path) = walk(dependency, chosen, active, done) {
                    return Some(path);
                }
            }
        }
        active.pop();
        done.insert(feature.clone());
        None
    }
    let mut done = BTreeSet::new();
    for feature in chosen.keys() {
        if let Some(path) = walk(feature, chosen, &mut vec![], &mut done) {
            return Some(path);
        }
    }
    None
}

/// Work at the shared catalog index and query boundaries (not wall time).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ResolutionWork {
    pub manifests: usize,
    pub current_indexed: usize,
    pub queries: usize,
    pub candidate_visits: usize,
    pub current_visits: usize,
    pub record_validations: usize,
}

/// Validated once for an immutable catalog; all later searches use these
/// indices rather than reparsing manifests or scanning unrelated current rows.
#[derive(Debug)]
pub(super) struct ResolutionIndex {
    candidates: BTreeMap<FeatureId, Vec<usize>>,
    current: BTreeMap<(ProviderKey, Digest), Vec<usize>>,
    pub(super) records: BTreeMap<(usize, usize), Result<Digest, RecordRejection>>,
    /// The identity of each candidate that has no record: its key and claim.
    pub(super) unrecorded: BTreeMap<usize, Digest>,
    work: Cell<ResolutionWork>,
}
impl ResolutionIndex {
    fn count(&self, update: impl FnOnce(&mut ResolutionWork)) {
        let mut work = self.work.get();
        update(&mut work);
        self.work.set(work);
    }
    pub(super) fn work(&self) -> ResolutionWork {
        self.work.get()
    }
    pub(super) fn new(request: &Request<'_>) -> Result<Self, ResolutionError> {
        let invalid = |detail: &str| ResolutionError::InvalidInput {
            detail: detail.into(),
        };
        if request.profile.id.is_empty() {
            return Err(invalid("a profile must have an identity"));
        }
        if request.profile.denied.keys().any(|pattern| {
            pattern.is_empty()
                || pattern.contains('*')
                    && (!pattern.ends_with(":*") || pattern[..pattern.len() - 1].contains('*'))
        }) {
            return Err(invalid(
                "a denial is an exact feature or a family:* pattern",
            ));
        }
        if !admitted(request.profile.backends.as_ref(), &request.target.backend)
            || !admitted(request.profile.hosts.as_ref(), &request.target.host)
        {
            return Err(ResolutionError::UnsupportedTarget {
                profile: request.profile.id.clone(),
                backend: request.target.backend.clone(),
                host: request.target.host.clone(),
            });
        }
        let mut candidates: Vec<_> = request.candidates.iter().collect();
        candidates.sort_by(|left, right| left.key.cmp(&right.key));
        if candidates.windows(2).any(|pair| pair[0].key == pair[1].key) {
            return Err(invalid("duplicate provider identity"));
        }
        for candidate in &candidates {
            // Public typed inputs may also be constructed in process. Use the one
            // manifest reader for ownership and shape checks on that boundary too.
            let manifest = serde_json::json!({ "nts": { "provides": {
            candidate.key.feature.as_str(): &candidate.claim
        } } });
            super::parse_manifest(&candidate.key.package, &manifest.to_string())
                .map_err(|detail| ResolutionError::InvalidInput { detail })?;
        }
        if candidates
            .iter()
            .any(|candidate| !request.packages.contains(&package(&candidate.key)))
        {
            return Err(invalid(
                "provider package instance is not in the resolved package graph",
            ));
        }

        let mut index = Self {
            candidates: BTreeMap::new(),
            current: BTreeMap::new(),
            records: BTreeMap::new(),
            unrecorded: BTreeMap::new(),
            work: Cell::new(ResolutionWork::default()),
        };
        for (position, candidate) in request.candidates.iter().enumerate() {
            index.count(|work| work.manifests += 1);
            index
                .candidates
                .entry(candidate.key.feature.clone())
                .or_default()
                .push(position);
            if candidate.records.is_empty() {
                let identity =
                    serde_json::to_vec(&("unrecorded-v1", &candidate.key, &candidate.claim))
                        .map(|bytes| Digest::of_bytes(&bytes))
                        .map_err(|error| ResolutionError::InvalidInput {
                            detail: error.to_string(),
                        })?;
                index.unrecorded.insert(position, identity);
            }
            for (evidence, record) in candidate.records.iter().enumerate() {
                index.records.insert(
                    (position, evidence),
                    record
                        .record
                        .identity()
                        .map_err(|detail| RecordRejection::MalformedInputs { detail }),
                );
            }
        }
        for (position, current) in request.current.iter().enumerate() {
            index.count(|work| work.current_indexed += 1);
            index
                .current
                .entry((current.provider.clone(), current.record.clone()))
                .or_default()
                .push(position);
        }
        Ok(index)
    }
}

/// Solve the complete reached-member constraints, including recorded closures.
/// Incomparable feasible preferences require an explicit choice; source order
/// must never decide which public implementation wins.
pub fn resolve(request: &Request<'_>) -> Result<Plan, ResolutionError> {
    let index = ResolutionIndex::new(request)?;
    resolve_indexed(request, &index, None)
}

pub(super) fn resolve_indexed(
    request: &Request<'_>,
    index: &ResolutionIndex,
    allowed: Option<&BTreeSet<Digest>>,
) -> Result<Plan, ResolutionError> {
    index.count(|work| work.queries += 1);
    let mut search = Search {
        request,
        index,
        allowed,
        best: vec![],
        unavailable: BTreeMap::new(),
        cycles: vec![],
        minimum: BTreeMap::new(),
        #[cfg(test)]
        visited: 0,
        #[cfg(test)]
        skip_pruning: false,
    };
    search.visit(BTreeMap::new());
    let [chosen] = search.best.as_slice() else {
        return if search.best.is_empty() {
            search.cycles.sort();
            Err(ResolutionError::NoSolution {
                features: search.unavailable,
                cycles: search.cycles,
            })
        } else {
            Err(ResolutionError::Ambiguous {
                alternatives: search
                    .best
                    .iter()
                    .map(|chosen| {
                        chosen
                            .iter()
                            .map(|(feature, choice)| (feature.clone(), selected(choice)))
                            .collect()
                    })
                    .collect(),
            })
        };
    };
    Ok(make_plan(request, chosen))
}

fn make_plan(request: &Request<'_>, chosen: &Choices<'_>) -> Plan {
    let mut plan = Plan {
        selected: BTreeMap::new(),
        requirements: requirements(request, chosen),
        modules: BTreeSet::new(),
        bindings: BTreeMap::new(),
    };
    for (feature, choice) in chosen {
        let key = &choice.candidate.key;
        match &choice.candidate.claim.kind {
            ProviderKind::Source(path) => {
                plan.modules.insert(ImplementationModule {
                    package: key.package.clone(),
                    instance: key.instance.clone(),
                    manifest: key.manifest.clone(),
                    path: path.clone(),
                });
            }
            ProviderKind::Binding(binding) => {
                plan.bindings.insert(feature.clone(), binding.clone());
            }
            ProviderKind::Compiler => {}
        }
        plan.modules.extend(choice.modules().cloned());
        plan.selected.insert(feature.clone(), selected(choice));
    }
    plan
}

fn selected(choice: &Choice<'_>) -> Selected {
    Selected {
        provider: choice.candidate.key.clone(),
        implementation: choice.candidate.claim.kind.clone(),
        reason: choice.reason.clone(),
        options: choice.options.clone(),
        standing: choice
            .evidence
            .map_or(Standing::Experimental, |evidence| Standing::Recorded {
                record: choice.identity.clone(),
                compiler_inputs: evidence.record.inputs.compiler_inputs.clone(),
                suite: evidence.record.inputs.suite.clone(),
            }),
    }
}
