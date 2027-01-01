//! Objects with text keys that differ from their layout carry an ordered
//! dictionary in an extended layout. Declared values stay in their slots.

use super::{Keys, Member, Reading};
use crate::hir::lower::{
    Absent, BinOp, ClassTest, Diagnostic, FuncBuilder, HirType, Layout, ManagedType, NodeId,
    OpKind, Origin, TypeId, ValueId, json_parse::STRING,
};
use crate::hir::{Field, json_record_type};
use nts_semantic_schema::PropertyKey;

pub(in crate::hir::lower) fn record_type() -> HirType {
    HirType::Managed(ManagedType::Table(
        Box::new(STRING),
        Box::new(HirType::Erased),
    ))
}

impl FuncBuilder<'_> {
    /// Match the object against its layout. The first difference takes the
    /// cold path, which replays the position walk with a dictionary. The
    /// prefix before the difference never allocated or decoded a key.
    pub(super) fn open_json_object(
        &mut self,
        context: Reading,
        (at, ty): (ValueId, TypeId),
        members: &[Member],
        listed: bool,
        origin: &Origin,
    ) -> (ValueId, Vec<ValueId>, ValueId) {
        let object_ty = HirType::Managed(ManagedType::Object(ty));
        let different = listed.then(|| self.new_block());
        let keys = different.map_or(Keys::Ignore, Keys::LayoutOrder);
        let (found, zero) = self.read_object_positions(context, at, members, keys, origin);
        let object = self.allocate(object_ty.clone(), origin);
        let Some(different) = different else {
            return (object, found, zero);
        };

        let done = self.new_block();
        let joined = self.push_block_param(done, object_ty, origin.clone());
        let positions = members
            .iter()
            .map(|_| self.push_block_param(done, HirType::NUMBER, origin.clone()))
            .collect();
        let mut args = vec![object];
        args.extend(found);
        self.read_jump(done, args);

        self.switch_to(different);
        let record = self.new_json_table(record_type(), origin);
        let (found, _) =
            self.read_object_positions(context, at, members, Keys::Record(record), origin);
        let object = self.object_with_json_record(ty, record, origin);
        let mut args = vec![object];
        args.extend(found);
        self.read_jump(done, args);

        self.switch_to(done);
        // Both object walks use the same zero sentinel.
        let zero = self.read_number(0.0, origin);
        (joined, positions, zero)
    }

    pub(in crate::hir::lower) fn object_with_json_record(
        &mut self,
        ty: TypeId,
        record: ValueId,
        origin: &Origin,
    ) -> ValueId {
        let base = self
            .layouts
            .iter()
            .find(|layout| layout.types.contains(&ty))
            .expect("reader has its layout")
            .clone();
        let (derived, field) = self.json_record_layout(ty, base);
        let object = self.allocate(HirType::Managed(ManagedType::Object(derived)), origin);
        self.field_set(object, field, record, origin);
        self.push(
            OpKind::Convert(object),
            HirType::Managed(ManagedType::Object(ty)),
            origin.clone(),
        )
    }

    fn json_record_layout(&mut self, ty: TypeId, base: crate::hir::Layout) -> (TypeId, u32) {
        let derived = json_record_type(ty);
        let field = u32::try_from(base.fields.len()).expect("field count");
        if !self
            .layouts
            .iter()
            .any(|layout| layout.types.contains(&derived))
        {
            let mut layout = base;
            layout.name = format!("{}#jsonKeys{}", layout.name, ty.0);
            layout.types = vec![derived];
            layout.base = Some(ty);
            layout.fields.push(Field {
                name: PropertyKey::Private("#@jsonKeys".to_owned()),
                ty: record_type(),
                written: None,
                declared_by: Some(derived),
                readonly: false,
            });
            self.layouts.push(layout);
        }
        (derived, field)
    }
}

impl FuncBuilder<'_> {
    pub(in crate::hir::lower) fn json_record_owners(&self, face: TypeId) -> Vec<TypeId> {
        let snapshot = self.snapshot;
        let observers = self
            .json_observers
            .get_or_init(|| super::observers::observers(snapshot, &FuncBuilder::probe(snapshot)));
        observers
            .parsed
            .iter()
            .copied()
            .filter(|&ty| {
                super::may_be_held_as(snapshot, face, &[ty]) && observers.lists(snapshot, ty)
            })
            .collect()
    }

    /// Allocate the extended layout only for a spread whose source has a record.
    pub(in crate::hir::lower) fn allocate_json_copy(
        &mut self,
        owner: TypeId,
        record: ValueId,
        origin: &Origin,
    ) -> ValueId {
        let missing = self.read_is_null(record, origin);
        let (ordinary, extended, done) = (self.new_block(), self.new_block(), self.new_block());
        let ty = HirType::Managed(ManagedType::Object(owner));
        let answer = self.push_block_param(done, ty.clone(), origin.clone());
        self.read_branch(missing, ordinary, extended);
        self.switch_to(ordinary);
        let object = self.allocate(ty, origin);
        self.read_jump(done, vec![object]);
        self.switch_to(extended);
        let record = self.runtime_call("nts_map_copy", vec![record], record_type(), origin.clone());
        let object = self.object_with_json_record(owner, record, origin);
        self.read_jump(done, vec![object]);
        self.switch_to(done);
        answer
    }

    pub(in crate::hir::lower) fn json_record(
        &mut self,
        site: NodeId,
        object: ValueId,
        origin: &Origin,
    ) -> Option<ValueId> {
        let cases = self.json_record_cases(site, object, site);
        if cases.is_empty() {
            return None;
        }
        let answer = self
            .over_json_records(
                object,
                cases,
                &record_type(),
                origin,
                |_, record, _, _, _| Ok(record),
                |lower| Ok(lower.push(OpKind::ConstNull, record_type(), origin.clone())),
            )
            .expect("reading a record is infallible");
        Some(answer)
    }

    /// The concrete layouts that can supply an ordered record to this use.
    pub(in crate::hir::lower) fn json_record_cases(
        &mut self,
        site: NodeId,
        object: ValueId,
        operand: NodeId,
    ) -> Vec<(TypeId, Layout)> {
        let face = match self.values[object.0 as usize].ty {
            HirType::Managed(ManagedType::Object(face)) => Some(face),
            HirType::Erased => self.snapshot.node_types.get(&operand).copied(),
            _ => None,
        };
        let Some(face) = face else { return Vec::new() };
        let allocation = self.known_allocation(object);
        let owners = match allocation {
            Some(made) if crate::hir::is_json_record(made) => {
                vec![TypeId(made.0 - crate::hir::SYNTHETIC_JSON_RECORDS)]
            }
            Some(_) => return Vec::new(),
            None => self.json_record_owners(face),
        };
        owners
            .into_iter()
            .filter_map(|ty| self.layout_of(site, ty).ok().map(|layout| (ty, layout)))
            .collect()
    }

    /// Read an object's recorded keys where its concrete layout carries them,
    /// or use the observer's ordinary layout path. The observer sees the same
    /// concrete layout for the record and for its live declared values.
    pub(in crate::hir::lower) fn over_json_records(
        &mut self,
        object: ValueId,
        cases: Vec<(TypeId, Layout)>,
        ty: &HirType,
        origin: &Origin,
        mut read: impl FnMut(
            &mut Self,
            ValueId,
            ValueId,
            TypeId,
            &Layout,
        ) -> Result<ValueId, Diagnostic>,
        fallback: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        if let (Some(made), [(owner, base)]) = (self.known_allocation(object), cases.as_slice())
            && made == json_record_type(*owner)
        {
            let extended = self.push(
                OpKind::Convert(object),
                HirType::Managed(ManagedType::Object(made)),
                origin.clone(),
            );
            let record = self.json_record_load(extended, base, origin);
            return read(self, record, object, *owner, base);
        }
        if cases.is_empty() {
            return fallback(self);
        }
        let erased = if self.values[object.0 as usize].ty == HirType::Erased {
            object
        } else {
            self.erased(object, Absent::Impossible, origin)
        };
        let done = self.new_block();
        let answer = self.push_block_param(done, ty.clone(), origin.clone());
        for (owner, base) in cases {
            let (ty, _) = self.json_record_layout(owner, base.clone());
            let extended = self.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes: vec![ty],
                    test: ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (own, next) = (self.new_block(), self.new_block());
            self.read_branch(extended, own, next);
            self.switch_to(own);
            let held = self.push(
                OpKind::unerase(erased),
                HirType::Managed(ManagedType::Object(ty)),
                origin.clone(),
            );
            let record = self.json_record_load(held, &base, origin);
            let concrete = self.push(
                OpKind::Convert(held),
                HirType::Managed(ManagedType::Object(owner)),
                origin.clone(),
            );
            let value = read(self, record, concrete, owner, &base)?;
            self.read_jump(done, vec![value]);
            self.switch_to(next);
        }
        let ordinary = fallback(self)?;
        self.read_jump(done, vec![ordinary]);
        self.switch_to(done);
        Ok(answer)
    }

    fn json_record_load(&mut self, object: ValueId, base: &Layout, origin: &Origin) -> ValueId {
        let field = u32::try_from(base.fields.len()).expect("field count");
        self.push(
            OpKind::FieldGet { object, field },
            record_type(),
            origin.clone(),
        )
    }

    pub(in crate::hir::lower) fn new_json_record(&mut self, origin: &Origin) -> ValueId {
        self.new_json_table(record_type(), origin)
    }

    pub(in crate::hir::lower) fn json_record_set(
        &mut self,
        record: ValueId,
        key: ValueId,
        value: ValueId,
        origin: &Origin,
    ) {
        self.keyed_call(
            "nts_map_set",
            &record_type(),
            vec![record, key, value],
            HirType::Void,
            origin.clone(),
        );
    }

    pub(in crate::hir::lower) fn json_record_has(
        &mut self,
        record: ValueId,
        key: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.keyed_call(
            "nts_map_has",
            &record_type(),
            vec![record, key],
            HirType::Bool,
            origin.clone(),
        )
    }

    pub(in crate::hir::lower) fn json_record_get(
        &mut self,
        record: ValueId,
        key: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.keyed_call(
            "nts_map_get",
            &record_type(),
            vec![record, key],
            HirType::Erased,
            origin.clone(),
        )
    }

    /// Erase a declared property value using its declaration's meaning of a
    /// null pointer. Tagged slots keep both absences in their payloads.
    pub(in crate::hir::lower) fn erase_json_property(
        &mut self,
        (owner, key): (TypeId, &PropertyKey),
        value: ValueId,
        origin: &Origin,
    ) -> ValueId {
        let absent = self
            .declared_type_of(owner, key)
            .map_or(Absent::Impossible, |ty| self.parts_of(ty).absent());
        if self.values[value.0 as usize].ty == HirType::Erased {
            value
        } else {
            self.erased(value, absent, origin)
        }
    }

    pub(in crate::hir::lower) fn update_json_property(
        &mut self,
        site: NodeId,
        object: ValueId,
        name: &str,
        delete: bool,
        origin: &Origin,
    ) {
        let cases = self.json_record_cases(site, object, site);
        if cases.is_empty() {
            return;
        }
        self.over_json_records(
            object,
            cases,
            &HirType::Bool,
            origin,
            |this, record, _, _, _| {
                let key = this.push(OpKind::ConstString(name.into()), STRING, origin.clone());
                let key = this.erased(key, Absent::Impossible, origin);
                if delete {
                    this.keyed_call(
                        "nts_map_delete",
                        &record_type(),
                        vec![record, key],
                        HirType::Bool,
                        origin.clone(),
                    );
                } else {
                    let marker = this.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
                    this.json_record_set(record, key, marker, origin);
                }
                Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
            },
            |this| Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone())),
        )
        .expect("recording a property write is infallible");
    }

    /// The record's own string keys in JavaScript enumeration order.
    pub(in crate::hir::lower) fn json_record_keys(
        &mut self,
        record: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.runtime_call(
            "nts_map_keys_str",
            vec![record],
            HirType::Managed(ManagedType::Array(Box::new(STRING))),
            origin.clone(),
        )
    }

    /// The value at a recorded key. Declared members are read live from their
    /// ordinary slots. The dictionary owns only the undeclared values.
    pub(in crate::hir::lower) fn json_record_value(
        &mut self,
        (object, owner, layout): (ValueId, TypeId, &Layout),
        record: ValueId,
        key: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.over_json_record_key(
            (object, layout),
            (record, key),
            &HirType::Erased,
            origin,
            (
                |this: &mut Self, field: &Field, value| {
                    Ok(this.erase_json_property((owner, &field.name), value, origin))
                },
                |_: &mut Self, extra| Ok(extra),
            ),
        )
        .expect("reading a recorded property is infallible")
    }

    /// The descriptor's typed field or the ordered record's extra payload.
    pub(in crate::hir::lower) fn over_json_record_key(
        &mut self,
        (object, layout): (ValueId, &Layout),
        (record, key): (ValueId, ValueId),
        result: &HirType,
        origin: &Origin,
        (mut declared, extra): (
            impl FnMut(&mut Self, &Field, ValueId) -> Result<ValueId, Diagnostic>,
            impl FnOnce(&mut Self, ValueId) -> Result<ValueId, Diagnostic>,
        ),
    ) -> Result<ValueId, Diagnostic> {
        self.over_json_key_slots(
            layout,
            key,
            result,
            origin,
            (
                |this: &mut Self, field: &Field, index| {
                    let value = this.push(
                        OpKind::FieldGet {
                            object,
                            field: index,
                        },
                        field.ty.clone(),
                        origin.clone(),
                    );
                    declared(this, field, value)
                },
                |this: &mut Self| {
                    let key = this.erased(key, Absent::Impossible, origin);
                    let value = this.json_record_get(record, key, origin);
                    extra(this, value)
                },
            ),
        )
    }

    /// Resolve a text key against the declared slots before using the record.
    /// The caller decides whether that slot needs a read, a write or neither.
    pub(in crate::hir::lower) fn over_json_key_slots(
        &mut self,
        layout: &Layout,
        key: ValueId,
        result: &HirType,
        origin: &Origin,
        (mut declared, extra): (
            impl FnMut(&mut Self, &Field, u32) -> Result<ValueId, Diagnostic>,
            impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
        ),
    ) -> Result<ValueId, Diagnostic> {
        let done = self.new_block();
        let answer = self.push_block_param(done, result.clone(), origin.clone());
        let fields = layout
            .fields
            .iter()
            .enumerate()
            .filter_map(|(index, field)| field.name.public_name().map(|name| (index, field, name)));
        let position_ty = crate::hir::lower::keyed_fields::POSITION;
        let names =
            crate::hir::key_names::KeyNames::new(fields.clone().map(|(_, _, name)| name.into()));
        let position = self.push(
            OpKind::KeyIndex {
                key,
                names: std::sync::Arc::new(names),
            },
            position_ty.clone(),
            origin.clone(),
        );
        for (ordinal, (index, field, _)) in fields.enumerate() {
            let ordinal = self.push(
                OpKind::ConstInt(i128::try_from(ordinal).expect("key index")),
                position_ty.clone(),
                origin.clone(),
            );
            let matches = self.read_compare(BinOp::Eq, position, ordinal, origin);
            let (slot, other) = (self.new_block(), self.new_block());
            self.read_branch(matches, slot, other);
            self.switch_to(slot);
            let value = declared(self, field, u32::try_from(index).expect("field index"))?;
            if !self.is_terminated() {
                self.read_jump(done, vec![value]);
            }
            self.switch_to(other);
        }
        let value = extra(self)?;
        if !self.is_terminated() {
            self.read_jump(done, vec![value]);
        }
        self.switch_to(done);
        Ok(answer)
    }
}
