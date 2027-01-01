//! An object literal that takes its keys from a typed JSON parse. Its writes
//! use an ordered builder when extra keys may meet writes from other members.

use super::{
    Absent, Declares, Diagnostic, FuncBuilder, HirType, Layout, ManagedType, NodeId, OpKind,
    Origin, PropertyKey, Terminator, TypeId, ValueId, syntax,
};
use crate::hir::lower::assertions::{self, PayloadUse};
use crate::hir::{BinOp, tags};

const STRING: HirType = HirType::Managed(ManagedType::String);

#[derive(Clone, Copy)]
struct Destination<'a> {
    object: ValueId,
    record: ValueId,
    owner: TypeId,
    layout: &'a Layout,
}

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
        let object = self.object_with_json_record(owner, record, origin);
        let into = Destination {
            object,
            record,
            owner,
            layout,
        };
        for member in members {
            if self.kind_of(member) == Some(syntax::SPREAD_ASSIGNMENT) {
                let source = self.children(member)[0];
                let value = self.lower_expression(source)?;
                self.json_spread_source((member, source), value, into, origin)?;
            } else {
                let name = self.property_name(member)?;
                let Some(field) = layout.index_of_key(&name) else {
                    return Err(self.unsupported(member, "a property the type does not declare"));
                };
                let want = &layout.fields[field as usize].ty;
                let (_, value) = self.property_parts(member, Some(want))?;
                let value = self.coerce(value, want, member)?;
                self.field_set(object, field, value, origin);
                let name = name
                    .public_name()
                    .expect("public property of a plain object");
                let key = self.json_spread_key(name, origin);
                self.json_mark_declared(record, key, origin);
            }
        }
        self.finish_json_spread(id, into, origin)?;
        Ok(Some(object))
    }

    fn json_spread_key(&mut self, name: &str, origin: &Origin) -> ValueId {
        let key = self.push(OpKind::ConstString(name.into()), STRING, origin.clone());
        self.erased(key, Absent::Impossible, origin)
    }

    fn json_mark_declared(&mut self, record: ValueId, key: ValueId, origin: &Origin) {
        let marker = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        self.json_record_set(record, key, marker, origin);
    }

    fn json_spread_source(
        &mut self,
        (id, expression): (NodeId, NodeId),
        object: ValueId,
        into: Destination<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let records = self.json_record_cases(id, object, expression);
        self.over_json_records(
            object,
            records,
            &HirType::Bool,
            origin,
            |this, record, object, owner, layout| {
                this.json_spread_ordered(id, (object, owner, layout), record, into, origin)?;
                Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
            },
            |this| {
                this.over_own_keys(
                    (id, expression),
                    object,
                    "an object spread",
                    &HirType::Bool,
                    |this, object, own| {
                        this.json_spread_ordinary(id, object, own, into, origin)?;
                        Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
                    },
                )
            },
        )?;
        Ok(())
    }

    fn json_spread_ordered(
        &mut self,
        id: NodeId,
        (object, owner, layout): (ValueId, TypeId, &Layout),
        record: ValueId,
        into: Destination<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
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
        self.over_json_record_key(
            (object, layout),
            (record, key),
            &HirType::Bool,
            origin,
            (
                |this: &mut Self, field: &crate::hir::Field, value| {
                    this.json_spread_member(id, (owner, &field.name, value), into, origin)?;
                    Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
                },
                |this: &mut Self, extra| {
                    let key = this.erased(key, Absent::Impossible, origin);
                    this.json_record_set(into.record, key, extra, origin);
                    Ok(this.push(OpKind::ConstBool(true), HirType::Bool, origin.clone()))
                },
            ),
        )?;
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
        Ok(())
    }

    fn json_spread_ordinary(
        &mut self,
        id: NodeId,
        object: ValueId,
        own: super::super::own_keys::OwnKeys,
        into: Destination<'_>,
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
            let property = PropertyKey::Name(key.name);
            self.json_spread_member(id, (own.owner, &property, value), into, origin)?;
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

    fn json_spread_member(
        &mut self,
        id: NodeId,
        (owner, property, value): (TypeId, &PropertyKey, ValueId),
        into: Destination<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let name = property
            .public_name()
            .expect("enumerable property of a plain object");
        let key = self.json_spread_key(name, origin);
        if let Some(field) = into.layout.index_of_key(property) {
            let target = &into.layout.fields[field as usize];
            let want = &target.ty;
            let value = if self.values[value.0 as usize].ty == HirType::Erased
                && *want != HirType::Erased
            {
                // A wider runtime layout can supply a value whose storage the
                // source type did not promise. Check it at the typed store.
                self.read_json_spread_extra(id, (into.owner, target), value, origin)?
            } else if self.declares(owner, property) == Declares::Optionally {
                self.copied_where_held(id, into.object, (property, want), value)?
            } else {
                self.coerce(value, want, id)?
            };
            self.field_set(into.object, field, value, origin);
            self.json_mark_declared(into.record, key, origin);
        } else {
            let value = self.erase_json_property((owner, property), value, origin);
            self.json_record_set(into.record, key, value, origin);
        }
        Ok(())
    }

    /// A source's untyped extra may name a slot the destination declares.
    /// Use the last write, after any subsequent source or initializer.
    fn finish_json_spread(
        &mut self,
        id: NodeId,
        into: Destination<'_>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        for (index, field) in into.layout.fields.iter().enumerate() {
            let name = field
                .name
                .public_name()
                .expect("public field of a plain object");
            let key = self.json_spread_key(name, origin);
            let value = self.json_record_get(into.record, key, origin);
            let tag = self.primitive_tag(id, value);
            let typed_or_missing = self.compare_tag(tag, BinOp::Eq, tags::UNDEFINED, origin);
            let (keep, adopt) = (self.new_block(), self.new_block());
            self.branch_empty(typed_or_missing, keep, adopt);
            self.switch_to(adopt);
            let value = self.read_json_spread_extra(id, (into.owner, field), value, origin)?;
            self.field_set(
                into.object,
                u32::try_from(index).expect("field index"),
                value,
                origin,
            );
            self.json_mark_declared(into.record, key, origin);
            self.terminate(Terminator::Jump {
                target: keep,
                args: Vec::new(),
            });
            self.switch_to(keep);
        }
        Ok(())
    }

    fn read_json_spread_extra(
        &mut self,
        id: NodeId,
        (owner, field): (TypeId, &crate::hir::Field),
        value: ValueId,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        if field.ty == HirType::Erased {
            return Ok(value);
        }
        let parts = self
            .declared_type_of(owner, &field.name)
            .map(|ty| self.parts_of(ty))
            .unwrap_or_default();
        let usage = PayloadUse::Field {
            null: parts.null,
            undefined: parts.undefined,
        };
        let want = match &field.ty {
            HirType::PossiblyUndefined(inner) => (**inner).clone(),
            want => want.clone(),
        };
        if let HirType::Managed(ManagedType::Object(ty)) = want {
            let matches = self.push(
                OpKind::InstanceOf {
                    value,
                    classes: vec![ty],
                    test: crate::hir::ClassTest::Layout,
                },
                HirType::Bool,
                origin.clone(),
            );
            let allowed = if parts.null {
                &[tags::NULL][..]
            } else {
                &[][..]
            };
            let wrong = assertions::disallowed(self, id, value, matches, allowed);
            assertions::decline_when(
                self,
                id,
                wrong,
                "a spread key without the destination object's layout",
            );
        } else if matches!(want, HirType::Managed(ref managed) if !matches!(
            managed, ManagedType::String | ManagedType::Symbol | ManagedType::BoxedBigInt
        )) {
            // A tagged extra supplies no proof of a collection's slot kind.
            // Keep the defined stop at this typed boundary rather than reading
            // an untyped array or dictionary through incompatible storage.
            self.stop_by_name(
                "an undeclared spread key entering a concrete collection slot",
                origin,
            );
            let dead = self.new_block();
            self.switch_to(dead);
            return Ok(self.push(
                crate::hir::zero_of(&field.ty),
                field.ty.clone(),
                origin.clone(),
            ));
        }
        let concrete = assertions::read_payload(self, id, value, want, usage)?;
        self.coerce(concrete, &field.ty, id)
    }
}
