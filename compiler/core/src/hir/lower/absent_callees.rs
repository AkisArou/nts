//! What a call, a walk and an `&&` do with an absence the checker leaves out.
//!
//! A module binding read before its store and a record's entry nobody wrote
//! are both `undefined` where the type claims a function. The arguments run,
//! and then the call throws the `TypeError` node throws, which names the
//! callee by its source. A `for...of` over a missing entry and a spread of one
//! throw the same way.

use super::{
    Branch, Diagnostic, FuncBuilder, HirType, NodeId, Terminator, ValueId, assertions, syntax,
};

#[derive(Clone, Copy)]
pub(super) enum Iteration {
    Walk,
    CallSpread,
    ArrayFrom,
}

impl FuncBuilder<'_> {
    /// What the call's `TypeError` calls its callee, where the callee may be
    /// an absence its type leaves out. `None` for a callee that is always a
    /// function, and for an optional call, which answers `undefined` instead.
    pub(super) fn absent_callee(&self, call: NodeId) -> Option<String> {
        let site = self.call_site(call).filter(|site| !site.optional)?;
        let absent = self
            .initialization
            .unassigned_callback(self, site.callee)
            .is_some()
            || self.may_be_a_missing_entry(site.callee);
        absent.then(|| printed(self, site.callee))
    }

    /// Lower what a walk or a spread steps through, throwing where it is an
    /// entry nobody wrote.
    pub(super) fn lower_iterated(&mut self, at: NodeId) -> Result<ValueId, Diagnostic> {
        self.lower_iteration_source(at, Iteration::Walk)
    }

    pub(super) fn lower_iteration_source(
        &mut self,
        at: NodeId,
        iteration: Iteration,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.lower_expression(at)?;
        if self.may_be_a_missing_entry(at)
            && let Some(absent) = self.absence_of(at, value)
        {
            let (throw, present) = (self.new_block(), self.new_block());
            self.terminate(Terminator::Branch {
                cond: absent,
                then_target: throw,
                then_args: Vec::new(),
                else_target: present,
                else_args: Vec::new(),
            });
            self.switch_to(throw);
            let message = match iteration {
                Iteration::Walk => format!("{} is not iterable", printed(self, at)),
                Iteration::CallSpread => format!(
                    "{} is not iterable (cannot read property undefined)",
                    printed(self, at)
                ),
                Iteration::ArrayFrom => {
                    "undefined is not iterable (cannot read property Symbol(Symbol.iterator))"
                        .to_owned()
                }
            };
            self.throw_provided_error(at, "TypeError", &message)?;
            self.switch_to(present);
        }
        Ok(value)
    }

    /// `entry && right`, where `entry` is a reference that may be missing and
    /// the checker's type for the whole is `right`'s alone. A reference result
    /// is the null pointer. A number or a boolean has no room for `undefined`,
    /// so the absence stops the program by name, as a missing entry of a
    /// record of numbers does. `None` where the operands merge as any do.
    pub(super) fn after_a_missing_entry(
        &mut self,
        id: NodeId,
        (left, first): (NodeId, ValueId),
        right: NodeId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let (Some(ty), have) = (self.type_of(id), &self.values[first.0 as usize].ty) else {
            return Ok(None);
        };
        // A copy whose `&&` keeps more than the checker says holds that already.
        if ty == HirType::Erased
            || ty == *have
            || self.answered_type(id).is_some()
            || !self.may_be_a_missing_entry(left)
        {
            return Ok(None);
        }
        let Some(absent) = self.absence_of(left, first) else {
            return Ok(None);
        };
        if ty.is_managed() {
            return self
                .lower_branching_value(id, absent, Branch::Absent, Branch::Expression(right))
                .map(Some);
        }
        assertions::decline_when(
            self,
            id,
            absent,
            "a record's missing entry kept by `&&` where a number or a boolean is claimed",
        );
        self.lower_expression(right).map(Some)
    }
}

/// `node` as V8 prints the callee of a failed call.
fn printed(builder: &FuncBuilder<'_>, node: NodeId) -> String {
    let text = |at: NodeId| {
        builder
            .node(at)
            .text
            .as_ref()
            .and_then(|text| text.as_utf8())
            .map(str::to_owned)
    };
    let children = builder.children(node);
    let known = match (builder.kind_of(node), &children[..]) {
        (Some(syntax::IDENTIFIER | syntax::NUMERIC_LITERAL), _) => text(node),
        (Some(syntax::THIS_KEYWORD), _) => Some("this".to_owned()),
        (Some(syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL), _) => {
            text(node).map(|text| format!("\"{text}\""))
        }
        (
            Some(
                syntax::PARENTHESIZED_EXPRESSION
                | syntax::AS_EXPRESSION
                | syntax::SATISFIES_EXPRESSION
                | syntax::NON_NULL_EXPRESSION,
            ),
            [inner, ..],
        ) => Some(printed(builder, *inner)),
        (Some(syntax::CALL_EXPRESSION), [callee, ..]) => {
            Some(format!("{}(...)", printed(builder, *callee)))
        }
        (Some(syntax::PROPERTY_ACCESS_EXPRESSION), [object, member]) => {
            text(*member).map(|member| format!("{}.{member}", printed(builder, *object)))
        }
        (Some(syntax::ELEMENT_ACCESS_EXPRESSION), [object, key]) => {
            let object = printed(builder, *object);
            let name = matches!(
                builder.kind_of(*key),
                Some(syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL)
            );
            Some(match name.then(|| text(*key)).flatten() {
                Some(name) => format!("{object}.{name}"),
                None => format!("{object}[{}]", printed(builder, *key)),
            })
        }
        (Some(syntax::BINARY_EXPRESSION), [left, operator, right])
            if builder.kind_of(*operator) == Some(syntax::PLUS_TOKEN) =>
        {
            Some(format!(
                "({} + {})",
                printed(builder, *left),
                printed(builder, *right)
            ))
        }
        _ => None,
    };
    known.unwrap_or_else(|| "(intermediate value)".to_owned())
}
