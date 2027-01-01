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
        // The record is immutable. Its markers read the receiving object's
        // slots, and its extra values are copied by reference as spread does.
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
        if self.known_allocation(object).is_some() {
            return Vec::new();
        }
        self.json_record_owners(face)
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
            let (ty, field) = self.json_record_layout(owner, base.clone());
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
            let record = self.push(
                OpKind::FieldGet {
                    object: held,
                    field,
                },
                record_type(),
                origin.clone(),
            );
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
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, origin.clone());
        for (index, field) in layout.fields.iter().enumerate() {
            let Some(name) = field.name.public_name() else {
                continue;
            };
            let name = self.push(OpKind::ConstString(name.into()), STRING, origin.clone());
            let matches = self.read_compare(BinOp::Eq, key, name, origin);
            let (declared, other) = (self.new_block(), self.new_block());
            self.read_branch(matches, declared, other);
            self.switch_to(declared);
            let value = self.push(
                OpKind::FieldGet {
                    object,
                    field: u32::try_from(index).expect("field index"),
                },
                field.ty.clone(),
                origin.clone(),
            );
            let absent = self
                .declared_type_of(owner, &field.name)
                .map_or(Absent::Impossible, |ty| self.parts_of(ty).absent());
            let value = if field.ty == HirType::Erased {
                value
            } else {
                self.erased(value, absent, origin)
            };
            self.read_jump(done, vec![value]);
            self.switch_to(other);
        }
        let key = self.erased(key, Absent::Impossible, origin);
        let value = self.keyed_call(
            "nts_map_get",
            &record_type(),
            vec![record, key],
            HirType::Erased,
            origin.clone(),
        );
        self.read_jump(done, vec![value]);
        self.switch_to(done);
        answer
    }
}
