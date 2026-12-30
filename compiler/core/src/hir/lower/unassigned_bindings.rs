//! Lower reads of module bindings whose first store may not have run.

use super::module_bindings::Unassigned;
use super::{Branch, Diagnostic, FuncBuilder, HirType, NodeId, OpKind, ValueId, syntax};

impl FuncBuilder<'_> {
    /// The module binding the read `id` can find holding the `undefined` it
    /// starts as, before anything stored it, with its global: a read module
    /// evaluation's order puts before every store, or any read of a binding
    /// it never stores, unless a store earlier in the reading body proves it.
    pub(super) fn unassigned_read(&self, id: NodeId) -> Option<(u32, Unassigned)> {
        if self.module.unassigned.is_empty() {
            return None;
        }
        let id = self.through_parentheses(id);
        let id = super::initialization::self_assignment_source(self, id).unwrap_or(id);
        if self.kind_of(id) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = self.denoted_symbol(self.node(id).symbol?).0;
        let global = *self.module.variables.get(&symbol)?;
        let unassigned = *self.module.unassigned.get(&global)?;
        (self.initialization.may_read_unassigned(id, symbol) && !self.stored_before(id, symbol))
            .then_some((global, unassigned))
    }

    pub(super) fn discards_result(&self, mut at: NodeId) -> bool {
        while let Some(parent) = self.syntactic_parent(at) {
            match self.kind_of(parent) {
                Some(syntax::PARENTHESIZED_EXPRESSION) => at = parent,
                Some(syntax::EXPRESSION_STATEMENT | syntax::VOID_EXPRESSION) => return true,
                _ => return false,
            }
        }
        false
    }

    /// Writing a binding back to itself leaves its readiness as it was.
    /// A discarded result needs only the read's lexical initialization check.
    pub(super) fn lower_unassigned_self_assignment(
        &mut self,
        id: NodeId,
        source: NodeId,
        (global, unassigned): (u32, Unassigned),
    ) -> Result<ValueId, Diagnostic> {
        self.check_initialized_place(self.through_parentheses(source), global)?;
        let origin = self.origin(id);
        if self.discards_result(id) {
            return Ok(self.push(OpKind::ConstUndefined, HirType::Void, origin));
        }
        let ty = self.module.types[global as usize].clone();
        let value = self.push(OpKind::GlobalGet(global), ty, origin);
        self.unassigned_value(id, (global, unassigned), value)
    }

    /// Whether `id` reads a module binding that can still hold the null
    /// pointer it starts as, which is its `undefined`
    /// ([`Self::unassigned_read`]): a reference with no flag, whose type the
    /// checker gives without that `undefined`.
    pub(super) fn reads_an_unassigned_reference(&self, id: NodeId) -> bool {
        self.unassigned_read(self.through_parentheses(id))
            .is_some_and(|(_, unassigned)| unassigned.flag.is_none())
    }

    /// Whether `node` is an optional chain whose `?.` stands right after a
    /// read of a module binding that might still hold its initial undefined.
    pub(super) fn reads_through_an_unassigned_link(&self, node: NodeId) -> bool {
        if self.module.unassigned.is_empty() {
            return false;
        }
        let mut link = node;
        while matches!(
            self.kind_of(link),
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::CALL_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
            )
        ) {
            let (receiver, optional) = self.optional_chain_link(link);
            let Some(receiver) = receiver else {
                return false;
            };
            if optional
                && !self.chain_present.contains_key(&link)
                && self
                    .unassigned_read(self.through_parentheses(receiver))
                    .is_some()
            {
                return true;
            }
            link = receiver;
        }
        false
    }

    /// Whether a checked result type leaves out a reachable arm of an optional
    /// chain or short-circuit expression, because a module read can be undefined.
    /// An inferred local constant keeps the resulting representation.
    pub(super) fn erases_an_unassigned_result(&self, at: NodeId, checked: &HirType) -> bool {
        if self.module.unassigned.is_empty() {
            return false;
        }
        let at = self.through_parentheses(at);
        let expr = self.unassigned_result_initializer(at).unwrap_or(at);
        if self.reads_through_an_unassigned_link(expr) {
            return checked.is_scalar() || *checked == HirType::BigInt;
        }
        if self.kind_of(expr) != Some(syntax::BINARY_EXPRESSION) {
            return false;
        }
        let [left, operator, right] = self.children(expr)[..] else {
            return false;
        };
        let left = self.through_parentheses(left);
        let unassigned = self.unassigned_read(left).is_some();
        match self.kind_of(operator) {
            Some(syntax::AMPERSAND_AMPERSAND_TOKEN | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN) => {
                unassigned && super::claimed_reads::and_accepts_absence(self, expr)
            }
            Some(syntax::QUESTION_QUESTION_TOKEN | syntax::BAR_BAR_TOKEN)
                if unassigned || self.reads_through_an_unassigned_link(left) =>
            {
                self.checked_type_of(right)
                    .is_some_and(|rhs| rhs != *checked && (rhs.is_scalar() || checked.is_scalar()))
            }
            _ => false,
        }
    }

    fn unassigned_result_initializer(&self, at: NodeId) -> Option<NodeId> {
        if self.kind_of(at) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = self.node(at).symbol?;
        let [declaration] = self.snapshot.symbols.get(symbol.0 as usize)?.declarations[..] else {
            return None;
        };
        if self.declaration_kind(declaration) != nts_semantic_schema::VariableKind::Const
            || super::closed_calls::enclosing_function(self, declaration).is_none()
        {
            return None;
        }
        let [_, _, None, Some(initializer)] = self.child_slots::<4>(declaration)? else {
            return None;
        };
        Some(self.through_parentheses(initializer))
    }

    /// Whether `id` reads a module binding with an assigned flag where it can
    /// be unassigned, for a consumer that asks only whether it is there: the
    /// read arrives erased, `undefined` included, as a claimed read does
    /// (`claimed_reads`).
    pub(super) fn asks_an_unassigned_binding(&self, id: NodeId) -> bool {
        self.unassigned_read(id)
            .is_some_and(|(_, unassigned)| unassigned.flag.is_some())
            && super::claimed_reads::asks(self, id)
    }

    /// Whether some read of the module binding `symbol` can find it before
    /// anything stored it, as [`Self::unassigned_read`] asks of one read.
    pub(super) fn read_unassigned_anywhere(&self, symbol: u32) -> bool {
        self.snapshot
            .mentions_of(nts_semantic_schema::SymbolId(symbol))
            .iter()
            .any(|&at| {
                super::reads_a_name(self, at)
                    && self.assigned_value(at).is_none()
                    && !self.declares_its_name(at)
                    && self.initialization.may_read_unassigned(at, symbol)
                    && !self.stored_before(at, symbol)
            })
    }

    /// Whether `at` is the name a declaration declares, rather than a read.
    fn declares_its_name(&self, at: NodeId) -> bool {
        self.node(at).parent.is_some_and(|parent| {
            matches!(
                self.kind_of(parent),
                Some(syntax::VARIABLE_DECLARATION | syntax::BINDING_ELEMENT)
            ) && self.children(parent).first() == Some(&at)
        })
    }

    /// Whether a statement stores the module binding `symbol` on every path
    /// that reaches `read`: `symbol = value;` earlier in a statement list that
    /// holds the read, in the same body. A closure created after the store is
    /// called after it too; a declared function can be called before it.
    pub(super) fn stored_before(&self, read: NodeId, symbol: u32) -> bool {
        let mut child = read;
        while let Some(parent) = self.syntactic_parent(child) {
            match self.kind_of(parent) {
                Some(syntax::SOURCE_FILE | syntax::BLOCK) => {
                    let statements = self.children(parent);
                    let Some(position) = statements.iter().position(|at| *at == child) else {
                        return false;
                    };
                    if statements[..position].iter().any(|statement| {
                        super::initialization::binding_stored_by(self, *statement) == Some(symbol)
                    }) {
                        return true;
                    }
                    if self.kind_of(parent) == Some(syntax::SOURCE_FILE) {
                        return false;
                    }
                }
                Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION) => {}
                Some(syntax::CONSTRUCTOR) => return false,
                Some(kind) if super::names_a_body(Some(kind)) || super::declares_a_class(kind) => {
                    return false;
                }
                _ => {}
            }
            child = parent;
        }
        false
    }

    /// The value of a module binding read where it can hold the `undefined`
    /// it starts as ([`Self::unassigned_read`]), `read` its slot's.
    ///
    /// A reference with no flag is its slot: the null pointer is that
    /// `undefined`, and the checker's type answers the rest with it
    /// ([`Self::reads_an_unassigned_reference`]). Any other slot's read is
    /// erased, `undefined` until the flag is set, and goes where a claimed
    /// read does: a consumer that asks whether it is there takes it erased, a
    /// number's arithmetic takes `ToNumber` of it, and anything else that
    /// needs the value stops by name while it is unassigned.
    pub(super) fn unassigned_value(
        &mut self,
        id: NodeId,
        (global, unassigned): (u32, Unassigned),
        read: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let ty = &self.module.types[global as usize];
        let number = matches!(ty, HirType::Float { .. } | HirType::Int { .. });
        let use_ = super::claimed_reads::use_of(self, id);
        let accepts_undefined = self.expecting_at == Some(self.through_parentheses(id))
            && self.expecting == Some(HirType::Erased)
            || self.destination_admits_undefined(id);
        let asks = use_ == crate::hir::claims::Use::Asks || accepts_undefined;
        let origin = self.origin(id);
        let Some(flag) = unassigned.flag else {
            if !asks
                && !self.reads_a_late_callee(id)
                && let Some(absent) = self.absence_of(id, read)
            {
                let ready = self.push(
                    OpKind::Unary {
                        op: super::UnOp::Not,
                        operand: absent,
                    },
                    HirType::Bool,
                    origin,
                );
                self.stop_unless_var_ready(id, unassigned.symbol, ready);
            }
            return self.narrowed(id, read);
        };
        let ready = self.push(OpKind::GlobalGet(flag), HirType::Bool, origin);
        let numeric = number && use_.null_reads_as(crate::hir::tags::NUMBER).is_some();
        if !asks && !numeric {
            self.stop_unless_var_ready(id, unassigned.symbol, ready);
            return self.narrowed(id, read);
        }
        let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, self.origin(id));
        let erased = self.lower_branching_value_at(
            id,
            HirType::Erased,
            ready,
            Branch::Value(read),
            Branch::Value(undefined),
        )?;
        if numeric && !asks {
            return super::claimed_reads::narrowed(self, id, erased);
        }
        Ok(erased)
    }

    fn reads_a_late_callee(&self, read: NodeId) -> bool {
        let mut callee = read;
        while let Some(parent) = self.syntactic_parent(callee) {
            if self.kind_of(parent) == Some(syntax::PARENTHESIZED_EXPRESSION) {
                callee = parent;
                continue;
            }
            return self
                .call_site(parent)
                .is_some_and(|site| site.callee == callee)
                && self
                    .initialization
                    .unassigned_callback(self, read)
                    .is_some();
        }
        false
    }

    /// A store to a module binding with an assigned flag sets it: any store,
    /// not only the declaration's, ends its `undefined`.
    pub(super) fn mark_assigned(&mut self, id: NodeId, global: u32) {
        let Some(flag) = self
            .module
            .unassigned
            .get(&global)
            .and_then(|unassigned| unassigned.flag)
        else {
            return;
        };
        let origin = self.origin(id);
        let ready = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        self.push(
            OpKind::GlobalSet {
                global: flag,
                value: ready,
            },
            HirType::Void,
            origin,
        );
    }
}
