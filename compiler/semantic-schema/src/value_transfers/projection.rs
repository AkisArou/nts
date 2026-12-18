//! The authored values that can supply a checked receiving type.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};

use super::{Carrier, Place, property_index::PropertyIndex};
use crate::{MemberKind, NodeId, NodeKind, SemanticSnapshot, TypeId, TypeKind};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Conversion {
    Checked,
    Narrowed,
    Asserted,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct TransferSource {
    pub from: Option<Carrier>,
    pub site: NodeId,
    pub unchecked: bool,
}

/// Each source and target pair has a source location witnessing the transfer.
/// Both arrays have stable ordering independent of the capture's memo tables.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct ValueTransfers {
    #[serde(with = "transfer_map")]
    pub into: BTreeMap<Carrier, Vec<TransferSource>>,
    pub thrown: Vec<TransferSource>,
}

mod transfer_map {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    use super::{Carrier, TransferSource};

    pub(super) fn serialize<S: Serializer>(
        transfers: &BTreeMap<Carrier, Vec<TransferSource>>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        // JSON object keys cannot carry a checked place and type. Keep the
        // same key order in a sequence of entries for human-readable formats.
        if serializer.is_human_readable() {
            serializer.collect_seq(transfers)
        } else {
            transfers.serialize(serializer)
        }
    }

    pub(super) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<Carrier, Vec<TransferSource>>, D::Error> {
        if deserializer.is_human_readable() {
            let entries = Vec::<(Carrier, Vec<TransferSource>)>::deserialize(deserializer)?;
            Ok(entries.into_iter().collect())
        } else {
            BTreeMap::deserialize(deserializer)
        }
    }
}

#[derive(Debug)]
pub(super) struct Projection<'a, A> {
    snapshot: &'a SemanticSnapshot,
    properties: &'a PropertyIndex<'a>,
    assignable: A,
    answers: FxHashMap<(TypeId, TypeId), Option<bool>>,
    visited: FxHashSet<(Carrier, Carrier, Conversion)>,
    field_pairs: FxHashSet<(TypeId, TypeId, bool)>,
    pending: Vec<(Carrier, Carrier)>,
    edges: FxHashMap<(Carrier, Option<Carrier>), TransferSource>,
    thrown: BTreeMap<Option<Carrier>, NodeId>,
}

impl<'a, A: FnMut(TypeId, TypeId) -> Option<bool>> Projection<'a, A> {
    pub(super) fn new(
        snapshot: &'a SemanticSnapshot,
        properties: &'a PropertyIndex<'a>,
        assignable: A,
    ) -> Self {
        Self {
            snapshot,
            properties,
            assignable,
            answers: FxHashMap::default(),
            visited: FxHashSet::default(),
            field_pairs: FxHashSet::default(),
            pending: Vec::new(),
            edges: FxHashMap::default(),
            thrown: BTreeMap::new(),
        }
    }

    pub(super) fn throw(&mut self, value: NodeId, ty: Option<TypeId>, site: NodeId) {
        self.thrown
            .entry(ty.map(|ty| Carrier {
                place: Place::Expression(value),
                ty,
            }))
            .or_insert(site);
    }

    pub(super) fn transfer(
        &mut self,
        from: Place,
        source: Option<TypeId>,
        target: Carrier,
        site: NodeId,
        conversion: Conversion,
    ) {
        let Some(source) = source else {
            if from != target.place || conversion != Conversion::Narrowed {
                self.record_missing(target, site, conversion);
            }
            return;
        };
        let source = Carrier {
            place: from,
            ty: source,
        };
        let mut pending = std::mem::take(&mut self.pending);
        pending.push((source, target));
        while let Some((source, target)) = pending.pop() {
            if source == target {
                continue;
            }

            let source_kind = &self.snapshot.types[source.ty.0 as usize].kind;
            let target_kind = &self.snapshot.types[target.ty.0 as usize].kind;
            // Only expanding union arms can put another version of this
            // pair back on the stack. The edge map deduplicates leaf pairs.
            if (matches!(source_kind, TypeKind::Union(_))
                || matches!(target_kind, TypeKind::Union(_)))
                && !self.visited.insert((source, target, conversion))
            {
                continue;
            }
            let unchecked = conversion == Conversion::Asserted
                || (conversion == Conversion::Checked && opaque(source_kind));

            if let TypeKind::Union(arms) = source_kind {
                // A whole-union transfer carries its own unchecked suppliers.
                // Narrowing selects arms using the checker instead.
                if source.ty == target.ty
                    || unchecked
                    || (conversion == Conversion::Checked
                        && (matches!(target_kind, TypeKind::Union(_)) || opaque(target_kind)))
                {
                    self.record(Some(source), target, site, unchecked);
                }
                if let TypeKind::Union(targets) = target_kind {
                    for &ty in arms {
                        if source.ty == target.ty && !unchecked {
                            if !super::is_absence(&self.snapshot.types[ty.0 as usize].kind) {
                                pending.push((Carrier { ty, ..source }, Carrier { ty, ..target }));
                            }
                        } else {
                            self.project(
                                Carrier { ty, ..source },
                                target.place,
                                targets,
                                conversion,
                                &mut pending,
                            );
                        }
                    }
                } else {
                    pending.extend(arms.iter().filter_map(|&arm| {
                        self.can_supply(arm, target.ty, conversion)
                            .then_some((Carrier { ty: arm, ..source }, target))
                    }));
                }
                continue;
            }
            if let TypeKind::Union(arms) = target_kind {
                if unchecked {
                    self.record(Some(source), target, site, true);
                }
                self.project(source, target.place, arms, conversion, &mut pending);
                continue;
            }

            self.record(Some(source), target, site, unchecked);
            self.transfer_fields(source.ty, target.ty, site, unchecked);
            if let (Some(from), Some(into)) = (source.place.element(), target.place.element()) {
                let source_payloads = super::payloads(self.snapshot, source.ty);
                let target_payloads = super::payloads(self.snapshot, target.ty);
                for (ordinal, (&left, &right)) in
                    source_payloads.iter().zip(target_payloads).enumerate()
                {
                    let from = Carrier {
                        place: super::payload_place(
                            self.snapshot,
                            source.ty,
                            from.owner(),
                            ordinal,
                        ),
                        ty: left,
                    };
                    let into = Carrier {
                        place: super::payload_place(
                            self.snapshot,
                            target.ty,
                            into.owner(),
                            ordinal,
                        ),
                        ty: right,
                    };
                    if from != into {
                        // Mutating an alias stores in the original container.
                        // Both payload contracts describe that same storage.
                        self.record(Some(from), into, site, unchecked);
                        self.record(Some(into), from, site, unchecked);
                    }
                }
            }
        }
        self.pending = pending;
    }

    fn record_missing(&mut self, target: Carrier, site: NodeId, conversion: Conversion) {
        // A read with no stored contract still has the checker's refined
        // type. An unchecked transfer may carry a value outside that type.
        let unchecked = conversion != Conversion::Narrowed;
        if !unchecked && let TypeKind::Union(arms) = &self.snapshot.types[target.ty.0 as usize].kind
        {
            for &ty in arms {
                if !super::is_absence(&self.snapshot.types[ty.0 as usize].kind) {
                    self.record(None, Carrier { ty, ..target }, site, false);
                }
            }
        } else {
            self.record(None, target, site, unchecked);
        }
    }

    fn transfer_fields(&mut self, source: TypeId, target: TypeId, site: NodeId, unchecked: bool) {
        if source == target {
            return;
        }
        let (TypeKind::Object { .. }, TypeKind::Object { properties: wanted }) = (
            &self.snapshot.types[source.0 as usize].kind,
            &self.snapshot.types[target.0 as usize].kind,
        ) else {
            return;
        };
        if !self.field_pairs.insert((source, target, unchecked)) {
            return;
        }
        for field in wanted
            .iter()
            .filter(|field| field.kind == MemberKind::Field)
        {
            let Some(into) = field.declaration else {
                continue;
            };
            let Some(found) = self.properties.field(source, &field.name) else {
                continue;
            };
            let Some(from) = found.declaration else {
                continue;
            };
            let (from, into) = (
                Carrier {
                    place: Place::Binding(from),
                    ty: found.ty,
                },
                Carrier {
                    place: Place::Binding(into),
                    ty: field.ty,
                },
            );
            if from != into {
                self.record(Some(from), into, site, unchecked);
                if !field.readonly && !found.readonly {
                    self.record(Some(into), from, site, unchecked);
                }
            }
        }
    }

    fn record(&mut self, from: Option<Carrier>, target: Carrier, site: NodeId, unchecked: bool) {
        let source = TransferSource {
            from,
            site,
            unchecked,
        };
        let current = self.edges.entry((target, from)).or_insert(source);
        if unchecked && !current.unchecked {
            *current = source;
        }
    }

    fn project(
        &mut self,
        source: Carrier,
        into: Place,
        targets: &[TypeId],
        conversion: Conversion,
        pending: &mut Vec<(Carrier, Carrier)>,
    ) {
        pending.extend(targets.iter().filter_map(|&target| {
            self.can_supply(source.ty, target, conversion).then_some((
                source,
                Carrier {
                    place: into,
                    ty: target,
                },
            ))
        }));
    }

    fn can_supply(&mut self, source: TypeId, target: TypeId, conversion: Conversion) -> bool {
        if super::is_absence(&self.snapshot.types[source.0 as usize].kind)
            || super::is_absence(&self.snapshot.types[target.0 as usize].kind)
        {
            return false;
        }
        if source == target
            || conversion == Conversion::Asserted
            || opaque(&self.snapshot.types[source.0 as usize].kind)
            || opaque(&self.snapshot.types[target.0 as usize].kind)
        {
            return true;
        }

        self.query(source, target)
            || (conversion == Conversion::Narrowed && self.query(target, source))
    }

    fn query(&mut self, source: TypeId, target: TypeId) -> bool {
        self.answers
            .entry((source, target))
            .or_insert_with(|| (self.assignable)(source, target))
            .unwrap_or(true)
    }

    pub(super) fn finish(self) -> ValueTransfers {
        let mut into: BTreeMap<_, Vec<_>> = BTreeMap::new();
        for ((target, _), source) in self.edges {
            into.entry(target).or_default().push(source);
        }
        for sources in into.values_mut() {
            sources.sort_unstable_by_key(|source| source.from);
        }
        ValueTransfers {
            into,
            thrown: self
                .thrown
                .into_iter()
                .map(|(from, site)| TransferSource {
                    from,
                    site,
                    unchecked: false,
                })
                .collect(),
        }
    }
}

impl ValueTransfers {
    pub fn carriers_at(&self, place: Place) -> impl Iterator<Item = Carrier> + '_ {
        self.into
            .range(
                Carrier {
                    place,
                    ty: TypeId(0),
                }..=Carrier {
                    place,
                    ty: TypeId(u32::MAX),
                },
            )
            .map(|(&carrier, _)| carrier)
    }

    /// Validate every graph endpoint. A type is always accompanied by a place
    /// owned by syntax in this snapshot, independently of its interned shape.
    pub fn validate(&self, snapshot: &SemanticSnapshot) -> Result<(), crate::SnapshotError> {
        let valid_site = |site: NodeId| {
            snapshot
                .nodes
                .get(site.0 as usize)
                .is_some_and(|node| matches!(node.kind, NodeKind::Syntax(_)))
        };
        let valid_carrier = |carrier: Carrier| {
            carrier.place.has_checked_owner(snapshot)
                && snapshot.types.get(carrier.ty.0 as usize).is_some()
        };
        if let Some(target) = self.into.keys().find(|&&target| !valid_carrier(target)) {
            let kind = crate::walk::kind_of(snapshot, target.place.owner());
            return Err(crate::SnapshotError::Project(format!(
                "checked value transfer target {target:?} has no program owner (syntax {kind:?})"
            )));
        }
        if let Some(source) = self
            .into
            .values()
            .flatten()
            .chain(&self.thrown)
            .find(|source| {
                !valid_site(source.site)
                    || source.from.is_some_and(|carrier| !valid_carrier(carrier))
            })
        {
            let kind = source
                .from
                .and_then(|carrier| crate::walk::kind_of(snapshot, carrier.place.owner()));
            return Err(crate::SnapshotError::Project(format!(
                "checked value transfer source {source:?} has no program owner (syntax {kind:?})"
            )));
        }
        Ok(())
    }
}

fn opaque(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Any
            | TypeKind::Unknown
            | TypeKind::NonPrimitive
            | TypeKind::Evolving
            | TypeKind::Unsupported { .. }
            | TypeKind::TypeParameter {
                constraint: None,
                ..
            }
    )
}
