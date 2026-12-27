//! Match detached memory contexts to the actual post-placement call variants.
//! No printed context label or clone suffix supplies a lineage fact.

use std::collections::{BTreeSet, VecDeque};

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::contents::slots::versioning::Lineage;
use super::super::{Callee, Memory, OpKind, Program, ValueId};
use super::census::{CensusStorageKind, EmissionSites};
use super::{Report, Storage};

mod wire;
pub use wire::Comparison;

/// Identity in one detached analysis inventory, unrelated to function indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContextId(pub usize);

#[derive(Debug, Clone, Copy)]
pub struct ContextView<'a> {
    pub id: ContextId,
    pub function: &'a str,
    pub key: &'a str,
    pub root: bool,
    pub merged: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ContextArrival {
    pub parent: ContextId,
    pub child: ContextId,
    pub operation: ValueId,
}

/// Detached identities from the same call index that built the memory graph.
#[derive(Debug, Default)]
pub(super) struct Inputs {
    pub contexts: Vec<Context>,
    pub calls: Vec<Call>,
    pub complete: bool,
}

#[derive(Debug)]
pub(super) struct Context {
    pub function: String,
    pub key: String,
    pub root: bool,
    pub merged: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Call {
    pub parent: usize,
    pub child: usize,
    pub operation: ValueId,
}

/// A physical variant actually reached in this analysis context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub function: String,
    pub home: String,
}

struct Budget {
    used: usize,
    limit: usize,
    exhausted: bool,
}

impl Budget {
    fn charge(&mut self) -> bool {
        self.used = self.used.saturating_add(1);
        if self.used > self.limit {
            self.exhausted = true;
            false
        } else {
            true
        }
    }
}

#[derive(Default)]
struct Targets {
    by_origin: FxHashMap<String, Vec<usize>>,
    unknown: Option<String>,
}

struct Index<'p> {
    program: &'p Program,
    by_name: FxHashMap<&'p str, usize>,
    origins: Vec<String>,
    display: Vec<String>,
    region: FxHashSet<usize>,
    placed: Vec<FxHashSet<ValueId>>,
    copies: Vec<FxHashMap<ValueId, Vec<ValueId>>>,
    dispatch: FxHashMap<u32, Vec<&'p str>>,
    calls: FxHashMap<(usize, ValueId), Targets>,
}

impl<'p> Index<'p> {
    fn of(
        program: &'p Program,
        clones: &FxHashMap<String, String>,
        entries: &[super::super::own::EntryDecision],
        slots: &[Lineage],
        budget: &mut Budget,
    ) -> Self {
        let mut index = Self {
            program,
            by_name: FxHashMap::default(),
            origins: Vec::new(),
            display: Vec::new(),
            region: FxHashSet::default(),
            placed: Vec::new(),
            copies: Vec::new(),
            dispatch: FxHashMap::default(),
            calls: FxHashMap::default(),
        };
        for (at, function) in program.funcs.iter().enumerate() {
            if !budget.charge() {
                return index;
            }
            index.by_name.insert(function.name.as_str(), at);
            index.display.push(function.name.clone());
            let original = clones.get(&function.name);
            index
                .origins
                .push(original.unwrap_or(&function.name).clone());
            if original.is_some() {
                index.region.insert(at);
            }
            let mut placed = FxHashSet::default();
            for &value in function.blocks.iter().flat_map(|block| &block.ops) {
                if !budget.charge() {
                    return index;
                }
                placed.insert(value);
            }
            index.placed.push(placed);
            index.copies.push(FxHashMap::default());
        }
        // A detached context's ValueIds describe the original body, never the
        // adapter's new parameter arena. Use the writer's actual decisions to
        // resolve both borrowed and direct arrivals to that same moved body.
        // This is source lineage only: unlike a region clone, the consuming
        // body still owns its normal heap/frame allocations.
        for (entry, body) in super::super::own::entries::implementations(entries) {
            if !budget.charge() {
                return index;
            }
            if let Some(&body_at) = index.by_name.get(body) {
                if let Some(target) = index.by_name.get_mut(entry) {
                    *target = body_at;
                }
                entry.clone_into(&mut index.origins[body_at]);
                entry.clone_into(&mut index.display[body_at]);
            }
        }
        // Slot versions are ordinary heap/frame bodies. Their writer provides
        // source identity separately from the region-clone ownership relation.
        let moved: FxHashMap<_, _> = super::super::own::entries::implementations(entries)
            .map(|(entry, body)| (body, entry))
            .collect();
        for lineage in slots {
            if !budget.charge() {
                return index;
            }
            let Some(&at) = index.by_name.get(lineage.function.as_str()) else {
                continue;
            };
            moved
                .get(lineage.source.as_str())
                .copied()
                .unwrap_or(lineage.source.as_str())
                .clone_into(&mut index.origins[at]);
            for (&physical, &source) in &lineage.operations {
                if !budget.charge() {
                    return index;
                }
                index.copies[at].entry(source).or_default().push(physical);
            }
        }
        for (selector, target) in program.dispatch_entries() {
            if !budget.charge() {
                return index;
            }
            index.dispatch.entry(selector).or_default().push(target);
        }
        index
    }

    fn values(&self, variant: usize, source: ValueId) -> impl Iterator<Item = ValueId> + '_ {
        std::iter::once(source)
            .chain(
                self.copies[variant]
                    .get(&source)
                    .into_iter()
                    .flatten()
                    .copied(),
            )
            .filter(move |id| self.placed[variant].contains(id))
    }

    fn emission_sites(&self, report: &Report) -> Result<EmissionSites, String> {
        let census = report.census();
        let mut variants = FxHashMap::<_, Vec<_>>::default();
        for (physical, source) in self.origins.iter().enumerate() {
            variants.entry(source.as_str()).or_default().push(physical);
        }
        let mut by_function = FxHashMap::<_, FxHashMap<_, super::census::SiteSlots>>::default();
        for (ordinal, site) in (1u32..).zip(&census.sites) {
            for &variant in variants
                .get(site.id.function.as_str())
                .into_iter()
                .flatten()
            {
                let function = &self.program.funcs[variant].name;
                let slots = by_function.entry(function.clone()).or_default();
                for value in self.values(variant, ValueId(site.id.value)) {
                    let slot = slots.entry(value).or_default();
                    let id = match site.id.storage {
                        CensusStorageKind::CallStorage => &mut slot.backing,
                        _ => &mut slot.result,
                    };
                    if *id != 0 {
                        return Err(format!(
                            "ambiguous allocation census producer {function}:%{} (sites {} and {ordinal})",
                            value.0, *id
                        ));
                    }
                    *id = ordinal;
                }
            }
        }
        Ok(EmissionSites {
            census,
            by_function,
        })
    }

    fn resolve(&mut self, variant: usize, operation: ValueId, budget: &mut Budget) -> &Targets {
        let key = (variant, operation);
        if !self.calls.contains_key(&key) {
            let function = &self.program.funcs[variant];
            let mut targets = Targets::default();
            let mut seen = false;
            for physical in self.values(variant, operation) {
                if !budget.charge() {
                    break;
                }
                seen = true;
                let op = function.values.get(physical.0 as usize);
                let direct;
                let names: &[&str] = match op.map(|op| &op.kind) {
                    Some(OpKind::Call {
                        callee: Callee::Direct(name),
                        ..
                    }) => {
                        direct = [name.as_str()];
                        &direct
                    }
                    Some(OpKind::Call {
                        callee: Callee::Closure { slot } | Callee::Virtual { slot, .. },
                        ..
                    }) => self.dispatch.get(slot).map_or(&[], Vec::as_slice),
                    _ => &[],
                };
                if names.is_empty() {
                    targets.unknown = Some(format!(
                        "no actual compiled call at {}:%{}",
                        self.display[variant], physical.0
                    ));
                }
                for &name in names {
                    if !budget.charge() {
                        break;
                    }
                    if let Some(&at) = self.by_name.get(name) {
                        targets
                            .by_origin
                            .entry(self.origins[at].clone())
                            .or_default()
                            .push(at);
                    } else {
                        targets.unknown = Some(format!(
                            "actual call target unavailable: {name} from {}:%{}",
                            self.display[variant], physical.0
                        ));
                    }
                }
            }
            if !seen {
                targets.unknown = Some(format!(
                    "no actual compiled call at {}:%{}",
                    self.display[variant], operation.0
                ));
            }
            self.calls.insert(key, targets);
        }
        &self.calls[&key]
    }

    fn home(
        &self,
        variant: usize,
        value: u32,
        storage: Storage,
        provider: Memory,
        budget: &mut Budget,
    ) -> Result<Vec<String>, String> {
        if storage == Storage::Native {
            return Err("manual storage has no managed placement observation".to_owned());
        }
        let function = &self.program.funcs[variant];
        let mut homes = Vec::new();
        for physical in self.values(variant, ValueId(value)) {
            if !budget.charge() {
                break;
            }
            let Some(op) = function.values.get(physical.0 as usize) else {
                continue;
            };
            // A frame allocation inside a region clone still belongs to its frame.
            let home = if matches!(op.kind, OpKind::ObjectNew { frame: true, .. })
                || matches!(op.kind, OpKind::Call { frame: Some(_), .. })
            {
                "frame"
            } else if self.region.contains(&variant) {
                "call-region"
            } else if provider == Memory::HostGc {
                "host"
            } else {
                "heap"
            };
            homes.push(home.to_owned());
        }
        if homes.is_empty() {
            return Err(format!(
                "allocation is no longer placed at {}:%{value}",
                self.display[variant]
            ));
        }
        homes.sort();
        homes.dedup();
        Ok(homes)
    }
}

struct States {
    known: Vec<FxHashSet<usize>>,
    unknown: Vec<Option<String>>,
    pending: VecDeque<(usize, Option<usize>)>,
}

impl States {
    fn known(&mut self, context: usize, variant: usize) {
        if self.known[context].insert(variant) {
            self.pending.push_back((context, Some(variant)));
        }
    }

    fn unknown(&mut self, context: usize, reason: String) {
        if self.unknown[context].is_none() {
            self.unknown[context] = Some(reason);
            self.pending.push_back((context, None));
        }
    }
}

fn follow(inputs: &Inputs, index: &mut Index<'_>, budget: &mut Budget) -> States {
    let mut states = States {
        known: vec![FxHashSet::default(); inputs.contexts.len()],
        unknown: vec![None; inputs.contexts.len()],
        pending: VecDeque::new(),
    };
    let mut calls = vec![Vec::new(); inputs.contexts.len()];
    for call in &inputs.calls {
        if !budget.charge() {
            break;
        }
        calls[call.parent].push(*call);
    }
    for (at, context) in inputs.contexts.iter().enumerate() {
        if !budget.charge() {
            break;
        }
        if !inputs.complete {
            states.unknown(
                at,
                "analysis did not complete its context/call inventory".to_owned(),
            );
        } else if context.root {
            if let Some(&variant) = index.by_name.get(context.function.as_str()) {
                states.known(at, variant);
            } else {
                states.unknown(
                    at,
                    format!("actual entry body unavailable: {}", context.function),
                );
            }
        }
    }
    while let Some((parent, variant)) = states.pending.pop_front() {
        if !budget.charge() || budget.exhausted {
            break;
        }
        for call in &calls[parent] {
            if !budget.charge() {
                break;
            }
            if let Some(variant) = variant {
                let targets = index.resolve(variant, call.operation, budget);
                if let Some(reason) = &targets.unknown {
                    states.unknown(call.child, reason.clone());
                }
                let child = &inputs.contexts[call.child];
                if let Some(variants) = targets.by_origin.get(&child.function) {
                    for &variant in variants {
                        if !budget.charge() {
                            break;
                        }
                        states.known(call.child, variant);
                    }
                } else {
                    states.unknown(
                        call.child,
                        format!(
                            "no actual target for {} at context {parent}, %{}",
                            child.function, call.operation.0
                        ),
                    );
                }
            } else if let Some(reason) = states.unknown[parent].clone() {
                states.unknown(call.child, reason);
            }
        }
    }
    states
}

fn publish(
    report: &mut Report,
    index: &Index<'_>,
    states: &States,
    provider: Memory,
    budget: &mut Budget,
) {
    let inputs = &report.comparison_inputs;
    for site in &mut report.sites {
        let _ = budget.charge();
        site.legacy.clear();
        site.legacy_variants.clear();
        site.legacy_unknown = None;
        let context = site.context_id.0;
        if inputs.contexts.get(context).is_some() {
            site.legacy_unknown.clone_from(&states.unknown[context]);
            if states.known[context].is_empty() && site.legacy_unknown.is_none() {
                site.legacy_unknown =
                    Some("context has no proved post-placement arrival".to_owned());
            }
            let mut variants = states.known[context].iter().copied().collect::<Vec<_>>();
            variants.sort_unstable();
            for variant in variants {
                if !budget.charge() {
                    break;
                }
                match index.home(variant, site.id.value, site.id.storage, provider, budget) {
                    Ok(homes) => {
                        site.legacy_variants
                            .extend(homes.into_iter().map(|home| Variant {
                                function: index.display[variant].clone(),
                                home,
                            }));
                    }
                    Err(reason) => {
                        site.legacy_unknown.get_or_insert(reason);
                    }
                }
            }
        } else {
            site.legacy_unknown =
                Some("context identity missing from detached inventory".to_owned());
        }
        site.legacy_variants.sort_by(|left, right| {
            (&left.function, &left.home).cmp(&(&right.function, &right.home))
        });
        site.legacy_variants.dedup();
    }
    if budget.exhausted {
        for site in &mut report.sites {
            site.legacy_unknown = Some("legacy comparison work budget".to_owned());
        }
    }
    for site in &mut report.sites {
        site.legacy = site
            .legacy_variants
            .iter()
            .map(|variant| variant.home.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if let Some(reason) = &site.legacy_unknown {
            site.legacy.push(format!("unknown: {reason}"));
        }
    }
    report.comparison_work = budget.used;
    report.comparison_failure = budget
        .exhausted
        .then(|| "legacy comparison work budget".to_owned());
}

pub(super) fn compare(
    report: &mut Report,
    program: &Program,
    provider: Memory,
    clones: &FxHashMap<String, String>,
    entries: &[super::super::own::EntryDecision],
    slots: &[Lineage],
) {
    let mut budget = Budget {
        used: 0,
        limit: report.work_limit.saturating_sub(report.work),
        exhausted: false,
    };
    report.legacy_clones.clear();
    for (variant, original) in clones {
        let _ = budget.charge();
        report
            .legacy_clones
            .push((variant.clone(), original.clone()));
    }
    report.legacy_clones.sort_by(|left, right| {
        let _ = budget.charge();
        left.cmp(right)
    });
    let mut index = Index::of(program, clones, entries, slots, &mut budget);
    let states = follow(&report.comparison_inputs, &mut index, &mut budget);
    publish(report, &index, &states, provider, &mut budget);
}

pub(super) fn emission_sites(
    report: &Report,
    program: &Program,
    clones: &FxHashMap<String, String>,
    entries: &[super::super::own::EntryDecision],
    slots: &[Lineage],
) -> Result<EmissionSites, String> {
    // Neither the solver's work budget nor its incomplete call-graph paths
    // restrict identity lookup for the sites it did report.
    let mut budget = Budget {
        used: 0,
        limit: usize::MAX,
        exhausted: false,
    };
    Index::of(program, clones, entries, slots, &mut budget).emission_sites(report)
}
