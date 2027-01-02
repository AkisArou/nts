use super::{
    Absent, Diagnostic, Format, Frame, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Shape,
    TypeId, ValueId, syntax,
};
use crate::hir::lower::{
    PropertyKey, declares_a_class, is_static_member, module_bindings::EvaluationDisposition,
    own_keys::is_array_index, reassigned_anywhere,
};
use nts_semantic_schema::DeclarationModifiers;

struct StaticField {
    name: String,
    global: u32,
    source: Option<TypeId>,
}

impl FuncBuilder<'_> {
    pub(super) fn inspect_constructor(
        &mut self,
        frame: Frame,
        value: ValueId,
        owner: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let class = self.inspected_class(frame.site, owner)?;
        if self.inspected_static_fields(frame.site, class)?.is_empty() {
            return self.inspect_constructor_label(frame.site, class, owner, value);
        }
        let held = HirType::Managed(ManagedType::Object(owner));
        let value = if self.values[value.0 as usize].ty == held {
            value
        } else {
            self.push(
                OpKind::Convert(value),
                held.clone(),
                self.origin(frame.site),
            )
        };
        Ok(self.inspect_walk(
            frame,
            value,
            Shape {
                held,
                children: [None; 2],
            },
        ))
    }

    fn inspected_class(&self, site: NodeId, owner: TypeId) -> Result<NodeId, Diagnostic> {
        self.class_tokens
            .iter()
            .find_map(|(&symbol, &index)| {
                (crate::hir::class_token(index) == owner).then_some(symbol)
            })
            .filter(|&symbol| self.an_implemented_class(symbol))
            .and_then(|symbol| {
                self.snapshot.symbols[symbol as usize]
                    .declarations
                    .iter()
                    .copied()
                    .find(|&node| self.kind_of(node).is_some_and(declares_a_class))
            })
            .ok_or_else(|| {
                self.unsupported(
                    site,
                    "console inspection of a constructor without its class description",
                )
            })
    }

    pub(super) fn inspect_constructor_fields(
        &mut self,
        frame: Frame,
        value: ValueId,
        owner: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let class = self.inspected_class(site, owner)?;
        let fields = self.inspected_static_fields(site, class)?;
        let label = self.inspect_constructor_label(site, class, owner, value)?;
        let name = self.inspect_text("Function", site);
        let empty = self.inspect_bool(false, site);
        let identity = self.inspect_enter(
            frame,
            value,
            empty,
            Format::Named {
                name,
                prefix: label,
            },
        )?;
        let children = self.inspect_deeper(frame);
        let output = self.inspect_output(site);
        for field in fields {
            let value = self.read_static_slot(site, field.global)?;
            let absent = field.source.map_or(Absent::Impossible, |source| {
                self.absence_of_type(source, &self.values[value.0 as usize].ty, false)
            });
            let rendered = self.inspect_child(children, value, field.source, absent)?;
            let key = self.inspect_text(&field.name, site);
            let property = self.inspect_call(site, "inspectProperty", vec![key, rendered])?;
            self.inspect_append(site, output, property);
        }
        let open = self.inspect_text("{", site);
        self.inspect_call(
            site,
            "inspectLabelledFinish",
            vec![frame.state, identity, frame.depth, output, label, open],
        )
    }

    fn inspect_constructor_label(
        &mut self,
        site: NodeId,
        class: NodeId,
        owner: TypeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let name = self
            .function_name(site, value, owner, "name")?
            .ok_or_else(|| {
                self.unsupported(site, "console inspection of a constructor without its name")
            })?;
        let Some(operand) = self.extends_operand(class) else {
            return self.inspect_call(site, "inspectConstructor", vec![name]);
        };
        if self.kind_of(self.through_assertions(operand)) == Some(syntax::NULL_KEYWORD) {
            return self.inspect_call(site, "inspectConstructor", vec![name]);
        }
        let base = self
            .static_class_reference(operand)
            .filter(|(base, reference)| {
                self.source_constructor_class(reference)
                    .is_some_and(|symbol| self.an_implemented_class(symbol))
                    && self
                        .name_node(*base)
                        .is_some_and(|name| !reassigned_anywhere(self, name))
                    && self.stable_inspection_class_name(*base)
            })
            .and_then(|(base, _)| self.declared_name(base))
            .ok_or_else(|| {
                self.unsupported(
                    site,
                    "console inspection of a class without its base constructor name",
                )
            })?;
        let base = self.inspect_text(&base, site);
        self.inspect_call(site, "inspectDerivedConstructor", vec![name, base])
    }

    fn stable_inspection_class_name(&self, class: NodeId) -> bool {
        self.class_decorator(class).is_none()
            && self.children(class).into_iter().all(|member| {
                self.kind_of(member) != Some(syntax::CLASS_STATIC_BLOCK)
                    && (!is_static_member(self.snapshot, member)
                        || matches!(
                            self.member_key(member),
                            Some(PropertyKey::Private(_))
                        )
                        || matches!(self.member_key(member), Some(PropertyKey::Name(name)) if name != "name"))
            })
    }

    fn inspected_static_fields(
        &self,
        site: NodeId,
        class: NodeId,
    ) -> Result<Vec<StaticField>, Diagnostic> {
        if !self.stable_inspection_class_name(class)
            || self.repeated_class(class)
            || self.snapshot.static_receivers.adds_inherited_field(class)
        {
            return Err(self.unsupported(
                site,
                "console inspection of a class without its static property description",
            ));
        }
        let mut fields = Vec::<StaticField>::new();
        for member in self.children(class) {
            if self.kind_of(member) != Some(syntax::PROPERTY_DECLARATION)
                || !is_static_member(self.snapshot, member)
                || self
                    .node(member)
                    .modifiers
                    .contains(DeclarationModifiers::DECLARE)
                || matches!(self.member_key(member), Some(PropertyKey::Private(_)))
            {
                continue;
            }
            let field = self.inspected_static_field(site, member)?;
            if let Some(prior) = fields.iter_mut().find(|prior| prior.name == field.name) {
                *prior = field;
            } else {
                fields.push(field);
            }
        }
        fields.sort_by_cached_key(|field| {
            if is_array_index(&field.name) {
                field.name.parse::<u32>().unwrap_or(u32::MAX)
            } else {
                u32::MAX
            }
        });
        Ok(fields)
    }

    fn inspected_static_field(
        &self,
        site: NodeId,
        member: NodeId,
    ) -> Result<StaticField, Diagnostic> {
        let unsupported = || {
            self.unsupported(
                site,
                "console inspection of a static class field without a known own slot",
            )
        };
        let Some(PropertyKey::Name(name)) = self.member_key(member) else {
            return Err(unsupported());
        };
        let key = self.name_node(member).ok_or_else(unsupported)?;
        let symbol = self.node(key).symbol.ok_or_else(unsupported)?;
        let global = self
            .module
            .variables
            .get(&symbol.0)
            .copied()
            .ok_or_else(unsupported)?;
        // A runtime initializer can print the constructor before all fields
        // have been defined. Its global alone cannot say if the key exists.
        if !matches!(
            self.module.initializers.get(&member),
            Some(EvaluationDisposition::Static)
        ) {
            return Err(unsupported());
        }
        let source = self.snapshot.node_types.get(&key).copied();
        Ok(StaticField {
            name,
            global,
            source,
        })
    }
}
