//! Dispatch entries a layout can supply, indexed when numbering is complete.

use rustc_hash::FxHashMap;

use super::{Hierarchy, MemberKey, TypeId};

type Slot = ((TypeId, MemberKey, bool), u32);

#[derive(Debug, Default)]
pub(super) struct LayoutSlots {
    entries: Vec<Slot>,
    methods: FxHashMap<TypeId, Vec<usize>>,
    direct_fields: FxHashMap<TypeId, Vec<usize>>,
    fields: Vec<usize>,
}

impl LayoutSlots {
    fn of(hierarchy: &Hierarchy) -> Self {
        let mut indexed = Self::default();
        for (key @ (root, member, _), &slot) in &hierarchy.slots {
            let at = indexed.entries.len();
            indexed.entries.push((key.clone(), slot));
            if let Some((family, _)) = hierarchy.access_families.for_key(*root, member) {
                for supply in &family.supplies {
                    let slots = indexed.direct_fields.entry(supply.owner).or_default();
                    if slots.last() != Some(&at) {
                        slots.push(at);
                    }
                }
                indexed.fields.push(at);
            } else {
                indexed.methods.entry(*root).or_default().push(at);
            }
        }
        indexed
    }

    fn for_receiver<'a>(
        &'a self,
        hierarchy: &Hierarchy,
        ty: TypeId,
        class: bool,
    ) -> impl Iterator<Item = &'a Slot> {
        let fields = if class {
            // Only a structural schema can also reserve a row that has no
            // executable supplier of its own.
            self.direct_fields.get(&ty).map_or(&[][..], Vec::as_slice)
        } else {
            &self.fields
        };
        hierarchy
            .override_ancestors(ty)
            .into_iter()
            .filter_map(|root| self.methods.get(&root))
            .flatten()
            .chain(fields)
            .map(|&at| &self.entries[at])
    }
}

pub(super) fn freeze(hierarchy: &mut Hierarchy) {
    if !hierarchy.slots.is_empty() {
        hierarchy.layout_slots = Some(Box::new(LayoutSlots::of(hierarchy)));
    }
}

/// Early probes can run before the last slots are numbered. Once the catalog
/// is built, a layout visits its ancestor roots and possible field entries.
pub(super) fn candidates(
    hierarchy: &Hierarchy,
    ty: TypeId,
    class: bool,
) -> impl Iterator<Item = (&(TypeId, MemberKey, bool), &u32)> {
    let index = hierarchy.layout_slots.as_ref();
    index
        .into_iter()
        .flat_map(move |index| index.for_receiver(hierarchy, ty, class))
        .map(|(key, slot)| (key, slot))
        .chain(
            index
                .is_none()
                .then(|| hierarchy.slots.iter())
                .into_iter()
                .flatten(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_visits_only_its_ancestor_slots() {
        let mut hierarchy = Hierarchy::default();
        let method = MemberKey::method("read".into());
        for root in 0..256 {
            hierarchy.slot((TypeId(root), method.clone(), false));
        }
        let derived = TypeId(512);
        hierarchy.base.insert(derived, TypeId(2));
        hierarchy.implements.insert(derived, vec![TypeId(4)]);
        freeze(&mut hierarchy);
        let mut slots: Vec<_> = candidates(&hierarchy, derived, true)
            .map(|(_, slot)| *slot)
            .collect();
        slots.sort_unstable();
        assert_eq!(slots, [2, 4]);
    }
}
