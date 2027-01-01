//! Accesses to fixed-layout data properties by a string whose type lists no names.
//! The key is resolved against the layout of the actual receiver.

use nts_semantic_schema::LiteralValue;

use super::assertions::{self, PayloadUse, read_payload};
use super::key_answers::{Asked, Inquiry};
use super::layout_keys::{Has, Keys, Kind, Reach};
use super::own_key_calls::{Question, settled_objects};
use super::property_keys::{self, Action, OBJECT_PROTOTYPE_MEMBERS};
use super::{
    Absent, BinOp, ClassTest, Diagnostic, Field, FuncBuilder, HirType, Layout, ManagedType, NodeId,
    OpKind, Terminator, TypeId, TypeKind, ValueId, erasable, interfaces,
};
use crate::hir::key_names::KeyNames;
use crate::hir::tags;

const TEXT: HirType = HirType::Managed(ManagedType::String);

struct Shape {
    owners: Vec<TypeId>,
    keys: Keys,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FixedSlot {
    owners: Vec<TypeId>,
    index: u32,
}

struct Slot<'a> {
    index: u32,
    field: &'a Field,
    has: Has,
}

#[derive(Clone, Copy)]
enum JsonAccess {
    Read,
    Write(ValueId),
    Delete,
}

impl JsonAccess {
    fn result(self) -> HirType {
        match self {
            Self::Read => HirType::Erased,
            Self::Write(_) | Self::Delete => HirType::Bool,
        }
    }
}

impl FuncBuilder<'_> {
    /// The key is known, so each layout can supply its slot during lowering.
    pub(super) fn read_fixed_union_field(
        &mut self,
        at: NodeId,
        (receiver, object): (NodeId, ValueId),
        name: &str,
    ) -> Option<ValueId> {
        let reach = self.reach_of(receiver, object);
        if reach == Reach::Any {
            return None;
        }
        let key = super::PropertyKey::Name(name.to_owned());
        let shapes = self
            .open_key_shapes(at, object, &reach)
            .into_iter()
            .map(|shape| self.fixed_slot(at, shape, &key, name))
            .collect::<Option<Vec<_>>>()?;
        if shapes.is_empty() {
            return None;
        }
        let inquiry = Inquiry {
            question: Question::Member,
            asked: Asked::ReadFixed(shapes),
            reach,
        };
        Some(self.call_an_answer(at, &inquiry, object, []))
    }

    fn fixed_slot(
        &mut self,
        at: NodeId,
        shape: Kind<Shape>,
        key: &super::PropertyKey,
        name: &str,
    ) -> Option<Kind<FixedSlot>> {
        let Kind {
            classes,
            test,
            keys: shape,
        } = shape;
        if shape.keys.has(name) != Has::Constant(true) {
            return None;
        }
        let layout = self.layout_of(at, shape.owners[0]).ok()?;
        let index = layout.index_of_key(key)?;
        Some(Kind {
            classes,
            test,
            keys: FixedSlot {
                owners: shape.owners,
                index,
            },
        })
    }

    pub(super) fn read_fixed_field(
        &mut self,
        at: NodeId,
        object: ValueId,
        shapes: Vec<Kind<FixedSlot>>,
    ) -> Result<ValueId, Diagnostic> {
        self.over_kinds(
            at,
            object,
            HirType::Erased,
            shapes,
            |builder, shape| {
                let owner = shape.owners[0];
                let layout = builder.layout_of(at, owner)?;
                let object = builder.open_key_object(at, object, owner);
                let slot = Slot {
                    index: shape.index,
                    field: &layout.fields[shape.index as usize],
                    has: Has::Constant(true),
                };
                Ok(builder.read_open_slot(at, &shape.owners, object, &slot))
            },
            |builder| {
                builder.stop_by_name(
                    "a read of a mixed union field on an object with no known layout",
                    &builder.origin(at),
                );
                Ok(None)
            },
        )
    }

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

    pub(super) fn lower_open_key(
        &mut self,
        at: NodeId,
        object: ValueId,
        index: ValueId,
        stored: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let (receiver, key) = self
            .open_key_nodes(at)
            .ok_or_else(|| self.not_an_array(at))?;
        let text = self.open_key_text(key, index)?;
        let reach = self.reach_of(receiver, object);
        if self.known_allocation(object).is_some() {
            return self.access_open_key(at, object, text, &reach, stored);
        }
        let inquiry = Inquiry {
            question: Question::Member,
            asked: stored.map_or(Asked::Read, |value| {
                Asked::Write(self.values[value.0 as usize].ty.clone())
            }),
            reach,
        };
        Ok(self.call_an_answer(at, &inquiry, object, [text].into_iter().chain(stored)))
    }

    pub(super) fn access_open_key(
        &mut self,
        at: NodeId,
        object: ValueId,
        text: ValueId,
        reach: &Reach,
        stored: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let receiver = self
            .member_reference(at)
            .map_or(at, |member| member.receiver);
        let cases = self.json_record_cases(at, object, receiver);
        if cases.is_empty() {
            return self.access_layout_open_key(at, (object, text), reach, stored);
        }
        let access = stored.map_or(JsonAccess::Read, JsonAccess::Write);
        let origin = self.origin(at);
        self.over_json_records(
            object,
            cases,
            &access.result(),
            &origin,
            |this, record, concrete, owner, layout| {
                this.access_json_open_key(at, (concrete, owner, layout), (record, text), access)
            },
            |this| this.access_layout_open_key(at, (object, text), reach, stored),
        )
    }

    fn access_layout_open_key(
        &mut self,
        at: NodeId,
        (object, text): (ValueId, ValueId),
        reach: &Reach,
        stored: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let shapes = self.open_key_shapes(at, object, reach);
        let result = if stored.is_some() {
            HirType::Bool
        } else {
            HirType::Erased
        };
        self.over_kinds(
            at,
            object,
            result,
            shapes,
            |builder, shape| builder.open_key_in_shape(at, object, text, shape, stored),
            |builder| {
                builder.stop_by_name(
                    "a computed field access on an object with no known layout",
                    &builder.origin(at),
                );
                Ok(None)
            },
        )
    }

    fn open_key_text(&mut self, key: NodeId, index: ValueId) -> Result<ValueId, Diagnostic> {
        if self.values[index.0 as usize].ty == HirType::Erased {
            read_payload(self, key, index, TEXT, PayloadUse::ConcreteSlot)
        } else {
            self.as_string(key, index)
        }
    }

    pub(super) fn delete_open_json_key(
        &mut self,
        at: NodeId,
        object: ValueId,
        index: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let (receiver, key) = self
            .open_key_nodes(at)
            .ok_or_else(|| self.not_an_array(at))?;
        let text = self.open_key_text(key, index)?;
        let cases = self.json_record_cases(at, object, receiver);
        let origin = self.origin(at);
        self.over_json_records(
            object,
            cases,
            &HirType::Bool,
            &origin,
            |this, record, concrete, owner, layout| {
                this.access_json_open_key(
                    at,
                    (concrete, owner, layout),
                    (record, text),
                    JsonAccess::Delete,
                )
            },
            |this| {
                let inquiry = Inquiry {
                    question: Question::Own,
                    asked: Asked::Text,
                    reach: this.reach_of(receiver, object),
                };
                let own = this.answer_here(at, object, &inquiry, Some(text))?;
                this.stop_when(at, own, "deleting a computed property without a key record");
                Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
            },
        )
    }

    fn access_json_open_key(
        &mut self,
        at: NodeId,
        (object, owner, layout): (ValueId, TypeId, &Layout),
        (record, text): (ValueId, ValueId),
        access: JsonAccess,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        self.over_json_key_slots(
            layout,
            text,
            &access.result(),
            &origin,
            (
                |this: &mut Self, field: &Field, index| {
                    let slot = Slot {
                        index,
                        field,
                        has: Has::Constant(true),
                    };
                    this.access_json_open_field(at, (object, owner, slot), (record, text), access)
                },
                |this: &mut Self| this.access_json_extra(at, (record, text), access),
            ),
        )
    }

    fn access_json_open_field(
        &mut self,
        at: NodeId,
        (object, owner, slot): (ValueId, TypeId, Slot<'_>),
        (record, text): (ValueId, ValueId),
        access: JsonAccess,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let name = slot.field.name.public_name().expect("public key");
        if matches!(access, JsonAccess::Read) {
            if OBJECT_PROTOTYPE_MEMBERS.contains(&name) {
                let key = self.erased(text, Absent::Impossible, &origin);
                self.require_own_json_key(at, record, key);
            }
            return Ok(self.read_open_slot(at, &[owner], object, &slot));
        }

        let answer = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        let key = self.erased(text, Absent::Impossible, &origin);
        match access {
            JsonAccess::Write(value) => {
                if name == "__proto__" {
                    self.require_own_json_key(at, record, key);
                }
                let reason =
                    format!("a computed write of a value that does not fit field `{name}`");
                match self.open_store_value(at, &[owner], &slot, value, &reason) {
                    Ok(value) => {
                        self.field_set(object, slot.index, value, &origin);
                        let marker =
                            self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
                        self.json_record_set(record, key, marker, &origin);
                    }
                    Err(_) => self.stop_by_name(&reason, &origin),
                }
            }
            JsonAccess::Delete => match self.clear_stored_property(at, object, slot.index) {
                Ok(()) => return property_keys::apply(self, at, record, key, Action::Delete),
                Err(diagnostic) => self.stop_by_name(&diagnostic.message, &origin),
            },
            JsonAccess::Read => unreachable!(),
        }
        Ok(answer)
    }

    fn access_json_extra(
        &mut self,
        at: NodeId,
        (record, text): (ValueId, ValueId),
        access: JsonAccess,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let key = self.erased(text, Absent::Impossible, &origin);
        match access {
            JsonAccess::Read => {
                self.check_json_prototype_key(
                    at,
                    (record, text, key),
                    OBJECT_PROTOTYPE_MEMBERS.to_vec(),
                );
                Ok(self.json_record_get(record, key, &origin))
            }
            JsonAccess::Write(value) => {
                self.check_json_prototype_key(at, (record, text, key), vec!["__proto__"]);
                let answer = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
                if let Ok(value) = self.coerce(value, &HirType::Erased, at) {
                    self.json_record_set(record, key, value, &origin);
                } else {
                    self.stop_by_name(
                        "a computed write of a value the JSON key record cannot hold",
                        &origin,
                    );
                }
                Ok(answer)
            }
            JsonAccess::Delete => property_keys::apply(self, at, record, key, Action::Delete),
        }
    }

    fn check_json_prototype_key(
        &mut self,
        at: NodeId,
        (record, text, key): (ValueId, ValueId, ValueId),
        names: Vec<&str>,
    ) {
        let position = self.place_among(at, text, names);
        let inherited = self.names_a_closed_key(at, position);
        let (prototype, own) = (self.new_block(), self.new_block());
        self.branch_empty(inherited, prototype, own);
        self.switch_to(prototype);
        self.require_own_json_key(at, record, key);
        self.terminate(Terminator::Jump {
            target: own,
            args: Vec::new(),
        });
        self.switch_to(own);
    }

    fn require_own_json_key(&mut self, at: NodeId, record: ValueId, key: ValueId) {
        let origin = self.origin(at);
        let present = self.json_record_has(record, key, &origin);
        let (own, inherited) = (self.new_block(), self.new_block());
        self.branch_empty(present, own, inherited);
        self.switch_to(inherited);
        self.stop_by_name(
            "a computed access to an inherited property of a parsed object",
            &origin,
        );
        self.switch_to(own);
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
        stored: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let owner = shape.owners[0];
        let layout = self.layout_of(at, owner)?;
        let slots = shape.slots(&layout);
        let mut names: Vec<_> = slots
            .iter()
            .filter_map(|slot| slot.field.name.public_name())
            .collect();
        let others = shape.other_names(&names);
        let checks_other_names = !others.is_empty();
        names.extend(others);
        if slots.is_empty() && names.is_empty() {
            return Ok(self.missing_open_key(at, stored.is_some(), shape.keys.open));
        }
        let names = KeyNames::new(names.into_iter().map(Into::into));
        let fields = if stored.is_none() { slots.len() } else { 0 };
        let position = self.place_among_names(at, text, names.for_read(fields));
        let origin = self.origin(at);
        let join = self.new_block();
        let missing = self.new_block();
        let (found, outside) = (self.new_block(), self.new_block());
        let count = i128::try_from(slots.len()).unwrap_or(i128::MAX);
        let beyond = self.compare_position(at, BinOp::Ge, position, count);
        let nonnegative = self.names_a_closed_key(at, position);
        let in_slots = self.compare_position(at, BinOp::Lt, position, count);
        let valid = self.push(
            OpKind::Binary {
                op: BinOp::BitAnd,
                lhs: nonnegative,
                rhs: in_slots,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.branch_empty(valid, found, outside);
        self.switch_to(found);
        let object = self.open_key_object(at, object, owner);
        for (index, slot) in (0_i128..).zip(slots) {
            let next = (index + 1 < count).then(|| {
                let matches = self.compare_position(at, BinOp::Eq, position, index);
                let (selected, next) = (self.new_block(), self.new_block());
                self.branch_empty(matches, selected, next);
                self.switch_to(selected);
                next
            });
            if self.open_slot_exists(at, object, &slot, missing) {
                let answer = match stored {
                    Some(value) => self.write_open_slot(at, shape, object, &slot, value),
                    None => self.read_open_slot(at, &shape.owners, object, &slot),
                };
                self.answer_with(join, answer);
            }
            if let Some(next) = next {
                self.switch_to(next);
            }
        }
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(outside);
        if shape.keys.open || stored.is_some() {
            let answer = self.missing_open_key(at, stored.is_some(), shape.keys.open);
            self.answer_with(join, answer);
        } else {
            if checks_other_names {
                self.stop_when(
                    at,
                    beyond,
                    "a computed read of a member without a stored field",
                );
            }
            self.terminate(Terminator::Jump {
                target: missing,
                args: Vec::new(),
            });
        }
        self.switch_to(missing);
        let absent = self.missing_open_key(at, stored.is_some(), false);
        self.answer_with(join, absent);
        self.switch_to(join);
        let result = if stored.is_some() {
            HirType::Bool
        } else {
            HirType::Erased
        };
        Ok(self.push_block_param(join, result, origin))
    }

    fn missing_open_key(&mut self, at: NodeId, write: bool, open: bool) -> ValueId {
        let origin = self.origin(at);
        let (kind, ty) = if write {
            (OpKind::ConstBool(false), HirType::Bool)
        } else {
            (OpKind::ConstUndefined, HirType::Erased)
        };
        let answer = self.push(kind, ty, origin.clone());
        if write || open {
            self.stop_by_name("a computed key without a known stored field", &origin);
        }
        answer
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

    fn open_slot_exists(
        &mut self,
        at: NodeId,
        object: ValueId,
        slot: &Slot<'_>,
        missing: super::BlockId,
    ) -> bool {
        let origin = self.origin(at);
        if slot.has == Has::Unsure {
            let name = slot.field.name.public_name().unwrap_or_default();
            self.stop_by_name(
                &format!("a computed access of the unrecorded field `{name}`"),
                &origin,
            );
            return false;
        }
        if let Has::Bit(bit) = slot.has {
            let bit = self.push(
                OpKind::ConstInt(i128::from(bit)),
                super::PRESENCE_INDEX,
                origin,
            );
            let present = self.presence_bit(at, object, bit);
            let found = self.new_block();
            self.branch_empty(present, found, missing);
            self.switch_to(found);
        }
        true
    }

    fn read_open_slot(
        &mut self,
        at: NodeId,
        owners: &[TypeId],
        object: ValueId,
        slot: &Slot<'_>,
    ) -> ValueId {
        let origin = self.origin(at);
        let representation = &slot.field.ty;
        let mut erasure = owners.iter().map(|&owner| {
            let property = interfaces::property(self.snapshot, owner, &slot.field.name);
            property.map_or((Absent::Impossible, Absent::Impossible), |property| {
                let mut absent = self.absence_of_type(property.ty, representation, false);
                if absent == Absent::Impossible
                    && property.optional
                    && tags::payload_is_a_reference(representation)
                {
                    absent = Absent::Undefined;
                }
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
        if (*representation != HirType::Erased && !erasable(representation))
            || erasure.any(|other| other != (absent, slots))
        {
            let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
            let name = slot.field.name.public_name().unwrap_or_default();
            self.stop_by_name(
                &format!("a computed read of the unrecorded field `{name}`"),
                &origin,
            );
            return undefined;
        }
        let value = self.push(
            OpKind::FieldGet {
                object,
                field: slot.index,
            },
            representation.clone(),
            origin.clone(),
        );
        if *representation == HirType::Erased {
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
        }
    }

    fn write_open_slot(
        &mut self,
        at: NodeId,
        shape: &Shape,
        object: ValueId,
        slot: &Slot<'_>,
        value: ValueId,
    ) -> ValueId {
        let origin = self.origin(at);
        let name = slot.field.name.public_name().unwrap_or_default();
        let reason = format!("a computed write of a value that does not fit field `{name}`");
        let answer = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        match self.open_store_value(at, &shape.owners, slot, value, &reason) {
            Ok(value) => self.field_set(object, slot.index, value, &origin),
            Err(_) => self.stop_by_name(&reason, &origin),
        }
        answer
    }

    fn open_store_value(
        &mut self,
        at: NodeId,
        owners: &[TypeId],
        slot: &Slot<'_>,
        value: ValueId,
        reason: &str,
    ) -> Result<ValueId, Diagnostic> {
        let field = slot.field;
        if field.readonly || field.written.is_some() {
            return Err(self.unsupported(at, reason));
        }
        let mut types: Vec<_> = owners
            .iter()
            .filter_map(|&owner| interfaces::property(self.snapshot, owner, &field.name))
            .map(|field| field.ty)
            .collect();
        types.sort_unstable();
        types.dedup();
        if types.is_empty() {
            return Err(self.unsupported(at, reason));
        }
        let have = self.values[value.0 as usize].ty.clone();
        let tagged = self.coerce(value, &HirType::Erased, at)?;
        for ty in types {
            self.check_open_store_type(at, tagged, &have, ty, reason);
        }
        if have == HirType::Erased && field.ty != HirType::Erased {
            if field.ty != TEXT
                && !matches!(
                    field.ty,
                    HirType::Bool | HirType::Float { .. } | HirType::Int { .. }
                )
            {
                return Err(self.unsupported(at, reason));
            }
            return self.read_narrowed_representation(at, value, field.ty.clone());
        }
        self.coerce(value, &field.ty, at)
    }

    fn check_open_store_type(
        &mut self,
        at: NodeId,
        value: ValueId,
        have: &HirType,
        ty: TypeId,
        reason: &str,
    ) {
        let parts = self.parts_of(ty);
        let mut accepted = Vec::new();
        let origin = self.origin(at);
        let mut matches = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        for member in parts.present {
            let Some(record) = self.snapshot.types.get(member.0 as usize) else {
                continue;
            };
            let tag = match &record.kind {
                TypeKind::Any | TypeKind::Unknown => return,
                TypeKind::String => tags::STRING,
                TypeKind::Number => tags::NUMBER,
                TypeKind::Boolean => tags::BOOLEAN,
                TypeKind::BigInt => tags::BIGINT,
                TypeKind::Literal(literal) => {
                    if let Some(literal) = self.open_store_literal(at, literal.clone()) {
                        let equal = self.push(
                            OpKind::Binary {
                                op: BinOp::Eq,
                                lhs: value,
                                rhs: literal,
                            },
                            HirType::Bool,
                            origin.clone(),
                        );
                        matches = self.push(
                            OpKind::Binary {
                                op: BinOp::BitOr,
                                lhs: matches,
                                rhs: equal,
                            },
                            HirType::Bool,
                            origin.clone(),
                        );
                    }
                    continue;
                }
                _ if have.is_managed() && self.represent(member).as_ref() == Some(have) => return,
                _ => continue,
            };
            accepted.push(tag);
        }
        if parts.null {
            accepted.push(tags::NULL);
        }
        if parts.undefined {
            accepted.push(tags::UNDEFINED);
        }
        let wrong = assertions::disallowed(self, at, value, matches, &accepted);
        self.stop_when(at, wrong, reason);
    }

    fn open_store_literal(&mut self, at: NodeId, literal: LiteralValue) -> Option<ValueId> {
        let (op, ty) = match literal {
            LiteralValue::Boolean(value) => (OpKind::ConstBool(value), HirType::Bool),
            LiteralValue::Number(value) => (OpKind::ConstFloat(value), HirType::NUMBER),
            LiteralValue::String(value) => (OpKind::ConstString(value), TEXT),
            LiteralValue::BigInt(_) => return None,
        };
        let origin = self.origin(at);
        let value = self.push(op, ty, origin.clone());
        Some(self.erased(value, Absent::Impossible, &origin))
    }
}

impl Shape {
    fn slots<'a>(&self, layout: &'a Layout) -> Vec<Slot<'a>> {
        layout
            .fields
            .iter()
            .enumerate()
            .filter_map(|(index, field)| {
                let name = field.name.public_name()?;
                let index = u32::try_from(index).ok()?;
                let has = self.keys.has(name);
                (has != Has::Constant(false) && layout.index_of_key(&field.name) == Some(index))
                    .then_some(Slot { index, field, has })
            })
            .collect()
    }

    fn other_names<'a>(&'a self, stored: &[&str]) -> Vec<&'a str> {
        self.keys
            .always
            .iter()
            .chain(&self.keys.unsure)
            .chain(&self.keys.recorded)
            .map(String::as_str)
            .filter(|name| !stored.contains(name))
            .collect()
    }
}
