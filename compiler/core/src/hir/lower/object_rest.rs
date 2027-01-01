//! `CopyDataProperties` for an object pattern's rest element.

use super::{
    BinOp, Declares, Diagnostic, Enumerated, FuncBuilder, HirType, ManagedType, NodeId, OpKind,
    PropertyKey, Terminator, TypeKind, ValueId, own_keys::OwnKeys, syntax,
};
use nts_semantic_schema::walk;

#[derive(Debug)]
pub(super) struct RestSite {
    pub(super) target: NodeId,
    pub(super) source: Option<NodeId>,
    pub(super) source_type: Option<super::TypeId>,
    pub(super) excluded: Option<Vec<PropertyKey>>,
}

struct RestProperty {
    key: PropertyKey,
    source: Enumerated,
    presence: Option<u32>,
    destination: Option<u32>,
}

/// Record the source bits even when nothing else observes these keys. In a
/// copy, a missing key and one whose value is undefined have distinct results.
pub(super) fn optional_rest_keys(
    probe: &FuncBuilder,
    keys: &mut rustc_hash::FxHashSet<String>,
) -> rustc_hash::FxHashSet<super::TypeId> {
    let mut symbols = rustc_hash::FxHashSet::default();
    for (index, _) in probe.snapshot.nodes.iter().enumerate() {
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let pattern = NodeId(index);
        let Some(rest) = probe.object_rest_element(pattern) else {
            continue;
        };
        let Some(site) = probe.object_rest_site(rest) else {
            continue;
        };
        let ty = site.source_type;
        for ty in ty
            .into_iter()
            .flat_map(|ty| probe.object_types_a_value_may_be(ty))
        {
            let Some(TypeKind::Object { properties }) = probe
                .snapshot
                .types
                .get(ty.0 as usize)
                .map(|record| &record.kind)
            else {
                continue;
            };
            for property in properties.iter().filter(|property| property.optional) {
                match &property.name {
                    PropertyKey::Symbol(symbol) => {
                        symbols.insert(*symbol);
                    }
                    PropertyKey::Name(name) => {
                        keys.insert(name.clone());
                    }
                    PropertyKey::Private(_) => {}
                }
            }
        }
    }
    symbols
}

impl FuncBuilder<'_> {
    /// A named `in` on a rest result needs the shared membership plan even
    /// where its written type has no member of that name.
    pub(super) fn can_hold_a_rest(&self, face: super::TypeId) -> bool {
        let sites = &self.added_keys.rests.all;
        if sites.is_empty() {
            return false;
        }
        let made: Vec<_> = sites.iter().flat_map(|&site| self.built_at(site)).collect();
        super::json_parse::may_be_held_as(self.snapshot, face, &made)
    }

    pub(super) fn object_rest_target(&self, rest: NodeId) -> Option<NodeId> {
        let kind = self.kind_of(rest)?;
        if !matches!(kind, syntax::BINDING_ELEMENT | syntax::SPREAD_ASSIGNMENT) {
            return None;
        }
        let pattern = self.syntactic_parent(rest)?;
        match kind {
            syntax::BINDING_ELEMENT
                if self.kind_of(pattern) == Some(syntax::OBJECT_BINDING_PATTERN) =>
            {
                self.child_slots::<4>(rest)?[0]?;
                self.rest_target(rest)
            }
            syntax::SPREAD_ASSIGNMENT
                if super::elision_patterns::an_assignment_pattern(self, pattern) =>
            {
                self.children(rest).first().copied()
            }
            _ => None,
        }
    }

    pub(super) fn object_rest_site(&self, rest: NodeId) -> Option<RestSite> {
        let target = self.object_rest_target(rest)?;
        let pattern = self.syntactic_parent(rest)?;
        let binding = self.kind_of(pattern) == Some(syntax::OBJECT_BINDING_PATTERN);
        let argument = if binding {
            self.object_binding_source(pattern)
        } else {
            self.object_assignment_source(pattern)
        };
        let source = (argument != pattern).then_some(argument);
        let source_type = if binding {
            self.snapshot
                .node_types
                .get(&argument)
                .or_else(|| self.snapshot.node_types.get(&pattern))
                .copied()
        } else {
            super::access_family_sites::assignment_source(self, pattern)
        };
        let excluded = self
            .children(pattern)
            .into_iter()
            .take_while(|&member| member != rest)
            .map(|member| {
                let name = if binding {
                    super::binding_element_parts(self, member)?.0
                } else {
                    *self.children(member).first()?
                };
                self.property_key(name)
            })
            .collect();
        Some(RestSite {
            target,
            source,
            source_type,
            excluded,
        })
    }

    pub(super) fn object_rest_element(&self, pattern: NodeId) -> Option<NodeId> {
        match self.kind_of(pattern)? {
            syntax::OBJECT_BINDING_PATTERN => {
                let last = *self.children(pattern).last()?;
                self.child_slots::<4>(last)?[0]?;
                Some(last)
            }
            syntax::OBJECT_LITERAL_EXPRESSION => {
                let last = *self.children(pattern).last()?;
                (self.kind_of(last) == Some(syntax::SPREAD_ASSIGNMENT)).then_some(last)
            }
            _ => None,
        }
    }

    pub(super) fn object_binding_source(&self, pattern: NodeId) -> NodeId {
        let source = || {
            let declaration = walk::parent(self.snapshot, pattern)?;
            if self.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
                return None;
            }
            self.child_slots::<4>(declaration)?[3]
        };
        source().unwrap_or(pattern)
    }

    pub(super) fn object_assignment_source(&self, pattern: NodeId) -> NodeId {
        let source = || {
            let assignment = walk::parent(self.snapshot, pattern)?;
            let [left, operator, value] = self.children(assignment).try_into().ok()?;
            (left == pattern
                && self.kind_of(assignment) == Some(syntax::BINARY_EXPRESSION)
                && self.kind_of(operator) == Some(syntax::EQUALS_TOKEN))
            .then_some(value)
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
        while let OpKind::Convert(inner) | OpKind::Erase { value: inner, .. } =
            self.values[source.0 as usize].kind
        {
            if self.known_allocation(inner).is_none() {
                break;
            }
            source = inner;
        }
        let (target, erase) = match self.type_of(destination) {
            Some(HirType::Managed(ManagedType::Object(target))) => Some((target, false)),
            Some(HirType::Erased) => self
                .empty_record_type(destination)
                .map(|target| (target, true)),
            _ => None,
        }
        .ok_or_else(|| self.unsupported(element, "an object rest target without a fixed layout"))?;
        if super::class_symbol(self.snapshot, self.class_behind(target)).is_some()
            || self.is_a_signature(target)
        {
            return Err(self.unsupported(
                element,
                "an object rest target that requires a class or function identity",
            ));
        }
        let into = self.layout_of(element, target)?;
        let origin = self.origin(element);
        let ty = HirType::Managed(ManagedType::Object(target));
        let result = self.allocate(ty.clone(), &origin);
        let result = self.over_key_layouts(
            (element, argument),
            source,
            "object rest",
            &ty,
            true,
            |lower, source, own| {
                lower.fill_object_rest(
                    element,
                    (source, own),
                    (result, target, &into),
                    excluded,
                )?;
                Ok(result)
            },
        )?;
        if erase {
            Ok(self.erased(result, super::Absent::Impossible, &origin))
        } else {
            Ok(result)
        }
    }

    fn fill_object_rest(
        &mut self,
        element: NodeId,
        (source, own): (ValueId, OwnKeys),
        (result, target, into): (ValueId, super::TypeId, &super::Layout),
        excluded: &[PropertyKey],
    ) -> Result<(), Diagnostic> {
        let members = self.plan_object_rest(element, &own, (target, into), excluded)?;
        let origin = self.origin(element);
        // Take the initial set of keys before the first getter. A getter can
        // delete a later property, which the copy skips, or add one absent
        // from the initial set, which the copy never visits.
        let mut after_getter = false;
        let initial: Vec<_> = members
            .iter()
            .map(|member| {
                let present = if after_getter {
                    member
                        .presence
                        .map(|bit| self.has_bit(source, bit, &origin))
                } else {
                    None
                };
                after_getter |= member.source == Enumerated::Getter;
                present
            })
            .collect();
        for (member, initial) in members.into_iter().zip(initial) {
            let after = member.presence.map(|bit| {
                let present = self.has_bit(source, bit, &origin);
                let present = if let Some(initial) = initial {
                    self.push(
                        OpKind::Binary {
                            op: BinOp::BitAnd,
                            lhs: initial,
                            rhs: present,
                        },
                        HirType::Bool,
                        origin.clone(),
                    )
                } else {
                    present
                };
                self.where_the_rest_key_is_present(present)
            });
            let want = member
                .destination
                .map_or(&HirType::Erased, |slot| &into.fields[slot as usize].ty);
            let read = self.own_member_value(
                element,
                source,
                (own.owner, &own.layout),
                (member.source, &member.key),
                ("object rest", want),
            )?;
            if let Some(slot) = member.destination {
                let read = self.coerce(read, want, element)?;
                self.field_set(result, slot, read, &origin);
            }
            if let Some(after) = after {
                self.terminate(Terminator::Jump {
                    target: after,
                    args: Vec::new(),
                });
                self.switch_to(after);
            }
        }
        Ok(())
    }

    fn plan_object_rest(
        &self,
        element: NodeId,
        own: &OwnKeys,
        (target, into): (super::TypeId, &super::Layout),
        excluded: &[PropertyKey],
    ) -> Result<Vec<RestProperty>, Diagnostic> {
        let names = own
            .keys
            .iter()
            .map(|key| (key.from, PropertyKey::Name(key.name.clone()), key.bit));
        let mut members = Vec::new();
        for (from, key, bit) in names {
            if !excluded.contains(&key) {
                self.plan_rest_property(
                    element,
                    (own.owner, target),
                    into,
                    (from, key, bit),
                    &mut members,
                )?;
            }
        }
        for (from, key) in self.enumerable_members(own.owner, &own.layout, |key| {
            matches!(key, PropertyKey::Symbol(_))
        }) {
            if excluded.contains(key) {
                continue;
            }
            let bit = if self.declares(own.owner, key) == Declares::Optionally {
                Some(self.enumerated_bit(element, own.owner, key)?)
            } else {
                None
            };
            self.plan_rest_property(
                element,
                (own.owner, target),
                into,
                (from, key.clone(), bit),
                &mut members,
            )?;
        }
        if into.fields.iter().any(|field| {
            self.declares(target, &field.name) != Declares::Optionally
                && !members.iter().any(|member| member.key == field.name)
        }) {
            return Err(self.unsupported(
                element,
                "object rest whose target requires a property the source does not copy",
            ));
        }
        Ok(members)
    }

    fn plan_rest_property(
        &self,
        element: NodeId,
        (source, target): (super::TypeId, super::TypeId),
        into: &super::Layout,
        (from, key, presence): (Enumerated, PropertyKey, Option<u32>),
        members: &mut Vec<RestProperty>,
    ) -> Result<(), Diagnostic> {
        let destination = into.index_of_key(&key);
        if destination.is_none() {
            if self.declared_type_of(target, &key).is_some() {
                return Err(self.unsupported(
                    element,
                    &format!("object rest whose target has no data slot for its property `{key}`"),
                ));
            }
            if from != Enumerated::Getter {
                return Ok(());
            }
        }
        if destination.is_some() {
            let may_be_deleted = key
                .public_name()
                .is_some_and(|name| self.added_keys.deleted.contains(name));
            if presence.is_none() && (may_be_deleted || self.defined_by_a_write(&[source], &key)) {
                return Err(self.unsupported(
                    element,
                    &format!("object rest of the property `{key}`, whose presence the source layout cannot tell"),
                ));
            }
            if presence.is_some() && self.declares(target, &key) != Declares::Optionally {
                return Err(self.unsupported(
                    element,
                    &format!(
                        "object rest whose target requires `{key}`, which the source may lack"
                    ),
                ));
            }
        }
        members.push(RestProperty {
            key,
            source: from,
            presence,
            destination,
        });
        Ok(())
    }

    fn where_the_rest_key_is_present(&mut self, cond: ValueId) -> super::BlockId {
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
