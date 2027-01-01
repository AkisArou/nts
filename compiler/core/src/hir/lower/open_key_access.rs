//! Reads of fixed-layout data properties by a string whose type lists no names.
//! The key is resolved against the layout of the actual receiver.

use super::assertions::{PayloadUse, read_payload};
use super::key_answers::{Asked, Inquiry};
use super::layout_keys::{Has, Keys, Kind, Reach};
use super::own_key_calls::{Question, settled_objects};
use super::{
    Absent, BinOp, ClassTest, Diagnostic, Field, FuncBuilder, HirType, ManagedType, NodeId, OpKind,
    Terminator, TypeId, ValueId, erasable, interfaces,
};

const TEXT: HirType = HirType::Managed(ManagedType::String);

struct Shape {
    owners: Vec<TypeId>,
    keys: Keys,
}

struct Slot<'a> {
    index: u32,
    field: &'a Field,
    has: Has,
}

impl FuncBuilder<'_> {
    /// The open string-key form. A written name, a closed set of names, a
    /// dictionary and an array each already have their own access.
    pub(super) fn open_key_nodes(&self, at: NodeId) -> Option<(NodeId, NodeId)> {
        let member = self.member_reference(at).filter(|member| member.indexed)?;
        if self.checked_expression_key(member.key).is_some() || self.has_closed_keys_at(member.key)
        {
            return None;
        }
        match self.type_of(member.key)? {
            ty if ty == TEXT => {}
            HirType::Erased if self.snapshot.has_javascript => {}
            _ => return None,
        }
        let owners = match self.type_of(member.receiver)? {
            HirType::Managed(ManagedType::Object(ty)) => vec![ty],
            HirType::Erased => settled_objects(self.snapshot, self.read_type(member.receiver)?)?,
            _ => return None,
        };
        (!owners.is_empty()
            && owners.into_iter().all(|owner| {
                !self.snapshot.index_signatures.contains_key(&owner)
                    && !self.is_tuple(owner)
                    && !self.is_a_signature(owner)
                    && super::module_of_namespace(self.snapshot, owner).is_none()
                    && super::primitive_wrapper::Wrapper::of(owner).is_none()
                    && !self.hierarchy.names_an_error(owner)
            }))
        .then_some((member.receiver, member.key))
    }

    pub(super) fn lower_open_key_read(
        &mut self,
        at: NodeId,
        (receiver, key): (NodeId, NodeId),
        object: ValueId,
        index: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let text = if self.values[index.0 as usize].ty == HirType::Erased {
            read_payload(self, key, index, TEXT, PayloadUse::ConcreteSlot)?
        } else {
            self.as_string(key, index)?
        };
        let reach = self.reach_of(receiver, object);
        if self.known_allocation(object).is_some() {
            return self.read_open_key(at, object, text, &reach);
        }
        let inquiry = Inquiry {
            question: Question::Member,
            asked: Asked::Read,
            reach,
        };
        Ok(self.call_an_answer(at, &inquiry, object, Some(text)))
    }

    pub(super) fn read_open_key(
        &mut self,
        at: NodeId,
        object: ValueId,
        text: ValueId,
        reach: &Reach,
    ) -> Result<ValueId, Diagnostic> {
        let shapes = self.open_key_shapes(at, object, reach);
        self.over_kinds(
            at,
            object,
            HirType::Erased,
            shapes,
            |builder, shape| builder.open_key_in_shape(at, object, text, shape),
            |builder| {
                builder.stop_by_name(
                    "a computed field read on an object with no known layout",
                    &builder.origin(at),
                );
                Ok(None)
            },
        )
    }

    /// Membership can group receivers by their names alone. A field access
    /// also needs to distinguish their storage layouts.
    fn open_key_shapes(&mut self, at: NodeId, object: ValueId, reach: &Reach) -> Vec<Kind<Shape>> {
        let mut shapes: Vec<Kind<Shape>> = Vec::new();
        for kind in self.kinds_of_object(at, object, reach, Question::Member) {
            for owner in kind.classes {
                if let Some(shape) = shapes.iter_mut().find(|shape| {
                    kind.test == ClassTest::Layout
                        && shape.test == ClassTest::Layout
                        && self.laid_out_alike(shape.classes[0], owner)
                        && shape.keys.keys == kind.keys
                }) {
                    shape.classes.push(owner);
                    shape.keys.owners.push(owner);
                } else {
                    shapes.push(Kind {
                        classes: vec![owner],
                        test: kind.test.clone(),
                        keys: Shape {
                            owners: vec![owner],
                            keys: kind.keys.clone(),
                        },
                    });
                }
            }
        }
        shapes
    }

    fn open_key_in_shape(
        &mut self,
        at: NodeId,
        object: ValueId,
        text: ValueId,
        shape: &Shape,
    ) -> Result<ValueId, Diagnostic> {
        let owner = shape.owners[0];
        let layout = self.layout_of(at, owner)?;
        let slots: Vec<_> = layout
            .fields
            .iter()
            .enumerate()
            .filter_map(|(index, field)| {
                let name = field.name.public_name()?;
                let has = shape.keys.has(name);
                (has != Has::Constant(false)).then_some(Slot {
                    index: u32::try_from(index).ok()?,
                    field,
                    has,
                })
            })
            .collect();
        let mut names: Vec<_> = slots
            .iter()
            .filter_map(|slot| slot.field.name.public_name())
            .collect();
        let others: Vec<_> = shape.other_names(&names).collect();
        let checks_other_names = !others.is_empty();
        names.extend(others);
        if names.is_empty() && !shape.keys.open {
            return Ok(self.push(OpKind::ConstUndefined, HirType::Erased, self.origin(at)));
        }
        let position = self.place_among(at, text, names);
        let origin = self.origin(at);
        let join = self.new_block();
        let missing = self.new_block();
        let object = self.open_key_object(at, object, owner);
        for (index, slot) in (0_i128..).zip(slots) {
            let matches = self.compare_position(at, BinOp::Eq, position, index);
            let (selected, next) = (self.new_block(), self.new_block());
            self.branch_empty(matches, selected, next);
            self.switch_to(selected);
            self.read_open_slot(at, shape, object, &slot, missing, join);
            self.switch_to(next);
        }
        if shape.keys.open {
            self.stop_by_name("a computed read of an unrecorded property", &origin);
        } else {
            if checks_other_names {
                let other = self.names_a_closed_key(at, position);
                self.stop_when(
                    at,
                    other,
                    "a computed read of a member without a stored field",
                );
            }
            self.terminate(Terminator::Jump {
                target: missing,
                args: Vec::new(),
            });
        }
        self.switch_to(missing);
        let absent = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        self.answer_with(join, absent);
        self.switch_to(join);
        Ok(self.push_block_param(join, HirType::Erased, origin))
    }

    fn open_key_object(&mut self, at: NodeId, object: ValueId, owner: TypeId) -> ValueId {
        let have = &self.values[object.0 as usize].ty;
        let want = HirType::Managed(ManagedType::Object(owner));
        if *have == want {
            return object;
        }
        let view = if *have == HirType::Erased {
            OpKind::unerase(object)
        } else {
            OpKind::Convert(object)
        };
        self.push(view, want, self.origin(at))
    }

    fn read_open_slot(
        &mut self,
        at: NodeId,
        shape: &Shape,
        object: ValueId,
        slot: &Slot<'_>,
        missing: super::BlockId,
        join: super::BlockId,
    ) {
        let origin = self.origin(at);
        let representation = &slot.field.ty;
        let mut erasure = shape.owners.iter().map(|&owner| {
            let property = interfaces::property(self.snapshot, owner, &slot.field.name);
            property.map_or((Absent::Impossible, Absent::Impossible), |property| {
                let absent = self.absence_of_type(property.ty, representation, false);
                let slots = if self.null_only_element(property.ty) {
                    Absent::Null
                } else {
                    Absent::Impossible
                };
                (absent, slots)
            })
        });
        let (absent, slots) = erasure
            .next()
            .unwrap_or((Absent::Impossible, Absent::Impossible));
        if slot.has == Has::Unsure
            || (*representation != HirType::Erased && !erasable(representation))
            || erasure.any(|other| other != (absent, slots))
        {
            let name = slot.field.name.public_name().unwrap_or_default();
            self.stop_by_name(
                &format!("a computed read of the unrecorded field `{name}`"),
                &origin,
            );
            return;
        }
        if let Has::Bit(bit) = slot.has {
            let bit = self.push(
                OpKind::ConstInt(i128::from(bit)),
                super::PRESENCE_INDEX,
                origin.clone(),
            );
            let present = self.presence_bit(at, object, bit);
            let read = self.new_block();
            self.branch_empty(present, read, missing);
            self.switch_to(read);
        }
        let value = self.push(
            OpKind::FieldGet {
                object,
                field: slot.index,
            },
            representation.clone(),
            origin.clone(),
        );
        let value = if *representation == HirType::Erased {
            value
        } else {
            self.push(
                OpKind::Erase {
                    value,
                    absent,
                    slots,
                },
                HirType::Erased,
                origin,
            )
        };
        self.answer_with(join, value);
    }
}

impl Shape {
    fn other_names<'a>(&'a self, stored: &'a [&str]) -> impl Iterator<Item = &'a str> {
        self.keys
            .always
            .iter()
            .chain(&self.keys.unsure)
            .chain(&self.keys.recorded)
            .map(String::as_str)
            .filter(|name| !stored.contains(name))
    }
}
