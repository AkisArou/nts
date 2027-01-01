//! CopyDataProperties for an object pattern's rest element.

use super::{
    Declares, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, PropertyKey,
    Terminator, TypeKind, ValueId, syntax,
};
use nts_semantic_schema::walk;

/// Record the source bits even when nothing else observes these keys. In a
/// copy, a missing key and one whose value is undefined have distinct results.
pub(super) fn optional_rest_keys(probe: &FuncBuilder, keys: &mut rustc_hash::FxHashSet<String>) {
    for (index, _) in probe.snapshot.nodes.iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let pattern = NodeId(index);
        if probe.kind_of(pattern) != Some(syntax::OBJECT_BINDING_PATTERN)
            || !probe.children(pattern).last().is_some_and(|&last| {
                probe
                    .child_slots::<4>(last)
                    .is_some_and(|parts| parts[0].is_some())
            })
        {
            continue;
        }
        let source = probe.object_binding_source(pattern);
        for node in [pattern, source] {
            let Some(ty) = probe.snapshot.node_types.get(&node) else {
                continue;
            };
            for ty in probe.object_types_a_value_may_be(*ty) {
                let Some(TypeKind::Object { properties }) = probe
                    .snapshot
                    .types
                    .get(ty.0 as usize)
                    .map(|record| &record.kind)
                else {
                    continue;
                };
                keys.extend(
                    properties
                        .iter()
                        .filter(|property| property.optional)
                        .filter_map(|property| property.name.public_name().map(str::to_owned)),
                );
            }
        }
    }
}

impl FuncBuilder<'_> {
    pub(super) fn object_binding_source(&self, pattern: NodeId) -> NodeId {
        let source = || {
            let declaration = walk::parent(self.snapshot, pattern)?;
            (self.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION))
                .then(|| self.child_slots::<4>(declaration)?[3])
                .flatten()
        };
        source().unwrap_or(pattern)
    }

    pub(super) fn copy_object_rest(
        &mut self,
        element: NodeId,
        destination: NodeId,
        argument: NodeId,
        mut source: ValueId,
        excluded: &[PropertyKey],
    ) -> Result<ValueId, Diagnostic> {
        while let OpKind::Convert(inner) = self.values[source.0 as usize].kind {
            if self.known_allocation(inner).is_none() {
                break;
            }
            source = inner;
        }
        let Some(own) = self.fixed_own_keys(element, argument, source, true) else {
            return Err(self.unsupported(
                element,
                "object rest from a source without one known own layout",
            ));
        };
        let ty = self.type_of(destination);
        let Some(HirType::Managed(ManagedType::Object(target))) = ty else {
            return Err(self.unsupported(element, "an object rest target without a fixed layout"));
        };
        let into = self.layout_of(element, target)?;
        let mut members: Vec<_> = own
            .keys
            .into_iter()
            .map(|key| (key.from, PropertyKey::Name(key.name), key.bit))
            .collect();
        for (from, key) in self.enumerable_members(own.owner, &own.layout, |key| {
            matches!(key, PropertyKey::Symbol(_))
        }) {
            if excluded.contains(&key) {
                continue;
            }
            if self.declares(own.owner, &key) == Declares::Optionally {
                return Err(
                    self.unsupported(element, "object rest with an optional symbol property")
                );
            }
            members.push((from, key, None));
        }
        members.retain(|(_, key, _)| !excluded.contains(key));
        if into.fields.iter().any(|field| {
            self.declares(target, &field.name) != Declares::Optionally
                && !members.iter().any(|(_, key, _)| *key == field.name)
        }) {
            return Err(self.unsupported(
                element,
                "object rest whose target requires a property the source does not copy",
            ));
        }
        let copied_names = members.iter().filter_map(|(_, key, _)| {
            key.public_name()
                .filter(|name| !super::own_keys::is_array_index(name))
        });
        let target_names = into.fields.iter().filter_map(|field| {
            field
                .name
                .public_name()
                .filter(|name| !super::own_keys::is_array_index(name))
                .filter(|_| members.iter().any(|(_, key, _)| *key == field.name))
        });
        if !copied_names.eq(target_names) {
            return Err(self.unsupported(
                element,
                "object rest whose target layout changes the order of its own keys",
            ));
        }
        let origin = self.origin(element);
        let result = self.allocate(HirType::Managed(ManagedType::Object(target)), &origin);
        for (from, key, bit) in members {
            let slot = into.index_of_key(&key).ok_or_else(|| {
                self.unsupported(
                    element,
                    &format!("object rest whose target layout lacks the own property `{key}`"),
                )
            })?;
            if bit.is_some() && self.declares(target, &key) != Declares::Optionally {
                return Err(self.unsupported(
                    element,
                    &format!("object rest whose target makes optional property `{key}` required"),
                ));
            }
            let after = bit.map(|bit| self.where_the_rest_key_is_present(source, bit, element));
            let want = &into.fields[slot as usize].ty;
            let read = self.own_member_value(
                element,
                source,
                (own.owner, &own.layout),
                (from, &key),
                ("object rest", want),
            )?;
            let read = self.coerce(read, want, element)?;
            self.field_set(result, slot, read, &origin);
            if let Some(after) = after {
                self.terminate(Terminator::Jump {
                    target: after,
                    args: Vec::new(),
                });
                self.switch_to(after);
            }
        }
        Ok(result)
    }

    fn where_the_rest_key_is_present(
        &mut self,
        source: ValueId,
        bit: u32,
        at: NodeId,
    ) -> super::BlockId {
        let origin = self.origin(at);
        let cond = self.has_bit(source, bit, &origin);
        let copy = self.new_block();
        let after = self.new_block();
        self.terminate(Terminator::Branch {
            cond,
            then_target: copy,
            then_args: Vec::new(),
            else_target: after,
            else_args: Vec::new(),
        });
        self.switch_to(copy);
        after
    }
}
