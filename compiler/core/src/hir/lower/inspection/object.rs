use super::{
    Absent, BinOp, Diagnostic, Enumerated, Frame, FuncBuilder, HirType, ManagedType, OpKind, Shape,
    TEXT, TypeId, ValueId, class_symbol, tags,
};
use crate::hir::ClassTest;

impl FuncBuilder<'_> {
    fn inspect_class_name(&self, owner: TypeId) -> Option<&str> {
        if let Some(&error) = self.hierarchy.provided_errors.get(&owner) {
            return crate::hir::builtin::ERRORS.get(error).copied();
        }
        let symbol = class_symbol(self.snapshot, owner)?;
        self.snapshot.symbols[symbol as usize].name.public_name()
    }

    /// Retain the constructor's identity when a class instance arrives at a
    /// base or structural type. Equal field layouts may have different names.
    pub(super) fn inspect_object_cases(&self, owners: &[TypeId]) -> Vec<TypeId> {
        let mut cases = owners.to_vec();
        for &owner in owners {
            if self.hierarchy.provided_errors.get(&owner) == Some(&0) {
                cases.extend(
                    self.provided_errors_under(owner)
                        .into_iter()
                        .filter(|&child| {
                            self.hierarchy.provided_errors.get(&child) != Some(&0)
                                && self.is_the_type_of_some_node(child)
                        }),
                );
            }
            cases.extend(
                self.held_as(owner)
                    .into_iter()
                    .chain(self.hierarchy.base.keys().copied().filter(|&child| {
                        child != owner
                            && self.hierarchy.descends(child, owner)
                            && self.is_the_type_of_some_node(child)
                    }))
                    .filter(|&child| self.inspect_class_name(child).is_some()),
            );
        }
        if cases
            .iter()
            .all(|&owner| self.inspect_class_name(owner).is_none())
        {
            return cases;
        }
        cases.sort_unstable();
        cases.dedup();
        cases.sort_by_cached_key(|&owner| {
            (
                self.inspect_class_name(owner).is_none(),
                self.hierarchy.provided_errors.get(&owner) == Some(&0),
                std::cmp::Reverse(self.hierarchy.ancestors(owner).count()),
            )
        });
        cases
    }

    pub(super) fn inspect_object_test(
        &mut self,
        site: super::NodeId,
        value: ValueId,
        owner: TypeId,
    ) -> ValueId {
        let test = if self.inspect_class_name(owner).is_some() {
            ClassTest::Class
        } else {
            ClassTest::Layout
        };
        self.push(
            OpKind::InstanceOf {
                value,
                classes: vec![owner],
                test,
            },
            HirType::Bool,
            self.origin(site),
        )
    }

    pub(super) fn inspect_object_value(
        &mut self,
        frame: Frame,
        value: ValueId,
        owner: TypeId,
    ) -> ValueId {
        let site = frame.site;
        let origin = self.origin(site);
        let held = HirType::Managed(ManagedType::Object(owner));
        let mut cases = self.inspect_object_cases(&[owner]);
        cases.retain(|&child| child != owner);
        if cases.is_empty() {
            return self.inspect_walk(
                frame,
                value,
                Shape {
                    held,
                    children: [None; 2],
                },
            );
        }
        let erased = self.erased(value, Absent::Impossible, &origin);
        if let Some(actual) = self.known_allocation(value) {
            if actual == owner {
                return self.inspect_walk(
                    frame,
                    value,
                    Shape {
                        held,
                        children: [None; 2],
                    },
                );
            }
            if cases.contains(&actual) {
                return self.inspect_exact_object(frame, erased, actual);
            }
        }
        let join = self.new_block();
        for actual in cases {
            let matches_class = self.inspect_object_test(site, erased, actual);
            let (matches, next) = (self.new_block(), self.new_block());
            self.inspect_branch(matches_class, matches, next);
            self.switch_to(matches);
            let text = self.inspect_exact_object(frame, erased, actual);
            self.inspect_jump(join, vec![text]);
            self.switch_to(next);
        }
        let text = self.inspect_walk(
            frame,
            value,
            Shape {
                held,
                children: [None; 2],
            },
        );
        self.inspect_jump(join, vec![text]);
        let text = self.push_block_param(join, TEXT, origin);
        self.switch_to(join);
        text
    }

    pub(super) fn inspect_exact_object(
        &mut self,
        frame: Frame,
        erased: ValueId,
        owner: TypeId,
    ) -> ValueId {
        let held = HirType::Managed(ManagedType::Object(owner));
        let object = self.push(
            OpKind::unerase(erased),
            held.clone(),
            self.origin(frame.site),
        );
        self.inspect_walk(
            frame,
            object,
            Shape {
                held,
                children: [None; 2],
            },
        )
    }

    pub(super) fn inspect_object(
        &mut self,
        frame: Frame,
        object: ValueId,
        owner: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let name = self.inspect_class_name(owner).map(str::to_owned);
        let mut own = if name.is_some() {
            self.keys_to_inspect(site, owner)?
        } else {
            self.fixed_own_keys(site, site, object, true)
                .ok_or_else(|| {
                    self.unsupported(
                        site,
                        "a console inspection without one proved own-key layout",
                    )
                })?
        };
        let symbols = self.inspect_symbols(site, own.owner, &own.layout)?;
        let origin = self.origin(site);
        let error = self.hierarchy.is_an_error(owner);
        if error {
            own.keys
                .retain(|key| key.name != "name" && key.name != "message");
        }
        let present = self.own_key_presence(object, &own.keys, &origin);
        let symbol_presence = self.inspect_symbol_presence(object, &symbols, &origin);
        let all_presence = [present.as_slice(), symbol_presence.as_slice()].concat();
        let count = self.count_present_keys(&all_presence, &origin);
        let zero = self.inspect_number(0.0, site);
        let empty = self.inspect_bin(site, BinOp::Eq, count, zero, HirType::Bool);
        let name = name.as_deref().map(|name| self.inspect_text(name, site));
        let header = if error {
            let name = name
                .ok_or_else(|| self.unsupported(site, "an inspection of an unnamed error class"))?;
            Some(self.inspect_error_header(frame, object, &own.layout, name)?)
        } else {
            None
        };
        if let Some(header) = header {
            let (done, fields) = (self.new_block(), self.new_block());
            self.inspect_branch(empty, done, fields);
            self.switch_to(done);
            self.terminate(super::Terminator::Return(Some(header)));
            self.switch_to(fields);
        }
        let format = name.map_or(super::Format::Object, |name| super::Format::Named {
            name,
            prefix: header.unwrap_or(name),
        });
        let identity = self.inspect_enter(frame, object, empty, format)?;
        let output = self.inspect_output(site);
        let children = self.inspect_deeper(frame);
        self.inspect_object_entries(children, object, output, &own, present)?;
        self.inspect_symbol_entries(children, object, output, &own, symbols, symbol_presence)?;
        if let Some(header) = header {
            return self.inspect_call(
                site,
                "inspectErrorLeave",
                vec![frame.state, identity, frame.depth, output, header],
            );
        }
        if let Some(name) = name {
            return self.inspect_call(
                site,
                "inspectNamedLeave",
                vec![frame.state, identity, frame.depth, output, name],
            );
        }
        self.inspect_call(
            site,
            "inspectObjectLeave",
            vec![frame.state, identity, frame.depth, output],
        )
    }
    fn inspect_object_entries(
        &mut self,
        children: Frame,
        object: ValueId,
        output: ValueId,
        keys: &super::super::own_keys::OwnKeys,
        present: Vec<Option<ValueId>>,
    ) -> Result<(), Diagnostic> {
        let site = children.site;
        for (key, present) in keys.keys.iter().zip(present) {
            let include = present.map(|test| {
                let (yes, join) = (self.new_block(), self.new_block());
                self.inspect_branch(test, yes, join);
                self.switch_to(yes);
                join
            });
            let value = match key.from {
                Enumerated::Slot(slot) => self.inspect_field(children, object, keys, key, slot)?,
                Enumerated::Getter => self.inspect_accessor_label(
                    children,
                    keys.owner,
                    &super::super::PropertyKey::Name(key.name.clone()),
                )?,
                Enumerated::Method => {
                    return Err(self.unsupported(site, "a method in a console inspection"));
                }
            };
            let name = self.inspect_text(&key.name, site);
            let text = self.inspect_call(site, "inspectProperty", vec![name, value])?;
            self.inspect_append(site, output, text);
            if let Some(join) = include {
                self.inspect_jump(join, vec![]);
                self.switch_to(join);
            }
        }
        Ok(())
    }

    fn inspect_field(
        &mut self,
        children: Frame,
        object: ValueId,
        keys: &super::super::own_keys::OwnKeys,
        key: &super::super::own_keys::OwnKey,
        slot: usize,
    ) -> Result<ValueId, Diagnostic> {
        let field = &keys.layout.fields[slot];
        let ty = field.ty.clone();
        let source = self.inspect_property_source(keys.owner, &field.name);
        let mut absent = source.map_or(Absent::Impossible, |ty_id| {
            self.absence_of_type(ty_id, &ty, false)
        });
        if absent == Absent::Impossible && key.bit.is_some() && tags::payload_is_a_reference(&ty) {
            absent = Absent::Undefined;
        }
        let value = self.push(
            OpKind::FieldGet {
                object,
                field: u32::try_from(slot).unwrap_or(u32::MAX),
            },
            ty,
            self.origin(children.site),
        );
        self.inspect_child(children, value, source, absent)
    }

    pub(super) fn inspect_accessor_label(
        &mut self,
        frame: Frame,
        owner: TypeId,
        key: &super::super::PropertyKey,
    ) -> Result<ValueId, Diagnostic> {
        use nts_semantic_schema::{Accessor, MemberKind};
        let property = super::super::interfaces::property(self.snapshot, owner, key);
        let label = match property.map(|property| property.kind) {
            Some(MemberKind::Accessor(Accessor::Get)) => "[Getter]",
            Some(MemberKind::Accessor(Accessor::Set)) => "[Setter]",
            Some(MemberKind::Accessor(Accessor::GetSet)) => "[Getter/Setter]",
            _ => {
                return Err(self.unsupported(
                    frame.site,
                    "an inspection without the accessor's descriptor",
                ));
            }
        };
        Ok(self.inspect_text(label, frame.site))
    }

    fn inspect_error_header(
        &mut self,
        frame: Frame,
        object: ValueId,
        layout: &super::super::Layout,
        class: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let mut read = |key| -> Result<ValueId, Diagnostic> {
            let field = layout
                .index_of(key)
                .ok_or_else(|| self.unsupported(site, "an error without a name or message slot"))?;
            Ok(self.push(OpKind::FieldGet { object, field }, TEXT, origin.clone()))
        };
        let name = read("name")?;
        let message = read("message")?;
        self.inspect_call(site, "inspectErrorHeader", vec![class, name, message])
    }
}
