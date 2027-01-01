//! Fuse a direct consumer of a bounded list of own enumerable properties.

use super::{
    Diagnostic, Enumerated, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin, Terminator,
    ValueId,
    array_own_keys::Column,
    iterable_walks::{Head, Over},
    own_keys::{OwnKey, OwnKeys},
    syntax,
};

pub(super) enum WalkSource {
    Ordinary,
    Array(ValueId),
    Lowered,
}

#[derive(Clone, Copy)]
struct Enumeration {
    site: NodeId,
    argument: NodeId,
    column: Column,
}

/// Whether one key was present, and what the body receives for it.
type OwnKeyStep = (Option<ValueId>, Vec<ValueId>);

impl Enumeration {
    fn has_values(self) -> bool {
        self.column != Column::Keys
    }

    fn width(self) -> usize {
        if self.column == Column::Entries { 2 } else { 1 }
    }

    fn name(self) -> &'static str {
        match self.column {
            Column::Keys => "`Object.keys`",
            Column::Entries => "`Object.entries`",
            Column::Values => "`Object.values`",
        }
    }
}

impl FuncBuilder<'_> {
    pub(super) fn lower_own_key_walk(
        &mut self,
        id: NodeId,
        [initializer, sequence, body]: [NodeId; 3],
        over: Over,
        head: &Head,
    ) -> Result<WalkSource, Diagnostic> {
        let Some(iteration) = self.own_key_iteration(id, sequence, over) else {
            return Ok(WalkSource::Ordinary);
        };
        if !self.fixed_walk_head(initializer, head, iteration.width())
            || !self.fixed_walk_body(body)
            || self.probing_cut_writes()
        {
            return Ok(WalkSource::Ordinary);
        }
        let symbols = self.in_order_symbols(head)?;
        let carried = self.carried_by_walk(id, body, head, &symbols, None);
        let object = self.own_key_operand(iteration, over)?;
        let fixed = self.fixed_own_keys(
            iteration.site,
            iteration.argument,
            object,
            iteration.has_values(),
        );
        let types = self.enumerated_value_types(iteration)?;
        if let Some(own) = fixed.filter(|own| self.walkable_keys(own, iteration, types.as_ref()))
            && (!iteration.has_values() || types.is_some())
        {
            let steps = self.snapshot_own_steps(iteration, object, &own, types.as_ref())?;
            self.lower_fixed_walk(id, &carried, steps, |this, values| {
                this.bind_head(id, head, &symbols, values)?;
                this.lower_statement(body)
            })?;
            return Ok(WalkSource::Lowered);
        }
        let array = match iteration.column {
            Column::Keys => self.object_keys_value(iteration.site, iteration.argument, object)?,
            column => self.object_columns_value(
                iteration.site,
                iteration.argument,
                object,
                column == Column::Entries,
            )?,
        };
        Ok(WalkSource::Array(array))
    }

    pub(super) fn lower_own_key_length(
        &mut self,
        sequence: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if self.probing_cut_writes() {
            return None;
        }
        let iteration = self.own_key_iteration(sequence, sequence, Over::Elements)?;
        if iteration.column != Column::Keys {
            return None;
        }
        Some((|| {
            let object = self.own_key_operand(iteration, Over::Elements)?;
            let id = iteration.site;
            let argument = iteration.argument;
            let origin = self.origin(id);
            if !matches!(
                self.values[object.0 as usize].ty,
                HirType::Managed(ManagedType::Object(_))
            ) {
                let array = self.object_keys_value(id, argument, object)?;
                return Ok(self.push(OpKind::Length(array), HirType::NUMBER, origin));
            }
            let records = self.json_record_cases(id, object, argument);
            self.over_json_records(
                object,
                records,
                &HirType::NUMBER,
                &origin,
                |lower, record, _, _, _| {
                    let keys = lower.json_record_keys(record, &origin);
                    Ok(lower.push(OpKind::Length(keys), HirType::NUMBER, origin.clone()))
                },
                |lower| {
                    lower.over_own_keys(
                        (id, argument),
                        object,
                        iteration.name(),
                        &HirType::NUMBER,
                        |lower, object, own| {
                            let present = lower.own_key_presence(object, &own.keys, &origin);
                            Ok(lower.count_present_keys(&present, &origin))
                        },
                    )
                },
            )
        })())
    }

    fn own_key_operand(
        &mut self,
        iteration: Enumeration,
        over: Over,
    ) -> Result<ValueId, Diagnostic> {
        if over == Over::Elements
            && let Some(call) = self.call_site(iteration.site)
        {
            self.check_value_identity(call.callee)?;
            self.check_class_binding(call.callee)?;
        }
        self.lower_expression(iteration.argument)
    }

    fn own_key_iteration(&self, id: NodeId, sequence: NodeId, over: Over) -> Option<Enumeration> {
        let site = self.through_parentheses(sequence);
        let iteration = if over == Over::Keys {
            Enumeration {
                site: id,
                argument: sequence,
                column: Column::Keys,
            }
        } else {
            self.own_key_call(site)?
        };
        if self.known_realm_object(iteration.argument).is_some()
            || !matches!(
                self.type_of(iteration.argument),
                Some(HirType::Managed(ManagedType::Object(_)))
            )
        {
            return None;
        }
        Some(iteration)
    }

    fn own_key_call(&self, site: NodeId) -> Option<Enumeration> {
        if self.kind_of(site) != Some(syntax::CALL_EXPRESSION)
            || self.snapshot.source_builtin_calls.contains_key(&site)
            || self.snapshot.rebound_static_calls.contains(&site)
        {
            return None;
        }
        let call = self.call_site(site)?;
        let member = self.member_reference(call.callee)?;
        if call.optional || member.optional || member.indexed {
            return None;
        }
        let (global, name) = self.builtin_global_member(call.callee)?;
        if global.name != "Object"
            || global.library != nts_semantic_schema::Library::Es
            || !global.bindings.is_empty()
        {
            return None;
        }
        let column = match name.as_str() {
            "keys" => Column::Keys,
            "entries" => Column::Entries,
            "values" => Column::Values,
            _ => return None,
        };
        let [argument] = call.arguments(self).try_into().ok()?;
        if self.kind_of(argument) == Some(syntax::SPREAD_ELEMENT) {
            return None;
        }
        Some(Enumeration {
            site,
            argument,
            column,
        })
    }

    fn fixed_walk_head(&self, initializer: NodeId, head: &Head, width: usize) -> bool {
        let Head::InOrder(names) = head else {
            return false;
        };
        if names.len() != width {
            return false;
        }
        self.children(initializer).into_iter().any(|declaration| {
            self.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION)
                && self.declaration_kind(declaration) == nts_semantic_schema::VariableKind::Const
                && self.children(declaration).into_iter().any(|name| {
                    self.kind_of(name)
                        == Some(if width == 1 {
                            syntax::IDENTIFIER
                        } else {
                            syntax::ARRAY_BINDING_PATTERN
                        })
                })
        })
    }

    /// Keep code growth bounded and leave bodies with independent entries or
    /// suspension points to the ordinary loop. A write through a property
    /// keeps the original snapshot array.
    fn fixed_walk_body(&self, body: NodeId) -> bool {
        let mut pending = vec![body];
        for _ in 0..96 {
            let Some(node) = pending.pop() else {
                return !self.hoists_out_of(body);
            };
            if matches!(
                self.kind_of(node),
                Some(
                    syntax::DELETE_EXPRESSION
                        | syntax::FOR_OF_STATEMENT
                        | syntax::FOR_IN_STATEMENT
                        | syntax::FOR_STATEMENT
                        | syntax::WHILE_STATEMENT
                        | syntax::DO_STATEMENT
                        | syntax::AWAIT_EXPRESSION
                        | syntax::YIELD_EXPRESSION
                        | syntax::FUNCTION_EXPRESSION
                        | syntax::ARROW_FUNCTION
                        | syntax::CLASS_EXPRESSION
                        | syntax::CLASS_DECLARATION
                )
            ) || self.written_target(node).is_some_and(|target| {
                self.kind_of(self.through_parentheses(target)) != Some(syntax::IDENTIFIER)
            }) {
                return false;
            }
            pending.extend(self.children(node));
        }
        false
    }

    fn walkable_keys(
        &self,
        own: &OwnKeys,
        iteration: Enumeration,
        types: Option<&(HirType, HirType)>,
    ) -> bool {
        own.keys.len() <= 8
            && !self.added_keys.unknown
            && own.keys.iter().all(|key| {
                !self.added_keys.deleted.contains(&key.name)
                    && (key.bit.is_none() || !self.added_keys.assigned.contains(&key.name))
                    && (!iteration.has_values()
                        || matches!(key.from, Enumerated::Slot(_))
                            && (key.bit.is_none()
                                || types.is_some_and(|(element, _)| self.holds_undefined(element))))
            })
    }

    /// The original array's element and the slot holding the property's
    /// value. Keep the same tag and absence conventions when the loop binds
    /// a value whose type spans several field types.
    fn enumerated_value_types(
        &mut self,
        iteration: Enumeration,
    ) -> Result<Option<(HirType, HirType)>, Diagnostic> {
        if !iteration.has_values() {
            return Ok(None);
        }
        let Some(HirType::Managed(ManagedType::Array(element))) = self.type_of(iteration.site)
        else {
            return Ok(None);
        };
        let slot = if iteration.column == Column::Values {
            (*element).clone()
        } else {
            match &*element {
                HirType::Managed(ManagedType::Array(slot)) => (**slot).clone(),
                HirType::Managed(ManagedType::Object(owner)) => {
                    let layout = self.layout_of(iteration.site, *owner)?;
                    let Some(field) = layout.fields.get(1) else {
                        return Ok(None);
                    };
                    field.ty.clone()
                }
                _ => return Ok(None),
            }
        };
        Ok(Some((*element, slot)))
    }

    /// These are data slots, so the property reads themselves run no user
    /// code. Take them all before entering the body, which can still change
    /// values through an alias or throw before the next iteration.
    fn snapshot_own_steps(
        &mut self,
        iteration: Enumeration,
        object: ValueId,
        own: &OwnKeys,
        types: Option<&(HirType, HirType)>,
    ) -> Result<Vec<OwnKeyStep>, Diagnostic> {
        let origin = self.origin(iteration.site);
        own.keys
            .iter()
            .map(|key| {
                let present = key.bit.map(|bit| self.has_bit(object, bit, &origin));
                let mut values = Vec::with_capacity(iteration.width());
                if iteration.column != Column::Values {
                    values.push(self.push(
                        OpKind::ConstString(key.name.clone().into()),
                        HirType::Managed(ManagedType::String),
                        origin.clone(),
                    ));
                }
                if let Some(types) = types {
                    values.push(self.snapshot_own_value(
                        iteration,
                        object,
                        (own, key),
                        present,
                        types,
                        &origin,
                    )?);
                }
                Ok((present, values))
            })
            .collect()
    }

    fn snapshot_own_value(
        &mut self,
        iteration: Enumeration,
        object: ValueId,
        (own, key): (&OwnKeys, &OwnKey),
        present: Option<ValueId>,
        (element, slot): &(HirType, HirType),
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let join = present.map(|cond| {
            let (read, join) = (self.new_block(), self.new_block());
            // Optional columns only reach here when their result slot holds
            // undefined. This placeholder is skipped by the iteration.
            let missing = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
            self.terminate(Terminator::Branch {
                cond,
                then_target: read,
                then_args: Vec::new(),
                else_target: join,
                else_args: vec![missing],
            });
            self.switch_to(read);
            join
        });
        let value = self.own_value(
            iteration.site,
            object,
            (own.owner, &own.layout),
            (key.from, &key.name),
            (iteration.name(), element),
        )?;
        let read = self.coerce(value, slot, iteration.site)?;
        let Some(join) = join else { return Ok(read) };
        let answer = self.push_block_param(join, slot.clone(), origin.clone());
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![read],
        });
        self.switch_to(join);
        Ok(answer)
    }
}
