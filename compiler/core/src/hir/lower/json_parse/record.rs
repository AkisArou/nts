//! Objects with text keys that differ from their layout carry an ordered
//! dictionary in an extended layout. Declared values stay in their slots.

use super::{Keys, Member, Reading};
use crate::hir::lower::{
    FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin, TypeId, ValueId, json_parse::STRING,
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

    /// Read the ordered record only for objects that can come from an observed
    /// parse. A null record leaves the observer on its ordinary layout path.
    pub(in crate::hir::lower) fn json_record(
        &mut self,
        site: NodeId,
        object: ValueId,
        origin: &Origin,
    ) -> Option<ValueId> {
        use crate::hir::{Absent, ClassTest};

        let HirType::Managed(ManagedType::Object(face)) = self.values[object.0 as usize].ty else {
            return None;
        };
        if self.known_allocation(object).is_some() {
            return None;
        }
        let owners = self.json_record_owners(face);
        let mut layouts = Vec::new();
        for ty in owners {
            if let Ok(base) = self.layout_of(site, ty) {
                layouts.push(self.json_record_layout(ty, base));
            }
        }
        if layouts.is_empty() {
            return None;
        }
        let erased = self.erased(object, Absent::Impossible, origin);
        let done = self.new_block();
        let answer = self.push_block_param(done, record_type(), origin.clone());
        for (ty, field) in layouts {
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
            self.read_jump(done, vec![record]);
            self.switch_to(next);
        }
        let none = self.push(OpKind::ConstNull, record_type(), origin.clone());
        self.read_jump(done, vec![none]);
        self.switch_to(done);
        Some(answer)
    }
}
