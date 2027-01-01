//! Lower strings, string conversion and printing requests, and template literals and methods.

use super::{
    Absent, BinOp, Branch, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, MethodsOf,
    NodeId, NumericBuiltin, OpKind, Origin, Terminator, TypeId, TypeKind, UnOp, ValueId, access,
    claimed_reads, printed, syntax,
};

/// `ToString` of a symbol, in V8's words.
pub(super) const SYMBOL_TO_STRING: &str = "Cannot convert a Symbol value to a string";

impl FuncBuilder<'_> {
    /// Cooked literal pieces in source order. An empty piece
    /// is a real string; raw-string access remains a separate named boundary.
    fn template_cooked(&self, token: NodeId) -> Result<nts_semantic_schema::JsText, Diagnostic> {
        self.node(token).text.clone().ok_or_else(|| {
            self.unsupported(
                token,
                "a tagged template with an undefined cooked entry from an invalid escape",
            )
        })
    }

    pub(super) fn lower_template_object(
        &mut self,
        site: NodeId,
        template: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let mut pieces = Vec::new();
        match self.kind_of(template) {
            Some(syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL) => {
                pieces.push(self.template_cooked(template)?);
            }
            Some(syntax::TEMPLATE_EXPRESSION) => {
                for part in self.children(template) {
                    match self.kind_of(part) {
                        Some(syntax::TEMPLATE_HEAD) => {
                            pieces.push(self.template_cooked(part)?);
                        }
                        Some(syntax::TEMPLATE_SPAN) => {
                            let inner = self.children(part);
                            let [_, literal] = inner.as_slice() else {
                                return Err(
                                    self.unsupported(part, "a template span of unexpected shape")
                                );
                            };
                            pieces.push(self.template_cooked(*literal)?);
                        }
                        _ => {
                            return Err(
                                self.unsupported(part, "a template part of unexpected shape")
                            );
                        }
                    }
                }
            }
            _ => return Err(self.unsupported(template, "a tagged template over this literal")),
        }
        let origin = self.origin(site);
        Ok(self.push(
            OpKind::ConstTemplate {
                site: site.0,
                cooked: pieces,
            },
            HirType::Managed(ManagedType::Template),
            origin,
        ))
    }

    pub(super) fn lower_template(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        let text = HirType::Managed(ManagedType::String);
        let mut result: Option<ValueId> = None;

        for part in self.children(id) {
            match self.kind_of(part) {
                Some(syntax::TEMPLATE_HEAD) => {
                    let literal = self.node(part).text.clone().unwrap_or_default();
                    if !literal.is_empty() {
                        let origin = self.origin(part);
                        result =
                            Some(self.push(OpKind::ConstString(literal), text.clone(), origin));
                    }
                }
                Some(syntax::TEMPLATE_SPAN) => {
                    let pieces = self.children(part);
                    let [expression, literal] = pieces.as_slice() else {
                        return Err(self.unsupported(part, "a template span of unexpected shape"));
                    };
                    let value = self.lower_expression(*expression)?;
                    self.record_cut_native_primitive(*expression, *expression, value);
                    let value = self.as_implicit_string_at(part, *expression, value)?;
                    result = Some(self.checked_join(part, result, value)?);

                    let literal_text = self.node(*literal).text.clone().unwrap_or_default();
                    if !literal_text.is_empty() {
                        let origin = self.origin(*literal);
                        let piece =
                            self.push(OpKind::ConstString(literal_text), text.clone(), origin);
                        result = Some(self.checked_join(part, result, piece)?);
                    }
                }
                _ => return Err(self.unsupported(part, "a template part of unexpected shape")),
            }
        }

        // `` `` `` has no parts at all, and a template of empty ones reduces to
        // the same nothing. Both are the empty string.
        if let Some(value) = result {
            return Ok(value);
        }
        let origin = self.origin(id);
        Ok(self.push(OpKind::ConstString("".into()), text, origin))
    }

    /// Concatenate onto what a template or a console line has built so far,
    /// or start it, throwing where the string would pass the limit.
    pub(super) fn checked_join(
        &mut self,
        at: NodeId,
        left: Option<ValueId>,
        right: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        match left {
            Some(left) => self.checked_concat(at, left, right),
            None => Ok(right),
        }
    }

    pub(super) fn implicit_printer_callees(&self, node: NodeId) -> Vec<NodeId> {
        [&self.printers, &self.value_of]
            .into_iter()
            .flat_map(|plan| plan.at(node).iter().map(|at| &plan.targets[*at]))
            .filter_map(|target| {
                self.throwing
                    .contains(&target.symbol)
                    .then_some(target.declaration)
            })
            .collect()
    }

    /// A descriptor callback returns NULL with the original payload pending,
    /// or the refused string where the text it builds passes the limit.
    /// This language boundary takes it exactly once and uses the ordinary
    /// throw path, including finally and an uncaught ordinary caller. Runtime
    /// forwarders never take it; `emit_the_raise_test`'s no-handler return is
    /// insufficient here because this function need not be a raising copy.
    pub(super) fn printer_text(
        &mut self,
        from: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if self.is_primitive_answer(value) || self.proven_primitive_operand(from, value) {
            let origin = self.origin(from);
            let text = HirType::Managed(ManagedType::String);
            return Ok(self.runtime_call("nts_value_to_string", vec![value], text, origin));
        }
        self.erased_text(from, from, value, false)
    }

    fn erased_text(
        &mut self,
        site: NodeId,
        from: NodeId,
        value: ValueId,
        implicit: bool,
    ) -> Result<ValueId, Diagnostic> {
        self.check_descriptor_conversion(from, super::primitive_conversion::PrimitiveHint::String)?;
        let mut represented = value;
        let mut claimed = false;
        while let OpKind::Erase { value: inner, .. } = self.values[represented.0 as usize].kind {
            // A collection claim's view type is not its payload's, and neither
            // is the checker's type of the node (`hir::claims`): the erased
            // value is what is printed, so its printers are any erased value's.
            if crate::hir::claims::is_claim(&self.values[inner.0 as usize].kind) {
                claimed = true;
                break;
            }
            represented = inner;
        }
        if let HirType::Managed(ManagedType::Object(ty)) = self.values[represented.0 as usize].ty {
            self.require_ordinary_primitive_conversion(from, ty)?;
        }
        let candidates = if claimed {
            self.printers.for_erased()
        } else {
            self.printers
                .for_conversion(self, from, &self.values[represented.0 as usize].ty)
        };
        let helper = if implicit {
            "nts_value_to_implicit_string"
        } else {
            "nts_value_to_string"
        };
        let origin = self.origin(from);
        let text = self.runtime_call(
            helper,
            vec![value],
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        let entries =
            (!implicit).then(|| self.printers.raising_entries(&candidates, self.throwing));
        self.implicit_print_raise_test(site, &origin, entries, text)?;
        // A printer that builds its text (an error's `name: message`) answers
        // the refused string past the limit, and the runtime forwards it here
        // unread, so the conversion throws as node's printer would. A
        // primitive runs no printer; a test no printer of the program can
        // reach goes once printers are decided (`string_limit::settle`).
        if !matches!(
            self.values[represented.0 as usize].ty,
            HirType::Float { .. }
                | HirType::Int { .. }
                | HirType::Bool
                | HirType::BigInt
                | HirType::Managed(ManagedType::String | ManagedType::Symbol)
        ) {
            self.guard_refusal(from, text)?;
        }
        Ok(text)
    }

    /// An explicit call of the builtin Error member has no primitive
    /// conversion of its receiver. Subclass methods still dispatch normally.
    pub(super) fn error_to_string_call(
        &mut self,
        source: NodeId,
        receiver: ValueId,
        ty: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        if !self.hierarchy.faces.contains(&ty)
            && self
                .layout_of(source, ty)
                .is_ok_and(|layout| printed::holds_its_to_string(&layout))
        {
            return Err(self.unsupported(
                source,
                "a call of `toString` on an Error whose printer is held in a field",
            ));
        }
        let origin = self.origin(source);
        let erased = self.erased(receiver, Absent::Impossible, &origin);
        let candidates =
            self.printers
                .for_conversion(self, source, &self.values[receiver.0 as usize].ty);
        let text =
            self.printing_call(source, ("nts_value_to_string", vec![erased]), &candidates)?;
        self.guard_refusal(source, text)?;
        Ok(text)
    }

    /// `xs.join(separator)` where the elements print by programs of their own:
    /// the runtime's walk of the array's text with the separator given, thrown
    /// out of as a conversion of `xs` is. `source` is `xs`, whose printers the
    /// plan recorded at the call (`printed::conversion_inputs`).
    pub(super) fn printed_array_join(
        &mut self,
        id: NodeId,
        source: NodeId,
        receiver: ValueId,
        separator: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self.values[receiver.0 as usize].ty.clone();
        let mut element = &ty;
        while let HirType::Managed(ManagedType::Array(inner)) = element {
            element = inner;
        }
        if let HirType::Managed(ManagedType::Object(ty)) = element {
            self.require_ordinary_primitive_conversion(source, *ty)?;
        }
        let candidates = self.printers.for_conversion(self, source, &ty);
        let planned = self.printers.at(id);
        if candidates.iter().any(|at| !planned.contains(at)) {
            return Err(self.unsupported(
                id,
                "a `join` whose receiver the checker does not type as an array",
            ));
        }
        let text = self.printing_call(
            id,
            ("nts_array_join_any", vec![receiver, separator]),
            &candidates,
        )?;
        self.guard_refusal(id, text)?;
        Ok(text)
    }

    /// A runtime call that runs the program's printers and answers their text,
    /// with the test for a throw out of any of `candidates` that can.
    fn printing_call(
        &mut self,
        from: NodeId,
        (helper, args): (&str, Vec<ValueId>),
        candidates: &[usize],
    ) -> Result<ValueId, Diagnostic> {
        let entries = self.printers.raising_entries(candidates, self.throwing);
        let origin = self.origin(from);
        let text = self.runtime_call(
            helper,
            args,
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.implicit_print_raise_test(from, &origin, Some(entries), text)?;
        Ok(text)
    }

    /// A collection cursor read claimed at its view's type converts as the
    /// erased value it is until the contents proof licenses the claim
    /// (`hir::claims`): what a wider alias stored decides its text, and a
    /// printer it reaches may throw. Lowering owns that conversion and its
    /// exception wiring; a proved claim's narrow conversion is a fold of it
    /// (`hir::claims`).
    pub(super) fn claim_as_erased(&mut self, from: NodeId, value: ValueId) -> ValueId {
        if !crate::hir::claims::is_claim(&self.values[value.0 as usize].kind) {
            return value;
        }
        let origin = self.origin(from);
        self.push(
            OpKind::Erase {
                value,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            origin,
        )
    }

    fn has_direct_string_printer(&mut self, from: NodeId, value: ValueId) -> bool {
        let ty = match self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Array(_)) => return true,
            HirType::Managed(ManagedType::Object(ty)) => ty,
            _ => return false,
        };
        if self
            .layout_of(from, ty)
            .is_ok_and(|layout| printed::holds_its_to_string(&layout))
        {
            return false;
        }
        match self.printers.class_target(ty) {
            printed::ClassTarget::Default | printed::ClassTarget::Unavailable => true,
            printed::ClassTarget::SetterOnly => false,
            printed::ClassTarget::Method(target) => {
                !target.getter
                    && self.parameters_declared_by(target.declaration).is_empty()
                    && self.member_returns(ty, &super::MemberKey::named("toString").key)
                        == Some(HirType::Managed(ManagedType::String))
            }
        }
    }

    pub(super) fn as_implicit_string_at(
        &mut self,
        site: NodeId,
        from: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let checked = &self.values[value.0 as usize];
        if checked.ty == HirType::Managed(ManagedType::String)
            && !crate::hir::claims::is_claim(&checked.kind)
        {
            self.record_cut_conversion(site, from, value);
            return self.as_string(from, value);
        }
        let value = self.claim_as_erased(from, value);
        if self.has_direct_string_printer(from, value) {
            let erased = self.coerce_from(value, &HirType::Erased, site, from)?;
            return self.erased_text(site, from, erased, false);
        }
        if self.values[value.0 as usize].ty == HirType::Erased
            && !self.is_primitive_answer(value)
            && !self.proven_primitive_operand(from, value)
        {
            return self.erased_text(site, from, value, true);
        }
        let value = self.convert_to_primitive(
            site,
            from,
            value,
            super::primitive_conversion::PrimitiveHint::String,
        )?;
        self.primitive_implicit_string(from, value)
    }

    pub(super) fn optional_string_argument(
        &mut self,
        site: NodeId,
        source: NodeId,
        value: ValueId,
        absent: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if matches!(self.values[value.0 as usize].kind, OpKind::ConstUndefined) {
            return Ok(absent);
        }
        let Some(undefined) = self.builtin_argument_maybe_undefined(site, source, value)? else {
            return self.as_implicit_string_at(site, source, value);
        };
        let present = self.new_block();
        let done = self.new_block();
        let ty = HirType::Managed(ManagedType::String);
        let result = self.push_block_param(done, ty, self.origin(site));
        self.terminate(Terminator::Branch {
            cond: undefined,
            then_target: done,
            then_args: vec![absent],
            else_target: present,
            else_args: Vec::new(),
        });
        self.switch_to(present);
        let text = self.as_implicit_string_at(site, source, value)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![text],
        });
        self.switch_to(done);
        Ok(result)
    }

    pub(super) fn primitive_implicit_string(
        &mut self,
        from: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        match self.values[value.0 as usize].ty {
            HirType::Erased => self.throw_if_symbol(from, value)?,
            HirType::Managed(ManagedType::Symbol) => {
                self.throw_provided_error(from, "TypeError", SYMBOL_TO_STRING)?;
                let unreachable = self.new_block();
                self.switch_to(unreachable);
            }
            _ => {}
        }
        self.as_string(from, value)
    }

    /// Throw `ToString`'s `TypeError` where the erased `value` is a symbol,
    /// and carry on in a block where it is not.
    pub(super) fn throw_if_symbol(
        &mut self,
        node: NodeId,
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(node);
        let int = HirType::Int {
            bits: 32,
            signed: true,
        };
        let tag = self.push(OpKind::TagOf { value }, int.clone(), origin.clone());
        let wanted = self.push(
            OpKind::ConstInt(i128::from(crate::hir::tags::SYMBOL)),
            int,
            origin.clone(),
        );
        let symbol = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: tag,
                rhs: wanted,
            },
            HirType::Bool,
            origin,
        );
        let throwing = self.new_block();
        let converts = self.new_block();
        self.terminate(Terminator::Branch {
            cond: symbol,
            then_target: throwing,
            then_args: Vec::new(),
            else_target: converts,
            else_args: Vec::new(),
        });
        self.switch_to(throwing);
        self.throw_provided_error(node, "TypeError", SYMBOL_TO_STRING)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(converts);
        Ok(())
    }

    /// String(x) permits a direct Symbol operand. An object crosses the
    /// string-hint conversion first and its result is subject to `ToString`.
    pub(super) fn lower_string_conversion(
        &mut self,
        site: NodeId,
        from: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        self.record_cut_native_primitive(site, from, value);
        let value = self.claim_as_erased(from, value);
        if self.values[value.0 as usize].ty == HirType::Managed(ManagedType::String) {
            return self.as_string(from, value);
        }
        if matches!(
            self.values[value.0 as usize].ty,
            HirType::Managed(ManagedType::Symbol)
        ) {
            let value = self.convert_to_primitive(
                site,
                from,
                value,
                super::primitive_conversion::PrimitiveHint::String,
            )?;
            return self.as_string(from, value);
        }
        if self.has_direct_string_printer(from, value) {
            let erased = self.coerce_from(value, &HirType::Erased, site, from)?;
            return self.erased_text(site, from, erased, false);
        }
        if self.values[value.0 as usize].ty != HirType::Erased {
            let primitive = self.convert_to_primitive(
                site,
                from,
                value,
                super::primitive_conversion::PrimitiveHint::String,
            )?;
            return if primitive == value {
                self.as_string(from, value)
            } else {
                self.primitive_implicit_string(from, primitive)
            };
        }
        if self.is_primitive_answer(value) || self.proven_primitive_operand(from, value) {
            return self.as_string(from, value);
        }
        self.erased_text(site, from, value, false)
    }

    pub(super) fn as_string(
        &mut self,
        from: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.claim_as_erased(from, value);
        let text = HirType::Managed(ManagedType::String);
        match self.values[value.0 as usize].ty {
            // A `string | null` is one pointer and the null in it is not a
            // string. Passing it through handed the concatenation a null
            // pointer, and the program aborted on the first thing that read it
            // -- which the differential reports as a *declined* case rather
            // than a disagreement, so "agreed on every case" was counting only
            // the runs that reached the end.
            //
            // `String(null)` is "null" and `String(undefined)` is "undefined".
            // Which one is a property of the type, exactly as it is for `===`.
            HirType::Managed(ManagedType::String)
                if matches!(self.absences_of(from).as_deref(), Some([_])) =>
            {
                let absent = self.absences_of(from).unwrap_or_default();
                let spelling = if absent.first() == Some(&crate::hir::tags::NULL) {
                    "null"
                } else {
                    "undefined"
                };
                let origin = self.origin(from);
                let when_absent = self.push(
                    OpKind::ConstString(spelling.to_owned().into()),
                    text,
                    origin,
                );
                // The type is that absence and nothing else -- what the checker
                // leaves a binding at after `v = null`. There is no branch to
                // build, and trying to build one asked for the representation
                // of `null`, which there is none of.
                if self.only_absences(from) {
                    return Ok(when_absent);
                }
                let Some(condition) = self.absence_of(from, value) else {
                    return Ok(value);
                };
                self.lower_branching_value(
                    from,
                    condition,
                    Branch::Value(when_absent),
                    Branch::Value(value),
                )
            }
            HirType::Managed(ManagedType::String) => Ok(value),
            // An erased value carries the tag that says which spelling it
            // wants, and the runtime spells every one: a primitive as itself,
            // an object or a function as its type says, off its descriptor
            // (`Program::printed`), and a tuple or a `Date` by a refusal naming
            // it. So `String(unknown)` converts, and what the value turns out
            // to be decides the text, as in node.
            //
            // `String(xs.pop())` -- `number | undefined` -- is the absent answer
            // surviving the conversion, which a typed `double` could not carry.
            HirType::Erased => self.printer_text(from, value),
            // A `bool` and a `bigint` each have an exact spelling of their
            // own: two words, and decimal with no exponent however large.
            // Neither is something a double's formatter can be handed.
            HirType::Float { .. } | HirType::Int { .. } | HirType::Bool | HirType::BigInt => {
                let helper = match self.values[value.0 as usize].ty {
                    HirType::Bool => "nts_bool_to_string",
                    HirType::BigInt => "nts_bigint_to_string",
                    _ => "nts_number_to_string",
                };
                let origin = self.origin(from);
                Ok(self.push(
                    OpKind::Call {
                        callee: Callee::External(helper.to_owned()),
                        args: vec![value],
                        frame: None,
                    },
                    text,
                    origin,
                ))
            }
            // `String(sym)` is `SymbolDescriptiveString` -- `"Symbol("`, the
            // description, `")"` -- and it is the one conversion the language
            // *only* allows through `String`: `sym + ""` throws a `TypeError`
            // by 13.15.3, which is why this arm exists and no implicit
            // coercion reaches it.
            //
            // `nts_symbol_to_string` already exists in all three backends --
            // the C runtime, `hir::runtime`'s table, LLVM's signatures and the
            // JVM's `ops` -- so this arm is the whole of the feature. It was
            // reached the moment `typeof v === "symbol"` on an `unknown`
            // stopped being refused, which is `determineSpecificType`'s next
            // link in `runtime/node/internal/errors.ts`.
            // **A class's own `toString`.** `${o}`, `"" + o` and `String(o)`
            // all convert through it -- `ToPrimitive` with hint string calls
            // it -- so the receiver's class decides what the conversion means,
            // and where the static type declares one the conversion is a
            // direct call. An object whose chain declares none prints
            // `"[object Object]"`, through the arm below. That used to be
            // refused, on the argument that eight constant characters would
            // make a missing method look like a working one; but it is what
            // node prints, and a compiler that differs from node to warn about
            // a program's design is the wrong place for the warning.
            HirType::Managed(ManagedType::Symbol) => {
                let origin = self.origin(from);
                Ok(self.push(
                    OpKind::Call {
                        callee: Callee::External("nts_symbol_to_string".to_owned()),
                        args: vec![value],
                        frame: None,
                    },
                    text,
                    origin,
                ))
            }
            // **Any other object prints as its type says**, read off its
            // descriptor at run time (`Program::printed`): `"[object Object]"`
            // for one whose chain adds nothing, the error rule for an `Error`,
            // the elements joined for an array, `"[object Map]"` and its kin.
            // Through the conversion an erased value takes, so a typed object
            // and the same object erased cannot print differently.
            HirType::Managed(ManagedType::View(kind)) if kind.is_bigint() => {
                self.lower_view_to_string(from, value)
            }
            HirType::Managed(_) if self.prints_off_its_descriptor(value) => {
                let erased = self.coerce(value, &HirType::Erased, from)?;
                self.printer_text(from, erased)
            }
            _ => {
                let named = self.describe_node(from);
                Err(self.unsupported(from, &format!("a conversion to string from {named}")))
            }
        }
    }

    /// Whether a typed object converts to a string through its descriptor, as
    /// an erased one does: every object but those the type proves the runtime
    /// would refuse, which are refused here instead -- a `Date`, whose text
    /// depends on the time zone, and a tuple, which is laid out as a record.
    fn prints_off_its_descriptor(&self, value: ValueId) -> bool {
        match &self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Date) => false,
            HirType::Managed(ManagedType::Object(ty)) => !matches!(
                self.snapshot
                    .types
                    .get(ty.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::Tuple(_))
            ),
            HirType::Managed(_) => true,
            _ => false,
        }
    }

    /// Whether every member of a node's type prints the same under `String()`
    /// and `util.inspect`, which `console.log` uses: a number, a string, a
    /// boolean, a bigint, a symbol, `null` and `undefined`. An object's two
    /// texts differ -- `"[object Object]"` against `{ a: 1 }` -- so it is not
    /// one of them, and `nts_value_inspect` refuses it by name.
    pub(super) fn spells_itself(&self, node: NodeId) -> bool {
        let Some(ty) = self.snapshot.node_types.get(&node) else {
            return false;
        };
        let Some(record) = self.snapshot.types.get(ty.0 as usize) else {
            return false;
        };
        let members: Vec<TypeId> = match &record.kind {
            TypeKind::Union(members) => members.clone(),
            _ => vec![*ty],
        };
        members.iter().all(|member| {
            self.snapshot
                .types
                .get(member.0 as usize)
                .is_some_and(|record| {
                    matches!(
                        record.kind,
                        TypeKind::Number
                            | TypeKind::String
                            | TypeKind::Boolean
                            | TypeKind::BigInt
                            | TypeKind::Null
                            | TypeKind::Undefined
                            | TypeKind::Void
                            // `String(sym)` is `SymbolDescriptiveString`, and
                            // `nts_value_to_string` spells it from the tag like
                            // every other member here. Added when
                            // `String(type)` on a `string | symbol` turned out
                            // to be under `EventEmitter#on`.
                            //
                            | TypeKind::Symbol
        | TypeKind::UniqueSymbol
                            | TypeKind::Literal(_)
                    )
                })
        })
    }

    /// `String.fromCodePoint(x)` throws a `RangeError` for anything that is
    /// not a code point.
    ///
    /// The specification is: throw unless `x` is an integer in
    /// `[0, 0x10FFFF]`. Three tests, and the third earns its place twice --
    /// `NaN` fails every comparison, so `x < 0` and `x > 0x10FFFF` are both
    /// false for it, and only `x !== trunc(x)` catches it. `-0` is an integer
    /// and is not less than zero, which is the answer.
    ///
    /// Here rather than in the runtime, and that is the whole point: the C
    /// helper printed the value and called `abort()`, so `ucs2.encode([NaN])`
    /// took the process down where node throws something catchable. A runtime
    /// cannot fix that on its own -- a `RangeError` is laid out by the
    /// *program*, and the descriptor lives in the generated file -- so the
    /// check belongs where the class can be built. Putting it in HIR also
    /// means the JVM lane, which has its own `fromCodePoint`, is guarded by
    /// the same three tests rather than by a second copy of them.
    pub(super) fn guard_code_point(
        &mut self,
        id: NodeId,
        point: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let below = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: point,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let throwing = self.new_block();
        let second = self.new_block();
        let third = self.new_block();
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: below,
            then_target: throwing,
            then_args: Vec::new(),
            else_target: second,
            else_args: Vec::new(),
        });

        self.switch_to(second);
        let ceiling = self.push(
            OpKind::ConstFloat(1_114_111.0),
            HirType::NUMBER,
            origin.clone(),
        );
        let above = self.push(
            OpKind::Binary {
                op: BinOp::Gt,
                lhs: point,
                rhs: ceiling,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond: above,
            then_target: throwing,
            then_args: Vec::new(),
            else_target: third,
            else_args: Vec::new(),
        });

        self.switch_to(third);
        let truncated = self.push(
            OpKind::Unary {
                op: UnOp::Trunc,
                operand: point,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let whole = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: point,
                rhs: truncated,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond: whole,
            then_target: carry_on,
            then_args: Vec::new(),
            else_target: throwing,
            else_args: Vec::new(),
        });

        self.switch_to(throwing);
        // The value is in the message, because node's is: `Invalid code point
        // 1.5`, not a fixed sentence. That is the one place a provided error
        // needs a message it cannot spell as a constant, which is why
        // `throw_provided_error` grew a form taking the text as a value.
        let text = HirType::Managed(ManagedType::String);
        let prefix = self.push(
            OpKind::ConstString("Invalid code point ".into()),
            text.clone(),
            origin.clone(),
        );
        let printed = self.runtime_call(
            "nts_number_to_string",
            vec![point],
            text.clone(),
            origin.clone(),
        );
        let message = self.runtime_call("nts_concat", vec![prefix, printed], text, origin);
        self.throw_provided_error_text(id, "RangeError", message)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: carry_on,
                args: Vec::new(),
            });
        }
        self.switch_to(carry_on);
        Ok(())
    }

    /// `s[i]` where `s` is a string, which is a one-unit string rather than an
    /// element of anything.
    ///
    /// `None` where the receiver is not a string, so the array path runs
    /// unchanged. Decided from the *checker's* type rather than by lowering the
    /// receiver and looking, because the array path lowers it again and a
    /// receiver with a side effect would then have it twice.
    ///
    /// Two of the seven things `runtime/node/path` could not compile were this,
    /// both in the same shape: `path[i]` inside a loop bounded by
    /// `path.length`, and `ext[0]` guarded by `ext` being non-empty.
    pub(super) fn lower_string_index(&mut self, id: NodeId) -> Result<Option<ValueId>, Diagnostic> {
        let children = self.children(id);
        let [object, index] = children.as_slice() else {
            return Ok(None);
        };
        if !matches!(
            self.type_of(*object),
            Some(HirType::Managed(ManagedType::String))
        ) {
            return Ok(None);
        }
        let (receiver, guard) = access::receiver(self, *object)?;
        let at = self.lower_expression(*index)?;
        if let Some(guard) = guard {
            let key = access::index_key(self, id, at);
            access::require(self, id, &guard, &key, false)?;
        }
        let origin = self.origin(id);
        Ok(Some(self.runtime_call(
            "nts_str_at",
            vec![receiver, at],
            HirType::Managed(ManagedType::String),
            origin,
        )))
    }

    fn coerce_pad_fill(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        args: &mut [ValueId],
    ) -> Result<(), Diagnostic> {
        let (Some(&source), &[receiver, width, value, ..]) = (arguments.get(1), &*args) else {
            return Ok(());
        };
        if matches!(self.values[value.0 as usize].kind, OpKind::ConstString(_)) {
            return Ok(());
        }
        if let Some(text) = self.proven_string(source, value) {
            args[2] = text;
            return Ok(());
        }
        let origin = self.origin(id);
        let text = HirType::Managed(ManagedType::String);
        let fallback = self.push(
            OpKind::ConstString(" ".into()),
            text.clone(),
            origin.clone(),
        );
        let width = self.coerce(width, &HirType::NUMBER, id)?;
        let target = self.push(
            OpKind::Unary {
                op: UnOp::Floor,
                operand: width,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let length = self.push(OpKind::Length(receiver), HirType::NUMBER, origin.clone());
        let needs_fill = self.push(
            OpKind::Binary {
                op: BinOp::Gt,
                lhs: target,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        let convert = self.new_block();
        let done = self.new_block();
        let fill = self.push_block_param(done, text, origin);
        self.terminate(Terminator::Branch {
            cond: needs_fill,
            then_target: convert,
            then_args: Vec::new(),
            else_target: done,
            else_args: vec![fallback],
        });
        self.switch_to(convert);
        let converted = self.optional_string_argument(id, source, value, fallback)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![converted],
        });
        self.switch_to(done);
        args[2] = fill;
        Ok(())
    }

    fn coerce_replacement_text(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        args: &mut [ValueId],
    ) -> Result<(), Diagnostic> {
        for (index, (&source, value)) in arguments
            .iter()
            .zip(args.iter_mut().skip(1))
            .take(2)
            .enumerate()
        {
            if let Some(text) = self.proven_string(source, *value) {
                *value = text;
                continue;
            }
            *value = self.claim_as_erased(source, *value);
            let origin = self.origin(id);
            if index == 0 {
                match self.values[value.0 as usize].ty {
                    HirType::Managed(ManagedType::RegExp) => {
                        return Err(self.unsupported(source, "a RegExp replacement pattern"));
                    }
                    HirType::Erased => {
                        let regex = self.call_runtime(
                            "nts_is_regexp",
                            vec![*value],
                            HirType::Bool,
                            &origin,
                        );
                        self.stop_when(id, regex, "a RegExp replacement pattern");
                    }
                    _ => {}
                }
            } else {
                let erased = self.coerce(*value, &HirType::Erased, source)?;
                let tag = self.primitive_tag(id, erased);
                let callback =
                    self.compare_tag(tag, BinOp::Eq, crate::hir::tags::FUNCTION, &origin);
                self.stop_when(id, callback, "a replacement callback");
            }
            *value = self.as_implicit_string_at(id, source, *value)?;
        }
        Ok(())
    }

    /// **Every argument that is not a number is a `const NtsString *`.** The
    /// helpers `lower_string_method` calls take strings and numbers only; the
    /// numeric positions are the catalog's (`numeric_arguments::contract`),
    /// converted as they are lowered, and every other one is read by the
    /// runtime as a string. Anything else arriving there -- an erased value, a
    /// number, a `RegExp` -- spelled a call C rejects and LLVM compiles into
    /// reading a stale register (#932), so it is refused by name instead.
    fn require_string_arguments(
        &self,
        id: NodeId,
        name: &str,
        args: &[ValueId],
    ) -> Result<(), Diagnostic> {
        for (position, value) in args.iter().enumerate().skip(1) {
            if !super::numeric_arguments::is_numeric_position(
                NumericBuiltin::Method(MethodsOf::String, name),
                position,
            ) && self.values[value.0 as usize].ty != HirType::Managed(ManagedType::String)
            {
                return Err(self.unsupported(
                    id,
                    &format!("`{name}` with an argument that is not a string"),
                ));
            }
        }
        Ok(())
    }

    /// A constant `null` or `undefined` at a string position, as the string
    /// the method's `ToString` makes of it: `"lego".concat(null)` is
    /// `"legonull"`, `.concat(void 0)` `"legoundefined"`. Exact, because the
    /// constant is the whole of the value. Before this it reached the helper
    /// as a null pointer, which the string rule below now refuses.
    ///
    /// `padStart` and `padEnd` treat an `undefined` fill as absent (ECMA-262
    /// `StringPad`, step 3), so theirs is the default single space.
    fn stringify_absent_constants(&mut self, name: &str, args: &mut [ValueId], origin: &Origin) {
        for (position, value) in args.iter_mut().enumerate().skip(1) {
            if super::numeric_arguments::is_numeric_position(
                NumericBuiltin::Method(MethodsOf::String, name),
                position,
            ) {
                continue;
            }
            let text = match self.values[value.0 as usize].kind {
                OpKind::ConstNull => "null",
                OpKind::ConstUndefined if matches!(name, "padStart" | "padEnd") => " ",
                OpKind::ConstUndefined => "undefined",
                _ => continue,
            };
            *value = self.push(
                OpKind::ConstString(text.into()),
                HirType::Managed(ManagedType::String),
                origin.clone(),
            );
        }
    }

    pub(super) fn lower_string_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        // [`Self::literal_name`] rather than the node's text, because the
        // decoder carries none on a literal: `o["twice"]()` names its method
        // with a `STRING_LITERAL`, and reading `.text` there answered `None`
        // for a name the program spells in full. Three call paths -- a string's
        // methods, an array's and an object's -- each read it the same wrong
        // way, so a bracketed method call was refused as "a computed method
        // name" on every receiver there is.
        let name = self
            .called_member_name(member)
            .ok_or_else(|| self.unsupported(member, "a computed method name"))?;

        // (runtime function, how many arguments after the receiver, result)
        let string = HirType::Managed(ManagedType::String);
        // `charCodeAt` is an operation rather than a call: as a call its index
        // would have to match a C signature, which pins the loop counter that
        // produces it to a `double` and makes every step downstream floating
        // point.
        if name == "charCodeAt"
            && let [argument] = arguments
        {
            return self.builtin_string_unit_at(id, receiver, *argument);
        }

        if let Some(value) = self.lower_positioned_string_method(id, receiver, &name, arguments)? {
            return Ok(value);
        }

        if name == "split" {
            return self.lower_string_split(id, receiver, arguments);
        }

        if name == "normalize" {
            return self.lower_string_normalize(id, receiver, arguments);
        }

        if let Some(case) = super::string_locale_case::LocaleCase::named(&name) {
            return self.lower_string_locale_case(id, receiver, case, arguments);
        }

        // `s.concat()` concatenates nothing: `s` itself, which is immutable.
        if name == "concat" && arguments.is_empty() {
            return Ok(receiver);
        }
        let (helper, arity, ty) = match name.as_str() {
            "codePointAt" => ("nts_str_code_point_at", 1, HirType::NUMBER),
            "charAt" => ("nts_str_char_at", 1, string.clone()),
            "repeat" => ("nts_str_repeat", 1, string.clone()),
            "slice" => ("nts_str_slice", 2, string.clone()),
            "substring" => ("nts_str_substring", 2, string.clone()),
            "concat" => ("nts_concat", 1, string.clone()),
            // `trim` and its two halves. The whitespace set is the
            // specification's rather than `isspace`'s -- it includes NBSP and
            // the byte order mark -- and lives in the runtime, where it can be
            // read as a list.
            "trim" => ("nts_str_trim", 0, string.clone()),
            // `padStart(n)` pads with a single space, which the filler below
            // supplies: every other omitted argument here is "to the end" and
            // is a number, and this one is a string.
            "padStart" => ("nts_str_pad_start", 2, string.clone()),
            "padEnd" => ("nts_str_pad_end", 2, string.clone()),
            // The only two members that are about surrogates rather than
            // characters. A one-byte string cannot hold a lone one, which is
            // most strings and the whole of the answer for them.
            "isWellFormed" => ("nts_str_is_well_formed", 0, HirType::Bool),
            "toWellFormed" => ("nts_str_to_well_formed", 0, string.clone()),

            // Case conversion, which is a table rather than an algorithm -- see
            // `compiler/unicode`. The locale forms are `string_locale_case`:
            // `toLocaleUpperCase` of `i` in Turkish is `\u0130`, not `I`.
            "toLowerCase" => ("nts_str_to_lower_case", 0, string.clone()),
            "toUpperCase" => ("nts_str_to_upper_case", 0, string.clone()),

            "trimStart" => ("nts_str_trim_start", 0, string.clone()),
            "trimEnd" => ("nts_str_trim_end", 0, string.clone()),
            // `replace` takes the first match, `replaceAll` every one. The
            // difference is the whole of it, so they share a runtime function
            // and differ by which entry point calls it.
            //
            // Both expand `$` in the replacement, which is not optional: node
            // answers `"a-b".replace("-", "$&")` with `"a-b"`, not with
            // `"a$&b"`. A pattern that is a regular expression is refused just
            // below rather than here, because the member exists for it and it
            // is the *argument* that is not something this can do.
            "replace" => ("nts_str_replace", 2, string.clone()),
            "replaceAll" => ("nts_str_replace_all", 2, string.clone()),
            // Named, because twenty-eight instances of "this string method"
            // in the node profile is a bucket and not a work item.
            other => {
                return Err(self.unsupported(
                    member,
                    &format!("`{other}`, which a string does not have here"),
                ));
            }
        };

        let mut args = vec![receiver];
        self.lower_method_arguments(id, (MethodsOf::String, name.as_str()), arguments, &mut args)?;
        let origin = self.origin(id);
        self.stringify_absent_constants(&name, &mut args, &origin);
        if helper == "nts_concat" {
            return self.concatenate_arguments(id, receiver, arguments, &args[1..]);
        }
        if matches!(name.as_str(), "replace" | "replaceAll") {
            self.coerce_replacement_text(id, arguments, &mut args)?;
        }
        if matches!(name.as_str(), "padStart" | "padEnd") {
            self.coerce_pad_fill(id, arguments, &mut args)?;
        }
        self.require_string_arguments(id, &name, &args)?;

        self.fill_string_arguments((id, name.as_str()), helper, arity, &mut args, &origin)?;

        // The filler pads a missing argument with a number, which a string
        // position refuses here (`replace("a")`).
        self.require_string_arguments(id, &name, &args)?;

        match (helper, args.as_slice()) {
            ("nts_str_repeat", &[string, count]) => {
                self.guard_repeat_count(id, count)?;
                self.guard_repeat_length(id, string, count)?;
            }
            ("nts_str_pad_start" | "nts_str_pad_end", &[_, target, pad]) => {
                self.guard_pad_length(id, target, pad)?;
            }
            _ => {}
        }

        // `codePointAt` answers **`undefined`** for an index that is not there
        // and the helper answers NaN, which is not the same value: `?? 0` takes
        // the one and not the other, and `String(v)` is `"undefined"` against
        // `"NaN"`. Every out-of-range case disagreed with node, silently.
        //
        // Its sibling `charCodeAt` answers NaN and is **right** to, which is why
        // this lasted: the helper is written in terms of that one, and the
        // sibling's answer reads as a precedent for it. They are different
        // questions with different answers, exactly as `at`, `charAt` and `s[i]`
        // are three answers for an index that is not there.
        //
        // Only where the result is erased -- where the caller has not narrowed
        // it away with a guard, or with a `!` its consumer converts
        // (`claimed_reads::read_as_number`) -- so a program that promised the
        // index was there pays nothing. That is the rule `pop` and `at`
        // already follow.
        if helper == "nts_str_code_point_at"
            && self.type_of(id) == Some(HirType::Erased)
            && !claimed_reads::read_as_number(self, id)
        {
            let value = self.push(
                OpKind::Call {
                    callee: Callee::External(helper.to_owned()),
                    args,
                    frame: None,
                },
                ty,
                origin.clone(),
            );
            return Ok(self.code_point_or_undefined(value, &origin));
        }

        Ok(self.push(
            OpKind::Call {
                callee: Callee::External(helper.to_owned()),
                args,
                frame: None,
            },
            ty,
            origin,
        ))
    }

    fn concatenate_arguments(
        &mut self,
        site: NodeId,
        mut result: ValueId,
        sources: &[NodeId],
        values: &[ValueId],
    ) -> Result<ValueId, Diagnostic> {
        for (&source, &value) in sources.iter().zip(values) {
            let text = self.as_implicit_string_at(site, source, value)?;
            result = self.checked_concat(site, result, text)?;
        }
        Ok(result)
    }

    /// A code point, or `undefined` where the helper answered NaN.
    ///
    /// **NaN is not a code point**, so a number-returning helper can carry the
    /// absence after all and no second helper is needed for it — which means C,
    /// LLVM and the JVM all get this the day it lands rather than two of them
    /// getting it and the third red-gating while it catches up.
    ///
    /// `v !== v` is true of NaN and of nothing else.
    pub(super) fn code_point_or_undefined(&mut self, value: ValueId, origin: &Origin) -> ValueId {
        let absent = self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: value,
                rhs: value,
            },
            HirType::Bool,
            origin.clone(),
        );
        let missing = self.new_block();
        let present = self.new_block();
        let merge = self.new_block();
        let answer = self.push_block_param(merge, HirType::Erased, origin.clone());
        self.terminate(Terminator::Branch {
            cond: absent,
            then_target: missing,
            then_args: Vec::new(),
            else_target: present,
            else_args: Vec::new(),
        });
        self.switch_to(missing);
        let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![undefined],
        });
        self.switch_to(present);
        let erased = self.push(
            OpKind::Erase {
                value,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![erased],
        });
        self.switch_to(merge);
        answer
    }
}
