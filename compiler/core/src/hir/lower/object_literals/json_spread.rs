//! An object literal that takes its keys from a typed JSON parse. Its writes
//! use an ordered builder when extra keys may meet writes from other members.

use super::{
    Absent, Declares, Diagnostic, FuncBuilder, HirType, Layout, ManagedType, NodeId, OpKind,
    Origin, Terminator, TypeId, ValueId, syntax,
};
use crate::hir::BinOp;

const STRING: HirType = HirType::Managed(ManagedType::String);

impl FuncBuilder<'_> {
    /// A plain object's staged members can be committed once the last spread
    /// or initializer has decided each key's value.
    pub(in crate::hir::lower) fn json_spread_members(
        &self,
        id: NodeId,
        layout: &Layout,
    ) -> Option<Vec<NodeId>> {
        if layout
            .fields
            .iter()
            .any(|field| field.name.public_name().is_none())
        {
            return None;
        }
        let mut dynamic = false;
        let members = self.children(id);
        for &member in &members {
            match self.kind_of(member) {
                Some(syntax::SPREAD_ASSIGNMENT) => {
                    let source = self.children(member).first().copied()?;
                    let HirType::Managed(ManagedType::Object(face)) = self.type_of(source)? else {
                        return None;
                    };
                    dynamic |= !self.json_record_owners(face).is_empty();
                }
                Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => {}
                _ => return None,
            }
        }
        dynamic.then_some(members)
    }

    pub(super) fn lower_json_spread_literal(
        &mut self,
        id: NodeId,
        owner: TypeId,
        layout: &Layout,
        origin: &Origin,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let Some(members) = self.json_spread_members(id, layout) else {
            return Ok(None);
        };
        let record = self.new_json_record(origin);
        for member in members {
            if self.kind_of(member) == Some(syntax::SPREAD_ASSIGNMENT) {
                let source = self.children(member)[0];
                let value = self.lower_expression(source)?;
                self.json_spread_source((member, source), value, record, origin)?;
            } else {
                let name = self.property_name(member)?;
                let Some(field) = layout.index_of_key(&name) else {
                    return Err(self.unsupported(member, "a property the type does not declare"));
                };
                let want = &layout.fields[field as usize].ty;
                let (_, value) = self.property_parts(member, Some(want))?;
                let value = self.coerce(value, want, member)?;
                let value = self.erase_json_property((owner, &name), value, origin);
                let name = name
                    .public_name()
                    .expect("public property of a plain object");
                let key = self.json_spread_key(name, origin);
                self.json_record_set(record, key, value, origin);
            }
        }
        let object = self.object_with_json_record(owner, record, origin);
        self.finish_json_spread(id, (object, owner, layout), record, origin)?;
        Ok(Some(object))
    }

    fn json_spread_key(&mut self, name: &str, origin: &Origin) -> ValueId {
        let key = self.push(OpKind::ConstString(name.into()), STRING, origin.clone());
        self.erased(key, Absent::Impossible, origin)
    }

    fn json_spread_source(
        &mut self,
        (id, expression): (NodeId, NodeId),
        object: ValueId,
        destination: ValueId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let records = self.json_record_cases(id, object, expression);
        self.over_json_records(
            object,
            records,
            &HirType::Bool,
            origin,
            |this, record, object, owner, layout| {
                this.json_spread_ordered((object, owner, layout), record, destination, origin);
                Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
            },
            |this| {
                this.over_own_keys(
                    (id, expression),
                    object,
                    "an object spread",
                    &HirType::Bool,
                    |this, object, own| {
                        this.json_spread_ordinary(id, object, own, destination, origin)?;
                        Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
                    },
                )
            },
        )?;
        Ok(())
    }

    fn json_spread_ordered(
        &mut self,
        object: (ValueId, TypeId, &Layout),
        record: ValueId,
        into: ValueId,
        origin: &Origin,
    ) {
        let names = self.json_record_keys(record, origin);
        let length = self.push(OpKind::Length(names), HirType::NUMBER, origin.clone());
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let head = self.new_block();
        let index = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let (body, done) = (self.new_block(), self.new_block());
        self.terminate(Terminator::Jump {
            target: head,
            args: vec![zero],
        });
        self.switch_to(head);
        let more = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: index,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond: more,
            then_target: body,
            then_args: Vec::new(),
            else_target: done,
            else_args: Vec::new(),
        });
        self.switch_to(body);
        let key = self.push(
            OpKind::ArrayGet {
                array: names,
                index,
                checked: false,
            },
            STRING,
            origin.clone(),
        );
        let value = self.json_record_value(object, record, key, origin);
        let erased = self.erased(key, Absent::Impossible, origin);
        self.json_record_set(into, erased, value, origin);
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let next = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: index,
                rhs: one,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: head,
            args: vec![next],
        });
        self.switch_to(done);
    }

    fn json_spread_ordinary(
        &mut self,
        id: NodeId,
        object: ValueId,
        own: super::super::own_keys::OwnKeys,
        into: ValueId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let present = self.own_key_presence(object, &own.keys, origin);
        for (key, present) in own.keys.into_iter().zip(present) {
            let next = present.map(|present| {
                let (copy, next) = (self.new_block(), self.new_block());
                self.terminate(Terminator::Branch {
                    cond: present,
                    then_target: copy,
                    then_args: Vec::new(),
                    else_target: next,
                    else_args: Vec::new(),
                });
                self.switch_to(copy);
                next
            });
            let value = self.own_value(
                id,
                object,
                (own.owner, &own.layout),
                (key.from, &key.name),
                ("an object spread", &HirType::Erased),
            )?;
            let property = super::PropertyKey::Name(key.name.clone());
            let value = self.erase_json_property((own.owner, &property), value, origin);
            let name = self.json_spread_key(&key.name, origin);
            self.json_record_set(into, name, value, origin);
            if let Some(next) = next {
                self.terminate(Terminator::Jump {
                    target: next,
                    args: Vec::new(),
                });
                self.switch_to(next);
            }
        }
        Ok(())
    }

    fn finish_json_spread(
        &mut self,
        id: NodeId,
        (object, owner, layout): (ValueId, TypeId, &Layout),
        record: ValueId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        for (index, field) in layout.fields.iter().enumerate() {
            let name = field
                .name
                .public_name()
                .expect("public field of a plain object");
            let key = self.json_spread_key(name, origin);
            let optional = self.declares(owner, &field.name) == Declares::Optionally;
            let next = self.new_block();
            if optional {
                let present = self.json_record_has(record, key, origin);
                let store = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: present,
                    then_target: store,
                    then_args: Vec::new(),
                    else_target: next,
                    else_args: Vec::new(),
                });
                self.switch_to(store);
            }
            let value = self.json_record_get(record, key, origin);
            let value = self.out_of_a_table(value, None, &field.ty, id)?;
            self.field_set(
                object,
                u32::try_from(index).expect("field index"),
                value,
                origin,
            );
            let marker = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
            self.json_record_set(record, key, marker, origin);
            self.terminate(Terminator::Jump {
                target: next,
                args: Vec::new(),
            });
            self.switch_to(next);
        }
        Ok(())
    }
}
