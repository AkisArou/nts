//! Preserve evaluation and short-circuiting across optional member, element, and call chains.

use super::{
    Absent, BlockId, Branch, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind,
    Terminator, TypeId, TypeKind, ValueId, absence_of_member, callable_fields, interfaces,
    present_parts, readable_back, syntax, tested_parameter,
};

impl FuncBuilder<'_> {
    /// The call in a chain's present arm returns at its signature's ABI.
    /// The merge adds its own `undefined` and tags the call's nullable
    /// reference as `null` on the edge that ran the call.
    pub(super) fn result_of_chain_call(&self, call: NodeId, whole: HirType) -> HirType {
        if whole != HirType::Erased || !self.ends_an_optional_chain(call) {
            return whole;
        }
        let Some(target) = self.snapshot.call_targets.get(&call) else {
            return whole;
        };
        // The resolved signature can itself carry the short-circuit's
        // `undefined`. Use the entry's declaration before that signature.
        let returned = target
            .callee
            .and_then(|callee| self.declared_result_type(self.implementation_of(callee)))
            .unwrap_or(self.snapshot.signatures[target.signature.0 as usize].return_type);
        match self.represent_result(returned) {
            Some(abi) if self.absence_of_type(returned, &abi, false) == Absent::Null => abi,
            _ => whole,
        }
    }

    /// An absent promise operand still suspends for a microtask. Both paths
    /// supply a promise at the tagged payload ABI, which can read the original
    /// promise's settlement or either absence.
    pub(super) fn promise_from_optional_value(
        &mut self,
        id: NodeId,
        operand: NodeId,
        value: ValueId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let ty = self.values[value.0 as usize].ty.clone();
        let tagged = match &ty {
            HirType::Managed(ManagedType::Promise(payload))
                if super::promise_settlement::reads_as(payload, &HirType::Erased) =>
            {
                let absent = self.absence_at_excluding(operand, &ty, false);
                if absent == Absent::Impossible {
                    return None;
                }
                self.erased(value, absent, &self.origin(operand))
            }
            HirType::Erased
                if matches!(
                    self.present_of(operand, value),
                    Some(HirType::Managed(ManagedType::Promise(payload)))
                        if super::promise_settlement::reads_as(&payload, &HirType::Erased)
                ) =>
            {
                value
            }
            _ => return None,
        };
        Some(self.promise_of_erased(id, tagged))
    }

    /// Whether a node is the tail of an **optional chain**.
    ///
    /// `a?.b.c` short-circuits the *whole* chain: when `a` is absent, `.c` is
    /// not evaluated either. That is a property of the chain rather than of any
    /// one link, so a link built on a node that already carries a `?.` cannot
    /// be lowered as `(a?.b).c` -- that reads a member of the absent value.
    ///
    /// **One derivation, asked wherever a link is built.** `lower_property_access`
    /// had this rule inline, as "is my object a property access whose second
    /// child is `?.`", under a comment stating that "all twenty-six optional
    /// accesses in the node profile are a single link". That precondition
    /// expired when `a?.b()` landed: an optional **call** is a link too, and it
    /// is a `CallExpression`, so the inline test could not see it. Neither could
    /// it see anything asked from `lower_method_call`, which had no test at all.
    ///
    /// Three shapes were reaching code generation as a result, none of them
    /// refused and none of them right -- `a?.m().p` answered `3` where node
    /// answers `-1`, and `a?.m().m2()` and `a?.p.m()` aborted the compiled
    /// program:
    ///
    /// ```text
    ///   a?.m().p      property after an optional call
    ///   a?.m().m2()   call after an optional call
    ///   a?.p.m()      call after an optional property
    /// ```
    ///
    /// An index link is deliberately **not** a caller: `a?.m()[i]` and
    /// `a?.p[i]` agree with node today, so guarding them would refuse working
    /// code to be tidy.
    /// The type of a link of an optional chain in the arm where the chain is
    /// present. The checker types every link after a `?.` with `undefined`
    /// added -- `void | undefined` for `view?.addSubview(b)` -- which is the
    /// chain's absence, answered by the branch around the link. A native
    /// message or function has no `undefined`, and was refused for one.
    ///
    /// With several members left, the union the declaration itself names
    /// (`NSView | null`): the checker interned it, and a type is found by its
    /// members rather than made here.
    pub(super) fn without_chain_absence(&self, link: NodeId, ty: TypeId) -> TypeId {
        if !self.ends_an_optional_chain(link) {
            return ty;
        }
        let kind = |id: TypeId| {
            self.snapshot
                .types
                .get(id.0 as usize)
                .map(|record| &record.kind)
        };
        let Some(TypeKind::Union(members)) = kind(ty) else {
            return ty;
        };
        let rest: Vec<TypeId> = members
            .iter()
            .copied()
            .filter(|m| !matches!(kind(*m), Some(TypeKind::Undefined)))
            .collect();
        let boolean = |id: &TypeId| {
            matches!(
                kind(*id),
                Some(TypeKind::Literal(
                    nts_semantic_schema::LiteralValue::Boolean(_)
                ))
            )
        };
        match rest.as_slice() {
            [] => ty,
            [one] => *one,
            // `true | false` is `boolean`, which the checker keeps as a type
            // of its own rather than as the union it is.
            [a, b] if boolean(a) && boolean(b) => self
                .snapshot
                .types
                .iter()
                .position(|record| matches!(record.kind, TypeKind::Boolean))
                .and_then(|at| u32::try_from(at).ok())
                .map_or(ty, TypeId),
            _ => self
                .snapshot
                .types
                .iter()
                .position(|record| {
                    matches!(&record.kind, TypeKind::Union(other)
                        if other.len() == rest.len() && rest.iter().all(|m| other.contains(m)))
                })
                .and_then(|at| u32::try_from(at).ok())
                .map_or(ty, TypeId),
        }
    }

    /// The `?.` links under `id` along its chain (through each access's object,
    /// each call's callee and each `!`'s operand) whose receiver is not yet
    /// known present, innermost first. Parentheses end a chain, as they end one
    /// in the language: `(a?.b).c` reads `c` of whatever `a?.b` was. A
    /// non-null assertion does not: `a?.b!.c` is one chain, `undefined` when
    /// `a` is absent.
    fn chain_links(&self, id: NodeId) -> Vec<NodeId> {
        let mut links = Vec::new();
        let mut at = id;
        while matches!(
            self.kind_of(at),
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::CALL_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
            )
        ) {
            let (base, optional) = self.optional_chain_link(at);
            if optional && !self.chain_present.contains_key(&at) {
                links.push(at);
            }
            let Some(base) = base else { break };
            at = base;
        }
        links.reverse();
        links
    }

    pub(super) fn optional_chain_link(&self, id: NodeId) -> (Option<NodeId>, bool) {
        if let Some(site) = self.call_site(id) {
            return (Some(site.callee), site.optional);
        }
        if let Some(member) = self.member_reference(id) {
            return (Some(member.receiver), member.optional);
        }
        (self.children(id).first().copied(), false)
    }

    /// Whether `id` is, or ends in, a `?.` link still to be tested.
    pub(super) fn pending_chain(&self, id: NodeId) -> bool {
        !self.chain_links(id).is_empty()
    }

    /// A written `?.` only produces absence if a link's receiver can be absent.
    /// Check every pending link, since a plain access can end a chain.
    pub(super) fn chain_may_short_circuit(&self, id: NodeId) -> bool {
        self.chain_links(id).into_iter().any(|link| {
            let receiver = self.optional_chain_link(link).0;
            receiver.is_some_and(|at| {
                self.unassigned_read(self.through_parentheses(at)).is_some()
                    || self.may_be_a_missing_entry(at)
            }) || receiver
                .and_then(|receiver| self.read_type(receiver))
                .is_none_or(|ty| {
                    self.admits_absence(ty)
                        || self
                            .snapshot
                            .types
                            .get(ty.0 as usize)
                            .is_some_and(|record| {
                                matches!(record.kind, TypeKind::Any | TypeKind::Unknown)
                            })
                })
        })
    }

    /// `a?.b.c`, `a?.b?.c()`: an optional chain with a link after a `?.`, as
    /// the one short-circuit the language makes of it. Each `?.` tests its
    /// receiver, innermost first, and an absence makes the whole chain
    /// `undefined` at once; what follows it is lowered in the arm where the
    /// receiver is present, on the receiver the test read. Every merge is at
    /// the chain's own type, so an intermediate link -- `a?.b` of `a?.b?.c`,
    /// which holds both `null` and `undefined` when `b` is nullable -- is never
    /// formed as a value.
    pub(super) fn lower_chain(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        let links = self.chain_links(id);
        self.chain_step(id, &links)
    }

    pub(super) fn chain_step(
        &mut self,
        id: NodeId,
        links: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let Some((&link, rest)) = links.split_first() else {
            return self.lower_expression(id);
        };
        if self.is_optional_call(link) {
            return Err(self.unsupported(link, "an optional call `f?.()` inside a longer chain"));
        }
        let Some(&object) = self.children(link).first() else {
            return Err(self.unsupported(link, "an optional link with no receiver"));
        };
        let receiver = self.lower_expression(object)?;
        let Some(absent) = self.absence_of(object, receiver) else {
            // Never absent: the link is a plain one.
            self.chain_present.insert(link, receiver);
            let value = self.chain_step(id, rest);
            self.chain_present.remove(&link);
            return value;
        };
        let present = self.present_of(object, receiver);
        self.lower_branching_value(
            id,
            absent,
            Branch::Absent,
            Branch::Chain {
                link,
                receiver,
                present,
                rest: rest.to_vec(),
            },
        )
    }

    /// An optional chain as a statement, whose value is discarded: each
    /// absent link jumps past the rest, and the last is lowered for what it
    /// does. The two absences a chain can end in are one here, since nothing
    /// asks which it was -- the case that makes such a chain's value
    /// unrepresentable, and that a statement never has.
    pub(super) fn chain_for_effect(&mut self, id: NodeId) -> Result<(), Diagnostic> {
        self.chain_effect_with(id, |lower| lower.lower_expression(id))
    }

    /// The skipped arm of an optional deletion succeeds just like deletion
    /// of an absent key. Only the present arm evaluates the key or deletes.
    pub(super) fn delete_open_key_in_chain(
        &mut self,
        id: NodeId,
        target: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        self.chain_effect_with(target, |lower| lower.delete_open_key_at(id, target))?;
        let origin = self.origin(id);
        Ok(self.push(OpKind::ConstBool(true), HirType::Bool, origin))
    }

    fn chain_effect_with(
        &mut self,
        id: NodeId,
        operation: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let links = self.chain_links(id);
        let join = self.new_block();
        let entry = self.bindings.clone();
        self.chain_with_absent_target(&links, join, operation)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: join,
                args: Vec::new(),
            });
        }
        // A link that assigns a variable would need its value merged at the
        // join, as a conditional's arms are; none is written this way today.
        if self.bindings != entry {
            return Err(self.unsupported(
                id,
                "an assignment inside an optional chain whose value is discarded",
            ));
        }
        self.switch_to(join);
        Ok(())
    }

    pub(super) fn has_tested_indexed_chain(&self, operand: NodeId) -> bool {
        let at = self.through_parentheses(operand);
        if self.kind_of(at) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return false;
        }
        let (receiver, optional) = self.optional_chain_link(at);
        optional
            && receiver.is_some_and(|receiver| {
                self.tested_index(self.through_parentheses(receiver))
                    .is_some()
            })
    }

    fn chain_result_can_hold_missing(&self, id: NodeId) -> bool {
        self.expecting == Some(HirType::Erased)
            || self
                .absences_of(id)
                .is_some_and(|tags| tags.contains(&crate::hir::tags::UNDEFINED))
    }

    fn indexed_chain_value(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        let missing = self.new_block();
        let value = self.chain_to_absent_target(id, &[id], missing)?;
        let ty = if self.expecting == Some(HirType::Erased) {
            HirType::Erased
        } else {
            self.type_of(id)
                .ok_or_else(|| self.unrepresentable(id, "an optional access"))?
        };
        self.lower_value_arms(
            id,
            Some(ty.clone()),
            (self.current, Branch::Value(value)),
            (missing, Branch::AbsentAt(ty)),
        )
    }

    /// Send both a short circuit in the chain and the final member's own
    /// absence to the default. The checker may give the member a scalar type
    /// that cannot carry the chain's absence through a value merge.
    pub(super) fn indexed_chain_or_else(
        &mut self,
        id: NodeId,
        left: NodeId,
        right: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let left = self.through_parentheses(left);
        let fallback = self.new_block();
        let value = self.chain_to_absent_target(left, &[left], fallback)?;
        let mut keep = self.current;
        if let Some(absent) = self.absence_of(left, value) {
            keep = self.new_block();
            self.branch_empty(absent, fallback, keep);
        }
        self.lower_value_arms(
            id,
            None,
            (keep, Branch::Present(value)),
            (fallback, Branch::Expression(right)),
        )
    }

    fn chain_to_absent_target(
        &mut self,
        id: NodeId,
        links: &[NodeId],
        join: BlockId,
    ) -> Result<ValueId, Diagnostic> {
        self.chain_with_absent_target(links, join, |lower| lower.lower_expression(id))
    }

    fn chain_with_absent_target(
        &mut self,
        links: &[NodeId],
        join: BlockId,
        operation: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        let Some((&link, rest)) = links.split_first() else {
            return operation(self);
        };
        if self.is_optional_call(link) {
            return Err(self.unsupported(link, "an optional call `f?.()` inside a longer chain"));
        }
        let Some(&object) = self.children(link).first() else {
            return Err(self.unsupported(link, "an optional link with no receiver"));
        };
        let receiver = if let Some(read) = self.begin_tested_index(object) {
            let read = read?;
            let present = self.new_block();
            self.branch_empty(read.present, present, join);
            self.switch_to(present);
            self.load_tested_index(read)?
        } else {
            self.lower_expression(object)?
        };
        let receiver = match self.absence_of(object, receiver) {
            None => receiver,
            Some(absent) => {
                let present = self.present_of(object, receiver);
                let here = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: absent,
                    then_target: join,
                    then_args: Vec::new(),
                    else_target: here,
                    else_args: Vec::new(),
                });
                self.switch_to(here);
                match present {
                    Some(ty) => {
                        let origin = self.origin(link);
                        self.push(OpKind::unerase(receiver), ty, origin)
                    }
                    None => receiver,
                }
            }
        };
        self.chain_present.insert(link, receiver);
        let result = self.chain_with_absent_target(rest, join, operation);
        self.chain_present.remove(&link);
        result
    }

    /// Member `member` of a receiver an optional chain found present: an
    /// Objective-C property's getter, or the program's own member.
    pub(super) fn member_on_present(
        &mut self,
        id: NodeId,
        object: NodeId,
        member: NodeId,
        receiver: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if let Some(property) = self.objc_property(object, member)
            && let Some(read) = self.read_objc_property(
                id,
                object,
                &property,
                (!property.is_static).then_some(receiver),
            )?
        {
            return Ok(read);
        }
        // A binding's property read through its getter -- `row?.string`,
        // `label?.label` -- on the receiver the chain found present, at the
        // part of its type that is present: as `label.label` is, and not as a
        // struct field, which a handle has no layout for.
        if self.is_accessor_property(member) {
            let method = self.accessor(member, false).ok_or_else(|| {
                self.unsupported(
                    id,
                    "a read of a native property no @ntsGet names a method for",
                )
            })?;
            let ty = self
                .snapshot
                .node_types
                .get(&object)
                .copied()
                .ok_or_else(|| {
                    self.unsupported(
                        id,
                        &format!(
                            "a native property whose accessor `{method}` has no receiver type"
                        ),
                    )
                })?;
            let ty = self.present_part(ty).unwrap_or(ty);
            if let [slot, name] = method.split_whitespace().collect::<Vec<_>>()[..] {
                let slot: u32 = slot.parse().map_err(|_| {
                    self.unsupported(id, "@ntsGet or @ntsSet naming a slot that is not a number")
                })?;
                return self.lower_slot_accessor(id, member, receiver, ty, (slot, name), None);
            }
            return self.lower_accessor_on(id, receiver, ty, &method, None);
        }
        let name = self
            .literal_name(member)
            .ok_or_else(|| self.unsupported(member, "a computed property name"))?;
        self.member_of(id, receiver, &name)
    }

    pub(super) fn ends_an_optional_chain(&self, id: NodeId) -> bool {
        // A `!` is a link of the chain it sits in, as in `chain_links`.
        if !matches!(
            self.kind_of(id),
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::CALL_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
            )
        ) {
            return false;
        }
        let (base, optional) = self.optional_chain_link(id);
        optional || base.is_some_and(|node| self.ends_an_optional_chain(node))
    }

    /// `a?.b` -- `a.b` unless `a` is absent, and `undefined` when it is.
    ///
    /// The receiver is lowered once, before the test, and read only inside the
    /// arm that established it is present. Which is the same shape `??` has,
    /// and the same absence: a tag on an erased value, a null pointer on a
    /// reference.
    pub(super) fn lower_optional_access(
        &mut self,
        id: NodeId,
        object: NodeId,
        member: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if let Some(&receiver) = self.chain_present.get(&id) {
            return self.member_on_present(id, object, member, receiver);
        }
        if self.pending_chain(object) {
            return self.lower_chain(id);
        }
        if self.has_tested_indexed_chain(id) && self.chain_result_can_hold_missing(id) {
            return self.indexed_chain_value(id);
        }
        let receiver = self.lower_expression(object)?;
        let Some(absent) = self.absence_of(object, receiver) else {
            // A receiver with no room for an absence is never absent, so this
            // is an ordinary access. TypeScript permits the shape and reports
            // it as unnecessary.
            let name = self
                .literal_name(member)
                .ok_or_else(|| self.unsupported(member, "a computed property name"))?;
            return self.member_of(id, receiver, &name);
        };
        let present = self.present_of(object, receiver);
        self.lower_branching_value(
            id,
            absent,
            Branch::Absent,
            Branch::Member(receiver, member, present),
        )
    }

    /// `xs?.[i]`.
    ///
    /// The same three steps as [`Self::lower_optional_access`], with an element
    /// read where that one has a member read.
    pub(super) fn lower_optional_element(
        &mut self,
        id: NodeId,
        object: NodeId,
        index: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if let Some(&receiver) = self.chain_present.get(&id) {
            return self.element_on_present(id, receiver, index);
        }
        if self.pending_chain(object) {
            return self.lower_chain(id);
        }
        let receiver = self.lower_expression(object)?;
        let Some(absent) = self.absence_of(object, receiver) else {
            // A receiver with no room for an absence is never absent, so this
            // is an ordinary read. TypeScript permits the shape and reports it
            // as unnecessary.
            return self.element_on_present(id, receiver, index);
        };
        let present = self.present_of(object, receiver);
        self.lower_branching_value(
            id,
            absent,
            Branch::Absent,
            Branch::Element(receiver, index, present),
        )
    }

    pub(super) fn element_on_present(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        index: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if matches!(
            self.values[receiver.0 as usize].ty,
            HirType::Managed(ManagedType::Object(_))
        ) && let Some(name) = self.indexed_member_name(id, index)
        {
            super::access::named_key(self, id, index, name.clone(), false)?;
            return self.member_of(id, receiver, &name);
        }
        if let Some(access) = self.closed_access(id) {
            let position = self.locate_closed_on(&access, receiver)?;
            return self.read_closed(&access, receiver, position, false, None);
        }
        let index = self.lower_expression(index)?;
        self.element_of(id, receiver, index)
    }

    /// `f?.(x)`.
    ///
    /// The same three steps as [`Self::lower_optional_access`], with the call
    /// where that one has a member read. `f` is a *value* here, so the call in
    /// the present arm is the indirect one through the closure -- the third way
    /// [`Self::call_through_closure`] is come by.
    /// `o.m?.()` where `m` is an **optional method** on `o`'s type.
    ///
    /// Without this the callee is lowered as a *value*: an optional method's
    /// type is `(() => void) | undefined`, a method gets a vtable entry rather
    /// than a field, and the member read finds no slot -- so the refusal is
    /// `` `uncork`, declared by `C` with a type that has no representation (a
    /// union of a function type | undefined) ``, which is a layout question
    /// wearing a representation sentence. **34 distinct sites**, every one of
    /// this shape: `previous.uncork?.()`, `socket.setKeepAlive?.(true, ms)`,
    /// `this.socket?.setNoDelay?.(enable)`.
    ///
    /// The declaration form is the whole difference, and only one of the four
    /// spellings was refused:
    ///
    /// ```text
    /// uncork(): void        required method    compiled
    /// uncork?: () => void   optional property  compiled
    /// uncork?(): void       optional method    refused
    /// ```
    ///
    /// **Presence of an optional method varies per class, not per instance**,
    /// which is what `in` already answers -- and
    /// `if ("uncork" in c) { c.uncork(); }` compiles today. So this is that,
    /// desugared: the same `InstanceOf` over the classes that declare it, and
    /// the ordinary method call in the arm where it is present. No new
    /// representation and no storage: a class either has the slot or does not.
    ///
    /// `None` rather than a refusal for every other shape, so an optional
    /// *property* holding a closure keeps the path it already had.
    fn optional_method_call(
        &mut self,
        id: NodeId,
        callee: NodeId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        if self.kind_of(callee) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return Ok(None);
        }
        let parts = self.children(callee);
        let (Some(&object), Some(&member)) = (parts.first(), parts.last()) else {
            return Ok(None);
        };
        if object == member {
            return Ok(None);
        }
        let Some(key) = self.property_key(member) else {
            return Ok(None);
        };
        let Some(&receiver_ty) = self.snapshot.node_types.get(&object) else {
            return Ok(None);
        };
        if let Some(contract) = self.projected_callable(receiver_ty, &key) {
            let receiver = self.lower_expression(object)?;
            return self
                .start_callable(
                    id,
                    receiver,
                    object,
                    member,
                    contract,
                    callable_fields::Action::Call,
                )
                .map(Some);
        }
        if let Some(selector) = self.objc_optional_selector(member) {
            return self
                .objc_optional_call(id, (object, member), &selector)
                .map(Some);
        }
        if !self.declares_an_optional_method(receiver_ty, &key)
            || self.stores_its_methods(object, receiver_ty, &key)
        {
            return Ok(None);
        }
        let Some((receiver, present)) = self.has_the_slot(id, object, &key)? else {
            return Ok(None);
        };
        // `present_of` rather than `None`: where the receiver was itself
        // optional it arrives erased, and the arm that calls has to read the
        // payload back out of the tag before it can dispatch. A singly-optional
        // call's receiver is not erased and this gives `None`, which is what
        // was written there literally before.
        let narrowed = self.present_of(object, receiver);
        self.lower_branching_value(
            id,
            present,
            Branch::MethodOn(receiver, object, member, narrowed),
            Branch::Absent,
        )
        .map(Some)
    }

    pub(super) fn lower_optional_call(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        let Some(site) = self.call_site(id) else {
            return Err(self.unsupported(id, "an optional call with no callee"));
        };
        let callee_node = site.callee;
        // In `o?.[key]?.()`, the receiver passed as `this` belongs to the
        // present arm of the access. Keep the call in that arm so the receiver
        // is available and the absent arm skips both the key and the call.
        if self.kind_of(callee_node) == Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            let links = self.chain_links(callee_node);
            if !links.is_empty() {
                return self.chain_step(id, &links);
            }
        }
        if let Some(result) = self.optional_method_call(id, callee_node)? {
            return Ok(result);
        }
        let callee = self.lower_expression(callee_node)?;
        if self.calls_empty_callback(id) {
            return match self.type_of(id) {
                Some(ty) => Ok(self.push(OpKind::ConstUndefined, ty, self.origin(id))),
                None => self.lower_absent(id),
            };
        }
        // `o.f?.()` passes `o`, as `o.f()` does: the object the read of `o.f`
        // was made on, lowered before anything here branches.
        let this = self.read_from.get(&callee_node).copied();
        if this.is_none() && self.kind_of(callee_node) == Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            self.check_this_is_passed(id)?;
        }
        let Some(absent) = self.absence_of(callee_node, callee) else {
            // A callee with no room for an absence is always there, so this is
            // an ordinary call. TypeScript permits the shape and reports it as
            // unnecessary.
            let arguments = self.arguments_of(id);
            return self.call_through_closure(id, callee_node, callee, this, &arguments);
        };
        let present = self.present_of(callee_node, callee);
        self.lower_branching_value(
            id,
            absent,
            Branch::Absent,
            Branch::Invoke(callee, callee_node, present),
        )
    }

    /// What an erased receiver is, in the arm a `?.` has established it is
    /// present.
    ///
    /// # Why this is not [`Self::narrowed`]
    ///
    /// That one reads back what the *checker* narrowed, and its licence is
    /// `node_types`: it asks for the type of the very node being read. Here
    /// there is no such node. The checker narrows `v` inside
    /// `if (v !== null && v !== undefined)`, and it does not narrow anything
    /// inside `v?.length` -- the only type it records for that expression is
    /// the type of the whole thing, `number | undefined`, which says nothing
    /// about the receiver.
    ///
    /// So the licence is this lowering's own: [`Self::absence_of`] emitted a
    /// test of the tag against exactly the tags the receiver's type admits as
    /// absences, and this runs in the arm where that test was false. What is
    /// left is the union's non-absent members, and where those share one
    /// representation, that is what the payload holds.
    ///
    /// # What it was worth
    ///
    /// Two refusals with different sentences and one cause. `v?.length` on a
    /// `string | null | undefined` was refused as "`length` of something
    /// without one", and `h?.value` on a `Held | null | undefined` as "a union
    /// whose members lay their fields out differently" -- said of a union with
    /// exactly one object in it. Both were the erased receiver reaching
    /// [`Self::member_of`] still erased, while `Branch::Present` two arms away
    /// had been reading the payload back all along.
    ///
    /// `None` where there is nothing to read back to: a receiver that was never
    /// erased was never tagged, and a payload that is still several things
    /// (`string | number | null`) stays erased in the present arm too. Both are
    /// ordinary answers rather than refusals -- the first needs no unerase and
    /// the second is refused, if at all, by the member read.
    pub(super) fn present_of(&self, object: NodeId, receiver: ValueId) -> Option<HirType> {
        self.present_payload_type(object, &self.values[receiver.0 as usize].ty)
    }

    /// Also used by storage planning, where the guarded receiver has not
    /// been lowered in this function.
    pub(super) fn present_payload_type(
        &self,
        object: NodeId,
        receiver: &HirType,
    ) -> Option<HirType> {
        if *receiver != HirType::Erased {
            return None;
        }
        if let Some(payload) = self.unassigned_payload_type(object) {
            return Some(payload);
        }
        let ty = *self.snapshot.node_types.get(&object)?;
        // The checker reads a member through the constraint of `T`, which says
        // what a member may be asked for and not how the value holds it: the
        // copy's own type for `T` does.
        let ty = self.carried_by_a_parameter(object, ty).unwrap_or(ty);
        let mut shared: Option<HirType> = None;
        let parts = self.parts_of(ty);
        let union = matches!(
            self.snapshot.types.get(ty.0 as usize)?.kind,
            TypeKind::Union(_)
        );
        if !union && !parts.admit_an_absence() {
            return None;
        }
        for member in parts.present {
            let member = self.represent(member)?;
            match &shared {
                Some(existing) if *existing != member => return None,
                _ => shared = Some(member),
            }
        }
        shared.filter(readable_back)
    }

    /// The types an erased `object` may have, one arm each for a member read
    /// that asks which arrived: a union's members, or what this copy's calls
    /// gave the parameter whose constraint the checker answered.
    pub(super) fn members_read_through(&self, object: NodeId) -> Option<Vec<TypeId>> {
        let ty = *self.snapshot.node_types.get(&object)?;
        if let Some(declared) = self.carried_by_a_parameter(object, ty) {
            return Some(self.parts_of(declared).present);
        }
        match &self.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::Union(members) => Some(members.clone()),
            _ => None,
        }
    }

    /// Whether the checker answered `object` with its parameter's constraint.
    pub(super) fn reads_through_a_constraint(&self, object: NodeId) -> bool {
        self.snapshot
            .node_types
            .get(&object)
            .is_some_and(|&ty| self.carried_by_a_parameter(object, ty).is_some())
    }

    /// The declared type of what `object` reads, where that is a type
    /// parameter's and the checker answered the parameter's constraint.
    ///
    /// The object of a member access is typed by the constraint
    /// (`getNarrowableTypeForReference`), so `x?.n` of an `x: T` names `T`
    /// nowhere. A test that told the constraint's own members apart
    /// (`x instanceof A`) says more than `T` does, and its type stands.
    fn carried_by_a_parameter(&self, object: NodeId, checked: TypeId) -> Option<TypeId> {
        let declared = self.declared_type_of_a_read(object)?;
        let parameter = self.parameter_within(declared)?;
        if self.parameter_within(checked).is_some() {
            return None;
        }
        let mut constraint = parameter;
        for _ in 0..8 {
            match self.snapshot.types.get(constraint.0 as usize)?.kind {
                TypeKind::TypeParameter {
                    constraint: Some(outer),
                    ..
                } => constraint = outer,
                _ => break,
            }
        }
        let allowed = present_parts(self.snapshot, constraint);
        let mut left = present_parts(self.snapshot, checked);
        left.retain(|part| allowed.contains(part));
        (left.len() == allowed.len()).then_some(declared)
    }

    /// The type parameter this copy binds that `ty` is, apart from its
    /// absences: `T`, `T & {}`, `T | undefined`.
    fn parameter_within(&self, ty: TypeId) -> Option<TypeId> {
        match &self.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::TypeParameter { .. } => self.sources.contains_key(&ty).then_some(ty),
            TypeKind::Union(members) => {
                let mut present = members
                    .iter()
                    .filter(|member| absence_of_member(self.snapshot, **member).is_none());
                let only = *present.next()?;
                present.next().is_none().then_some(only)?;
                self.parameter_within(only)
            }
            TypeKind::Intersection(members) => {
                self.parameter_within(tested_parameter(self.snapshot, members)?)
            }
            _ => None,
        }
    }

    /// The type a name, a property or an element is declared with, before the
    /// checker narrows or constrains the read of it.
    pub(super) fn declared_type_of_a_read(&self, node: NodeId) -> Option<TypeId> {
        let node = self.through_parentheses(node);
        match self.kind_of(node)? {
            syntax::IDENTIFIER => {
                let symbol = self.node(node).symbol?;
                let declaration = *self
                    .snapshot
                    .symbols
                    .get(symbol.0 as usize)?
                    .declarations
                    .first()?;
                let named = self.name_node(declaration).unwrap_or(declaration);
                self.snapshot.node_types.get(&named).copied()
            }
            syntax::PROPERTY_ACCESS_EXPRESSION => {
                let (receiver, member) = self.member_access_key(node)?;
                let receiver = *self.snapshot.node_types.get(&receiver)?;
                let receiver = self.present_part(receiver).unwrap_or(receiver);
                Some(interfaces::property(self.snapshot, self.class_behind(receiver), &member)?.ty)
            }
            syntax::ELEMENT_ACCESS_EXPRESSION => {
                let array = *self.children(node).first()?;
                let array = *self.snapshot.node_types.get(&array)?;
                let array = self.present_part(array).unwrap_or(array);
                match self.snapshot.types.get(array.0 as usize)?.kind {
                    TypeKind::Array(element) => Some(element),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
