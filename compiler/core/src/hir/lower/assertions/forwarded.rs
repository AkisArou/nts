//! Runtime storage and payload types of a generic presence intersection.

use super::{FuncBuilder, HirType, NodeId, TypeId};
use crate::hir::lower::absence::{absence_of_member, parts_within, tested_parameter};
use nts_semantic_schema::TypeKind;

/// The parameter whose values a presence intersection still carries. The
/// checker gives the same intersection to a test and to a type-only claim.
pub(in crate::hir::lower) fn parameter(probe: &FuncBuilder<'_>, at: NodeId) -> Option<TypeId> {
    let ty = *probe
        .snapshot
        .node_types
        .get(&probe.through_parentheses(at))?;
    parameter_of(probe, ty)
}

/// The same, of a type.
pub(in crate::hir::lower) fn parameter_of(probe: &FuncBuilder<'_>, ty: TypeId) -> Option<TypeId> {
    let TypeKind::Intersection(members) = &probe.snapshot.types.get(ty.0 as usize)?.kind else {
        return None;
    };
    let parameter = tested_parameter(probe.snapshot, members)?;
    if members
        .iter()
        .any(|member| absence_of_member(probe.snapshot, *member).is_some())
    {
        return None;
    }
    probe
        .sources
        .every(parameter)
        .iter()
        .any(|source| parts_within(probe.snapshot, *source, None).admit_an_absence())
        .then_some(parameter)
}

/// The representation of the present payload, where the copy has one
/// layout for it. Consumers use this to select an operation after checking
/// the carrier's tag.
pub(in crate::hir::lower) fn payload(probe: &FuncBuilder<'_>, at: NodeId) -> Option<HirType> {
    let parameter = parameter(probe, at)?;
    let parts = probe.parts_of(parameter);
    if parts.present.is_empty() || parts.present.contains(&parameter) {
        return None;
    }
    probe
        .represent_union(&parts.present)
        .filter(|ty| *ty != HirType::Erased)
}
