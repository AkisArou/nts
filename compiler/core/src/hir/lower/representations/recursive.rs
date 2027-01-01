//! Finite storage for types whose representation would embed itself.

use nts_semantic_schema::IndexSignature;
use rustc_hash::FxHashSet;

use super::{SemanticSnapshot, TypeId, TypeKind};

pub(super) fn dictionary_signature(
    snapshot: &SemanticSnapshot,
    ty: TypeId,
) -> Option<&IndexSignature> {
    let [signature] = snapshot.index_signatures.get(&ty)?.as_slice() else {
        return None;
    };
    match kind(snapshot, ty)? {
        TypeKind::Object { properties } if properties.is_empty() => Some(signature),
        _ => None,
    }
}

fn kind(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<&TypeKind> {
    Some(&snapshot.types.get(ty.0 as usize)?.kind)
}

/// One collection edge of the representation graph. A fixed object layout
/// terminates expansion, even when its fields eventually contain this type.
fn slot(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<(TypeId, Slot)> {
    if let Some(TypeKind::Array(element)) = kind(snapshot, ty) {
        return Some((*element, Slot::Array));
    }
    let signature = dictionary_signature(snapshot, ty)?;
    matches!(
        kind(snapshot, signature.key)?,
        TypeKind::String | TypeKind::TemplateLiteral { .. }
    )
    .then_some((signature.value, Slot::Entry))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Entry,
    Array,
}

/// A union entering its own collection cycle can use its existing tag. A
/// cycle of only collections has one successor at every step. Choose its
/// first slot by kind and `TypeId`, preferring a dictionary's already-tagged
/// storage. Both choices describe the type graph independently of the caller
/// or the order in which the representation walk encounters its types.
pub(super) fn tagged_slot(snapshot: &SemanticSnapshot, owner: TypeId, value: TypeId) -> bool {
    if matches!(kind(snapshot, value), Some(TypeKind::Union(_))) {
        return reaches(snapshot, value, owner, &mut FxHashSet::default());
    }
    let Some((_, owner_slot)) = slot(snapshot, owner) else {
        return false;
    };
    let mut next = value;
    let mut seen = FxHashSet::default();
    while next != owner {
        let Some((following, next_slot)) = slot(snapshot, next) else {
            return false;
        };
        if (next_slot, next.0) < (owner_slot, owner.0) || !seen.insert(next) {
            return false;
        }
        next = following;
    }
    true
}

pub(in crate::hir::lower) fn array_slot_is_tagged(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    matches!(kind(snapshot, ty), Some(TypeKind::Array(element)) if tagged_slot(snapshot, ty, *element))
}

pub(in crate::hir::lower) fn recursive_array(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    matches!(kind(snapshot, ty), Some(TypeKind::Array(element))
        if reaches(snapshot, *element, ty, &mut FxHashSet::default()))
}

fn reaches(
    snapshot: &SemanticSnapshot,
    from: TypeId,
    owner: TypeId,
    seen: &mut FxHashSet<TypeId>,
) -> bool {
    if from == owner {
        return true;
    }
    if let Some(TypeKind::Union(members)) = kind(snapshot, from) {
        return seen.insert(from)
            && members
                .iter()
                .any(|&member| reaches(snapshot, member, owner, seen));
    }
    if let Some((element, _)) = slot(snapshot, from) {
        return seen.insert(from) && reaches(snapshot, element, owner, seen);
    }
    false
}
